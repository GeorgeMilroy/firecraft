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

    use super::super::super::Reading;
    use super::super::super::columns::Arrange;
    use super::super::Rig;
    use crate::app::workspace::model::TabId;
    use crate::data_views::layout::ColumnKey;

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
            self.read(Reading::Arrange(tab, how));
        }

        pub(in super::super) fn drawn(&self, tab: TabId) -> String {
            let collection = self.front.firestore.collection(tab).unwrap();
            let names = collection.shown_columns().iter().map(|it| it.name());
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
        assert!(collection.is_pinned(&ColumnKey::Id));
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
        assert_eq!(collection.neighbour(&field("c"), true), None);
        assert_eq!(collection.neighbour(&field("c"), false), None);
        assert_eq!(collection.neighbour(&field("b"), true), Some(ColumnKey::Id));
        assert_eq!(collection.hidden_columns(), 1);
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
        assert_eq!(collection.width_of(&field("c")), Some(99.0));
        assert!(collection.is_hidden(&field("b")));
        assert!(collection.is_arranged());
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
            fail_reading(&rig);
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
        fail_reading(&rig);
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
            collection.width_of(&field("a"))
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
        assert_eq!(collection.hidden_columns(), 80);
    }
}
