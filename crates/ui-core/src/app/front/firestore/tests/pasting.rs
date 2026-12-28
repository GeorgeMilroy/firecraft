//! Pasting into the documents of a collection: what is shown is what is sent, and nothing is sent
//! that was not shown.

#[cfg(test)]
mod a_paste {
    use firecraft_engine::LeadsTo;
    use firecraft_engine::commands::activity::{EntryView, List, ListParams};
    use firecraft_model::firestore::{FieldPath, Kind};
    use firecraft_testkit::covers;
    use serde_json::{Value, json};

    use super::super::{Mood, Reading, Rig, SECRET};
    use crate::app::front::Action;
    use crate::app::front::firestore::collection::{DataView, Item};
    use crate::app::front::firestore::many::{Block, Skip};
    use crate::app::front::firestore::pasting::{Below, Pasted, PastedAt, elsewhere};
    use crate::app::front::firestore::writing::{Answer, Sheet, WriteDeed};
    use crate::app::front::marking::{MarkDeed, OnDatabase};
    use crate::app::workspace::model::TabId;
    use crate::data_views::editors::Draft;
    use crate::data_views::paste::Refusal;
    use crate::tokens::data::{PASTE_BYTES, PASTE_CELLS};

    impl Rig {
        /// The cells of the collection in `tab` from its row `row` on, in these columns. None
        /// takes no value.
        fn below(&self, tab: TabId, row: usize, columns: &[Option<&str>]) -> Below {
            let collection = self.front.firestore.collection(tab).unwrap();
            let rows = collection.rows().len();
            let spots = (row..rows).map(|row| (collection.spot_of(row).unwrap(), true));
            let path = |name: &&str| FieldPath::parse(name).unwrap();
            let view = self.front.connections.view(&self.connection).unwrap();
            Below {
                at: PastedAt {
                    collection: collection.place_in_use().unwrap(),
                    leads: LeadsTo::of(view),
                },
                documents: spots.take(PASTE_CELLS).collect(),
                rows: rows - row,
                columns: columns.iter().map(|it| it.as_ref().map(path)).collect(),
            }
        }

        fn pastes(&mut self, tab: TabId, row: usize, columns: &[Option<&str>], text: &str) {
            let below = self.below(tab, row, columns);
            let pasted = Pasted::over(&below, text).unwrap();
            self.write(WriteDeed::Paste(tab, pasted));
        }

        /// Undoes the last change, with a yes to what is asked about that.
        fn undoes(&mut self) {
            self.undo_last();
            while matches!(self.sheet(), Some(Sheet::Question(_))) {
                self.answer_sheet(Answer::Yes);
            }
        }

        /// The newest entry of the log.
        fn logged(&self) -> EntryView {
            let list = self.call::<List>(ListParams::default());
            list.entries.into_iter().next().unwrap()
        }
    }

    /// The database that the paste goes to is closed to changes after it was shown.
    fn closed(rig: &mut Rig, how: usize) {
        match how {
            0 => {
                let view = rig.front.connections.get(&rig.connection).unwrap();
                let on = OnDatabase {
                    connection: rig.connection.clone(),
                    database: String::from("(default)"),
                    leads: LeadsTo::of(view),
                    deed: MarkDeed::Mark,
                };
                rig.act(Action::OnDatabase(on));
                rig.settle();
            }
            1 => rig.change_connection(None, Some(true)),
            _ => rig.removes_connection(),
        }
    }

    fn age(age: &str) -> Value {
        json!({"integerValue": age})
    }

