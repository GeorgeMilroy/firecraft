//! The tab of one query that runs on several targets (FS-211): collections, collection groups and
//! databases, of one connection or of several. The documents stand in one table, those of a target
//! together; each target is counted, read on, refused and tried again on its own. The documents
//! live here only, and go with the tab (SEC-091).
//!
//! The first pages are one command, so that one question stands before a large read of all of them
//! (PRD-015). Everything after that is a target's own.

pub mod choosing;
pub mod goal;
mod landing;
pub mod picks;
mod tab;

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use firecraft_engine::commands::data_views::SavedViewShown;
use firecraft_engine::commands::firestore_queries::{
    PageOutput, QueryParams, RunMany, RunManyOutput, RunManyParams, RunQuery, TargetParams,
    targets_ask,
};
use firecraft_engine::commands::query_history;
use firecraft_engine::commands::view_state::ViewState;
use firecraft_engine::connections::view::UNKNOWN;
use firecraft_engine::{Invocation, Invoker, LeadsTo, Recorded, RunRecord};
use firecraft_i18n::tr;
use firecraft_model::Error;
use firecraft_model::firestore::query::{Aggregation, Answers, Query, read_query, write_query};
use firecraft_model::firestore::{DatabaseName, Edition, Timestamp};
use firecraft_model::json::{Style, Value as Json, write};

use self::goal::{Goal, Way, kept, read_kept, target_in};
use self::landing::Judge;
use super::changes::{Changes, Missed};
use super::collection::{
    Arranged, Arranges, Column, DataView, Ids, Laid, Outlook, Rows, Tally, beside_unread, not_all,
};
use super::columns::{is_arranged, pattern};
use super::counting;
use super::halted::Halted;
use super::library::answers_of;
use super::query::fields::Known;
use super::query::index::{Refusal, member, part_of, refusal_in};
use super::query::local::LocalFilter;
use super::query::totals::Totals;
use super::query::{given, in_short};
use super::remember::{Scrolled, outlook_of, state_of};
use super::rows;
use super::running::{LargeRead, Reader, Running, Step};
use super::spot::Spot;
use super::words::{Sought, after_unreadable, is_unreadable};
use crate::app::connections::Connections;
use crate::app::following::ended;
use crate::app::workspace::model::{Detail, KindId, Place};
use crate::data_views::layout::{ColumnKey, ColumnLayout};
use crate::data_views::list::List;
use crate::data_views::rows::{DataRow, Marks, More, ReadAt};
use crate::data_views::settings::DisplaySettings;
use crate::dates::SystemTime;
use crate::dates::number;
use crate::tokens::data::{TAKEN_AT_ONCE, TAKEN_BYTES};
use crate::wire;

/// The result of a query on several targets (FS-300).
pub const QUERY_RESULT: KindId = KindId::QUERY_RESULT;

/// What a tab runs.
pub struct Plan {
    /// The query, on the first of the targets. Its parameters are still in it.
    query: Query,
    answers: Answers,
    /// What the query that was written asks to have calculated (FS-047). The history keeps none of
    /// it for such a run, so that a restored tab has none.
    aggregations: Vec<Aggregation>,
}

/// One target, and how far it was read.
pub struct Line {
    pub goal: Goal,
    /// The database that its documents are of; none before it was asked.
    this: Option<DatabaseName>,
    /// Where its connection led then.
    leads: Option<LeadsTo>,
    /// How many of its documents are shown, and how many are of pages that were read whole.
    shown: usize,
    whole: usize,
    /// How many of those that are shown a change left marked.
    marks: Marks,
    /// How many documents were read in all, as the engine counts them for the next page.
    loaded: u64,
    unread: u64,
    unread_coming: u64,
    next: Option<String>,
    more: More,
    first_read_time: Option<String>,
    /// Where the documents of each of its pages begin, and when it was read.
    pages: Vec<(usize, Option<String>)>,
    /// Its last page was read at another time than its first.
    spans_two_times: bool,
    /// What was changed since the first was read, which the pages after it do not hold.
    changes: Changes,
    /// When the page on its way, or the last, was read.
    page_read: ReadAt,
    confirmed: Option<LargeRead>,
    /// It is a part of the run that is on its way, and nothing ended it yet.
    awaited: bool,
    running: Option<Running<PageOutput>>,
    refusal: Refusal,
    pub halted: Option<Halted>,
    /// What was agreed to be read was reached before it (PRD-015).
    pub not_read: bool,
    read: bool,
    asks: Option<LargeRead>,
    /// The query ran on it, so that what is read from now on is no run (FS-055).
    ran: bool,
    /// What tells whether the page on its way, when it is to be recorded, was.
    record: Option<RunRecord>,
    /// Its connection was removed, so nothing is asked of it, and its documents went.
    pub gone: bool,
    /// The same, before its documents went.
    removed: bool,
    /// Why its connection, which was not removed, is not there now (LOC-015): what was read of it
    /// stays, and nothing is asked of it.
    away: Option<String>,
    /// What was read of it before stays, whatever this body has of it, and why.
    kept: Option<Kept>,
    /// What there is of it was read before the last time that all targets were asked.
    before: bool,
    /// A document of it was changed after it was read, and what it is now could not be read
    /// (FS-205).
    unheard: bool,
    /// What is on its way for it is not taken: its documents went while it was read.
    skips: bool,
    /// The places among its documents of those that the local filter lets through, and how many of
    /// them it judged; none while nothing is filtered.
    passes: Option<List<usize>>,
    judged: usize,
    /// How many of those that it lets through were deleted since (FS-205).
    gone_passing: usize,
    totals: Totals,
}

/// Why what was read of a target before is kept when others were asked.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kept {
    /// Another one was read alone.
    Left,
    /// Its connection could not be read.
    Away,
    /// It was refused, stopped, or not read to its end.
    Refused,
}

impl Line {
    fn new(goal: Goal) -> Self {
        Self {
            goal,
            this: None,
            leads: None,
            shown: 0,
            whole: 0,
            loaded: 0,
            unread: 0,
            unread_coming: 0,
            next: None,
            more: More::None,
            first_read_time: None,
            pages: Vec::new(),
            spans_two_times: false,
            changes: Changes::default(),
            page_read: ReadAt::default(),
            marks: Marks::default(),
            confirmed: None,
            awaited: false,
            running: None,
            refusal: Refusal::default(),
            halted: None,
            not_read: false,
            read: false,
            asks: None,
            ran: false,
            record: None,
            gone: false,
            removed: false,
            away: None,
            kept: None,
            before: false,
            unheard: false,
            skips: false,
            passes: None,
            gone_passing: 0,
            judged: 0,
            totals: Totals::default(),
        }
    }

    /// The same target, of which nothing was read.
    fn anew(&self) -> Self {
        Self {
            ran: self.ran,
            gone: self.gone,
            removed: self.removed,
            away: self.away.clone(),
            ..Self::new(self.goal.clone())
        }
    }

    /// Notes whether the page that ended, or is given up, was a run that the history was told of.
    fn note_run(&mut self) {
        if let Some(record) = self.record.take() {
            self.ran |= !matches!(record.now(), Recorded::NotYet | Recorded::NotRun);
        }
    }

    /// How many of its documents are shown, without those that were deleted since.
    #[must_use]
    pub const fn loaded(&self) -> usize {
        self.shown.saturating_sub(self.marks.deleted)
    }

    /// How many rows are of it.
    #[must_use]
    pub const fn rows(&self) -> usize {
        self.shown
    }

    /// How many arrived and cannot be read (SEC-061).
    #[must_use]
    pub const fn unread(&self) -> u64 {
        self.unread.saturating_add(self.unread_coming)
    }

    #[must_use]
    pub const fn more(&self) -> More {
        self.more
    }

    /// Whether a page of it was read to its end.
    #[must_use]
    pub const fn is_read(&self) -> bool {
        self.read
    }

    /// Whether what there is of it is from before the last time that the targets were asked, which
    /// it was not, or in vain, since its connection could not be read.
    #[must_use]
    pub const fn is_before(&self) -> bool {
        self.before
    }

