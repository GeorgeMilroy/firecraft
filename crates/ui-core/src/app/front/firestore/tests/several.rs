//! One query on several targets: each is read, counted, refused and tried again on its own, and a
//! document is known by the target that brought it.

#[cfg(test)]
mod targets {
    use firecraft_engine::Caller;
    use firecraft_engine::commands::connections::{Remove, RemoveParams};
    use firecraft_engine::commands::query_history;
    use firecraft_engine::commands::saved_queries::{self, DatabaseParams, ScopeParams};
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::{Action, Found, Reading, Rig, SECRET, Why, tab_name};
    use crate::app::front::firestore::library::LibraryDeed;
    use crate::app::front::firestore::several::Several;
    use crate::app::front::firestore::several::goal::Way;
    use crate::app::front::firestore::spot::Spot;
    use crate::app::workspace::model::{KindId, TabId};
    use crate::data_views::rows::More;

    const DEFAULT: &str = "(default)";

    impl Rig {
        /// Two databases with orders, of which the second is on another connection too.
        pub(in super::super) fn with_two_databases(first: usize, second: usize) -> (Self, TabId) {
            let mut rig = Self::new();
            for at in 0..first {
                let n = json!({"n": {"integerValue": at.to_string()}});
                rig.put(&format!("orders/a{at:04}"), n);
            }
            for at in 0..second {
                rig.put_in("other", &format!("orders/b{at:04}"));
            }
            rig.set("behavior.firestore_page_size", 10);
            rig.settle();
            let tab = rig.open("orders");
            rig.read(Reading::Open(Spot::database(&rig.connection, "other")));
            rig.act(Action::ShowTab(tab));
            rig.read(Reading::Open(rig.root().at("orders")));
            rig.forget();
            (rig, tab)
        }

        pub(in super::super) fn front(&self) -> TabId {
            self.front.workspace.focused_tab().unwrap().id()
        }

        pub(in super::super) fn result(&self) -> &Several {
            self.front.firestore.several(self.front()).unwrap()
        }

        /// Chooses the databases with these IDs, those of every connection, and no other.
        pub(in super::super) fn choose_databases(&mut self, names: &[&str]) {
            let choosing = self.front.firestore.choosing.as_mut().unwrap();
            let all: Vec<(usize, bool)> = choosing
                .databases
                .listed()
                .0
                .iter()
                .map(|(at, pick)| (*at, names.contains(&&*pick.database)))
                .collect();
            for (at, chosen) in all {
                choosing.databases.choose(at, chosen);
            }
        }

        /// Runs the query of `tab` on the collection it reads in the databases `names`.
        pub(in super::super) fn run_on(&mut self, tab: TabId, names: &[&str]) -> TabId {
            self.act(Action::ShowTab(tab));
            // The other database is known once it was listed or added.
            self.read(Reading::ChooseTargets(tab));
            self.choose_databases(names);
            self.read(Reading::RunOnTargets(true));
            self.front()
        }

        pub(in super::super) fn rows_of(&self) -> Vec<String> {
            self.result()
                .rows()
                .iter()
                .map(|row| row.id.clone())
                .collect()
        }

        pub(in super::super) fn shown_of(&self) -> Vec<(usize, More, bool)> {
            let lines = self.result().lines().iter();
            lines
                .map(|line| (line.loaded(), line.more(), line.halted.is_some()))
                .collect()
        }

        /// Marks `other` as a database of the connection, as adding it by hand does.
        pub(in super::super) fn knows_other(&mut self, connection: &str) {
            use firecraft_engine::commands::connections::{AddResource, AddResourceParams};
            use firecraft_engine::connections::view::ResourceKindName;
            self.call::<AddResource>(AddResourceParams {
                connection: connection.to_owned(),
                kind: ResourceKindName::FirestoreDatabase,
                name: String::from("other"),
            });
            self.settle();
        }
    }

    fn two(first: usize, second: usize) -> (Rig, TabId) {
        let (mut rig, tab) = Rig::with_two_databases(first, second);
        let connection = rig.connection.clone();
        rig.knows_other(&connection);
        rig.forget();
        (rig, tab)
    }

