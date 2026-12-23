//! Changing documents: a change reaches the document and the version that the user confirmed, and
//! nothing that was typed is lost.

#[cfg(test)]
mod a_change {
    use std::collections::BTreeSet;
    use std::time::Duration;

    use firecraft_engine::commands::connections::{Update, UpdateParams};
    use firecraft_model::firestore::{FieldPath, Kind, Value};
    use firecraft_ports::fakes::block_on;
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::{Action, Mood, Reading, Rig};
    use crate::app::front::firestore::drafts::Form;
    use crate::app::front::firestore::spot::Spot;
    use crate::app::front::firestore::versions::Pick;
    use crate::app::front::firestore::writing::{
        Answer, Asks, Done, News, Question, Sheet, What, WriteDeed,
    };
    use crate::app::front::leaving::Leave;
    use crate::app::workspace::model::TabId;
    use crate::data_views::diff::ChangeKind;
    use crate::data_views::editor_ops::Op;
    use crate::data_views::editors::Draft;
    use crate::status::Status;

    const ALICE: &str = "users/alice";

    fn text(text: &str) -> Draft {
        Draft::String(text.to_owned())
    }

    fn alice() -> serde_json::Value {
        json!({
            "name": {"stringValue": "Alice"},
            "big": {"integerValue": "9007199254740993"},
            "nan": {"doubleValue": "NaN"},
            "zero": {"doubleValue": -0.0},
            "at": {"timestampValue": "2026-05-04T03:02:01.123456Z"},
        })
    }

    impl Rig {
        /// A rig with two documents, and the tab of the first of them.
        fn with_alice() -> (Self, TabId, Spot) {
            let mut rig = Self::new();
            rig.put(ALICE, alice());
            rig.put("users/bob", json!({"name": {"stringValue": "Bob"}}));
            let tab = rig.open(ALICE);
            let spot = rig.root().at(ALICE);
            rig.forget();
            (rig, tab, spot)
        }

        fn write(&mut self, deed: WriteDeed) {
            self.read(Reading::Write(deed));
        }

        /// Opens the document for editing, and gives the number of the edit.
        fn edit(&mut self, tab: TabId, spot: &Spot) -> u64 {
            self.write(WriteDeed::Edit(tab, spot.clone()));
            self.front.firestore.writing.edit_at(spot).unwrap().number
        }

        /// Types `draft` in the field `name` at the top of the document.
        fn types(&mut self, edit: u64, name: &str, draft: Draft) {
            let edit = self.front.firestore.writing.edit(edit).unwrap();
            let mut drafts = edit.drafts().borrow_mut();
            let at = drafts.entries().iter().position(|it| it.name == name);
            drafts.set_draft(&[at.unwrap()], draft);
            drop(drafts);
            self.front.mark_unsaved();
        }

        fn sheet(&self) -> Option<&Sheet> {
            self.front.firestore.writing.sheet()
        }

        fn question(&self) -> &Question {
            match self.sheet() {
                Some(Sheet::Question(question)) => question,
                _ => panic!("no question is open"),
            }
        }

        fn answer_sheet(&mut self, answer: Answer) {
            let number = self.sheet().expect("nothing is asked").number();
            self.write(WriteDeed::Answer(number, answer));
        }

        /// Lets the time pass that the engine waits before it tries again.
        fn wait(&mut self) {
            for _ in 0..20 {
                self.clock.advance(Duration::from_secs(30));
                self.settle();
            }
        }

        /// Agrees to each question that the engine asks.
        fn agree(&mut self) {
            while matches!(self.sheet(), Some(Sheet::Question(_))) {
                self.answer_sheet(Answer::Yes);
            }
        }

        /// Looks at what a save changes, and agrees.
        fn send(&mut self, edit: u64) {
            self.write(WriteDeed::Review(edit));
            assert!(matches!(self.sheet(), Some(Sheet::Review(_))));
            self.answer_sheet(Answer::Yes);
        }

        fn held(&self, path: &str) -> Option<serde_json::Value> {
            let documents = self.network.documents.lock().unwrap();
            documents.fields("(default)", path).cloned()
        }

        /// Another client writes the document.
        fn other_writes(&self, path: &str, fields: serde_json::Value) {
            let mut documents = self.network.documents.lock().unwrap();
            documents.change("(default)", path, fields);
        }

        fn commits(&self) -> usize {
            let sent = self.network.sent.lock().unwrap();
            sent.iter().filter(|path| path.ends_with(":commit")).count()
        }

        fn news(&mut self) -> Vec<News> {
            self.front.firestore.writing.take_news()
        }

        fn undo_of(&mut self) -> Done {
            let news = self.news();
            news.last().unwrap().undo.clone().unwrap().0
        }

        fn rows(&self, tab: TabId) -> Vec<String> {
            let collection = self.front.firestore.collection(tab).unwrap();
            let rows = collection.order().iter().map(|at| &collection.rows()[*at]);
            rows.map(|row| row.id.clone()).collect()
        }

        fn unsaved(&self, tab: TabId) -> bool {
            self.front.workspace.tab(tab).unwrap().unsaved()
        }

        fn mark_read_only(&mut self, read_only: bool) {
            self.change_connection(None, Some(read_only));
        }

