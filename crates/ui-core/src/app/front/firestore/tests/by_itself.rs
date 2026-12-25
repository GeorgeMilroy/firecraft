//! The counts that FireCraft takes by itself (FS-202).

use std::time::Duration;

use firecraft_engine::commands::connections::{Update, UpdateParams};
use firecraft_model::firestore::Edition;

use super::*;
use crate::tokens::data::{AUTOMATIC_COUNT_PAUSE, AUTOMATIC_COUNTS, AUTOMATIC_COUNTS_AT_ONCE};

impl Rig {
    fn count_by_itself(&mut self, on: bool) {
        let engine = self.engine.by(Caller::Interface);
        let view = self.front.connections.get(&self.connection).unwrap();
        let given = vec![view.name.clone()];
        let mut running = engine.call_confirming::<Update>(
            UpdateParams {
                connection: self.connection.clone(),
                name: None,
                environment: None,
                read_only: None,
                quota_project: None,
                colour: None,
                notes: None,
                default_database: None,
                request_concurrency: None,
                automatic_counts: Some(on),
                principal_label: None,
            },
            given,
        );
        self.spawner.run_until_stalled();
        let _ = block_on(running.outcome()).unwrap().unwrap();
        self.settle();
    }

    /// How many counts were asked for since this was last asked.
    fn counts_sent(&self) -> usize {
        std::mem::take(&mut *self.network.counted_at.lock().unwrap()).len()
    }

    fn pause(&mut self, time: Duration) {
        self.clock.advance(time);
        self.settle();
    }

    fn number(&self, tab: TabId) -> Option<String> {
        let count = self.front.firestore.collection(tab)?;
        let count = count.automatic(Edition::Standard)?.counted()?;
        Some(count.to_owned())
    }
}

#[test]
fn nothing_is_counted_until_the_user_turns_it_on() {
    covers!("FS-010", "FS-202");
    let mut rig = Rig::with_users(3);
    let root = rig.root();
    rig.read(Reading::ToggleService(rig.connection.clone()));
    rig.read(Reading::Toggle(root.clone()));
    let tab = rig.open("users");
    rig.pause(AUTOMATIC_COUNT_PAUSE * 3);
    assert_eq!(rig.counts_sent(), 0);
    assert!(rig.front.firestore.count_of(&root.at("users")).is_none());

    // Turned on, it counts what was asked for from then on: the list is not read again for it.
    rig.count_by_itself(true);
    assert_eq!(rig.counts_sent(), 0);
    rig.pause(AUTOMATIC_COUNT_PAUSE);
    assert_eq!(rig.counts_sent(), 1);
    assert_eq!(rig.number(tab).as_deref(), Some("3"));
    rig.read(Reading::List(root.clone(), None));
    assert_eq!(rig.counts_sent(), 1);
    let counted = rig.front.firestore.count_of(&root.at("users")).unwrap();
    assert_eq!(counted.counted(), Some("3"));
    assert!(counted.shown().unwrap().read_time.is_some());
    // No message is shown for what nobody asked for.
    assert!(rig.front.firestore.take_counted().is_empty());

    rig.count_by_itself(false);
    rig.read(Reading::List(root, None));
    rig.read(Reading::Refresh(tab));
    rig.pause(AUTOMATIC_COUNT_PAUSE * 3);
    assert_eq!(rig.counts_sent(), 0);
}

