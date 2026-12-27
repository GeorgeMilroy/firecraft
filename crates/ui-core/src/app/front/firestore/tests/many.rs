//! Changing a field of several documents: what is shown is what the engine does, and nothing is
//! sent that was not shown.

#[cfg(test)]
mod a_field {
    use firecraft_engine::Caller;
    use firecraft_engine::commands::firestore_writes::UpdateMany;
    use firecraft_model::firestore::{Map, Value};
    use firecraft_ports::fakes::block_on;
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::{Mood, Reading, Rig, SECRET};
    use crate::app::front::firestore::many::{Among, Block, Doing, Judged, Many, Part, Skip, Wish};
    use crate::app::front::firestore::sending::{Call, update_many};
    use crate::app::front::firestore::spot::Spot;
    use crate::app::front::firestore::writing::{Answer, Asks, Did, Next, Sheet, What, WriteDeed};
    use crate::app::workspace::model::TabId;
    use crate::data_views::editors::Draft;
    use crate::status::Status;
    use crate::tokens::data::READ_AGAIN_AT_A_TIME;

    fn text(text: &str) -> Draft {
        Draft::String(text.to_owned())
    }

    impl Rig {
        /// Three people, of whom one has no age, and the tab of their collection.
        pub(in super::super) fn with_people() -> (Self, TabId) {
            let mut rig = Self::new();
            rig.put(
                "users/ada",
                json!({"name": {"stringValue": "Ada"}, "age": {"integerValue": "36"}}),
            );
            rig.put("users/bob", json!({"name": {"stringValue": "Bob"}}));
            rig.put(
                "users/eva",
                json!({"name": {"stringValue": "Eva"}, "age": {"integerValue": "41"}}),
            );
            let tab = rig.open("users");
            rig.forget();
            (rig, tab)
        }

        fn wish(&self, tab: TabId, doing: Doing, field: &str) -> WriteDeed {
            let collection = self.front.firestore.collection(tab).unwrap();
            let spots: Option<Vec<Spot>> = (0..collection.rows().len())
                .map(|row| collection.spot_of(row))
                .collect();
            let wish = Wish {
                doing,
                among: Among::Loaded,
                field: field.to_owned(),
                spots: spots.unwrap(),
                left_out: 0,
            };
            WriteDeed::ChangeMany(tab, wish)
        }

        fn changes(&mut self, tab: TabId, doing: Doing, field: &str) {
            let deed = self.wish(tab, doing, field);
            self.write(deed);
        }

        pub(in super::super) fn many(&mut self) -> &mut Many {
            let number = self.sheet().expect("nothing is asked").number();
            let many = self.front.firestore.writing.many_mut(number);
            many.expect("another question is open")
        }

        /// Presses the main button as it is drawn now.
        pub(in super::super) fn presses(&mut self) {
            let revision = self.many().revision;
            self.answer_sheet(Answer::Change(revision));
        }

        fn plan(&mut self) -> (Vec<String>, Vec<(Skip, Vec<String>)>) {
            let many = self.many();
            let skipped = many.plan.skipped.iter();
            let skipped = skipped.map(|(why, all)| (*why, many.paths(all))).collect();
            (many.paths(&many.plan.changed), skipped)
        }
    }

    /// The fields as the service keeps them, which has no negative zero (KC-610).
    fn stored(fields: &Map) -> Map {
        let mut all = Map::new();
        for (name, value) in fields.iter() {
            let value = match value {
                Value::Double(number) if *number == 0.0 => Value::Double(0.0),
                Value::Map(inner) => Value::Map(stored(inner)),
                other => other.clone(),
            };
            all.insert(name.clone(), value);
        }
        all
    }

    /// Documents of every kind that matters to a change of the fields `a`, `b` and `m`.
    fn documents() -> Vec<serde_json::Value> {
        let map = |fields: serde_json::Value| json!({"mapValue": {"fields": fields}});
        let one = json!({"integerValue": "1"});
        let vector = map(json!({
            "__type__": {"stringValue": "__vector__"},
            "value": {"arrayValue": {"values": [{"doubleValue": 1.5}]}},
        }));
        let reserved = map(json!({"__odd__": one, "x": one}));
        vec![
            json!({}),
            json!({"a": one}),
            json!({"a": {"stringValue": "new"}}),
            json!({"a": {"doubleValue": 0.0}}),
            json!({"b": one}),
            json!({"a": one, "b": one}),
            json!({"a": map(json!({"x": one})), "m": map(json!({}))}),
            json!({"a": one, "m": map(json!({"x": one, "y": one}))}),
            json!({"a": one, "m": one}),
            json!({"a": one, "m": {"nullValue": null}}),
            json!({"a": vector, "m": map(json!({"x": vector}))}),
            json!({"a": map(json!({"v": vector})), "m": vector}),
            json!({"a": {"arrayValue": {"values": [vector]}}, "m": reserved}),
            json!({"a": reserved}),
        ]
    }

