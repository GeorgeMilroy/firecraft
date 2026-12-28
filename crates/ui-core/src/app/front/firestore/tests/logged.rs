//! The log of the changes as the Activity view shows it, and what is done from there.

#[cfg(test)]
mod the_log {
    use std::sync::Arc;
    use std::time::Duration;

    use firecraft_engine::Caller;
    use firecraft_engine::commands::activity::{
        Clear, ClearParams, ExportParams, OutcomeName, Undo, UndoParams,
    };
    use firecraft_engine::commands::connections::{Remove, RemoveParams};
    use firecraft_engine::commands::firestore_writes::{CreateDocument, CreateParams};
    use firecraft_model::firestore::{DatabaseName, Value};
    use firecraft_model::{Category, Error, error_code};
    use firecraft_ports::fakes::{FakeFilePicker, FakeFileSink, FakeKvStore, block_on};
    use firecraft_ports::kv::Table;
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::{Action, Mood, Reading, Rig, SECRET};
    use crate::app::front::activity::{
        ActivityDeed, Detail, Filters, Listed, Period, outcome_words, place, settles_at, title,
        today, undo_name, why_not_looked_up, why_not_undone,
    };
    use crate::app::front::firestore::drafts::Form;
    use crate::app::front::firestore::logged::{Found, Logged, Told, parts, why_not_read};
    use crate::app::front::firestore::many::Among;
    use crate::app::front::firestore::way::Way;
    use crate::app::front::firestore::writing::{Answer, Did, Holds, News, Next, Sheet, WriteDeed};
    use crate::app::front::home::Outcome;
    use crate::app::view::Load;
    use crate::data_views::editors::Draft;
    use crate::status::Status;
    use crate::tokens::data::{ACTIVITY_CHANGES, ACTIVITY_TYPING};

    const ALICE: &str = "users/alice";

    impl Rig {
        fn ask_log(&mut self, deed: ActivityDeed) {
            self.act(Action::Activity(deed));
        }

        fn listed(&self) -> &Listed {
            let list = self.front.activity.list().unwrap();
            list.ready().expect("the log is not there")
        }

        fn numbers(&self) -> Vec<u64> {
            self.listed().entries.iter().map(|it| it.entry).collect()
        }

        /// Opens the newest entry.
        fn newest(&mut self) -> Detail {
            self.act(Action::OpenActivity);
            let entry = self.numbers()[0];
            self.ask_log(ActivityDeed::Show(entry));
            self.detail()
        }

        fn detail(&self) -> Detail {
            let detail = self.front.activity.detail();
            detail.expect("the entry is not there").clone()
        }

        fn creates(&mut self, id: &str) {
            let params = CreateParams {
                connection: self.connection.clone(),
                database: String::from("(default)"),
                collection: String::from("users"),
                id: Some(id.to_owned()),
                fields: Some(json!({"n": 1})),
            };
            self.by_the_test(|| {
                let mut running = self.engine.by(Caller::Cli).call::<CreateDocument>(params);
                self.spawner.run_until_stalled();
                let _ = block_on(running.outcome()).unwrap().unwrap();
            });
        }

        /// Saves another name in the document that is open.
        fn renames(&mut self, name: &str) {
            let spot = self.root().at(ALICE);
            let tab = self.open(ALICE);
            let edit = self.edit(tab, &spot);
            self.types(edit, "name", Draft::String(name.to_owned()));
            self.send(edit);
        }

        pub(in super::super) fn removes_connection(&mut self) {
            let engine = self.engine.by(Caller::Interface);
            let connection = self.connection.clone();
            let _running = engine
                .call_confirming::<Remove>(RemoveParams { connection }, vec![String::from("Here")]);
            self.settle();
        }

        fn filtered(&mut self, change: impl FnOnce(&mut Filters)) -> Vec<u64> {
            let mut filters = Filters::default();
            change(&mut filters);
            self.ask_log(ActivityDeed::Filter(filters));
            self.numbers()
        }
    }

    fn name_of(rig: &Rig) -> serde_json::Value {
        rig.held(ALICE).unwrap()["name"]["stringValue"].clone()
    }

    fn this() -> DatabaseName {
        DatabaseName::new("demo-project", "(default)").unwrap()
    }

    #[test]
    fn is_read_a_page_at_a_time_and_again_as_far_as_it_was() {
        covers!("JOB-121");
        let mut rig = Rig::new();
        for at in 0..130 {
            rig.creates(&format!("u{at:04}"));
        }
        assert!(rig.front.activity.list().is_none(), "nobody asked for it");
        rig.act(Action::OpenActivity);
        let first = rig.numbers();
        assert_eq!(first.len(), 100);
        assert_eq!(
            rig.listed().count_words().unwrap(),
            "The newest 100 of 130 changes"
        );
        assert!(first.is_sorted_by(|a, b| a > b), "the newest is not first");
        rig.ask_log(ActivityDeed::More);
        assert_eq!(rig.numbers().len(), 130);
        assert!(!rig.listed().has_more());
        // A change that is made while the log is shown is there, with all that was read.
        rig.creates("last");
        rig.settle();
        assert_eq!(rig.numbers().len(), 131);
        assert_eq!(rig.listed().entries[0].targets, ["users/last"]);
        assert_eq!(rig.sent(), 131, "reading the log is no request");
    }

    #[test]
    fn shows_only_what_was_asked_for_last() {
        covers!("ARC-047", "SEC-091");
        let mut rig = Rig::new();
        rig.creates("one");
        rig.clock.advance(Duration::from_hours(48));
        rig.creates(SECRET);
        rig.act(Action::OpenActivity);
        let all = rig.numbers();
        assert_eq!(rig.filtered(|it| it.period = Period::Day), all[..1]);
        assert_eq!(rig.filtered(|it| it.period = Period::Week), all);
        assert_eq!(
            rig.filtered(|it| it.search = String::from("USERS/ON")),
            all[1..]
        );
        assert_eq!(rig.filtered(|it| it.service = Some("firestore")), all);
        let failed = rig.filtered(|it| it.outcome = Some(OutcomeName::Failed));
        assert!(failed.is_empty());
        let here = rig.connection.clone();
        assert_eq!(rig.filtered(|it| it.connection = Some(here)), all);
        // Two searches, one right after the other: the answer to the first reaches nothing.
        for search in ["one", SECRET] {
            let filters = Filters {
                search: search.to_owned(),
                ..Filters::default()
            };
            let deed = Action::Activity(ActivityDeed::Filter(filters));
            rig.front
                .perform(deed, crate::app::layout::LayoutClass::Expanded);
            // The answer to the first is there when the second is asked.
            rig.spawner.run_until_stalled();
            let list = rig.front.activity.list().and_then(Load::ready);
            let shown = list.map(|it| it.entries.iter().map(|it| it.entry).collect::<Vec<_>>());
            assert_ne!(
                shown.as_deref(),
                Some(&all[1..]),
                "it is of the first search"
            );
        }
        rig.settle();
        assert_eq!(rig.numbers(), all[..1]);
        assert!(!format!("{:?}", rig.front.activity).contains(SECRET));
        assert!(!format!("{:?}", rig.front.activity.list()).contains(SECRET));
        let long = "x".repeat(300);
        rig.ask_log(ActivityDeed::Filter(Filters {
            search: long,
            ..Filters::default()
        }));
        assert!(matches!(rig.front.activity.list(), Some(Load::Failed(_))));
    }

