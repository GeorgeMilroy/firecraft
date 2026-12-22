//! The command palette (UX-025, UX-316): its groups, what was used in this session, and the names
//! of databases and collections that listings saw, which are read on this device without a request.
//! A toolkit's crate gives the entries, which are the actions it offers elsewhere too.

use std::collections::{BTreeSet, HashSet};

use firecraft_engine::commands::known_names::{List, ListOutput, ListParams};
use firecraft_engine::commands::query_history;
use firecraft_engine::connections::view::ConnectionView;
use firecraft_engine::{Invocation, Invoker};
use firecraft_i18n::tr;

use crate::app::following::{all_ended, ended};
use crate::app::front::firestore::library::Run;
use crate::app::front::firestore::spot::Spot;
use crate::app::palette::in_order;
use crate::icons::Icon;
use crate::tokens::palette::{RECENT, RUNS};

/// The groups of entries, in the order they are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Recent,
    Commands,
    GoTo,
    Saved,
    Runs,
    Utilities,
}

impl Group {
    pub const ALL: [Self; 6] = [
        Self::Recent,
        Self::Commands,
        Self::GoTo,
        Self::Saved,
        Self::Runs,
        Self::Utilities,
    ];

    #[must_use]
    pub fn title(self) -> String {
        match self {
            Self::Recent => tr!("Recent"),
            Self::Commands => tr!("Commands"),
            Self::GoTo => tr!("Go to"),
            Self::Saved => tr!("Saved queries"),
            Self::Runs => tr!("Query history"),
            Self::Utilities => tr!("Utilities"),
        }
    }

    /// The character that, typed first, keeps the search to the group.
    #[must_use]
    pub const fn mark(self) -> char {
        match self {
            Self::Recent => '#',
            Self::Commands => '>',
            Self::GoTo => '@',
            Self::Saved => '*',
            Self::Runs => '~',
            Self::Utilities => '!',
        }
    }
}

/// Something the palette offers, with `act` for what choosing it does.
#[derive(Clone, Debug)]
pub struct Entry<A> {
    /// What it is remembered by: the same for the same thing each time the entries are made.
    pub id: String,
    pub group: Group,
    pub title: String,
    /// What it is, or where.
    pub detail: String,
    pub icon: Icon,
    /// The keys that do the same, as they are written.
    pub shortcut: Option<String>,
    pub act: A,
}

/// Which names were asked for: those of the databases of a connection, or those of the
/// collections of one of its databases, that begin with a text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Asked {
    connection: String,
    database: Option<String>,
    prefix: String,
}

/// What the palette keeps between two openings, and the names it read since the last one.
#[derive(Default)]
pub struct Palette {
    /// The entries used in this session, the last one first.
    recent: Vec<String>,
    names: BTreeSet<(String, String, String)>,
    asked: HashSet<Asked>,
    reading: Vec<(Asked, Invocation<ListOutput>)>,
    /// The answers that held only the first of the names there are.
    cut: HashSet<Asked>,
    failed: bool,
    /// The last runs of every connection, the newest first.
    runs: Vec<Run>,
    reading_runs: Option<Invocation<query_history::ListOutput>>,
}

impl Palette {
    pub fn remember(&mut self, id: &str) {
        self.recent.retain(|used| used != id);
        self.recent.insert(0, id.to_owned());
        self.recent.truncate(RECENT);
    }

    /// The entries that `query` finds, in their groups: all of them, or those of `scope`.
    #[must_use]
    pub fn found<A>(
        &self,
        entries: Vec<Entry<A>>,
        query: &str,
        scope: Option<Group>,
    ) -> Vec<(Group, Vec<Entry<A>>)> {
        let recency = |entry: &Entry<A>| self.recent.iter().position(|used| *used == entry.id);
        let mut groups: Vec<(Group, Vec<Entry<A>>)> =
            Group::ALL.map(|group| (group, Vec::new())).into();
        for entry in in_order(
            entries,
            query,
            |entry| (&entry.title, &entry.detail),
            recency,
        ) {
            // Kept to its own group, an entry is there whether it was used or not.
            let own = scope.is_some_and(|scope| scope != Group::Recent);
            let group = if !own && recency(&entry).is_some() {
                Group::Recent
            } else {
                entry.group
            };
            if let Some((_, members)) = groups.iter_mut().find(|(other, _)| *other == group) {
                members.push(entry);
            }
        }
        groups.retain(|(group, members)| {
            !members.is_empty() && scope.is_none_or(|scope| scope == *group)
        });
        groups
    }