    /// Changes of the fields `a` and `m.x`: what is done, the field, the new name, the value and
    /// whether it replaces.
    fn wishes() -> Vec<(Doing, &'static str, &'static str, Draft, bool)> {
        let none = || text("");
        let mut all = Vec::new();
        for field in ["a", "m", "m.x", "a.x.deep", "`a.x`"] {
            all.push((Doing::Remove, field, "", none(), false));
            for (value, over) in [
                (text("new"), false),
                (text("new"), true),
                (Draft::Double("0".into()), true),
                (Draft::Double("-0".into()), true),
                (Draft::Map(Vec::new()), true),
            ] {
                all.push((Doing::Add, field, "", value, over));
            }
        }
        for (field, to) in [
            ("a", "b"),
            ("a", "m.new"),
            ("m.x", "a"),
            ("m.x", "m.z"),
            ("m", "n.o"),
            ("a", "`m.x`"),
        ] {
            all.push((Doing::Rename, field, to, none(), false));
        }
        all
    }

    #[test]
    fn becomes_in_each_document_what_was_shown() {
        covers!("JOB-261");
        let mut rig = Rig::new();
        rig.put("users/zoe", json!({}));
        let mut counts = [0; 3];
        for before in documents() {
            for (doing, field, to, draft, over) in wishes() {
                rig.other_writes("users/zoe", before.clone());
                let tab = rig.open("users");
                rig.read(Reading::Refresh(tab));
                rig.changes(tab, doing, field);
                let many = rig.many();
                many.set_to(to.to_owned());
                many.set_draft(draft);
                many.set_overwrite(over);
                let what = format!(
                    "{doing:?} {field} {to} {over} {:?} in {before}",
                    many.draft().kind()
                );
                assert!(many.plan.fault.is_none(), "{what}");
                let steps = many.plan.steps.clone().unwrap();
                let step = &steps.of(0)[0];
                let fields: Map = many.documents[0].version.fields.clone();
                let judged = step.judge(&fields);
                let after = step.after(&fields);
                let Some(Call::UpdateMany(params, _)) = update_many(many, &steps) else {
                    panic!("{what}: it cannot be sent");
                };
                rig.answer_sheet(Answer::No);
                let engine = rig.engine.by(Caller::Cli);
                let given = vec![String::from("users/zoe")];
                let mut running = engine.call_confirming::<UpdateMany>(params, given);
                rig.spawner.run_until_stalled();
                let made = block_on(running.outcome()).unwrap();
                match (judged, made) {
                    (Judged::Changes, Ok(made)) => {
                        counts[0] += 1;
                        assert_eq!((made.changed, made.skipped), (1, 0), "{what}");
                        rig.read(Reading::Refresh(tab));
                        let collection = rig.front.firestore.collection(tab).unwrap();
                        let is = &collection.rows().get(0).unwrap().fields;
                        assert!(*is == stored(&after), "{what}");
                    }
                    (Judged::Skipped(_), Ok(made)) => {
                        counts[1] += 1;
                        assert_eq!((made.changed, made.skipped), (0, 1), "{what}");
                    }
                    (Judged::Blocked(_), Err(error)) => {
                        counts[2] += 1;
                        assert_eq!(error.code().as_str(), "firestore.write_invalid", "{what}");
                    }
                    // A map that holds a value that is not edited here is never replaced (FS-094),
                    // though the engine takes a map that leaves it out for a removal.
                    (Judged::Blocked(Block::ReadOnly), Ok(_)) if doing == Doing::Add => {}
                    (judged, made) => panic!("{what}: {judged:?}, but {:?}", made.is_ok()),
                }
            }
        }
        assert!(counts.iter().all(|count| *count > 30), "{counts:?}");
    }