    #[test]
    fn is_searched_once_when_typing_pauses_and_read_once_for_changes_made_together() {
        covers!("JOB-121");
        let mut rig = Rig::new();
        rig.creates("one");
        rig.creates("two");
        rig.act(Action::OpenActivity);
        let all = rig.numbers();
        let was = rig.front.activity.revision();
        for typed in ["o", "on", "one"] {
            let filters = Filters {
                search: typed.to_owned(),
                ..Filters::default()
            };
            let deed = Action::Activity(ActivityDeed::Filter(filters));
            rig.front
                .perform(deed, crate::app::layout::LayoutClass::Expanded);
            rig.follow();
            rig.clock
                .advance(ACTIVITY_TYPING.saturating_sub(Duration::from_millis(1)));
            rig.follow();
            assert_eq!(rig.front.activity.revision(), was, "{typed}");
            assert!(!rig.front.activity.is_reading());
        }
        rig.clock.advance(Duration::from_millis(1));
        rig.follow();
        assert_eq!(rig.front.activity.revision(), was.wrapping_add(1));
        assert_eq!(rig.numbers(), all[1..]);
        // What is chosen has nothing more to come.
        rig.front.perform(
            Action::Activity(ActivityDeed::Filter(Filters::default())),
            crate::app::layout::LayoutClass::Expanded,
        );
        rig.settle();
        let was = rig.front.activity.revision();
        let filters = Filters {
            period: Period::Day,
            ..Filters::default()
        };
        let deed = Action::Activity(ActivityDeed::Filter(filters));
        rig.front
            .perform(deed, crate::app::layout::LayoutClass::Expanded);
        rig.follow();
        assert_eq!(rig.front.activity.revision(), was.wrapping_add(1));

        let was = rig.front.activity.revision();
        for id in ["three", "four", "five"] {
            rig.creates(id);
            rig.follow();
            rig.clock.advance(ACTIVITY_CHANGES / 4);
            rig.follow();
        }
        assert_eq!(rig.front.activity.revision(), was);
        // Later changes do not put it off.
        rig.clock.advance(ACTIVITY_CHANGES / 4);
        rig.follow();
        assert_eq!(rig.front.activity.revision(), was.wrapping_add(1));
        assert_eq!(rig.numbers().len(), 5);
    }

    /// Undoes `entry` as another window does.
    fn undone_elsewhere(rig: &Rig, entry: u64) {
        let params = UndoParams {
            connection: rig.connection.clone(),
            database: String::from("(default)"),
            entry,
            restore_anyway: Vec::new(),
        };
        let mut running = rig.sends_itself::<Undo>(Caller::Cli, params, "users/one");
        let _ = block_on(running.outcome()).unwrap().unwrap();
    }

    #[test]
    fn reads_the_open_entry_again_though_it_changed_during_its_first_reading() {
        covers!("JOB-121");
        let mut rig = Rig::new();
        rig.creates("one");
        rig.act(Action::OpenActivity);
        let entry = rig.numbers()[0];
        let show = Action::Activity(ActivityDeed::Show(entry));
        rig.front
            .perform(show, crate::app::layout::LayoutClass::Expanded);
        // The first reading has ended, with the entry as it was, before the view looks again.
        rig.spawner.run_until_stalled();
        undone_elsewhere(&rig, entry);
        rig.settle();
        let change = rig.detail().output.change;
        assert_eq!(change.not_undoable, Some(crate::wire!("already_undone")));
    }

    #[test]
    fn shows_what_another_window_did_to_the_open_entry() {
        covers!("JOB-132", "JOB-140");
        let mut rig = Rig::new();
        rig.creates("one");
        let before = rig.newest();
        let logged = before.logged(&rig.front.connections).unwrap();
        assert!(why_not_undone(&before.output.change, before.way, false).is_none());
        undone_elsewhere(&rig, logged.entry);
        // What is pressed before the view has looked again is of an entry that is undone.
        let commits = rig.commits();
        rig.ask_log(ActivityDeed::Undo(logged.clone()));
        rig.agree();
        assert_eq!(rig.commits(), commits, "it is undone twice");
        rig.settle();
        let detail = rig.detail();
        assert!(why_not_undone(&detail.output.change, detail.way, false).is_some());
        assert_eq!(rig.numbers().len(), 2);

        let engine = rig.engine.by(Caller::Interface);
        let given = vec![String::from("activity")];
        let mut running = engine.call_confirming::<Clear>(ClearParams {}, given);
        rig.spawner.run_until_stalled();
        let _ = block_on(running.outcome()).unwrap().unwrap();
        rig.settle();
        assert!(rig.numbers().is_empty());
        assert!(rig.front.activity.detail().is_none());
        let opened = rig.front.activity.opened().unwrap();
        assert!(matches!(opened.detail, Load::Failed(_)));
        rig.ask_log(ActivityDeed::Undo(logged));
        assert!(rig.sheet().is_none());
        assert_eq!(rig.commits(), commits);
    }

    #[test]
    fn sends_nothing_for_an_entry_whose_connection_was_changed_since_it_was_shown() {
        covers!("JOB-140");
        let (mut rig, logged) = lost(true);
        rig.change_connection(Some("There"), None);
        let sent = rig.sent();
        rig.ask_log(ActivityDeed::LookUp(logged));
        assert_eq!(rig.sent(), sent);
        assert!(rig.front.firestore.looking.is_none());
        // The entry says how the connection is called today, and is looked up as that.
        let detail = rig.detail();
        let view = rig.front.connections.get(&rig.connection);
        let (name, _) = today(&detail.output.change, view).unwrap();
        assert_eq!(name, "There");
        let logged = detail.logged(&rig.front.connections).unwrap();
        rig.ask_log(ActivityDeed::LookUp(logged));
        assert_eq!(rig.sent(), sent.saturating_add(1));
    }

    #[test]
    fn undoes_a_change_and_makes_it_again_in_the_same_way_as_everywhere() {
        covers!("FS-302", "JOB-140");
        let (mut rig, _, _) = Rig::with_alice();
        rig.renames("Alicia");
        let detail = rig.newest();
        assert_eq!(detail.way, Way::Undo);
        let logged = detail.logged(&rig.front.connections).unwrap();
        let undo = |logged| ActivityDeed::Undo(logged);
        rig.ask_log(undo(logged.clone()));
        rig.agree();
        assert_eq!(name_of(&rig), "Alice");
        // It is the change of this session, which cannot be undone twice.
        assert!(!rig.front.firestore.writing.last().unwrap().paths.is_empty());
        let detail = rig.detail();
        assert!(why_not_undone(&detail.output.change, detail.way, false).is_some());
        rig.news();
        let commits = rig.commits();
        rig.ask_log(undo(logged));
        assert_eq!(
            rig.commits(),
            commits,
            "it is not what it was when it was shown"
        );
        assert_eq!(rig.news().last().unwrap().status, Status::Warning);
        // The undo of the undo makes the change again, and the undo of that takes it back.
        for (way, name) in [(Way::Redo, "Alicia"), (Way::Undo, "Alice")] {
            let detail = rig.newest();
            assert_eq!(detail.way, way);
            rig.ask_log(undo(detail.logged(&rig.front.connections).unwrap()));
            rig.agree();
            assert_eq!(name_of(&rig), name);
        }
    }

    #[test]
    fn undoes_a_change_of_an_earlier_session_with_the_same_questions() {
        covers!("FS-302", "JOB-132");
        let mut rig = Rig::new();
        rig.creates("alice");
        assert!(rig.front.firestore.writing.last().is_none());
        rig.other_writes(ALICE, json!({"n": {"integerValue": "2"}}));
        let logged = rig.newest().logged(&rig.front.connections).unwrap();
        rig.ask_log(ActivityDeed::Undo(logged.clone()));
        rig.agree();
        let Some(Sheet::Differs(differs)) = rig.sheet() else {
            panic!("both versions are not shown");
        };
        assert_eq!(differs.all[0].path, ALICE);
        // A second press asks nothing more.
        rig.ask_log(ActivityDeed::Undo(logged));
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert_eq!(rig.held(ALICE), None);
        assert!(rig.sheet().is_none());
        // Its undo is the last change of this session now.
        let last = rig.front.firestore.writing.last().unwrap().clone();
        assert_eq!(last.way(), Way::Redo);
        rig.write(WriteDeed::UndoLast(last));
        rig.agree();
        assert!(rig.held(ALICE).is_some());
    }

