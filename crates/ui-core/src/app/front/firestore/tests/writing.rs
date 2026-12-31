//! Changing documents: a change reaches the document and the version that the user confirmed, and
//! nothing that was typed is lost.

#[cfg(test)]
mod a_change {
    use std::collections::BTreeSet;
    use std::time::Duration;

    use firecraft_engine::commands::connections::{Update, UpdateParams};
    use firecraft_model::firestore::{FieldPath, Kind, Value};
    use firecraft_model::{Category, Error, error_code, text};
    use firecraft_ports::fakes::block_on;
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::{Action, Mood, Reading, Rig};
    use crate::app::front::firestore::drafts::Form;
    use crate::app::front::firestore::many::Among;
    use crate::app::front::firestore::rows::meta_of;
    use crate::app::front::firestore::spot::Spot;
    use crate::app::front::firestore::versions::{Decision, Fixed, Pick, Said, Version, said_in};
    use crate::app::front::firestore::way::Way;
    use crate::app::front::firestore::writing::{
        Answer, Asks, Did, Done, Making, News, Next, Passing, Question, Sheet, What, WriteDeed,
        not_noted,
    };
    use crate::app::front::leaving::Leave;
    use crate::app::workspace::model::TabId;
    use crate::data_views::diff::ChangeKind;
    use crate::data_views::editor_ops::Op;
    use crate::data_views::editors::Draft;
    use crate::data_views::rows::CellValue;
    use crate::status::Status;

    const ALICE: &str = "users/alice";

    /// Where only the undo snapshots cannot be used, the way to make the change is named.
    #[test]
    fn a_change_that_could_not_be_noted_names_the_way_out_where_there_is_one() {
        covers!("SEC-055");
        let error = Error::new(
            Category::Unsupported,
            error_code!("activity.log_unavailable"),
        );
        let way_out = "turn off “Keep what a change replaces, for Undo”";
        let plain = not_noted(&error);
        assert!(plain.starts_with("FireCraft notes every change"), "{plain}");
        assert!(!plain.contains(way_out), "{plain}");
        let kept = error.with_fact(text!("family"), text!("undo_snapshots"));
        assert!(not_noted(&kept).contains(way_out), "{}", not_noted(&kept));
    }

    fn text(text: &str) -> Draft {
        Draft::String(text.to_owned())
    }

    fn undo_in(news: &News) -> Option<Done> {
        match &news.offer {
            Some(Next::Undo(done)) => Some(done.clone()),
            _ => None,
        }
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
        pub(in super::super) fn with_alice() -> (Self, TabId, Spot) {
            let mut rig = Self::new();
            rig.put(ALICE, alice());
            rig.put("users/bob", json!({"name": {"stringValue": "Bob"}}));
            let tab = rig.open(ALICE);
            let spot = rig.root().at(ALICE);
            rig.forget();
            (rig, tab, spot)
        }

        pub(in super::super) fn write(&mut self, deed: WriteDeed) {
            self.read(Reading::Write(deed));
        }

        /// What the palette offers for the last change.
        fn last_undo(&self) -> WriteDeed {
            WriteDeed::UndoLast(self.front.firestore.writing.last().unwrap().clone())
        }

        pub(in super::super) fn undo_last(&mut self) {
            let deed = self.last_undo();
            self.write(deed);
        }

        /// Opens the document for editing, and gives the number of the edit.
        pub(in super::super) fn edit(&mut self, tab: TabId, spot: &Spot) -> u64 {
            self.write(WriteDeed::Edit(tab, spot.clone()));
            self.front.firestore.writing.edit_at(spot).unwrap().number
        }

        /// Removes the field `name` at the top of the document.
        fn removes(&mut self, edit: u64, name: &str) {
            let state = self.front.firestore.writing.edit(edit).unwrap();
            let drafts = state.drafts().clone();
            let at = drafts
                .borrow()
                .entries()
                .iter()
                .position(|it| it.name == name);
            drafts.borrow_mut().change(Op::Remove(vec![at.unwrap()]));
            self.front.mark_unsaved();
        }

        /// Types `draft` in the field `name` at the top of the document.
        pub(in super::super) fn types(&mut self, edit: u64, name: &str, draft: Draft) {
            let edit = self.front.firestore.writing.edit(edit).unwrap();
            let mut drafts = edit.drafts().borrow_mut();
            let at = drafts.entries().iter().position(|it| it.name == name);
            drafts.set_draft(&[at.unwrap()], draft);
            drop(drafts);
            self.front.mark_unsaved();
        }

        pub(in super::super) fn making(&mut self) -> Option<&mut Making> {
            let number = self.sheet()?.number();
            self.front.firestore.writing.making_mut(number)
        }

        fn sheet_mut(&mut self) -> Option<&mut Sheet> {
            self.front.firestore.writing.sheets.last_mut()
        }

        pub(in super::super) fn sheet(&self) -> Option<&Sheet> {
            self.front.firestore.writing.sheet()
        }

        pub(in super::super) fn question(&self) -> &Question {
            match self.sheet() {
                Some(Sheet::Question(question)) => question,
                _ => panic!("no question is open"),
            }
        }

        pub(in super::super) fn answer_sheet(&mut self, answer: Answer) {
            let number = self.sheet().expect("nothing is asked").number();
            self.write(WriteDeed::Answer(number, answer));
        }

        /// Lets the time pass that the engine waits before it tries again.
        pub(in super::super) fn wait(&mut self) {
            for _ in 0..20 {
                self.clock.advance(Duration::from_secs(30));
                self.settle();
            }
        }

        /// Agrees to each question that the engine asks.
        pub(in super::super) fn agree(&mut self) {
            while matches!(self.sheet(), Some(Sheet::Question(_))) {
                self.answer_sheet(Answer::Yes);
            }
        }

        /// Looks at what a save changes, and agrees.
        pub(in super::super) fn send(&mut self, edit: u64) {
            self.write(WriteDeed::Review(edit));
            assert!(matches!(self.sheet(), Some(Sheet::Review(_))));
            self.answer_sheet(Answer::Yes);
        }

        pub(in super::super) fn held(&self, path: &str) -> Option<serde_json::Value> {
            let documents = self.network.documents.lock().unwrap();
            documents.fields("(default)", path).cloned()
        }

        /// Another client writes the document.
        pub(in super::super) fn other_writes(&self, path: &str, fields: serde_json::Value) {
            let mut documents = self.network.documents.lock().unwrap();
            documents.change("(default)", path, fields);
        }

        pub(in super::super) fn commits(&self) -> usize {
            let sent = self.network.sent.lock().unwrap();
            sent.iter().filter(|path| path.ends_with(":commit")).count()
        }

        pub(in super::super) fn news(&mut self) -> Vec<News> {
            self.front.firestore.writing.take_news()
        }

        fn undo_of(&mut self) -> Done {
            let news = self.news();
            undo_in(news.last().unwrap()).unwrap()
        }

        fn rows(&self, tab: TabId) -> Vec<String> {
            let collection = self.front.firestore.collection(tab).unwrap();
            let rows = collection
                .order()
                .iter()
                .map(|at| &**collection.rows().get(at).unwrap());
            rows.map(|row| row.id.clone()).collect()
        }

        fn unsaved(&self, tab: TabId) -> bool {
            self.front.workspace.tab(tab).unwrap().unsaved()
        }

        fn mark_read_only(&mut self, read_only: bool) {
            self.change_connection(None, Some(read_only));
        }

        pub(in super::super) fn change_connection(
            &mut self,
            name: Option<&str>,
            read_only: Option<bool>,
        ) {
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
                automatic_counts: None,
                principal_label: None,
            };
            let caller = firecraft_engine::Caller::Interface;
            let mut running = self.sends_itself::<Update>(caller, params, "Here");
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
        assert!(undo_in(&news[0]).is_some());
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
        assert_eq!(
            review.diff.changes.get(0).unwrap().kind,
            ChangeKind::Removed
        );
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
        rig.write(WriteDeed::Delete(
            tab,
            vec![rig.root().at("users/bob")],
            Among::Picked,
            0,
            None,
        ));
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
        assert_eq!(
            state
                .meanwhile()
                .unwrap()
                .now
                .as_ref()
                .unwrap()
                .fields
                .len(),
            1
        );
        // It still waits for a choice, and cannot be saved as any edit is.
        rig.write(WriteDeed::Review(edit));
        assert!(rig.sheet().is_none());
        rig.write(WriteDeed::Resolve(edit));
        rig.answer_sheet(Answer::Overwrite);
        rig.agree();
        let mut mine = alice();
        mine["name"] = json!({"stringValue": "Mine"});
        assert_eq!(rig.held(ALICE), Some(mine));
    }

    /// An edit of the name, whose document another client gave another age and note meanwhile.
    fn in_conflict() -> (Rig, TabId, u64, serde_json::Value) {
        let (mut rig, tab, spot) = Rig::with_alice();
        rig.other_writes(ALICE, aged("36"));
        rig.act(Action::Firestore(Reading::Refresh(tab)));
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Mine"));
        let theirs = aged("99");
        rig.other_writes(ALICE, theirs.clone());
        rig.send(edit);
        assert!(matches!(rig.sheet(), Some(Sheet::Meanwhile { .. })));
        (rig, tab, edit, theirs)
    }

    fn aged(age: &str) -> serde_json::Value {
        json!({"name": {"stringValue": "Alice"}, "age": {"integerValue": age}})
    }

    /// Leaves the tab with **Save**, and finds that nothing is sent over the newer version.
    fn leaves_nothing_over(rig: &mut Rig, tab: TabId, edit: u64, theirs: &serde_json::Value) {
        while rig.sheet().is_some() {
            rig.answer_sheet(Answer::No);
        }
        let commits = rig.commits();
        for action in [
            Action::CloseTab(tab),
            Action::Firestore(Reading::Refresh(tab)),
        ] {
            rig.act(action);
            let number = rig.front.leaving().expect("nothing is asked").number;
            assert!(rig.front.why_not_saved().is_some());
            rig.front.answer_leaving(number, Leave::Save);
            rig.settle();
            if rig.front.leaving().is_some() {
                rig.front.answer_leaving(number, Leave::Stay);
            }
        }
        assert!(!rig.front.may_quit());
        let number = rig.front.leaving().unwrap().number;
        rig.front.answer_leaving(number, Leave::Save);
        rig.settle();
        assert!(!rig.front.quits());
        rig.front.answer_leaving(number, Leave::Stay);
        rig.write(WriteDeed::Review(edit));
        assert!(rig.sheet().is_none(), "it can be saved like any edit");
        assert_eq!(rig.commits(), commits);
        assert_eq!(rig.held(ALICE).as_ref(), Some(theirs));
        assert!(rig.unsaved(tab));
        let state = rig.front.firestore.writing.edit(edit).unwrap();
        assert!(state.meanwhile().is_some(), "the conflict is forgotten");
        assert!(!state.can_be_saved());
        // It is decided from where it was left.
        rig.write(WriteDeed::Resolve(edit));
        rig.answer_sheet(Answer::Overwrite);
        rig.agree();
        assert_eq!(
            rig.held(ALICE).unwrap()["age"],
            json!({"integerValue": "36"})
        );
        assert!(!rig.unsaved(tab));
    }

