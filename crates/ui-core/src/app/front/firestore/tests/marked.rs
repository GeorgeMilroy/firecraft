//! What a change leaves of a document that is shown: its row stays, and says what became of it.

#[cfg(test)]
mod a_marked_row {
    use std::collections::BTreeSet;

    use firecraft_model::firestore::Edition;
    use firecraft_model::firestore::Value;
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::super::Reading;
    use super::super::super::query::Mode;
    use super::super::super::query::local::LocalFilter;
    use super::super::{Action, Found, Rig};
    use crate::app::front::firestore::many::Among;
    use crate::app::front::firestore::writing::{Answer, WriteDeed};
    use crate::app::workspace::model::TabId;
    use crate::data_views::editors::Draft;
    use crate::data_views::rows::{Mark, Marks};
    use crate::data_views::tree_nodes::NodePath;
    use crate::dates::SystemTime;

    /// The documents of `users` whose `n` is above `above`, in their order.
    fn above(rig: &mut Rig, above: i32) -> TabId {
        let tab = rig.open("users");
        let collection = rig.front.firestore.collection_mut(tab).unwrap();
        collection.builder.set_mode(Mode::Json, Edition::Standard);
        let query = json!({"firecraft": "query", "formatVersion": 1, "parent": "",
            "structuredQuery": {"from": [{"collectionId": "users"}],
                "where": {"fieldFilter": {"field": {"fieldPath": "n"},
                    "op": "GREATER_THAN", "value": {"integerValue": above.to_string()}}}}});
        collection.builder.set_text(&query.to_string());
        rig.read(Reading::Run(tab));
        tab
    }

    /// Changes `n` of the document at `path` in the tab that shows it.
    fn changes(rig: &mut Rig, tab: TabId, path: &str, n: &str) {
        let spot = rig.root().at(path);
        let edit = rig.edit(tab, &spot);
        rig.types(edit, "n", Draft::Integer(n.to_owned()));
        rig.send(edit);
    }

    fn marks(rig: &Rig, tab: TabId) -> Vec<Option<Mark>> {
        let rows = rig.front.firestore.collection(tab).unwrap().rows();
        rows.iter().map(|row| row.mark).collect()
    }

    fn three(rig: &mut Rig) {
        for (id, n) in [("a", "5"), ("b", "6"), ("c", "7")] {
            rig.put(
                &format!("users/{id}"),
                json!({"n": {"integerValue": n}, "m": {"mapValue": {"fields": {}}}}),
            );
        }
    }

    #[test]
    fn says_that_its_query_would_not_find_it_any_more() {
        covers!("FS-205", "FS-012");
        let mut rig = Rig::new();
        three(&mut rig);
        let tab = above(&mut rig, 5);
        assert_eq!(rig.ids(tab), ["b", "c"]);
        rig.forget();
        changes(&mut rig, tab, "users/b", "1");
        assert_eq!(rig.sent(), 1, "the change alone");
        assert_eq!(rig.ids(tab), ["b", "c"], "it stays in its place");
        assert_eq!(marks(&rig, tab), [Some(Mark::Unmatched), None]);
        let collection = rig.front.firestore.collection(tab).unwrap();
        let one = Marks {
            deleted: 0,
            unmatched: 1,
        };
        assert_eq!(collection.marks(), one);
        assert_eq!(one.said(), ["1 no longer matches the query"]);
        // It is a document that can be changed, and matches again.
        changes(&mut rig, tab, "users/b", "9");
        assert_eq!(marks(&rig, tab), [None, None]);
        changes(&mut rig, tab, "users/b", "2");
        rig.read(Reading::Refresh(tab));
        assert_eq!(rig.ids(tab), ["c"]);
    }

    #[test]
    fn of_a_whole_collection_is_never_said_not_to_match() {
        covers!("FS-205");
        let mut rig = Rig::new();
        three(&mut rig);
        let tab = rig.open("users");
        changes(&mut rig, tab, "users/b", "1");
        assert_eq!(marks(&rig, tab), [None; 3]);
        rig.read(Reading::ShowMissing(tab, true));
        changes(&mut rig, tab, "users/b", "2");
        assert_eq!(marks(&rig, tab), [None; 3]);
    }