    #[test]
    fn are_chosen_among_what_is_known_and_nothing_is_read_before() {
        covers!("PRD-015");
        let (mut rig, tab) = two(12, 3);
        rig.read(Reading::ChooseTargets(tab));
        let choosing = rig.front.firestore.choosing.as_mut().unwrap();
        // The database of the tab is chosen, and stands first.
        let (listed, more) = choosing.databases.listed();
        assert_eq!(
            (listed[0].1.chosen, &*listed[0].1.database),
            (true, DEFAULT)
        );
        assert!(listed.len() >= 2 && more == 0);
        assert_eq!(
            choosing.cost(10),
            "1 target. At most 10 documents are read at first."
        );
        choosing.databases.choose(0, false);
        assert!(choosing.refusal().is_some());
        choosing.databases.choose(0, true);
        // What cannot be a collection is refused, and what is there twice is there once.
        for typed in ["", "users/ada", "a//b"] {
            assert!(!choosing.add_path(typed, false), "{typed}");
            assert!(choosing.problem.is_some());
        }
        assert!(choosing.add_path("/orders/", false));
        assert_eq!(choosing.paths().len(), 1);
        assert!(choosing.add_path("orders", true));
        assert_eq!(choosing.count(), 2);
        // Twenty targets are the most.
        for at in 0..19 {
            assert!(choosing.add_path(&format!("users/u{at}/orders"), false) || at == 18);
        }
        assert!(choosing.refusal().is_none());
        rig.choose_databases(&[DEFAULT, "other"]);
        assert!(
            rig.front
                .firestore
                .choosing
                .as_ref()
                .unwrap()
                .refusal()
                .is_some()
        );
        // Then nothing runs, and leaving the question sends nothing either.
        let before = rig.front();
        rig.read(Reading::RunOnTargets(true));
        rig.read(Reading::RunOnTargets(false));
        assert!(rig.front.firestore.choosing.is_none());
        assert_eq!((rig.front(), rig.sent()), (before, 0));
    }

    #[test]
    fn are_read_together_and_read_on_each_on_its_own() {
        covers!("UX-020");
        let (mut rig, tab) = two(12, 3);
        let result = rig.run_on(tab, &[DEFAULT, "other"]);
        assert_ne!(result, tab);
        assert_eq!(rig.sent(), 2);
        assert_eq!(
            rig.shown_of(),
            [(10, More::MayExist, false), (3, More::None, false)]
        );
        // Reading on in the first puts its documents with its own.
        rig.read(Reading::MoreOf(result, 0));
        assert_eq!(rig.sent(), 3);
        assert_eq!(
            rig.shown_of(),
            [(12, More::None, false), (3, More::None, false)]
        );
        let rows = rig.rows_of();
        assert_eq!((&*rows[11], &*rows[12]), ("a0011", "b0000"));
        // Each document is in the database that it was read from.
        let shown = rig.result();
        let spots = [11, 12].map(|row| shown.spot_of(row).unwrap());
        assert_eq!(spots[0], rig.root().at("orders/a0011"));
        assert_eq!(
            spots[1],
            Spot::database(&rig.connection, "other").at("orders/b0000")
        );
        assert_eq!(shown.spot_of(15), None);
        assert_eq!(shown.target_of(14), Some((1, 2)));
        // A peek takes what was read, of that document alone.
        let known = rig.front.firestore.known_in(result, None, &spots[1]);
        assert!(matches!(known, Some(Found::Document(row)) if row.id == "b0000"));
        let swapped = rig.root().at("orders/b0000");
        assert!(
            rig.front
                .firestore
                .known_in(result, None, &swapped)
                .is_none()
        );
        // Opening a document leaves the result where it is.
        rig.read(Reading::Open(spots[1].clone()));
        assert_ne!(rig.front(), result);
        assert_eq!(rig.front.spot_of(rig.front()), Some(spots[1].clone()));
        let kind = &rig.front.workspace.tab(result).unwrap().visit().place.kind;
        assert_eq!(*kind, KindId::QUERY_RESULT);
        assert_eq!(
            rig.front.firestore.several(result).unwrap().rows().len(),
            15
        );
    }

