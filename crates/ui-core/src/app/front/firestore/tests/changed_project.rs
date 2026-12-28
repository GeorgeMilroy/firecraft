//! What was read of one project is never acted on in another: a connection that an import turned
//! into another project's, or into one to another emulator or to the real project, under the same ID.

#[cfg(test)]
mod a_connection_that_leads_elsewhere {
    use firecraft_engine::commands::settings::{
        Choice, ConnectionChoice, Export, ExportParams, FileSection, Import, ImportParams,
    };
    use firecraft_model::firestore::{DocumentPath, Timestamp};
    use firecraft_testkit::covers;
    use serde_json::{Value as Json, json};

    use super::super::{Action, Found, Mood, Reading, Rig, TabId};
    use crate::app::front::firestore::library::{LibraryDeed, Naming, Part, Reach};
    use crate::app::front::firestore::many::{Among, Doing};
    use crate::app::front::firestore::spot::Spot;
    use crate::app::front::firestore::writing::{Answer, Landed, Now, Sheet, WriteDeed};
    use crate::app::front::leaving::Leave;
    use crate::data_views::editors::Draft;
    use crate::status::Status;

    const ONE: &str = "users/u0001";
    const OLD: &str = "demo-project";
    const NEW: &str = "other-project";

    impl Rig {
        /// Imports the connection as `change` has it, over the one there is. The interface does not
        /// know of it yet.
        pub(in super::super) fn replaces(&self, change: impl Fn(&mut Json)) {
            let file = self.call::<Export>(ExportParams {
                sections: Some(vec![FileSection::Connections]),
            });
            let mut file: Json = serde_json::from_str(&file.contents).unwrap();
            let all = file["connections"].as_array_mut().unwrap();
            let id = json!(self.connection);
            change(all.iter_mut().find(|it| it["id"] == id).unwrap());
            let params = |confirmed: Vec<String>| ImportParams {
                contents: file.to_string(),
                sections: vec![FileSection::Connections],
                apply: !confirmed.is_empty(),
                confirmed,
                connections: vec![ConnectionChoice {
                    id: self.connection.clone(),
                    choice: Choice::Replace,
                    name: None,
                }],
                queries: Default::default(),
            };
            let _ = self.call::<Import>(params(Vec::new()));
            let of = ["environment", "credential", "hosts"];
            let of = of.map(|what| format!("connection:{}:{what}", self.connection));
            let _ = self.call::<Import>(params(of.to_vec()));
        }

        fn is_of(&self, project: &str) {
            self.replaces(|it| it["projectId"] = json!(project));
        }

        /// The same, which the interface knows then.
        fn becomes(&mut self, project: &str) {
            self.is_of(project);
            self.settle();
            self.forget();
        }

        fn has_nothing_of(&self, tab: TabId) -> String {
            let collection = self.front.firestore.collection(tab).unwrap();
            assert!(collection.rows().is_empty() && !collection.is_read());
            assert!(collection.selected().is_empty() && collection.current().is_none());
            assert!(!collection.has_next() && !collection.is_loading());
            collection.halted().unwrap().report.message.clone()
        }

        fn left(&self, tab: TabId) -> Option<u64> {
            let left = self.front.firestore.left_edit(tab);
            left.map(|edit| edit.number)
        }
    }

    /// Two documents of three in the tab, one of them selected.
    fn users() -> (Rig, TabId, Spot) {
        let mut rig = Rig::with_users(3);
        let tab = rig.open("users");
        rig.collection(tab).select([1, 2], Some(1));
        let one = rig.root().at(ONE);
        (rig, tab, one)
    }

    fn number(text: &str) -> Draft {
        Draft::Integer(text.to_owned())
    }

    #[test]
    fn has_no_count_of_the_project_before() {
        covers!("ARC-052", "FS-010");
        let mut rig = Rig::with_orders();
        let orders = rig.root().at("orders");
        rig.read(Reading::Count(orders.clone()));
        assert!(rig.front.firestore.count_of(&orders).is_some());
        rig.becomes(NEW);
        assert!(rig.front.firestore.count_of(&orders).is_none());
    }

