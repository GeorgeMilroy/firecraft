//! The usage history (PRD-051 to PRD-053): what FireCraft counted on this device, by day,
//! database, source and path. It is read from the saved data alone: looking at it asks nothing of
//! Google.

use firecraft_engine::commands::usage_history::{
    ConnectionHistory, DayTotals, Get, GetOutput, GetParams, NOT_IN_PERIOD, Period, Source, Totals,
};
use firecraft_engine::meter::{Figures, Tally};
use firecraft_engine::{Changes, Invocation, Invoker};
use firecraft_i18n::tr;
use firecraft_model::firestore::Edition;

use super::firestore::Firestore;
use super::firestore::meter::{failed_note, units_note};
use super::firestore::spot::Spot;
use crate::app::connections::Connections;
use crate::app::following::ended;
use crate::app::view::{Load, report};
use crate::data_views::value::inert;
use crate::wire;

/// The periods, in the order they are offered.
pub const PERIODS: [Period; 4] = [
    Period::Today,
    Period::Yesterday,
    Period::Last7Days,
    Period::Last30Days,
];

#[must_use]
pub fn period_name(period: Period) -> String {
    match period {
        Period::Today => tr!("Today"),
        Period::Yesterday => tr!("Yesterday"),
        Period::Last7Days => tr!("Last 7 days"),
        Period::Last30Days => tr!("Last 30 days"),
    }
}

/// What the counts are broken down by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum By {
    #[default]
    Day,
    Database,
    Source,
    Path,
}

impl By {
    pub const ALL: [Self; 4] = [Self::Day, Self::Database, Self::Source, Self::Path];

    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Day => tr!("Days"),
            Self::Database => tr!("Databases"),
            Self::Source => tr!("Sources"),
            Self::Path => tr!("Paths"),
        }
    }
}

/// What the view was asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub period: Period,
    /// The connection, by its ID; none for all.
    pub connection: Option<String>,
    /// One day of the period, as the history names it; none for all.
    pub day: Option<String>,
    pub by: By,
}

impl Default for Asked {
    fn default() -> Self {
        Self {
            period: Period::Last7Days,
            connection: None,
            day: None,
            by: By::Day,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UsageDeed {
    Period(Period),
    Connection(Option<String>),
    Day(Option<String>),
    By(By),
    /// Shows one day by its paths.
    OpenDay(String),
    ReadAgain,
    /// Says what the counters count, in place of the counts, or shows the counts again.
    Explain(bool),
}

/// See the module documentation.
#[derive(Default)]
pub struct Usage {
    asked: Asked,
    list: Option<Load<GetOutput>>,
    running: Option<Invocation<GetOutput>>,
    stale: bool,
    revision: u64,
    pub explained: bool,
}

impl std::fmt::Debug for Usage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(wire!("usage"))
            .field(wire!("period"), &self.asked.period)
            .finish_non_exhaustive()
    }
}

impl Usage {
    #[must_use]
    pub const fn asked(&self) -> &Asked {
        &self.asked
    }

    /// The counts, once they were asked for.
    #[must_use]
    pub const fn list(&self) -> Option<&Load<GetOutput>> {
        self.list.as_ref()
    }

    /// Another number whenever the counts, or what they are broken down by, are others.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    pub(super) fn perform(&mut self, deed: UsageDeed) {
        let before = self.asked.clone();
        match deed {
            UsageDeed::Period(period) => {
                self.asked.period = period;
                self.asked.day = None;
            }
            UsageDeed::Connection(connection) => self.asked.connection = connection,
            UsageDeed::Day(day) => self.asked.day = day,
            UsageDeed::By(by) => self.asked.by = by,
            UsageDeed::OpenDay(day) => {
                self.asked.day = Some(day);
                self.asked.by = By::Path;
            }
            UsageDeed::ReadAgain => self.ask_again(),
            UsageDeed::Explain(explained) => self.explained = explained,
        }
        if self.asked == before {
            return;
        }
        self.revision = self.revision.wrapping_add(1);
        let same = Asked {
            by: before.by,
            ..self.asked.clone()
        };
        if same != before {
            self.ask_again();
        }
    }

