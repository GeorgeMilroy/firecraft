//! Sorting on the server, by a column of the table.

#[cfg(test)]
mod the_order_of_the_server {
    use firecraft_model::firestore::query::Direction;
    use firecraft_model::firestore::{Edition, FieldPath};
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::super::Reading;
    use super::super::super::query::Mode;
    use super::super::Rig;
    use crate::app::view::Load;
    use crate::app::workspace::model::TabId;
    use crate::data_views::layout::ColumnKey;
    use crate::data_views::rows::SortKey;

    fn field(name: &str) -> ColumnKey {
        ColumnKey::Field(FieldPath::of(name).unwrap())
    }

    fn by(column: ColumnKey, descending: bool) -> SortKey {
        SortKey { column, descending }
    }

    impl Rig {
        fn orders(&self, tab: TabId) -> Vec<(String, bool)> {
            let collection = self.front.firestore.collection(tab).unwrap();
            let query = collection.builder.checked(Edition::Standard);
            let query = query.query.as_ref().unwrap();
            let orders = query.orders.iter();
            orders
                .map(|it| (it.field.format(), it.direction == Direction::Descending))
                .collect()
        }

        fn type_json(&mut self, tab: TabId, text: &str) {
            let collection = self.front.firestore.collection_mut(tab).unwrap();
            collection.builder.set_mode(Mode::Json, Edition::Standard);
            collection.builder.set_text(text);
        }
    }

    #[test]
    fn the_order_goes_to_the_query_that_is_shown_and_is_run() {
        covers!("FS-055");
        let mut rig = Rig::with_users(130);
        let tab = rig.open("users");
        rig.read(Reading::MoreInTab(tab));
        let collection = rig.front.firestore.collection_mut(tab).unwrap();
        collection.sort_loaded(Some(("n", false)));
        collection.select([0], Some(0));
        rig.forget();
        rig.read(Reading::SortOnServer(tab, vec![by(field("n"), false)]));
        assert_eq!(rig.sent(), 1, "the first page is read again");
        assert_eq!(rig.orders(tab), [("n".to_owned(), false)]);
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert!(collection.builder.open, "the query that ran is in view");
        assert!(!collection.is_changed(Edition::Standard));
        assert!(collection.is_run());
        assert_eq!(collection.sort(), [], "no order of the loaded rows is left");
        assert_eq!(collection.server_sort(), [("n".to_owned(), false)]);
        assert!(collection.selected().is_empty());
        // The one with the least number is the last by its name, which had not been read.
        assert_eq!(rig.ids(tab).first().unwrap(), "u0129");
        rig.read(Reading::SortOnServer(tab, vec![by(ColumnKey::Id, true)]));
        assert_eq!(
            rig.orders(tab),
            [("__name__".to_owned(), true), ("n".to_owned(), false)],
            "the orders there were follow"
        );
        // The same column again takes its order's place.
        rig.read(Reading::SortOnServer(tab, vec![by(field("n"), true)]));
        let first = rig.orders(tab).remove(0);
        assert_eq!((first, rig.orders(tab).len()), (("n".to_owned(), true), 2));
        // Each is a run, which the history notes.
        rig.read(Reading::ShowRuns(tab, true));
        let library = &rig.front.firestore.library;
        let runs = library.runs(&rig.connection, "(default)");
        assert_eq!(runs.and_then(Load::ready).unwrap().runs.len(), 3);
    }

    #[test]
    fn the_whole_order_of_several_columns_goes_to_the_query() {
        covers!("UX-202", "UX-103");
        let mut rig = Rig::with_users(5);
        let tab = rig.open("users");
        rig.read(Reading::SortOnServer(tab, vec![by(field("n"), true)]));
        let collection = rig.front.firestore.collection_mut(tab).unwrap();
        collection.sort_loaded(Some(("n", false)));
        collection.sort_loaded_too("/", Some(true));
        let keys = collection.sort_keys().to_vec();
        assert_eq!(
            collection.sort(),
            [("n".to_owned(), false), ("/".to_owned(), true)]
        );
        assert_eq!(collection.server_sort(), []);
        rig.read(Reading::SortOnServer(tab, keys));
        let orders = [("n".to_owned(), false), ("__name__".to_owned(), true)];
        assert_eq!(rig.orders(tab), orders, "none is there twice");
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert_eq!(collection.sort(), []);
        assert_eq!(collection.server_sort().len(), 2);
        // One that the server cannot order by refuses the whole.
        let times = ColumnKey::Metadata(String::from("times"));
        let keys = [by(field("n"), false), by(times, false)];
        let refused = collection.with_order(&keys, Edition::Standard);
        assert!(refused.unwrap_err().contains("one of these columns"));
    }

