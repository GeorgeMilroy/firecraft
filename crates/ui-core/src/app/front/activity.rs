//! The Activity view (JOB-121): the log of the changes made to remote data, which is read on this
//! device. It is read a page at a time, and again when an entry was begun, completed or cleared.
//!
//! What is done about an entry names it, and is done to it as it was shown or not at all.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use firecraft_engine::commands::activity::{
    EntryView, Get, GetOutput, GetParams, List, ListOutput, ListParams, OutcomeName,
};
use firecraft_engine::connections::view::{ConnectionView, Tag};
use firecraft_engine::firestore::undo::SETTLES_AFTER;
use firecraft_engine::firestore::writes::NOT_APPLIED;
use firecraft_engine::{Changes, Invocation, Invoker, Notify, STORE_UNAVAILABLE, StoreState};
use firecraft_i18n::tr;
use firecraft_model::UtcTime;
use firecraft_model::firestore::{DEFAULT_DATABASE_ID, Timestamp};
use firecraft_ports::{Clock, Spawner};

use super::firestore::logged::{Logged, unread};
use super::firestore::way::Way;
use crate::app::connections::{self, Connections};
use crate::app::following::ended;
use crate::app::view::{ErrorReport, Load, said};
use crate::data_views::value::inert;
use crate::status::{Environment, Status};
use crate::tokens::data::{
    ACTIVITY_CHANGES, ACTIVITY_DAY, ACTIVITY_MONTH_DAYS, ACTIVITY_PAGE, ACTIVITY_PAGE_MOST,
    ACTIVITY_SEARCH, ACTIVITY_TYPING, ACTIVITY_WEEK_DAYS, MICROS_PER_MILLI, UNDOES_FOLLOWED,
};
use crate::wire;

/// The time that is listed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Period {
    #[default]
    Any,
    Day,
    Week,
    Month,
}

impl Period {
    pub const ALL: [Self; 4] = [Self::Any, Self::Day, Self::Week, Self::Month];

    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Any => tr!("Any time"),
            Self::Day => tr!("Last 24 hours"),
            Self::Week => tr!("Last 7 days"),
            Self::Month => tr!("Last 30 days"),
        }
    }

    fn since(self, now: UtcTime) -> Option<String> {
        let days = match self {
            Self::Any => return None,
            Self::Day => 1,
            Self::Week => ACTIVITY_WEEK_DAYS,
            Self::Month => ACTIVITY_MONTH_DAYS,
        };
        let back = millis(ACTIVITY_DAY.saturating_mul(days));
        let since = now.millis_since_epoch().saturating_sub(back);
        Some(UtcTime::from_millis_since_epoch(since).to_string())
    }
}

fn millis(time: Duration) -> i64 {
    i64::try_from(time.as_millis()).unwrap_or(i64::MAX)
}

/// The outcomes that can be listed alone, in the order they are offered.
pub const OUTCOMES: [OutcomeName; 4] = [
    OutcomeName::Succeeded,
    OutcomeName::Failed,
    OutcomeName::Unknown,
    OutcomeName::Cancelled,
];

/// The services that write to the log, by their part of a command's ID.
pub const SERVICES: [&str; 1] = [wire!("firestore")];

/// Which entries are listed.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Filters {
    /// The ID of a connection, saved or not any more.
    pub connection: Option<String>,
    pub service: Option<&'static str>,
    pub outcome: Option<OutcomeName>,
    pub period: Period,
    /// A part of the path of a document.
    pub search: String,
}

/// What is searched for is the project's (SEC-091).
impl std::fmt::Debug for Filters {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("filters"))
            .field(wire!("outcome"), &self.outcome)
            .field(wire!("period"), &self.period)
            .finish_non_exhaustive()
    }
}

impl Filters {
    /// Whether every entry is listed.
    #[must_use]
    pub fn is_none(&self) -> bool {
        *self == Self::default()
    }

    fn asks(&self, now: UtcTime, limit: usize, before: Option<u64>) -> ListParams {
        ListParams {
            connection: self.connection.clone(),
            service: self.service.map(str::to_owned),
            outcome: self.outcome,
            since: self.period.since(now),
            until: None,
            search: Some(self.search.clone()).filter(|text| !text.is_empty()),
            limit: Some(limit),
            before,
        }
    }
}