    #[test]
    fn says_what_a_change_did_and_what_is_not_kept_of_it() {
        covers!("SEC-091", "JOB-120");
        let (mut rig, _, _) = Rig::with_alice();
        rig.renames("Alicia");
        let detail = rig.newest();
        let paths = [ALICE.to_owned()];
        let [part] = &parts(&detail.output, &this(), &paths)[..] else {
            panic!("one document was changed");
        };
        let name = |kept: &Told| match kept {
            Told::Is(Some(fields)) => fields.get("name").cloned(),
            _ => None,
        };
        assert_eq!(name(&part.before), Some(Value::String("Alice".into())));
        assert_eq!(name(&part.after), Some(Value::String("Alicia".into())));
        assert!(!format!("{part:?} {detail:?}").contains("Alicia"));

        rig.set("undo.capture", false);
        rig.creates("carol");
        let detail = rig.newest();
        let parts = parts(&detail.output, &this(), &[String::from("users/carol")]);
        assert_eq!(
            (&parts[0].before, &parts[0].after),
            (&Told::Not, &Told::Not)
        );
        let why = why_not_undone(&detail.output.change, detail.way, false).unwrap();
        assert!(why.contains("no earlier versions were kept"), "{why}");
        assert_eq!(title(&detail.output.change), "Create a document");
    }

    #[test]
    fn calls_no_connection_removed_that_only_cannot_be_read() {
        covers!("LOC-015");
        let mut rig = Rig::new();
        rig.creates("alice");
        let detail = rig.newest();
        // The engine does not find it in either case; the list tells which it is.
        let mut entry = detail.output.change.clone();
        entry.connection_saved = false;
        let entry = &entry;
        assert_eq!(place(entry, false), "Here (removed)");
        assert_eq!(place(entry, true), "Here (cannot be read, or removed)");
        assert_eq!(undo_name(entry, false), "Connection removed");
        assert_eq!(undo_name(entry, true), "Not now");
        let why = why_not_undone(entry, detail.way, true).unwrap();
        assert!(why.contains("cannot be read, or was removed"), "{why}");
    }

    #[test]
    fn keeps_the_changes_of_a_connection_that_was_removed() {
        covers!("JOB-140");
        let mut rig = Rig::new();
        rig.creates("alice");
        let before = rig.newest();
        let logged = before.logged(&rig.front.connections).unwrap();
        rig.removes_connection();
        let detail = rig.detail();
        assert!(!detail.output.change.connection_saved);
        assert!(why_not_undone(&detail.output.change, detail.way, false).is_some());
        let gone: Vec<_> = rig.front.activity.gone().collect();
        assert_eq!(gone, [(&*rig.connection, "Here")]);
        let sent = rig.sent();
        rig.ask_log(ActivityDeed::Undo(logged.clone()));
        rig.ask_log(ActivityDeed::LookUp(logged));
        assert_eq!(
            rig.sent(),
            sent,
            "nothing goes through a connection that is gone"
        );
        assert!(rig.sheet().is_none());
    }

    #[test]
    fn looks_up_nothing_but_the_entry_that_is_open_through_its_own_project() {
        covers!("JOB-140", "SEC-091");
        let (mut rig, logged) = lost(true);
        let mut view = rig.front.connections.get(&rig.connection).unwrap().clone();
        assert_eq!(why_not_read(Ok(&view), &logged), None);
        view.project_id = String::from("demo-other");
        assert!(why_not_read(Ok(&view), &logged).is_some());
        assert!(why_not_read(Err(String::from("gone")), &logged).is_some());

        rig.creates("bob");
        rig.newest();
        let sent = rig.sent();
        rig.ask_log(ActivityDeed::LookUp(logged));
        assert_eq!(rig.sent(), sent, "another entry is open by now");
        assert!(rig.front.firestore.looking.is_none());
    }

    /// Creates a document whose answer is lost, and gives its entry.
    fn lost(applied: bool) -> (Rig, Logged) {
        let mut rig = Rig::new();
        *rig.network.lost.lock().unwrap() = Some(applied);
        let engine = rig.engine.by(Caller::Cli);
        let _running = engine.call::<CreateDocument>(CreateParams {
            connection: rig.connection.clone(),
            database: String::from("(default)"),
            collection: String::from("users"),
            id: Some(String::from("alice")),
            fields: Some(json!({"n": 1})),
        });
        rig.settle();
        for _ in 0..3 {
            rig.clock.advance(Duration::from_secs(20));
            rig.settle();
        }
        rig.mood(Mood::Answers);
        let detail = rig.newest();
        assert_eq!(detail.output.change.outcome, OutcomeName::Unknown);
        let logged = detail.logged(&rig.front.connections).unwrap();
        (rig, logged)
    }

    #[test]
    fn tells_what_became_of_a_change_without_an_answer_when_it_is_looked_up() {
        covers!("JOB-260", "JOB-132");
        for applied in [true, false] {
            let (mut rig, logged) = lost(applied);
            let entry = rig.detail().output.change;
            let settles = settles_at(&entry, rig.front.now());
            assert!(settles.is_some(), "it is not said how long to wait");
            rig.ask_log(ActivityDeed::LookUp(logged));
            let looking = rig.front.firestore.looking.as_ref().unwrap();
            let expected = if applied {
                Found {
                    made: Some(true),
                    left: 1,
                    ..Found::default()
                }
            } else {
                Found {
                    made: Some(false),
                    before: 1,
                    ..Found::default()
                }
            };
            assert_eq!(looking.found(), Some(&expected));
            assert_eq!(settles_at(&entry, settles.unwrap()), None);
        }
        let (mut rig, logged) = lost(true);
        rig.other_writes(ALICE, json!({"n": {"integerValue": "7"}}));
        rig.ask_log(ActivityDeed::LookUp(logged));
        let looking = rig.front.firestore.looking.as_ref().unwrap();
        assert_eq!(
            looking.found(),
            Some(&Found {
                other: 1,
                ..Found::default()
            })
        );
        assert!(
            looking
                .found()
                .unwrap()
                .words()
                .contains("Changed by others since: 1")
        );
    }

    #[test]
    fn neither_looks_up_nor_undoes_at_another_emulator_of_the_same_project() {
        covers!("JOB-140", "LOC-041");
        let at = |rig: &mut Rig, port: &str| {
            rig.replaces(|it| {
                it["emulators"][0]["address"] = json!(format!("http://127.0.0.1:{port}"));
            });
            rig.settle();
            rig.forget();
        };
        let (mut rig, before) = lost(true);
        at(&mut rig, "8081");
        // Neither with the entry as it was shown before, nor as it is shown now.
        rig.ask_log(ActivityDeed::LookUp(before));
        let logged = rig.newest().logged(&rig.front.connections).unwrap();
        let view = rig.front.connections.get(&rig.connection).unwrap();
        let why = why_not_read(Ok(view), &logged).unwrap();
        assert!(why.contains("emulator"), "{why}");
        rig.ask_log(ActivityDeed::LookUp(logged));
        assert_eq!(rig.sent(), 0);
        assert_eq!(rig.newest().output.change.outcome, OutcomeName::Unknown);
        at(&mut rig, "8080");
        let logged = rig.newest().logged(&rig.front.connections).unwrap();
        rig.ask_log(ActivityDeed::LookUp(logged));
        assert_eq!(rig.newest().output.change.outcome, OutcomeName::Succeeded);

        // Another run knows it from the log alone.
        let mut rig = rig.started_again();
        let mut undoes = |port: &str| {
            at(&mut rig, port);
            let logged = rig.newest().logged(&rig.front.connections).unwrap();
            rig.ask_log(ActivityDeed::Undo(logged));
            rig.agree();
            (rig.commits(), rig.held(ALICE).is_some())
        };
        assert_eq!(undoes("8081"), (0, true));
        assert_eq!(undoes("8080"), (1, false));
    }

