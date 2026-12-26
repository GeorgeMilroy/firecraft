//! Counts, sums and averages of a query, calculated by the server when the user asks for them
//! (FS-047), apart from the documents of the query.

use std::sync::Arc;

use firecraft_engine::RunRecord;
use firecraft_engine::commands::firestore_queries::{
    Aggregate, AggregateOutput, AggregateParams, AggregateView, FunctionName, PlaceParams,
};
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_model::firestore::query::{AggregationFunction, Answers, Query, write_query};
use firecraft_model::firestore::{DatabaseName, Value};
use firecraft_model::json::Style;
use firecraft_model::typed_json::decode;

use super::index::{Refusal, part_of, refusal_in};
use super::{given, in_short};
use crate::app::front::firestore::halted::Halted;
use crate::app::front::firestore::running::{Reader, Running, Step};
use crate::app::front::firestore::spot::Spot;
use crate::app::front::firestore::words::Sought;
use crate::data_views::value::{ShowContext, inert, show};
use crate::dates::number;
use crate::wire;

/// The query whose totals were asked for, and its answers.
type Asked = Arc<(Query, Answers)>;

/// The answer of one function.
#[derive(Clone, PartialEq)]
pub enum Total {
    /// How many documents there are: a number of the interface.
    Count(i64),
    /// A sum or an average, which is a value of the data, as the server gave it: a double is told
    /// from an integer (KC-462).
    Value(Value),
    /// There is no number to calculate it of.
    None,
    Unread,
}

impl Total {
    /// The answer as it is shown: a value of the data as the views show it (UX-212).
    #[must_use]
    pub fn shown(&self, cx: &ShowContext<'_>) -> (String, Option<String>) {
        match self {
            Self::Count(count) => (number(count), None),
            Self::Value(value) => {
                let shown = show(Some(value), cx);
                let about = shown.tooltip();
                (shown.text, about)
            }
            Self::None => (tr!("none: no value is a number"), None),
            Self::Unread => (String::new(), None),
        }
    }
}

/// What the server calculated.
#[derive(Clone, PartialEq)]
pub struct Calculated {
    /// What of, in short; the whole collection when there is none.
    pub of: Option<String>,
    /// Each function with its field, and its value.
    pub results: Vec<(String, Total)>,
    /// They cover only the documents that hold each of these fields.
    pub covers: Vec<String>,
    /// The number of all its documents, when that was counted without a limit.
    pub count: Option<String>,
    pub read_time: Option<String>,
}

impl Calculated {
    /// The count that was asked for alone, as it is shown.
    #[must_use]
    pub fn count_shown(&self) -> Option<String> {
        match self.results.first()? {
            (_, Total::Count(count)) => Some(number(count)),
            _ => None,
        }
    }
}

/// See the module documentation.
#[derive(Default)]
pub struct Totals {
    asked: Option<Asked>,
    /// The collections that they are of, when the query does not say it itself.
    place: PlaceParams,
    running: Option<Running<AggregateOutput>>,
    refusal: Refusal,
    shown: Option<Calculated>,
    halted: Option<Halted>,
    /// They are a run of the query, which the history records (FS-055).
    is_run: bool,
}

/// Whether there are any, and no value (SEC-091).
impl std::fmt::Debug for Totals {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("totals"))
            .field(wire!("running"), &self.running.is_some())
            .field(wire!("shown"), &self.shown.is_some())
            .finish_non_exhaustive()
    }
}

impl Totals {
    #[must_use]
    pub const fn is_running(&self) -> bool {
        self.running.is_some()
    }

    #[must_use]
    pub const fn shown(&self) -> Option<&Calculated> {
        self.shown.as_ref()
    }

    /// Why the last ones did not come.
    #[must_use]
    pub const fn halted(&self) -> Option<&Halted> {
        self.halted.as_ref()
    }

    /// The number of documents that was counted (UX-128).
    #[must_use]
    pub fn counted(&self) -> Option<&str> {
        self.shown.as_ref()?.count.as_deref()
    }

    /// Totals that ended with `shown`.
    pub(in crate::app::front::firestore) fn showing(shown: Calculated) -> Self {
        Self {
            shown: Some(shown),
            ..Self::default()
        }
    }

    /// What was asked last, and what was answered to it.
    pub(in crate::app::front::firestore) fn asked(&self) -> Option<(&Query, &Answers)> {
        self.asked.as_deref().map(|asked| (&asked.0, &asked.1))
    }

    pub(in crate::app::front::firestore) fn ask(
        &mut self,
        engine: &Reader,
        spot: &Spot,
        query: Query,
        answers: Answers,
        is_run: bool,
    ) -> Option<RunRecord> {
        self.asks(query, answers, is_run);
        self.again(engine, spot, None)
    }

    /// Counts what `query` asks for, which is no run of it, at the `read_time` of the pages it
    /// stands beside.
    pub(in crate::app::front::firestore) fn count(
        &mut self,
        engine: &Reader,
        spot: &Spot,
        (query, answers): (Query, Answers),
        read_time: Option<String>,
    ) {
        self.asks(query, answers, false);
        self.again(engine, spot, read_time);
    }