    #[test]
    fn is_renamed_where_it_is_and_the_others_are_counted() {
        covers!("JOB-261", "FS-302");
        let (mut rig, tab) = Rig::with_people();
        rig.changes(tab, Doing::Rename, "age");
        rig.many().set_to("years".into());
        let (changed, skipped) = rig.plan();
        assert_eq!(changed, ["users/ada", "users/eva"]);
        assert_eq!(skipped, [(Skip::Lacks, vec!["users/bob".to_owned()])]);
        assert_eq!(rig.many().diff(0).unwrap().changes.len(), 2);
        assert_eq!(rig.sent(), 0, "it is shown without a request");
        rig.presses();
        assert!(
            rig.sheet().is_none(),
            "the count that was shown is asked again"
        );
        assert_eq!(rig.commits(), 1);
        assert_eq!(
            rig.held("users/eva").unwrap(),
            json!({"name": {"stringValue": "Eva"}, "years": {"integerValue": "41"}})
        );
        assert_eq!(rig.sent(), 1, "nothing is read again");
        let collection = rig.front.firestore.collection(tab).unwrap();
        let years = collection.rows().get(0).unwrap().fields.get("years");
        assert_eq!(years, Some(&Value::Integer(36)));
        let news = rig.news();
        let news = news.last().unwrap();
        assert_eq!(news.status, Status::Success);
        assert_eq!(news.text, "2 documents were changed. 1 was left as it is.");
        let Some(Next::Undo(done)) = news.offer.clone() else {
            panic!("it cannot be undone");
        };
        assert_eq!(done.did, Did::Changed(Doing::Rename));
        assert_eq!(done.paths, ["users/ada", "users/eva"]);
        rig.write(WriteDeed::Undo(done));
        rig.agree();
        assert_eq!(
            rig.held("users/ada").unwrap(),
            json!({"name": {"stringValue": "Ada"}, "age": {"integerValue": "36"}})
        );
    }

    #[test]
    fn is_added_with_its_type_and_replaces_nothing_unless_told_to() {
        covers!("JOB-261");
        let (mut rig, tab) = Rig::with_people();
        rig.changes(tab, Doing::Add, "age");
        assert!(rig.many().why_not().is_none(), "an empty text is a value");
        rig.many().set_draft(Draft::Integer("x".into()));
        assert_eq!(rig.many().plan.fault.as_ref().unwrap().0, Part::Value);
        rig.presses();
        assert_eq!(rig.commits(), 0);
        rig.many().set_draft(Draft::Double("36".into()));
        let (changed, skipped) = rig.plan();
        assert_eq!(changed, ["users/bob"]);
        assert_eq!(skipped[0].0, Skip::Has);
        rig.many().set_overwrite(true);
        assert_eq!(rig.plan().0.len(), 3, "36 and 36.0 are not the same");
        rig.many().set_draft(Draft::Integer("36".into()));
        assert_eq!(rig.plan().1, [(Skip::Same, vec!["users/ada".to_owned()])]);
        rig.presses();
        rig.agree();
        for id in ["ada", "bob", "eva"] {
            let held = rig.held(&format!("users/{id}")).unwrap();
            assert_eq!(held["age"], json!({"integerValue": "36"}), "{id}");
        }
    }