    #[test]
    fn undoes_an_entry_once_its_connection_leads_back_though_it_was_tried_before() {
        covers!("LOC-041", "JOB-140");
        let leads_to = |rig: &mut Rig, project: &str| {
            rig.replaces(|it| it["projectId"] = json!(project));
            rig.settle();
            rig.forget();
        };
        let mut rig = Rig::new();
        rig.creates("alice");
        let mut undoes = |project: &str| {
            leads_to(&mut rig, project);
            let logged = rig.newest().logged(&rig.front.connections).unwrap();
            rig.ask_log(ActivityDeed::Undo(logged));
            rig.agree();
            (rig.commits(), rig.held(ALICE).is_some())
        };
        assert_eq!(undoes("other-project"), (0, true));
        assert_eq!(undoes("demo-project"), (1, false));

        // The log does not say which emulator it was, so that the first try ends without an answer.
        let mut rig = Rig::new();
        rig.creates("alice");
        for (address, mood) in [
            ("http://127.0.0.1:8081", Mood::Refuses),
            ("http://127.0.0.1:8080", Mood::Answers),
        ] {
            rig.replaces(|it| it["emulators"][0]["address"] = json!(address));
            rig.settle();
            rig.mood(mood);
            assert!(rig.held(ALICE).is_some());
            let logged = rig.newest().logged(&rig.front.connections).unwrap();
            rig.ask_log(ActivityDeed::Undo(logged));
            rig.agree();
        }
        assert!(rig.held(ALICE).is_none());

        // So is it with one that is looked up.
        let (mut rig, _) = lost(true);
        for (project, outcome) in [
            ("other-project", OutcomeName::Unknown),
            ("demo-project", OutcomeName::Succeeded),
        ] {
            leads_to(&mut rig, project);
            let logged = rig.newest().logged(&rig.front.connections).unwrap();
            rig.ask_log(ActivityDeed::LookUp(logged));
            assert_eq!(rig.detail().output.change.outcome, outcome, "{project}");
        }
    }

    #[test]
    fn says_so_where_the_log_keeps_nothing_to_look_a_change_up_by() {
        covers!("JOB-260", "JOB-120");
        let (rig, _) = lost(true);
        assert_eq!(why_not_looked_up(&rig.detail().output.change), None);
        let mut rig = Rig::new();
        rig.set("undo.capture", false);
        *rig.network.lost.lock().unwrap() = Some(true);
        let engine = rig.engine.by(Caller::Cli);
        let params = CreateParams {
            connection: rig.connection.clone(),
            database: String::from("(default)"),
            collection: String::from("users"),
            id: Some(String::from("alice")),
            fields: Some(json!({"n": 1})),
        };
        let _running = engine.call::<CreateDocument>(params);
        rig.settle();
        for _ in 0..3 {
            rig.clock.advance(Duration::from_secs(20));
            rig.settle();
        }
        rig.mood(Mood::Answers);
        let detail = rig.newest();
        assert_eq!(detail.output.change.outcome, OutcomeName::Unknown);
        assert!(why_not_looked_up(&detail.output.change).is_some());
        // Asked all the same, it reads nothing and leaves the entry as it is.
        let sent = rig.sent();
        let logged = detail.logged(&rig.front.connections).unwrap();
        rig.ask_log(ActivityDeed::LookUp(logged));
        assert_eq!(rig.sent(), sent);
        assert_eq!(rig.detail().output.change.outcome, OutcomeName::Unknown);
        let found = rig.front.firestore.looking.as_ref().unwrap().found();
        assert_eq!(found, Some(&Found::default()));
    }

    /// Looks the open entry up, as it is shown now.
    fn looks_up(rig: &mut Rig) -> Found {
        let logged = rig.detail().logged(&rig.front.connections).unwrap();
        rig.ask_log(ActivityDeed::LookUp(logged));
        let looking = rig.front.firestore.looking.as_ref().unwrap();
        looking.found().expect("nothing was found").clone()
    }

    #[test]
    fn goes_by_the_documents_that_were_read_and_not_by_what_was_found_earlier() {
        covers!("JOB-260");
        let (mut rig, _) = lost(false);
        assert_eq!(looks_up(&mut rig).made, Some(false));
        assert_eq!(rig.detail().output.change.outcome, OutcomeName::Failed);
        rig.other_writes(ALICE, json!({"n": {"integerValue": "7"}}));
        let found = looks_up(&mut rig);
        assert_eq!((found.made, found.other), (None, 1));
        let words = found.words();
        assert!(words.contains("do not tell"), "{words}");
        assert!(!words.contains("not made"), "{words}");
        // The entry keeps its outcome, which is of an earlier time and says so.
        let entry = rig.detail().output.change;
        assert_eq!(entry.outcome, OutcomeName::Failed);
        let words = outcome_words(&entry);
        assert!(words.contains("can have been made since"), "{words}");
        // It landed after all.
        rig.other_writes(ALICE, json!({"n": {"integerValue": "1"}}));
        assert_eq!(looks_up(&mut rig).made, Some(true));
        assert_eq!(rig.detail().output.change.outcome, OutcomeName::Succeeded);
    }

    /// Two documents are deleted in this session, and the answer is lost: nothing was deleted yet.
    /// The number to look it up by from its notice.
    fn lost_here() -> (Rig, u64) {
        let mut rig = Rig::with_users(3);
        let tab = rig.open("users");
        let two = ["u0000", "u0001"].map(|id| rig.root().at(format!("users/{id}")));
        *rig.network.lost.lock().unwrap() = Some(false);
        rig.write(WriteDeed::Delete(tab, two.to_vec(), Among::Picked, 0, None));
        rig.agree();
        for _ in 0..3 {
            rig.clock.advance(Duration::from_secs(20));
            rig.settle();
        }
        rig.mood(Mood::Answers);
        let news = rig.news();
        let Some(Next::LookUp(number)) = news.last().unwrap().offer.clone() else {
            panic!("it cannot be looked up");
        };
        rig.newest();
        (rig, number)
    }

    fn lands(rig: &Rig, id: &str) {
        let mut documents = rig.network.documents.lock().unwrap();
        documents.remove("(default)", &format!("users/{id}"));
    }

    #[test]
    fn a_change_that_was_found_not_made_and_landed_later_can_be_undone_again() {
        covers!("FS-302", "JOB-260");
        // It is found in the Activity view.
        let (mut rig, _) = lost_here();
        assert_eq!(looks_up(&mut rig).made, Some(false));
        assert!(rig.front.firestore.writing.last().is_none());
        lands(&rig, "u0000");
        lands(&rig, "u0001");
        assert_eq!(looks_up(&mut rig).made, Some(true));
        let last = rig.front.firestore.writing.last().unwrap().clone();
        assert!(last.entry().is_some());
        rig.write(WriteDeed::UndoLast(last));
        rig.agree();
        assert!(rig.held("users/u0000").is_some() && rig.held("users/u0001").is_some());

        // It is found from its notice, after somebody wrote over one of the documents.
        let (mut rig, number) = lost_here();
        assert_eq!(looks_up(&mut rig).made, Some(false));
        lands(&rig, "u0000");
        rig.other_writes("users/u0001", json!({"n": {"integerValue": "7"}}));
        rig.write(WriteDeed::LookUp(number));
        let news = rig.news();
        let said = news.last().unwrap();
        assert_eq!(said.status, Status::Warning, "{}", said.text);
        assert!(said.text.contains("do not tell"), "{}", said.text);
        let last = rig.front.firestore.writing.last();
        assert!(last.unwrap().entry().is_some(), "it cannot be undone");
    }

