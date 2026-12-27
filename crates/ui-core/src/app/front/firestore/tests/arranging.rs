//! The layout of the columns: arranged in one tab, shown in every tab of the pattern, and there
//! again later.

#[cfg(test)]
mod the_layout_of_the_columns {
    use firecraft_engine::commands::data_views::{
        GetLayout, GetLayoutParams, Layout, SaveLayout, SaveLayoutParams,
    };
    use firecraft_engine::commands::view_state::{MAX_VIEW_BYTES, Service};
    use firecraft_model::firestore::FieldPath;
    use firecraft_model::{Category, Error, error_code};
    use firecraft_ports::fakes::FakeKvStore;
    use firecraft_testkit::covers;
    use serde_json::json;

    use std::sync::Arc;

    use super::super::super::Reading;
    use super::super::super::columns::Arrange;
    use super::super::Rig;
    use crate::app::workspace::model::TabId;
    use crate::data_views::layout::ColumnKey;
    use crate::data_views::previews::RecordPreview;

    fn field(name: &str) -> ColumnKey {
        ColumnKey::Field(FieldPath::of(name).unwrap())
    }

    impl Rig {
        fn wide(path: &str) -> Self {
            let rig = Self::new();
            let one = json!({"integerValue": "1"});
            rig.put(path, json!({"a": one, "b": one, "c": one}));
            rig
        }

        pub(in super::super) fn arrange(&mut self, tab: TabId, how: Arrange) {
            self.read(Reading::Arrange(tab, None, how));
        }

        pub(in super::super) fn drawn(&self, tab: TabId) -> String {
            let collection = self.front.firestore.collection(tab).unwrap();
            let names = collection.laid().shown_columns().iter().map(|it| it.name());
            names.collect::<Vec<_>>().join(" ")
        }

        fn kept(&self, pattern: &str) -> Option<Layout> {
            let params = GetLayoutParams {
                service: Service::Firestore,
                pattern: pattern.into(),
            };
            self.call::<GetLayout>(params).layout
        }
    }

    #[test]
    fn columns_are_arranged_without_a_request_and_every_tab_of_the_pattern_follows() {
        covers!("FS-022");
        let mut rig = Rig::wide("users/ada/orders/1");
        rig.put(
            "users/bo/orders/1",
            json!({"b": {"nullValue": null}, "z": {"nullValue": null}}),
        );
        let ada = rig.open("users/ada/orders");
        rig.read(Reading::OpenInNewTab(rig.root().at("users/bo/orders")));
        let bo = rig.front.workspace.focused_tab().unwrap().id();
        rig.forget();
        assert_eq!(
            (rig.drawn(ada), rig.drawn(bo)),
            ("/ a b c".into(), "/ b z".into())
        );
        let collection = rig.front.firestore.collection(ada).unwrap();
        assert!(collection.laid().is_pinned(&ColumnKey::Id));
        rig.arrange(ada, Arrange::Step(field("c"), true));
        assert_eq!(rig.drawn(ada), "/ a c b");
        rig.arrange(ada, Arrange::Pin(field("b"), true));
        assert_eq!(rig.drawn(ada), "/ b a c", "pinned ones are first");
        rig.arrange(ada, Arrange::Hide(field("a"), true));
        assert_eq!(rig.drawn(ada), "/ b c");
        rig.arrange(ada, Arrange::Hide(ColumnKey::Id, true));
        assert_eq!(rig.drawn(ada), "/ b c", "the ID is never hidden");
        // From one group to the other there is no step, and none beyond the end.
        let collection = rig.front.firestore.collection(ada).unwrap();
        assert_eq!(collection.laid().neighbour(&field("c"), true), None);
        assert_eq!(collection.laid().neighbour(&field("c"), false), None);
        assert_eq!(
            collection.laid().neighbour(&field("b"), true),
            Some(ColumnKey::Id)
        );
        assert_eq!(collection.laid().hidden_columns(), 1);
        rig.arrange(ada, Arrange::Place(field("c"), field("b"), false));
        assert_eq!(rig.drawn(ada), "/ c b", "it is pinned where it is dropped");
        assert_eq!(
            rig.drawn(bo),
            "/ b z",
            "what it has of them, and its own last"
        );
        assert_eq!(rig.sent(), 0);
        rig.arrange(bo, Arrange::Reset);
        assert_eq!(rig.drawn(bo), "/ b z");
        assert_eq!(rig.drawn(ada), "/ a b c", "each as its rows bring them");
    }