/// What the user asks of the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActivityDeed {
    Filter(Filters),
    /// Reads the next page.
    More,
    ReadAgain,
    /// Shows an entry in full.
    Show(u64),
    /// Goes back to the list alone.
    Leave,
    /// Undoes a change, or makes it again, as it was shown.
    Undo(Logged),
    /// Reads the documents of a change, to find out what became of it.
    LookUp(Logged),
    /// Asks what the file is to hold.
    AskExport,
}

/// What a pause is made of.
#[derive(Clone, Copy)]
pub(super) struct Timing<'a> {
    pub clock: &'a Arc<dyn Clock>,
    pub spawner: &'a Arc<dyn Spawner>,
    pub wake: &'a Arc<dyn Notify>,
}

/// Why the log is not read again at once.
#[derive(Default)]
pub(super) enum Wait {
    #[default]
    None,
    /// More may come within this time.
    Begins(Duration),
    /// It is over once this says so.
    Runs(Arc<AtomicBool>),
}

impl Wait {
    /// Whether the time is still to begin, or began and is not over.
    pub(super) fn runs(&self) -> bool {
        match self {
            Self::None => false,
            Self::Begins(_) => true,
            Self::Runs(over) => !over.load(Ordering::Acquire),
        }
    }

    /// Whether the log can be read now. A time that was to begin begins.
    pub(super) fn is_over(&mut self, timing: Timing<'_>) -> bool {
        if let Self::Begins(time) = *self {
            let over = Arc::new(AtomicBool::new(false));
            let (says, wake) = (Arc::clone(&over), Arc::clone(timing.wake));
            let sleep = timing.clock.sleep(time);
            let begun = timing.spawner.spawn(Box::pin(async move {
                sleep.await;
                says.store(true, Ordering::Release);
                wake.notify();
            }));
            // Without a timer there is nothing to wait for.
            *self = begun.map_or(Self::None, |()| Self::Runs(over));
        }
        let over = match self {
            Self::Runs(over) => over.load(Ordering::Acquire),
            _ => true,
        };
        if over {
            *self = Self::None;
        }
        over
    }
}

/// The entries that were read, the newest first.
#[derive(Clone, Debug, Default)]
pub struct Listed {
    pub entries: Vec<EntryView>,
    /// How many there are in all that are asked for, as [`ListOutput::total`] tells it.
    total: Option<usize>,
    /// How many entries of the log cannot be read (LOC-015), as far as it was read.
    pub unreadable: u64,
    /// The log was read to its end, so that both are what they are.
    read_to_end: bool,
    next: Option<u64>,
    /// What was asked for.
    of: Filters,
}

impl Listed {
    #[must_use]
    pub const fn has_more(&self) -> bool {
        self.next.is_some()
    }

    fn take(&mut self, page: ListOutput) {
        self.entries.extend(page.entries);
        self.total = page.total;
        self.unreadable = page.unreadable;
        self.read_to_end = page.read_to_end;
        self.next = page.next;
    }

    /// How many entries are listed, and how many there are; none when none is.
    #[must_use]
    pub fn count_words(&self) -> Option<String> {
        let shown = self.entries.len();
        if shown == 0 {
            return None;
        }
        if !self.has_more() {
            return Some(tr!(one: "{count} change", other: "{count} changes", count = shown));
        }
        Some(match self.total {
            Some(total) if self.read_to_end => tr!(
                "The newest {shown} of {total} changes",
                shown = shown,
                total = total
            ),
            // Some of them may turn out not to be readable.
            Some(total) => tr!(
                "The newest {shown} of up to {total} changes",
                shown = shown,
                total = total
            ),
            None => tr!(
                "The newest {shown} changes, and there are more",
                shown = shown
            ),
        })
    }