    /// The databases and collections seen, by connection.
    pub fn names(&self) -> impl Iterator<Item = Spot> + '_ {
        self.names.iter().map(|(connection, database, path)| {
            let spot = Spot::database(connection, database);
            if path.is_empty() { spot } else { spot.at(path) }
        })
    }

    /// The last runs, the newest first.
    #[must_use]
    pub fn runs(&self) -> &[Run] {
        &self.runs
    }

    /// What there is to say of the names shown.
    #[must_use]
    pub fn note(&self) -> Option<String> {
        if self.failed {
            return Some(tr!(
                "Some names of databases and collections could not be read on this device."
            ));
        }
        (!self.cut.is_empty()).then(|| {
            tr!(
                "Not every known collection is listed. Type the beginning of a name to find the \
                 others."
            )
        })
    }

    /// Reads the names again, since listings may have seen others. Nothing is requested.
    pub(super) fn open(&mut self, engine: &Invoker, connections: &[ConnectionView]) {
        for (_, reading) in self.reading.drain(..) {
            reading.cancel();
        }
        self.names.clear();
        self.asked.clear();
        self.cut.clear();
        self.failed = false;
        self.runs.clear();
        self.reading_runs = Some(
            engine.call::<query_history::List>(query_history::ListParams {
                limit: Some(RUNS),
                ..Default::default()
            }),
        );
        for view in connections {
            self.ask(engine, &view.id, None, "");
            self.ask(engine, &view.id, Some(&view.default_database), "");
        }
    }

    /// Asks for the names that begin with `query` where not all were given.
    pub(super) fn search(&mut self, engine: &Invoker, query: &str) {
        let query = query.trim();
        if query.is_empty() {
            return;
        }
        let cut: Vec<Asked> = self
            .cut
            .iter()
            .filter(|asked| query.starts_with(&asked.prefix))
            .cloned()
            .collect();
        for asked in cut {
            self.ask(engine, &asked.connection, asked.database.as_deref(), query);
        }
    }

    fn ask(&mut self, engine: &Invoker, connection: &str, database: Option<&str>, prefix: &str) {
        let asked = Asked {
            connection: connection.to_owned(),
            database: database.map(str::to_owned),
            prefix: prefix.to_owned(),
        };
        if self.asked.insert(asked.clone()) {
            let reading = engine.call::<List>(ListParams {
                connection: asked.connection.clone(),
                database: asked.database.clone(),
                prefix: Some(asked.prefix.clone()),
            });
            self.reading.push((asked, reading));
        }
    }

    pub(super) fn follow(&mut self, engine: &Invoker) {
        if let Some(result) = self.reading_runs.as_mut().and_then(ended) {
            self.reading_runs = None;
            // Without them the palette is whole for everything else.
            if let Ok(page) = result {
                self.runs = page.entries.into_iter().map(Run::of).collect();
            }
        }
        for (asked, result) in all_ended(&mut self.reading) {
            let Ok(answer) = result else {
                self.failed = true;
                continue;
            };
            if answer.more {
                self.cut.insert(asked.clone());
            }
            for name in answer.names {
                if name.path.is_empty() {
                    self.ask(engine, &asked.connection, Some(&name.database), "");
                }
                self.names
                    .insert((asked.connection.clone(), name.database, name.path));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use firecraft_testkit::covers;

    use super::{Entry, Group, Palette};
    use crate::icons::Icon;

    fn entry(group: Group, title: &str) -> Entry<()> {
        Entry {
            id: title.to_owned(),
            group,
            title: title.to_owned(),
            detail: String::new(),
            icon: Icon::Search,
            shortcut: None,
            act: (),
        }
    }

    fn entries() -> Vec<Entry<()>> {
        vec![
            entry(Group::Utilities, "Theme"),
            entry(Group::GoTo, "The shop"),
            entry(Group::Commands, "Test connection"),
            entry(Group::Commands, "Close tab"),
        ]
    }

    fn found(palette: &Palette, query: &str, scope: Option<Group>) -> Vec<(Group, Vec<String>)> {
        let titles = |entries: Vec<Entry<()>>| entries.into_iter().map(|one| one.title).collect();
        palette
            .found(entries(), query, scope)
            .into_iter()
            .map(|(group, entries)| (group, titles(entries)))
            .collect()
    }

    #[test]
    fn what_was_used_comes_first_the_last_one_before_the_others() {
        covers!("UX-025");
        let mut palette = Palette::default();
        palette.remember("Theme");
        palette.remember("Close tab");
        palette.remember("Theme");
        palette.remember("Gone since");
        let all = found(&palette, "", None);
        assert_eq!(
            all,
            [
                (Group::Recent, vec!["Theme".into(), "Close tab".into()]),
                (Group::Commands, vec!["Test connection".into()]),
                (Group::GoTo, vec!["The shop".into()]),
            ]
        );
        // Kept to its own group it is there too.
        let commands = found(&palette, "", Some(Group::Commands));
        assert_eq!(
            commands,
            [(
                Group::Commands,
                vec!["Close tab".into(), "Test connection".into()]
            )]
        );
        let recent = found(&palette, "th", Some(Group::Recent));
        assert_eq!(recent, [(Group::Recent, vec!["Theme".into()])]);
    }
}