    /// Whether what there is of it can be from before, for whichever reason: it was not read when
    /// the others were, or a document of it was changed and could not be read again (FS-205).
    #[must_use]
    pub const fn is_stale(&self) -> bool {
        self.before || self.unheard
    }

    /// Says again that a changed document could not be read again, where nothing else is said:
    /// what is read beside its documents does not make them good (FS-205).
    fn say_unheard(&mut self) {
        if self.unheard {
            let _ = self.halted.get_or_insert_with(Halted::change_not_read);
        }
    }

    /// Whether something of it is on its way.
    #[must_use]
    pub const fn is_loading(&self) -> bool {
        self.awaited || self.running.is_some()
    }

    /// The places among its rows of those that the local filter lets through; none while nothing is
    /// filtered.
    #[must_use]
    pub const fn passes(&self) -> Option<&List<usize>> {
        self.passes.as_ref()
    }

    /// What was calculated of it (FS-047).
    #[must_use]
    pub const fn totals(&self) -> &Totals {
        &self.totals
    }

    /// Whether its next page can be asked for.
    #[must_use]
    pub const fn has_next(&self) -> bool {
        self.next.is_some() && !self.is_loading() && !self.gone && self.away.is_none()
    }

    /// Whether the page after what it shows is on its way.
    #[must_use]
    pub const fn reads_on(&self) -> bool {
        self.next.is_some() && self.is_loading()
    }

    /// Why its connection cannot be read now, though it was not removed (LOC-015).
    #[must_use]
    pub fn away(&self) -> Option<&str> {
        self.away.as_deref()
    }

    #[must_use]
    pub const fn this(&self) -> Option<&DatabaseName> {
        self.this.as_ref()
    }

    /// The time that its pages after the first are read at; none when they are read as it is now.
    fn time_of_pages(&self) -> Option<String> {
        self.changes.time_of_pages(self.first_read_time.as_ref())
    }

    /// When its first page was read and when its last was, as the server wrote it, once its
    /// documents are of two times (FS-011).
    #[must_use]
    pub fn two_times(&self) -> Option<(&str, &str)> {
        let last = self.pages.last().and_then(|(_, read)| read.as_deref());
        let times = self.first_read_time.as_deref().zip(last);
        times.filter(|_| self.spans_two_times)
    }

    /// Takes in the end of a page whose documents are there.
    fn take_page(&mut self, output: PageOutput) {
        let coming = std::mem::take(&mut self.unread_coming);
        self.unread = self.unread.saturating_add(coming.max(output.unread));
        let read = output.read_time.as_deref();
        if let Some(read) = read.and_then(|it| Timestamp::parse_rfc3339(it).ok()) {
            self.page_read.is(read);
        }
        // A later page can have been asked for without the time of the first.
        let apart = self.read
            && self.first_read_time.is_some()
            && self.time_of_pages().is_none()
            && output.read_time != self.first_read_time;
        self.spans_two_times |= output.spans_two_times || apart;
        self.pages.push((self.whole, output.read_time));
        if !self.read {
            self.first_read_time = output.first_read_time;
        }
        self.read = true;
        self.not_read = false;
        self.whole = self.shown;
        self.loaded = output.loaded;
        self.next = output.next;
        self.more = if output.more_may_follow {
            More::MayExist
        } else {
            More::None
        };
        self.halted = output.error.map(|error| {
            if error.code == wire!("firestore.next_page_unknown") {
                Halted::next_page_unknown()
            } else {
                let next = if is_unreadable(error.code) {
                    after_unreadable()
                } else {
                    tr!(
                        "The server stopped before the end (code {code}). Choose Try again.",
                        code = error.code
                    )
                };
                let what = tr!("Not all of this target was read. What arrived is shown.");
                Halted::stopped_by_server(what, next).with(Refusal::of(&error))
            }
        });
    }

    /// A page of it, or its first, was refused.
    fn refuse(&mut self, error: &Error, refusal: Refusal) {
        let what = self.missing();
        let halted = Halted::refused_query(error, &what, Sought::Page);
        self.halted = Some(halted.with(refusal));
    }

    /// What is not there of it.
    fn missing(&self) -> String {
        if self.shown > self.whole || self.unread_coming > 0 {
            tr!("Not all of this target was read. What arrived is shown.")
        } else if self.read {
            tr!("The next page of this target was not read.")
        } else {
            tr!("This target was not read.")
        }
    }

    /// Whether the server can be asked about it: its database is known, which it is not once its
    /// connection is gone, and its connection can be read.
    const fn can_count(&self) -> bool {
        self.this.is_some() && self.away.is_none()
    }

    fn stop(&mut self) {
        if self.is_loading() {
            self.awaited = false;
            self.running = None;
            self.note_run();
            self.halted = Some(Halted::stopped(self.missing()));
            self.settle_changes();
        }
    }
}

/// That a target was not read when the others were.
fn not_again() -> String {
    tr!("This target was not read again: what is shown is from before.")
}

/// What was read together of all targets. The documents of a target stand together, in the order
/// of the targets.
#[derive(Default)]
struct Body {
    lines: Vec<Line>,
    rows: Rows,
    tally: Tally,
    /// How many documents arrived, those that went again among them.
    arrived: usize,
    /// Which line the target of the running command with this number is.
    asked: Vec<usize>,
    /// Only the fields that the query asks for are read (FS-045).
    in_part: bool,
    /// Of all targets.
    missed: Missed<Spot>,
}

impl Body {
    /// Of which nothing was read, with the columns that `arranged` asks for.
    fn new(lines: Vec<Line>, arranged: &Arranged) -> Self {
        Self {
            lines,
            tally: Tally::anew(arranged.watched()),
            ..Self::default()
        }
    }

    /// Where the documents of the target `line` begin. There are twenty at most.
    fn start(&self, line: usize) -> usize {
        let before = self.lines.iter().take(line);
        before.fold(0, |sum, line| sum.saturating_add(line.shown))
    }

    /// Takes in a part of the target `at`, with what was changed since it was read.
    fn take_part(&mut self, at: usize, json: Option<&Json>, judge: Option<&Judge>) {
        let start = self.start(at);
        let Some(line) = self.lines.get_mut(at) else {
            return;
        };
        if line.skips {
            return;
        }
        // Whatever arrives was sent by then.
        line.ran = true;
        if let Some(refusal) = json.and_then(refusal_in) {
            line.refusal = refusal;
            return;
        }
        // One that is no document counts as one that cannot be read, whatever it is (SEC-061).
        let document = json
            .and_then(|json| member(json, wire!("document")))
            .zip(line.this.as_ref())
            .and_then(|(json, this)| rows::document(&write(json, Style::Compact), this));
        let Some(document) = document else {
            line.unread_coming = line.unread_coming.saturating_add(1);
            return;
        };
        let mut row = rows::row(document, line.goal.way.is_group(), Some(&line.page_read));
        if self.in_part {
            rows::in_part(&mut row);
        }
        let row = line.as_it_is(row, judge);
        self.tally.read(self.arrived, &row, !line.read);
        self.arrived = self.arrived.saturating_add(1);
        line.marks.count(&row);
        self.rows
            .insert(start.saturating_add(line.shown), Arc::new(row));
        line.shown = line.shown.saturating_add(1);
    }

    /// Judges the documents by `filter` that it has not judged yet (FS-053). The conditions on an
    /// ID take every document as one of the collection that the filter is written for.
    fn pass(&mut self, filter: Option<&LocalFilter>) {
        let home = filter.map(|filter| filter.conditions().spot());
        let mut start = 0_usize;
        for line in &mut self.lines {
            let this = line.this.as_ref();
            let passing = filter.zip(this.or_else(|| Some(filter?.conditions().this())));
            let passing = passing.and_then(|(filter, this)| filter.passing(this));
            if let Some((passing, home)) = passing.zip(home) {
                let passes = line.passes.get_or_insert_default();
                let new = self.rows.iter_from(start.saturating_add(line.judged));
                let last = line.shown.saturating_sub(line.judged);
                for (at, row) in (line.judged..).zip(new.take(last)) {
                    let id = row.id.rsplit('/').next().unwrap_or_default();
                    if passing.lets(row, || home.below(id)) {
                        passes.push(at);
                        if row.is_deleted() {
                            line.gone_passing = line.gone_passing.saturating_add(1);
                        }
                    }
                }
            } else {
                line.passes = None;
            }
            line.judged = line.shown;
            start = start.saturating_add(line.shown);
        }
    }

