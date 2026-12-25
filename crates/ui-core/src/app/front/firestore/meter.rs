//! What this session cost, as the status bar shows it (PRD-016, PRD-050, FS-144). It is read
//! again when a request has ended, never on a timer.

use firecraft_engine::commands::usage::{GetParams, GetSession, ResetParams, ResetSession};
use firecraft_engine::meter::{Figures, SessionUsage, Tally};
use firecraft_i18n::tr;
use firecraft_model::firestore::Edition;

use super::running::{Reader, Running};
use super::spot::Spot;

/// The meter as last read.
#[derive(Default)]
pub struct Meter {
    usage: SessionUsage,
    running: Option<Running<SessionUsage>>,
    /// A request ended since the last reading.
    due: bool,
}

/// One figure of the meter: what is shown, and what is said for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Figure {
    pub shown: String,
    pub said: String,
}

impl Meter {
    pub(super) const fn note(&mut self) {
        self.due = true;
    }

    pub(super) fn follow(&mut self, engine: &Reader) {
        if let Some(result) = self.running.as_mut().and_then(Running::ended) {
            self.running = None;
            if let Ok(usage) = result {
                self.usage = usage;
            }
        }
        if self.due && self.running.is_none() {
            self.due = false;
            self.running = Some(engine.call::<GetSession>(GetParams {}));
        }
    }

    pub(super) fn reset(&mut self, engine: &Reader, connection: &str) {
        self.running = Some(engine.call::<ResetSession>(ResetParams {
            connection: Some(connection.to_owned()),
        }));
    }

    /// The figures of the database of `spot`, an emulator's or a real project's.
    #[must_use]
    pub fn of_database(&self, spot: &Spot, emulator: bool) -> Figures {
        let mut sum = Figures::default();
        self.usage
            .connections
            .iter()
            .filter(|entry| entry.connection == spot.connection && entry.emulator == emulator)
            .flat_map(|entry| &entry.resources)
            .filter(|resource| resource.database == spot.database)
            .for_each(|resource| sum.add(&resource.figures));
        sum
    }

    /// The figures of the tab named `tab` in that database.
    #[must_use]
    pub fn of_tab(&self, tab: &str, spot: &Spot, emulator: bool) -> Figures {
        let mut sum = Figures::default();
        self.usage
            .tabs
            .iter()
            .filter(|entry| {
                entry.tab.as_str() == tab
                    && entry.connection == spot.connection
                    && entry.database == spot.database
                    && entry.emulator == emulator
            })
            .for_each(|entry| sum.add(&entry.figures));
        sum
    }
}

/// The reads, writes and deletes of `figures`, and apart from them the writes that were refused or
/// whose outcome is not known (FS-141). An estimate carries `~` and is said "about" (FS-142); a
/// figure that is only a lower bound says so. Every count of an Enterprise database is an estimate:
/// Google bills that edition in units (FS-140).
#[must_use]
pub fn words(figures: &Figures, edition: Edition) -> Figure {
    type Part = (fn(&Tally) -> u64, fn(u64) -> String);
    let units = edition == Edition::Enterprise;
    let parts: [Part; 5] = [
        (
            |tally| tally.reads,
            |count| tr!(one: "{count} read", other: "{count} reads", count = count),
        ),
        (
            |tally| tally.writes,
            |count| tr!(one: "{count} write", other: "{count} writes", count = count),
        ),
        (
            |tally| tally.deletes,
            |count| tr!(one: "{count} delete", other: "{count} deletes", count = count),
        ),
        (
            |tally| tally.failed,
            |count| tr!(one: "{count} failed write", other: "{count} failed writes", count = count),
        ),
        (
            |tally| tally.unknown,
            |count| {
                tr!(
                    one: "{count} write with an unknown outcome",
                    other: "{count} writes with an unknown outcome",
                    count = count
                )
            },
        ),
    ];
    let last = parts.len().saturating_sub(1);
    let (mut shown, mut said) = (Vec::new(), Vec::new());
    for (at, (of, name)) in parts.into_iter().enumerate() {
        let (exact, estimated) = (of(&figures.exact), of(&figures.estimated));
        // Reads are always there; the others once there is something to count.
        if at > 0 && exact == 0 && estimated == 0 {
            continue;
        }
        let whole = name(exact.saturating_add(estimated));
        // Whether an unknown write counts is itself not known.
        if estimated == 0 && !units && at != last {
            shown.push(whole.clone());
            said.push(whole);
        } else {
            shown.push(tr!("~{figure}", figure = whole.as_str()));
            said.push(tr!("about {figure}", figure = whole.as_str()));
        }
    }
    let (shown, said) = (shown.join(" · "), said.join(", "));
    if figures.at_least {
        Figure {
            shown: tr!("at least {figures}", figures = shown),
            said: tr!("at least {figures}", figures = said),
        }
    } else {
        Figure { shown, said }
    }
}

/// Why an Enterprise database's counts are not what Google bills (FS-140, KC-506).
#[must_use]
pub fn units_note() -> String {
    tr!(
        "Google bills a database of the Enterprise edition in read and write units. FireCraft counts \
         operations there, not units."
    )
}

/// What is not known of a refused write (FS-141).
#[must_use]
pub fn failed_note() -> String {
    tr!("Google does not document whether a write that it refuses is billed.")
}

/// What there is to say beside `figures`, if anything.
#[must_use]
pub fn notes(figures: &Figures, edition: Edition) -> Vec<String> {
    let units = (edition == Edition::Enterprise).then(units_note);
    let failed = (figures.exact.failed > 0).then(failed_note);
    units.into_iter().chain(failed).collect()
}

#[cfg(test)]
mod tests {
    use firecraft_testkit::covers;

    use super::*;

    #[test]
    fn failed_and_unknown_writes_are_said_apart_from_the_writes() {
        covers!("FS-141");
        let mut figures = Figures {
            exact: Tally {
                reads: 3,
                writes: 2,
                deletes: 1,
                failed: 1,
                unknown: 2,
            },
            ..Figures::default()
        };
        let said = words(&figures, Edition::Standard);
        assert_eq!(
            said.shown,
            "3 reads · 2 writes · 1 delete · 1 failed write · \
             ~2 writes with an unknown outcome"
        );
        assert_eq!(notes(&figures, Edition::Standard), [failed_note()]);
        figures.exact.failed = 0;
        assert!(notes(&figures, Edition::Standard).is_empty());
    }

    #[test]
    fn an_enterprise_database_is_counted_in_operations_that_are_marked() {
        covers!("FS-140");
        let mut figures = Figures::default();
        figures.exact.reads = 3;
        figures.exact.writes = 1;
        let said = words(&figures, Edition::Enterprise);
        assert_eq!(said.shown, "~3 reads · ~1 write");
        assert_eq!(said.said, "about 3 reads, about 1 write");
        assert_eq!(notes(&figures, Edition::Enterprise), [units_note()]);
        assert_eq!(
            words(&figures, Edition::Standard).shown,
            "3 reads · 1 write"
        );
    }
}