    #[test]
    fn says_why_documents_that_are_as_before_do_not_tell_that_nothing_was_made() {
        covers!("JOB-260");
        let (mut rig, _) = lost(true);
        let tab = rig.open("users");
        rig.write(WriteDeed::Delete(
            tab,
            vec![rig.root().at(ALICE)],
            Among::Picked,
            0,
            None,
        ));
        rig.agree();
        assert_eq!(rig.held(ALICE), None);
        rig.act(Action::OpenActivity);
        let entry = rig.numbers()[1];
        rig.ask_log(ActivityDeed::Show(entry));
        let found = looks_up(&mut rig);
        assert_eq!((found.made, found.before), (None, 1));
        let words = found.words();
        assert!(
            words.contains("A later change in the activity log"),
            "{words}"
        );
        assert_eq!(rig.detail().output.change.outcome, OutcomeName::Unknown);
        let word = |open| Found {
            before: 1,
            open: Some(open),
            ..Found::default()
        };
        assert!(word("undone").words().contains("An undo of the change"));
        let unreadable = word("later_unreadable").words();
        assert!(unreadable.contains("cannot be read"), "{unreadable}");
    }

    #[test]
    fn says_what_was_read_and_why_the_log_does_not_hold_it() {
        covers!("JOB-260", "JOB-120");
        let full = || Error::new(Category::Internal, error_code!("test.store_full"));
        let (mut rig, _) = lost(true);
        rig.kv.faults().fail_next(FakeKvStore::WRITE, full());
        let found = looks_up(&mut rig);
        assert_eq!((found.made, found.left), (Some(true), 1));
        let words = found.words();
        assert!(words.contains("was made"), "{words}");
        assert!(words.contains("test.store_full"), "{words}");
        assert_eq!(rig.detail().output.change.outcome, OutcomeName::Unknown);
        let gone = Found {
            open: Some("entry_gone"),
            ..found
        };
        assert!(gone.words().contains("not in the activity log any more"));

        // The same from the notice of the change.
        let (mut rig, number) = lost_here();
        rig.kv.faults().fail_next(FakeKvStore::WRITE, full());
        rig.write(WriteDeed::LookUp(number));
        let news = rig.news();
        let said = &news.last().unwrap().text;
        assert!(said.contains("Nothing was deleted"), "{said}");
        assert!(said.contains("test.store_full"), "{said}");
    }

    #[test]
    fn a_save_that_others_wrote_over_since_stays_in_its_editor_to_be_compared() {
        covers!("JOB-260", "FS-302");
        // Whether the log knew already, and what others wrote since: over the field, or beside it.
        for (known, over) in [(true, true), (true, false), (false, false)] {
            let (mut rig, tab, spot) = Rig::with_alice();
            let edit = rig.edit(tab, &spot);
            rig.types(edit, "name", Draft::String(String::from("Alicia")));
            *rig.network.lost.lock().unwrap() = Some(true);
            rig.send(edit);
            for _ in 0..3 {
                rig.clock.advance(Duration::from_secs(20));
                rig.settle();
            }
            rig.mood(Mood::Answers);
            rig.newest();
            if known {
                assert_eq!(looks_up(&mut rig).made, Some(true));
            }
            let mut now = rig.held(ALICE).unwrap();
            let field = if over { "name" } else { "beside" };
            now[field] = json!({"stringValue": "Eve"});
            rig.other_writes(ALICE, now);
            rig.news();
            rig.write(WriteDeed::Check(edit));
            let news = rig.news();
            let said = news.last().unwrap();
            assert!(
                said.text.starts_with("The document was saved"),
                "{}",
                said.text
            );
            assert_eq!(said.text.contains("holds your changes"), !over);
            assert!(matches!(said.offer, Some(Next::Undo(_))));
            let state = rig.front.firestore.writing.edit(edit);
            assert_eq!(state.is_some(), over, "{known} {over}");
            let Some(state) = state else {
                continue;
            };
            let meanwhile = state.meanwhile().unwrap();
            let words = meanwhile.words();
            assert_eq!(said.text, words, "it is said in two ways");
            assert!(words.contains("was saved"), "{words}");
            assert!(!words.contains("Nothing was saved"), "{words}");
            rig.write(WriteDeed::Resolve(edit));
            assert!(matches!(rig.sheet(), Some(Sheet::Meanwhile { .. })));
        }
    }

    /// The save of Alice under the name `name`, whose answer was lost with everything after it, and
    /// its editor. It was `applied` or not.
    fn saved_and_lost(name: Draft, applied: bool) -> (Rig, u64) {
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", name);
        *rig.network.lost.lock().unwrap() = Some(applied);
        rig.send(edit);
        for _ in 0..3 {
            rig.clock.advance(Duration::from_secs(20));
            rig.settle();
        }
        rig.mood(Mood::Answers);
        (rig, edit)
    }

    /// Makes every entry of the log one that cannot be read.
    fn damages_the_log(rig: &Rig) {
        let records = Table::new("records");
        for (key, mut value) in rig.kv.entries(records) {
            if key.starts_with(b"activity/") {
                *value.last_mut().unwrap() ^= 1;
                rig.kv.tamper(records, key, value);
            }
        }
    }

    #[test]
    fn a_save_whose_entry_cannot_be_read_is_told_by_its_document() {
        covers!("JOB-260", "LOC-015");
        let name = || Draft::String(String::from("Alicia"));
        // It was saved.
        let (mut rig, edit) = saved_and_lost(name(), true);
        damages_the_log(&rig);
        rig.news();
        rig.write(WriteDeed::Check(edit));
        assert!(rig.front.firestore.writing.edit(edit).is_none());
        let news = rig.news();
        let said = &news.last().unwrap().text;
        assert!(said.contains("it holds your changes"), "{said}");
        assert!(said.contains("is gone or cannot be read"), "{said}");
        // It was not: it can be typed in and saved again.
        let (mut rig, edit) = saved_and_lost(name(), false);
        damages_the_log(&rig);
        rig.write(WriteDeed::Check(edit));
        let state = rig.front.firestore.writing.edit(edit).unwrap();
        assert!(state.is_open(), "nothing is left but to discard it");
        // Somebody wrote over it: it is compared.
        let (mut rig, edit) = saved_and_lost(name(), true);
        damages_the_log(&rig);
        let mut now = rig.held(ALICE).unwrap();
        now["name"] = json!({"stringValue": "Eve"});
        rig.other_writes(ALICE, now);
        rig.write(WriteDeed::Check(edit));
        let state = rig.front.firestore.writing.edit(edit).unwrap();
        assert_eq!(state.meanwhile().unwrap().saved, None);
    }

    #[test]
    fn a_save_whose_document_is_gone_when_it_is_looked_up_leaves_no_view_with_it() {
        covers!("JOB-260", "FS-205");
        // Whether the log tells of the save, or the document alone.
        for logged in [true, false] {
            let name = Draft::String(String::from("Alicia"));
            let (mut rig, edit) = saved_and_lost(name, true);
            let users = rig.root().at("users");
            rig.read(Reading::OpenInNewTab(users));
            let tab = rig.front.firestore_tab().unwrap().0;
            let is_deleted = |rig: &Rig| {
                let rows = rig.front.firestore.collection(tab).unwrap().rows();
                rows.get(0).unwrap().is_deleted()
            };
            assert!(!is_deleted(&rig));
            if !logged {
                damages_the_log(&rig);
            }
            let documents = std::sync::Arc::clone(&rig.network.documents);
            documents.lock().unwrap().remove("(default)", ALICE);
            rig.write(WriteDeed::Check(edit));
            assert!(is_deleted(&rig), "{logged}");
        }
    }