    /// What is on its way answers an earlier question.
    fn ask_again(&mut self) {
        if let Some(running) = self.running.take() {
            running.cancel();
        }
        if let Some(Load::Failed(_)) = &self.list {
            self.list = None;
        }
        self.stale = true;
    }

    /// Reads the counts while the view is `shown`: when it opens, and when what they stand for
    /// changed. Those that a request adds meanwhile are there when they are read again.
    pub(super) fn follow(&mut self, engine: &Invoker, changes: &Changes, shown: bool) {
        let there = &changes.connections;
        self.stale |= changes.settings
            || changes.store
            || changes.retention
            || changes.erased
            || !changes.cleared.is_empty()
            || !there.went.is_empty()
            || there.reloaded;
        if let Some(result) = self.running.as_mut().and_then(ended) {
            self.running = None;
            self.revision = self.revision.wrapping_add(1);
            self.list = Some(match result {
                Ok(output) => Load::Ready(output),
                // The day went out of the period at midnight.
                Err(error) if error.code() == NOT_IN_PERIOD => {
                    self.asked.day = None;
                    self.stale = true;
                    Load::Loading
                }
                Err(error) => {
                    Load::Failed(report(&error, &tr!("The usage history could not be read.")))
                }
            });
        }
        if !shown {
            // It is read anew when it is opened again.
            self.stale = true;
            return;
        }
        if self.stale && self.running.is_none() {
            self.stale = false;
            self.list.get_or_insert(Load::Loading);
            self.running = Some(engine.call::<Get>(GetParams {
                period: self.asked.period,
                connection: self.asked.connection.clone(),
                day: self.asked.day.clone(),
            }));
        }
    }

    /// The rows of the counts, as they are broken down now.
    #[must_use]
    pub fn rows(&self, connections: &Connections, firestore: &Firestore) -> Vec<Row> {
        let Some(output) = self.list.as_ref().and_then(Load::ready) else {
            return Vec::new();
        };
        if self.asked.by == By::Day {
            return days(output, firestore);
        }
        let mut rows = Vec::new();
        for of in &output.connections {
            let name = connection_name(&of.connection, connections);
            for resource in &of.resources {
                let row = Row {
                    connection: name.clone(),
                    database: inert(&resource.resource).0,
                    emulator: of.emulator,
                    edition: edition(of, &resource.resource, firestore),
                    ..Row::default()
                };
                match self.asked.by {
                    By::Day | By::Database => rows.push(Row {
                        totals: resource.totals,
                        ..row
                    }),
                    By::Source => rows.extend(resource.sources.iter().map(|it| Row {
                        source: source_name(it.source),
                        totals: it.totals,
                        ..row.clone()
                    })),
                    By::Path => rows.extend(resource.paths.iter().map(|it| Row {
                        path: path_name(it.path.as_deref(), it.collection_group),
                        source: source_name(it.source),
                        totals: it.totals,
                        ..row.clone()
                    })),
                }
            }
        }
        // What costs most comes first.
        rows.sort_by_key(|row| std::cmp::Reverse(row.weight()));
        rows
    }

    /// The counts of all rows: those of real projects, then those of emulators, each with the
    /// edition it is said for. None for a kind without any.
    #[must_use]
    pub fn sums(&self, firestore: &Firestore) -> [Option<(Figures, Edition)>; 2] {
        let Some(output) = self.list.as_ref().and_then(Load::ready) else {
            return [None, None];
        };
        let edition = units(output, firestore);
        let of =
            |totals: &Totals, edition| (!totals.is_zero()).then(|| (figures_of(totals), edition));
        [
            of(&output.billed, edition),
            of(&output.emulator, Edition::Standard),
        ]
    }

