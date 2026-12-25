//! The counts that FireCraft takes by itself, where the user turned them on for a connection
//! (FS-202): of the root collections that the navigator shows, when they were listed, and of the
//! query that is written in the tab in front, once it stayed as it is for a while.

use firecraft_engine::connections::view::ConnectionView;
use firecraft_model::firestore::DatabaseName;
use firecraft_model::firestore::query::{Answers, Query};

use super::running::Reader;
use super::spot::Spot;
use super::{Content, Firestore};
use crate::app::connections::Connections;
use crate::app::front::activity::{Timing, Wait};
use crate::app::workspace::model::{TabId, Workspace};
use crate::tokens::data::{AUTOMATIC_COUNT_PAUSE, AUTOMATIC_COUNTS};

/// The count that waits for its query to stay unchanged.
#[derive(Default)]
pub(super) struct Awaited {
    of: Option<(TabId, (Query, Answers))>,
    wait: Wait,
}

impl Firestore {
    /// Takes the counts that are due, and none of a connection that has them off.
    pub(super) fn count_by_itself(
        &mut self,
        engine: &Reader,
        workspace: &Workspace,
        connections: &Connections,
        timing: Timing<'_>,
    ) {
        let on = |id: &str| connections.get(id).filter(|view| view.automatic_counts);
        self.counts.turn_off(|id| on(id).is_none());
        self.count_listed(on);
        self.counts.send_due(engine);
        self.count_written(engine, workspace, on, timing);
    }

    /// The first root collections of each database that the navigator shows unfolded.
    fn count_listed<'a>(&mut self, on: impl Fn(&str) -> Option<&'a ConnectionView>) {
        for (root, listed) in &mut self.listed {
            if root.path().is_some() {
                continue;
            }
            let Some(view) = on(&root.connection) else {
                // What was listed before they are turned on is not counted for that.
                listed.take_uncounted();
                continue;
            };
            let shown = self.open.contains(root) && self.services.contains(&root.connection);
            if !shown || !listed.take_uncounted() {
                continue;
            }
            let Some(this) = DatabaseName::new(&view.project_id, &root.database) else {
                continue;
            };
            let first = listed.entries().iter().take(AUTOMATIC_COUNTS);
            let spots: Vec<(Spot, DatabaseName)> = first
                .map(|entry| (entry.spot.clone(), this.clone()))
                .collect();
            self.counts.count_all(spots);
        }
    }

    /// The query of the tab in front. One count waits at a time, for as long as a query has to stay
    /// unchanged, so that no two are sent within that time.
    fn count_written<'a>(
        &mut self,
        engine: &Reader,
        workspace: &Workspace,
        on: impl Fn(&str) -> Option<&'a ConnectionView>,
        timing: Timing<'_>,
    ) {
        let front = workspace.focused_tab().map(|tab| tab.id());
        let mut now = None;
        for (tab, content) in &mut self.tabs {
            let Content::Collection(collection) = content else {
                continue;
            };
            let spot = collection.spot();
            let edition = super::edition_of(&self.databases, spot);
            // A result of several places says itself what was counted.
            let counts = on(&spot.connection).is_some() && !self.results.contains_key(tab);
            let asks = counts.then(|| collection.to_count(edition)).flatten();
            let is_taken = asks
                .as_ref()
                .is_some_and(|asks| collection.counts_by_itself(asks));
            if !is_taken && collection.is_counting_by_itself() {
                collection.forget_automatic();
            }
            // Where nothing was read yet, the user has not asked for anything at that place.
            let reads = collection.is_read() && !collection.is_loading();
            if front == Some(*tab) && !is_taken && reads {
                now = asks.map(|asks| (*tab, asks));
            }
        }
        if self.awaited.of != now {
            self.awaited = Awaited {
                wait: now
                    .as_ref()
                    .map_or(Wait::None, |_| Wait::Begins(AUTOMATIC_COUNT_PAUSE)),
                of: now,
            };
        }
        if self.awaited.of.is_some()
            && self.awaited.wait.is_over(timing)
            && let Some((tab, asks)) = self.awaited.of.take()
            && let Some(Content::Collection(collection)) = self.tabs.get_mut(&tab)
        {
            collection.count_by_itself(&engine.in_tab(tab), asks);
        }
    }
}
