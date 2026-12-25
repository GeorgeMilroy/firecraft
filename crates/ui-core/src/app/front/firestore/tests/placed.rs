//! What is done with a place that the navigator names, which no tab need show.

#[cfg(test)]
mod a_named_place {
    use std::time::Duration;

    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::kept::left_and_come_back_to::runs;
    use super::super::{Action, Mood, Reading, Rig};
    use crate::app::front::firestore::halted::Halted;
    use crate::app::front::firestore::query::form::Operator;
    use crate::app::front::firestore::spot::Spot;
    use crate::app::front::firestore::words::Sought;
    use crate::app::front::firestore::writing::{Answer, Making, New, WriteDeed};
    use crate::app::workspace::model::TabId;
    use crate::data_views::editors::Draft;
    use firecraft_model::firestore::Timestamp;
    use firecraft_model::firestore::query::FieldOperator;
    use firecraft_model::{Category, Error, error_code};

    fn front(rig: &Rig) -> TabId {
        rig.front.firestore_tab().unwrap().0
    }

    /// Types in the dialog of something new.
    fn into(rig: &mut Rig, how: impl FnOnce(&mut Making)) {
        let number = rig.sheet().unwrap().number();
        how(rig.front.firestore.writing.making_mut(number).unwrap());
    }

    fn is_wrong(rig: &mut Rig) -> [bool; 2] {
        let number = rig.sheet().unwrap().number();
        let making = rig.front.firestore.writing.making_mut(number).unwrap();
        [
            making.wrong_collection.is_some(),
            making.wrong_id.is_some() || making.problem.is_some(),
        ]
    }

    fn listed(rig: &Rig, spot: &Spot) -> Vec<String> {
        let listed = rig.front.firestore.listed(spot).unwrap();
        let entries = listed.entries().iter();
        entries.map(|it| it.spot.id().to_owned()).collect()
    }

    fn counted(rig: &Rig, spot: &Spot) -> Option<String> {
        let shown = rig.front.firestore.count_of(spot)?.shown()?;
        Some(shown.results.first()?.1.clone())
    }

    #[test]
    fn is_counted_only_when_it_is_asked_and_is_no_run() {
        covers!("FS-010", "FS-055");
        let mut rig = Rig::with_orders();
        let root = rig.root();
        rig.read(Reading::List(root.clone(), None));
        rig.forget();
        let orders = root.at("orders");
        assert!(rig.front.firestore.count_of(&orders).is_none());
        rig.read(Reading::Count(orders.clone()));
        assert_eq!(rig.sent(), 1);
        assert_eq!(counted(&rig, &orders).unwrap(), "20");
        let of = rig.front.firestore.count_of(&orders).unwrap();
        assert!(of.shown().unwrap().read_time.is_some(), "with its time");
        assert_eq!(rig.front.firestore.take_counted().len(), 1);
        assert!(rig.front.firestore.take_counted().is_empty(), "said once");
        assert_eq!(runs(&rig), 0);

        // One that is stopped brings nothing, and one that failed is said and shows no number.
        rig.ask(Reading::Count(orders.clone()));
        rig.read(Reading::StopCounting(orders.clone()));
        assert!(rig.front.firestore.count_of(&orders).is_none());
        rig.mood(Mood::Refuses);
        rig.read(Reading::Count(orders.clone()));
        let said = rig.front.firestore.take_counted();
        assert!(said.len() == 1 && said[0].1.halted().is_some());
        assert!(rig.front.firestore.count_of(&orders).is_none());

        // What a connection counted is not said of the project that it leads to now.
        rig.mood(Mood::Answers);
        rig.read(Reading::Count(orders.clone()));
        rig.replaces(|it| it["projectId"] = json!("other-project"));
        rig.settle();
        assert!(rig.front.firestore.count_of(&orders).is_none());
    }

    #[test]
    fn what_a_tab_shows_is_counted_whole_and_as_it_was_run() {
        covers!("FS-010", "FS-055");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        let totals = |rig: &mut Rig| {
            let shown = rig.collection(tab).totals().shown().unwrap();
            shown.results[0].1.clone()
        };
        rig.read(Reading::CountShown(tab));
        assert_eq!(totals(&mut rig), "20");
        rig.only(
            tab,
            "status",
            Operator::Compares(FieldOperator::Equal),
            Draft::String(String::from("paid")),
        );
        rig.read(Reading::CountShown(tab));
        assert_eq!(totals(&mut rig), "20", "what is written was not run");
        rig.read(Reading::Run(tab));
        assert_eq!(runs(&rig), 1);
        rig.read(Reading::CountShown(tab));
        assert_eq!((totals(&mut rig).as_str(), runs(&rig)), ("10", 1));
    }