    #[test]
    fn that_was_deleted_is_counted_neither_as_loaded_nor_as_one_that_a_filter_lets_through() {
        covers!("FS-205", "FS-053");
        let mut rig = Rig::new();
        three(&mut rig);
        let tab = rig.open("users");
        let connection = rig.connection.clone();
        rig.knows_other(&connection);
        let result = rig.run_on(tab, &["(default)", "other"]);
        rig.act(Action::ShowTab(tab));
        let display = |rig: &Rig| {
            let (settings, system) = rig.front.display();
            (settings, SystemTime::new(system.port()))
        };
        let finds = |rig: &mut Rig, text: &str| {
            let (one, other) = (display(rig), display(rig));
            let state = &mut rig.front.firestore;
            let how = |filter: &mut LocalFilter| filter.set_text(text);
            let collection = state.collection_mut(tab).unwrap();
            collection.change_filter(how, one, Edition::Standard);
            let several = state.several_mut(result).unwrap();
            several.change_filter(how, other, Edition::Standard);
            let of_one = state.collection(tab).unwrap().filtered().unwrap();
            [of_one, state.several(result).unwrap().filtered().unwrap()]
        };
        assert_eq!(finds(&mut rig, "b"), ["1 of 3 loaded rows"; 2]);
        // What is deleted while the filter stands, and what a new one finds after that.
        let gone = vec![rig.root().at("users/b")];
        rig.write(WriteDeed::Delete(tab, gone, Among::Picked, 0, None));
        rig.answer_sheet(Answer::Yes);
        let state = &rig.front.firestore;
        let none = Some("0 of 2 loaded rows".to_owned());
        assert_eq!(state.collection(tab).unwrap().filtered(), none);
        rig.act(Action::ShowTab(result));
        assert_eq!(rig.result().filtered(), none);
        assert_eq!(finds(&mut rig, "a"), ["1 of 2 loaded rows"; 2]);
        assert_eq!(finds(&mut rig, "b"), ["0 of 2 loaded rows"; 2]);
    }

    #[test]
    fn that_was_deleted_is_a_path_without_a_document_to_what_acts() {
        covers!("FS-205", "SEC-052", "FS-012");
        let mut rig = Rig::new();
        three(&mut rig);
        let tab = above(&mut rig, 5);
        let spot = rig.root().at("users/b");
        let collection = rig.front.firestore.collection_mut(tab).unwrap();
        collection.select([0, 1], Some(0));
        collection.looks.open.insert(NodePath::row(0));
        rig.write(WriteDeed::Delete(
            tab,
            vec![spot.clone()],
            Among::Picked,
            0,
            None,
        ));
        rig.answer_sheet(Answer::Yes);
        assert_eq!(rig.ids(tab), ["b", "c"]);
        assert_eq!(marks(&rig, tab), [Some(Mark::Deleted), None]);
        let collection = rig.front.firestore.collection(tab).unwrap();
        // It shows what it was.
        let row = collection.rows().get(0).unwrap();
        assert_eq!(row.fields.get("n"), Some(&Value::Integer(6)));
        assert!(collection.missing().contains(&0));
        assert_eq!(**collection.selected(), BTreeSet::from([1]));
        assert!(collection.current().is_none() && collection.looks.open.is_empty());
        assert!(collection.count().starts_with("1 document"));
        assert_eq!(collection.documents_shown(), 1);
        let known = |rig: &Rig| rig.front.firestore.known_in(tab, None, &spot);
        assert!(matches!(known(&rig), Some(Found::Missing { .. })));
        // Undone, it is the document again.
        rig.undo_last();
        assert_eq!(marks(&rig, tab), [None, None]);
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert!(collection.missing().is_empty());
        assert!(matches!(known(&rig), Some(Found::Document(_))));
        // Read again, it is gone.
        rig.write(WriteDeed::Delete(tab, vec![spot], Among::Picked, 0, None));
        rig.answer_sheet(Answer::Yes);
        rig.read(Reading::Refresh(tab));
        assert_eq!(rig.ids(tab), ["c"]);
    }
}