    #[test]
    fn is_changed_only_as_it_was_drawn_when_the_button_was_pressed() {
        covers!("SEC-052");
        let (mut rig, tab) = Rig::with_people();
        rig.changes(tab, Doing::Remove, "age");
        let shown = rig.many().revision;
        rig.many().set_field("name".into());
        rig.answer_sheet(Answer::Change(shown));
        assert_eq!(rig.sent(), 0);
        assert!(!rig.many().is_sending());
        // The answer that other questions take is none here.
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.sent(), 0);
        let number = rig.sheet().unwrap().number();
        let shown = rig.many().revision;
        let press = Reading::Write(WriteDeed::Answer(number, Answer::Change(shown)));
        rig.ask(press.clone());
        rig.many().set_field("age".into());
        assert_eq!(rig.many().field(), "name", "what is sent is not typed over");
        rig.ask(press);
        rig.settle();
        assert_eq!(rig.commits(), 1);
        assert!(rig.held("users/ada").unwrap().get("name").is_none());
        assert!(rig.held("users/ada").unwrap().get("age").is_some());
    }

    #[test]
    fn is_not_changed_in_another_number_of_documents_than_was_shown() {
        covers!("SEC-052");
        // Two are changed and one was shown, then one is changed and two were shown.
        for (field, shown) in [("age", vec![0]), ("only", vec![0, 1])] {
            let (mut rig, tab) = Rig::with_people();
            rig.put("users/bob", json!({"only": {"booleanValue": true}}));
            rig.read(Reading::Refresh(tab));
            rig.changes(tab, Doing::Remove, field);
            rig.many().plan.changed = shown;
            rig.presses();
            let problem = rig.many().problem.clone().unwrap();
            assert!(
                problem.message.contains("not what was shown"),
                "{}",
                problem.message
            );
            assert_eq!(rig.commits(), 0, "{field}");
        }
    }

    #[test]
    fn is_not_changed_beside_changes_that_are_not_saved() {
        covers!("UX-365");
        let (mut rig, tab) = Rig::with_people();
        let spot = rig.root().at("users/eva");
        rig.changes(tab, Doing::Remove, "age");
        // It is edited in another tab after the dialog was opened.
        let other = rig.open("users/eva");
        let edit = rig.edit(other, &spot);
        rig.types(edit, "name", text("Evelyn"));
        rig.forget();
        rig.presses();
        let problem = rig.many().problem.clone().unwrap();
        assert!(problem.message.contains("not saved"), "{}", problem.message);
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn is_not_changed_through_a_connection_that_is_another_by_now() {
        covers!("SEC-052");
        let (mut rig, tab) = Rig::with_people();
        rig.changes(tab, Doing::Remove, "age");
        rig.change_connection(Some("There"), None);
        rig.forget();
        rig.presses();
        let problem = rig.many().problem.clone().unwrap();
        assert!(
            problem
                .message
                .contains("the connection is not what it was"),
            "{}",
            problem.message
        );
        assert_eq!(rig.commits(), 0);
    }

    #[test]
    fn is_changed_in_none_when_one_is_another_version_than_was_shown() {
        covers!("JOB-261");
        let (mut rig, tab) = Rig::with_people();
        rig.changes(tab, Doing::Remove, "name");
        rig.other_writes("users/eva", json!({"name": {"stringValue": "Evelyn"}}));
        rig.presses();
        let Some(Sheet::Differs(differs)) = rig.sheet() else {
            panic!("the one that changed is not named");
        };
        assert_eq!(differs.field, Some(Doing::Remove));
        assert_eq!(differs.all[0].path, "users/eva");
        // Nothing can be agreed to there: the change is begun again.
        let commits = rig.commits();
        rig.answer_sheet(Answer::Yes);
        assert!(rig.sheet().is_none());
        assert_eq!(rig.commits(), commits);
        for id in ["ada", "bob", "eva"] {
            assert!(
                rig.held(&format!("users/{id}"))
                    .unwrap()
                    .get("name")
                    .is_some()
            );
        }
    }

    #[test]
    fn of_one_document_that_changed_is_not_taken_for_a_deletion() {
        covers!("SEC-052");
        let mut rig = Rig::with_users(1);
        let tab = rig.open("users");
        rig.changes(tab, Doing::Remove, "n");
        rig.other_writes("users/u0000", json!({"n": {"integerValue": "9"}}));
        rig.presses();
        assert!(matches!(rig.sheet(), Some(Sheet::Differs(_))));
        rig.answer_sheet(Answer::Yes);
        assert_eq!(
            rig.held("users/u0000"),
            Some(json!({"n": {"integerValue": "9"}}))
        );
    }

    #[test]
    fn is_sent_only_while_every_document_can_take_it() {
        covers!("JOB-261");
        let (mut rig, tab) = Rig::with_people();
        rig.changes(tab, Doing::Add, "age.months");
        let many = rig.many();
        assert_eq!(many.plan.blocked.len(), 1);
        assert_eq!(many.plan.blocked[0], (Block::NoMap, vec![0, 2]));
        assert!(many.why_not().is_some());
        rig.presses();
        assert_eq!(rig.sent(), 0);
        // What is typed wrongly is said at its place.
        for (field, to, part) in [
            ("", "x", Part::Field),
            ("a..b", "x", Part::Field),
            ("age", "", Part::To),
            ("age", "age", Part::To),
            ("age", "age.x", Part::To),
            ("age.x", "age", Part::To),
            ("age", "__x__", Part::To),
        ] {
            rig.answer_sheet(Answer::No);
            rig.changes(tab, Doing::Rename, field);
            rig.many().set_to(to.into());
            let fault = rig.many().plan.fault.as_ref().map(|(part, _)| *part);
            assert_eq!(fault, Some(part), "{field} to {to}");
            rig.presses();
        }
        assert_eq!(rig.sent(), 0);
    }

    #[test]
    fn of_too_many_documents_is_refused_before_anything_is_read() {
        covers!("JOB-261");
        let mut rig = Rig::with_users(2);
        let tab = rig.open("users");
        rig.forget();
        let spots = (0..501).map(|at| rig.root().at(format!("users/u{at:04}")));
        let wish = Wish {
            doing: Doing::Remove,
            among: Among::Loaded,
            field: "n".into(),
            spots: spots.collect(),
            left_out: 0,
        };
        rig.write(WriteDeed::ChangeMany(tab, wish));
        assert!(rig.sheet().is_none());
        assert_eq!(rig.sent(), 0);
        let news = rig.news();
        assert!(news[0].text.contains("500") && news[0].text.contains("501"));
    }

    /// Sixty users, of whom the last page holds one that cannot be read; the first page is loaded.
    fn with_unread_to_come() -> (Rig, TabId) {
        let mut rig = Rig::with_users(60);
        rig.put("users/u0055", json!({"n": {"laterValue": 1}}));
        let tab = rig.open("users");
        assert_eq!(rig.collection(tab).unread(), 0);
        (rig, tab)
    }

    /// The same change, of the rows that are selected.
    fn of_selected(rig: &Rig, tab: TabId) -> WriteDeed {
        let WriteDeed::ChangeMany(_, wish) = rig.wish(tab, Doing::Remove, "n") else {
            panic!("another deed");
        };
        let among = rig.front.firestore.collection(tab).unwrap();
        let among = among.among(&wish.spots);
        WriteDeed::ChangeMany(tab, Wish { among, ..wish })
    }

    const REFUSED: &str = "1 document of this result cannot be read here";

    #[test]
    fn of_everything_is_not_changed_while_documents_cannot_be_read_and_of_picked_rows_is() {
        covers!("SEC-061", "JOB-261");
        let (mut rig, tab) = with_unread_to_come();
        rig.read(Reading::MoreInTab(tab));
        assert_eq!(rig.collection(tab).unread(), 1);
        rig.forget();
        rig.changes(tab, Doing::Remove, "n");
        assert!(rig.sheet().is_none(), "all that is loaded");
        assert!(rig.news()[0].text.starts_with(REFUSED));

        rig.collection(tab).select_as(0..59, Some(0), true);
        let deed = of_selected(&rig, tab);
        rig.write(deed);
        assert!(rig.sheet().is_none(), "all that was selected at once");
        assert!(rig.news().last().unwrap().text.starts_with(REFUSED));

        // The same rows as a range that was picked.
        rig.collection(tab).select(0..59, Some(0));
        let deed = of_selected(&rig, tab);
        rig.write(deed);
        assert_eq!(rig.plan().0.len(), 59);
        rig.presses();
        assert_eq!(rig.commits(), 1);
    }

    #[test]
    fn of_everything_is_judged_again_when_it_is_answered() {
        covers!("SEC-061", "JOB-261");
        for selected in [false, true] {
            let (mut rig, tab) = with_unread_to_come();
            if selected {
                rig.collection(tab).select_as(0..50, Some(0), true);
                let deed = of_selected(&rig, tab);
                rig.write(deed);
            } else {
                rig.changes(tab, Doing::Remove, "n");
            }
            assert_eq!(rig.plan().0.len(), 50);
            // The next page brings one that cannot be read.
            rig.read(Reading::MoreInTab(tab));
            rig.presses();
            let problem = rig.many().problem.clone().unwrap();
            assert!(problem.message.starts_with(REFUSED), "{selected}");
            assert_eq!(rig.commits(), 0);
            rig.answer_sheet(Answer::No);
            assert!(rig.sheet().is_none(), "it cannot be left");
        }
        // The rows that were picked are changed all the same.
        let (mut rig, tab) = with_unread_to_come();
        rig.collection(tab).select(0..50, Some(0));
        let deed = of_selected(&rig, tab);
        rig.write(deed);
        rig.read(Reading::MoreInTab(tab));
        rig.presses();
        assert_eq!(rig.commits(), 1);
    }

    #[test]
    fn of_everything_is_judged_by_what_a_refresh_brought_since_it_was_offered() {
        covers!("SEC-061", "JOB-261");
        let unread = json!({"n": {"laterValue": 1}});
        for (all, loaded) in [(true, false), (false, true), (false, false)] {
            let offered = |rig: &mut Rig, tab: TabId| {
                rig.collection(tab).select_as(0..50, Some(0), all);
                if loaded {
                    return rig.wish(tab, Doing::Remove, "n");
                }
                let mut deed = of_selected(rig, tab);
                if let WriteDeed::ChangeMany(_, wish) = &mut deed {
                    // The one that comes moves the last document to the next page.
                    wish.spots.truncate(if all { 50 } else { 49 });
                }
                deed
            };
            // Before the dialog opens.
            let (mut rig, tab) = with_unread_to_come();
            let deed = offered(&mut rig, tab);
            rig.put("users/u0003a", unread.clone());
            rig.read(Reading::Refresh(tab));
            assert_eq!(rig.collection(tab).unread(), 1);
            rig.write(deed);
            if all || loaded {
                assert!(rig.sheet().is_none());
                assert!(rig.news()[0].text.starts_with(REFUSED));
            } else {
                rig.presses();
                assert_eq!(rig.commits(), 1, "picked");
                continue;
            }

            // Or after it, when a refresh before it brought none.
            let (mut rig, tab) = with_unread_to_come();
            let deed = offered(&mut rig, tab);
            rig.read(Reading::Refresh(tab));
            rig.write(deed);
            rig.put("users/u0003a", unread.clone());
            rig.read(Reading::Refresh(tab));
            rig.presses();
            let problem = rig.many().problem.clone().unwrap();
            assert!(problem.message.starts_with(REFUSED), "{loaded}");
            assert_eq!(rig.commits(), 0);
        }
    }

    #[test]
    fn of_everything_stays_refused_when_its_tab_is_closed_or_shows_another_collection() {
        covers!("SEC-061", "JOB-261");
        for closes in [true, false] {
            let (mut rig, tab) = with_unread_to_come();
            rig.changes(tab, Doing::Remove, "n");
            rig.read(Reading::MoreInTab(tab));
            if closes {
                rig.front.workspace.close(tab, String::from("users"));
            } else {
                let other = rig.root().at("teams");
                rig.read(Reading::Open(other));
            }
            rig.settle();
            rig.presses();
            let problem = rig.many().problem.clone().unwrap();
            assert!(problem.message.starts_with(REFUSED), "{closes}");
            assert_eq!(rig.commits(), 0);
        }
    }

    #[test]
    fn of_everything_is_judged_by_a_page_that_arrived_and_was_not_looked_at() {
        covers!("SEC-061", "JOB-261");
        let (mut rig, tab) = with_unread_to_come();
        rig.changes(tab, Doing::Remove, "n");
        let number = rig.sheet().unwrap().number();
        let shown = rig.many().revision;
        rig.ask(Reading::MoreInTab(tab));
        rig.spawner.run_until_stalled();
        assert_eq!(rig.collection(tab).unread(), 0, "nothing looked at it yet");
        let press = WriteDeed::Answer(number, Answer::Change(shown));
        rig.ask(Reading::Write(press));
        rig.settle();
        let problem = rig.many().problem.clone().unwrap();
        assert!(problem.message.starts_with(REFUSED));
        assert_eq!(rig.commits(), 0);
    }

    #[test]
    fn of_everything_is_judged_again_when_the_question_over_it_is_answered() {
        covers!("SEC-061", "SEC-052");
        let (mut rig, tab) = with_unread_to_come();
        rig.set("undo.capture_items", 1);
        rig.settle();
        rig.changes(tab, Doing::Remove, "n");
        rig.presses();
        assert_eq!(rig.question().asks, Asks::Count(50));
        rig.read(Reading::MoreInTab(tab));
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.commits(), 0);
        let many = rig.many();
        assert!(many.problem.as_ref().unwrap().message.starts_with(REFUSED));
        assert!(!many.is_sending());
    }

    #[test]
    fn of_everything_is_not_read_whole_while_documents_cannot_be_read() {
        covers!("SEC-061");
        let (mut rig, tab) = Rig::with_people();
        rig.put("users/eva", json!({"name": {"laterValue": 1}}));
        projected(&mut rig, tab);
        rig.collection(tab).select(0..2, Some(0));
        let deed = of_selected(&rig, tab);
        rig.write(deed);
        rig.answer_sheet(Answer::ReadWhole);
        assert_eq!(rig.sent(), 2, "picked");
        rig.answer_sheet(Answer::No);

        rig.put("users/eva", json!({}));
        rig.read(Reading::Run(tab));
        rig.changes(tab, Doing::Remove, "age");
        rig.put("users/eva", json!({"name": {"laterValue": 1}}));
        rig.read(Reading::Run(tab));
        rig.forget();
        rig.answer_sheet(Answer::ReadWhole);
        assert_eq!(rig.sent(), 0);
        assert!(rig.many().problem.is_some());
    }

    #[test]
    fn of_a_document_that_is_gone_by_now_keeps_all_from_being_changed() {
        covers!("JOB-261");
        let (mut rig, tab) = Rig::with_people();
        projected(&mut rig, tab);
        rig.changes(tab, Doing::Remove, "age");
        rig.network
            .documents
            .lock()
            .unwrap()
            .remove("(default)", "users/bob");
        rig.answer_sheet(Answer::ReadWhole);
        assert_eq!(rig.many().plan.blocked, [(Block::Gone, vec![1])]);
        rig.presses();
        assert_eq!(rig.commits(), 0);
    }

    #[test]
    fn is_not_changed_beside_an_edit_that_is_not_saved() {
        covers!("UX-365");
        let (mut rig, tab) = Rig::with_people();
        let spot = rig.root().at("users/ada");
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "name", text("Augusta"));
        rig.changes(tab, Doing::Remove, "age");
        assert!(rig.sheet().is_none());
        assert_eq!(rig.news()[0].status, Status::Warning);
        assert_eq!(rig.commits(), 0);
    }

    /// The people with only their names, and the tab.
    fn projected(rig: &mut Rig, tab: TabId) {
        rig.change(tab, |form| {
            let id = form.add_field();
            form.set_text(id, "name");
        });
        rig.read(Reading::Run(tab));
        rig.forget();
        assert!(rig.front.firestore.collection(tab).unwrap().is_partial());
    }

    #[test]
    fn of_documents_known_in_part_is_judged_once_they_were_read_whole() {
        covers!("JOB-261");
        let (mut rig, tab) = Rig::with_people();
        projected(&mut rig, tab);
        rig.changes(tab, Doing::Remove, "age");
        assert_eq!(rig.many().to_read(), 3);
        // A field that was not asked for is not taken to be missing.
        assert_eq!(rig.plan(), (Vec::new(), Vec::new()));
        let why = rig.many().why_not().unwrap();
        assert!(why.contains("Read the documents whole"), "{why}");
        rig.presses();
        assert_eq!(rig.sent(), 0, "nothing is read that was not agreed to");
        rig.answer_sheet(Answer::ReadWhole);
        assert_eq!(rig.sent(), 3);
        let (changed, skipped) = rig.plan();
        assert_eq!(changed, ["users/ada", "users/eva"]);
        assert_eq!(skipped[0].0, Skip::Lacks);
        rig.presses();
        assert_eq!(rig.commits(), 1);
        assert!(rig.held("users/ada").unwrap().get("age").is_none());
        // Another version than the one in the table is not taken in its place.
        rig.changes(tab, Doing::Remove, "name");
        rig.other_writes("users/bob", json!({"name": {"stringValue": "Rob"}}));
        rig.answer_sheet(Answer::ReadWhole);
        assert_eq!(rig.many().plan.blocked, [(Block::Changed, vec![1])]);
        rig.presses();
        assert_eq!(rig.commits(), 1);
    }

    #[test]
    fn is_not_read_whole_through_a_connection_that_is_not_the_one_shown() {
        covers!("JOB-261");
        let (mut rig, tab) = Rig::with_people();
        projected(&mut rig, tab);
        rig.changes(tab, Doing::Remove, "age");
        rig.change_connection(Some("There"), None);
        rig.forget();
        rig.answer_sheet(Answer::ReadWhole);
        assert_eq!(rig.sent(), 0);
        assert!(rig.many().problem.is_some());

        // Once the view knows of a change between two groups of reads, no further one is sent.
        let mut rig = Rig::with_users(20);
        let tab = rig.open("users");
        projected(&mut rig, tab);
        rig.changes(tab, Doing::Remove, "n");
        rig.forget();
        let number = rig.sheet().unwrap().number();
        rig.ask(Reading::Write(WriteDeed::Answer(number, Answer::ReadWhole)));
        rig.change_connection(Some("There"), None);
        let sent = rig.sent();
        assert!(sent <= READ_AGAIN_AT_A_TIME.saturating_mul(2), "{sent}");
        assert!(!rig.many().is_reading());
        assert!(rig.many().problem.is_some());
    }

    #[test]
    fn without_an_answer_is_looked_up_only_through_the_connection_shown() {
        covers!("JOB-140", "JOB-260");
        let (mut rig, tab) = Rig::with_people();
        rig.changes(tab, Doing::Remove, "age");
        *rig.network.lost.lock().unwrap() = Some(true);
        rig.presses();
        for _ in 0..20 {
            rig.clock.advance(std::time::Duration::from_secs(30));
            rig.settle();
        }
        rig.mood(Mood::Answers);
        rig.change_connection(Some("There"), None);
        rig.forget();
        let mut offered = || {
            let news = rig.news();
            let Some(Next::LookUp(number)) = news.last().unwrap().offer.clone() else {
                panic!("it cannot be looked up");
            };
            rig.write(WriteDeed::LookUp(number));
            rig.sent()
        };
        assert_eq!(offered(), 0, "it goes where it was not shown to go");
        assert_eq!(
            offered(),
            1,
            "it was said, and is looked up when asked again"
        );
        assert_eq!(rig.news().last().unwrap().status, Status::Success);
    }

    #[test]
    fn that_could_not_be_read_whole_says_so_and_can_be_tried_again() {
        covers!("JOB-261");
        let (mut rig, tab) = Rig::with_people();
        projected(&mut rig, tab);
        rig.changes(tab, Doing::Remove, "age");
        rig.mood(Mood::Refuses);
        rig.answer_sheet(Answer::ReadWhole);
        assert!(rig.many().problem.is_some());
        assert_eq!(rig.many().to_read(), 3);
        assert!(!rig.many().is_reading());
        rig.mood(Mood::Answers);
        rig.answer_sheet(Answer::ReadWhole);
        assert!(rig.many().problem.is_none());
        assert_eq!(rig.many().to_read(), 0);
    }

    #[test]
    fn that_was_refused_keeps_what_was_typed() {
        covers!("JOB-261");
        let (mut rig, tab) = Rig::with_people();
        rig.changes(tab, Doing::Rename, "age");
        rig.many().set_to("years".into());
        rig.mood(Mood::Refuses);
        rig.presses();
        let many = rig.many();
        let problem = many.problem.as_ref().unwrap();
        assert_eq!(problem.message, "Nothing was changed.");
        assert_eq!((many.field(), many.to()), ("age", "years"));
        rig.mood(Mood::Answers);
        rig.presses();
        assert!(rig.sheet().is_none());
        assert!(rig.held("users/ada").unwrap().get("years").is_some());
    }

    #[test]
    fn that_cannot_be_undone_is_asked_about_unless_that_was_shown() {
        covers!("FS-161", "SEC-052");
        let (mut rig, tab) = Rig::with_people();
        rig.set("undo.capture_items", 1);
        rig.settle();
        rig.changes(tab, Doing::Remove, "age");
        assert!(rig.many().lasts.is_none());
        rig.presses();
        let question = rig.question();
        assert_eq!(question.what, What::Field(Doing::Remove));
        assert_eq!(question.asks, Asks::Count(2));
        let lines = question.lines.join(" ");
        assert!(lines.contains("cannot be undone"), "{lines}");
        assert!(lines.contains("age"), "{lines}");
        assert_eq!(rig.commits(), 0);
        // Going back leads to what was typed.
        rig.answer_sheet(Answer::No);
        assert!(rig.many().why_not().is_none());
        rig.answer_sheet(Answer::No);
        rig.set("undo.capture", false);
        rig.settle();
        rig.changes(tab, Doing::Remove, "age");
        assert!(rig.many().lasts.is_some());
        rig.presses();
        assert!(rig.sheet().is_none(), "it is asked again");
        assert!(rig.held("users/ada").unwrap().get("age").is_none());
    }

    #[test]
    fn without_an_answer_is_looked_up_and_never_sent_again() {
        covers!("JOB-260");
        let beside = json!({"name": {"stringValue": "Eve"}, "years": {"integerValue": "41"}});
        let over = json!({"name": {"stringValue": "Eva"}, "years": {"integerValue": "42"}});
        // Whether it was made, and what others write before it is looked up: a field beside the
        // changed one says nothing of the change, another value of the changed one does.
        for (applied, other, status) in [
            (true, None, Status::Success),
            (false, None, Status::Info),
            (true, Some(beside), Status::Success),
            (true, Some(over), Status::Warning),
        ] {
            let (mut rig, tab) = Rig::with_people();
            rig.changes(tab, Doing::Rename, "age");
            rig.many().set_to("years".into());
            *rig.network.lost.lock().unwrap() = Some(applied);
            rig.presses();
            for _ in 0..20 {
                rig.clock.advance(std::time::Duration::from_secs(30));
                rig.settle();
            }
            rig.mood(Mood::Answers);
            assert!(rig.sheet().is_none());
            if let Some(fields) = other {
                rig.other_writes("users/eva", fields);
            }
            let news = rig.news();
            let Some(Next::LookUp(number)) = news.last().unwrap().offer.clone() else {
                panic!("it cannot be looked up");
            };
            let commits = rig.commits();
            rig.write(WriteDeed::LookUp(number));
            assert_eq!(rig.commits(), commits, "looking sends nothing");
            let news = rig.news();
            let news = news.last().unwrap();
            assert_eq!(news.status, status, "{}", news.text);
            let undo = matches!(news.offer, Some(Next::Undo(_)));
            assert_eq!(undo, status == Status::Success);
        }
    }

    #[test]
    fn prints_no_name_and_no_value() {
        covers!("SEC-091");
        let (rig, tab) = Rig::with_people();
        let deed = rig.wish(tab, Doing::Remove, SECRET);
        let printed = format!("{deed:?}");
        assert!(
            !printed.contains(SECRET) && !printed.contains("ada"),
            "{printed}"
        );
    }
}