    #[test]
    fn are_refused_each_on_its_own_and_tried_again() {
        covers!("SEC-091");
        let (mut rig, tab) = two(12, 3);
        rig.act(Action::ShowTab(tab));
        rig.read(Reading::ChooseTargets(tab));
        rig.choose_databases(&[DEFAULT, "other"]);
        rig.refuse_after(1);
        rig.read(Reading::RunOnTargets(true));
        let result = rig.front();
        let shown = rig.shown_of();
        let failed = shown.iter().position(|line| line.2).unwrap();
        assert_eq!(shown.iter().filter(|line| line.2).count(), 1, "{shown:?}");
        assert!(shown[1 - failed].0 > 0, "the other one was read");
        assert_eq!(rig.result().counted(), (1, 1));
        let halted = rig.result().lines()[failed].halted.as_ref().unwrap();
        assert!(matches!(halted.why, Why::Refused), "{halted:?}");
        // Only that one is asked again.
        rig.answer_all();
        rig.forget();
        rig.read(Reading::MoreOf(result, failed));
        assert_eq!(rig.sent(), 1);
        assert_eq!(rig.result().counted(), (2, 0));
        assert_eq!(rig.result().rows().len(), 13);
        let printed = format!("{:?}", rig.front.firestore);
        assert!(!printed.contains("orders") && !printed.contains("a0001"));
    }

    #[test]
    fn are_all_stopped_and_say_so() {
        covers!("ARC-037");
        let (mut rig, tab) = two(12, 3);
        rig.act(Action::ShowTab(tab));
        rig.read(Reading::ChooseTargets(tab));
        rig.choose_databases(&[DEFAULT, "other"]);
        rig.ask(Reading::RunOnTargets(true));
        let result = rig.front();
        assert!(rig.result().is_loading());
        rig.ask(Reading::Stop(result));
        rig.settle();
        assert!(!rig.result().is_loading());
        for line in rig.result().lines() {
            assert_eq!(line.halted.as_ref().unwrap().why, Why::Stopped);
        }
        assert_eq!(rig.result().rows().len(), 0);
        // All of them are read when the user asks for it again.
        rig.read(Reading::Refresh(result));
        assert_eq!(rig.result().rows().len(), 13);
    }

    #[test]
    fn keep_what_they_show_until_a_refresh_is_whole() {
        covers!("FS-012");
        let (mut rig, tab) = two(3, 3);
        let result = rig.run_on(tab, &[DEFAULT, "other"]);
        rig.put("orders/a9", json!({}));
        rig.ask(Reading::Refresh(result));
        assert_eq!(rig.rows_of().len(), 6);
        rig.settle();
        assert_eq!(rig.rows_of().len(), 7);
        // One that is refused leaves everything as it was, with a line that says so.
        rig.ask(Reading::Refresh(result));
        rig.ask(Reading::Stop(result));
        rig.settle();
        assert_eq!(rig.rows_of().len(), 7);
        assert!(rig.result().halted.is_some());
    }

    #[test]
    fn ask_once_before_a_large_read_of_all_of_them() {
        covers!("PRD-015");
        let (mut rig, tab) = two(12, 12);
        rig.set("safety.large_read_items", 15);
        rig.settle();
        rig.forget();
        let result = rig.run_on(tab, &[DEFAULT, "other"]);
        let question = rig.front.firestore.question(Some(result)).unwrap();
        assert_eq!((question.targets, question.read.items), (2, 20));
        assert_eq!(rig.sent(), 0);
        rig.read(Reading::Answer(question.asker.clone(), false));
        assert!(rig.front.firestore.question(Some(result)).is_none());
        assert_eq!(rig.result().halted.as_ref().unwrap().why, Why::Declined);
        assert_eq!(rig.sent(), 0);
        rig.read(Reading::Refresh(result));
        let question = rig.front.firestore.question(Some(result)).unwrap();
        rig.read(Reading::Answer(question.asker, true));
        assert_eq!((rig.sent(), rig.result().rows().len()), (2, 20));
        // The next page of one is asked about for that one.
        rig.read(Reading::MoreOf(result, 1));
        let question = rig.front.firestore.question(Some(result)).unwrap();
        assert_eq!((question.targets, &*question.spot.database), (1, "other"));
        rig.read(Reading::Answer(question.asker, true));
        assert_eq!(rig.result().rows().len(), 22);
    }

    #[test]
    fn count_what_cannot_be_read_in_each() {
        covers!("SEC-061");
        let (mut rig, tab) = two(3, 3);
        rig.put("orders/a0001", json!({SECRET: {"laterValue": SECRET}}));
        let result = rig.run_on(tab, &[DEFAULT, "other"]);
        let shown = rig.front.firestore.several(result).unwrap();
        let unread: Vec<u64> = shown.lines().iter().map(|line| line.unread()).collect();
        assert_eq!((unread, shown.unread()), (vec![1, 0], 1));
        assert!(shown.why_not_all().is_some());
        // The rows beside it are those of their own targets all the same.
        assert_eq!(rig.rows_of().len(), 5);
        let spot = shown.spot_of(2).unwrap();
        assert_eq!(&*spot.database, "other");
    }