    /// What has to be known to read these counts, before them.
    #[must_use]
    pub fn notes(&self) -> Vec<String> {
        let Some(output) = self.list.as_ref().and_then(Load::ready) else {
            return Vec::new();
        };
        let session = output.session_only.then(|| {
            tr!(
                "The saved history is not open here. These are the counts of this session alone, \
                 and they are not kept."
            )
        });
        let longer = output.longer_than_kept.then(|| {
            tr!(
                one: "The history keeps {count} day. Older counts are gone.",
                other: "The history keeps {count} days. Older counts are gone.",
                count = output.kept_days
            )
        });
        session.into_iter().chain(longer).collect()
    }
}

/// One line of the view.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Row {
    pub day: String,
    pub path: String,
    pub source: String,
    pub connection: String,
    pub database: String,
    /// The requests were an emulator's: they are not billed (FS-144).
    pub emulator: bool,
    pub edition: Edition,
    pub totals: Totals,
}

impl Row {
    const fn weight(&self) -> u64 {
        let sum = self.totals.reads.saturating_add(self.totals.writes);
        sum.saturating_add(self.totals.deletes)
    }

    /// Whose requests these were.
    #[must_use]
    pub fn whose(&self) -> String {
        if self.emulator {
            tr!("Emulator, not billed")
        } else {
            tr!("Google project")
        }
    }

    /// What the reads are made of, where a part of them is counted and a part estimated (FS-142);
    /// none where the count itself says all.
    #[must_use]
    pub fn reads_in_parts(&self) -> Option<String> {
        let estimated = self.totals.estimated_reads;
        let exact = self.totals.reads.saturating_sub(estimated);
        if estimated == 0 || exact == 0 || self.edition == Edition::Enterprise {
            return None;
        }
        let reads = |count: u64| tr!(one: "{count} read", other: "{count} reads", count = count);
        let estimated = tr!("~{figure}", figure = reads(estimated));
        Some(tr!(
            "{exact} counted, and {estimated} estimated for counts, sums, averages and documents \
             that were not there",
            exact = reads(exact),
            estimated = estimated
        ))
    }

    /// The five counts: what is shown, and what is said for it. What is not exact is marked.
    #[must_use]
    pub fn counts(&self) -> [(String, String); 5] {
        let units = self.edition == Edition::Enterprise;
        let of = |count: u64, about: bool| {
            let shown = count.to_string();
            if count == 0 || !(about || units) {
                return (shown.clone(), shown);
            }
            let said = tr!("about {figure}", figure = shown.as_str());
            (tr!("~{figure}", figure = shown.as_str()), said)
        };
        let totals = &self.totals;
        let mut reads = of(totals.reads, totals.estimated_reads > 0);
        if totals.at_least {
            reads = (
                tr!("at least {figures}", figures = reads.0),
                tr!("at least {figures}", figures = reads.1),
            );
        }
        [
            reads,
            of(totals.writes, false),
            of(totals.deletes, false),
            of(totals.failed, false),
            of(totals.unknown, true),
        ]
    }
}

/// The days of the period, or the one that was chosen, so that the lines are what the total below
/// them is of. A day on which emulators were asked as well has a line for each. One database of the
/// Enterprise edition makes the counts of its own days estimates, and of no other.
fn days(output: &GetOutput, firestore: &Firestore) -> Vec<Row> {
    let mut rows = Vec::new();
    let chosen = |day: &&DayTotals| output.day.as_ref().is_none_or(|it| *it == day.day);
    for day in output.days.iter().filter(chosen) {
        let units = day.databases.iter().any(|it| {
            let spot = Spot::database(&it.connection, &it.resource);
            firestore.edition(&spot) == Edition::Enterprise
        });
        let edition = if units {
            Edition::Enterprise
        } else {
            Edition::Standard
        };
        let row = |emulator: bool, totals: Totals| Row {
            day: day.day.clone(),
            emulator,
            edition: if emulator { Edition::Standard } else { edition },
            totals,
            ..Row::default()
        };
        if !day.billed.is_zero() || day.emulator.is_zero() {
            rows.push(row(false, day.billed));
        }
        if !day.emulator.is_zero() {
            rows.push(row(true, day.emulator));
        }
    }
    rows
}