    #[test]
    fn into_several_documents_is_shown_and_sent_in_one_step_that_is_undone_in_one() {
        covers!("UX-206", "JOB-261");
        let (mut rig, tab) = Rig::with_people();
        let before = ["ada", "bob", "eva"].map(|id| rig.held(&format!("users/{id}")));
        let columns = [None, Some("name"), Some("age")];
        rig.pastes(tab, 0, &columns, "x\tAda L\t37\nx\tBob\t5\nx\tEva\t41\n");
        assert_eq!(rig.sent(), 0);
        // Bob has no age: of which type it is only the user knows.
        let many = rig.many();
        assert!(many.plan.needs_type && many.absent().is_none());
        assert!(many.plan.changed.is_empty());
        assert_eq!(many.left_out(), 3);
        rig.presses();
        assert_eq!(rig.sent(), 0, "a type is taken that nobody chose");
        rig.many().set_absent(Kind::Integer);
        let many = rig.many();
        assert_eq!(many.plan.changed, [0, 1]);
        assert_eq!(many.plan.skipped, [(Skip::Pasted, vec![2])]);
        assert!(many.destroys());
        assert_eq!(many.diff(0).unwrap().changes.len(), 2);
        assert_eq!(many.diff(1).unwrap().changes.len(), 1);
        // A press on what was drawn before the type was chosen is about something else.
        let old = many.revision - 1;
        rig.answer_sheet(Answer::Change(old));
        assert_eq!(rig.sent(), 0);
        rig.presses();
        assert!(rig.sheet().is_none());
        assert_eq!(rig.commits(), 1);
        let held = |rig: &Rig, id: &str| rig.held(&format!("users/{id}")).unwrap();
        assert_eq!(held(&rig, "ada")["age"], age("37"));
        assert_eq!(held(&rig, "ada")["name"], json!({"stringValue": "Ada L"}));
        assert_eq!(held(&rig, "bob")["age"], age("5"));
        let logged = rig.logged();
        assert_eq!(logged.command, "firestore.documents.update_many");
        assert_eq!(logged.effect, "destructive");
        assert_eq!(logged.targets.len(), 2);
        rig.undoes();
        let after = ["ada", "bob", "eva"].map(|id| rig.held(&format!("users/{id}")));
        assert_eq!(after, before);
        assert_eq!(rig.commits(), 2);
    }

    #[test]
    fn that_replaces_nothing_destroys_nothing() {
        covers!("UX-206");
        let (mut rig, tab) = Rig::with_people();
        rig.pastes(tab, 0, &[Some("city")], "Rome\nOslo\n");
        rig.many().set_absent(Kind::String);
        assert!(!rig.many().destroys());
        rig.presses();
        assert_eq!(rig.logged().effect, "write");
        assert_eq!(rig.commits(), 1);
    }

    #[test]
    fn with_a_value_that_does_not_fit_writes_nothing_at_all() {
        covers!("UX-206");
        let (mut rig, tab) = Rig::with_people();
        rig.put(
            "users/fay",
            json!({"age": {"mapValue": {"fields": {
                "__type__": {"stringValue": "__vector__"},
                "value": {"arrayValue": {"values": [{"doubleValue": 1}]}}
            }}}}),
        );
        rig.read(Reading::Run(tab));
        rig.forget();
        rig.pastes(tab, 0, &[Some("age")], "37\n\nold\n[2.0]\n");
        let many = rig.many();
        let refused: Vec<(usize, Refusal)> = (many.plan.refused.iter())
            .map(|cell| (cell.target.row, cell.reason))
            .collect();
        assert_eq!(refused, [(2, Refusal::NotOfType), (3, Refusal::NotEdited)]);
        assert_eq!(many.plan.empty, 1, "the empty text over Bob's age");
        let said = many.plan.refused[0].said();
        assert!(said.contains("users/eva") && said.contains("age"), "{said}");
        assert!(many.why_not().unwrap().contains("cannot be written"));
        rig.presses();
        assert_eq!(rig.sent(), 0);
        assert_eq!(rig.held("users/ada").unwrap()["age"], age("36"));
    }

    #[test]
    fn into_one_document_is_an_edit_of_it() {
        covers!("UX-206");
        let (mut rig, tab) = Rig::with_people();
        // An editor in which nothing was typed is no obstacle, and holds the old version no more.
        let spot = rig.root().at("users/ada");
        rig.edit(tab, &spot);
        rig.pastes(tab, 0, &[Some("age")], "37");
        assert_eq!(rig.many().plan.changed, [0]);
        // What others write beside it meanwhile is found, and is not overwritten.
        rig.other_writes(
            "users/ada",
            json!({"name": {"stringValue": "Ada"}, "age": {"integerValue": "50"}}),
        );
        rig.presses();
        assert!(matches!(rig.sheet(), Some(Sheet::Meanwhile { .. })));
        assert_eq!(rig.held("users/ada").unwrap()["age"], age("50"));
        rig.answer_sheet(Answer::Overwrite);
        while matches!(rig.sheet(), Some(Sheet::Question(_))) {
            rig.answer_sheet(Answer::Yes);
        }
        assert_eq!(rig.held("users/ada").unwrap()["age"], age("37"));
        assert!(rig.front.firestore.writing.edits().is_empty());

        // Undisturbed it is sent at once, with the changed field alone.
        rig.forget();
        rig.pastes(tab, 2, &[Some("name"), Some("age")], "Eva\t42");
        rig.presses();
        assert!(rig.sheet().is_none());
        assert_eq!(rig.commits(), 1);
        let logged = rig.logged();
        assert_eq!(logged.command, "firestore.documents.update");
        assert_eq!(logged.effect, "destructive", "it is taken for typed values");
        assert_eq!(rig.held("users/eva").unwrap()["age"], age("42"));
        rig.undoes();
        assert_eq!(rig.held("users/eva").unwrap()["age"], age("41"));
    }