    #[test]
    fn of_different_connections_are_read_and_counted_for_their_own() {
        covers!("FS-140", "CON-136", "FS-010");
        let (mut rig, tab) = two(3, 3);
        let second = rig.add_emulator("second-project", "Second");
        rig.settle();
        rig.forget();
        let result = rig.run_on(tab, &[DEFAULT]);
        assert_eq!(rig.sent(), 2);
        let sent = rig.network.sent.lock().unwrap().clone();
        assert!(sent.iter().any(|path| path.contains("demo-project")));
        assert!(sent.iter().any(|path| path.contains("second-project")));
        let of: Vec<_> = rig
            .result()
            .lines()
            .iter()
            .map(|line| line.goal.spot())
            .collect();
        for spot in &of {
            let reads = rig
                .front
                .firestore
                .meter
                .of_tab(&tab_name(result), spot, true);
            assert_eq!(reads.exact.reads + reads.estimated.reads, 3);
        }
        assert_eq!(of[1].connection, second);
        // When the second connection is removed its documents go, and the rest stays.
        let engine = rig.engine.by(Caller::Interface);
        let params = RemoveParams { connection: second };
        let _removing = engine.call_confirming::<Remove>(params, vec![String::from("Second")]);
        rig.settle();
        assert!(rig.result().lines()[1].gone);
        assert_eq!(rig.rows_of().len(), 3);
        rig.forget();
        rig.read(Reading::MoreOf(result, 1));
        assert_eq!(rig.sent(), 0);
        rig.read(Reading::Refresh(result));
        assert_eq!((rig.sent(), rig.rows_of().len()), (1, 3));
        // And it is not counted either.
        rig.forget();
        rig.read(Reading::CountShown(result));
        assert_eq!(rig.sent(), 1);
        // Its line says already that the connection is gone: no refused count is added to that,
        // with a button that would try it again in vain.
        assert!(rig.result().lines()[1].gone);
        let gone = rig.result().lines()[1].totals();
        assert!(!gone.is_running() && gone.halted().is_none());
        assert_eq!(rig.result().calculated(), 1);
        assert_eq!(rig.result().counted_by_server(), None, "not of all of them");
    }

    #[test]
    fn stay_with_their_tab_when_it_is_doubled_closed_and_opened_again() {
        covers!("UX-021", "UX-308", "UX-309");
        let (mut rig, tab) = two(3, 3);
        let result = rig.run_on(tab, &[DEFAULT, "other"]);
        rig.act(Action::DuplicateTab(result));
        let copy = rig.front();
        assert_ne!(copy, result);
        assert_eq!((rig.result().lines().len(), rig.rows_of().len()), (2, 0));
        rig.forget();
        rig.read(Reading::Load(copy));
        assert_eq!((rig.sent(), rig.rows_of().len()), (2, 6));
        // What the copy does is its own.
        rig.read(Reading::Clear(copy));
        assert_eq!(rig.rows_of().len(), 0);
        assert_eq!(rig.front.firestore.several(result).unwrap().rows().len(), 6);
        rig.act(Action::CloseTab(result));
        let held = rig.front.firestore.several(result).unwrap();
        assert!(held.rows().is_empty(), "nothing is held of a closed tab");
        rig.act(Action::ReopenTab(0));
        assert_eq!((rig.result().lines().len(), rig.rows_of().len()), (2, 0));
        rig.read(Reading::Load(rig.front()));
        assert_eq!(rig.rows_of().len(), 6);
        // Its targets have a connection each, so the tab does not change to another.
        let second = rig.add_emulator("second-project", "Second");
        rig.settle();
        let front = rig.front();
        rig.act(Action::SetConnection(front, second));
        assert!(rig.front.why_not_change_connection(front).is_some());
        assert_eq!(rig.rows_of().len(), 6);
    }