    /// What there is to say of entries that cannot be read; none when none was met.
    #[must_use]
    pub fn unreadable_words(&self) -> Option<String> {
        if self.unreadable == 0 {
            return None;
        }
        let said = tr!(
            one: "{count} entry of the log cannot be read, and is not listed. It is kept as it \
                  is; Settings, Data says how it can be removed.",
            other: "{count} entries of the log cannot be read, and are not listed. They are kept \
                    as they are; Settings, Data says how they can be removed.",
            count = self.unreadable
        );
        Some(if self.read_to_end {
            said
        } else {
            let more = tr!("The older part of the log was not read yet: there may be more.");
            format!("{said} {more}")
        })
    }
}

/// A reading of the list from its beginning, as far as it was read before.
struct Arriving {
    listed: Listed,
    /// The oldest entry that was shown: it is read again before these take their place.
    until: Option<u64>,
    now: UtcTime,
    running: Invocation<ListOutput>,
}

/// An entry in full.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detail {
    pub output: GetOutput,
    pub way: Way,
}

impl Detail {
    /// The change as something is asked about it.
    #[must_use]
    pub fn logged(&self, connections: &Connections) -> Option<Logged> {
        let entry = &self.output.change;
        Logged::of(entry, self.way, connections.get(&entry.connection))
    }
}

/// The entry that is open.
pub struct Opened {
    pub entry: u64,
    pub detail: Load<Detail>,
    /// The entry as it was read, while it is found out what undoing it is.
    read: Option<GetOutput>,
    /// How many undoes were followed from it.
    followed: usize,
    running: Option<Invocation<GetOutput>>,
    /// The log changed since it was asked for: it is read once more, whatever is on its way.
    stale: bool,
}

/// See the module documentation.
#[derive(Default)]
pub struct Activity {
    filters: Filters,
    list: Option<Load<Listed>>,
    arriving: Option<Arriving>,
    /// The next page.
    more: Option<Invocation<ListOutput>>,
    /// Why the next page could not be read.
    pub more_failed: Option<ErrorReport>,
    stale: bool,
    wait: Wait,
    /// Counts what became of the list.
    revision: u64,
    opened: Option<Opened>,
    /// Counts what became of the entry that is open.
    turn: u64,
    /// The connections that entries name and that are not saved any more, by their IDs.
    gone: BTreeMap<String, String>,
}

impl std::fmt::Debug for Activity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("activity"))
            .field(wire!("filters"), &self.filters)
            .finish_non_exhaustive()
    }
}

impl Activity {
    #[must_use]
    pub const fn filters(&self) -> &Filters {
        &self.filters
    }

    /// The entries, once they were asked for.
    #[must_use]
    pub const fn list(&self) -> Option<&Load<Listed>> {
        self.list.as_ref()
    }

    /// Another number whenever the list is another one.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Another number whenever the open entry is another one, or was read again.
    #[must_use]
    pub const fn turn(&self) -> u64 {
        self.turn
    }

    /// Whether the list is read again, or read on.
    #[must_use]
    pub const fn is_reading(&self) -> bool {
        self.arriving.is_some() || self.more.is_some()
    }

    #[must_use]
    pub const fn is_reading_more(&self) -> bool {
        self.more.is_some()
    }

    #[must_use]
    pub const fn opened(&self) -> Option<&Opened> {
        self.opened.as_ref()
    }

    /// The connections that the entries name and that are not saved any more: ID and name.
    pub fn gone(&self) -> impl Iterator<Item = (&str, &str)> {
        self.gone.iter().map(|(id, name)| (&**id, &**name))
    }

    /// Whether `logged` is the open entry, and it and its connection stand as they did when that
    /// was shown.
    #[must_use]
    pub fn holds(&self, connections: &Connections, logged: &Logged) -> bool {
        self.detail()
            .is_some_and(|detail| detail.logged(connections).as_ref() == Some(logged))
    }

    /// The open entry, once it was read.
    #[must_use]
    pub fn detail(&self) -> Option<&Detail> {
        self.opened.as_ref()?.detail.ready()
    }

    pub(super) fn filter(&mut self, filters: Filters) {
        if self.filters == filters {
            return;
        }
        // Only what is typed has more to come.
        let typed = Filters {
            search: filters.search.clone(),
            ..self.filters.clone()
        };
        self.wait = if typed == filters {
            Wait::Begins(ACTIVITY_TYPING)
        } else {
            Wait::None
        };
        self.filters = filters;
        // What is on its way answers another question.
        self.drop_reading();
        if !matches!(self.list, Some(Load::Ready(_))) {
            self.list = None;
        }
        self.stale = true;
    }