    #[test]
    fn a_layout_is_there_again_and_a_new_field_comes_last() {
        covers!("FS-022");
        let mut rig = Rig::wide("users/ada");
        let tab = rig.open("users");
        assert_eq!(rig.kept("users"), None, "nobody arranged anything");
        rig.arrange(tab, Arrange::Step(field("c"), true));
        rig.arrange(tab, Arrange::Width(field("c"), Some(99.0)));
        rig.arrange(tab, Arrange::Hide(field("b"), true));
        rig.act(crate::app::front::Action::CloseTab(tab));
        rig.settle();
        let nothing = json!({"nullValue": null});
        rig.put("users/a", json!({"0": nothing, "b": nothing, "c": nothing}));
        let tab = rig.open("users");
        assert_eq!(rig.drawn(tab), "/ a c `0`");
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert_eq!(collection.laid().width_of(&field("c")), Some(99.0));
        assert!(collection.laid().is_hidden(&field("b")));
        assert!(collection.laid().is_arranged());
        // Another page changes nothing of it.
        rig.read(Reading::Refresh(tab));
        assert_eq!(rig.drawn(tab), "/ a c `0`");
    }

    /// What is kept of the columns of the users, with a preview beside it.
    const KEPT: &str = r#"[{"field":"c","placed":true},{"id":true},{"field":"b","hidden":true}]"#;

    fn keep(rig: &Rig) {
        rig.call::<SaveLayout>(SaveLayoutParams {
            service: Service::Firestore,
            pattern: "users".into(),
            layout: Layout {
                columns: KEPT.into(),
                preview: "kept".into(),
            },
        });
    }

    fn fail_reading(rig: &Rig) {
        let error = Error::new(Category::Internal, error_code!("test.read_failed"));
        rig.kv.faults().fail_next(FakeKvStore::SCAN, error);
    }

    /// Has both that a collection opens with fail: its saved views, and its layout.
    fn fail_opening(rig: &Rig) {
        fail_reading(rig);
        fail_reading(rig);
    }

    #[test]
    fn a_change_made_before_the_layout_is_read_is_made_to_what_was_kept() {
        covers!("FS-022");
        for (how, drawn) in [
            (Arrange::Hide(field("a"), true), "c /"),
            (Arrange::Pin(field("b"), true), "c / a"),
            (Arrange::Width(field("a"), Some(99.0)), "c / a"),
            (Arrange::Place(field("a"), field("c"), false), "a c /"),
        ] {
            let mut rig = Rig::wide("users/ada");
            keep(&rig);
            // The rows are there before what was kept is.
            fail_opening(&rig);
            let tab = rig.open("users");
            assert_eq!(rig.drawn(tab), "/ a b c");
            rig.arrange(tab, how.clone());
            assert_eq!(rig.drawn(tab), drawn, "{how:?}");
            let kept = rig.kept("users").unwrap();
            assert_eq!(kept.preview, "kept");
            rig.act(crate::app::front::Action::CloseTab(tab));
            let tab = rig.open("users");
            assert_eq!(rig.drawn(tab), drawn, "{how:?} is there again");
        }
    }

    impl Rig {
        fn preview(&self, tab: TabId) -> Option<RecordPreview> {
            let laid = self.front.firestore.laid(tab).unwrap();
            laid.preview().map(|it| RecordPreview::clone(it))
        }
    }

    #[test]
    fn a_preview_is_remembered_beside_the_columns_and_every_tab_of_the_pattern_has_it() {
        covers!("UX-210");
        let mut rig = Rig::wide("users/ada/orders/1");
        rig.put("users/bo/orders/1", json!({"b": {"nullValue": null}}));
        let ada = rig.open("users/ada/orders");
        rig.read(Reading::OpenInNewTab(rig.root().at("users/bo/orders")));
        let bo = rig.front.workspace.focused_tab().unwrap().id();
        rig.forget();
        assert_eq!(rig.preview(ada), None, "the settings say it");
        let template = RecordPreview::Template("{a} ({$id}) \u{202e}{{".to_owned());
        let shows = |preview: &RecordPreview| Arrange::Preview(Some(Arc::new(preview.clone())));
        rig.arrange(ada, shows(&template));
        assert_eq!(rig.preview(bo), Some(template.clone()));
        assert!(!rig.front.firestore.laid(ada).unwrap().is_arranged());
        // The columns go their own way.
        rig.arrange(bo, Arrange::Hide(field("b"), true));
        rig.arrange(bo, Arrange::Reset);
        assert_eq!(rig.preview(ada), Some(template.clone()));
        rig.arrange(ada, Arrange::Hide(field("a"), true));
        for tab in [ada, bo] {
            rig.act(crate::app::front::Action::CloseTab(tab));
        }
        let tab = rig.open("users/ada/orders");
        assert_eq!(rig.preview(tab), Some(template));
        assert_eq!(rig.drawn(tab), "/ b c");
        for preview in [
            RecordPreview::None,
            RecordPreview::Whole,
            RecordPreview::Fields(vec![
                FieldPath::of("a.b").unwrap(),
                FieldPath::of("c").unwrap(),
            ]),
        ] {
            rig.arrange(tab, shows(&preview));
            let mut again = rig.started_again();
            let there = again.open("users/ada/orders");
            assert_eq!(again.preview(there), Some(preview));
        }
        rig.arrange(tab, Arrange::Preview(None));
        assert_eq!(rig.preview(tab), None);
        assert_eq!(rig.kept("users/{}/orders").unwrap().preview, "");
        assert_eq!(rig.drawn(tab), "/ b c", "the columns stay");
    }