    #[test]
    fn that_is_refused_for_one_document_stays_in_its_editor_and_is_said() {
        covers!("UX-206", "UX-365");
        let (mut rig, tab) = Rig::with_people();
        rig.pastes(tab, 0, &[Some("age")], "37");
        rig.mood(Mood::Refuses);
        rig.presses();
        rig.mood(Mood::Answers);
        let spot = rig.root().at("users/ada");
        let edit = rig.front.firestore.writing.edit_at(&spot).unwrap();
        assert!(edit.is_unsaved() && edit.problem().is_some());
        let news = rig.news();
        let news = &news.last().unwrap().text;
        assert!(news.contains("kept in the editor"), "{news}");
        assert!(!news.contains("37"), "{news}");
    }

    #[test]
    fn beside_what_is_not_saved_or_elsewhere_is_not_made() {
        covers!("UX-365", "SEC-052");
        let (mut rig, tab) = Rig::with_people();
        let spot = rig.root().at("users/eva");
        rig.pastes(tab, 0, &[Some("age")], "37\n\n42");
        let other = rig.open("users/eva");
        let edit = rig.edit(other, &spot);
        rig.types(edit, "name", Draft::String("Evelyn".into()));
        rig.forget();
        rig.presses();
        let problem = rig.many().problem.clone().unwrap();
        assert!(problem.message.contains("not saved"), "{}", problem.message);
        assert_eq!(rig.sent(), 0);
        let (mut rig, tab) = Rig::with_people();
        for text in ["37", "37\n\n42"] {
            rig.pastes(tab, 0, &[Some("age")], text);
        }
        rig.change_connection(Some("There"), None);
        rig.forget();
        rig.presses();
        let problem = rig.many().problem.clone().unwrap();
        assert!(problem.message.contains("Nothing was changed"));
        assert_eq!(rig.commits(), 0);
    }

    #[test]
    fn where_nothing_may_be_written_since_it_was_shown_says_why_and_leaves_no_edit() {
        covers!("UX-206", "SEC-050", "UX-365");
        for text in ["37", "37\n\n42"] {
            for (how, why) in ["marked read-only", "is read-only", "not saved any more"]
                .into_iter()
                .enumerate()
            {
                let (mut rig, tab) = Rig::with_people();
                rig.pastes(tab, 0, &[Some("age")], text);
                closed(&mut rig, how);
                rig.forget();
                rig.news();
                rig.presses();
                // The dialog is still open, and says it.
                assert!(rig.sheet().is_some(), "{why}: the dialog is gone");
                let said = rig.many().problem.clone().expect(why).message;
                assert!(said.starts_with("Nothing was changed."), "{said}");
                assert!(said.contains(why), "{said}");
                assert_eq!(rig.sent(), 0);
                assert!(rig.front.firestore.writing.edits().is_empty(), "{why}");
                rig.answer_sheet(Answer::No);
                assert!(rig.sheet().is_none());
                assert!(rig.front.may_quit(), "something is left unsaved");
            }
        }
    }