    fn drop_reading(&mut self) {
        if let Some(arriving) = &mut self.arriving {
            arriving.running.cancel();
        }
        if let Some(more) = &mut self.more {
            more.cancel();
        }
        self.arriving = None;
        self.more = None;
        self.more_failed = None;
    }

    pub(super) fn read_again(&mut self) {
        self.stale = true;
        self.wait = Wait::None;
        if let Some(Load::Failed(_)) = &self.list {
            self.list = None;
        }
        if let Some(opened) = &mut self.opened {
            opened.stale = true;
            if matches!(opened.detail, Load::Failed(_)) {
                opened.detail = Load::Loading;
            }
        }
    }

    pub(super) fn read_more(&mut self, engine: &Invoker, now: UtcTime) {
        if self.is_reading() {
            return;
        }
        if let Some(Load::Ready(listed)) = &self.list
            && let Some(before) = listed.next
        {
            self.more_failed = None;
            let asks = self.filters.asks(now, ACTIVITY_PAGE, Some(before));
            self.more = Some(engine.call::<List>(asks));
        }
    }

    pub(super) fn show(&mut self, engine: &Invoker, entry: u64) {
        if self.opened.as_ref().is_some_and(|it| it.entry == entry) {
            return;
        }
        self.leave();
        self.opened = Some(Opened {
            entry,
            detail: Load::Loading,
            read: None,
            followed: 0,
            running: Some(engine.call::<Get>(GetParams { entry })),
            stale: false,
        });
    }

    pub(super) fn leave(&mut self) {
        if let Some(running) = self.opened.take().and_then(|opened| opened.running) {
            running.cancel();
        }
    }

    /// Takes in what was read, and reads what changed again while the view is `shown`.
    pub(super) fn follow(
        &mut self,
        engine: &Invoker,
        (state, changes): (&StoreState, &Changes),
        connections: &Connections,
        timing: Timing<'_>,
        shown: bool,
    ) {
        let there = &changes.connections;
        if changes.activity
            || changes.retention
            || changes.erased
            || !changes.cleared.is_empty()
            || !there.appeared.is_empty()
            || !there.went.is_empty()
            || there.reloaded
        {
            // The first of several changes says when: later ones do not put it off.
            if !self.stale && self.list.is_some() {
                self.wait = Wait::Begins(ACTIVITY_CHANGES);
            }
            self.stale = true;
            if let Some(opened) = &mut self.opened {
                opened.stale = true;
            }
        }
        if changes.erased || !state.is_open() {
            self.drop_reading();
            self.leave();
            self.list = None;
            self.gone.clear();
            self.stale = true;
            self.wait = Wait::None;
        }
        self.follow_list(engine);
        self.follow_more();
        self.follow_opened(engine);
        if let Some(Load::Ready(listed)) = &self.list {
            for entry in listed.entries.iter().filter(|it| !it.connection_saved) {
                self.gone
                    .insert(entry.connection.clone(), entry.connection_name.clone());
            }
        }
        self.gone.retain(|id, _| connections.get(id).is_none());
        if !shown || !state.is_open() {
            return;
        }
        if !self.wait.is_over(timing) {
            return;
        }
        if self.stale && self.arriving.is_none() {
            self.stale = false;
            self.begin(engine, timing.clock.now_utc());
        }
        // What is on its way was asked for before the change: it ends first, so that no late answer
        // takes the place of a newer one.
        if let Some(opened) = &mut self.opened
            && opened.stale
            && opened.running.is_none()
        {
            opened.stale = false;
            let entry = opened.entry;
            opened.running = Some(engine.call::<Get>(GetParams { entry }));
        }
    }

