//! The layout of the columns: arranged in one tab, shown in every tab of the pattern, and there
//! again later.

#[cfg(test)]
mod the_layout_of_the_columns {
    use firecraft_engine::commands::data_views::{
        GetLayout, GetLayoutParams, Layout, SaveLayout, SaveLayoutParams,
    };
    use firecraft_engine::commands::view_state::Service;
    use firecraft_model::firestore::FieldPath;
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

        fn arrange(&mut self, tab: TabId, how: Arrange) {
            self.read(Reading::Arrange(tab, how));
        }

        fn drawn(&self, tab: TabId) -> String {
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
        assert_eq!(
            rig.drawn(ada),
            "/ b a c",
            "in the order they were set back to"
        );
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

    #[test]
    fn what_the_user_does_wins_over_what_is_read_and_the_preview_stays() {
        covers!("FS-022");
        let mut rig = Rig::wide("users/ada");
        rig.call::<SaveLayout>(SaveLayoutParams {
            service: Service::Firestore,
            pattern: "users".into(),
            layout: Layout {
                columns: r#"[{"field":"c"},{"id":true}]"#.into(),
                preview: "kept".into(),
            },
        });
        let tab = rig.open("users");
        assert_eq!(rig.drawn(tab), "c / a b", "the ID is not pinned there");
        rig.act(crate::app::front::Action::CloseTab(tab));
        // Arranged before the layout was read.
        let spot = rig.root().at("users");
        let action = crate::app::front::Action::Firestore(Reading::Open(spot));
        rig.act(action);
        let tab = rig.front.workspace.focused_tab().unwrap().id();
        rig.front.firestore.layouts.put(
            "users",
            crate::data_views::layout::ColumnLayout::automatic(),
        );
        rig.settle();
        assert_eq!(rig.drawn(tab), "/ a b c");
        let kept = rig.kept("users").unwrap();
        assert_eq!(kept.preview, "kept");
        assert!(
            kept.columns.starts_with(r#"[{"id":true,"pinned":true}"#),
            "{}",
            kept.columns
        );
    }

    #[test]
    fn a_layout_that_cannot_be_kept_is_said_and_holds_here() {
        covers!("FS-022");
        let mut rig = Rig::new();
        let long = |at: usize| format!("{at:03}{}", "n".repeat(900));
        let fields: serde_json::Map<_, _> = (0..100)
            .map(|at| (long(at), json!({"nullValue": null})))
            .collect();
        rig.put("users/ada", fields.into());
        let tab = rig.open("users");
        rig.front.firestore.writing.take_news();
        rig.arrange(tab, Arrange::Hide(field(&long(1)), true));
        let news = rig.front.firestore.writing.take_news();
        assert_eq!(news.len(), 1);
        assert!(news[0].text.contains("not remembered"), "{}", news[0].text);
        assert!(!news[0].text.contains("nnn"));
        let collection = rig.front.firestore.collection(tab).unwrap();
        assert_eq!(collection.hidden_columns(), 1);
    }
}