    /// Has every document judged anew.
    fn judge_anew(&mut self) {
        for line in &mut self.lines {
            line.passes = None;
            line.judged = 0;
            line.gone_passing = 0;
        }
    }

    /// Takes the documents of the target `at` from the one numbered `from` on out again.
    fn cut(&mut self, at: usize, from: usize) {
        let start = self.start(at);
        let Some(line) = self.lines.get_mut(at) else {
            return;
        };
        line.unread_coming = 0;
        if line.shown <= from {
            return;
        }
        while line.shown > from {
            line.shown = line.shown.saturating_sub(1);
            let _ = self.rows.remove(start.saturating_add(line.shown));
        }
        self.recount();
    }

    /// Takes over from `before`, the same targets, those that were not read again: their connections
    /// cannot be read, another one was read alone, or they were refused or stopped (FS-012).
    fn keep_away(&mut self, before: &mut Self) {
        let mut keeps = false;
        // The rows of `before` stay where they are, whatever is taken of its lines.
        let mut from = 0_usize;
        for at in 0..self.lines.len() {
            let start = self.start(at);
            let (Some(line), Some(old)) = (self.lines.get_mut(at), before.lines.get_mut(at)) else {
                continue;
            };
            let (first, count) = (from, old.shown);
            from = from.saturating_add(count);
            let stays = match line.kept {
                None => line.away.is_some() && !line.read,
                Some(Kept::Refused) => old.read || old.shown > 0,
                Some(Kept::Left | Kept::Away) => true,
            };
            if !stays {
                continue;
            }
            let taken = std::mem::replace(old, Line::new(old.goal.clone()));
            let come = std::mem::replace(line, taken);
            line.ran |= come.ran;
            if come.kept != Some(Kept::Left) {
                line.before = line.read;
                // Why it was not read is said beside what stays.
                if let Some(mut halted) = come.halted {
                    halted.report.message = if line.read {
                        not_again()
                    } else {
                        line.missing()
                    };
                    line.halted = Some(halted);
                }
            }
            // What came of it before it broke off is a part of what was there.
            for _ in 0..come.shown {
                let _ = self.rows.remove(start);
            }
            let rows = before.rows.iter_from(first).take(count);
            for (number, row) in rows.enumerate() {
                let at = start.saturating_add(number);
                self.rows.insert(at, Arc::clone(row));
            }
            keeps = true;
        }
        if keeps {
            self.recount();
        }
    }

    /// Counts anew what the documents hold: one that went, or is another one now, may have brought
    /// a name or a type.
    fn recount(&mut self) {
        self.judge_anew();
        self.tally = Tally::anew(self.tally.watched().clone());
        for (at, row) in self.rows.iter().enumerate() {
            self.tally.read(at, row, true);
        }
        let mut rows = self.rows.iter();
        for line in &mut self.lines {
            line.marks = Marks::default();
            for row in rows.by_ref().take(line.shown) {
                line.marks.count(row);
            }
        }
        self.arrived = self.rows.len();
    }

    /// Has the columns made that `arranged` asks for beyond the fields at the top.
    fn watch(&mut self, arranged: &Arranged) {
        let rows = self.rows.iter().map(|row| (&**row, true));
        self.tally.watch(&arranged.watched(), rows);
    }
}

/// See the module documentation.
pub struct Several {
    /// None in a restored tab until its query came from the history.
    plan: Option<Rc<Plan>>,
    /// The targets and the layout as the session keeps them; `renote` when the layout changed since.
    noted: Option<Arc<str>>,
    renote: bool,
    /// The entry of the history that holds the query, and what tells it.
    entry: Option<u64>,
    record: Option<RunRecord>,
    /// Its query is not kept anywhere.
    lost: bool,
    fetch: Option<Invocation<query_history::GetOutput>>,
    shown: Body,
    /// What takes the place of `shown` once it is whole (FS-012).
    coming: Option<Body>,
    running: Option<Running<RunManyOutput>>,
    /// The run on its way is one that the history records, and no refresh.
    is_run: bool,
    /// Rows changed since the columns were counted.
    recounts: bool,
    asks: Option<LargeRead>,
    confirmed: Option<LargeRead>,
    /// The targets that were asked last, and how much of each was read anew.
    asked: Vec<(usize, Option<u64>)>,
    /// The only target that was asked last, when not all of them were.
    alone: Option<usize>,
    /// Why nothing was run, or not anew.
    pub halted: Option<Halted>,
    columns: Arc<Vec<Column>>,
    arranged: Arranged,
    /// What is written over the documents that are loaded (FS-053), for the first target whose
    /// database is known: a document that a condition names is one of that collection. It goes with
    /// what is loaded.
    filter: Option<LocalFilter>,
    revision: u64,
    loads: u64,
    behind: bool,
    /// Where the tab was scrolled to when it let go of what it had read (UX-308).
    scrolled: Option<Scrolled>,
}

impl std::fmt::Debug for Several {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("several"))
            .field(wire!("targets"), &self.shown.lines.len())
            .field(wire!("rows"), &self.shown.rows.len())
            .finish_non_exhaustive()
    }
}

/// Whether `view` holds an order or a local filter or shows panels, which the tab of a collection
/// has and that of a result has not.
pub(super) fn is_more_than_columns(view: &SavedViewShown) -> bool {
    let looked = outlook_of(&view.view);
    view.view.filter.is_some() || !looked.sort.is_empty() || looked.view == DataView::Panels
}

/// Whether `view` says what a closed document of the tree shows, which a result has not either.
pub(super) fn has_preview(view: &SavedViewShown) -> bool {
    let columns = outlook_of(&view.view).columns;
    columns.is_some_and(|columns| columns.preview.is_some())
}

impl Arranges for Several {
    fn pattern(&self) -> Option<String> {
        let of = |line: &Line| pattern(line.goal.way.path(), line.goal.way.is_group());
        let (first, others) = self.shown.lines.split_first()?;
        let first = of(first);
        others.iter().all(|line| of(line) == first).then_some(first)
    }

    fn laid(&self) -> Laid<'_> {
        let mut groups = self.shown.lines.iter().map(|line| line.goal.way.is_group());
        let ids = match groups.next() {
            Some(first) if groups.any(|it| it != first) => Ids::Either,
            Some(true) => Ids::Paths,
            _ => Ids::Short,
        };
        let own = self.pattern().is_none();
        Laid::new(&self.columns, &self.arranged, &self.shown.tally, ids, own)
    }

    fn arranged(&mut self) -> &mut Arranged {
        &mut self.arranged
    }

    fn lay(&mut self, layout: Option<ColumnLayout>) {
        self.arranged.set(layout);
        self.renote = true;
        self.shown.watch(&self.arranged);
        if let Some(coming) = &mut self.coming {
            coming.watch(&self.arranged);
        }
        // What was not read has no columns yet.
        if !self.columns.is_empty() {
            self.show();
        }
        self.arranged.arrange(&self.columns);
    }
}

impl Several {
    fn over(plan: Option<Rc<Plan>>, lines: Vec<Line>, arranged: Arranged) -> Self {
        Self {
            plan,
            noted: None,
            renote: true,
            entry: None,
            record: None,
            lost: false,
            fetch: None,
            shown: Body::new(lines, &arranged),
            coming: None,
            running: None,
            is_run: false,
            recounts: false,
            asks: None,
            confirmed: None,
            asked: Vec::new(),
            alone: None,
            halted: None,
            columns: Arc::default(),
            arranged,
            filter: None,
            revision: 0,
            loads: 0,
            behind: false,
            scrolled: None,
        }
    }