    fn begin(&mut self, engine: &Invoker, now: UtcTime) {
        self.drop_reading();
        if self.filters.search.chars().count() > ACTIVITY_SEARCH {
            self.list = Some(Load::Failed(said(tr!(
                "Search for {limit} characters at most.",
                limit = ACTIVITY_SEARCH
            ))));
            return;
        }
        let shown = self.list.as_ref().and_then(Load::ready);
        let again = shown.filter(|listed| listed.of == self.filters);
        let until = again.and_then(|listed| Some(listed.entries.last()?.entry));
        let limit = page(again.map_or(0, |listed| listed.entries.len()));
        let asks = self.filters.asks(now, limit, None);
        self.arriving = Some(Arriving {
            listed: Listed {
                of: self.filters.clone(),
                ..Listed::default()
            },
            until,
            now,
            running: engine.call::<List>(asks),
        });
        if shown.is_none() {
            self.list = Some(Load::Loading);
        }
    }

    fn follow_list(&mut self, engine: &Invoker) {
        let Some(mut arriving) = self.arriving.take() else {
            return;
        };
        match ended(&mut arriving.running) {
            None => self.arriving = Some(arriving),
            Some(Ok(output)) => {
                arriving.listed.take(output);
                let next = arriving.listed.next;
                if next > arriving.until.or(next) {
                    let asks = self.filters.asks(arriving.now, ACTIVITY_PAGE_MOST, next);
                    arriving.running = engine.call::<List>(asks);
                    self.arriving = Some(arriving);
                } else {
                    self.list = Some(Load::Ready(arriving.listed));
                    self.revision = self.revision.wrapping_add(1);
                }
            }
            // The state, not an error, says why while the saved data is not open.
            Some(Err(error)) if error.code() == STORE_UNAVAILABLE => self.list = None,
            Some(Err(error)) => {
                let what = tr!("The activity log could not be read.");
                self.list = Some(Load::Failed(unread(&error, &what)));
            }
        }
    }

    fn follow_more(&mut self) {
        let Some(result) = self.more.as_mut().and_then(ended) else {
            return;
        };
        self.more = None;
        match (result, &mut self.list) {
            (Ok(page), Some(Load::Ready(listed))) => {
                listed.take(page);
                self.revision = self.revision.wrapping_add(1);
            }
            (Err(error), _) => {
                let what = tr!("The next entries could not be read.");
                self.more_failed = Some(unread(&error, &what));
            }
            _ => {}
        }
    }

    fn follow_opened(&mut self, engine: &Invoker) {
        let Some(opened) = &mut self.opened else {
            return;
        };
        let Some(result) = opened.running.as_mut().and_then(ended) else {
            return;
        };
        opened.running = None;
        // An undo of an undo makes the change again, and so on: what undoing this one is, is told
        // by how many stand in a row.
        let undoes = match (opened.read.take(), result) {
            (None, Ok(output)) => {
                opened.followed = 0;
                let undoes = output.change.undoes;
                opened.read = Some(output);
                undoes
            }
            (Some(read), Ok(earlier)) => {
                opened.read = Some(read);
                earlier.change.undoes
            }
            (Some(read), Err(_)) => {
                // The row ends in an entry that is not kept any more.
                opened.read = Some(read);
                None
            }
            (None, Err(error)) => {
                let what = tr!("The entry could not be read. It may have been removed.");
                opened.detail = Load::Failed(unread(&error, &what));
                return;
            }
        };
        if let Some(entry) = undoes {
            opened.followed = opened.followed.saturating_add(1);
            if opened.followed < UNDOES_FOLLOWED {
                opened.running = Some(engine.call::<Get>(GetParams { entry }));
                return;
            }
        }
        if let Some(output) = opened.read.take() {
            let way = if opened.followed & 1 == 1 {
                Way::Redo
            } else {
                Way::Undo
            };
            opened.detail = Load::Ready(Detail { output, way });
            self.turn = self.turn.wrapping_add(1);
        }
    }
}

fn page(left: usize) -> usize {
    left.clamp(ACTIVITY_PAGE, ACTIVITY_PAGE_MOST)
}

// ----- an entry in words ------------------------------------------------------------------------

#[must_use]
pub fn service_name(service: &str) -> String {
    if service == wire!("firestore") {
        tr!("Firestore")
    } else {
        inert(service).0
    }
}