    #[test]
    fn an_overwrite_that_was_cancelled_is_not_sent_by_leaving_with_save() {
        covers!("SEC-052", "UX-365");
        let (mut rig, tab, edit, theirs) = in_conflict();
        rig.answer_sheet(Answer::Overwrite);
        assert_eq!(rig.question().what, What::Overwrite);
        rig.answer_sheet(Answer::No);
        leaves_nothing_over(&mut rig, tab, edit, &theirs);
    }

    #[test]
    fn an_overwrite_that_failed_is_not_sent_by_leaving_with_save() {
        covers!("SEC-052", "UX-365");
        let (mut rig, tab, edit, theirs) = in_conflict();
        rig.answer_sheet(Answer::Overwrite);
        rig.mood(Mood::Refuses);
        rig.agree();
        rig.wait();
        rig.mood(Mood::Answers);
        let state = rig.front.firestore.writing.edit(edit).unwrap();
        assert!(state.problem().is_some(), "why it failed is not said");
        leaves_nothing_over(&mut rig, tab, edit, &theirs);

        // The same when the connection was made read-only between the question and the answer.
        let (mut rig, tab, edit, theirs) = in_conflict();
        rig.answer_sheet(Answer::Overwrite);
        rig.mark_read_only(true);
        rig.answer_sheet(Answer::Yes);
        rig.mark_read_only(false);
        leaves_nothing_over(&mut rig, tab, edit, &theirs);
    }

    #[test]
    fn an_overwrite_of_a_version_that_changed_again_waits_for_another_decision() {
        covers!("SEC-052");
        let (mut rig, tab, edit, _) = in_conflict();
        rig.answer_sheet(Answer::Overwrite);
        let later = aged("100");
        rig.other_writes(ALICE, later.clone());
        rig.agree();
        assert!(matches!(rig.sheet(), Some(Sheet::Meanwhile { .. })));
        leaves_nothing_over(&mut rig, tab, edit, &later);
    }

    #[test]
    fn an_overwrite_without_an_answer_is_looked_up_before_anything_else() {
        covers!("ARC-052", "SEC-052");
        for applied in [true, false] {
            let (mut rig, tab, edit, theirs) = in_conflict();
            rig.answer_sheet(Answer::Overwrite);
            *rig.network.lost.lock().unwrap() = Some(applied);
            rig.agree();
            rig.wait();
            let state = rig.front.firestore.writing.edit(edit).unwrap();
            assert_eq!(state.is_unknown(), Some(false));
            rig.write(WriteDeed::Resolve(edit));
            assert!(rig.sheet().is_none(), "it is decided on again unread");
            rig.mood(Mood::Answers);
            rig.write(WriteDeed::Check(edit));
            if applied {
                assert!(rig.front.firestore.writing.edit(edit).is_none());
                assert_eq!(
                    rig.held(ALICE).unwrap()["age"],
                    json!({"integerValue": "36"})
                );
            } else {
                let state = rig.front.firestore.writing.edit(edit).unwrap();
                let problem = state.problem().unwrap();
                assert!(problem.message.contains("was not saved"));
                leaves_nothing_over(&mut rig, tab, edit, &theirs);
            }
        }
    }

    #[test]
    fn a_merge_that_was_not_sent_leaves_the_choices_as_they_were() {
        covers!("SEC-052");
        for refused in [false, true] {
            let (mut rig, tab, spot) = Rig::with_alice();
            let edit = rig.edit(tab, &spot);
            rig.types(edit, "name", text("Mine"));
            rig.types(edit, "big", Draft::Integer("5".into()));
            let mut theirs = alice();
            theirs["name"] = json!({"stringValue": "Theirs"});
            theirs["big"] = json!({"integerValue": "6"});
            rig.other_writes(ALICE, theirs.clone());
            rig.send(edit);
            rig.answer_sheet(Answer::Take(0, Pick::Mine));
            rig.answer_sheet(Answer::Take(1, Pick::Theirs));
            rig.answer_sheet(Answer::Yes);
            let Some(Sheet::Review(review)) = rig.sheet() else {
                panic!("the merged changes are not shown");
            };
            assert!(review.merges);
            if refused {
                rig.mood(Mood::Refuses);
                rig.answer_sheet(Answer::Yes);
                rig.wait();
                rig.mood(Mood::Answers);
            } else {
                rig.answer_sheet(Answer::No);
            }
            rig.act(Action::CloseTab(tab));
            let number = rig.front.leaving().unwrap().number;
            rig.front.answer_leaving(number, Leave::Save);
            rig.settle();
            assert_eq!(rig.held(ALICE), Some(theirs));
            rig.front.answer_leaving(number, Leave::Stay);
            let state = rig.front.firestore.writing.edit(edit).unwrap();
            let picks = state.meanwhile().unwrap().sides.iter().map(|it| it.pick);
            let picks: Vec<_> = picks.collect();
            assert_eq!(picks, [Some(Pick::Mine), Some(Pick::Theirs)]);
            let mine = state.verdict().fields.clone().unwrap();
            assert_eq!(mine.get("name"), Some(&Value::String("Mine".into())));
        }
    }