        fn change_connection(&mut self, name: Option<&str>, read_only: Option<bool>) {
            let params = UpdateParams {
                connection: self.connection.clone(),
                name: name.map(str::to_owned),
                environment: None,
                read_only,
                quota_project: None,
                colour: None,
                notes: None,
                default_database: None,
                request_concurrency: None,
                principal_label: None,
            };
            let engine = self.engine.by(firecraft_engine::Caller::Interface);
            let given = vec![String::from("Here")];
            let mut running = engine.call_confirming::<Update>(params, given);
            self.spawner.run_until_stalled();
            let _ = block_on(running.outcome()).unwrap().unwrap();
            self.settle();
        }
    }

    // ----- saving ---------------------------------------------------------------------------

    #[test]
    fn saves_the_fields_that_were_changed_and_shows_them_without_a_read() {
        covers!("FS-012", "FS-082");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        assert_eq!(
            rig.sent(),
            0,
            "the document that is shown is not read again"
        );
        assert!(!rig.unsaved(tab));
        rig.types(edit, "name", text("Alicia"));
        assert!(rig.unsaved(tab));
        // Another client changes another field, which a save would lose if it sent the whole.
        rig.send(edit);
        assert_eq!(rig.commits(), 1);
        assert_eq!(rig.sent(), 1, "nothing is read after a save");
        let mut after = alice();
        after["name"] = json!({"stringValue": "Alicia"});
        // The values that were not touched are what they were, to the last bit.
        assert_eq!(rig.held(ALICE), Some(after));
        assert!(rig.front.firestore.writing.edit_at(&spot).is_none());
        assert!(!rig.unsaved(tab));
        let row = rig.front.firestore.document(tab).unwrap().row().unwrap();
        assert_eq!(
            row.fields.get("name"),
            Some(&Value::String("Alicia".into()))
        );
        let news = rig.news();
        assert_eq!(news.len(), 1);
        assert_eq!(news[0].status, Status::Success);
        assert!(news[0].undo.is_some());
        assert!(!news[0].text.contains("alice") && !news[0].text.contains("Alicia"));
    }

    #[test]
    fn sends_nothing_until_what_it_changes_was_shown_and_agreed_to() {
        covers!("SEC-052", "FS-084");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        // Removing a field destroys something: the difference is its confirmation.
        let drafts = rig
            .front
            .firestore
            .writing
            .edit(edit)
            .unwrap()
            .drafts()
            .clone();
        let at = drafts
            .borrow()
            .entries()
            .iter()
            .position(|it| it.name == "big");
        drafts.borrow_mut().change(Op::Remove(vec![at.unwrap()]));
        rig.write(WriteDeed::Review(edit));
        let Some(Sheet::Review(review)) = rig.sheet() else {
            panic!("what is changed is not shown");
        };
        assert_eq!(review.path, ALICE);
        assert_eq!(review.target.project, "demo-project");
        assert_eq!(review.target.name, "Here");
        assert_eq!(review.diff.changes.len(), 1);
        assert_eq!(review.diff.changes[0].kind, ChangeKind::Removed);
        assert_eq!(rig.sent(), 0);
        rig.answer_sheet(Answer::No);
        assert_eq!(rig.sent(), 0);
        assert!(rig.unsaved(tab), "what was typed is still there");
        rig.send(edit);
        assert!(rig.sheet().is_none(), "it is not asked twice");
        assert_eq!(rig.held(ALICE).unwrap().get("big"), None);
    }