    #[test]
    fn come_back_after_a_restart_and_read_nothing_before_they_are_loaded() {
        covers!("UX-024", "FS-055");
        let (mut rig, tab) = two(3, 3);
        let _ = rig.run_on(tab, &[DEFAULT, "other"]);
        let runs = rig.call::<query_history::List>(query_history::ListParams::default());
        assert_eq!(runs.entries.len(), 2, "one for each target");
        let mut rig = rig.started_again();
        let result = rig.front();
        let shown = rig.result();
        assert_eq!((shown.lines().len(), shown.is_lost()), (2, false));
        let sent = rig.network.sent.lock().unwrap().clone();
        assert!(!sent.iter().any(|path| path.contains("documents")));
        rig.forget();
        rig.read(Reading::Load(result));
        assert_eq!((rig.sent(), rig.rows_of().len()), (2, 6));
        assert_eq!(&*rig.result().spot_of(5).unwrap().database, "other");
        // Without its query the tab says so, and runs nothing in its place.
        let engine = rig.engine.by(Caller::Interface);
        let clear = query_history::ClearParams { connection: None };
        let given = vec![String::from("query_history")];
        let _clearing = engine.call_confirming::<query_history::Clear>(clear, given);
        rig.settle();
        let mut rig = rig.started_again();
        rig.forget();
        rig.read(Reading::Load(rig.front()));
        assert!(rig.result().is_lost());
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn of_a_saved_query_are_those_it_is_saved_for() {
        covers!("FS-212");
        let (mut rig, _) = two(3, 3);
        let second = rig.add_emulator("second-project", "Second");
        rig.settle();
        let database = |connection: &str, database: &str| DatabaseParams {
            connection: connection.to_owned(),
            database: database.to_owned(),
        };
        let params = saved_queries::SaveParams {
            name: Some(String::from("Everywhere")),
            scope: Some(ScopeParams::Databases(vec![
                database(&rig.connection, DEFAULT),
                database(&rig.connection, "other"),
                database(&second, DEFAULT),
            ])),
            query: Some(
                json!({"firecraft": "query", "formatVersion": 1, "parent": "",
                "structuredQuery": {"from": [{"collectionId": "orders"}]}}),
            ),
            ..Default::default()
        };
        let id = rig.call::<saved_queries::Save>(params).id;
        let engine = rig.engine.by(Caller::Interface);
        let params = RemoveParams { connection: second };
        let _removing = engine.call_confirming::<Remove>(params, vec![String::from("Second")]);
        rig.settle();
        rig.forget();
        rig.read(Reading::Library(LibraryDeed::RunOnScope(id)));
        let choosing = rig.front.firestore.choosing.as_mut().unwrap();
        assert!(choosing.scoped);
        // The databases of the scope and no others; the one that is gone says why it is skipped.
        let (listed, _) = choosing.databases.listed();
        assert_eq!(listed.len(), 3);
        assert!(listed[2].1.why_not.as_ref().unwrap().starts_with("Skipped"));
        choosing.databases.choose(2, true);
        assert_eq!(choosing.count(), 2);
        assert!(
            !choosing.add_path("users", false),
            "it reads what it is saved for"
        );
        assert_eq!(rig.sent(), 0);
        rig.read(Reading::RunOnTargets(true));
        assert_eq!((rig.sent(), rig.rows_of().len()), (2, 6));
        assert!(matches!(
            rig.result().lines()[0].goal.way,
            Way::Collection(_)
        ));
    }

    #[test]
    fn that_are_damaged_in_the_saved_tabs_are_none() {
        covers!("UX-024", "SEC-061");
        use crate::app::front::firestore::several::goal::{Goal, kept, read_kept};
        let goal = |way| Goal {
            connection: String::from("c"),
            database: String::from(DEFAULT),
            way,
        };
        let goals = vec![
            goal(Way::Collection(String::from("users/ada/orders"))),
            goal(Way::Group {
                id: String::from("orders"),
                below: Some(String::from("users/ada")),
            }),
        ];
        let text = kept(&goals, None).unwrap();
        assert!(read_kept(Some(&text)) == (goals.clone(), None));
        let many = vec![goals[0].clone(); 21];
        let huge = goal(Way::Collection("x".repeat(100_000)));
        assert!(kept(&[huge], None).is_none());
        for damaged in [
            String::new(),
            text.replace("users/ada/orders", "users/ada"),
            text.replace("collection", "other"),
            text.replace("targets", "table"),
            kept(&many, None).unwrap_or_default(),
            "[".repeat(10_000),
        ] {
            assert!(read_kept(Some(&damaged)).0.is_empty());
        }
    }
}