    /// Has what `query` asks for calculated over the collections at `place`, one target of several:
    /// at the `read_time` of the pages it stands beside, and as no run of the query.
    pub(in crate::app::front::firestore) fn of_target(
        &mut self,
        engine: &Reader,
        spot: &Spot,
        place: PlaceParams,
        (query, answers): (Query, Answers),
        read_time: Option<String>,
    ) {
        self.place = place;
        self.asks(query, answers, false);
        self.again(engine, spot, read_time);
    }

    fn asks(&mut self, query: Query, answers: Answers, is_run: bool) {
        self.is_run = is_run;
        self.asked = Some(Arc::new((query, answers)));
    }

    /// Whether they are a run of the query, and not a count of what is shown.
    pub(in crate::app::front::firestore) const fn are_a_run(&self) -> bool {
        self.is_run
    }

    /// Asks for what was asked last, at the time `read_time` when there is one that the engine
    /// finds young enough (FS-011). Gives what tells which entry of the history that becomes.
    pub(in crate::app::front::firestore) fn again(
        &mut self,
        engine: &Reader,
        spot: &Spot,
        read_time: Option<String>,
    ) -> Option<RunRecord> {
        let asked = self.asked.as_ref()?;
        self.halted = None;
        self.shown = None;
        self.refusal = Refusal::default();
        self.running = Some(engine.call::<Aggregate>(AggregateParams {
            connection: spot.connection.clone(),
            database: Some(spot.database.clone()),
            query: write_query(&asked.0, Style::Compact).into(),
            answers: given(&asked.1),
            place: self.place.clone(),
            read_time,
            record_history: self.is_run,
        }));
        self.running.as_ref().and_then(Running::history)
    }

    pub(in crate::app::front::firestore) fn stop(&mut self) {
        if self.running.take().is_some() {
            self.halted = Some(Halted::stopped(tr!("The totals were not calculated.")));
        }
    }

    pub(in crate::app::front::firestore) fn hide(&mut self) {
        *self = Self::default();
    }

    /// Takes in what arrived. Whether they ended.
    pub(in crate::app::front::firestore) fn follow(&mut self, this: &DatabaseName) -> bool {
        while let Some(step) = self.running.as_mut().and_then(Running::step) {
            match step {
                Step::Part(part) => {
                    if let Some(refusal) = part_of(&part).as_ref().and_then(refusal_in) {
                        self.refusal = refusal;
                    }
                }
                Step::Ended(result) => {
                    self.running = None;
                    self.take(result, this);
                    return true;
                }
            }
        }
        false
    }

    fn take(&mut self, result: Result<AggregateOutput, Error>, this: &DatabaseName) {
        let output = match result {
            Ok(output) => output,
            Err(error) => {
                let what = tr!("The totals were not calculated.");
                let refusal = std::mem::take(&mut self.refusal);
                let halted = Halted::refused_query(&error, &what, Sought::Totals);
                self.halted = Some(halted.with(refusal));
                return;
            }
        };
        let asked = self.asked.as_ref();
        let up_to = |at: usize| match asked?.0.aggregations.get(at)?.function {
            AggregationFunction::Count { up_to } => up_to,
            _ => None,
        };
        let counts = |view: &&AggregateView| view.function == FunctionName::Count;
        let whole = output.results.iter().enumerate();
        let mut whole = whole.filter(|(at, view)| counts(view) && up_to(*at).is_none());
        let count = whole.next().and_then(|(_, view)| match total(view, this) {
            Total::Count(count) => Some(count.to_string()),
            _ => None,
        });
        let results = output.results.iter();
        self.shown = Some(Calculated {
            of: self.asked.as_ref().and_then(|asked| in_short(&asked.0)),
            results: results
                .enumerate()
                .map(|(at, view)| (label(view, up_to(at)), total(view, this)))
                .collect(),
            covers: {
                let fields = output.covers_documents_with.iter();
                fields.map(|field| inert(field).0).collect()
            },
            count,
            read_time: output.read_time,
        });
    }
}

fn label(view: &AggregateView, up_to: Option<i64>) -> String {
    let field = inert(view.field.as_deref().unwrap_or_default()).0;
    match view.function {
        FunctionName::Count => match up_to {
            Some(most) => tr!("Count, up to {most}", most = number(most)),
            None => tr!("Count"),
        },
        FunctionName::Sum => tr!("Sum of {field}", field = field),
        FunctionName::Avg => tr!("Average of {field}", field = field),
    }
}

fn total(view: &AggregateView, this: &DatabaseName) -> Total {
    let json = part_of(&view.value.to_string());
    let value = json.and_then(|json| decode(&json, this).ok());
    match value {
        Some(Value::Null) => Total::None,
        Some(Value::Integer(count)) if view.function == FunctionName::Count => Total::Count(count),
        Some(value) => Total::Value(value),
        None => Total::Unread,
    }
}