    #[test]
    fn of_a_map_and_of_a_field_inside_it_is_not_guessed_at() {
        covers!("UX-206");
        let mut rig = Rig::new();
        rig.put(
            "users/ada",
            json!({"m": {"mapValue": {"fields": {"x": {"integerValue": "1"}}}}}),
        );
        let tab = rig.open("users");
        rig.forget();
        rig.pastes(tab, 0, &[Some("m"), Some("m.x")], "{\"x\": 2}\t3");
        assert_eq!(rig.many().plan.blocked, [(Block::Overlaps, vec![0])]);
        rig.presses();
        assert_eq!(rig.sent(), 0);
        rig.answer_sheet(Answer::No);
        // Only one of them is another value than before.
        rig.pastes(tab, 0, &[Some("m"), Some("m.x")], "{\"x\": 1}\t3");
        assert_eq!(rig.many().plan.changed, [0]);
    }

    #[test]
    fn that_is_too_large_or_falls_beside_the_documents_is_refused_whole() {
        covers!("UX-206");
        let (rig, tab) = Rig::with_people();
        let below = rig.below(tab, 1, &[None, Some("name")]);
        let why = |text: &str| Pasted::over(&below, text).unwrap_err();
        assert!(why(&"x".repeat(PASTE_BYTES + 1)).contains("8 MiB"));
        assert!(why(&"x\n".repeat(PASTE_CELLS + 1)).contains("1000 cells"));
        let said = why("a\tb\nc\td\ne\tf");
        assert!(
            said.contains("3 rows by 2 columns") && said.contains("2 rows"),
            "{said}"
        );
        assert!(why("a\tb\tc").contains("1 rows by 3 columns"));
        assert!(why("a").contains("take no value"));
        assert!(why("").contains("no text"));
        // One of the rows is a document that was deleted since.
        let mut below = rig.below(tab, 0, &[Some("name")]);
        below.documents[1].1 = false;
        assert!(Pasted::over(&below, "a").is_ok());
        let said = Pasted::over(&below, "a\nb").unwrap_err();
        assert!(
            said.ends_with("holds no document. Nothing was pasted."),
            "{said}"
        );
    }

    /// What the user is told last, when nothing is asked.
    fn refused(rig: &mut Rig) {
        assert!(rig.sheet().is_none());
        let news = rig.front.firestore.writing.take_news();
        let said: Vec<String> = news.into_iter().map(|it| it.text).collect();
        assert_eq!(said, [elsewhere()]);
        assert_eq!(rig.commits(), 0);
    }

    #[test]
    fn goes_to_the_collection_that_it_was_asked_for_in_and_to_no_other() {
        covers!("UX-206");
        let (mut rig, tab) = Rig::with_people();
        let of_tab = rig.below(tab, 0, &[Some("name")]);
        let of_tab = Pasted::over(&of_tab, "x").unwrap();
        // The panel of a document is in use, which is no collection.
        let collection = rig.collection(tab);
        collection.looks.view = DataView::Panels;
        collection.choose_in_panel(0, Some(Item::Document(String::from("ada"))));
        collection.focus_panel(1);
        rig.write(WriteDeed::Paste(tab, of_tab.clone()));
        refused(&mut rig);
        rig.collection(tab).focus_panel(0);
        let mut other = of_tab.clone();
        other.at.collection = rig.root().at("users/ada/users");
        rig.write(WriteDeed::Paste(tab, other));
        refused(&mut rig);
        rig.write(WriteDeed::Paste(tab, of_tab));
        assert_eq!(rig.many().collection().as_deref(), Some("users"));
    }

    #[test]
    fn goes_nowhere_when_the_connection_leads_elsewhere_by_then() {
        covers!("UX-206", "ARC-052");
        let (mut rig, tab) = Rig::with_people();
        let below = rig.below(tab, 0, &[Some("name")]);
        let pasted = Pasted::over(&below, "x").unwrap();
        rig.replaces(|it| it["projectId"] = json!("other-project"));
        rig.settle();
        // The same documents are shown there.
        rig.read(Reading::Refresh(tab));
        rig.forget();
        let _ = rig.front.firestore.writing.take_news();
        rig.write(WriteDeed::Paste(tab, pasted));
        refused(&mut rig);
    }

    #[test]
    fn prints_nothing_of_the_text_and_of_the_project() {
        covers!("SEC-091");
        let (rig, tab) = Rig::with_people();
        let below = rig.below(tab, 0, &[Some("name")]);
        let pasted = Pasted::over(&below, SECRET).unwrap();
        let printed = format!("{:?}", WriteDeed::Paste(tab, pasted));
        for held in [SECRET, "name", "ada"] {
            assert!(!printed.contains(held), "{printed}");
        }
    }
}