/// The edition that the counts of all real projects are said for: one database of the Enterprise
/// edition among them makes them an estimate.
fn units(output: &GetOutput, firestore: &Firestore) -> Edition {
    let mut resources = (output.connections.iter())
        .flat_map(|of| of.resources.iter().map(move |it| (of, &it.resource)));
    if resources.any(|(of, it)| edition(of, it, firestore) == Edition::Enterprise) {
        Edition::Enterprise
    } else {
        Edition::Standard
    }
}

fn connection_name(id: &str, connections: &Connections) -> String {
    connections.known(id).map_or_else(
        || {
            if connections.unread(id).is_some() {
                tr!("A connection that cannot be read, or was removed")
            } else {
                tr!("A connection that was removed")
            }
        },
        |view| inert(&view.name).0,
    )
}

/// The edition, as far as this session listed the databases of the connection.
fn edition(of: &ConnectionHistory, database: &str, firestore: &Firestore) -> Edition {
    if of.emulator {
        return Edition::Standard;
    }
    firestore.edition(&Spot::database(&of.connection, database))
}

#[must_use]
pub fn source_name(source: Source) -> String {
    match source {
        Source::Interactive => tr!("Interface or command line"),
        Source::Job => tr!("A job"),
        Source::Script => tr!("A script or automation"),
    }
}

fn path_name(path: Option<&str>, group: bool) -> String {
    match path {
        None => tr!("Other paths"),
        Some("") => tr!("The database itself"),
        Some(path) if group => tr!("{path} (collection group)", path = inert(path).0),
        Some(path) => inert(path).0,
    }
}

/// `totals` as the meter counts them.
#[must_use]
pub fn figures_of(totals: &Totals) -> Figures {
    Figures {
        exact: Tally {
            reads: totals.reads.saturating_sub(totals.estimated_reads),
            writes: totals.writes,
            deletes: totals.deletes,
            failed: totals.failed,
            unknown: totals.unknown,
        },
        estimated: Tally {
            reads: totals.estimated_reads,
            ..Tally::default()
        },
        at_least: totals.at_least,
    }
}

/// Whose counts these are, in a line that stays in view.
#[must_use]
pub fn whose_words() -> String {
    tr!(
        "FireCraft counted these requests itself. They are not Google's figures, and the bill can \
         differ."
    )
}

/// What each counter counts, and what none of them sees (PRD-053): a name and what is said of it.
#[must_use]
pub fn explanations(web: bool) -> Vec<(String, String)> {
    let lost = if web {
        tr!(
            "The counts are saved once a minute. What was counted in the last minute is lost when \
             the tab is closed."
        )
    } else {
        tr!(
            "The counts are saved once a minute and when FireCraft closes. A crash loses those of \
             the last minute at most."
        )
    };
    vec![
        (
            tr!("What is not seen"),
            tr!(
                "Only the requests of FireCraft on this device are counted. What the Firebase \
                 console, your apps, other programs or FireCraft on another device do in the same \
                 project is not."
            ),
        ),
        (
            tr!("Reads"),
            tr!(
                "Each document that Firestore returned, each one that an offset skipped, each \
                 request for the names of collections, and one for a query that found nothing."
            ),
        ),
        (
            tr!("Writes"),
            tr!("Each document that was created or updated, also when the update changed nothing."),
        ),
        (
            tr!("Deletes"),
            tr!("Each document that was deleted, also when there was no such document."),
        ),
        (
            tr!("Failed"),
            tr!(
                "Writes and deletes that were refused. They are in no other count. {unknown}",
                unknown = failed_note()
            ),
        ),
        (
            tr!("Unknown"),
            tr!(
                "Writes and deletes whose answer did not arrive, so that they may have been made or \
                 not. They are in no other count."
            ),
        ),
        (
            tr!("Estimates (~)"),
            tr!(
                "Google bills counts, sums and averages by the index entries they read, which \
                 FireCraft cannot see, and does not document whether asking for a document that \
                 does not exist is billed. These reads are estimated."
            ),
        ),
        (
            tr!("At least"),
            tr!(
                "A query with ranges on several fields is also billed for the index entries it \
                 read. FireCraft cannot see them, so the reads are at least those shown."
            ),
        ),
        (tr!("Enterprise edition"), units_note()),
        (
            tr!("Emulators"),
            tr!("Requests to an emulator are counted in the same way, apart, and are not billed."),
        ),
        (
            tr!("Paths"),
            tr!(
                "The history keeps {most} paths a day for each database. Requests for further \
                 ones are counted together as other paths.",
                most = PATHS_A_DAY
            ),
        ),
        (
            tr!("Days"),
            tr!(
                "A day runs from midnight to midnight in the time zone of the settings. {lost}",
                lost = lost
            ),
        ),
    ]
}

