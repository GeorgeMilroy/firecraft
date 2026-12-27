//! What is known about a document besides its fields, as columns.

#[cfg(test)]
mod metadata_columns {
    use std::time::Duration;

    use firecraft_model::firestore::{Edition, Value};
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::super::Reading;
    use super::super::super::query::Mode;
    use super::super::super::rows::{meta_of, metadata};
    use super::super::Rig;
    use crate::app::front::firestore::columns::Arrange;
    use crate::app::workspace::model::TabId;
    use crate::data_views::layout::ColumnKey;
    use crate::data_views::rows::CellValue;

    fn key(name: &str) -> ColumnKey {
        ColumnKey::Metadata(name.to_owned())
    }

    /// What each loaded row holds in the metadata column `name`; none where it is not known.
    fn held(rig: &Rig, tab: TabId, name: &str) -> Vec<Option<Value>> {
        let collection = rig.front.firestore.collection(tab).unwrap();
        let rows = collection.rows();
        let all = (0..rows.len()).map(|at| match meta_of(rows.get(at).unwrap(), name) {
            CellValue::Value(value) => Some(value.unwrap().clone()),
            _ => None,
        });
        all.collect()
    }

    #[test]
    fn are_offered_hidden_and_are_not_counted_as_hidden() {
        covers!("FS-203");
        let mut rig = Rig::with_users(2);
        let tab = rig.open("users");
        let laid = rig.front.firestore.laid(tab).unwrap();
        let labels: Vec<_> = laid
            .all_columns()
            .into_iter()
            .filter(|it| matches!(it.key, ColumnKey::Metadata(_)))
            .map(|it| laid.label(it))
            .collect();
        assert_eq!(
            labels,
            [
                "Created",
                "Last changed",
                "Full path",
                "Read",
                "Size in bytes (estimate)"
            ]
        );
        for column in metadata() {
            assert!(laid.is_hidden(&key(&column.key)), "{}", column.key);
        }
        assert_eq!(laid.hidden_columns(), 0);
        rig.read(Reading::Arrange(
            tab,
            None,
            Arrange::Hide(key("size"), false),
        ));
        let laid = rig.front.firestore.laid(tab).unwrap();
        assert!(laid.is_shown(&key("size")) && !laid.is_shown(&key("path")));
        // It stays shown when the rows are read again.
        rig.read(Reading::Refresh(tab));
        assert!(
            rig.front
                .firestore
                .laid(tab)
                .unwrap()
                .is_shown(&key("size"))
        );
    }

    #[test]
    fn know_the_time_of_a_page_only_when_a_query_read_it() {
        covers!("FS-203", "FS-011");
        let mut rig = Rig::with_users(130);
        let tab = rig.open("users");
        rig.read(Reading::MoreInTab(tab));
        let times = held(&rig, tab, "read_time");
        assert!(times.len() > 50);
        assert!(
            times
                .iter()
                .all(|it| matches!(it, Some(Value::Timestamp(_))))
        );
        assert_eq!(
            held(&rig, tab, "path").first(),
            Some(&Some(Value::String(String::from("users/u0000"))))
        );
        rig.read(Reading::ShowMissing(tab, true));
        let times = held(&rig, tab, "read_time");
        assert!(!times.is_empty() && times.iter().all(Option::is_none));
        assert!(held(&rig, tab, "size").iter().all(Option::is_some));
    }

    #[test]
    fn have_no_size_where_only_some_fields_were_read() {
        covers!("FS-203");
        let mut rig = Rig::with_users(3);
        let tab = rig.open("users");
        assert!(held(&rig, tab, "size").iter().all(Option::is_some));
        let collection = rig.front.firestore.collection_mut(tab).unwrap();
        collection.builder.set_mode(Mode::Json, Edition::Standard);
        let query = json!({"firecraft": "query", "formatVersion": 1, "parent": "",
            "structuredQuery": {"from": [{"collectionId": "users"}],
                "select": {"fields": [{"fieldPath": "n"}]}}});
        collection.builder.set_text(&query.to_string());
        rig.read(Reading::Run(tab));
        let sizes = held(&rig, tab, "size");
        assert_eq!(sizes, [None, None, None]);
        assert!(held(&rig, tab, "update_time").iter().all(Option::is_some));
    }

    #[test]
    fn order_the_rows_once_the_time_of_their_page_is_known() {
        covers!("UX-202", "FS-203");
        for descending in [true, false] {
            let mut rig = Rig::with_users(130);
            let tab = rig.open("users");
            let first = rig.ids(tab).len();
            let collection = rig.front.firestore.collection_mut(tab).unwrap();
            collection.sort_loaded(Some(("/read_time", descending)));
            let later = String::from("2026-12-19T00:01:00Z");
            rig.network.documents.lock().unwrap().queried_at = Some(later);
            // The clock is a year behind the times of the answers. The next page is read at the
            // time of the first one until that is too old.
            rig.clock.advance(Duration::from_hours(366 * 24));
            rig.read(Reading::MoreInTab(tab));
            let ids = rig.ids(tab);
            assert!(ids.len() > first && first > 0);
            let expected = format!("u{:04}", if descending { first } else { 0 });
            assert_eq!(ids.first(), Some(&expected), "{descending}");
        }
    }
}