#[must_use]
pub fn outcome_name(outcome: OutcomeName) -> String {
    match outcome {
        OutcomeName::Succeeded => tr!("Made"),
        OutcomeName::Failed => tr!("Failed"),
        OutcomeName::Cancelled => tr!("Cancelled"),
        OutcomeName::Unknown => tr!("Not known"),
    }
}

#[must_use]
pub const fn outcome_status(outcome: OutcomeName) -> Status {
    match outcome {
        OutcomeName::Succeeded => Status::Success,
        OutcomeName::Failed => Status::Danger,
        OutcomeName::Cancelled => Status::Info,
        OutcomeName::Unknown => Status::Warning,
    }
}

/// What the outcome of `entry` says of its documents.
#[must_use]
pub fn outcome_words(entry: &EntryView) -> String {
    match entry.outcome {
        OutcomeName::Succeeded => tr!("The change was made."),
        // It may have landed since (JOB-132).
        OutcomeName::Failed if entry.code.as_deref() == Some(NOT_APPLIED.as_str()) => tr!(
            "The change was not made when it was last checked. It can have been made since then."
        ),
        OutcomeName::Failed => match &entry.code {
            Some(code) => tr!(
                "The change was not made. The code of the error is {code}.",
                code = inert(code).0
            ),
            None => tr!("The change was not made."),
        },
        OutcomeName::Cancelled => tr!("The change was cancelled before it was sent."),
        OutcomeName::Unknown => tr!(
            "No answer came, so the change may have been made or not. Nothing is sent again by \
             itself."
        ),
    }
}

/// What the change was.
#[must_use]
pub fn title(entry: &EntryView) -> String {
    let count = entry.target_count;
    let command = entry.command.as_str();
    if command == wire!("firestore.documents.create") {
        tr!("Create a document")
    } else if command == wire!("firestore.documents.update") {
        tr!("Save a document")
    } else if command == wire!("firestore.documents.duplicate") {
        tr!("Duplicate a document")
    } else if command.starts_with(wire!("firestore.documents.delete")) {
        tr!(one: "Delete {count} document", other: "Delete {count} documents", count = count)
    } else if command == wire!("firestore.documents.update_many") {
        tr!(
            one: "Change a field in {count} document",
            other: "Change a field in {count} documents",
            count = count
        )
    } else if command == wire!("activity.undo") {
        tr!(
            one: "Undo a change of {count} document",
            other: "Undo a change of {count} documents",
            count = count
        )
    } else {
        inert(command).0
    }
}

/// The documents of `entry` in a line: the first one, and how many others there are.
#[must_use]
pub fn documents(entry: &EntryView) -> String {
    let Some(first) = entry.targets.first() else {
        return tr!(one: "{count} document", other: "{count} documents", count = entry.target_count);
    };
    let first = inert(first).0;
    let others = entry.target_count.saturating_sub(1);
    if others == 0 {
        return first;
    }
    tr!(
        one: "{first} and {count} other",
        other: "{first} and {count} others",
        count = others,
        first = first
    )
}

#[must_use]
pub const fn environment(entry: &EntryView) -> Environment {
    match entry.environment {
        Tag::Production => Environment::Production,
        Tag::Staging => Environment::Staging,
        Tag::Development => Environment::Development,
        Tag::Local => Environment::Local,
    }
}

/// The connection of `entry` as it was named then, its database when that is not the default one,
/// and whether it is saved. One that is `away` cannot be read now, and is not said to be removed
/// (LOC-015).
#[must_use]
pub fn place(entry: &EntryView, away: bool) -> String {
    let mut place = inert(&entry.connection_name).0;
    let database = entry.database.as_deref();
    if let Some(database) = database.filter(|it| *it != DEFAULT_DATABASE_ID) {
        place = tr!(
            "{connection}, database {database}",
            connection = place,
            database = inert(database).0
        );
    }
    if entry.connection_saved {
        place
    } else if away {
        tr!(
            "{connection} (cannot be read, or removed)",
            connection = place
        )
    } else {
        tr!("{connection} (removed)", connection = place)
    }
}