    /// `query` on `goals`, of which nothing was asked yet; none without a target that can be.
    pub(super) fn new(query: &Query, answers: Answers, goals: Vec<Goal>) -> Option<Self> {
        let aggregations = query.aggregations.clone();
        let query = Query {
            target: goals.first()?.way.target()?,
            database: None,
            // What is calculated is asked for apart.
            aggregations: Vec::new(),
            ..query.clone()
        };
        let plan = Some(Rc::new(Plan {
            query,
            answers,
            aggregations,
        }));
        let lines = goals.into_iter().map(Line::new).collect();
        let mut tab = Self::over(plan, lines, Arranged::default());
        if tab.pattern().is_some() {
            tab.arranged = Arranged::fresh();
        }
        Some(tab)
    }

    /// What the session kept in `detail` of such a tab.
    pub(super) fn restored(detail: &Detail) -> Self {
        let (goals, layout) = read_kept(detail.view.as_deref());
        let mut arranged = Arranged::default();
        arranged.begin(layout);
        let lines = goals.into_iter().map(Line::new).collect();
        let mut tab = Self::over(None, lines, arranged);
        if let Some(name) = &detail.saved_view {
            tab.be_view(name);
        }
        // What cannot be read stays as it is.
        tab.noted.clone_from(&detail.view);
        tab.renote = false;
        tab.entry = detail.query;
        tab.lost = detail.query.is_none();
        tab
    }

    /// The same query on the same targets, of which nothing was read, for a duplicate.
    pub(super) fn copied(&self) -> Self {
        let lines = self.shown.lines.iter().map(Line::anew).collect();
        Self {
            noted: self.noted.clone(),
            renote: self.renote,
            entry: self.entry,
            record: self.record.clone(),
            lost: self.lost,
            scrolled: self.scrolled,
            filter: self.filter.clone(),
            ..Self::over(self.plan.clone(), lines, self.arranged.copied())
        }
    }

    /// Lets go of what was read. The query and its targets stay.
    pub(super) fn put_away(&mut self) {
        if self.is_loaded() {
            let loads = self.loads.wrapping_add(1);
            let revision = self.revision.wrapping_add(1);
            *self = Self {
                loads,
                revision,
                ..self.copied()
            };
        }
    }

    pub(super) fn is_loaded(&self) -> bool {
        let line = |line: &Line| line.read || line.is_loading() || line.halted.is_some();
        self.running.is_some()
            || self.halted.is_some()
            || self.asks.is_some()
            || !self.shown.rows.is_empty()
            || self.shown.lines.iter().any(line)
    }

    /// The place of the tab: that of its first target.
    pub(super) fn place(&self) -> Option<Place> {
        let spot = self.shown.lines.first()?.goal.spot();
        Some(Place {
            kind: QUERY_RESULT,
            ..spot.place()
        })
    }

    /// The place of its first target that is not of the connection `id`, nor of another one that was
    /// removed.
    pub(super) fn place_without(&self, id: &str, connections: &Connections) -> Option<Place> {
        let mut lines = self.shown.lines.iter();
        let left = lines.find(|line| {
            let of = line.goal.connection.as_str();
            of != id && !line.gone && !line.removed && !connections.is_removed(of)
        });
        Some(Place {
            kind: QUERY_RESULT,
            ..left?.goal.spot().place()
        })
    }

    // ----- the saved views ----------------------------------------------------------------------

    /// What a saved view keeps of it: the columns. The documents stand in the order of the targets,
    /// and none is filtered out.
    pub(super) fn as_view(&self) -> ViewState {
        let columns = self.arranged.layout().map(|layout| ColumnLayout {
            preview: None,
            name_width: None,
            ..layout
        });
        state_of(&Outlook {
            view: DataView::Table,
            columns: columns.filter(is_arranged),
            ..Outlook::default()
        })
    }

    /// Shows the columns of `view`. Whether that is all there is to it.
    pub(super) fn show_view(&mut self, view: &SavedViewShown) -> bool {
        self.arranged.forget_own();
        self.lay(outlook_of(&view.view).columns);
        self.be_view(&view.name);
        !is_more_than_columns(view)
    }

    /// Shows the columns as their pattern's layout says, which is taken over next.
    pub(super) fn leave_view(&mut self) {
        self.arranged.forget_own();
        self.lay(None);
        self.be_no_view();
    }

    // ----- asking -------------------------------------------------------------------------------

    /// Asks for the first page of every target: a new run; or for the same documents again, as far
    /// as they were loaded (FS-012). What is shown stays until those of a refresh have come. A
    /// target on which the query never ran runs now, whatever asks for it (FS-055).
    pub(super) fn read(&mut self, engine: &Reader, connections: &Connections, run: bool) {
        self.confirmed = None;
        self.alone = None;
        self.is_run = run;
        self.send(engine, connections);
    }

    /// Asks for the target `at` alone, as [`Several::read`] asks for all of them: what there is of
    /// the others stays, and nothing is asked of them.
    pub(super) fn read_alone(&mut self, engine: &Reader, connections: &Connections, at: usize) {
        if self.can_read_alone(at) && self.why_not_alone().is_none() {
            self.confirmed = None;
            self.alone = Some(at);
            self.is_run = false;
            self.send(engine, connections);
        }
    }

    /// Asks again for what was declined, stopped or refused: for all targets, or for the only one
    /// that was asked.
    pub(super) fn again(&mut self, engine: &Reader, connections: &Connections) {
        if self.said_of().is_none() {
            self.read(engine, connections, false);
        } else if self.why_not_alone().is_none() {
            self.confirmed = None;
            self.is_run = false;
            self.send(engine, connections);
        }
    }

    /// Why no target can be read by itself now: the page of another one is on its way, may be
    /// billed already, and is not given up for it.
    #[must_use]
    pub fn why_not_alone(&self) -> Option<String> {
        let mut lines = self.shown.lines.iter();
        lines
            .any(|line| line.running.is_some())
            .then(|| tr!("Another target is being read. Wait until that is done."))
    }

    /// Whether the target `at` has nothing to go on from, so that it is asked for anew by itself.
    pub(super) fn begins_anew(&self, at: usize) -> bool {
        let line = self.shown.lines.get(at);
        line.is_some_and(|line| line.this.is_none()) && self.can_read_alone(at)
    }

    /// Whether the target `at` can be read by itself: it was not read, or not when the others were
    /// asked last.
    #[must_use]
    pub fn can_read_alone(&self, at: usize) -> bool {
        let line = self.shown.lines.get(at).filter(|line| {
            let is_open = !line.gone && line.away.is_none() && !line.is_loading();
            is_open && (!line.read || line.is_stale())
        });
        let settled = self.halted.is_none() || self.shown.lines.iter().any(Line::is_read);
        line.is_some()
            && settled
            && self.plan.is_some()
            && !self.is_running()
            && self.asks.is_none()
    }

    fn send(&mut self, engine: &Reader, connections: &Connections) {
        self.running = None;
        self.coming = None;
        self.asks = None;
        self.halted = None;
        self.follow_connections(connections);
        let Some(plan) = self.plan.clone() else {
            return;
        };
        // Each keeps what it says while its pages are read anew.
        for line in &mut self.shown.lines {
            line.stop();
        }
        let mut lines: Vec<Line> = self.shown.lines.iter().map(Line::anew).collect();
        let mut asked = Vec::new();
        self.asked.clear();
        let mut targets = Vec::new();
        let mut never_ran = false;
        for (at, (line, before)) in lines.iter_mut().zip(&self.shown.lines).enumerate() {
            if self.alone.is_some_and(|alone| alone != at) {
                line.kept = Some(Kept::Left);
                continue;
            }
            let project = connections.get(&line.goal.connection);
            if project.is_none() && !line.gone {
                line.kept = Some(Kept::Away);
                line.away = connections.view(&line.goal.connection).err();
            }
            line.this =
                project.and_then(|it| DatabaseName::new(&it.project_id, &line.goal.database));
            line.leads = project.map(LeadsTo::of);
            if line.this.is_some() {
                line.awaited = true;
                never_ran |= !line.ran;
                asked.push(at);
                // What is loaded, a page that broke off in its middle included (FS-012).
                let documents = (!self.is_run).then_some(before.loaded);
                self.asked.push((at, documents));
                targets.push(TargetParams {
                    documents,
                    record_history: (!self.is_run && !line.ran).then_some(true),
                    ..line.goal.params()
                });
            }
        }
        if targets.is_empty() {
            let line = self.alone.and_then(|at| self.shown.lines.get(at));
            let away = line.and_then(|line| connections.view(&line.goal.connection).err());
            let away = away.or_else(|| self.why_not_asked(connections));
            let next = away.unwrap_or_else(|| {
                tr!("None of its connections is there any more. Choose other targets.")
            });
            let what = self.not_run();
            self.halted = Some(Halted::stopped_by_server(what, next));
            return;
        }
        let params = RunManyParams {
            query: write_query(&plan.query, Style::Compact).into(),
            answers: given(&plan.answers),
            targets,
            page_size: engine.page_size(),
            record_history: self.is_run,
        };
        let running = engine.call_confirming::<RunMany>(params, self.confirmed);
        if self.is_run || (never_ran && self.names_no_run()) {
            self.record = running.history();
        }
        self.running = Some(running);
        let body = Body {
            asked,
            in_part: plan.query.projected_fields().is_some(),
            ..Body::new(lines, &self.arranged)
        };
        if self.shown.lines.iter().any(Line::is_read) {
            self.coming = Some(body);
        } else {
            self.replace(body);
        }
    }

