//! What this session cost, as the status bar shows it (PRD-016, PRD-050, FS-144). It is read
//! again when a request has ended, never on a timer.

use firecraft_engine::Invoker;
use firecraft_engine::commands::usage::{GetParams, GetSession, ResetParams, ResetSession};
use firecraft_engine::meter::{Figures, SessionUsage, Tally};
use firecraft_i18n::tr;

use super::running::Running;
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

    pub(super) fn follow(&mut self, engine: &Invoker) {
        if let Some(result) = self.running.as_mut().and_then(Running::ended) {
            self.running = None;
            if let Ok(usage) = result {
                self.usage = usage;
            }
        }
        if self.due && self.running.is_none() {
            self.due = false;
            self.running = Some(Running::new(engine.call::<GetSession>(GetParams {})));
        }
    }

    pub(super) fn reset(&mut self, engine: &Invoker, connection: &str) {
        self.running = Some(Running::new(engine.call::<ResetSession>(ResetParams {
            connection: Some(connection.to_owned()),
        })));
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

/// The reads, writes and deletes of `figures`. An estimate carries `~` and is said "about"
/// (FS-142); a figure that is only a lower bound says so.
#[must_use]
pub fn words(figures: &Figures) -> Figure {
    type Part = (fn(&Tally) -> u64, fn(u64) -> String);
    let parts: [Part; 3] = [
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
    ];
    let (mut shown, mut said) = (Vec::new(), Vec::new());
    for (at, (of, name)) in parts.into_iter().enumerate() {
        let (exact, estimated) = (of(&figures.exact), of(&figures.estimated));
        // Reads are always there; the others once there is something to count.
        if at > 0 && exact == 0 && estimated == 0 {
            continue;
        }
        let whole = name(exact.saturating_add(estimated));
        if estimated == 0 {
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