    #[test]
    fn a_merge_that_leaves_nothing_of_the_users_is_not_sent() {
        covers!("FS-086");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Mine"));
        let mut theirs = alice();
        theirs["name"] = json!({"stringValue": "Theirs"});
        rig.other_writes(ALICE, theirs.clone());
        rig.send(edit);
        let commits = rig.commits();
        rig.answer_sheet(Answer::Take(0, Pick::Theirs));
        rig.answer_sheet(Answer::Yes);
        assert!(rig.sheet().is_none());
        assert_eq!(rig.commits(), commits);
        assert!(rig.front.firestore.writing.edit(edit).is_none());
        assert_eq!(rig.news()[0].status, Status::Info);
        assert!(!rig.unsaved(tab));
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
    fn that_others_followed_is_read_again_before_the_next_edit() {
        covers!("JOB-260", "ARC-052");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        // The save is applied and its answer lost, and another client adds a field.
        let mut theirs = alice();
        theirs["name"] = json!({"stringValue": "Alicia"});
        theirs["email"] = json!({"stringValue": "alice@example.com"});
        *rig.network.lost.lock().unwrap() = Some(true);
        *rig.network.between.lock().unwrap() = Some((ALICE.to_owned(), theirs.clone()));
        rig.send(edit);
        rig.wait();
        assert!(rig.front.firestore.writing.edit_at(&spot).is_none());
        assert_eq!(rig.news().last().unwrap().status, Status::Success);
        let row = rig.front.firestore.document(tab).unwrap().row().unwrap();
        assert!(row.fields.get("email").is_some(), "it was not read again");
        // The next edit is of the version that there is, so that nothing is in its way.
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Ali"));
        rig.send(edit);
        assert!(rig.front.firestore.writing.edit_at(&spot).is_none());
        theirs["name"] = json!({"stringValue": "Ali"});
        assert_eq!(rig.held(ALICE), Some(theirs));
    }

    #[test]
    fn whose_answer_cannot_be_read_is_an_error_and_no_question() {
        covers!("ARC-052");
        for instead in ["<html>no</html>", "{\"name\": \"pro"] {
            let (mut rig, tab, spot) = Rig::with_alice();
            rig.write(WriteDeed::Delete(tab, vec![spot], Among::Picked, 0, None));
            *rig.network.instead.lock().unwrap() = Some(instead.to_owned());
            rig.answer_sheet(Answer::Yes);
            rig.wait();
            assert!(rig.sheet().is_none(), "{instead}");
            assert_eq!(rig.news().last().unwrap().status, Status::Danger);
            assert!(rig.held(ALICE).is_some());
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

    /// A large text is not judged with every key, and nothing is decided by an earlier verdict.
    #[test]
    fn a_large_text_is_judged_before_anything_is_decided_by_it() {
        covers!("FS-086");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        let drafts = rig.front.firestore.writing.edit(edit).unwrap().drafts();
        let drafts = drafts.clone();
        drafts.borrow_mut().switch(Form::Json).unwrap();
        let flags = vec!["true"; 250_000].join(",");
        let sound = format!("{{\"name\": \"Ali\", \"flags\": [{flags}]}}");
        let types = |text: &str| {
            drafts.borrow_mut().set_text(text.to_owned());
            assert!(drafts.borrow().is_stale() && drafts.borrow().is_changed());
        };

        types(&sound);
        assert!(drafts.borrow().seen().edited.is_none());
        rig.write(WriteDeed::Review(edit));
        assert!(matches!(rig.sheet(), Some(Sheet::Review(_))));
        assert!(!drafts.borrow().is_stale());
        rig.answer_sheet(Answer::No);
        assert!(rig.sheet().is_none());

        // The last verdict was that it can be saved.
        types(&format!("{sound}#"));
        assert!(drafts.borrow().seen().fault.is_none());
        let is_sound = |rig: &Rig| {
            rig.front
                .firestore
                .writing
                .edit(edit)
                .unwrap()
                .can_be_saved()
        };
        assert!(!is_sound(&rig));
        types(&sound);
        types(&format!("{sound}#"));
        rig.write(WriteDeed::Review(edit));
        assert!(rig.sheet().is_none());
        assert!(drafts.borrow().seen().fault.is_some());
        // And now that it cannot.
        types(&sound);
        assert!(drafts.borrow_mut().switch(Form::Fields).is_ok());
        assert_eq!(drafts.borrow().entries().len(), 2);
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
        let verdict = drafts.borrow().verdict();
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
        assert_eq!(of.rows().get(0).unwrap().fields.len(), 1);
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
        assert_eq!(of.rows().get(0).unwrap().fields.len(), 1);
        assert_eq!(
            of.rows().get(0).unwrap().fields.get("name"),
            Some(&Value::String("Alicia".into()))
        );
    }

    #[test]
    fn a_field_of_which_only_what_is_below_was_asked_for_is_known_in_part() {
        covers!("PRD-014");
        let mut rig = Rig::new();
        let home = json!({"mapValue": {"fields": {
            "city": {"stringValue": "Oslo"}, "floor": {"integerValue": "2"},
        }}});
        rig.put(
            ALICE,
            json!({"home": home, "homely": {"booleanValue": true}}),
        );
        rig.put("users/alice/rooms/one", json!({"home": home}));
        let tab = rig.open("users");
        let path = |names: &[&str]| {
            FieldPath::new(names.iter().map(|name| (*name).to_owned()).collect()).unwrap()
        };
        let of = rig.front.firestore.collection_mut(tab).unwrap();
        let query = of.builder.checked(Default::default()).query.clone();
        of.builder.put(&firecraft_model::firestore::query::Query {
            projection: Some(vec![path(&["home", "city"]), path(&["homely"])]),
            ..query.unwrap()
        });
        let spot = rig.root().at(ALICE);
        let state = &rig.front.firestore;
        assert!(
            !state.is_field_in_part(tab, &spot, &path(&["home"])),
            "not run yet"
        );
        rig.read(Reading::Run(tab));
        let state = &rig.front.firestore;
        let rows = state.collection(tab).unwrap().rows();
        let Some(Value::Map(home)) = rows.get(0).unwrap().fields.get("home") else {
            panic!("no map");
        };
        assert_eq!(home.len(), 1, "the floor was not asked for");
        for (names, in_part) in [
            (vec!["home"], true),
            (vec!["home", "city"], false),
            (vec!["home", "city", "below"], false),
            (vec!["homely"], false),
        ] {
            let of = state.is_field_in_part(tab, &spot, &path(&names));
            assert_eq!(of, in_part, "{names:?}");
        }
        // A document that this tab does not hold, and one that is held whole.
        let other = rig.root().at("users/nobody");
        assert!(!state.is_field_in_part(tab, &other, &path(&["home"])));
        let whole = rig.open(ALICE);
        let state = &rig.front.firestore;
        assert!(!state.is_field_in_part(whole, &spot, &path(&["home"])));
    }

    #[test]
    fn does_not_go_through_a_connection_that_was_marked_read_only_meanwhile() {
        covers!("SEC-050");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.write(WriteDeed::Review(edit));
        rig.mark_read_only(true);
        rig.news();
        // Whatever is asked for is refused with the reason, never without a word.
        let refuses = |rig: &mut Rig, saves: bool, at: &str| {
            let news = rig.news();
            let [said] = news.as_slice() else {
                panic!("{at}: {} notices", news.len());
            };
            let said = &said.text;
            assert!(said.contains("The connection is read-only"), "{said}");
            assert_eq!(said.contains("Nothing was saved."), saves, "{said}");
        };
        rig.answer_sheet(Answer::Yes);
        refuses(&mut rig, true, "answer");
        assert_eq!(rig.commits(), 0);
        assert!(rig.unsaved(tab));
        rig.write(WriteDeed::Review(edit));
        refuses(&mut rig, true, "review");
        for deed in [
            WriteDeed::Delete(tab, vec![spot.clone()], Among::Picked, 0, None),
            WriteDeed::Create(tab, spot.clone()),
            WriteDeed::Duplicate(tab, spot.clone()),
        ] {
            rig.write(deed);
            refuses(&mut rig, false, "deed");
        }
        assert!(rig.sheet().is_none());
        // Leaving with **Save** leaves it where it is, and says why.
        rig.act(Action::CloseTab(tab));
        let number = rig.front.leaving().unwrap().number;
        rig.front.answer_leaving(number, Leave::Save);
        rig.settle();
        refuses(&mut rig, true, "leaving");
        assert!(rig.unsaved(tab));
        assert_eq!(rig.commits(), 0);
    }

    #[test]
    fn whose_connection_cannot_be_read_does_not_say_that_it_was_removed() {
        covers!("LOC-015", "UX-365");
        for (whole, why) in [
            (true, "Your saved connections could not be read."),
            (false, "The connection cannot be read, or it is not saved"),
        ] {
            let (mut rig, tab, spot) = Rig::with_alice();
            // A change that can be undone, and an edit beside it.
            let edit = rig.edit(tab, &spot);
            rig.types(edit, "name", text("Alicia"));
            rig.send(edit);
            let done = rig.undo_of();
            let edit = rig.edit(tab, &spot);
            rig.types(edit, "name", text("Alice B."));
            rig.front.connections.lose(whole);
            let commits = rig.commits();
            rig.news();
            rig.write(WriteDeed::Review(edit));
            rig.write(WriteDeed::Undo(done.clone()));
            let news = rig.news();
            assert_eq!(news.len(), 2);
            for said in &news {
                assert!(said.text.contains(why), "{}", said.text);
                assert!(!said.text.contains("The connection is not saved any more"));
            }
            assert!(rig.sheet().is_none());
            assert_eq!(rig.commits(), commits);
            let kept = rig.front.firestore.writing.edit(edit).unwrap();
            assert!(kept.is_unsaved());
            assert!(rig.unsaved(tab), "its tab was closed");
            // Nor does what is offered in the place of an undo, which names it.
            rig.write(WriteDeed::UndoLast(done));
            let Some(Sheet::Passing(passing)) = rig.sheet() else {
                panic!("nothing is said");
            };
            let [(named, said)] = passing.skipped.as_slice() else {
                panic!("{} changes", passing.skipped.len());
            };
            assert_eq!(named.target.as_ref().unwrap().name, "Here");
            assert!(named.unread && said.contains(why), "{said}");
        }
    }

    #[test]
    fn is_not_chosen_after_a_conflict_where_nothing_may_be_written_since() {
        covers!("SEC-050", "UX-365");
        let (mut rig, tab, edit, theirs) = in_conflict();
        rig.answer_sheet(Answer::No);
        rig.mark_read_only(true);
        rig.news();
        let commits = rig.commits();
        rig.write(WriteDeed::Resolve(edit));
        assert!(rig.sheet().is_none());
        let news = rig.news();
        let [said] = news.as_slice() else {
            panic!("{} notices", news.len());
        };
        let why = "Nothing was saved. The connection is read-only";
        assert!(said.text.starts_with(why), "{}", said.text);
        assert_eq!(rig.commits(), commits);
        assert_eq!(rig.held(ALICE), Some(theirs));
        assert!(rig.unsaved(tab));
        let kept = rig.front.firestore.writing.edit(edit).unwrap();
        assert!(kept.meanwhile().is_some(), "the conflict is forgotten");
    }

    #[test]
    fn of_other_changes_than_were_shown_is_refused_and_said() {
        covers!("SEC-052");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.write(WriteDeed::Review(edit));
        rig.types(edit, "name", text("Alice B."));
        rig.news();
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.commits(), 0);
        let said = &rig.news()[0].text;
        assert!(said.contains("not the ones that were shown"), "{said}");
        assert!(!said.contains("Alice"), "{said}");
        assert!(rig.unsaved(tab));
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
        rig.write(WriteDeed::Delete(tab, vec![spot], Among::Picked, 0, None));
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
            Action::Firestore(Reading::Load(tab)),
            Action::Firestore(Reading::Clear(tab)),
            Action::SetDatabase(tab, String::from("reports")),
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
        rig.write(WriteDeed::Delete(
            tab,
            vec![rig.root().at("users/bob")],
            Among::Picked,
            0,
            None,
        ));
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
        let making = rig.making().unwrap();
        assert_eq!(making.id.len(), 20, "an ID is generated");
        assert!(!making.holds_typed());
        making.set_id(String::from("a/b"));
        rig.answer_sheet(Answer::Yes);
        let making = rig.making().unwrap();
        assert!(making.wrong_id.is_some());
        // One that exists is never written over.
        making.set_id(String::from("u0000"));
        rig.answer_sheet(Answer::Yes);
        let making = rig.making().unwrap();
        assert!(making.is_open() && making.wrong_id.is_some());
        assert_eq!(making.exists.as_ref().unwrap().id(), "u0000");
        making.set_id(String::from("u0000a"));
        rig.answer_sheet(Answer::Yes);
        assert!(rig.sheet().is_none());
        assert_eq!(rig.held("users/u0000a"), Some(json!({})));
        assert_eq!(rig.rows(tab), ["u0000", "u0000a", "u0001"]);
        assert!(rig.news().iter().any(|news| undo_in(news).is_some()));
    }

    #[test]
    fn a_document_that_was_created_stays_with_its_page_when_a_later_one_goes() {
        covers!("FS-044", "FS-205");
        let mut rig = Rig::with_users(120);
        let tab = rig.open("users");
        rig.read(Reading::MoreInTab(tab));
        // One among the first page, and one between it and the second.
        for id in ["u0010-new", "u0049-new"] {
            rig.write(WriteDeed::Create(tab, rig.root().at("users")));
            rig.making().unwrap().set_id(String::from(id));
            rig.answer_sheet(Answer::Yes);
        }
        assert_eq!(rig.rows(tab).len(), 102);
        rig.read(Reading::PreviousInTab(tab));
        let ids = rig.rows(tab);
        assert_eq!((ids.len(), ids[11].as_str()), (51, "u0010-new"));
        assert_eq!(ids[50], "u0049");
        // The one between them comes with the page after it, which is read as it was before.
        rig.read(Reading::MoreInTab(tab));
        let ids = rig.rows(tab);
        assert_eq!((ids.len(), ids[51].as_str()), (102, "u0049-new"));
    }

    #[test]
    fn has_no_create_time_after_it_was_created_until_it_is_read() {
        covers!("FS-205", "FS-203");
        let mut rig = Rig::with_users(1);
        let tab = rig.open("users");
        rig.write(WriteDeed::Create(tab, rig.root().at("users")));
        rig.making().unwrap().set_id(String::from("v"));
        rig.answer_sheet(Answer::Yes);
        let is_known = |rig: &Rig, key: &str| {
            let rows = rig.front.firestore.collection(tab).unwrap().rows();
            let row = rows.iter().find(|row| row.id == "v").unwrap();
            !matches!(meta_of(row, key), CellValue::NotKnown)
        };
        assert!(is_known(&rig, "update_time") && !is_known(&rig, "create_time"));
        rig.read(Reading::Refresh(tab));
        assert!(is_known(&rig, "create_time"));
    }

    #[test]
    fn has_the_id_that_was_sent_until_it_is_known_what_became_of_it() {
        covers!("FS-080", "ARC-052");
        for applied in [true, false] {
            let mut rig = Rig::with_users(1);
            let tab = rig.open("users");
            rig.write(WriteDeed::Create(tab, rig.root().at("users")));
            let making = rig.making().unwrap();
            let (number, first) = (making.number, making.id.clone());
            *rig.network.lost.lock().unwrap() = Some(applied);
            // The answer to the second press is there before the new ID is.
            rig.ask(Reading::Write(WriteDeed::Answer(number, Answer::NewId)));
            rig.ask(Reading::Write(WriteDeed::Answer(number, Answer::Yes)));
            rig.settle();
            let making = rig.making().unwrap();
            assert_eq!(making.id, first);
            making.set_id(String::from("other"));
            assert_eq!(making.id, first, "it is changed while it is being created");
            rig.wait();
            let making = rig.making().unwrap();
            assert_eq!(making.is_unknown(), Some(false));
            making.set_id(String::from("other"));
            assert_eq!(making.id, first);
            rig.write(WriteDeed::Answer(number, Answer::NewId));
            assert_eq!(rig.making().unwrap().id, first);
            rig.mood(Mood::Answers);
            rig.write(WriteDeed::Answer(number, Answer::Check));
            assert_eq!(rig.held(&format!("users/{first}")).is_some(), applied);
            if applied {
                assert!(rig.sheet().is_none(), "it is offered again");
                assert_eq!(rig.rows(tab).len(), 2);
                assert_eq!(rig.undo_of().did, Did::Created);
            } else {
                let making = rig.making().unwrap();
                assert!(making.is_open());
                assert!(!making.holds_typed(), "the ID counts as typed");
                making.set_id(String::from("other"));
                assert_eq!(making.id, "other");
            }
        }
    }

    #[test]
    fn gives_another_id_in_the_place_of_one_that_was_typed() {
        covers!("FS-080");
        let mut rig = Rig::with_users(1);
        let tab = rig.open("users");
        rig.write(WriteDeed::Create(tab, rig.root().at("users")));
        let making = rig.making().unwrap();
        making.set_id(String::from("custom"));
        rig.answer_sheet(Answer::NewId);
        let making = rig.making().unwrap();
        assert_ne!(making.id, "custom");
        assert_eq!(making.id.len(), 20);
        // What is typed while it is on its way stays.
        let number = making.number;
        rig.ask(Reading::Write(WriteDeed::Answer(number, Answer::NewId)));
        let making = rig.making().unwrap();
        making.set_id(String::from("later"));
        rig.settle();
        assert_eq!(rig.making().unwrap().id, "later");
    }

    #[test]
    fn is_not_asked_about_once_it_was_created() {
        covers!("UX-365");
        let mut rig = Rig::with_users(1);
        let tab = rig.open("users");
        rig.write(WriteDeed::Create(tab, rig.root().at("users")));
        let making = rig.making().unwrap();
        making.set_id(String::from("custom"));
        assert!(!rig.front.may_quit());
        assert!(rig.front.leaving().unwrap().new);
        rig.answer_sheet(Answer::Yes);
        assert!(rig.held("users/custom").is_some());
        assert!(rig.front.leaving().is_none(), "nothing is unsaved");
        assert!(!rig.front.quits(), "it closes without an answer");
    }

    #[test]
    fn marks_every_tab_that_shows_what_is_not_saved() {
        covers!("UX-365");
        let (mut rig, tab, spot) = Rig::with_alice();
        rig.read(Reading::OpenInNewTab(spot.clone()));
        let tabs = rig.front.workspace.tabs();
        let mut other = tabs.iter().map(|it| it.id()).filter(|id| *id != tab);
        let other = other
            .find(|id| rig.front.firestore.document(*id).is_some())
            .unwrap();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        assert!(rig.unsaved(tab));
        assert!(rig.unsaved(other), "it shows the same edit");
        rig.send(edit);
        assert!(!rig.unsaved(tab) && !rig.unsaved(other));
    }

    #[test]
    fn is_not_taken_back_by_an_older_version_that_arrives_late() {
        covers!("FS-012", "ARC-047");
        let (mut rig, tab, spot) = Rig::with_alice();
        rig.other_writes(ALICE, alice());
        rig.act(Action::Firestore(Reading::Refresh(tab)));
        rig.read(Reading::OpenInNewTab(rig.root().at("users")));
        let tabs = rig.front.workspace.tabs();
        let mut there = tabs.iter().map(|it| it.id());
        let there = there
            .find(|id| rig.front.firestore.collection(*id).is_some())
            .unwrap();
        let old = rig.front.firestore.document(tab).unwrap().row().unwrap();
        let old = Version::of_row(old).unwrap();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.clock.advance(Duration::from_secs(1));
        rig.send(edit);
        let path = firecraft_model::firestore::DocumentPath::from_text(ALICE).unwrap();
        let name = |fields: &firecraft_model::firestore::Map| fields.get("name").cloned();
        let new = Some(Value::String("Alicia".into()));
        let of = rig.front.firestore.collection_mut(there).unwrap();
        of.landed(&spot, &path, Some(&std::sync::Arc::new(old.clone())), None);
        assert_eq!(name(&of.rows().get(0).unwrap().fields), new);
        let of = rig.front.firestore.document_mut(tab).unwrap();
        of.landed(&path, Some(&old), None);
        assert_eq!(name(&of.row().unwrap().fields), new);
    }

    #[test]
    fn asks_before_a_new_document_that_was_typed_is_dropped() {
        covers!("UX-365");
        let mut rig = Rig::with_users(1);
        let tab = rig.open("users");
        let users = rig.root().at("users");
        rig.write(WriteDeed::Create(tab, users));
        let making = rig.making().unwrap();
        let super::super::super::writing::Holds::Typed(drafts) = &making.holds else {
            panic!("no fields");
        };
        drafts
            .borrow_mut()
            .change(Op::Add(Vec::new(), Kind::Boolean));
        rig.answer_sheet(Answer::No);
        assert!(rig.making().unwrap().leaving);
        rig.answer_sheet(Answer::No);
        assert!(!rig.making().unwrap().leaving);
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
        let making = rig.making().unwrap();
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
        rig.write(WriteDeed::Delete(
            tab,
            vec![spot.clone()],
            Among::Picked,
            0,
            None,
        ));
        let question = rig.question();
        assert_eq!(question.what, What::Delete);
        assert_eq!(question.asks, Asks::Item);
        assert_eq!(question.paths, ["users/u0001"]);
        assert_eq!(question.target.name, "Here");
        assert!(question.lines[0].contains("collections below"));
        assert_eq!(rig.commits(), 0);
        rig.answer_sheet(Answer::No);
        assert!(rig.held("users/u0001").is_some());
        rig.write(WriteDeed::Delete(tab, vec![spot], Among::Picked, 0, None));
        rig.answer_sheet(Answer::Yes);
        assert!(rig.held("users/u0001").is_none());
        assert_eq!(rig.there(tab), ["u0000", "u0002"]);
    }

    #[test]
    fn deletes_no_version_that_was_not_shown() {
        covers!("SEC-052");
        let mut rig = Rig::with_users(1);
        let tab = rig.open("users");
        let spot = rig.root().at("users/u0000");
        rig.other_writes("users/u0000", json!({"n": {"stringValue": "newer"}}));
        rig.write(WriteDeed::Delete(tab, vec![spot], Among::Picked, 0, None));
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
    fn says_in_every_question_of_a_deletion_what_it_leaves_out() {
        covers!("SEC-052");
        for left_out in [0, 2] {
            let mut rig = Rig::with_users(1);
            let tab = rig.open("users");
            let spot = rig.root().at("users/u0000");
            let says = |rig: &Rig| {
                let lines = rig.question().lines.join(" ");
                lines.contains("2 selected paths have no document")
            };
            rig.other_writes("users/u0000", json!({"n": {"stringValue": "newer"}}));
            rig.write(WriteDeed::Delete(
                tab,
                vec![spot],
                Among::Picked,
                left_out,
                None,
            ));
            assert_eq!(says(&rig), left_out > 0);
            // It changes twice: each version is asked about.
            for value in ["newest", "last"] {
                rig.answer_sheet(Answer::Yes);
                assert!(matches!(rig.sheet(), Some(Sheet::Differs(_))));
                rig.answer_sheet(Answer::Yes);
                assert_eq!(says(&rig), left_out > 0, "{value}");
                rig.other_writes("users/u0000", json!({"n": {"stringValue": value}}));
            }
        }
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
        rig.write(WriteDeed::Delete(tab, two, Among::Picked, 0, None));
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
        rig.write(WriteDeed::Delete(tab, two, Among::Picked, 0, None));
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.there(tab), ["u0000", "u0002"]);
        // They come back where they were.
        let done = rig.undo_of();
        rig.write(WriteDeed::Undo(done));
        assert_eq!(rig.there(tab), ["u0000", "u0001", "u0002", "u0003"]);
    }

    #[test]
    fn does_not_delete_a_document_that_is_being_edited() {
        covers!("UX-365");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.write(WriteDeed::Delete(tab, vec![spot], Among::Picked, 0, None));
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
        rig.write(WriteDeed::Delete(
            tab,
            vec![spot.clone()],
            Among::Picked,
            0,
            None,
        ));
        // The page is asked for, and the document deleted, before it arrives.
        rig.ask(Reading::Refresh(tab));
        rig.spawner.run_until_stalled();
        let path = firecraft_model::firestore::DocumentPath::from_text("users/u0000").unwrap();
        let of = rig.front.firestore.collection_mut(tab).unwrap();
        let missed = firecraft_model::firestore::Timestamp::parse_rfc3339("2026-12-22T00:00:00Z");
        of.landed(&spot, &path, None, missed.ok());
        assert_eq!(rig.there(tab), ["u0001"]);
        rig.settle();
        assert_eq!(rig.there(tab), ["u0001"]);
    }

    // ----- undoing -------------------------------------------------------------------------------

    #[test]
    fn is_undone_from_where_it_is_reported_and_as_the_last_one() {
        covers!("FS-302");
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
        let last = rig.front.firestore.writing.last().unwrap();
        assert_eq!(last.did, Did::Undone);
        assert_eq!(last.paths, [ALICE]);

        let bob = rig.root().at("users/bob");
        let there = rig.open("users");
        rig.write(WriteDeed::Delete(there, vec![bob], Among::Picked, 0, None));
        rig.answer_sheet(Answer::Yes);
        assert!(rig.held("users/bob").is_none());
        rig.undo_last();
        assert!(rig.held("users/bob").is_some());
        assert_eq!(rig.rows(there), ["alice", "bob"]);
    }

    #[test]
    fn that_somebody_wrote_over_is_undone_only_after_both_versions_were_shown() {
        covers!("JOB-132");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.send(edit);
        let theirs = json!({"name": {"stringValue": "Theirs"}});
        rig.other_writes(ALICE, theirs.clone());
        rig.undo_last();
        rig.agree();
        assert_eq!(rig.held(ALICE), Some(theirs.clone()));
        let Some(Sheet::Differs(differs)) = rig.sheet() else {
            panic!("the versions are not shown");
        };
        assert!(differs.undoes.is_some());
        assert_eq!(differs.all[0].path, ALICE);
        rig.answer_sheet(Answer::No);
        assert_eq!(rig.held(ALICE), Some(theirs));
        rig.undo_last();
        rig.agree();
        rig.answer_sheet(Answer::RestoreShown);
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
        covers!("JOB-132");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.send(edit);
        rig.other_writes(ALICE, json!({"name": {"stringValue": "Second"}}));
        rig.undo_last();
        rig.agree();
        assert!(matches!(rig.sheet(), Some(Sheet::Differs(_))));
        // The decision is on the version shown, and there is another one by now.
        let third = json!({"name": {"stringValue": "Third"}});
        rig.other_writes(ALICE, third.clone());
        rig.answer_sheet(Answer::Restore(0, true));
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert_eq!(rig.held(ALICE), Some(third));
        let Some(Sheet::Differs(differs)) = rig.sheet() else {
            panic!("the newer version is not shown");
        };
        let now = differs.all[0].now.as_ref().unwrap();
        assert_eq!(now.fields.get("name"), Some(&Value::String("Third".into())));
        // It is another version than the one that was decided on, and waits for a decision.
        assert_eq!(differs.all[0].decision, Decision::Stale);
        assert_eq!(differs.undecided(), 1);
        rig.answer_sheet(Answer::Restore(0, true));
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert_eq!(
            rig.held(ALICE),
            Some(json!({"name": {"stringValue": "Alice"}}))
        );
    }

    #[test]
    fn of_a_document_deleted_since_is_undone_after_that_was_shown() {
        covers!("JOB-132");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.send(edit);
        rig.network
            .documents
            .lock()
            .unwrap()
            .remove("(default)", ALICE);
        rig.undo_last();
        rig.agree();
        let Some(Sheet::Differs(differs)) = rig.sheet() else {
            panic!("that it is gone is not shown");
        };
        assert!(differs.all[0].now.is_none());
        rig.answer_sheet(Answer::RestoreShown);
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert_eq!(rig.held(ALICE), Some(alice()));
    }

    #[test]
    fn whose_place_is_taken_by_no_map_is_not_undone_and_says_why() {
        covers!("JOB-132");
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
        rig.undo_last();
        rig.agree();
        let Some(Sheet::Differs(differs)) = rig.sheet() else {
            panic!("the versions are not shown");
        };
        assert!(differs.is_fixed());
        assert_eq!(differs.all[0].fixed, Some(Fixed::NoMap));
        let commits = rig.commits();
        rig.answer_sheet(Answer::Yes);
        assert!(rig.sheet().is_none());
        assert_eq!(rig.commits(), commits);
        assert_eq!(rig.held(ALICE), Some(theirs));
    }

    #[test]
    fn that_cannot_be_undone_is_not_sent_without_a_question_that_says_so() {
        covers!("FS-161", "SEC-052");
        for off in [false, true] {
            let (mut rig, tab, spot) = Rig::with_alice();
            if off {
                rig.set("undo.capture", false);
            } else {
                rig.set("undo.capture_mib", 1);
            }
            rig.settle();
            // As it is kept, every quote takes two characters.
            let long = "\"".repeat(600_000);
            let long = json!({"name": {"stringValue": "Alice"}, "note": {"stringValue": long}});
            rig.other_writes(ALICE, long);
            rig.act(Action::Firestore(Reading::Refresh(tab)));
            let edit = rig.edit(tab, &spot);
            if off {
                rig.removes(edit, "name");
            } else {
                rig.types(edit, "name", text("Alicia"));
            }
            rig.write(WriteDeed::Review(edit));
            let Some(Sheet::Review(review)) = rig.sheet() else {
                panic!("what is changed is not shown");
            };
            // What is known beforehand is said where the change is agreed to, once.
            assert_eq!(review.lasts.is_some(), off);
            rig.answer_sheet(Answer::Yes);
            if !off {
                // That it is too large is known only now: the difference is not enough here.
                let question = rig.question();
                let mut lines = question.lines.iter();
                assert!(lines.any(|line| line.contains("cannot be undone")));
                assert_eq!(rig.commits(), 0);
                rig.answer_sheet(Answer::Yes);
            }
            assert!(rig.sheet().is_none(), "one word about it is enough");
            assert_eq!(rig.commits(), 1);
        }
    }

    #[test]
    fn whose_warning_was_not_shown_is_asked_about() {
        covers!("FS-161", "SEC-052");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.removes(edit, "name");
        rig.write(WriteDeed::Review(edit));
        // It is switched off elsewhere while the difference is shown.
        rig.set("undo.capture", false);
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.commits(), 0);
        let mut lines = rig.question().lines.iter();
        assert!(lines.any(|line| line.contains("cannot be undone")));
    }

    #[test]
    fn that_is_made_again_is_the_last_change_and_no_earlier_one_is_undone() {
        covers!("FS-302");
        let (mut rig, tab, spot) = Rig::with_alice();
        let there = rig.open("users");
        rig.write(WriteDeed::Delete(
            there,
            vec![rig.root().at("users/bob")],
            Among::Picked,
            0,
            None,
        ));
        rig.agree();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.send(edit);
        let done = rig.undo_of();
        assert_eq!(done.did, Did::Saved);
        rig.write(WriteDeed::Undo(done));
        rig.agree();
        let news = rig.news();
        assert_eq!(news[0].text, "The change was undone.");
        let undone = undo_in(&news[0]).unwrap();
        assert_eq!(
            undone.way(),
            Way::Redo,
            "it offers to make the change again"
        );
        rig.write(WriteDeed::Undo(undone));
        assert_eq!(rig.question().what, What::Back(Way::Redo));
        rig.agree();
        assert_eq!(
            rig.held(ALICE).unwrap()["name"],
            json!({"stringValue": "Alicia"})
        );
        let news = rig.news();
        assert_eq!(news[0].text, "The change was made again.");
        assert_eq!(undo_in(&news[0]).unwrap().way(), Way::Undo);
        rig.undo_last();
        rig.agree();
        assert_eq!(rig.held(ALICE), Some(alice()));
        assert!(
            rig.held("users/bob").is_none(),
            "an earlier change was undone"
        );
        // The undo is the last change now, whatever was made before it.
        rig.undo_last();
        rig.agree();
        assert_eq!(
            rig.held(ALICE).unwrap()["name"],
            json!({"stringValue": "Alicia"})
        );
        assert!(rig.held("users/bob").is_none());
    }

    #[test]
    fn is_named_by_its_kind_and_not_by_what_it_is_about() {
        covers!("FS-302");
        let mut rig = Rig::with_users(3);
        let tab = rig.open("users");
        let two = ["u0000", "u0001"].map(|id| rig.root().at(format!("users/{id}")));
        rig.write(WriteDeed::Delete(tab, two.to_vec(), Among::Picked, 0, None));
        rig.agree();
        let words = rig.front.firestore.writing.last().unwrap().words("Shop");
        assert_eq!(words, "deleting 2 documents in Shop");
    }

    #[test]
    fn that_can_never_be_undone_says_so_and_leads_to_the_one_before_it() {
        covers!("FS-302");
        let (mut rig, tab, spot) = Rig::with_alice();
        let there = rig.open("users");
        rig.write(WriteDeed::Delete(
            there,
            vec![rig.root().at("users/bob")],
            Among::Picked,
            0,
            None,
        ));
        rig.agree();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.send(edit);
        let entry = rig.front.firestore.writing.last().unwrap().entry().unwrap();
        // It is undone elsewhere, say in the command line.
        let engine = rig.engine.by(firecraft_engine::Caller::Cli);
        let params = firecraft_engine::commands::activity::UndoParams {
            connection: rig.connection.clone(),
            database: String::from("(default)"),
            entry,
            restore_anyway: Vec::new(),
        };
        let mut running = engine.call_confirming::<firecraft_engine::commands::activity::Undo>(
            params,
            vec![ALICE.to_owned()],
        );
        rig.spawner.run_until_stalled();
        let _ = block_on(running.outcome()).unwrap().unwrap();
        rig.undo_last();
        rig.agree();
        assert!(
            rig.held("users/bob").is_none(),
            "nothing else is undone in its place"
        );
        assert_eq!(rig.news().last().unwrap().status, Status::Danger);
        // It stays the last one, and says why. The earlier one is undone in a step of its own.
        assert_eq!(rig.front.firestore.writing.last().unwrap().did, Did::Saved);
        rig.undo_last();
        let passing = passing(&rig);
        assert_eq!(passing.skipped.len(), 1);
        assert_eq!(passing.skipped[0].0.done.paths, [ALICE]);
        assert!(passing.skipped[0].1.contains("cannot be undone"));
        assert_eq!(passing.next.as_ref().unwrap().done.paths, ["users/bob"]);
        assert!(!passing.looks_up);
        assert!(rig.held("users/bob").is_none());
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert!(rig.held("users/bob").is_some());
    }

    fn passing(rig: &Rig) -> &Passing {
        match rig.sheet() {
            Some(Sheet::Passing(passing)) => passing,
            _ => panic!("it is not said why the last change cannot be undone"),
        }
    }

    /// `u0000` was deleted, and then `u0001`, whose answer was lost. It is said that the last
    /// change cannot be undone, and the earlier one is offered. The number to look the last one
    /// up by, and the earlier one.
    fn one_lost() -> (Rig, u64, Done) {
        let mut rig = Rig::with_users(3);
        let tab = rig.open("users");
        let first = deletes(&rig, tab, &["u0000"]);
        rig.write(first);
        rig.agree();
        let earlier = rig.undo_of();
        let second = deletes(&rig, tab, &["u0001"]);
        lose(&mut rig, true, second);
        let Some(Next::LookUp(number)) = rig.news().last().unwrap().offer.clone() else {
            panic!("it cannot be looked up");
        };
        rig.undo_last();
        assert_eq!(
            passing(&rig).next.as_ref().unwrap().done.paths,
            ["users/u0000"]
        );
        (rig, number, earlier)
    }

    #[test]
    fn that_was_named_is_undone_and_no_other_when_something_changed_meanwhile() {
        covers!("FS-302", "SEC-052", "JOB-132");
        let there = |rig: &Rig| [0, 1].map(|at| rig.held(&format!("users/u000{at}")).is_some());
        // The last one is looked up from its notice, beside the question.
        let (mut rig, lost, _) = one_lost();
        let (shown, commits) = (rig.sheet().unwrap().number(), rig.commits());
        rig.ask(Reading::Write(WriteDeed::LookUp(lost)));
        rig.ask(Reading::Write(WriteDeed::Answer(shown, Answer::Yes)));
        // It is being looked up, which the question did not say.
        let now = passing(&rig);
        assert!(now.number != shown && now.again && !now.looks_up);
        rig.settle();
        assert_eq!(rig.commits(), commits, "something was sent");
        assert_eq!(there(&rig), [false, false]);
        // The last one can be undone now, and is what the button names.
        let now = passing(&rig);
        assert!(now.again && now.skipped.is_empty());
        assert_eq!(now.next.as_ref().unwrap().done.paths, ["users/u0001"]);
        rig.write(WriteDeed::Answer(shown, Answer::Yes));
        assert_eq!(
            rig.commits(),
            commits,
            "a question that is gone is answered"
        );
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert_eq!(there(&rig), [false, true]);

        // It was being looked up when the question opened.
        let (mut rig, lost, _) = one_lost();
        rig.answer_sheet(Answer::No);
        rig.ask(Reading::Write(WriteDeed::LookUp(lost)));
        let undo = rig.last_undo();
        rig.ask(Reading::Write(undo));
        let (shown, commits) = (rig.sheet().unwrap().number(), rig.commits());
        assert!(!passing(&rig).looks_up);
        rig.settle();
        rig.write(WriteDeed::Answer(shown, Answer::Yes));
        assert_eq!(rig.commits(), commits);
        assert_eq!(there(&rig), [false, false]);

        // The earlier one is undone from its own notice, and is not made again by the question.
        let (mut rig, _, earlier) = one_lost();
        let shown = rig.sheet().unwrap().number();
        rig.write(WriteDeed::Undo(earlier));
        rig.agree();
        assert_eq!(there(&rig), [true, false]);
        let commits = rig.commits();
        rig.write(WriteDeed::Answer(shown, Answer::Yes));
        assert!(!matches!(rig.sheet(), Some(Sheet::Question(_))));
        assert_eq!(rig.commits(), commits);

        // The connection is called otherwise by then.
        let (mut rig, ..) = one_lost();
        let (shown, commits) = (rig.sheet().unwrap().number(), rig.commits());
        rig.change_connection(Some("There"), None);
        rig.write(WriteDeed::Answer(shown, Answer::Yes));
        assert_eq!(rig.commits(), commits);
        let now = passing(&rig);
        let target = now.next.as_ref().unwrap().target.as_ref().unwrap();
        assert_eq!(target.name, "There");
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert_eq!(there(&rig), [true, false]);
    }

    #[test]
    fn that_is_under_way_is_waited_for_before_an_earlier_one_is_undone() {
        covers!("FS-302");
        let (mut rig, ..) = one_lost();
        let tab = rig.front.firestore_tab().unwrap().0;
        let shown = rig.sheet().unwrap().number();
        let third = deletes(&rig, tab, &["u0002"]);
        rig.ask(Reading::Write(third));
        rig.ask(Reading::Write(WriteDeed::Answer(shown, Answer::Yes)));
        let now = passing(&rig);
        assert!(now.waits() && now.number != shown);
        let number = now.number;
        rig.ask(Reading::Write(WriteDeed::Answer(number, Answer::Yes)));
        assert_eq!(passing(&rig).number, number);
        rig.settle();
        assert!(rig.held("users/u0000").is_none());
    }

    #[test]
    fn that_was_offered_is_undone_and_not_what_came_since() {
        covers!("FS-302", "SEC-052");
        let mut rig = Rig::with_users(3);
        let tab = rig.open("users");
        let first = deletes(&rig, tab, &["u0000"]);
        rig.write(first);
        rig.agree();
        let done = rig.undo_of();
        let offered = rig.last_undo();
        let second = deletes(&rig, tab, &["u0001"]);
        rig.write(second);
        rig.agree();
        let _ = rig.news();
        let commits = rig.commits();
        // The palette offered to undo the first when it was drawn.
        rig.write(offered);
        assert_eq!(rig.commits(), commits);
        assert!(rig.held("users/u0001").is_none());
        let news = rig.news();
        assert_eq!(news.last().unwrap().status, Status::Warning);
        assert!(news.last().unwrap().text.starts_with("Nothing was undone."));
        // The notice of the first still undoes the first, once.
        assert!(
            rig.front
                .firestore
                .writing
                .offers(&Next::Undo(done.clone()))
        );
        rig.write(WriteDeed::Undo(done.clone()));
        rig.agree();
        assert!(rig.held("users/u0000").is_some() && rig.held("users/u0001").is_none());
        let commits = rig.commits();
        assert!(
            !rig.front
                .firestore
                .writing
                .offers(&Next::Undo(done.clone()))
        );
        rig.write(WriteDeed::Undo(done));
        assert_eq!(rig.commits(), commits);
        assert!(rig.sheet().is_none());
        assert_eq!(rig.news().last().unwrap().status, Status::Warning);
    }

    #[test]
    fn that_a_later_one_wrote_over_is_a_conflict_from_its_own_notice() {
        covers!("FS-302", "JOB-132");
        let (mut rig, tab, spot) = Rig::with_alice();
        let mut notices = Vec::new();
        for name in ["Alicia", "Alison"] {
            let edit = rig.edit(tab, &spot);
            rig.types(edit, "name", text(name));
            rig.send(edit);
            notices.push(rig.undo_of());
        }
        rig.write(WriteDeed::Undo(notices[0].clone()));
        rig.agree();
        assert_eq!(differs(&rig).undoes, Some(notices[0].clone()));
        assert!(!rig.front.firestore.writing.is_last(&notices[0]));
        let name = |rig: &Rig| rig.held(ALICE).unwrap()["name"].clone();
        assert_eq!(name(&rig), json!({"stringValue": "Alison"}));
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert_eq!(name(&rig), json!({"stringValue": "Alice"}));
    }

    #[test]
    fn is_named_with_where_it_went() {
        covers!("FS-302", "SEC-052");
        let mut rig = Rig::new();
        for database in ["second", "(default)"] {
            rig.put_in(database, "users/u0000");
            let spot = Spot::database(&rig.connection, database).at("users/u0000");
            rig.read(Reading::Open(spot.clone()));
            let tab = rig.front.firestore_tab().unwrap().0;
            let deed = WriteDeed::Delete(tab, vec![spot], Among::Picked, 0, None);
            if database == "second" {
                rig.write(deed);
                rig.agree();
                let words = rig.front.firestore.writing.last().unwrap().words("Here");
                assert_eq!(words, "deleting 1 document in Here, database second");
            } else {
                lose(&mut rig, true, deed);
            }
        }
        let last = rig.front.firestore.writing.last().unwrap();
        assert_eq!(
            last.words("Here"),
            "deleting 1 document in Here, without an answer"
        );
        rig.undo_last();
        let shown = passing(&rig);
        let places = [&shown.skipped[0].0, shown.next.as_ref().unwrap()].map(|named| {
            let target = named.target.as_ref().unwrap();
            assert_eq!(
                (target.name.as_str(), target.project.as_str()),
                ("Here", "demo-project")
            );
            target.database.clone()
        });
        assert_eq!(places, ["(default)", "second"]);
    }

    #[test]
    fn has_words_that_hold_for_each_end_of_an_undo() {
        covers!("FS-302", "JOB-132");
        // An undo that cannot be taken back.
        let mut rig = Rig::with_users(3);
        let tab = rig.open("users");
        let two = deletes(&rig, tab, &["u0000", "u0001"]);
        rig.write(two);
        rig.agree();
        rig.set("undo.capture_items", 1);
        rig.settle();
        let _ = rig.news();
        rig.undo_last();
        rig.agree();
        let said = rig.news().last().unwrap().text.clone();
        assert!(
            said.starts_with("The change was undone. It cannot be made again: "),
            "{said}"
        );
        // Others put the name back, and changed something else.
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        rig.send(edit);
        let mut other = alice();
        other["other"] = json!({"booleanValue": true});
        rig.other_writes(ALICE, other.clone());
        let _ = rig.news();
        rig.undo_last();
        rig.agree();
        let said = rig.news().last().unwrap().text.clone();
        assert_eq!(
            said,
            "Nothing had to be undone: what the change wrote is as it was before it already."
        );
        assert_eq!(rig.held(ALICE), Some(other));
        for way in [Way::Undo, Way::Redo] {
            assert!(!way.raced().1.contains("every document is"));
            assert!(!way.was_done().contains("everything"));
        }
    }

    #[test]
    fn is_kept_among_the_newest_hundred() {
        covers!("FS-302");
        let mut rig = Rig::with_users(104);
        rig.set("behavior.firestore_page_size", 200);
        rig.set("undo.capture", false);
        rig.settle();
        let tab = rig.open("users");
        for at in 0..104 {
            let one = deletes(&rig, tab, &[&format!("u{at:04}")]);
            rig.write(one);
            rig.agree();
        }
        rig.undo_last();
        let skipped = &passing(&rig).skipped;
        assert_eq!(skipped.len(), 100);
        assert_eq!(skipped[0].0.done.paths, ["users/u0103"]);
        assert_eq!(skipped[99].0.done.paths, ["users/u0004"]);
    }

    #[test]
    fn that_was_looked_up_is_not_taken_for_another_like_it() {
        covers!("FS-302", "JOB-260");
        let mut rig = Rig::with_users(3);
        let tab = rig.open("users");
        let mut lost = Vec::new();
        for value in ["1", "2"] {
            let fields = json!({"n": {"integerValue": value}});
            rig.other_writes("users/u0000", fields);
            rig.act(Action::Firestore(Reading::Refresh(tab)));
            let one = deletes(&rig, tab, &["u0000"]);
            lose(&mut rig, true, one);
            let Some(Next::LookUp(number)) = rig.news().last().unwrap().offer.clone() else {
                panic!("it cannot be looked up");
            };
            lost.push(number);
        }
        // The log has two entries that are alike. Each change is told by its own.
        rig.write(WriteDeed::LookUp(lost[0]));
        let news = rig.news();
        let news = news.last().unwrap();
        let Some(Next::Undo(first)) = news.offer.clone() else {
            panic!("it cannot be undone: {}", news.text);
        };
        rig.write(WriteDeed::LookUp(lost[1]));
        let news = rig.news();
        let news = news.last().unwrap();
        let Some(Next::Undo(second)) = news.offer.clone() else {
            panic!("it cannot be undone: {}", news.text);
        };
        assert_ne!(first, second);
        // One that is known, and was undone, is not taken for a later one.
        let mut rig = Rig::with_users(3);
        let tab = rig.open("users");
        for _ in 0..2 {
            let one = deletes(&rig, tab, &["u0000"]);
            lose(&mut rig, true, one);
            let Some(Next::LookUp(number)) = rig.news().last().unwrap().offer.clone() else {
                panic!("it cannot be looked up");
            };
            rig.write(WriteDeed::LookUp(number));
            let done = rig.undo_of();
            rig.write(WriteDeed::Undo(done));
            rig.agree();
            assert!(rig.held("users/u0000").is_some());
        }
    }

    /// An attempt whose answer was lost, and which was then found not to have been made, is not
    /// mixed up with the next one like it.
    #[test]
    fn that_was_tried_again_after_it_was_found_not_made_can_be_undone() {
        covers!("FS-302", "JOB-260");
        let mut rig = Rig::with_users(3);
        let tab = rig.open("users");
        for applied in [false, true] {
            let one = deletes(&rig, tab, &["u0000"]);
            lose(&mut rig, applied, one);
            let Some(Next::LookUp(number)) = rig.news().last().unwrap().offer.clone() else {
                panic!("it cannot be looked up");
            };
            rig.write(WriteDeed::LookUp(number));
        }
        let done = rig.undo_of();
        rig.write(WriteDeed::Undo(done));
        rig.agree();
        assert!(rig.held("users/u0000").is_some());

        // The same of a document that is saved.
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        for applied in [false, true] {
            *rig.network.lost.lock().unwrap() = Some(applied);
            rig.send(edit);
            rig.wait();
            rig.mood(Mood::Answers);
            rig.write(WriteDeed::Check(edit));
        }
        let done = rig.undo_of();
        rig.write(WriteDeed::Undo(done));
        rig.agree();
        assert_eq!(rig.held(ALICE), Some(alice()));
    }

    #[test]
    fn that_left_the_newest_hundred_says_so_when_it_is_looked_up() {
        covers!("FS-302", "JOB-260");
        let mut rig = Rig::with_users(102);
        rig.set("behavior.firestore_page_size", 200);
        rig.settle();
        let tab = rig.open("users");
        let first = deletes(&rig, tab, &["u0000"]);
        lose(&mut rig, true, first);
        let Some(Next::LookUp(number)) = rig.news().last().unwrap().offer.clone() else {
            panic!("it cannot be looked up");
        };
        for at in 1..102 {
            let one = deletes(&rig, tab, &[&format!("u{at:04}")]);
            rig.write(one);
            rig.agree();
        }
        rig.news();
        rig.write(WriteDeed::LookUp(number));
        let news = rig.news();
        let last = news.last().unwrap();
        assert!(last.text.starts_with("1 document was deleted."));
        assert!(last.text.contains("newest 100 changes"), "{}", last.text);
        assert_eq!(last.offer, Some(Next::Activity));
    }

    #[test]
    fn has_one_question_about_the_last_one() {
        covers!("FS-302");
        let (mut rig, lost, _) = one_lost();
        let shown = rig.sheet().unwrap().number();
        rig.undo_last();
        assert_eq!(rig.front.firestore.writing.sheets.len(), 1);
        assert_eq!(rig.sheet().unwrap().number(), shown, "it says the same");
        // While the last one is looked up it says another thing, still in one question.
        rig.ask(Reading::Write(WriteDeed::LookUp(lost)));
        let undo = rig.last_undo();
        rig.ask(Reading::Write(undo));
        assert_eq!(rig.front.firestore.writing.sheets.len(), 1);
        assert_ne!(rig.sheet().unwrap().number(), shown);
        assert!(passing(&rig).again);
    }

    /// Deletes the documents of the collection `users` with these IDs.
    fn deletes(rig: &Rig, tab: TabId, ids: &[&str]) -> WriteDeed {
        let spots = ids.iter().map(|id| rig.root().at(format!("users/{id}")));
        WriteDeed::Delete(tab, spots.collect(), Among::Picked, 0, None)
    }

    #[test]
    fn without_an_answer_is_the_last_one_and_no_earlier_one_is_undone_for_it() {
        covers!("FS-302", "JOB-260");
        for applied in [true, false] {
            let mut rig = Rig::with_users(3);
            let tab = rig.open("users");
            let first = deletes(&rig, tab, &["u0000"]);
            rig.write(first);
            rig.agree();
            let known = rig.front.firestore.writing.last().unwrap().words("Shop");
            let second = deletes(&rig, tab, &["u0001"]);
            lose(&mut rig, applied, second);
            // The two are told apart by their words.
            let last = rig.front.firestore.writing.last().unwrap();
            assert_ne!(last.words("Shop"), known);
            assert!(last.words("Shop").contains("without an answer"));
            let commits = rig.commits();
            rig.undo_last();
            rig.agree();
            assert_eq!(rig.commits(), commits, "{applied}: something was undone");
            assert!(rig.held("users/u0000").is_none());
            let shown = passing(&rig);
            assert!(shown.looks_up);
            assert_eq!(shown.skipped[0].0.done.paths, ["users/u0001"]);
            assert_eq!(shown.next.as_ref().unwrap().done.paths, ["users/u0000"]);
            rig.answer_sheet(Answer::No);
            assert_eq!(rig.commits(), commits);
            // Looked up from there, the last change is what there is of it.
            rig.undo_last();
            rig.answer_sheet(Answer::Check);
            assert_eq!(rig.commits(), commits, "looking sends nothing");
            let last = rig.front.firestore.writing.last().unwrap();
            assert!(!last.is_unanswered() && last.entry().is_some());
            let back = if applied { "u0001" } else { "u0000" };
            assert_eq!(last.paths, [format!("users/{back}")]);
            rig.undo_last();
            rig.agree();
            assert!(rig.held(&format!("users/{back}")).is_some());
            assert_eq!(rig.held("users/u0000").is_some(), !applied);
        }
    }

    #[test]
    fn that_is_saved_without_an_answer_is_the_last_one_until_it_is_looked_up() {
        covers!("FS-302", "JOB-260");
        for applied in [true, false] {
            let (mut rig, tab, spot) = Rig::with_alice();
            let there = rig.open("users");
            let bob = deletes(&rig, there, &["bob"]);
            rig.write(bob);
            rig.agree();
            let edit = rig.edit(tab, &spot);
            rig.types(edit, "name", text("Alicia"));
            *rig.network.lost.lock().unwrap() = Some(applied);
            rig.send(edit);
            rig.wait();
            rig.mood(Mood::Answers);
            rig.undo_last();
            assert!(rig.held("users/bob").is_none());
            assert!(passing(&rig).looks_up);
            rig.answer_sheet(Answer::Check);
            let last = rig.front.firestore.writing.last().unwrap();
            assert_eq!(last.did, if applied { Did::Saved } else { Did::Deleted });
            assert!(last.entry().is_some());
        }
    }

    #[test]
    fn that_is_still_under_way_is_not_passed_over() {
        covers!("FS-302");
        let mut rig = Rig::with_users(3);
        let tab = rig.open("users");
        let first = deletes(&rig, tab, &["u0000"]);
        rig.write(first);
        rig.agree();
        let second = deletes(&rig, tab, &["u0001"]);
        rig.write(second);
        let number = rig.sheet().unwrap().number();
        rig.ask(Reading::Write(WriteDeed::Answer(number, Answer::Yes)));
        let undo = rig.last_undo();
        rig.ask(Reading::Write(undo));
        rig.settle();
        assert!(
            rig.held("users/u0000").is_none(),
            "an earlier one was undone"
        );
        assert!(rig.held("users/u0001").is_none());
        rig.undo_last();
        rig.agree();
        assert!(rig.held("users/u0001").is_some());
    }

    #[test]
    fn that_cannot_be_made_as_things_are_can_be_passed_over() {
        covers!("FS-302", "JOB-132");
        let (mut rig, ..) = Rig::with_alice();
        let there = rig.open("users");
        let bob = deletes(&rig, there, &["bob"]);
        rig.write(bob);
        rig.agree();
        in_the_way(&mut rig);
        assert!(differs(&rig).is_fixed());
        assert!(rig.front.firestore.writing.can_pass(differs(&rig)));
        rig.answer_sheet(Answer::Earlier);
        let shown = passing(&rig);
        assert_eq!(shown.skipped[0].0.done.paths, [ALICE]);
        assert!(shown.skipped[0].1.contains("in its place"));
        assert_eq!(shown.next.as_ref().unwrap().done.paths, ["users/bob"]);
        assert!(rig.held("users/bob").is_none(), "nothing is done yet");
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert!(rig.held("users/bob").is_some());
    }

    /// Changes a field inside a map of `alice`, lets others put a number in the place of the map,
    /// and undoes the change.
    fn in_the_way(rig: &mut Rig) {
        let city = json!({"mapValue": {"fields": {"city": {"stringValue": "Lisbon"}}}});
        rig.other_writes(ALICE, json!({"at": city}));
        let tab = rig.open(ALICE);
        let spot = rig.root().at(ALICE);
        rig.act(Action::Firestore(Reading::Refresh(tab)));
        let edit = rig.edit(tab, &spot);
        {
            let state = rig.front.firestore.writing.edit(edit).unwrap();
            let drafts = state.drafts().clone();
            let path = [String::from("at"), String::from("city")];
            let (place, _) = drafts.borrow().at(&path).unwrap();
            drafts.borrow_mut().set_draft(&place, text("Porto"));
        }
        rig.send(edit);
        rig.other_writes(ALICE, json!({"at": {"integerValue": "7"}}));
        rig.undo_last();
        rig.agree();
    }

    #[test]
    fn is_undone_in_one_step_though_documents_change_again_in_every_round() {
        covers!("JOB-132");
        let (mut rig, _) = thirty();
        rig.answer_sheet(Answer::More);
        rig.answer_sheet(Answer::RestoreShown);
        let commits = rig.commits();
        for (round, at) in [3, 17, 29].into_iter().enumerate() {
            let path = format!("users/u{at:04}");
            let newer = json!({"by": {"stringValue": format!("newer {round}")}});
            rig.other_writes(&path, newer.clone());
            rig.answer_sheet(Answer::Yes);
            rig.agree();
            // Only that one is asked about again, and all others are still decided.
            let shown = differs(&rig);
            let paths: Vec<&str> = shown.all.iter().map(|both| both.path.as_str()).collect();
            assert_eq!(paths, [path.as_str()], "round {round}");
            assert_eq!((shown.undecided(), shown.kept()), (1, 29), "round {round}");
            assert_eq!(rig.held(&path), Some(newer));
            assert_eq!(rig.commits(), commits);
            rig.answer_sheet(Answer::Restore(0, true));
        }
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert!(rig.sheet().is_none(), "it is asked once more");
        assert_eq!(rig.commits(), commits + 1);
        for at in 0..30 {
            assert_eq!(
                rig.held(&format!("users/u{at:04}")).unwrap().get("by"),
                None
            );
        }
    }

    #[test]
    fn that_was_decided_on_and_changed_later_is_asked_about_again() {
        covers!("JOB-132", "SEC-052");
        let (mut rig, _) = thirty();
        rig.answer_sheet(Answer::More);
        rig.answer_sheet(Answer::RestoreShown);
        rig.other_writes("users/u0003", json!({"by": {"stringValue": "newer"}}));
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        // One of those that are decided already is another one by now.
        let newest = json!({"by": {"stringValue": "newest"}});
        rig.other_writes("users/u0008", newest.clone());
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert_eq!(rig.held("users/u0008"), Some(newest));
        let shown = differs(&rig);
        assert_eq!(shown.all[0].path, "users/u0008");
        assert_eq!(
            (shown.all.len(), shown.undecided(), shown.kept()),
            (1, 1, 29)
        );
    }

    /// Thirty documents that were deleted, and that others wrote anew.
    fn thirty() -> (Rig, TabId) {
        let mut rig = Rig::with_users(30);
        let tab = rig.open("users");
        let of = |at: usize| rig.root().at(format!("users/u{at:04}"));
        let all: Vec<Spot> = (0..30).map(of).collect();
        rig.write(WriteDeed::Delete(tab, all, Among::Picked, 0, None));
        rig.agree();
        for at in 0..30 {
            rig.other_writes(
                &format!("users/u{at:04}"),
                json!({"by": {"stringValue": "others"}}),
            );
        }
        rig.undo_last();
        rig.agree();
        (rig, tab)
    }

    fn differs(rig: &Rig) -> &crate::app::front::firestore::writing::Differs {
        match rig.sheet() {
            Some(Sheet::Differs(differs)) => differs,
            _ => panic!("the versions are not shown"),
        }
    }

    #[test]
    fn restores_only_versions_that_were_shown_and_decided_on() {
        covers!("JOB-132", "SEC-052");
        let others = json!({"by": {"stringValue": "others"}});
        let (mut rig, _) = thirty();
        assert_eq!(differs(&rig).all.len(), 30);
        assert_eq!(differs(&rig).shown, 20);
        let commits = rig.commits();
        // Nothing is decided yet, and one that is not shown cannot be.
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.commits(), commits);
        rig.answer_sheet(Answer::Restore(25, true));
        assert!(!differs(&rig).restores(25));
        rig.answer_sheet(Answer::RestoreShown);
        assert_eq!(differs(&rig).undecided(), 10);
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.commits(), commits, "ten were never shown");
        assert_eq!(rig.held("users/u0029"), Some(others.clone()));
        rig.answer_sheet(Answer::More);
        assert_eq!(differs(&rig).shown, 30);
        assert_eq!(differs(&rig).undecided(), 10, "showing decides nothing");
        rig.answer_sheet(Answer::RestoreShown);
        // One of them is to stay as the others left it: then nothing is put back.
        rig.answer_sheet(Answer::Restore(7, false));
        assert_eq!(differs(&rig).undecided(), 1);
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.commits(), commits);
        rig.answer_sheet(Answer::Restore(7, true));
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert_eq!(rig.held("users/u0029").unwrap().get("by"), None);
        assert_eq!(
            rig.held("users/u0000").unwrap()["n"],
            json!({"integerValue": "30"})
        );
    }

    #[test]
    fn asks_again_only_about_the_version_that_is_not_there_any_more() {
        covers!("JOB-132");
        let (mut rig, _) = thirty();
        rig.answer_sheet(Answer::More);
        rig.answer_sheet(Answer::RestoreShown);
        let newer = json!({"by": {"stringValue": "newer"}});
        rig.other_writes("users/u0003", newer.clone());
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert_eq!(rig.held("users/u0003"), Some(newer));
        let differs = differs(&rig);
        let stale = differs
            .all
            .iter()
            .filter(|it| it.decision == Decision::Stale);
        let stale: Vec<&str> = stale.map(|both| both.path.as_str()).collect();
        assert_eq!(stale, ["users/u0003"]);
        assert_eq!(differs.undecided(), 1);
    }

    #[test]
    fn that_only_raced_is_tried_again_without_a_decision() {
        covers!("JOB-132");
        let this = firecraft_model::firestore::DatabaseName::new("demo-project", "(default)");
        let this = this.unwrap();
        let read = |states: &[&str]| {
            let versions = states.iter().enumerate().map(|(at, state)| {
                json!({"path": format!("users/u{at}"), "before": null, "now": null,
                    "not_restorable": null, "decision": "none", "state": state})
            });
            let part = json!({"versions": versions.collect::<Vec<_>>()});
            match said_in(&part.to_string(), &this) {
                Some(Said::Differing(all)) => all,
                _ => panic!("the versions are not read"),
            }
        };
        let (mut rig, _) = thirty();
        let Some(Sheet::Differs(sheet)) = rig.sheet_mut() else {
            panic!("the versions are not shown");
        };
        assert!(!sheet.retries());
        sheet.all = read(&["changed", "as_left"]);
        assert!(!sheet.retries());
        assert!(sheet.asks(0) && !sheet.asks(1));
        sheet.all = read(&["as_left", "as_before"]);
        assert!(sheet.retries());
        assert_eq!(sheet.undecided(), 0);
        // The same undo is sent again: it names no version, and finds the documents of others.
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert_eq!(differs(&rig).all.len(), 30);
        assert_eq!(differs(&rig).undecided(), 30);
    }

    #[test]
    fn says_of_each_version_why_it_cannot_be_put_back_and_what_was_decided() {
        covers!("JOB-132");
        let this = firecraft_model::firestore::DatabaseName::new("demo-project", "(default)");
        let one = |path: &str, fixed: serde_json::Value, decision: serde_json::Value| {
            json!({"path": path, "before": null, "now": null,
                "not_restorable": fixed, "decision": decision, "state": "changed"})
        };
        let part = json!({"versions": [
            one("a/1", json!(null), json!(null)),
            one("a/2", json!("parent_not_a_map"), json!("none")),
            one("a/3", json!("fields_not_recorded"), json!("stale")),
            one("a/4", json!("another_reason"), json!("current")),
        ]});
        let this = this.unwrap();
        let Some(Said::Differing(all)) = said_in(&part.to_string(), &this) else {
            panic!("the versions are not read");
        };
        assert!(all.iter().all(|it| it.gone.is_none()), "nobody said when");
        let read: Vec<_> = all.iter().map(|it| (it.fixed, it.decision)).collect();
        assert_eq!(
            read,
            [
                (None, Decision::None),
                (Some(Fixed::NoMap), Decision::None),
                (Some(Fixed::FieldsUnknown), Decision::Stale),
                (Some(Fixed::Other), Decision::Current),
            ]
        );
    }

    #[test]
    fn says_when_a_document_was_not_there_of_those_that_are_not() {
        covers!("JOB-132", "FS-205");
        let this = firecraft_model::firestore::DatabaseName::new("demo-project", "(default)");
        let now = json!({"path": "a/2", "data": {"n": 1},
            "updateTime": "2026-12-20T00:00:00Z"});
        let at = "2026-12-21T00:00:00Z";
        let part = json!({"gone_at": at, "versions": [
            {"path": "a/1", "before": null, "now": null, "state": "changed"},
            {"path": "a/2", "before": null, "now": now, "state": "changed"},
        ]});
        let Some(Said::Differing(all)) = said_in(&part.to_string(), &this.unwrap()) else {
            panic!("the versions are not read");
        };
        assert!(all[1].now.is_some(), "it is read");
        let gone: Vec<_> = all.iter().map(|it| it.gone).collect();
        let time = firecraft_model::firestore::Timestamp::parse_rfc3339(at).ok();
        assert_eq!(gone, [time, None]);
    }

    /// Loses the answer to the next commit, and waits until the engine gives up.
    fn lose(rig: &mut Rig, applied: bool, deed: WriteDeed) {
        *rig.network.lost.lock().unwrap() = Some(applied);
        rig.write(deed);
        rig.agree();
        rig.wait();
        rig.mood(Mood::Answers);
    }

    #[test]
    fn that_was_found_by_looking_it_up_can_be_undone() {
        covers!("JOB-260", "FS-302");
        let (mut rig, tab, spot) = Rig::with_alice();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        *rig.network.lost.lock().unwrap() = Some(true);
        rig.send(edit);
        rig.wait();
        rig.mood(Mood::Answers);
        rig.write(WriteDeed::Check(edit));
        let done = rig.undo_of();
        assert_eq!(done.did, Did::Saved);
        assert_eq!(rig.front.firestore.writing.last(), Some(&done));
        rig.write(WriteDeed::Undo(done));
        rig.agree();
        assert_eq!(rig.held(ALICE), Some(alice()));
    }

    #[test]
    fn of_which_no_earlier_version_is_kept_says_so_when_it_was_looked_up() {
        covers!("JOB-260", "FS-302");
        let (mut rig, tab, spot) = Rig::with_alice();
        rig.set("undo.capture", false);
        rig.settle();
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Alicia"));
        *rig.network.lost.lock().unwrap() = Some(true);
        rig.send(edit);
        rig.wait();
        rig.mood(Mood::Answers);
        rig.write(WriteDeed::Check(edit));
        let news = rig.news();
        let last = news.last().unwrap();
        assert!(last.offer.is_none());
        assert!(last.text.contains("cannot be undone"), "{}", last.text);
        // It is the last change nevertheless.
        assert_eq!(rig.front.firestore.writing.last().unwrap().did, Did::Saved);
        rig.undo_last();
        let why = &passing(&rig).skipped[0].1;
        assert!(why.contains("no earlier version of it is kept"), "{why}");
    }

    #[test]
    fn of_several_without_an_answer_can_be_looked_up() {
        covers!("JOB-260");
        for applied in [true, false] {
            let mut rig = Rig::with_users(3);
            let tab = rig.open("users");
            let two = ["u0000", "u0001"].map(|id| rig.root().at(format!("users/{id}")));
            lose(
                &mut rig,
                applied,
                WriteDeed::Delete(tab, two.to_vec(), Among::Picked, 0, None),
            );
            let commits = rig.commits();
            let news = rig.news();
            let Some(Next::LookUp(number)) = news.last().unwrap().offer.clone() else {
                panic!("it cannot be looked up");
            };
            rig.write(WriteDeed::LookUp(number));
            assert_eq!(rig.commits(), commits, "looking sends nothing");
            let news = rig.news();
            assert_eq!(undo_in(news.last().unwrap()).is_some(), applied);
            assert_eq!(rig.there(tab).len(), if applied { 1 } else { 3 });
            // An answer is given once.
            let sent = rig.sent();
            rig.write(WriteDeed::LookUp(number));
            assert_eq!(rig.sent(), sent);
        }
    }

    #[test]
    fn an_undo_without_an_answer_can_be_looked_up_and_offered_again() {
        covers!("JOB-260", "FS-302");
        for applied in [true, false] {
            let (mut rig, ..) = Rig::with_alice();
            let there = rig.open("users");
            rig.write(WriteDeed::Delete(
                there,
                vec![rig.root().at("users/bob")],
                Among::Picked,
                0,
                None,
            ));
            rig.agree();
            let undo = rig.last_undo();
            lose(&mut rig, applied, undo);
            let news = rig.news();
            let Some(Next::LookUp(number)) = news.last().unwrap().offer.clone() else {
                panic!("it cannot be looked up");
            };
            rig.write(WriteDeed::LookUp(number));
            let status = rig.news().last().unwrap().status;
            let last = rig.front.firestore.writing.last().unwrap().did;
            assert_eq!(rig.held("users/bob").is_some(), applied);
            // What was made can be made again, and what was not made can be tried once more.
            if applied {
                assert_eq!(status, Status::Success);
                assert_ne!(last, Did::Deleted);
            } else {
                assert_eq!((status, last), (Status::Info, Did::Deleted));
            }
            rig.undo_last();
            rig.agree();
            assert_ne!(rig.held("users/bob").is_some(), applied);
        }
    }

    #[test]
    fn asks_before_it_reads_much_and_once_more_when_it_knows_more() {
        covers!("PRD-015", "SEC-052");
        // An undo reads what it puts back.
        let mut rig = Rig::with_users(3);
        let tab = rig.open("users");
        let two = ["u0000", "u0001"].map(|id| rig.root().at(format!("users/{id}")));
        rig.write(WriteDeed::Delete(tab, two.to_vec(), Among::Picked, 0, None));
        rig.agree();
        rig.set("safety.large_read_items", 1);
        rig.settle();
        rig.forget();
        rig.undo_last();
        let question = rig.question();
        assert_eq!(question.asks, Asks::Read);
        assert_eq!(question.reads, Some(2));
        assert_eq!(question.what, What::Back(Way::Undo));
        let lines = question.lines.join(" ");
        assert!(lines.contains("2 reads"), "{lines}");
        assert!(!lines.contains("You can undo it afterwards"), "{lines}");
        assert_eq!(rig.sent(), 0, "nothing is read before the answer");
        rig.answer_sheet(Answer::No);
        assert_eq!(rig.sent(), 0);
        // That the undo cannot be undone is found when they were read, and is a question of its own.
        rig.set("undo.capture_items", 1);
        rig.settle();
        let commits = rig.commits();
        rig.undo_last();
        assert_eq!(rig.question().asks, Asks::Read);
        assert!(!rig.question().lines.join(" ").contains("cannot be undone"));
        rig.answer_sheet(Answer::Yes);
        assert!(rig.sent() > 0);
        let question = rig.question();
        assert_ne!(question.asks, Asks::Read, "the same is asked twice");
        assert!(question.lines.join(" ").contains("cannot be undone"));
        assert_eq!(rig.commits(), commits, "one answer is taken for both");
        assert!(rig.held("users/u0000").is_none());
        rig.answer_sheet(Answer::Yes);
        assert!(rig.sheet().is_none());
        assert!(rig.held("users/u0000").is_some());
    }

    #[test]
    fn that_cannot_be_undone_says_so_before_and_after() {
        covers!("FS-161", "FS-302");
        let mut rig = Rig::with_users(3);
        rig.set("undo.capture_items", 1);
        let tab = rig.open("users");
        let of = |id: &str| rig.root().at(format!("users/{id}"));
        let two = vec![of("u0000"), of("u0001")];
        rig.write(WriteDeed::Delete(tab, two, Among::Picked, 0, None));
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
        assert!(news[0].offer.is_none());
        assert!(news[0].text.contains("cannot be undone"));
        // It is still the last change, and no earlier one is undone in its place.
        let last = rig.front.firestore.writing.last().unwrap();
        assert!(last.entry().is_none());
        rig.undo_last();
        assert!(passing(&rig).skipped[0].1.contains("cannot be undone"));
        assert!(passing(&rig).next.is_none());
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.commits(), 1);
    }

    #[test]
    fn leaves_the_selection_on_the_same_documents() {
        covers!("FS-012");
        let mut rig = Rig::with_users(4);
        let tab = rig.open("users");
        let of = rig.front.firestore.collection_mut(tab).unwrap();
        of.select([1, 3], Some(3));
        let first = rig.root().at("users/u0000");
        rig.write(WriteDeed::Delete(tab, vec![first], Among::Picked, 0, None));
        rig.answer_sheet(Answer::Yes);
        let of = rig.front.firestore.collection(tab).unwrap();
        assert_eq!(**of.selected(), BTreeSet::from([1, 3]));
        assert_eq!(of.current().unwrap().1.id, "u0003");
    }
}