    /// Why nothing can be asked of any of the targets now, though not all of them were removed;
    /// none when one of them can be asked.
    pub(super) fn why_not_asked(&self, connections: &Connections) -> Option<String> {
        let lines = || self.shown.lines.iter();
        let there = |line: &Line| connections.get(&line.goal.connection).is_some();
        if lines().any(there) {
            return None;
        }
        let mut left = lines().filter(|line| !connections.is_removed(&line.goal.connection));
        connections.view(&left.next()?.goal.connection).err()
    }

    /// How many targets were asked together last, and the first of them.
    #[must_use]
    pub(super) fn asked_now(&self) -> (usize, Option<usize>) {
        (self.asked.len(), self.asked.first().map(|(at, _)| *at))
    }

    /// Asks before a large read anew when it would not read what it said any more: a target went,
    /// cannot be read now, or is there again, or a page has another size. Nothing is read for that. The question closes when
    /// none of its targets is left. `size` is how many documents a page has.
    pub(super) fn ask_anew(&mut self, connections: &Connections, size: u32) {
        let (Some(asks), Some(plan)) = (self.asks, self.plan.clone()) else {
            return;
        };
        let lines = self.shown.lines.iter().enumerate();
        let about: Vec<(usize, &Line)> = lines
            .filter(|(at, line)| self.alone.is_none_or(|alone| alone == *at) && !line.gone)
            .collect();
        if about.is_empty() {
            self.asks = None;
            self.alone = None;
            self.show();
            return;
        }
        let there: Vec<(usize, &Line)> = about
            .into_iter()
            .filter(|(_, line)| connections.get(&line.goal.connection).is_some())
            .collect();
        let documents = |line: &Line| (!self.is_run).then_some(line.loaded);
        let now: Vec<_> = there
            .iter()
            .map(|(at, line)| (*at, documents(line)))
            .collect();
        // While none of them can be read, the question waits as it is.
        if now.is_empty() {
            return;
        }
        let targets: Vec<TargetParams> = there
            .iter()
            .map(|(_, line)| TargetParams {
                documents: documents(line),
                ..line.goal.params()
            })
            .collect();
        let items = targets_ask(&plan.query, u64::from(size), &targets).total();
        if now == self.asked && items == asks.items {
            return;
        }
        self.asks = Some(LargeRead {
            items,
            up_to: items,
            ..asks
        });
        self.asked = now;
    }

    /// The target that what is said above all of them is about, when that is a single one.
    pub(super) fn said_of(&self) -> Option<&Line> {
        let at = self.alone.filter(|_| self.halted.is_some())?;
        self.shown.lines.get(at)
    }

    /// The target that asks before a large read, when not all of them do together.
    pub(super) fn asking(&self) -> Option<&Line> {
        if let Some(at) = self.alone.filter(|_| self.asks.is_some()) {
            return self.shown.lines.get(at);
        }
        let mut lines = self.shown.lines.iter();
        lines
            .find(|line| line.asks.is_some())
            .filter(|_| self.asks.is_none())
    }

    /// Asks for the next page of the target `at`, or for its first again.
    pub(super) fn more(&mut self, engine: &Reader, at: usize) {
        let line = self.shown.lines.get(at).filter(|line| line.away.is_none());
        let whole = line.map(|line| line.whole);
        let (Some(plan), Some(whole), None) = (self.plan.clone(), whole, &self.running) else {
            return;
        };
        let names_no_run = self.names_no_run();
        // A page that was not read to its end is read anew.
        self.shown.cut(at, whole);
        let Some(line) = self.shown.lines.get_mut(at) else {
            return;
        };
        if line.gone || line.is_loading() || line.this.is_none() {
            return;
        }
        if line.read && line.next.is_none() {
            // Nothing says where the next page begins: the target is read from its first page on.
            let mut anew = line.anew();
            anew.this = line.this.take();
            anew.leads = line.leads.take();
            anew.confirmed = line.confirmed;
            anew.shown = line.shown;
            *line = anew;
            self.shown.cut(at, 0);
        }
        let Some(line) = self.shown.lines.get_mut(at) else {
            return;
        };
        let params = QueryParams {
            connection: line.goal.connection.clone(),
            database: Some(line.goal.database.clone()),
            query: write_query(&plan.query, Style::Compact).into(),
            answers: given(&plan.answers),
            place: line.goal.place(),
            page_size: engine.page_size(),
            loaded: line.loaded,
            read_time: line.time_of_pages().filter(|_| line.next.is_some()),
            after: line.next.clone(),
            // One that the run did not come to runs now.
            record_history: !line.ran,
        };
        line.halted = None;
        line.say_unheard();
        line.asks = None;
        line.skips = false;
        line.refusal = Refusal::default();
        line.page_read = ReadAt::default();
        let running = engine.call_confirming::<RunQuery>(params, line.confirmed);
        line.record = running.history().filter(|_| !line.ran);
        if names_no_run && let Some(record) = &line.record {
            self.record = Some(record.clone());
        }
        line.running = Some(running);
        self.show();
    }

    /// That what was asked for last was not read: of all targets, or of the only one.
    fn not_run(&self) -> String {
        let alone = self.alone.and_then(|at| self.shown.lines.get(at));
        match alone.map(Line::is_read) {
            Some(true) => tr!("One target was not read again: what is shown of it is from before."),
            Some(false) => tr!("One target was not read."),
            None if self.is_read() => {
                tr!("The targets were not read again: what is shown is from before.")
            }
            None => tr!("The query was not run."),
        }
    }

    /// Whether the tab names no entry of the history for its query, and waits for none.
    fn names_no_run(&mut self) -> bool {
        self.follow_record();
        let waits = |it: &RunRecord| it.now() == Recorded::OnItsWay;
        self.entry.is_none() && !self.record.as_ref().is_some_and(waits)
    }

    /// Goes on after the question before a large read, or does not.
    pub(super) fn answer(&mut self, engine: &Reader, connections: &Connections, go_on: bool) {
        if let Some(asks) = self.asks.take() {
            if go_on {
                self.confirmed = Some(asks);
                self.send(engine, connections);
            } else {
                self.halted = Some(Halted::declined(self.not_run()));
            }
            return;
        }
        let at = self.shown.lines.iter().position(|it| it.asks.is_some());
        let Some(at) = at else {
            return;
        };
        if let Some(line) = self.shown.lines.get_mut(at)
            && let Some(asks) = line.asks.take()
        {
            if go_on {
                line.confirmed = Some(asks);
                self.more(engine, at);
            } else {
                line.halted = Some(Halted::declined(line.missing()));
            }
        }
    }

    /// Has the documents of every target counted, or with `written` what the query asks for
    /// calculated: of each what the server says, beside what was read of it (FS-010, FS-047).
    pub(super) fn calculate(&mut self, engine: &Reader, written: bool) {
        let Some(plan) = self.plan.clone() else {
            return;
        };
        let query = if written {
            Query {
                aggregations: plan.aggregations.clone(),
                ..plan.query.clone()
            }
        } else {
            counting::counted(&plan.query)
        };
        if query.aggregations.is_empty() {
            return;
        }
        for line in self.shown.lines.iter_mut().filter(|line| line.can_count()) {
            let asks = (query.clone(), plan.answers.clone());
            let time = line.time_of_pages();
            let spot = line.goal.spot();
            line.totals
                .of_target(engine, &spot, line.goal.place(), asks, time);
        }
        self.show();
    }