    #[test]
    fn a_zero_that_comes_back_without_its_sign_was_changed_by_nobody() {
        covers!("JOB-262", "JOB-260");
        // Whether the log tells of the save.
        for logged in [true, false] {
            let (mut rig, edit) = saved_and_lost(Draft::Double(String::from("-0")), true);
            if !logged {
                damages_the_log(&rig);
            }
            let mut now = rig.held(ALICE).unwrap();
            now["name"] = json!({"doubleValue": 0.0});
            rig.other_writes(ALICE, now);
            rig.write(WriteDeed::Check(edit));
            assert!(rig.front.firestore.writing.edit(edit).is_none(), "{logged}");
        }
        // A new document that the log does not tell of.
        let mut rig = Rig::with_users(1);
        let tab = rig.open("users");
        rig.write(WriteDeed::Create(tab, rig.root().at("users")));
        let Some(Sheet::Making(making)) = rig.sheet() else {
            panic!("no document is created");
        };
        let (number, path) = (making.number, format!("users/{}", making.id));
        if let Holds::Typed(drafts) = &making.holds {
            let mut drafts = drafts.borrow_mut();
            drafts.switch(Form::Json).unwrap();
            drafts.set_text(String::from(r#"{"n": {"$double": "-0"}}"#));
        }
        *rig.network.lost.lock().unwrap() = Some(true);
        rig.write(WriteDeed::Answer(number, Answer::Yes));
        for _ in 0..3 {
            rig.clock.advance(Duration::from_secs(20));
            rig.settle();
        }
        rig.mood(Mood::Answers);
        damages_the_log(&rig);
        rig.other_writes(&path, json!({"n": {"doubleValue": 0.0}}));
        rig.write(WriteDeed::Answer(number, Answer::Check));
        assert!(rig.sheet().is_none(), "it is taken for another's");
        // Another number is a change.
        let (mut rig, edit) = saved_and_lost(Draft::Double(String::from("-0")), true);
        let mut now = rig.held(ALICE).unwrap();
        now["name"] = json!({"doubleValue": 0.5});
        rig.other_writes(ALICE, now.clone());
        rig.write(WriteDeed::Check(edit));
        let sides = |rig: &Rig| {
            let state = rig.front.firestore.writing.edit(edit).unwrap();
            let sides = &state.meanwhile().unwrap().sides;
            sides.iter().map(|side| side.both).collect::<Vec<_>>()
        };
        assert_eq!(sides(&rig), [true]);
        // Once the others wrote the same zero, there is nothing to choose between.
        now["name"] = json!({"doubleValue": 0.0});
        rig.other_writes(ALICE, now);
        rig.write(WriteDeed::Resolve(edit));
        rig.answer_sheet(Answer::Overwrite);
        rig.agree();
        assert_eq!(sides(&rig), [false]);
    }

    #[test]
    fn an_earlier_save_that_was_made_is_still_said_after_a_later_one_was_refused() {
        covers!("JOB-260");
        // Whether it is known that the first was made.
        for known in [true, false] {
            let name = Draft::String(String::from("Alicia"));
            let (mut rig, edit) = saved_and_lost(name, true);
            rig.newest();
            if known {
                assert_eq!(looks_up(&mut rig).made, Some(true));
            }
            let mut now = rig.held(ALICE).unwrap();
            now["name"] = json!({"stringValue": "Eve"});
            rig.other_writes(ALICE, now.clone());
            rig.write(WriteDeed::Check(edit));
            rig.write(WriteDeed::Resolve(edit));
            rig.answer_sheet(Answer::Overwrite);
            now["name"] = json!({"stringValue": "Mallory"});
            rig.other_writes(ALICE, now);
            rig.agree();
            let Some(Sheet::Meanwhile { .. }) = rig.sheet() else {
                panic!("it was written over unseen");
            };
            let state = rig.front.firestore.writing.edit(edit).unwrap();
            assert_eq!(state.was_saved(), known.then_some(true));
            let said = state.meanwhile().unwrap().question();
            assert!(!said.contains("Nothing was saved"), "{said}");
        }
    }

    #[test]
    fn a_change_without_an_answer_that_others_wrote_over_is_not_said_to_be_not_made() {
        covers!("JOB-260");
        // An edit.
        let (mut rig, tab, spot) = Rig::with_alice();
        let between = |rig: &Rig| {
            let now = json!({"name": {"stringValue": "Eve"}});
            *rig.network.lost.lock().unwrap() = Some(true);
            *rig.network.between.lock().unwrap() = Some((ALICE.to_owned(), now));
        };
        let waits = |rig: &mut Rig| {
            for _ in 0..3 {
                rig.clock.advance(Duration::from_secs(20));
                rig.settle();
            }
        };
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", Draft::String(String::from("Alicia")));
        between(&rig);
        rig.send(edit);
        waits(&mut rig);
        assert!(matches!(rig.sheet(), Some(Sheet::Meanwhile { .. })));
        let state = rig.front.firestore.writing.edit(edit).unwrap();
        assert_eq!(state.was_saved(), None);
        assert!(rig.front.firestore.writing.last().is_some(), "it is lost");
        assert_eq!(rig.newest().output.change.outcome, OutcomeName::Unknown);

        // A deletion.
        let (mut rig, tab, spot) = Rig::with_alice();
        rig.write(WriteDeed::Delete(tab, vec![spot], Among::Picked, 0, None));
        between(&rig);
        rig.agree();
        waits(&mut rig);
        let Some(Sheet::Differs(differs)) = rig.sheet() else {
            panic!("it is not said");
        };
        assert!(differs.unsure);
        // One that was refused with an answer was not made.
        let (mut rig, tab, spot) = Rig::with_alice();
        rig.write(WriteDeed::Delete(tab, vec![spot], Among::Picked, 0, None));
        rig.other_writes(ALICE, json!({"name": {"stringValue": "Eve"}}));
        rig.agree();
        let Some(Sheet::Differs(differs)) = rig.sheet() else {
            panic!("it is not said");
        };
        assert!(!differs.unsure);
        assert!(rig.front.firestore.writing.last().is_none());
    }

    /// The next commit is applied, its answer is lost, and `path` holds `fields` right after it.
    fn lost_between(rig: &Rig, path: &str, fields: serde_json::Value) {
        *rig.network.lost.lock().unwrap() = Some(true);
        *rig.network.between.lock().unwrap() = Some((path.to_owned(), fields));
    }

    fn waits(rig: &mut Rig) {
        for _ in 0..3 {
            rig.clock.advance(Duration::from_secs(20));
            rig.settle();
        }
    }

    /// Closes what is open, and looks the last change up from **Undo last change**. What is said.
    fn looks_the_last_up(rig: &mut Rig) -> News {
        rig.answer_sheet(Answer::No);
        assert!(rig.sheet().is_none());
        let last = rig.front.firestore.writing.last().unwrap().clone();
        assert!(last.is_unanswered(), "it is said to be known");
        let commits = rig.commits();
        rig.news();
        rig.undo_last();
        let Some(Sheet::Passing(passing)) = rig.sheet() else {
            panic!("it is not said that nothing is known of it");
        };
        assert!(passing.looks_up, "it cannot be looked up");
        assert!(passing.skipped[0].1.contains("Look it up"));
        rig.answer_sheet(Answer::Check);
        assert_eq!(rig.commits(), commits, "something was sent");
        rig.news().last().unwrap().clone()
    }

    #[test]
    fn a_change_that_was_looked_up_elsewhere_is_looked_up_once_its_connection_leads_back() {
        covers!("LOC-041", "JOB-260");
        let (mut rig, tab, spot) = Rig::with_alice();
        rig.write(WriteDeed::Delete(tab, vec![spot], Among::Picked, 0, None));
        *rig.network.lost.lock().unwrap() = Some(true);
        rig.agree();
        waits(&mut rig);
        rig.mood(Mood::Answers);
        rig.undo_last();
        assert!(matches!(rig.sheet(), Some(Sheet::Passing(passing)) if passing.looks_up));
        // The interface asks before it has heard that the connection leads elsewhere.
        rig.replaces(|it| it["projectId"] = json!("other-project"));
        let number = rig.sheet().unwrap().number();
        rig.forget();
        rig.ask(Reading::Write(WriteDeed::Answer(number, Answer::Check)));
        rig.settle();
        assert_eq!(rig.sent(), 0);
        assert!(rig.front.firestore.writing.last().unwrap().is_unanswered());
        rig.replaces(|it| it["projectId"] = json!("demo-project"));
        rig.settle();
        if rig.sheet().is_some() {
            rig.answer_sheet(Answer::No);
        }
        rig.undo_last();
        rig.answer_sheet(Answer::Check);
        let last = rig.front.firestore.writing.last().unwrap();
        assert!(!last.is_unanswered() && last.entry().is_some());
    }

    #[test]
    fn a_change_that_others_wrote_over_is_looked_up_from_undo_last_change() {
        covers!("FS-302", "JOB-260");
        let eve = || json!({"name": {"stringValue": "Eve"}});
        // Two documents were deleted, and somebody created one of them again.
        let mut rig = Rig::with_users(3);
        let tab = rig.open("users");
        let two = ["u0000", "u0001"].map(|id| rig.root().at(format!("users/{id}")));
        rig.write(WriteDeed::Delete(tab, two.to_vec(), Among::Picked, 0, None));
        lost_between(&rig, "users/u0001", eve());
        rig.agree();
        waits(&mut rig);
        assert!(matches!(rig.sheet(), Some(Sheet::Differs(differs)) if differs.unsure));
        let said = looks_the_last_up(&mut rig);
        assert!(said.text.contains("do not tell"), "{}", said.text);
        // The other one is deleted, and can be restored.
        let last = rig.front.firestore.writing.last().unwrap();
        assert!(last.entry().is_some(), "it cannot be undone");
        rig.undo_last();
        rig.agree();
        assert!(matches!(rig.sheet(), Some(Sheet::Differs(_))));
        assert_eq!(rig.held("users/u0001"), Some(eve()), "it was not asked");
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert!(rig.held("users/u0000").is_some());

        // A save. What was sent is there when it is looked up.
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", Draft::String(String::from("Alicia")));
        let mut sent = rig.held(ALICE).unwrap();
        sent["name"] = json!({"stringValue": "Alicia"});
        lost_between(&rig, ALICE, eve());
        rig.send(edit);
        waits(&mut rig);
        rig.other_writes(ALICE, sent);
        let said = looks_the_last_up(&mut rig);
        assert!(
            said.text.starts_with("The document was saved."),
            "{}",
            said.text
        );
        assert!(matches!(said.offer, Some(Next::Undo(_))));
        // The editor says the same.
        let state = rig.front.firestore.writing.edit(edit).unwrap();
        assert_eq!(state.was_saved(), Some(true));

        // A save that is not told apart then either.
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", Draft::String(String::from("Alicia")));
        lost_between(&rig, ALICE, eve());
        rig.send(edit);
        waits(&mut rig);
        let said = looks_the_last_up(&mut rig);
        assert!(said.text.contains("do not tell"), "{}", said.text);
        rig.undo_last();
        let Some(Sheet::Passing(passing)) = rig.sheet() else {
            panic!("it is undone");
        };
        assert!(!passing.looks_up);
        assert!(passing.skipped[0].1.contains("cannot be undone"));

        // A new document, which is gone when it is looked up.
        let mut rig = Rig::with_users(1);
        let tab = rig.open("users");
        rig.write(WriteDeed::Create(tab, rig.root().at("users")));
        let Some(Sheet::Making(making)) = rig.sheet() else {
            panic!("no document is created");
        };
        let id = making.id.clone();
        lost_between(&rig, &format!("users/{id}"), eve());
        rig.answer_sheet(Answer::Yes);
        waits(&mut rig);
        lands(&rig, &id);
        let said = looks_the_last_up(&mut rig);
        assert!(
            said.text.starts_with("Nothing was created"),
            "{}",
            said.text
        );
        assert!(rig.front.firestore.writing.last().is_none());
    }

    #[test]
    fn an_undo_that_others_wrote_over_leaves_the_change_to_be_undone_again() {
        covers!("FS-302", "JOB-260");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", Draft::String(String::from("Alicia")));
        rig.send(edit);
        rig.undo_last();
        let eve = json!({"name": {"stringValue": "Eve"}});
        lost_between(&rig, ALICE, eve.clone());
        rig.agree();
        waits(&mut rig);
        rig.answer_sheet(Answer::No);
        assert!(rig.sheet().is_none());
        let last = rig.front.firestore.writing.last().unwrap();
        assert_eq!((last.did, last.entry().is_some()), (Did::Saved, true));
        // Both versions are shown, and nothing is sent before that is decided.
        let commits = rig.commits();
        rig.undo_last();
        rig.agree();
        assert!(matches!(rig.sheet(), Some(Sheet::Differs(_))));
        assert_eq!(rig.held(ALICE), Some(eve));
        assert_eq!(rig.commits(), commits);
    }

    #[test]
    fn an_earlier_save_that_was_made_does_not_hide_a_later_one_without_an_answer() {
        covers!("JOB-260");
        // Whether the document is there after the later save.
        for there in [true, false] {
            let name = Draft::String(String::from("Alicia"));
            let (mut rig, edit) = saved_and_lost(name, true);
            rig.newest();
            assert_eq!(looks_up(&mut rig).made, Some(true));
            let eve = json!({"name": {"stringValue": "Eve"}});
            rig.other_writes(ALICE, eve.clone());
            rig.write(WriteDeed::Check(edit));
            rig.write(WriteDeed::Resolve(edit));
            rig.answer_sheet(Answer::Overwrite);
            lost_between(&rig, ALICE, json!({"name": {"stringValue": "Mallory"}}));
            rig.agree();
            if !there {
                lands(&rig, "alice");
            }
            waits(&mut rig);
            assert!(matches!(rig.sheet(), Some(Sheet::Meanwhile { .. })));
            let both = |rig: &Rig| {
                let state = rig.front.firestore.writing.edit(edit).unwrap();
                assert_eq!(state.was_saved(), None);
                let said = state.meanwhile().unwrap().words();
                assert!(
                    said.contains("An earlier save of the document was made"),
                    "{said}"
                );
                assert!(
                    said.contains("not known whether the last one was"),
                    "{said}"
                );
                assert_eq!(said.contains("not there any more"), !there, "{said}");
            };
            both(&rig);
            if there {
                // One that is refused after that takes back neither.
                rig.answer_sheet(Answer::Overwrite);
                rig.other_writes(ALICE, eve);
                rig.agree();
                both(&rig);
            }
        }
    }

    #[test]
    fn an_earlier_save_that_is_found_made_does_not_hide_the_last_one() {
        covers!("JOB-260");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", Draft::String(String::from("Alicia")));
        let mut sent = rig.held(ALICE).unwrap();
        sent["name"] = json!({"stringValue": "Alicia"});
        lost_between(&rig, ALICE, json!({"name": {"stringValue": "Eve"}}));
        rig.send(edit);
        waits(&mut rig);
        rig.answer_sheet(Answer::Overwrite);
        lost_between(&rig, ALICE, json!({"name": {"stringValue": "Mallory"}}));
        rig.agree();
        waits(&mut rig);
        rig.answer_sheet(Answer::No);
        let said = |rig: &Rig| {
            let state = rig.front.firestore.writing.edit(edit).unwrap();
            assert_eq!(state.was_saved(), None);
            state.meanwhile().unwrap().words()
        };
        assert!(!said(&rig).contains("An earlier save"));
        // The first of the two is looked up, and the last one is not.
        rig.other_writes(ALICE, sent);
        rig.newest();
        let first = rig.numbers()[1];
        rig.ask_log(ActivityDeed::Show(first));
        assert_eq!(looks_up(&mut rig).made, Some(true));
        let said = said(&rig);
        assert!(
            said.contains("An earlier save of the document was made"),
            "{said}"
        );
    }

    #[test]
    fn an_earlier_save_that_is_found_made_is_said_once_the_last_one_ended() {
        covers!("JOB-260");
        // Whether the last one was applied. It is found in neither state, or not made.
        for applied in [true, false] {
            let (mut rig, tab, spot) = Rig::with_alice();
            let edit = rig.edit(tab, &spot);
            rig.types(edit, "name", Draft::String(String::from("Alicia")));
            let mut sent = rig.held(ALICE).unwrap();
            sent["name"] = json!({"stringValue": "Alicia"});
            let eve = json!({"name": {"stringValue": "Eve"}});
            lost_between(&rig, ALICE, eve.clone());
            rig.send(edit);
            waits(&mut rig);
            rig.answer_sheet(Answer::Overwrite);
            *rig.network.lost.lock().unwrap() = Some(applied);
            rig.agree();
            waits(&mut rig);
            rig.mood(Mood::Answers);
            let is_unknown = |rig: &Rig| {
                let state = rig.front.firestore.writing.edit(edit).unwrap();
                state.is_unknown()
            };
            assert_eq!(is_unknown(&rig), Some(false));
            // The first of the two is looked up while the editor waits for the last one.
            rig.other_writes(ALICE, sent);
            rig.newest();
            let first = rig.numbers()[1];
            rig.ask_log(ActivityDeed::Show(first));
            assert_eq!(looks_up(&mut rig).made, Some(true));
            assert_eq!(is_unknown(&rig), Some(false), "it does not wait any more");
            let mallory = json!({"name": {"stringValue": "Mallory"}});
            rig.other_writes(ALICE, if applied { mallory } else { eve });
            rig.write(WriteDeed::Check(edit));
            let state = rig.front.firestore.writing.edit(edit).unwrap();
            let said = state.meanwhile().unwrap().words();
            if applied {
                assert_eq!(state.was_saved(), None);
                assert!(
                    said.contains("An earlier save of the document was made"),
                    "{said}"
                );
            } else {
                assert_eq!(state.was_saved(), Some(true), "{said}");
            }
        }
    }

    #[test]
    fn what_became_of_the_last_save_is_not_taken_for_an_earlier_one() {
        covers!("JOB-260");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", Draft::String(String::from("Alicia")));
        lost_between(&rig, ALICE, json!({"name": {"stringValue": "Eve"}}));
        rig.send(edit);
        waits(&mut rig);
        rig.answer_sheet(Answer::Overwrite);
        *rig.network.lost.lock().unwrap() = Some(true);
        rig.agree();
        waits(&mut rig);
        rig.mood(Mood::Answers);
        // The last one is found made in the Activity view, before the editor asks.
        rig.newest();
        assert_eq!(looks_up(&mut rig).made, Some(true));
        let state = rig.front.firestore.writing.edit(edit).unwrap();
        assert_eq!(state.is_unknown(), Some(false));
        rig.other_writes(ALICE, json!({"name": {"stringValue": "Mallory"}}));
        rig.write(WriteDeed::Check(edit));
        let state = rig.front.firestore.writing.edit(edit).unwrap();
        let said = state.meanwhile().unwrap().words();
        assert!(!said.contains("An earlier save"), "{said}");
    }

    #[test]
    fn an_error_of_the_store_that_passes_leaves_the_edit_to_be_looked_up_again() {
        covers!("JOB-260", "LOC-015");
        let (mut rig, edit) = saved_and_lost(Draft::String(String::from("Alicia")), true);
        let broken = Error::new(Category::Internal, error_code!("store.unavailable"));
        rig.kv.faults().fail_next(FakeKvStore::GET, broken);
        rig.news();
        rig.write(WriteDeed::Check(edit));
        assert!(rig.news().is_empty(), "something is said to be known");
        let state = rig.front.firestore.writing.edit(edit).unwrap();
        assert_eq!(state.is_unknown(), Some(false), "it cannot be tried again");
        let problem = state.problem.as_ref().unwrap();
        assert_eq!(problem.source.unwrap().1.as_str(), "store.unavailable");
        assert!(problem.message.contains("still not known"));
        for said in [&problem.message, &problem.next_step] {
            assert!(
                !said.contains("gone") && !said.contains("cannot be"),
                "{said}"
            );
        }
        rig.write(WriteDeed::Check(edit));
        assert!(rig.front.firestore.writing.edit(edit).is_none());
        let news = rig.news();
        let said = news.last().unwrap();
        assert!(said.text.contains("it holds your changes"), "{}", said.text);
        assert!(matches!(said.offer, Some(Next::Undo(_))));
    }

    #[test]
    fn says_how_many_there_are_only_as_far_as_that_is_known() {
        covers!("LOC-015");
        let mut rig = Rig::new();
        for at in 0..400 {
            rig.creates(&format!("u{at:04}"));
        }
        let is_entry = |it: &(Vec<u8>, Vec<u8>)| it.0.starts_with(b"activity/");
        let records = Table::new("records");
        // One of the newest entries and the oldest one cannot be read.
        let entries = rig.kv.entries(records).into_iter().filter(is_entry);
        let mut entries: Vec<_> = entries.collect();
        entries.sort();
        for at in [0, 390] {
            let (key, mut value) = entries[at].clone();
            *value.last_mut().unwrap() ^= 1;
            rig.kv.tamper(records, key, value);
        }
        rig.act(Action::OpenActivity);
        let said = rig.listed().count_words().unwrap();
        assert_eq!(said, "The newest 100 of up to 399 changes");
        let said = rig.listed().unreadable_words().unwrap();
        assert!(said.starts_with("1 entry of the log cannot be read"));
        assert!(said.contains("there may be more"), "{said}");
        for _ in 0..2 {
            rig.ask_log(ActivityDeed::More);
        }
        assert!(rig.listed().has_more());
        let said = rig.listed().count_words().unwrap();
        assert_eq!(said, "The newest 300 of 398 changes");
        let said = rig.listed().unreadable_words().unwrap();
        assert!(said.starts_with("2 entries of the log cannot be read"));
        assert!(!said.contains("there may be more"), "{said}");
    }

    #[test]
    fn is_written_to_a_file_with_only_what_was_asked_for() {
        covers!("JOB-122");
        let (mut rig, _, _) = Rig::with_alice();
        rig.renames("Alicia");
        let picker = FakeFilePicker::new();
        rig.front.files = Some(Arc::new(picker.clone()));
        for (values, before_images) in [(false, false), (true, false), (false, true)] {
            let (sink, written) = FakeFileSink::new();
            picker.choose_save(Some(sink));
            rig.ask_log(ActivityDeed::AskExport);
            assert_eq!(rig.front.data.log, Some(ExportParams::default()));
            rig.front.data.log = Some(ExportParams {
                values,
                before_images,
            });
            rig.front.export_log();
            rig.settle();
            let text = String::from_utf8(written.get().unwrap()).unwrap();
            assert!(text.starts_with(r#"{"firecraft":"activity""#));
            assert_eq!(text.contains("Alicia"), values);
            assert_eq!(text.contains("9007199254740993"), before_images);
            let Some(Outcome::Done(said)) = rig.front.data.outcomes.last() else {
                panic!("it is not said that it was written");
            };
            assert_eq!(said.contains("left out"), !(values && before_images));
        }
        assert_eq!(picker.save_requests()[0], "firecraft-activity.jsonl");
    }

    #[test]
    fn says_so_when_its_file_cannot_be_written_and_can_be_written_again() {
        covers!("JOB-122");
        let mut rig = Rig::new();
        rig.creates("one");
        let picker = FakeFilePicker::new();
        rig.front.files = Some(Arc::new(picker.clone()));
        for step in [FakeFileSink::WRITE, FakeFileSink::FINISH] {
            let (sink, written) = FakeFileSink::new();
            let full = Error::new(Category::Internal, error_code!("file.write_failed"));
            sink.faults().fail_next(step, full);
            picker.choose_save(Some(sink));
            rig.ask_log(ActivityDeed::AskExport);
            rig.front.export_log();
            rig.settle();
            assert!(written.get().is_none());
            let last = rig.front.data.outcomes.last();
            assert!(matches!(last, Some(Outcome::Failed(_))), "{step}");
        }
        let (sink, written) = FakeFileSink::new();
        picker.choose_save(Some(sink));
        rig.ask_log(ActivityDeed::AskExport);
        rig.front.export_log();
        rig.settle();
        assert!(written.get().is_some());
        let last = rig.front.data.outcomes.last();
        assert!(matches!(last, Some(Outcome::Done(_))));
    }
}