/// How the connection of `entry` is named and tagged today, when that is not how it was then: an
/// undo goes by what it is today (SEC-052).
#[must_use]
pub fn today(entry: &EntryView, view: Option<&ConnectionView>) -> Option<(String, Environment)> {
    let view = view?;
    let now = connections::environment(view);
    (view.name != entry.connection_name || now != environment(entry))
        .then(|| (inert(&view.name).0, now))
}

/// When `entry` was made.
#[must_use]
pub fn time_of(entry: &EntryView) -> Option<UtcTime> {
    let time = Timestamp::parse_rfc3339(&entry.time).ok()?;
    Some(UtcTime::from_millis_since_epoch(
        time.micros().div_euclid(i64::from(MICROS_PER_MILLI)),
    ))
}

/// Whether `entry` can be undone, in a word or two; its connection is `away` as [`place`] says.
#[must_use]
pub fn undo_name(entry: &EntryView, away: bool) -> String {
    let Some(reason) = entry.not_undoable else {
        return if entry.connection_saved {
            tr!("Can be undone")
        } else if away {
            tr!("Not now")
        } else {
            tr!("Connection removed")
        };
    };
    if !entry.connection_saved && !away && reason == wire!("deleted") {
        tr!("Connection removed")
    } else if reason == wire!("not_captured") {
        tr!("Not kept")
    } else if reason == wire!("expired") {
        tr!("Expired")
    } else if reason == wire!("deleted") {
        tr!("Deleted")
    } else if reason == wire!("already_undone") {
        tr!("Undone")
    } else if reason == wire!("not_applied") {
        tr!("Not made")
    } else {
        tr!("Cannot be undone")
    }
}

/// Why `entry` cannot be undone, in a sentence (JOB-131); none when it can. Its connection is `away`
/// as [`place`] says.
#[must_use]
pub fn why_not_undone(entry: &EntryView, way: Way, away: bool) -> Option<String> {
    let gone = || {
        way.cannot(&if away {
            tr!("its connection cannot be read, or was removed, and an undo goes through no other")
        } else {
            tr!("its connection was removed, and an undo goes through no other")
        })
    };
    let Some(reason) = entry.not_undoable else {
        return (!entry.connection_saved).then(gone);
    };
    // The earlier versions go with the connection.
    if !entry.connection_saved && !away && reason == wire!("deleted") {
        return Some(gone());
    }
    let reason = if reason == wire!("not_captured") {
        tr!("no earlier versions were kept when it was made")
    } else if reason == wire!("expired") {
        tr!("the earlier versions were kept for a time that is over, or made room for newer ones")
    } else if reason == wire!("deleted") {
        tr!("the earlier versions were deleted")
    } else if reason == wire!("already_undone") {
        tr!("it was undone already")
    } else if reason == wire!("below_root") {
        tr!("this program may not keep earlier versions here")
    } else if reason == wire!("rule_unknown") {
        tr!("another version of FireCraft wrote it in a way that this one does not know")
    } else if reason == wire!("not_applied") {
        tr!("it changed nothing")
    } else {
        tr!("this version of FireCraft does not know how")
    };
    Some(way.cannot(&reason))
}

/// Why what became of `entry` cannot be looked up, where that is worth saying: its outcome is not
/// known, and it was not undone since.
#[must_use]
pub fn why_not_looked_up(entry: &EntryView) -> Option<String> {
    let undone = Some(wire!("already_undone"));
    let silent = entry.outcome == OutcomeName::Unknown && !entry.can_look_up;
    (silent && entry.not_undoable != undone).then(|| {
        tr!(
            "It cannot be looked up: the log keeps nothing of this change to compare its \
             documents with. Open them to see what they hold."
        )
    })
}

/// Until when an undo of `entry` is refused, since the server may still apply what was sent
/// (JOB-132); none when it is not.
#[must_use]
pub fn settles_at(entry: &EntryView, now: UtcTime) -> Option<UtcTime> {
    if entry.outcome != OutcomeName::Unknown {
        return None;
    }
    let time = time_of(entry)?.millis_since_epoch();
    let settles = time.saturating_add(millis(SETTLES_AFTER));
    (settles > now.millis_since_epoch()).then(|| UtcTime::from_millis_since_epoch(settles))
}