    /// Asks again for the totals that did not come.
    pub(super) fn calculate_again(&mut self, engine: &Reader) {
        let lines = self.shown.lines.iter_mut();
        for line in lines.filter(|line| line.can_count() && line.totals.halted().is_some()) {
            let time = line.time_of_pages();
            line.totals.again(engine, &line.goal.spot(), time);
        }
        self.show();
    }

    pub(super) fn stop_totals(&mut self) {
        let lines = self.shown.lines.iter_mut();
        lines.for_each(|line| line.totals.stop());
        self.show();
    }

    pub(super) fn hide_totals(&mut self) {
        let lines = self.shown.lines.iter_mut();
        lines.for_each(|line| line.totals.hide());
        self.show();
    }

    /// Whether the query that was written asks for totals.
    #[must_use]
    pub fn has_totals(&self) -> bool {
        let plan = self.plan.as_ref();
        plan.is_some_and(|plan| !plan.aggregations.is_empty())
    }

    /// Whether totals are on their way, and whether any are shown or were refused.
    #[must_use]
    pub fn totals(&self) -> (bool, bool) {
        let mut lines = self.shown.lines.iter().map(Line::totals);
        let running = lines.clone().any(Totals::is_running);
        (
            running,
            lines.any(|it| it.shown().is_some() || it.halted().is_some()),
        )
    }

    /// Stops every target.
    pub(super) fn stop(&mut self) {
        self.fetch = None;
        if self.running.take().is_some() && self.coming.take().is_some() {
            self.halted = Some(Halted::stopped(self.not_run()));
        }
        for line in &mut self.shown.lines {
            line.stop();
            line.totals.stop();
        }
        self.bound_changes();
        self.show();
    }

    /// Asks this device for the query of a restored tab, and then runs it.
    pub(super) fn load(&mut self, invoker: &Invoker) {
        self.halted = None;
        if let Some(entry) = self.entry {
            let params = query_history::EntryParams { entry };
            self.fetch = Some(invoker.call::<query_history::Get>(params));
        }
    }

    // ----- following ----------------------------------------------------------------------------

    /// The connection `id` was removed.
    pub(super) fn connection_went(&mut self, id: &str) {
        for body in [Some(&mut self.shown), self.coming.as_mut()] {
            let lines = body.into_iter().flat_map(|body| &mut body.lines);
            for line in lines.filter(|line| line.goal.connection == id) {
                line.removed = true;
                self.renote = true;
            }
        }
    }

    /// Takes the documents of a connection that went out, and asks nothing of it any more. Those of
    /// one that is another project's now, or that leads to an emulator and not to the real project
    /// any more, go too: they are not what is there. Those of one that only cannot be read now stay,
    /// since it may come back, and reading them again is billed (LOC-015).
    pub(super) fn follow_connections(&mut self, connections: &Connections) {
        let mut went = false;
        for body in [Some(&mut self.shown), self.coming.as_mut()]
            .into_iter()
            .flatten()
        {
            for at in 0..body.lines.len() {
                let Some(line) = body.lines.get_mut(at) else {
                    continue;
                };
                let id = &line.goal.connection;
                let view = connections.get(id);
                let gone = view.is_none() && (line.removed || connections.is_removed(id));
                line.away = connections.view(id).err().filter(|_| !gone);
                self.renote |= gone != line.removed;
                line.removed = gone;
                let leads = view.map(LeadsTo::of);
                let moved = leads.as_ref().zip(line.leads.as_ref());
                let moved = moved.filter(|(now, was)| now != was);
                let halted = moved.map(|(now, was)| {
                    if now.project() == was.project() {
                        Halted::leads_elsewhere(was, now)
                    } else {
                        Halted::another_project()
                    }
                });
                if (gone && !line.gone) || halted.is_some() {
                    let project = view.filter(|_| halted.is_some());
                    let this = project
                        .and_then(|it| DatabaseName::new(&it.project_id, &line.goal.database));
                    *line = Line {
                        shown: line.shown,
                        gone,
                        removed: gone,
                        this,
                        leads,
                        halted,
                        skips: true,
                        ..Line::new(line.goal.clone())
                    };
                    body.cut(at, 0);
                    went = true;
                } else if !gone {
                    line.gone = false;
                }
            }
        }
        if self.said_of().is_some_and(|line| line.gone) {
            // Its own line says that it went.
            self.halted = None;
            self.alone = None;
        }
        if went {
            self.show();
        }
    }

    /// Takes in what arrived. Whether a request ended.
    pub(super) fn follow(&mut self, engine: &Reader, connections: &Connections) -> bool {
        self.follow_connections(connections);
        self.follow_record();
        self.follow_fetch(engine, connections);
        self.behind = false;
        let judge = self.judge();
        let mut room = (TAKEN_AT_ONCE, TAKEN_BYTES);
        let (mut over, mut changed) = (false, false);
        while let Some(running) = &mut self.running {
            if room.0 == 0 || room.1 == 0 {
                self.behind = true;
                break;
            }
            match running.step() {
                None => break,
                Some(Step::Part(part)) => {
                    room = less(room, part.len());
                    let json = part_of(&part);
                    let body = self.coming.as_mut().unwrap_or(&mut self.shown);
                    let number = json.as_ref().and_then(target_in);
                    let at = number.and_then(|number| body.asked.get(number).copied());
                    // What names no target counts, so that nothing is left out in silence.
                    let json = json.as_ref().filter(|_| at.is_some());
                    body.take_part(at.unwrap_or(0), json, judge.as_ref());
                    changed = true;
                }
                Some(Step::Ended(result)) => {
                    self.running = None;
                    self.take_run(result, judge.as_ref());
                    (over, changed) = (true, true);
                }
            }
        }
        for at in 0..self.shown.lines.len() {
            while let Some(running) = self
                .shown
                .lines
                .get_mut(at)
                .and_then(|line| line.running.as_mut())
            {
                if room.0 == 0 || room.1 == 0 {
                    self.behind = true;
                    break;
                }
                match running.step() {
                    None => break,
                    Some(Step::Part(part)) => {
                        room = less(room, part.len());
                        let json = part_of(&part);
                        self.shown.take_part(at, json.as_ref(), judge.as_ref());
                        changed = true;
                    }
                    Some(Step::Ended(result)) => {
                        self.take_next(at, result, judge.as_ref());
                        (over, changed) = (true, true);
                    }
                }
            }
        }
        for line in &mut self.shown.lines {
            if let Some(this) = &line.this
                && line.totals.follow(this)
            {
                (over, changed) = (true, true);
            }
        }
        if over {
            self.bound_changes();
        }
        if changed {
            self.show();
        }
        over
    }

    /// The page of the target `at` ended.
    fn take_next(&mut self, at: usize, result: Result<PageOutput, Error>, judge: Option<&Judge>) {
        let Some(line) = self.shown.lines.get_mut(at) else {
            return;
        };
        line.running = None;
        line.note_run();
        match result {
            Ok(output) => {
                line.take_page(output);
                line.say_unheard();
            }
            Err(error) => {
                line.asks = LargeRead::of(&error, line.loaded, 0);
                if line.asks.is_none() {
                    let refusal = std::mem::take(&mut line.refusal);
                    line.refuse(&error, refusal);
                }
                line.settle_changes();
                return;
            }
        }
        self.shown.make_good(at, judge);
    }