    #[test]
    fn columns_are_added_to_the_order_turned_and_taken_out() {
        covers!("UX-202");
        let mut rig = Rig::with_users(0);
        for (id, a, b) in [("x", 1, 1), ("y", 2, 1), ("z", 1, 2)] {
            let number = |of: i32| json!({"integerValue": of.to_string()});
            let fields = json!({"a": number(a), "b": number(b)});
            rig.put(&format!("users/{id}"), fields);
        }
        let tab = rig.open("users");
        let sorted = |rig: &mut Rig, name: &str, down| {
            let collection = rig.front.firestore.collection_mut(tab).unwrap();
            collection.sort_loaded_too(name, down);
            rig.ids(tab)
        };
        assert_eq!(sorted(&mut rig, "a", Some(false)), ["x", "z", "y"]);
        assert_eq!(sorted(&mut rig, "b", Some(true)), ["z", "x", "y"]);
        // In its place among the others.
        assert_eq!(sorted(&mut rig, "a", Some(true)), ["y", "z", "x"]);
        assert_eq!(sorted(&mut rig, "gone", Some(true)), ["y", "z", "x"]);
        assert_eq!(sorted(&mut rig, "a", None), ["z", "x", "y"]);
        assert_eq!(sorted(&mut rig, "b", None), ["x", "y", "z"]);
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert_eq!(collection.sort(), []);
    }

    #[test]
    fn what_is_written_is_kept_and_an_unfinished_query_is_not_run() {
        covers!("FS-050");
        let mut rig = Rig::with_users(3);
        let tab = rig.open("users");
        rig.forget();
        rig.type_json(tab, "{ \"from\": ");
        rig.read(Reading::SortOnServer(tab, vec![by(field("n"), false)]));
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert_eq!(collection.builder.text(), "{ \"from\": ");
        let refused = collection.with_order(&[by(field("n"), false)], Edition::Standard);
        assert!(refused.unwrap_err().contains("Finish it or clear it"));
        assert_eq!(rig.sent(), 0);
        // A condition that was written stays, and is run with the order.
        let collection = rig.front.firestore.collection_mut(tab).unwrap();
        collection.builder.clear();
        let query = {
            let checked = collection.builder.checked(Edition::Standard);
            let mut query = checked.query.clone().unwrap();
            query.limit = Some(2);
            query
        };
        collection.builder.put(&query);
        rig.read(Reading::SortOnServer(tab, vec![by(field("n"), false)]));
        assert_eq!(rig.ids(tab), ["u0002", "u0001"]);
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert_eq!(collection.query().unwrap().limit, Some(2));
    }

    #[test]
    fn the_same_order_asked_for_again_ends_the_one_of_the_loaded_rows() {
        covers!("FS-050");
        let mut rig = Rig::with_users(5);
        let tab = rig.open("users");
        rig.read(Reading::SortOnServer(tab, vec![by(field("n"), true)]));
        let served = rig.ids(tab);
        let collection = rig.front.firestore.collection_mut(tab).unwrap();
        collection.sort_loaded(Some(("n", false)));
        assert_ne!(rig.ids(tab), served);
        rig.read(Reading::SortOnServer(tab, vec![by(field("n"), true)]));
        assert_eq!(rig.ids(tab), served);
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert_eq!(collection.sort(), []);
        assert_eq!(collection.server_sort(), [("n".into(), true)]);
    }

    #[test]
    fn a_query_that_starts_at_values_keeps_its_order() {
        covers!("FS-050");
        let mut rig = Rig::with_users(3);
        let tab = rig.open("users");
        let collection = rig.front.firestore.collection_mut(tab).unwrap();
        let mut query = {
            let checked = collection.builder.checked(Edition::Standard);
            checked.query.clone().unwrap()
        };
        query.orders.push(firecraft_model::firestore::query::Order {
            field: FieldPath::of("n").unwrap(),
            direction: Direction::Ascending,
        });
        query.start_at = Some(firecraft_model::firestore::query::Cursor {
            values: vec![firecraft_model::firestore::query::Operand::Value(
                firecraft_model::firestore::Value::Integer(2),
            )],
            before: true,
        });
        collection.builder.put(&query);
        let why = collection.with_order(&[by(ColumnKey::Id, false)], Edition::Standard);
        assert!(why.unwrap_err().contains("starts or ends"));
        let times = ColumnKey::Metadata("created".into());
        assert!(
            collection
                .with_order(&[by(times, false)], Edition::Standard)
                .is_err()
        );
    }

    #[test]
    fn what_is_asked_of_the_server_prints_no_name() {
        covers!("SEC-091");
        let mut rig = Rig::with_users(2);
        rig.put("users/u0000", json!({"wages": {"integerValue": "1"}}));
        let tab = rig.open("users");
        let reading = Reading::SortOnServer(tab, vec![by(field("wages"), false)]);
        assert!(!format!("{reading:?}").contains("wages"));
    }
}