#[test]
fn the_first_fifty_collections_that_the_navigator_shows_are_counted_a_few_at_a_time() {
    covers!("FS-202", "FS-142");
    let mut rig = Rig::new();
    for at in 0..120 {
        rig.put(&format!("c{at:03}/one"), json!({}));
    }
    rig.count_by_itself(true);
    let root = rig.root();
    // The navigator does not show it yet.
    rig.read(Reading::List(root.clone(), None));
    assert_eq!(rig.counts_sent(), 0);
    rig.read(Reading::ToggleService(rig.connection.clone()));
    rig.ask(Reading::Toggle(root.clone()));
    rig.front.follow();
    let counted = |rig: &Rig, at: usize| {
        let spot = root.at(format!("c{at:03}"));
        rig.front.firestore.count_of(&spot).is_some()
    };
    let asked = (0..120).filter(|at| counted(&rig, *at)).count();
    assert_eq!(asked, AUTOMATIC_COUNTS_AT_ONCE);
    rig.settle();
    rig.settle();
    assert_eq!(rig.counts_sent(), AUTOMATIC_COUNTS);
    assert!(counted(&rig, 49) && !counted(&rig, 50));
    let meter = &rig.front.firestore.meter;
    // The two listings are known, and what a count costs is an estimate.
    let figures = meter.of_database(&root, true);
    let counts = u64::try_from(AUTOMATIC_COUNTS).unwrap();
    assert_eq!(figures.estimated.reads, counts);

    // The next page is no new list; a refresh is.
    rig.read(Reading::More(root.clone(), None));
    assert_eq!(rig.counts_sent(), 0);
    rig.read(Reading::List(root.clone(), None));
    rig.settle();
    assert_eq!(rig.counts_sent(), AUTOMATIC_COUNTS);

    // What fails says so at its place, and nowhere else.
    rig.read(Reading::Toggle(root.clone()));
    rig.read(Reading::Toggle(root.clone()));
    assert_eq!(rig.counts_sent(), 0);
    // The two pages of the list are answered, and nothing after them.
    rig.refuse_after(2);
    rig.read(Reading::List(root.clone(), None));
    let first = rig.front.firestore.count_of(&root.at("c000")).unwrap();
    assert!(first.halted().is_some());
    assert!(rig.front.firestore.take_counted().is_empty());
}

#[test]
fn a_query_is_counted_once_it_stayed_unchanged_for_a_second() {
    covers!("FS-202", "FS-048");
    let mut rig = Rig::with_users(5);
    rig.count_by_itself(true);
    let tab = rig.open("users");
    // The collection as it was opened is a query as well.
    rig.pause(AUTOMATIC_COUNT_PAUSE);
    assert_eq!(rig.counts_sent(), 1);
    assert_eq!(rig.number(tab).as_deref(), Some("5"));
    let short = Duration::from_millis(400);
    for limit in ["4", "3", "2"] {
        rig.change(tab, |form| limit.clone_into(&mut form.limit));
        rig.follow();
        rig.clock.advance(short);
        rig.follow();
    }
    assert_eq!(rig.counts_sent(), 0);
    assert_eq!(rig.number(tab), None);
    rig.clock
        .advance(AUTOMATIC_COUNT_PAUSE.saturating_sub(short));
    rig.follow();
    assert_eq!(rig.counts_sent(), 1);
    assert_eq!(rig.number(tab).as_deref(), Some("2"));
    let collection = rig.front.firestore.collection(tab).unwrap();
    let count = collection.automatic(Edition::Standard).unwrap();
    assert!(!collection.is_of_the_rows(count));
    assert_eq!(collection.rows().len(), 5);
    // It is no run: the rows and what the user calculated are as they were.
    assert!(collection.totals().asked().is_none());

    // The same query is not counted twice, unless it is refreshed.
    rig.pause(AUTOMATIC_COUNT_PAUSE * 3);
    assert_eq!(rig.counts_sent(), 0);
    rig.read(Reading::Refresh(tab));
    rig.pause(AUTOMATIC_COUNT_PAUSE);
    assert_eq!(rig.counts_sent(), 1);

    // One that is refused is not sent, and shows no number of another.
    rig.change(tab, |form| "x".clone_into(&mut form.limit));
    rig.settle();
    assert_eq!(rig.number(tab), None);
    rig.pause(AUTOMATIC_COUNT_PAUSE * 3);
    assert_eq!(rig.counts_sent(), 0);
}