    /// The run on all targets ended.
    fn take_run(&mut self, result: Result<RunManyOutput, Error>, judge: Option<&Judge>) {
        let anew = self.coming.is_some();
        let body = self.coming.as_mut().unwrap_or(&mut self.shown);
        let output = match result {
            Ok(output) => output,
            Err(error) => {
                self.asks = LargeRead::of(&error, 0, 0);
                if anew {
                    self.coming = None;
                }
                if self.asks.is_some() {
                    self.shown
                        .lines
                        .iter_mut()
                        .for_each(|it| it.awaited = false);
                    return;
                }
                let what = if anew {
                    self.not_run()
                } else {
                    for line in &mut self.shown.lines {
                        line.stop();
                    }
                    tr!("The query was not run to its end.")
                };
                self.halted = Some(Halted::refused_query(&error, &what, Sought::Page));
                return;
            }
        };
        for target in output.targets {
            let line = body.asked.get(target.target);
            let Some(line) = line.and_then(|at| body.lines.get_mut(*at)) else {
                continue;
            };
            line.awaited = false;
            line.ran |= target.recorded;
            // What was asked of a target whose documents went is not what there is of it now.
            if line.skips {
                continue;
            }
            line.not_read = target.not_read;
            if let Some(page) = target.page {
                let error = page.error.as_ref().map(|error| error.code);
                let is_whole = error.is_none_or(|it| it == wire!("firestore.next_page_unknown"));
                line.kept = (!is_whole).then_some(Kept::Refused);
                line.take_page(page);
            } else if let Some(error) = target.error {
                let is_away = error.code == UNKNOWN.as_str();
                line.kept = Some(if is_away { Kept::Away } else { Kept::Refused });
                line.refuse(&error.source, Refusal::of(&error));
            }
            // A document of it was changed while it was read, and what it is now is not known.
            line.say_unheard();
        }
        // Agreeing covers what was asked, and not the pages after it.
        self.confirmed = None;
        for line in &mut body.lines {
            // A target that the answer does not name was not read.
            if line.awaited || line.not_read {
                line.kept = Some(Kept::Refused);
            }
            line.stop();
        }
        for at in 0..body.lines.len() {
            body.make_good(at, judge);
        }
        if let Some(body) = self.coming.take() {
            self.replace(body);
        }
    }

    fn replace(&mut self, mut body: Body) {
        body.keep_away(&mut self.shown);
        self.shown = body;
        self.shown.judge_anew();
        self.renew_filter();
        self.columns = Arc::default();
        self.loads = self.loads.wrapping_add(1);
        self.show();
    }

    /// Makes the filter once there is a database that its conditions can be of, and lets go of one
    /// whose own is another by now.
    fn renew_filter(&mut self) {
        let mut lines = self.shown.lines.iter();
        let home = lines.find_map(|line| Some((line.goal.spot(), line.this.clone()?)));
        let kept = self.filter.take().filter(|filter| {
            let written = filter.conditions();
            home.as_ref()
                .is_none_or(|(spot, this)| written.spot() == spot && written.this() == this)
        });
        self.filter = kept.or_else(|| home.map(|(spot, this)| LocalFilter::new(spot, this)));
    }

    fn show(&mut self) {
        self.shown.pass(self.filter.as_ref());
        let before = self.columns.iter();
        let known: HashMap<_, _> = before.map(|it| (&it.key, it.characters)).collect();
        // A column keeps its width while others are read.
        let wide = |key: &ColumnKey, now: usize| known.get(key).map_or(now, |was| now.max(*was));
        let columns = self.shown.tally.columns(wide);
        if columns != *self.columns {
            self.columns = Arc::new(columns);
            self.arranged.arrange(&self.columns);
        }
        self.revision = self.revision.wrapping_add(1);
    }

    fn follow_record(&mut self) {
        let Some(record) = &self.record else {
            return;
        };
        match record.now() {
            Recorded::NotYet | Recorded::OnItsWay => return,
            Recorded::As(entry) => self.entry = Some(entry),
            Recorded::NotRun => {}
            Recorded::NotKept => self.entry = None,
        }
        self.record = None;
    }

    fn follow_fetch(&mut self, engine: &Reader, connections: &Connections) {
        let Some(result) = self.fetch.as_mut().and_then(ended) else {
            return;
        };
        self.fetch = None;
        let plan = match result {
            Ok(got) => self.plan_of(got),
            Err(error) if error.code() == query_history::NOT_FOUND => None,
            Err(error) => {
                let what = tr!("The query could not be read from the history on this device.");
                self.halted = Some(Halted::refused(&error, &what, Sought::Listing));
                return;
            }
        };
        if let Some(plan) = plan {
            self.plan = Some(Rc::new(plan));
            self.read(engine, connections, true);
        } else {
            self.lost = true;
        }
    }

    /// The query of an entry of the history, when that is of one of the targets: another one was
    /// not run here.
    fn plan_of(&self, got: query_history::GetOutput) -> Option<Plan> {
        let mut query = read_query(got.text.as_bytes()).ok()?;
        let run = &got.run;
        let ran = |line: &&Line| {
            let goal = &line.goal;
            goal.connection == run.connection
                && goal.database == run.database
                && Some(&goal.way) == Way::of(&query.target).as_ref()
        };
        self.shown.lines.iter().find(ran)?;
        query.target = self.shown.lines.first()?.goal.way.target()?;
        query.database = None;
        Some(Plan {
            query,
            answers: answers_of(got.answers),
            aggregations: Vec::new(),
        })
    }

    /// What the session keeps of it beside `detail`, and whether the history has still to say which
    /// entry its query became.
    pub(super) fn noted(&mut self, detail: &Detail) -> (Detail, bool) {
        self.follow_record();
        if std::mem::take(&mut self.renote) {
            // Nothing is kept of a connection that was removed (CON-136).
            let lines = self.lines().iter().filter(|line| !line.removed);
            let goals: Vec<_> = lines.map(|line| line.goal.clone()).collect();
            self.noted = kept(&goals, self.arranged.layout().as_ref()).map(Into::into);
        }
        let detail = Detail {
            query: self.entry,
            view: self.noted.clone(),
            saved_view: self.laid().saved_view().map(str::to_owned),
            ..detail.clone()
        };
        (detail, self.record.is_some())
    }

    /// Notes where the tab, which holds nothing any more, was scrolled to.
    pub(super) fn left_scrolled(&mut self, at: Scrolled) {
        self.scrolled = Some(at);
    }

    /// Where the tab is to be scrolled to, once: when its targets were read again as far as they
    /// are read at first.
    pub(super) fn take_scrolled(&mut self) -> Option<Scrolled> {
        let there = self.is_read() && !self.is_loading();
        there.then(|| self.scrolled.take()).flatten()
    }

    // ----- what is shown ------------------------------------------------------------------------

    #[must_use]
    pub fn lines(&self) -> &[Line] {
        &self.shown.lines
    }

    /// The documents, those of a target together. A copy is made at once.
    #[must_use]
    pub const fn rows(&self) -> &Rows {
        &self.shown.rows
    }