/// How many paths the engine keeps of a day (PRD-052).
const PATHS_A_DAY: usize = firecraft_engine::commands::usage_history::PATHS_A_DAY;

#[cfg(test)]
mod tests {
    use firecraft_testkit::covers;

    use super::*;
    use crate::app::connections::Listed;

    #[test]
    fn a_count_that_is_not_exact_is_marked_and_said() {
        covers!("FS-141", "FS-142");
        let row = Row {
            totals: Totals {
                reads: 12,
                writes: 1,
                estimated_reads: 2,
                at_least: true,
                unknown: 3,
                ..Totals::default()
            },
            ..Row::default()
        };
        let [reads, writes, deletes, failed, unknown] = row.counts();
        assert_eq!(reads.0, "at least ~12");
        assert_eq!(reads.1, "at least about 12");
        assert_eq!([&*writes.0, &*deletes.0, &*failed.0], ["1", "0", "0"]);
        assert_eq!(unknown.0, "~3");
        let parts = row.reads_in_parts().unwrap();
        assert!(parts.starts_with("10 reads counted, and ~2 reads estimated"));
        // Of one kind alone, the count says it.
        for estimated_reads in [0, 12] {
            let totals = Totals {
                estimated_reads,
                ..row.totals
            };
            let row = Row {
                totals,
                ..row.clone()
            };
            assert!(row.reads_in_parts().is_none());
        }
        let row = Row {
            edition: Edition::Enterprise,
            ..row
        };
        assert_eq!(row.counts()[1].0, "~1");
        assert!(row.reads_in_parts().is_none());
    }

    #[test]
    fn every_counter_is_explained_and_what_none_sees_comes_first() {
        covers!("PRD-053");
        for web in [false, true] {
            let said = explanations(web);
            assert!(said[0].1.contains("Firebase console"));
            let names: Vec<_> = said.iter().map(|(name, _)| name.as_str()).collect();
            for name in ["Reads", "Writes", "Deletes", "Failed", "Unknown"] {
                assert!(names.contains(&name), "{name}");
            }
            assert!(said.iter().any(|(_, text)| text.contains("last minute")));
        }
        assert!(whose_words().contains("not Google's"));
    }

    #[test]
    fn a_connection_that_only_cannot_be_read_is_not_said_to_be_removed() {
        covers!("LOC-015");
        let name = |connections: &Connections| connection_name("c1", connections);
        let mut connections = Connections::default();
        connections.give(Listed::default());
        assert_eq!(name(&connections), "A connection that was removed");
        connections.give(Listed {
            unreadable: 1,
            ..Listed::default()
        });
        let unread = "A connection that cannot be read, or was removed";
        assert_eq!(name(&connections), unread);
    }

    #[test]
    fn a_path_a_group_and_the_rest_are_told_apart() {
        covers!("PRD-052");
        assert_eq!(path_name(Some("users"), false), "users");
        assert_eq!(path_name(Some("users"), true), "users (collection group)");
        assert_eq!(path_name(None, false), "Other paths");
        assert_eq!(path_name(Some(""), false), "The database itself");
    }
}