    #[test]
    fn is_no_database_that_a_query_is_saved_for() {
        covers!("ARC-052", "FS-056");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.read(Reading::Library(LibraryDeed::Name(Naming::Written(tab))));
        let saving = rig.front.firestore.library.saving.as_mut().unwrap();
        saving.change(|form| {
            form.name = String::from("Mine");
            form.reach = Reach::Databases;
        });
        assert_eq!(saving.databases.chosen().count(), 1);
        rig.becomes(NEW);
        let saving = rig.front.firestore.library.saving.as_ref().unwrap();
        assert_eq!(saving.databases.chosen().count(), 0);
        assert_eq!(saving.name, "Mine");
        let (part, said) = saving.problem.as_ref().unwrap();
        assert_eq!(*part, Part::Databases);
        assert!(said.contains("leads elsewhere"), "{said}");
        rig.read(Reading::Save { replace: false });
        let library = &rig.front.firestore.library;
        assert!(library.saving.is_some(), "nothing is saved for no database");
    }

    #[test]
    fn has_its_rows_dropped_and_no_change_goes_out_for_them() {
        covers!("LOC-041", "UX-365");
        let (mut rig, tab, one) = users();
        let before = rig.collection(tab).loads();
        rig.becomes(NEW);
        let why = rig.has_nothing_of(tab);
        assert!(why.contains("another project now"), "{why}");
        assert_ne!(rig.collection(tab).loads(), before, "a table draws it anew");
        // What was offered for the rows of before finds none.
        let wish = crate::app::front::firestore::many::Wish {
            spots: vec![one.clone()],
            left_out: 0,
            of: None,
            among: Among::Picked,
            doing: Doing::Remove,
            field: String::from("n"),
        };
        for deed in [
            WriteDeed::Delete(tab, vec![one.clone()], Among::Picked, 0, None),
            WriteDeed::Duplicate(tab, one.clone()),
            WriteDeed::Edit(tab, one.clone()),
            WriteDeed::ChangeMany(tab, wish),
        ] {
            let _ = rig.news();
            rig.write(deed.clone());
            assert!(rig.sheet().is_none(), "{deed:?}");
            assert!(rig.front.firestore.writing.edits().is_empty(), "{deed:?}");
        }
        assert_eq!(rig.sent(), 0);
        // Read again, it is the new project's, and what is there can be changed.
        rig.read(Reading::Again(tab));
        assert_eq!(rig.ids(tab).len(), 3);
        let this = rig.collection(tab).this().project().to_owned();
        assert_eq!(this, NEW);
        rig.write(WriteDeed::Delete(tab, vec![one], Among::Picked, 0, None));
        rig.agree();
        assert!(rig.held(ONE).is_none());
    }

    #[test]
    fn keeps_the_query_of_a_tab_without_what_it_was_answered() {
        covers!("LOC-041");
        let (mut rig, tab, _) = users();
        let query = r#"{"from": [{"collectionId": "users"}], "limit": 2}"#;
        rig.collection(tab).builder.paste(query);
        rig.read(Reading::Run(tab));
        assert_eq!(rig.ids(tab).len(), 2);
        rig.becomes(NEW);
        let _ = rig.has_nothing_of(tab);
        assert_eq!(rig.sent(), 0);
        rig.read(Reading::Again(tab));
        assert_eq!(rig.ids(tab).len(), 2);
        let sent = rig.network.sent.lock().unwrap().clone();
        assert!(sent.iter().all(|path| path.contains(NEW)), "{sent:?}");
    }