    /// The columns of the documents, as the user arranged them (UX-101).
    #[must_use]
    pub fn laid(&self) -> Laid<'_> {
        Arranges::laid(self)
    }

    /// The local filter; none before anything was asked.
    #[must_use]
    pub const fn filter(&self) -> Option<&LocalFilter> {
        self.filter.as_ref()
    }

    /// Changes the local filter, whose texts are written as `display` says, and shows what passes.
    /// Reads nothing (FS-053).
    pub fn change_filter<T>(
        &mut self,
        how: impl FnOnce(&mut LocalFilter) -> T,
        display: (DisplaySettings, SystemTime),
        edition: Edition,
    ) -> Option<T> {
        let filter = self.filter.as_mut()?;
        let changed = how(filter);
        filter.show_as(display.0, display.1, edition);
        self.shown.judge_anew();
        self.show();
        Some(changed)
    }

    /// How many of the loaded rows are shown, while they are filtered. Those that were deleted
    /// since are not counted as loaded (FS-205).
    #[must_use]
    pub fn filtered(&self) -> Option<String> {
        let gone = self.shown.lines.iter().map(|line| line.gone_passing);
        let shown = gone.fold(self.passed()?, usize::saturating_sub);
        let total = self.shown.rows.len();
        Some(tr!(
            "{shown} of {total} loaded rows",
            shown = number(shown),
            total = number(total.saturating_sub(self.marks().deleted))
        ))
    }

    /// How many rows the local filter lets through; none while nothing is filtered.
    #[must_use]
    pub fn passed(&self) -> Option<usize> {
        let passes = self.shown.lines.iter().filter_map(Line::passes);
        passes
            .map(List::len)
            .reduce(|all, passes| all.saturating_add(passes))
    }

    /// The fields that conditions of the local filter are on and the query did not ask for.
    #[must_use]
    pub fn filter_misses(&self) -> Vec<String> {
        let asked = self
            .plan
            .as_ref()
            .and_then(|plan| plan.query.projected_fields());
        let filter = self.filter.as_ref();
        filter
            .map(|filter| filter.misses(asked))
            .unwrap_or_default()
    }

    /// The fields that have a column, which complete what is typed in the filter.
    #[must_use]
    pub fn known_fields(&self) -> Vec<Known> {
        let columns = self.columns.iter();
        let known = |column: &Column| {
            Some(Known {
                path: column.key.field()?.format(),
                kind: column.kind,
            })
        };
        columns.filter_map(known).collect()
    }

    /// Rises with everything that changes what is shown.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Which load the rows are of: another ends every selection (UX-207).
    #[must_use]
    pub const fn loads(&self) -> u64 {
        self.loads
    }

    /// The target that brought the document at `row`, and the place of the document among its own.
    #[must_use]
    pub fn target_of(&self, row: usize) -> Option<(usize, usize)> {
        let mut left = row;
        for (at, line) in self.shown.lines.iter().enumerate() {
            if left < line.shown {
                return Some((at, left));
            }
            left = left.saturating_sub(line.shown);
        }
        None
    }

    /// Where the document at `row` is: with the target that brought it, and no other (FS-211).
    #[must_use]
    pub fn spot_of(&self, row: usize) -> Option<Spot> {
        let (at, _) = self.target_of(row)?;
        let line = self.shown.lines.get(at)?;
        Some(line.goal.spot_of(self.shown.rows.get(row)?))
    }

    /// The document at `spot`, when it was loaded here: as the last one of the targets that brought
    /// it has it, since two can overlap.
    #[must_use]
    pub fn found(&self, spot: &Spot) -> Option<&DataRow> {
        let all = (0..self.shown.lines.len()).filter_map(|line| self.found_in(line, spot));
        all.max_by_key(|row| rows::changed_at(row))
    }

    /// The document at `spot`, when the target `at` brought it and it was not deleted since.
    pub(super) fn found_in(&self, at: usize, spot: &Spot) -> Option<&DataRow> {
        let place = self.shown.place_in(at, spot)?;
        let row = self.shown.start(at).saturating_add(place);
        let row = self.shown.rows.get(row).map(|row| &**row);
        row.filter(|row| !row.is_deleted())
    }

    /// The database of the document at `spot`, as the target `at` has it, or else any that brought
    /// it.
    pub(super) fn this_at(&self, at: Option<usize>, spot: &Spot) -> Option<DatabaseName> {
        let brought = |at: &usize| self.found_in(*at, spot).is_some();
        let at = at.or_else(|| (0..self.shown.lines.len()).find(brought))?;
        self.shown.lines.get(at)?.this().cloned()
    }

    /// The query has a projection, so that no row is the whole document (FS-045).
    #[must_use]
    pub fn is_partial(&self) -> bool {
        let plan = self.plan.as_ref();
        plan.is_some_and(|plan| plan.query.projected_fields().is_some())
    }

    /// The query whose result it shows; none while it is not known yet.
    #[must_use]
    pub fn query(&self) -> Option<&Query> {
        self.plan.as_ref().map(|plan| &plan.query)
    }

    /// What the query asks, in a few words; none when it asks for everything or is not known yet.
    #[must_use]
    pub fn in_short(&self) -> Option<String> {
        in_short(&self.plan.as_ref()?.query)
    }

    /// The query and what was answered to it; none while a restored tab has not read it.
    #[must_use]
    pub fn asked(&self) -> Option<(&Query, &Answers)> {
        let plan = self.plan.as_ref()?;
        Some((&plan.query, &plan.answers))
    }

    /// Whether something of the tab is on its way.
    #[must_use]
    pub fn is_loading(&self) -> bool {
        self.running.is_some()
            || self.fetch.is_some()
            || self.shown.lines.iter().any(Line::is_loading)
    }

    /// Whether every target is read anew, so that none can be read on.
    #[must_use]
    pub const fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Whether anything was read.
    #[must_use]
    pub fn is_read(&self) -> bool {
        self.shown.lines.iter().any(Line::is_read) || !self.shown.rows.is_empty()
    }

    /// Whether the restored tab has nothing that it could run.
    #[must_use]
    pub fn is_lost(&self) -> bool {
        self.lost || self.shown.lines.is_empty()
    }

    pub(super) const fn is_behind(&self) -> bool {
        self.behind
    }

    /// The question before a large read that waits for an answer, and the target it is about: all
    /// of them when there is none.
    #[must_use]
    pub fn asks(&self) -> Option<(LargeRead, Option<usize>)> {
        let of_line = || {
            let mut lines = self.shown.lines.iter().enumerate();
            lines.find_map(|(at, line)| Some((line.asks?, Some(at))))
        };
        self.asks.map(|asks| (asks, None)).or_else(of_line)
    }

    /// How many documents arrived and cannot be read, of all targets (SEC-061).
    #[must_use]
    pub fn unread(&self) -> u64 {
        let lines = self.shown.lines.iter();
        lines.fold(0, |sum, line| sum.saturating_add(line.unread()))
    }

    /// How many documents are not searched, because they cannot be read (SEC-061).
    #[must_use]
    pub fn unread_beside(&self) -> Option<String> {
        beside_unread(self.unread())
    }

    /// Why nothing is done with everything at once (SEC-061).
    #[must_use]
    pub fn why_not_all(&self) -> Option<String> {
        not_all(self.unread())
    }

    /// How many targets were read, and how many could not be.
    #[must_use]
    pub fn counted(&self) -> (usize, usize) {
        let lines = &self.shown.lines;
        let failed = |line: &&Line| {
            let away = line.away.is_some() && !line.read;
            line.halted.is_some() || line.gone || line.not_read || line.is_stale() || away
        };
        (
            lines
                .iter()
                .filter(|line| line.read && !line.is_stale())
                .count(),
            lines.iter().filter(failed).count(),
        )
    }

    /// What the targets are in the words of a list: how many, and how many databases.
    #[must_use]
    pub fn count(&self) -> String {
        tr!(
            one: "{count} document loaded",
            other: "{count} documents loaded",
            count = self.shown.rows.len().saturating_sub(self.marks().deleted)
        )
    }

    /// The same with whether more may exist, for those who do not see the lines of the targets
    /// (UX-127, UX-128).
    #[must_use]
    pub fn count_and_more(&self) -> String {
        let is_whole = |line: &Line| {
            line.read && line.more == More::None && line.halted.is_none() && !line.gone
        };
        if self.shown.lines.iter().all(is_whole) {
            tr!("{loaded}, all there are", loaded = self.count())
        } else {
            tr!("{loaded}, more may exist", loaded = self.count())
        }
    }

    /// How many targets have totals, once none is waited for any more.
    #[must_use]
    pub fn calculated(&self) -> usize {
        if self.totals().0 {
            return 0;
        }
        let lines = self.shown.lines.iter();
        lines.filter(|line| line.totals.shown().is_some()).count()
    }

    /// How many documents the server counted in all targets, when it did in each (UX-128).
    #[must_use]
    pub fn counted_by_server(&self) -> Option<u64> {
        let lines = &self.shown.lines;
        let counts = lines.iter().map(|line| line.totals.counted()?.parse().ok());
        let sum = |sum: u64, count: Option<u64>| sum.checked_add(count?);
        (!lines.is_empty()).then_some(())?;
        counts.into_iter().try_fold(0, sum)
    }

    /// How many of the loaded rows a change left marked (FS-205).
    #[must_use]
    pub const fn marks(&self) -> Marks {
        self.shown.tally.marks()
    }
}

/// What is left of `room`, in parts and bytes, after a part of `bytes`.
const fn less((parts, room): (usize, usize), bytes: usize) -> (usize, usize) {
    (parts.saturating_sub(1), room.saturating_sub(bytes))
}