    #[test]
    fn what_a_tab_shows_is_counted_at_the_time_of_its_first_page_while_that_is_young() {
        covers!("FS-010", "FS-011");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        let counted_at = |rig: &mut Rig, reading| {
            rig.read(reading);
            rig.network.counted_at.lock().unwrap().pop().unwrap()
        };
        let read = rig.collection(tab).read_times().unwrap().0.to_owned();
        let of_rows = Some(read.clone());
        assert_eq!(counted_at(&mut rig, Reading::CountShown(tab)), of_rows);
        assert_eq!(counted_at(&mut rig, Reading::CalculateAgain(tab)), of_rows);
        // A collection that is only named stands beside no rows.
        let orders = rig.root().at("orders");
        assert_eq!(counted_at(&mut rig, Reading::Count(orders)), None);

        // Once other documents are shown, the count that stays is not of them.
        rig.only(
            tab,
            "status",
            Operator::Compares(FieldOperator::Equal),
            Draft::String(String::from("paid")),
        );
        rig.read(Reading::Run(tab));
        assert_eq!(counted_at(&mut rig, Reading::CalculateAgain(tab)), None);
        assert_eq!(counted_at(&mut rig, Reading::CountShown(tab)), of_rows);

        // The rows have become old: the count is taken now, and says so with its own time.
        let read = Timestamp::parse_rfc3339(&read).unwrap().micros() / 1_000;
        let now = rig.front.now().millis_since_epoch();
        let old = u64::try_from(read - now).unwrap() + 55 * 60 * 1_000;
        rig.clock.advance(Duration::from_millis(old));
        assert_eq!(counted_at(&mut rig, Reading::CountShown(tab)), None);
        rig.read(Reading::Refresh(tab));
        assert!(rig.collection(tab).totals().shown().is_some());
    }

    #[test]
    fn begins_a_collection_whose_name_and_document_are_checked_first() {
        covers!("FS-080", "UX-365");
        let mut rig = Rig::with_orders();
        let root = rig.root();
        rig.read(Reading::List(root.clone(), None));
        let tab = rig.open("orders");
        rig.forget();
        let new = |at: &Spot| WriteDeed::CreateNew(tab, New::Collection(at.clone()));
        rig.write(new(&root));
        for (name, id, wrong) in [
            ("", "one", [true, false]),
            ("a/b", "one", [true, false]),
            ("__x__", "one", [true, false]),
            ("fine", "", [false, true]),
            ("..", "a/b", [true, true]),
        ] {
            into(&mut rig, |making| {
                making.set_collection(name.to_owned());
                making.set_id(id.to_owned());
                assert!(making.holds_typed());
            });
            rig.answer_sheet(Answer::Yes);
            assert_eq!(is_wrong(&mut rig), wrong, "{name:?} {id:?}");
        }
        assert_eq!(rig.sent(), 0);
        into(&mut rig, |making| {
            making.set_collection(String::from("notes"));
            making.set_id(String::from("one"));
        });
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert_eq!(rig.held("notes/one"), Some(json!({})));
        assert!(rig.held("orders/one").is_none());
        // It is in the list of its place, without that being read again.
        assert_eq!(listed(&rig, &root), ["notes", "orders"]);

        let order = root.at("orders/o01");
        rig.write(new(&order));
        into(&mut rig, |making| {
            making.set_collection(String::from("lines"));
            making.set_id(String::from("one"));
        });
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert!(rig.held("orders/o01/lines/one").is_some());
        assert_eq!(listed(&rig, &root), ["notes", "orders"]);
    }

    #[test]
    fn has_a_document_created_at_the_path_of_one_that_is_not_there() {
        covers!("FS-080");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        let there = rig.root().at("lost/one");
        rig.write(WriteDeed::CreateNew(tab, New::Document(there)));
        into(&mut rig, |making| assert_eq!(making.id, "one"));
        rig.answer_sheet(Answer::Yes);
        rig.agree();
        assert_eq!(rig.held("lost/one"), Some(json!({})));
    }

    #[test]
    fn has_nothing_created_in_another_project_than_the_dialog_names() {
        covers!("LOC-041");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        let root = rig.root();
        rig.write(WriteDeed::CreateNew(tab, New::Collection(root)));
        into(&mut rig, |making| {
            making.set_collection(String::from("notes"));
            making.set_id(String::from("one"));
        });
        rig.replaces(|it| it["projectId"] = json!("other-project"));
        rig.settle();
        rig.forget();
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.sent(), 0);
        assert!(rig.held("notes/one").is_none());
        into(&mut rig, |making| {
            assert!(making.problem.is_some());
            assert_eq!(making.collection.as_deref(), Some("notes"), "it stays");
        });
    }

    #[test]
    fn is_where_a_query_starts_that_reads_nothing_yet() {
        covers!("LOC-041", "UX-023");
        let mut rig = Rig::with_orders();
        let tab = rig.open("orders");
        rig.change(tab, |form| form.add_order());
        rig.forget();
        let order = rig.root().at("orders/o05");
        rig.read(Reading::StartAfterNamed(order));
        let there = front(&rig);
        assert!(there != tab && rig.sent() == 0);
        rig.read(Reading::Run(there));
        assert_eq!(rig.ids(there)[0], "o06");
        assert_eq!(rig.ids(there).len(), 14);
        // A collection has nothing to start after.
        let orders = rig.root().at("orders");
        rig.read(Reading::StartAfterNamed(orders));
        assert_eq!(front(&rig), there);
        rig.act(Action::ShowTab(tab));
        let kept = rig.collection(tab).builder.form().orders.len();
        assert_eq!(kept, 1, "the query of the other tab is as it was");
    }

    #[test]
    fn a_descending_order_on_the_id_that_the_emulator_refuses_is_explained() {
        covers!("FS-305");
        let error = Error::new(
            Category::Unsupported,
            error_code!("google.precondition_not_met"),
        );
        let mut halted = Halted::refused_query(&error, "orders", Sought::Documents);
        assert!(halted.on_emulator().is_none());
        halted.said = Some(String::from("The query requires an index."));
        assert!(halted.on_emulator().is_none());
        halted.said = Some(String::from(
            "Firestore does not support descending key scans",
        ));
        let words = halted.on_emulator().unwrap();
        assert!(words.contains("order on a field"), "{words}");
    }
}