    #[test]
    fn a_kept_preview_that_cannot_be_read_is_none_and_stays_until_another_is_chosen() {
        covers!("UX-210");
        let many: Vec<String> = (0..60).map(|at| format!("f{at}")).collect();
        for record in [
            json!("later"),
            json!(7),
            json!({"fields": []}),
            json!({"fields": ["a", ".."]}),
            json!({"fields": ["a", 1]}),
            json!({"fields": many}),
            json!({"template": ""}),
            json!({"template": "x".repeat(2_001)}),
        ] {
            let mut rig = Rig::wide("users/ada");
            let preview = json!({"more": 1, "record": record}).to_string();
            rig.call::<SaveLayout>(SaveLayoutParams {
                service: Service::Firestore,
                pattern: "users".into(),
                layout: Layout {
                    columns: KEPT.into(),
                    preview: preview.clone(),
                },
            });
            let tab = rig.open("users");
            assert_eq!(rig.preview(tab), None, "{preview:.60}");
            rig.arrange(tab, Arrange::Hide(field("a"), true));
            assert_eq!(rig.kept("users").unwrap().preview, preview);
            rig.arrange(tab, Arrange::Preview(Some(Arc::new(RecordPreview::Whole))));
            let kept = rig.kept("users").unwrap().preview;
            assert_eq!(kept, r#"{"more":1,"record":"whole"}"#);
        }
    }

    fn at(path: &str) -> ColumnKey {
        ColumnKey::Field(FieldPath::parse(path).unwrap())
    }

    fn map(fields: serde_json::Value) -> serde_json::Value {
        json!({"mapValue": {"fields": fields}})
    }

    #[test]
    fn a_split_map_is_shown_itself_while_a_row_holds_something_else_there() {
        covers!("FS-022");
        let mut rig = Rig::new();
        let one = json!({"integerValue": "1"});
        let inner = map(json!({"y": one}));
        rig.put(
            "users/a",
            json!({"m": map(json!({"x": inner, "b": one})), "z": one}),
        );
        let tab = rig.open("users");
        rig.forget();
        assert_eq!(rig.drawn(tab), "/ m z");
        rig.arrange(tab, Arrange::Split(at("m"), true));
        assert_eq!(rig.drawn(tab), "/ m.b m.x z");
        rig.arrange(tab, Arrange::Split(at("m.x"), true));
        assert_eq!(rig.drawn(tab), "/ m.b m.x.y z");
        let hidden = |rig: &Rig| {
            rig.front
                .firestore
                .collection(tab)
                .unwrap()
                .laid()
                .hidden_columns()
        };
        assert_eq!(hidden(&rig), 0, "what stands in its fields is not hidden");
        assert_eq!(rig.sent(), 0);
        // A map without a field has no other column to be seen in, and null is no map.
        for other in [map(json!({})), json!({"nullValue": null}), one.clone()] {
            rig.put("users/b", json!({"m": other}));
            rig.read(Reading::Refresh(tab));
            assert_eq!(rig.drawn(tab), "/ m m.b m.x.y z");
        }
        rig.put("users/b", json!({"m": map(json!({"new": one}))}));
        rig.read(Reading::Refresh(tab));
        assert_eq!(rig.drawn(tab), "/ m.b m.x.y m.new z");
        rig.arrange(tab, Arrange::UnsplitAll);
        assert_eq!(rig.drawn(tab), "/ m z");
    }

    #[test]
    fn a_new_field_of_a_split_map_stands_beside_the_others_where_places_were_given() {
        covers!("FS-022");
        let mut rig = Rig::new();
        let one = json!({"integerValue": "1"});
        rig.put("users/a", json!({"m": map(json!({"x": one})), "z": one}));
        let tab = rig.open("users");
        rig.arrange(tab, Arrange::Split(at("m"), true));
        rig.arrange(tab, Arrange::Step(at("z"), true));
        assert_eq!(rig.drawn(tab), "/ z m.x");
        rig.arrange(tab, Arrange::Step(at("z"), false));
        assert_eq!(rig.drawn(tab), "/ m.x z");
        rig.put("users/b", json!({"m": map(json!({"w": one}))}));
        rig.read(Reading::Refresh(tab));
        assert_eq!(rig.drawn(tab), "/ m.x m.w z");
    }

    #[test]
    fn an_added_column_is_there_in_every_tab_until_it_is_removed() {
        covers!("FS-022");
        let mut rig = Rig::new();
        let one = json!({"integerValue": "1"});
        rig.put("users/a", json!({"m": map(json!({"x": one}))}));
        let tab = rig.open("users");
        rig.arrange(tab, Arrange::Add(at("m.x")));
        rig.arrange(tab, Arrange::Add(at("`no such`.one")));
        assert_eq!(rig.drawn(tab), "/ m m.x `no such`.one");
        let collection = rig.collection(tab);
        assert!(
            collection
                .laid()
                .why_not_added(&FieldPath::of("__name__").unwrap())
                .is_some()
        );
        assert!(
            collection
                .laid()
                .why_not_added(at("m.x").field().unwrap())
                .is_some()
        );
        collection.sort_loaded(Some(("m.x", false)));
        assert!(!collection.sort().is_empty());
        // Split and put together again, the map leaves what was asked for by its path.
        rig.arrange(tab, Arrange::Split(at("m"), true));
        assert_eq!(rig.drawn(tab), "/ m.x `no such`.one");
        assert!(
            rig.collection(tab)
                .laid()
                .why_not_removed(&at("m.x"))
                .is_some()
        );
        rig.arrange(tab, Arrange::Split(at("m"), false));
        assert_eq!(rig.drawn(tab), "/ m m.x `no such`.one");
        rig.act(crate::app::front::Action::CloseTab(tab));
        let tab = rig.open("users");
        assert_eq!(rig.drawn(tab), "/ m m.x `no such`.one", "it is remembered");
        rig.collection(tab).sort_loaded(Some(("m.x", false)));
        rig.arrange(tab, Arrange::Remove(at("m.x")));
        assert_eq!(rig.drawn(tab), "/ m `no such`.one");
        assert!(
            rig.collection(tab).sort().is_empty(),
            "nothing shows that order"
        );
    }

    #[test]
    fn a_layout_from_the_store_asks_for_a_bounded_number_of_columns() {
        covers!("FS-022");
        use crate::app::front::firestore::rows::metadata;
        use crate::tokens::data::{FIELD_COLUMNS, WATCHED_COLUMNS};
        let mut rig = Rig::new();
        let nothing = json!({"nullValue": null});
        let many = |count: usize| {
            let names = (0..count).map(|at| (format!("n{at:04}"), nothing.clone()));
            map(names.collect::<serde_json::Map<_, _>>().into())
        };
        rig.put(
            "users/a",
            json!({"m": many(FIELD_COLUMNS.saturating_add(7))}),
        );
        let mut columns: Vec<_> = (0..WATCHED_COLUMNS.saturating_mul(2))
            .map(|at| json!({"field": format!("added{at}"), "added": true}))
            .collect();
        columns.push(json!({"field": "m", "split": true}));
        columns.push(json!({"id": true, "added": true, "split": true}));
        rig.call::<SaveLayout>(SaveLayoutParams {
            service: Service::Firestore,
            pattern: "users".into(),
            layout: Layout {
                columns: serde_json::Value::from(columns).to_string(),
                preview: String::new(),
            },
        });
        let tab = rig.open("users");
        let collection = rig.front.firestore.collection(tab).unwrap();
        // The ID, the map, its fields, those that were added, and the metadata.
        let all = [1, 1, FIELD_COLUMNS, WATCHED_COLUMNS, metadata().len()];
        let all = all.iter().sum::<usize>();
        assert_eq!(collection.columns().len(), all);
        assert_eq!(collection.laid().not_shown(), 7);
        let another = FieldPath::of("another").unwrap();
        assert!(collection.laid().why_not_added(&another).is_some());
    }

    #[test]
    fn a_column_shown_again_stands_where_it_stood() {
        covers!("FS-022");
        let mut rig = Rig::wide("users/ada");
        keep(&rig);
        let tab = rig.open("users");
        assert_eq!(rig.drawn(tab), "c / a", "the ID is not pinned there");
        rig.arrange(tab, Arrange::Hide(field("b"), false));
        assert_eq!(rig.drawn(tab), "c / b a");
    }

    #[test]
    fn a_layout_that_cannot_be_read_is_said_and_not_written_over() {
        covers!("FS-022");
        let mut rig = Rig::wide("users/ada");
        keep(&rig);
        fail_opening(&rig);
        let tab = rig.open("users");
        assert_eq!(rig.drawn(tab), "/ a b c");
        let news = rig.front.firestore.writing.take_news();
        let said = |text: &str| news.iter().filter(|it| it.text.contains(text)).count();
        assert_eq!(said("The layout of the columns could not be read"), 1);
        // A change holds here, and is neither kept nor lost for good.
        fail_reading(&rig);
        rig.arrange(tab, Arrange::Width(field("a"), Some(99.0)));
        let news = rig.front.firestore.writing.take_news();
        assert!(news.iter().any(|it| it.text.contains("not remembered")));
        let width = |rig: &Rig| {
            let collection = rig.front.firestore.collection(tab).unwrap();
            collection.laid().width_of(&field("a"))
        };
        assert_eq!(width(&rig), Some(99.0));
        assert_eq!(rig.kept("users").unwrap().columns, KEPT);
        // The next one reads it again, and both are made to it.
        rig.arrange(tab, Arrange::Pin(field("a"), true));
        assert_eq!(rig.drawn(tab), "a c /");
        assert_eq!(width(&rig), Some(99.0));
        let kept = rig.kept("users").unwrap();
        assert_eq!(kept.preview, "kept");
        for part in [r#""b","hidden":true"#, r#""c","placed":true"#, "99"] {
            assert!(kept.columns.contains(part), "{}", kept.columns);
        }
    }

    #[test]
    fn a_layout_holds_what_differs_and_forgets_the_columns_unseen_longest() {
        covers!("FS-022");
        let mut rig = Rig::new();
        let field_of = |time: usize, at: usize| format!("t{time}n{at:03}{}", "x".repeat(24));
        let nothing = json!({"nullValue": null});
        let row = |time: usize| {
            let names = (0..400).map(|at| (field_of(time, at), nothing.clone()));
            let all: serde_json::Map<_, _> =
                names.chain([("a".to_owned(), nothing.clone())]).collect();
            serde_json::Value::from(all)
        };
        rig.put("users/ada", row(0));
        let tab = rig.open("users");
        rig.front.firestore.writing.take_news();
        rig.arrange(tab, Arrange::Hide(field("a"), true));
        assert_eq!(
            rig.kept("users").unwrap().columns,
            r#"[{"field":"a","hidden":true}]"#,
            "not every name that was ever seen"
        );
        // A place is told by all that stand before it, which other rows no longer have.
        for time in 0..8 {
            rig.put("users/ada", row(time));
            rig.read(Reading::Refresh(tab));
            let last = field(&field_of(time, 399));
            let before = field(&field_of(time, 398));
            rig.arrange(tab, Arrange::Place(last, before, false));
            let news = rig.front.firestore.writing.take_news();
            assert!(news.is_empty(), "{time}: {}", news[0].text);
        }
        let kept = rig.kept("users").unwrap().columns;
        assert!(kept.len() <= MAX_VIEW_BYTES);
        assert!(!kept.contains("t0n"), "the oldest went");
        assert!(kept.contains("t7n399") && kept.contains(r#""a","hidden":true"#));
    }

    #[test]
    fn a_layout_that_cannot_be_kept_says_why_and_holds_here() {
        covers!("FS-022");
        let mut rig = Rig::new();
        let long = |at: usize| format!("{at:03}{}", "n".repeat(900));
        let fields: serde_json::Map<_, _> = (0..100)
            .map(|at| (long(at), json!({"nullValue": null})))
            .collect();
        rig.put("users/ada", fields.into());
        let tab = rig.open("users");
        rig.front.firestore.writing.take_news();
        for at in 0..60 {
            rig.arrange(tab, Arrange::Hide(field(&long(at)), true));
        }
        assert!(rig.front.firestore.writing.take_news().is_empty());
        for at in 60..80 {
            rig.arrange(tab, Arrange::Hide(field(&long(at)), true));
        }
        let news = rig.front.firestore.writing.take_news();
        let said = &news.last().unwrap().text;
        assert!(said.contains("not remembered"), "{said}");
        assert!(said.contains("longer than 64 KiB"), "{said}");
        assert!(!said.contains("nnn"));
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert_eq!(collection.laid().hidden_columns(), 80);
    }
}