    #[test]
    fn at_another_emulator_or_the_real_project_is_another_place_too() {
        covers!("LOC-041");
        let (mut rig, tab, _) = users();
        rig.replaces(|it| it["emulators"][0]["address"] = json!("http://127.0.0.1:8081"));
        rig.settle();
        let why = rig.has_nothing_of(tab);
        assert!(why.contains("another address"), "{why}");

        let (mut rig, tab, one) = users();
        let edit = rig.edit(tab, &one);
        rig.types(edit, "n", number("77"));
        rig.replaces(|it| {
            it["method"] = json!("pastedToken");
            it["environment"] = json!("development");
            it["emulators"] = json!([]);
        });
        rig.settle();
        let why = rig.has_nothing_of(tab);
        assert!(why.contains("real project now"), "{why}");
        let writing = &rig.front.firestore.writing;
        let said = writing.edit(edit).unwrap().problem().unwrap();
        assert!(said.message.contains("another place"), "{}", said.message);

        // A name is no other place.
        let (mut rig, tab, _) = users();
        rig.change_connection(Some("Renamed"), None);
        assert_eq!(rig.ids(tab).len(), 3);
    }

    #[test]
    fn keeps_what_was_typed_to_be_copied_and_never_saves_it() {
        covers!("LOC-041", "UX-365");
        let (mut rig, tab, one) = users();
        let edit = rig.edit(tab, &one);
        rig.types(edit, "n", number("77"));
        // Another in which nothing is typed says nothing any more.
        let other = rig.edit(tab, &rig.root().at("users/u0002"));
        rig.write(WriteDeed::Review(edit));
        rig.becomes(NEW);
        let writing = &rig.front.firestore.writing;
        assert!(writing.edit(other).is_none());
        let left = writing.edit(edit).unwrap();
        assert!(left.is_elsewhere() && left.is_unsaved() && !left.can_be_saved());
        let said = left.problem().unwrap();
        assert!(said.message.contains("another project"), "{}", said.message);
        assert!(rig.front.workspace.tab(tab).unwrap().unsaved());
        assert_eq!(rig.left(tab), Some(edit));
        // The question from before sends nothing, nor does a new one or leaving with Save.
        assert!(matches!(rig.sheet(), Some(Sheet::Review(_))));
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.news().last().unwrap().status, Status::Danger);
        rig.write(WriteDeed::Review(edit));
        assert!(rig.sheet().is_none());
        rig.read(Reading::Again(tab));
        assert!(rig.front.leaving().is_some(), "it is asked first");
        assert!(rig.front.why_not_saved().unwrap().contains("elsewhere"));
        let asked = rig.front.leaving().unwrap().number;
        rig.front.answer_leaving(asked, Leave::Save);
        rig.settle();
        assert_eq!((rig.sent(), rig.left(tab)), (0, Some(edit)));
        // The document that is there now is another one, and is edited on its own.
        rig.read(Reading::OpenInNewTab(one.clone()));
        let there = rig.front.firestore_tab().unwrap().0;
        assert!(!rig.front.workspace.tab(there).unwrap().unsaved());
        let new = rig.edit(there, &one);
        assert_ne!(new, edit);
        rig.types(new, "n", number("5"));
        rig.send(new);
        rig.agree();
        assert_eq!(rig.held(ONE).unwrap()["n"]["integerValue"], "5");
        rig.read(Reading::Again(tab));
        let asked = rig.front.leaving().unwrap().number;
        rig.front.answer_leaving(asked, Leave::Discard);
        rig.settle();
        assert_eq!((rig.left(tab), rig.ids(tab).len()), (None, 3));
    }

    #[test]
    fn has_an_edit_saved_once_it_leads_back() {
        covers!("UX-365");
        let (mut rig, tab, one) = users();
        let edit = rig.edit(tab, &one);
        rig.types(edit, "n", number("77"));
        rig.becomes(NEW);
        rig.becomes(OLD);
        let _ = rig.has_nothing_of(tab);
        assert_eq!(rig.left(tab), Some(edit));
        rig.send(edit);
        rig.agree();
        assert_eq!(rig.held(ONE).unwrap()["n"]["integerValue"], "77");
    }

    #[test]
    fn is_refused_by_the_engine_while_the_interface_does_not_know() {
        covers!("LOC-041", "SEC-052");
        // An edit that was looked at, and what is asked for on rows that are still shown.
        let edits = |rig: &mut Rig, tab: TabId, one: &Spot| {
            let edit = rig.edit(tab, one);
            rig.types(edit, "n", number("77"));
            rig.write(WriteDeed::Review(edit));
            rig.sheet().unwrap().number()
        };
        let (mut rig, tab, one) = users();
        let asked = edits(&mut rig, tab, &one);
        rig.is_of(NEW);
        rig.forget();
        rig.ask(Reading::Write(WriteDeed::Answer(asked, Answer::Yes)));
        rig.settle();
        assert_eq!(rig.sent(), 0);
        assert!(rig.sheet().is_none(), "nothing is asked for it either");
        let writing = &rig.front.firestore.writing;
        assert!(writing.edits()[0].is_unsaved());

        for copy in [false, true] {
            let (mut rig, tab, one) = users();
            rig.is_of(NEW);
            rig.forget();
            if copy {
                rig.ask(Reading::Write(WriteDeed::Duplicate(tab, one)));
                let number = rig.sheet().unwrap().number();
                let writing = &mut rig.front.firestore.writing;
                let making = writing.making_mut(number).unwrap();
                making.set_id(String::from("copy"));
                rig.ask(Reading::Write(WriteDeed::Answer(number, Answer::Yes)));
            } else {
                let deed = WriteDeed::Delete(tab, vec![one], Among::Picked, 0, None);
                rig.ask(Reading::Write(deed));
            }
            rig.settle();
            assert_eq!(rig.sent(), 0, "{copy}");
            assert!(!matches!(rig.sheet(), Some(Sheet::Question(_))), "{copy}");
            assert!(rig.held(ONE).is_some() && rig.held("users/copy").is_none());
        }
    }

    #[test]
    fn has_no_change_undone_that_was_made_before() {
        covers!("LOC-041", "JOB-140");
        let (mut rig, tab, one) = users();
        rig.write(WriteDeed::Delete(tab, vec![one], Among::Picked, 0, None));
        rig.agree();
        assert!(rig.held(ONE).is_none());
        let done = rig.front.firestore.writing.last().unwrap().clone();
        rig.becomes(NEW);
        let _ = rig.news();
        rig.write(WriteDeed::Undo(done));
        let said = rig.news().last().unwrap().text.clone();
        assert!(said.contains("does not reach what it reached"), "{said}");
        rig.undo_last();
        let Some(Sheet::Passing(passing)) = rig.sheet() else {
            panic!("it says why");
        };
        assert!(passing.next.is_none());
        assert_eq!(rig.sent(), 0);
        assert!(rig.held(ONE).is_none());
        // It is the last change still, and can be undone once the connection leads back.
        rig.answer_sheet(Answer::No);
        rig.becomes(OLD);
        rig.undo_last();
        rig.agree();
        assert!(rig.held(ONE).is_some());
    }

    #[test]
    fn has_open_questions_refused_with_what_they_hold() {
        covers!("LOC-041", "SEC-052");
        let (mut rig, tab, one) = users();
        rig.write(WriteDeed::Delete(tab, vec![one], Among::Picked, 0, None));
        rig.becomes(NEW);
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.sent(), 0);
        assert_eq!(rig.news().last().unwrap().status, Status::Danger);

        let (mut rig, tab, _) = users();
        let users = rig.root().at("users");
        rig.write(WriteDeed::Create(tab, users));
        let number = rig.sheet().unwrap().number();
        let writing = &mut rig.front.firestore.writing;
        let making = writing.making_mut(number).unwrap();
        making.set_id(String::from("mine"));
        rig.becomes(NEW);
        rig.answer_sheet(Answer::Yes);
        let writing = &mut rig.front.firestore.writing;
        let making = writing.making_mut(number).unwrap();
        assert!(making.problem.is_some() && making.id == "mine", "it stays");
        assert_eq!(rig.sent(), 0);
        assert!(rig.held("users/mine").is_none());
    }

    #[test]
    fn has_its_documents_peeks_and_kept_tabs_emptied() {
        covers!("LOC-041", "UX-312");
        let (mut rig, tab, one) = users();
        rig.read(Reading::Peek {
            spot: one.clone(),
            line: None,
            told: false,
        });
        assert!(rig.front.firestore.peek().unwrap().is_from_tab());
        rig.becomes(NEW);
        let peek = rig.front.firestore.peek().unwrap();
        assert!(!peek.is_from_tab() && !peek.asks());
        let shown = peek.shown_document().unwrap();
        assert!(shown.found().is_none() && shown.halted().is_some());
        rig.read(Reading::ReadPeek);
        let sent = rig.network.sent.lock().unwrap().clone();
        assert!(sent.len() == 1 && sent[0].contains(NEW), "{sent:?}");
        rig.read(Reading::ClosePeek);

        rig.read(Reading::OpenInNewTab(one.clone()));
        let there = rig.front.firestore_tab().unwrap().0;
        let document = |rig: &Rig| {
            let document = rig.front.firestore.document(there).unwrap();
            let is = matches!(document.found(), Some(Found::Document(_)));
            (is, document.halted().is_some())
        };
        assert_eq!(document(&rig), (true, false));
        rig.becomes(OLD);
        assert_eq!(document(&rig), (false, true));
        rig.write(WriteDeed::Edit(there, one));
        assert!(rig.front.firestore.writing.edits().is_empty());
        rig.act(Action::ShowTab(tab));
        let _ = rig.has_nothing_of(tab);
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn lets_go_of_what_was_on_its_way() {
        covers!("LOC-041");
        let (mut rig, tab, one) = users();
        // A document that is only partly known is read before it is edited, and a page is read again.
        rig.ask(Reading::Refresh(tab));
        rig.is_of(NEW);
        rig.settle();
        let _ = rig.has_nothing_of(tab);
        // A change that was sent before ends, and is shown nowhere.
        let (mut rig, tab, _) = users();
        let edit = rig.edit(tab, &one.clone());
        rig.types(edit, "n", number("77"));
        rig.write(WriteDeed::Review(edit));
        let asked = rig.sheet().unwrap().number();
        rig.ask(Reading::Write(WriteDeed::Answer(asked, Answer::Yes)));
        rig.spawner.run_until_stalled();
        rig.is_of(NEW);
        rig.settle();
        let _ = rig.has_nothing_of(tab);
    }

    #[test]
    fn is_told_nothing_by_a_change_that_ends_after_the_new_project_was_read() {
        covers!("LOC-041");
        let (mut rig, tab, one) = users();
        let led = |rig: &Rig| rig.front.firestore.leads[&rig.connection].clone();
        let before = led(&rig);
        let old = rig.collection(tab).this().clone();
        rig.becomes(NEW);
        rig.read(Reading::Again(tab));
        assert_eq!(rig.ids(tab).len(), 3);
        let deleted = |to| Landed {
            spot: one.clone(),
            to,
            this: old.clone(),
            path: DocumentPath::from_text(ONE).unwrap(),
            now: Now::Gone(Timestamp::parse_rfc3339("2026-12-22T00:00:00Z").ok()),
        };
        rig.front.firestore.land(deleted(before));
        assert_eq!(
            rig.there(tab).len(),
            3,
            "the document of the new project is there"
        );
        let now = led(&rig);
        rig.front.firestore.land(deleted(now));
        assert_eq!(rig.there(tab).len(), 2);
    }

    #[test]
    fn has_the_databases_and_collections_listed_anew() {
        covers!("LOC-041");
        let (mut rig, _, _) = users();
        let id = rig.connection.clone();
        let root = rig.root();
        rig.read(Reading::Browse(id.clone()));
        rig.read(Reading::Toggle(root.clone()));
        assert!(rig.front.firestore.listed(&root).unwrap().is_read());
        rig.becomes(NEW);
        let state = &rig.front.firestore;
        assert!(state.databases(&id).is_none() && !state.is_service_open(&id));
        assert!(state.listed(&root).is_none() && !state.is_open(&root));
        rig.read(Reading::Toggle(root.clone()));
        let sent = rig.network.sent.lock().unwrap().clone();
        assert!(!sent.is_empty() && sent.iter().all(|path| path.contains(NEW)));
        // The tab of the database says why it is empty.
        rig.read(Reading::Open(root.clone()));
        rig.becomes(OLD);
        let listed = rig.front.firestore.listed(&root).unwrap();
        assert!(!listed.is_read() && listed.halted().is_some());
    }

    /// The answer to what `send` sends is lost, and the log keeps nothing to compare with, so that
    /// the document itself is read to find out.
    fn loses(rig: &mut Rig, applied: bool, send: impl Fn(&mut Rig)) {
        rig.set("undo.capture", false);
        *rig.network.lost.lock().unwrap() = Some(applied);
        send(rig);
        rig.wait();
        rig.mood(Mood::Answers);
        rig.forget();
    }

    /// Asks for `check`, and has the connection lead elsewhere once the log has answered.
    fn moved_after_the_log(rig: &mut Rig, check: WriteDeed, change: impl Fn(&mut Json)) {
        rig.ask(Reading::Write(check));
        rig.spawner.run_until_stalled();
        rig.replaces(change);
        rig.settle();
    }

    #[test]
    fn has_no_save_called_made_by_a_document_of_another_project() {
        covers!("LOC-041", "UX-365", "ARC-052");
        let project: fn(&mut Json) = |it| it["projectId"] = json!(NEW);
        let address: fn(&mut Json) =
            |it| it["emulators"][0]["address"] = json!("http://127.0.0.1:8081");
        for change in [project, address] {
            let (mut rig, tab, one) = users();
            let edit = rig.edit(tab, &one);
            rig.types(edit, "n", number("77"));
            loses(&mut rig, true, |rig| rig.send(edit));
            moved_after_the_log(&mut rig, WriteDeed::Check(edit), change);
            assert_eq!(rig.sent(), 0, "it is read elsewhere");
            let state = rig.front.firestore.writing.edit(edit).unwrap();
            assert_eq!(state.is_unknown(), Some(false), "it is judged");
            assert!(state.problem().is_some());
            // Asked again, nothing is read either, until it leads back.
            rig.write(WriteDeed::Check(edit));
            assert_eq!(rig.sent(), 0);
            rig.replaces(|it| {
                it["projectId"] = json!(OLD);
                it["emulators"][0]["address"] = json!("http://127.0.0.1:8080");
            });
            rig.settle();
            rig.write(WriteDeed::Check(edit));
            assert_eq!(rig.sent(), 1);
            assert!(
                rig.front.firestore.writing.edit(edit).is_none(),
                "it was saved"
            );
        }
    }

    #[test]
    fn has_no_new_document_called_created_by_one_of_another_project() {
        covers!("LOC-041", "UX-365", "ARC-052");
        for applied in [true, false] {
            let (mut rig, tab, _) = users();
            rig.write(WriteDeed::Create(tab, rig.root().at("users")));
            let number = rig.sheet().unwrap().number();
            let writing = &mut rig.front.firestore.writing;
            writing
                .making_mut(number)
                .unwrap()
                .set_id(String::from("mine"));
            loses(&mut rig, applied, |rig| {
                rig.write(WriteDeed::Answer(number, Answer::Yes));
            });
            let check = WriteDeed::Answer(number, Answer::Check);
            moved_after_the_log(&mut rig, check.clone(), |it| it["projectId"] = json!(NEW));
            assert_eq!(rig.sent(), 0, "it is read elsewhere");
            let making = |rig: &mut Rig| {
                let making = rig.front.firestore.writing.making_mut(number);
                making.map(|making| (making.is_unknown(), making.problem.is_some()))
            };
            assert_eq!(making(&mut rig), Some((Some(false), true)), "{applied}");
            rig.is_of(OLD);
            rig.settle();
            rig.write(check);
            assert_eq!(rig.sent(), 1);
            assert_ne!(making(&mut rig), Some((Some(false), true)), "{applied}");
        }
    }

    /// What was asked in a dialog that a change of before opened.
    type Asked = fn(&mut Rig, TabId, &Spot);

    fn theirs(rig: &Rig) {
        rig.other_writes(ONE, json!({"n": {"integerValue": "9"}}));
    }

    /// A deletion that found the document changed: both versions are shown, and Yes deletes the
    /// one that others wrote.
    fn deletes(rig: &mut Rig, tab: TabId, one: &Spot) {
        theirs(rig);
        rig.write(WriteDeed::Delete(
            tab,
            vec![one.clone()],
            Among::Picked,
            0,
            None,
        ));
        rig.answer_sheet(Answer::Yes);
    }

    /// The same for the undo of a save.
    fn undoes(rig: &mut Rig, tab: TabId, one: &Spot) {
        let edit = rig.edit(tab, one);
        rig.types(edit, "n", number("77"));
        rig.send(edit);
        theirs(rig);
        rig.undo_last();
        rig.agree();
    }

    /// Answers Yes to what is open before the interface has heard of anything new.
    fn yes_unheard(rig: &mut Rig) {
        let asked = rig.sheet().unwrap().number();
        rig.ask(Reading::Write(WriteDeed::Answer(asked, Answer::Yes)));
        rig.settle();
    }

    #[test]
    fn has_no_newer_version_deleted_or_undone_that_was_shown_before() {
        covers!("LOC-041", "SEC-052", "JOB-132");
        let nine = json!({"n": {"integerValue": "9"}});
        let ways: [(&str, Asked); 2] = [("delete theirs", deletes), ("undo", undoes)];
        for (what, asks) in ways {
            // The second question comes after the first one was answered, and holds no less.
            for answered in [0, 1] {
                for known in [true, false] {
                    let at = format!("{what}, {answered} answered, known: {known}");
                    let (mut rig, tab, one) = users();
                    asks(&mut rig, tab, &one);
                    assert!(matches!(rig.sheet(), Some(Sheet::Differs(_))), "{at}");
                    if answered == 1 {
                        rig.answer_sheet(Answer::Yes);
                        assert!(matches!(rig.sheet(), Some(Sheet::Question(_))), "{at}");
                    }
                    rig.is_of(NEW);
                    if known {
                        rig.settle();
                    }
                    rig.forget();
                    yes_unheard(&mut rig);
                    assert_eq!(rig.sent(), 0, "{at}");
                    assert!(!matches!(rig.sheet(), Some(Sheet::Question(_))), "{at}");
                    assert_eq!(rig.held(ONE), Some(nine.clone()), "{at}");
                    assert_eq!(rig.news().last().unwrap().status, Status::Danger, "{at}");

                    // Changed and changed back, it is what it was, and so is the question.
                    let (mut rig, tab, one) = users();
                    asks(&mut rig, tab, &one);
                    if answered == 1 {
                        rig.answer_sheet(Answer::Yes);
                    }
                    for project in [NEW, OLD] {
                        rig.is_of(project);
                        if known {
                            rig.settle();
                        }
                    }
                    yes_unheard(&mut rig);
                    rig.agree();
                    assert_ne!(rig.held(ONE), Some(nine.clone()), "{at}");
                }
            }
        }
    }

    #[test]
    fn has_no_edit_written_over_what_others_wrote() {
        covers!("LOC-041");
        for known in [true, false] {
            let (mut rig, tab, one) = users();
            let edit = rig.edit(tab, &one);
            rig.types(edit, "n", number("77"));
            theirs(&rig);
            rig.send(edit);
            assert!(matches!(rig.sheet(), Some(Sheet::Meanwhile { .. })));
            rig.is_of(NEW);
            if known {
                rig.settle();
            }
            rig.forget();
            let asked = rig.sheet().unwrap().number();
            let over = WriteDeed::Answer(asked, Answer::Overwrite);
            rig.ask(Reading::Write(over));
            rig.settle();
            while let Some(Sheet::Review(_) | Sheet::Question(_)) = rig.sheet() {
                rig.answer_sheet(Answer::Yes);
            }
            assert_eq!(rig.commits(), 0, "{known}");
            assert_eq!(rig.held(ONE).unwrap()["n"]["integerValue"], "9");
            let state = rig.front.firestore.writing.edit(edit).unwrap();
            assert!(state.is_unsaved(), "{known}: what was typed is lost");
        }
    }

    #[test]
    fn has_nothing_done_to_several_new_or_undone_documents_unheard() {
        covers!("LOC-041", "SEC-052");
        let several = |rig: &mut Rig, tab: TabId, one: &Spot| {
            let two = vec![one.clone(), rig.root().at("users/u0002")];
            rig.write(WriteDeed::Delete(tab, two, Among::Picked, 0, None));
        };
        let new = |rig: &mut Rig, tab: TabId, _: &Spot| {
            let users = rig.root().at("users");
            rig.write(WriteDeed::Create(tab, users));
            let number = rig.sheet().unwrap().number();
            let writing = &mut rig.front.firestore.writing;
            let making = writing.making_mut(number).unwrap();
            making.set_id(String::from("mine"));
        };
        let many = |rig: &mut Rig, tab: TabId, one: &Spot| {
            let wish = crate::app::front::firestore::many::Wish {
                spots: vec![one.clone()],
                left_out: 0,
                of: None,
                among: Among::Picked,
                doing: Doing::Remove,
                field: String::from("n"),
            };
            rig.write(WriteDeed::ChangeMany(tab, wish));
        };
        let undo = |rig: &mut Rig, tab: TabId, one: &Spot| {
            rig.write(WriteDeed::Delete(
                tab,
                vec![one.clone()],
                Among::Picked,
                0,
                None,
            ));
            rig.agree();
        };
        let all: [(&str, Asked); 4] = [
            ("several", several),
            ("new", new),
            ("many", many),
            ("undo", undo),
        ];
        for (what, begins) in all {
            for back in [false, true] {
                let at = format!("{what}, back: {back}");
                let (mut rig, tab, one) = users();
                begins(&mut rig, tab, &one);
                let held = |rig: &Rig| {
                    ["users/u0000", ONE, "users/u0002", "users/mine"].map(|path| rig.held(path))
                };
                let before = held(&rig);
                rig.is_of(NEW);
                if back {
                    rig.is_of(OLD);
                }
                rig.forget();
                let deed = match rig.sheet() {
                    Some(Sheet::Many(many)) => {
                        WriteDeed::Answer(many.number, Answer::Change(many.revision))
                    }
                    Some(sheet) => WriteDeed::Answer(sheet.number(), Answer::Yes),
                    None => {
                        let last = rig.front.firestore.writing.last().unwrap();
                        WriteDeed::Undo(last.clone())
                    }
                };
                rig.ask(Reading::Write(deed));
                rig.settle();
                rig.agree();
                if back {
                    assert_ne!(held(&rig), before, "{at}");
                } else {
                    assert_eq!((rig.sent(), held(&rig)), (0, before), "{at}");
                }
            }
        }
    }

    #[test]
    fn has_a_change_undone_after_all_once_it_leads_back() {
        covers!("LOC-041", "JOB-140", "FS-302");
        let (mut rig, tab, one) = users();
        rig.write(WriteDeed::Delete(tab, vec![one], Among::Picked, 0, None));
        rig.agree();
        // The interface asks before it has heard of the change, and the engine refuses.
        rig.is_of(NEW);
        rig.forget();
        let done = rig.front.firestore.writing.last().unwrap().clone();
        rig.ask(Reading::Write(WriteDeed::Undo(done.clone())));
        rig.settle();
        assert_eq!(rig.sent(), 0);
        assert!(rig.held(ONE).is_none());
        // That says nothing of the change itself.
        rig.becomes(OLD);
        assert_eq!(rig.front.firestore.writing.last(), Some(&done));
        rig.undo_last();
        rig.agree();
        assert!(rig.held(ONE).is_some());
    }
}