    #[test]
    fn sends_only_what_was_shown() {
        covers!("SEC-052");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.write(WriteDeed::Review(edit));
        rig.types(edit, "name", text("Somebody"));
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.commits(), 0);
        assert!(rig.unsaved(tab));
    }

    #[test]
    fn answers_only_the_question_that_is_open() {
        covers!("SEC-052");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.write(WriteDeed::Review(edit));
        let first = rig.sheet().unwrap().number();
        rig.answer_sheet(Answer::No);
        rig.write(WriteDeed::Delete(tab, vec![rig.root().at("users/bob")]));
        rig.write(WriteDeed::Review(edit));
        // A second press on the button that is gone.
        rig.write(WriteDeed::Answer(first, Answer::Yes));
        assert_eq!(rig.commits(), 0);
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.commits(), 1);
    }

    #[test]
    fn is_not_sent_twice_while_it_is_under_way() {
        covers!("SEC-052");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.write(WriteDeed::Review(edit));
        let number = rig.sheet().unwrap().number();
        rig.ask(Reading::Write(WriteDeed::Answer(number, Answer::Yes)));
        rig.ask(Reading::Write(WriteDeed::Answer(number, Answer::Yes)));
        let writing = &rig.front.firestore.writing;
        assert!(writing.edit(edit).unwrap().is_saving());
        assert!(!writing.edit(edit).unwrap().is_open());
        rig.ask(Reading::Write(WriteDeed::Review(edit)));
        assert!(rig.sheet().is_none());
        rig.settle();
        assert_eq!(rig.commits(), 1);
    }

    #[test]
    fn of_a_stale_version_is_refused_and_keeps_what_was_typed() {
        covers!("UX-365");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Mine"));
        rig.types(edit, "big", Draft::Integer("5".into()));
        let mut theirs = alice();
        theirs["name"] = json!({"stringValue": "Theirs"});
        theirs["new"] = json!({"booleanValue": true});
        rig.other_writes(ALICE, theirs.clone());
        rig.send(edit);
        assert_eq!(rig.held(ALICE), Some(theirs), "nothing was written over it");
        assert!(matches!(rig.sheet(), Some(Sheet::Meanwhile { .. })));
        let state = rig.front.firestore.writing.edit(edit).unwrap();
        let meanwhile = state.meanwhile().unwrap();
        let both: Vec<bool> = meanwhile.sides.iter().map(|side| side.both).collect();
        let paths: Vec<String> = meanwhile.sides.iter().map(|it| it.path.format()).collect();
        assert_eq!(paths, ["big", "name"]);
        assert_eq!(both, [false, true]);
        assert_eq!(
            meanwhile.sides[1].theirs,
            Some(Value::String("Theirs".into()))
        );
        assert!(rig.unsaved(tab));

        // Nothing goes on before the user chose for the field that both changed.
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.commits(), 1);
        assert!(matches!(rig.sheet(), Some(Sheet::Meanwhile { .. })));
        rig.answer_sheet(Answer::Take(1, Pick::Theirs));
        rig.answer_sheet(Answer::Yes);
        // What is merged is shown before it is sent.
        let Some(Sheet::Review(review)) = rig.sheet() else {
            panic!("the merged changes are not shown");
        };
        assert_eq!(review.diff.changes.len(), 1);
        rig.answer_sheet(Answer::Yes);
        let after = rig.held(ALICE).unwrap();
        assert_eq!(after["name"], json!({"stringValue": "Theirs"}));
        assert_eq!(after["big"], json!({"integerValue": "5"}));
        assert_eq!(after["new"], json!({"booleanValue": true}));
    }

    #[test]
    fn overwrites_a_newer_version_only_after_its_own_confirmation() {
        covers!("SEC-052");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Mine"));
        rig.other_writes(ALICE, json!({"only": {"booleanValue": true}}));
        rig.send(edit);
        rig.answer_sheet(Answer::Overwrite);
        let question = rig.question();
        assert_eq!(question.what, What::Overwrite);
        assert_eq!(question.paths, [ALICE]);
        assert!(question.diff.is_some());
        let commits = rig.commits();
        rig.answer_sheet(Answer::No);
        assert_eq!(rig.commits(), commits);
        let state = rig.front.firestore.writing.edit(edit).unwrap();
        let name = Value::String("Mine".into());
        assert_eq!(
            state.verdict().fields.as_ref().unwrap().get("name"),
            Some(&name)
        );
        assert!(rig.unsaved(tab));
        rig.send(edit);
        // Removing what the other client wrote was shown.
        let mut mine = alice();
        mine["name"] = json!({"stringValue": "Mine"});
        assert_eq!(rig.held(ALICE), Some(mine));
    }

    #[test]
    fn overwrites_the_newer_version_that_was_shown_and_no_later_one() {
        covers!("SEC-052");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Mine"));
        let theirs = json!({"only": {"booleanValue": true}});
        let later = json!({"only": {"booleanValue": false}});
        rig.other_writes(ALICE, theirs);
        rig.send(edit);
        rig.answer_sheet(Answer::Overwrite);
        rig.other_writes(ALICE, later.clone());
        rig.agree();
        assert_eq!(rig.held(ALICE), Some(later));
        assert!(rig.unsaved(tab));
        rig.answer_sheet(Answer::Overwrite);
        rig.agree();
        let mut mine = alice();
        mine["name"] = json!({"stringValue": "Mine"});
        assert_eq!(rig.held(ALICE), Some(mine));
        assert!(!rig.unsaved(tab));
    }

    #[test]
    fn of_a_document_that_was_deleted_can_create_it_again_or_be_dropped() {
        covers!("UX-365");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Mine"));
        rig.network
            .documents
            .lock()
            .unwrap()
            .remove("(default)", ALICE);
        rig.send(edit);
        let state = rig.front.firestore.writing.edit(edit).unwrap();
        assert!(state.meanwhile().unwrap().now.is_none());
        assert!(rig.held(ALICE).is_none());
        assert!(rig.unsaved(tab));
        rig.answer_sheet(Answer::Yes);
        assert_eq!(
            rig.held(ALICE).unwrap()["name"],
            json!({"stringValue": "Mine"})
        );
        assert!(rig.front.firestore.writing.edit_at(&spot).is_none());
    }

    #[test]
    fn whose_answer_was_lost_is_looked_up_and_never_sent_again() {
        covers!("ARC-052");
        for applied in [true, false] {
            let (mut rig, tab, spot) = Rig::with_alice();
            let edit = rig.edit(tab, &spot);
            rig.types(edit, "name", text("Alicia"));
            *rig.network.lost.lock().unwrap() = Some(applied);
            rig.send(edit);
            rig.wait();
            let state = rig.front.firestore.writing.edit(edit).unwrap();
            assert_eq!(state.is_unknown(), Some(false), "{applied}");
            assert!(!state.is_open());
            assert!(rig.unsaved(tab));
            let commits = rig.commits();
            rig.write(WriteDeed::Review(edit));
            assert!(rig.sheet().is_none(), "it can be sent again blindly");
            // The document still cannot be read.
            rig.write(WriteDeed::Check(edit));
            let state = rig.front.firestore.writing.edit(edit).unwrap();
            assert_eq!(state.is_unknown(), Some(false));
            rig.mood(Mood::Answers);
            rig.write(WriteDeed::Check(edit));
            assert_eq!(rig.commits(), commits, "looking sends nothing");
            let state = rig.front.firestore.writing.edit(edit);
            if applied {
                assert!(state.is_none());
                assert!(rig.news().iter().any(|news| news.status == Status::Success));
            } else {
                assert!(state.unwrap().is_open());
                assert!(state.unwrap().problem().is_some());
                assert!(rig.unsaved(tab));
            }
        }
    }

    #[test]
    fn that_is_refused_keeps_what_was_typed_and_says_why() {
        covers!("UX-365");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.mood(Mood::Refuses);
        rig.send(edit);
        let state = rig.front.firestore.writing.edit(edit).unwrap();
        assert!(state.is_open());
        let problem = state.problem().unwrap();
        assert!(!problem.message.contains("Alicia") && !problem.next_step.contains("Alicia"));
        assert!(rig.unsaved(tab));
        rig.mood(Mood::Answers);
        rig.send(edit);
        assert_eq!(
            rig.held(ALICE).unwrap()["name"],
            json!({"stringValue": "Alicia"})
        );
    }

    #[test]
    fn as_typed_json_is_the_same_change() {
        covers!("FS-086");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        let drafts = rig
            .front
            .firestore
            .writing
            .edit(edit)
            .unwrap()
            .drafts()
            .clone();
        drafts.borrow_mut().switch(Form::Json).unwrap();
        assert!(!drafts.borrow().verdict().changed);
        let written = drafts.borrow().text().to_owned();
        drafts
            .borrow_mut()
            .set_text(written.replace("Alice", "Ali"));
        assert_eq!(
            drafts
                .borrow()
                .verdict()
                .edited
                .as_ref()
                .unwrap()
                .mask
                .len(),
            1
        );
        drafts
            .borrow_mut()
            .set_text(written.replace("\"Alice\"", "\"Ali"));
        let verdict = drafts.borrow().verdict().clone();
        assert!(verdict.fault.as_ref().unwrap().offset.is_some());
        // What cannot be read back is neither sent nor lost by going back to the fields.
        assert!(drafts.borrow_mut().switch(Form::Fields).is_err());
        rig.front.mark_unsaved();
        assert!(rig.unsaved(tab));
        rig.write(WriteDeed::Review(edit));
        assert!(rig.sheet().is_none());
        drafts
            .borrow_mut()
            .set_text(written.replace("Alice", "Ali"));
        rig.send(edit);
        let mut after = alice();
        after["name"] = json!({"stringValue": "Ali"});
        assert_eq!(rig.held(ALICE), Some(after));
    }

    #[test]
    fn of_a_document_that_was_read_in_part_reads_it_whole_first() {
        covers!("FS-086");
        let mut rig = Rig::new();
        rig.put(ALICE, alice());
        let tab = rig.open("users");
        let of = rig.front.firestore.collection_mut(tab).unwrap();
        let query = of
            .builder
            .checked(Default::default())
            .query
            .clone()
            .unwrap();
        of.builder.put(&firecraft_model::firestore::query::Query {
            projection: Some(vec![FieldPath::of("name").unwrap()]),
            ..query
        });
        rig.read(Reading::Run(tab));
        let of = rig.front.firestore.collection(tab).unwrap();
        assert!(of.is_partial());
        assert_eq!(of.rows()[0].fields.len(), 1);
        rig.forget();
        let spot = rig.root().at(ALICE);
        let edit = rig.edit(tab, &spot);
        assert_eq!(rig.sent(), 1);
        let state = rig.front.firestore.writing.edit(edit).unwrap();
        assert_eq!(state.opened().fields.len(), 5);
        rig.types(edit, "name", text("Alicia"));
        rig.send(edit);
        let of = rig.front.firestore.collection(tab).unwrap();
        // The row still shows only what was asked for.
        assert_eq!(of.rows()[0].fields.len(), 1);
        assert_eq!(
            of.rows()[0].fields.get("name"),
            Some(&Value::String("Alicia".into()))
        );
    }

    #[test]
    fn does_not_go_through_a_connection_that_was_marked_read_only_meanwhile() {
        covers!("SEC-050");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.write(WriteDeed::Review(edit));
        rig.mark_read_only(true);
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.commits(), 0);
        assert!(rig.unsaved(tab));
        rig.write(WriteDeed::Review(edit));
        rig.write(WriteDeed::Delete(tab, vec![spot.clone()]));
        rig.write(WriteDeed::Create(tab, spot.clone()));
        rig.write(WriteDeed::Duplicate(tab, spot));
        assert!(rig.sheet().is_none());
        assert_eq!(rig.commits(), 0);
    }

    #[test]
    fn is_not_sent_when_its_connection_is_not_what_the_question_named() {
        covers!("SEC-052");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.write(WriteDeed::Review(edit));
        rig.change_connection(Some("Elsewhere"), None);
        rig.answer_sheet(Answer::Yes);
        assert!(rig.sheet().is_none());
        assert_eq!(rig.news()[0].status, Status::Danger);
        assert!(rig.unsaved(tab));
        assert_eq!(rig.commits(), 0);

        let (mut rig, tab, spot) = Rig::with_alice();
        rig.write(WriteDeed::Delete(tab, vec![spot]));
        assert_eq!(rig.question().what, What::Delete);
        rig.change_connection(Some("Elsewhere"), None);
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.commits(), 0);
        assert!(rig.held(ALICE).is_some());
    }

    // ----- not losing what was typed ---------------------------------------------------------

    #[test]
    fn that_is_not_saved_is_asked_about_before_it_is_left() {
        covers!("UX-365");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        let other = rig.root().at("users/bob");
        for action in [
            Action::CloseTab(tab),
            Action::Firestore(Reading::Refresh(tab)),
            Action::Firestore(Reading::Open(other)),
            Action::Firestore(Reading::Back(tab)),
            Action::Firestore(Reading::Forward(tab)),
            Action::Firestore(Reading::Load(tab)),
            Action::RemoveConnection(rig.connection.clone()),
            Action::EraseAllData,
        ] {
            rig.act(action.clone());
            let leaving = rig.front.leaving().unwrap_or_else(|| panic!("{action:?}"));
            let number = leaving.number;
            assert_eq!(rig.front.left_behind()[0].path, ALICE, "{action:?}");
            assert_eq!(rig.sent(), 0, "{action:?}");
            rig.front.answer_leaving(number, Leave::Stay);
            rig.settle();
            assert!(rig.unsaved(tab), "{action:?}");
            assert!(rig.front.leaving().is_none());
        }
        assert!(!rig.front.may_quit());
        assert!(!rig.front.quits());
        let number = rig.front.leaving().unwrap().number;
        rig.front.answer_leaving(number, Leave::Discard);
        assert!(rig.front.quits());
        assert_eq!(rig.commits(), 0);
    }

    #[test]
    fn is_saved_before_what_was_asked_for_goes_on() {
        covers!("UX-365");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.act(Action::CloseTab(tab));
        let number = rig.front.leaving().unwrap().number;
        rig.front.answer_leaving(number, Leave::Save);
        assert!(
            rig.front.workspace.tab(tab).is_some(),
            "it waits for the save"
        );
        assert!(rig.front.only_waits());
        rig.settle();
        assert_eq!(
            rig.held(ALICE).unwrap()["name"],
            json!({"stringValue": "Alicia"})
        );
        assert!(rig.front.workspace.tab(tab).is_none());
        assert!(rig.front.leaving().is_none());
    }

    #[test]
    fn that_could_not_be_saved_keeps_its_tab() {
        covers!("UX-365");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.other_writes(ALICE, json!({"name": {"stringValue": "Theirs"}}));
        rig.act(Action::CloseTab(tab));
        let number = rig.front.leaving().unwrap().number;
        rig.front.answer_leaving(number, Leave::Save);
        rig.settle();
        assert!(rig.front.workspace.tab(tab).is_some());
        assert!(rig.front.leaving().is_none());
        assert!(rig.unsaved(tab));
        assert!(matches!(rig.sheet(), Some(Sheet::Meanwhile { .. })));
    }

    #[test]
    fn is_dropped_when_the_user_says_so() {
        covers!("UX-365");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.act(Action::Firestore(Reading::Refresh(tab)));
        let number = rig.front.leaving().unwrap().number;
        rig.front.answer_leaving(number, Leave::Discard);
        rig.settle();
        assert_eq!(rig.commits(), 0);
        assert_eq!(rig.sent(), 1, "it is refreshed");
        assert!(!rig.unsaved(tab));
    }

    #[test]
    fn is_dropped_from_its_editor_only_after_a_question() {
        covers!("UX-365");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        for answer in [Leave::Stay, Leave::Discard] {
            rig.front.ask_discard(edit);
            assert!(rig.unsaved(tab), "it is dropped before it was answered");
            assert_eq!(rig.front.left_behind()[0].path, ALICE);
            let number = rig.front.leaving().unwrap().number;
            rig.front.answer_leaving(number, answer);
            rig.settle();
            assert_eq!(rig.unsaved(tab), answer == Leave::Stay);
        }
        assert!(rig.front.workspace.tab(tab).is_some());
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn shows_no_data_in_its_debug_form() {
        covers!("SEC-091");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.write(WriteDeed::Delete(tab, vec![rig.root().at("users/bob")]));
        let front = &rig.front;
        let deed = WriteDeed::Edit(tab, spot);
        let shown = format!(
            "{:?}{:?}{:?}{deed:?}",
            front.firestore,
            front.firestore.writing,
            front.firestore.writing.edits()
        );
        for held in ["alice", "Alicia", "demo-project", "users"] {
            assert!(!shown.contains(held), "{held}: {shown}");
        }
    }

    // ----- creating, duplicating, deleting ---------------------------------------------------

    #[test]
    fn creates_a_document_under_an_id_that_can_be_changed() {
        covers!("FS-080", "FS-012");
        let mut rig = Rig::with_users(2);
        let tab = rig.open("users");
        let users = rig.root().at("users");
        rig.write(WriteDeed::Create(tab, users));
        rig.forget();
        let making = rig.front.firestore.writing.making_mut().unwrap();
        assert_eq!(making.id.len(), 20, "an ID is generated");
        assert!(!making.holds_typed());
        making.set_id(String::from("a/b"));
        rig.answer_sheet(Answer::Yes);
        let making = rig.front.firestore.writing.making_mut().unwrap();
        assert!(making.wrong_id.is_some());
        // One that exists is never written over.
        making.set_id(String::from("u0000"));
        rig.answer_sheet(Answer::Yes);
        let making = rig.front.firestore.writing.making_mut().unwrap();
        assert!(making.is_open() && making.wrong_id.is_some());
        assert_eq!(making.exists.as_ref().unwrap().id(), "u0000");
        making.set_id(String::from("u0000a"));
        rig.answer_sheet(Answer::Yes);
        assert!(rig.sheet().is_none());
        assert_eq!(rig.held("users/u0000a"), Some(json!({})));
        assert_eq!(rig.rows(tab), ["u0000", "u0000a", "u0001"]);
        assert!(rig.news().iter().any(|news| news.undo.is_some()));
    }

    #[test]
    fn asks_before_a_new_document_that_was_typed_is_dropped() {
        covers!("UX-365");
        let mut rig = Rig::with_users(1);
        let tab = rig.open("users");
        let users = rig.root().at("users");
        rig.write(WriteDeed::Create(tab, users));
        let making = rig.front.firestore.writing.making_mut().unwrap();
        let super::super::super::writing::Holds::Typed(drafts) = &making.holds else {
            panic!("no fields");
        };
        drafts
            .borrow_mut()
            .change(Op::Add(Vec::new(), Kind::Boolean));
        rig.answer_sheet(Answer::No);
        assert!(rig.front.firestore.writing.making_mut().unwrap().leaving);
        rig.answer_sheet(Answer::No);
        assert!(!rig.front.firestore.writing.making_mut().unwrap().leaving);
        assert!(!rig.front.may_quit());
        let number = rig.front.leaving().unwrap().number;
        rig.front.answer_leaving(number, Leave::Stay);
        rig.answer_sheet(Answer::No);
        rig.answer_sheet(Answer::Discard);
        assert!(rig.sheet().is_none());
        assert_eq!(rig.commits(), 0);
    }

    #[test]
    fn duplicates_a_document_as_it_is_now() {
        covers!("FS-080");
        let (mut rig, tab, spot) = Rig::with_alice();
        let mut newer = alice();
        newer["name"] = json!({"stringValue": "Newer"});
        rig.other_writes(ALICE, newer.clone());
        rig.write(WriteDeed::Duplicate(tab, spot));
        let making = rig.front.firestore.writing.making_mut().unwrap();
        making.set_id(String::from("copy"));
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.held("users/copy"), Some(newer.clone()));
        assert_eq!(rig.held(ALICE), Some(newer));
    }

    #[test]
    fn deletes_the_document_in_the_version_that_is_shown_after_a_confirmation() {
        covers!("SEC-052");
        let mut rig = Rig::with_users(3);
        rig.put("users/u0001/notes/n", json!({}));
        let tab = rig.open("users");
        rig.forget();
        let spot = rig.root().at("users/u0001");
        rig.write(WriteDeed::Delete(tab, vec![spot.clone()]));
        let question = rig.question();
        assert_eq!(question.what, What::Delete);
        assert_eq!(question.asks, Asks::Item);
        assert_eq!(question.paths, ["users/u0001"]);
        assert_eq!(question.target.name, "Here");
        assert!(question.lines[0].contains("collections below"));
        assert_eq!(rig.commits(), 0);
        rig.answer_sheet(Answer::No);
        assert!(rig.held("users/u0001").is_some());
        rig.write(WriteDeed::Delete(tab, vec![spot]));
        rig.answer_sheet(Answer::Yes);
        assert!(rig.held("users/u0001").is_none());
        assert_eq!(rig.rows(tab), ["u0000", "u0002"]);
    }

    #[test]
    fn deletes_no_version_that_was_not_shown() {
        covers!("SEC-052");
        let mut rig = Rig::with_users(1);
        let tab = rig.open("users");
        let spot = rig.root().at("users/u0000");
        rig.other_writes("users/u0000", json!({"n": {"stringValue": "newer"}}));
        rig.write(WriteDeed::Delete(tab, vec![spot]));
        rig.answer_sheet(Answer::Yes);
        assert!(rig.held("users/u0000").is_some());
        let Some(Sheet::Differs(differs)) = rig.sheet() else {
            panic!("the newer version is not shown");
        };
        assert_eq!(differs.all.len(), 1);
        assert!(differs.all[0].before.is_some() && differs.all[0].now.is_some());
        // The new version is deleted only as such, and that is asked too.
        rig.answer_sheet(Answer::Yes);
        assert!(rig.held("users/u0000").is_some());
        rig.answer_sheet(Answer::Yes);
        assert!(rig.held("users/u0000").is_none());
    }

    #[test]
    fn deletes_the_selected_documents_together_or_none() {
        covers!("SEC-052");
        let mut rig = Rig::with_users(4);
        let tab = rig.open("users");
        let spots = |rig: &Rig| -> Vec<Spot> {
            let of = |id| rig.root().at(format!("users/{id}"));
            ["u0001", "u0003"].map(of).to_vec()
        };
        rig.other_writes("users/u0003", json!({}));
        let two = spots(&rig);
        rig.write(WriteDeed::Delete(tab, two));
        assert_eq!(rig.question().asks, Asks::Count(2));
        rig.answer_sheet(Answer::Yes);
        let Some(Sheet::Differs(differs)) = rig.sheet() else {
            panic!("the one that changed is not named");
        };
        assert!(differs.several);
        assert_eq!(differs.all[0].path, "users/u0003");
        rig.answer_sheet(Answer::Yes);
        assert!(rig.held("users/u0001").is_some());
        // The rows show what is there now, and may be deleted as that.
        let two = spots(&rig);
        rig.write(WriteDeed::Delete(tab, two));
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.rows(tab), ["u0000", "u0002"]);
        // They come back where they were.
        let done = rig.undo_of();
        rig.write(WriteDeed::Undo(done));
        assert_eq!(rig.rows(tab), ["u0000", "u0001", "u0002", "u0003"]);
    }

    #[test]
    fn does_not_delete_a_document_that_is_being_edited() {
        covers!("UX-365");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.write(WriteDeed::Delete(tab, vec![spot]));
        assert!(rig.sheet().is_none());
        assert_eq!(rig.news()[0].status, Status::Warning);
        assert!(rig.unsaved(tab));
    }

    #[test]
    fn is_not_undone_by_a_page_that_was_read_before_it() {
        covers!("FS-012", "ARC-047");
        let mut rig = Rig::with_users(2);
        let tab = rig.open("users");
        let spot = rig.root().at("users/u0000");
        rig.write(WriteDeed::Delete(tab, vec![spot.clone()]));
        // The page is asked for, and the document deleted, before it arrives.
        rig.ask(Reading::Refresh(tab));
        rig.spawner.run_until_stalled();
        let path = firecraft_model::firestore::DocumentPath::from_text("users/u0000").unwrap();
        let of = rig.front.firestore.collection_mut(tab).unwrap();
        of.landed(&spot, &path, None);
        assert_eq!(rig.rows(tab), ["u0001"]);
        rig.settle();
        assert_eq!(rig.rows(tab), ["u0001"]);
    }

    // ----- undoing -------------------------------------------------------------------------------

    #[test]
    fn is_undone_from_where_it_is_reported_and_as_the_last_one() {
        covers!("FS-140");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.send(edit);
        let done = rig.undo_of();
        rig.write(WriteDeed::Undo(done));
        rig.agree();
        assert_eq!(rig.held(ALICE), Some(alice()));
        let row = rig.front.firestore.document(tab).unwrap().row().unwrap();
        assert_eq!(row.fields.get("name"), Some(&Value::String("Alice".into())));
        assert!(rig.front.firestore.writing.last().is_none());

        let bob = rig.root().at("users/bob");
        let there = rig.open("users");
        rig.write(WriteDeed::Delete(there, vec![bob]));
        rig.answer_sheet(Answer::Yes);
        assert!(rig.held("users/bob").is_none());
        rig.write(WriteDeed::UndoLast);
        assert!(rig.held("users/bob").is_some());
        assert_eq!(rig.rows(there), ["alice", "bob"]);
    }

    #[test]
    fn that_somebody_wrote_over_is_undone_only_after_both_versions_were_shown() {
        covers!("SEC-052");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.send(edit);
        let theirs = json!({"name": {"stringValue": "Theirs"}});
        rig.other_writes(ALICE, theirs.clone());
        rig.write(WriteDeed::UndoLast);
        rig.agree();
        assert_eq!(rig.held(ALICE), Some(theirs.clone()));
        let Some(Sheet::Differs(differs)) = rig.sheet() else {
            panic!("the versions are not shown");
        };
        assert!(differs.undoes.is_some());
        assert_eq!(differs.all[0].path, ALICE);
        rig.answer_sheet(Answer::No);
        assert_eq!(rig.held(ALICE), Some(theirs));
        rig.write(WriteDeed::UndoLast);
        rig.agree();
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        // What the change wrote is as it was before, and nothing else is touched.
        assert_eq!(
            rig.held(ALICE),
            Some(json!({"name": {"stringValue": "Alice"}}))
        );
    }

    #[test]
    fn that_changed_again_is_shown_again_before_it_is_undone() {
        covers!("SEC-052");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.send(edit);
        rig.other_writes(ALICE, json!({"name": {"stringValue": "Second"}}));
        rig.write(WriteDeed::UndoLast);
        rig.agree();
        assert!(matches!(rig.sheet(), Some(Sheet::Differs(_))));
        // The decision is on the version shown, and there is another one by now.
        let third = json!({"name": {"stringValue": "Third"}});
        rig.other_writes(ALICE, third.clone());
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert_eq!(rig.held(ALICE), Some(third));
        let Some(Sheet::Differs(differs)) = rig.sheet() else {
            panic!("the newer version is not shown");
        };
        let now = differs.all[0].now.as_ref().unwrap();
        assert_eq!(now.fields.get("name"), Some(&Value::String("Third".into())));
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert_eq!(
            rig.held(ALICE),
            Some(json!({"name": {"stringValue": "Alice"}}))
        );
    }

    #[test]
    fn of_a_document_deleted_since_is_undone_after_that_was_shown() {
        covers!("SEC-052");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.send(edit);
        rig.network
            .documents
            .lock()
            .unwrap()
            .remove("(default)", ALICE);
        rig.write(WriteDeed::UndoLast);
        rig.agree();
        let Some(Sheet::Differs(differs)) = rig.sheet() else {
            panic!("that it is gone is not shown");
        };
        assert!(differs.all[0].now.is_none());
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert_eq!(rig.held(ALICE), Some(alice()));
    }

    #[test]
    fn whose_place_is_taken_by_no_map_is_not_undone_and_says_why() {
        covers!("SEC-052");
        let (mut rig, tab, spot) = Rig::with_alice();
        rig.other_writes(
            ALICE,
            json!({"at": {"mapValue": {"fields": {"city": {"stringValue": "Lisbon"}}}}}),
        );
        rig.act(Action::Firestore(Reading::Refresh(tab)));
        let edit = rig.edit(tab, &spot);
        {
            let drafts = rig
                .front
                .firestore
                .writing
                .edit(edit)
                .unwrap()
                .drafts()
                .clone();
            let path = [String::from("at"), String::from("city")];
            let (place, _) = drafts.borrow().at(&path).unwrap();
            drafts.borrow_mut().set_draft(&place, text("Porto"));
        }
        rig.send(edit);
        let theirs = json!({"at": {"integerValue": "7"}});
        rig.other_writes(ALICE, theirs.clone());
        rig.write(WriteDeed::UndoLast);
        rig.agree();
        let Some(Sheet::Differs(differs)) = rig.sheet() else {
            panic!("the versions are not shown");
        };
        assert!(differs.is_fixed());
        let commits = rig.commits();
        rig.answer_sheet(Answer::Yes);
        assert!(rig.sheet().is_none());
        assert_eq!(rig.commits(), commits);
        assert_eq!(rig.held(ALICE), Some(theirs));
    }

    #[test]
    fn that_cannot_be_undone_is_not_sent_without_a_question_that_says_so() {
        covers!("SEC-052");
        // A removal that undo is turned off for is confirmed by its document, a change that is too
        // large for it by the number of them.
        for removes in [false, true] {
            let (mut rig, tab, spot) = Rig::with_alice();
            if removes {
                rig.set("undo.capture", false);
            } else {
                rig.set("undo.capture_mib", 1);
            }
            // As it is kept, every quote takes two characters.
            let long = "\"".repeat(600_000);
            let long = json!({"name": {"stringValue": "Alice"}, "note": {"stringValue": long}});
            rig.other_writes(ALICE, long);
            rig.act(Action::Firestore(Reading::Refresh(tab)));
            let edit = rig.edit(tab, &spot);
            if removes {
                let state = rig.front.firestore.writing.edit(edit).unwrap();
                let drafts = state.drafts().clone();
                let at = drafts
                    .borrow()
                    .entries()
                    .iter()
                    .position(|it| it.name == "name");
                drafts.borrow_mut().change(Op::Remove(vec![at.unwrap()]));
                rig.front.mark_unsaved();
            } else {
                rig.types(edit, "name", text("Alicia"));
            }
            rig.send(edit);
            // The review of the difference is not enough here.
            let question = rig.question();
            assert_eq!(question.asks == Asks::Item, removes);
            let mut lines = question.lines.iter();
            assert!(lines.any(|line| line.contains("cannot be undone")));
            assert_eq!(rig.commits(), 0);
            rig.answer_sheet(Answer::Yes);
            assert_eq!(rig.commits(), 1, "one question is enough");
        }
    }

    #[test]
    fn that_cannot_be_undone_says_so_before_and_after() {
        covers!("SEC-052");
        let mut rig = Rig::with_users(3);
        rig.set("undo.capture_items", 1);
        let tab = rig.open("users");
        let of = |id: &str| rig.root().at(format!("users/{id}"));
        let two = vec![of("u0000"), of("u0001")];
        rig.write(WriteDeed::Delete(tab, two));
        let mut asked = Vec::new();
        while matches!(rig.sheet(), Some(Sheet::Question(_))) {
            asked = rig.question().lines.clone();
            rig.answer_sheet(Answer::Yes);
        }
        assert!(
            asked.last().unwrap().contains("cannot be undone"),
            "{asked:?}"
        );
        let news = rig.news();
        assert!(news[0].undo.is_none());
        assert!(news[0].text.contains("cannot be undone"));
        assert!(rig.front.firestore.writing.last().is_none());
    }

    #[test]
    fn leaves_the_selection_on_the_same_documents() {
        covers!("FS-012");
        let mut rig = Rig::with_users(4);
        let tab = rig.open("users");
        let of = rig.front.firestore.collection_mut(tab).unwrap();
        of.select([1, 3], Some(3));
        let first = rig.root().at("users/u0000");
        rig.write(WriteDeed::Delete(tab, vec![first]));
        rig.answer_sheet(Answer::Yes);
        let of = rig.front.firestore.collection(tab).unwrap();
        assert_eq!(of.selected(), &BTreeSet::from([0, 2]));
        assert_eq!(of.current().unwrap().1.id, "u0003");
    }
}
