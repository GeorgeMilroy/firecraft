//! The trees and the texts of the panels: what they are of, which nodes are open in each, and what
//! goes with the documents.

#[cfg(test)]
mod what_a_panel_shows {
    use firecraft_testkit::covers;
    use serde_json::json;

    use super::super::super::Reading;
    use super::super::super::collection::{
        Collection, DataView, Item, PanelTree, PanelView, Sighting, TreeDeed,
    };
    use super::super::super::many::Among;
    use super::super::super::spot::Spot;
    use super::super::super::writing::{Answer, New, WriteDeed};
    use super::super::Rig;
    use crate::app::workspace::model::TabId;
    use crate::data_views::json_state::JsonForm;
    use crate::data_views::tree_nodes::{NodePath, Step};

    fn document(id: &str) -> Item {
        Item::Document(id.to_owned())
    }

    fn group(name: &str) -> Item {
        Item::Collection(name.to_owned())
    }

    fn field(name: &str) -> Item {
        Item::Field(name.to_owned())
    }

    fn of(rig: &mut Rig, tab: TabId) -> &mut Collection {
        rig.front.firestore.collection_mut(tab).unwrap()
    }

    fn at(rig: &Rig, path: &str) -> Spot {
        rig.root().at(path)
    }

    /// The node of the field `m` of the first document of a tree.
    fn map() -> NodePath {
        NodePath::row(0).with(Step::Field("m".to_owned()))
    }

    /// `users/ada` with twelve orders, a page being ten, and `users/bo` with one, in panels.
    fn users() -> (Rig, TabId) {
        let mut rig = Rig::new();
        let map = || {
            json!({
                "m": {"mapValue": {"fields": {"in": {"integerValue": "4"}}}},
                "since": {"timestampValue": "2026-01-02T03:04:05Z"},
            })
        };
        for path in ["users/ada", "users/bo", "users/bo/orders/o00"] {
            rig.put(path, map());
        }
        for number in 0..12 {
            rig.put(&format!("users/ada/orders/o{number:02}"), map());
        }
        rig.set("behavior.firestore_page_size", 10);
        let tab = rig.open("users");
        of(&mut rig, tab).looks.view = DataView::Panels;
        (rig, tab)
    }

    fn goes(rig: &mut Rig, tab: TabId, items: &[Item]) {
        for (level, item) in items.iter().enumerate() {
            if of(rig, tab).choose_in_panel(level, Some(item.clone())) {
                rig.read(Reading::Panel(tab, level + 1));
            }
        }
    }

    fn views(rig: &mut Rig, tab: TabId, level: usize, view: PanelView) {
        of(rig, tab).view_panel(level, view);
    }

    fn tree(rig: &mut Rig, tab: TabId, level: usize) -> PanelTree {
        let collection = of(rig, tab);
        let shown = collection.shown_panels();
        collection.panel_tree(&shown.panels[level]).unwrap()
    }

    /// The text of the panel at `level`, as the panels are given it.
    fn text(rig: &mut Rig, tab: TabId, level: usize) -> String {
        let collection = of(rig, tab);
        let shown = collection.shown_panels();
        collection.write_panels(&shown.panels);
        collection.panel_text(level).unwrap().text()
    }

    fn deletes(rig: &mut Rig, tab: TabId, path: &str) {
        let spot = at(rig, path);
        rig.write(WriteDeed::Delete(tab, vec![spot], Among::Picked, 0, None));
        rig.answer_sheet(Answer::Yes);
    }

    /// Creates an empty document in the collection of the tab.
    fn creates(rig: &mut Rig, tab: TabId, id: &str) {
        let users = at(rig, "users");
        rig.write(WriteDeed::CreateNew(tab, New::Document(users)));
        let number = rig.sheet().unwrap().number();
        let making = rig.front.firestore.writing.making_mut(number).unwrap();
        making.set_id(id.to_owned());
        rig.answer_sheet(Answer::Yes);
        rig.agree();
    }

    #[test]
    fn a_tree_is_known_by_its_place_and_not_by_its_panel() {
        covers!("FS-005", "FS-205");
        let (mut rig, tab) = users();
        goes(&mut rig, tab, &[document("ada"), group("orders")]);
        let [ada, orders] = ["users/ada", "users/ada/orders"].map(|path| at(&rig, path));
        for place in [&ada, &orders] {
            let open = of(&mut rig, tab).open_in_mut(Some(place)).unwrap();
            assert!(open.insert(map()));
        }
        // The tree of the tab, and that of the first panel, have their own.
        let users = at(&rig, "users");
        assert!(of(&mut rig, tab).open_in(Some(&users)).unwrap().is_empty());
        assert!(of(&mut rig, tab).open_in(None).unwrap().is_empty());
        // The same place is found again on another way through the panels.
        goes(&mut rig, tab, &[document("bo"), group("orders")]);
        assert!(tree(&mut rig, tab, 1).open.is_empty() && tree(&mut rig, tab, 2).open.is_empty());
        goes(&mut rig, tab, &[document("ada"), group("orders")]);
        for level in [1, 2] {
            assert!(tree(&mut rig, tab, level).open.contains(&map()));
        }
        // The map is of the document, so that both panels open and close the same nodes.
        goes(&mut rig, tab, &[document("ada"), field("m")]);
        let value = tree(&mut rig, tab, 2);
        assert_eq!(value.root, Some(map()));
        assert!(value.place == ada && value.open.contains(&map()));
        // Read anew, the places of the rows are others: none is open by mistake.
        rig.read(Reading::Refresh(tab));
        assert!(of(&mut rig, tab).open_in(Some(&ada)).is_none());
    }

    #[test]
    fn what_is_below_a_node_of_a_panel_is_loaded_once_for_all_views() {
        covers!("FS-005", "FS-140");
        let (mut rig, tab) = users();
        goes(&mut rig, tab, &[document("ada")]);
        let ada = at(&rig, "users/ada");
        let orders = NodePath::row(0).with(Step::Group("orders".to_owned()));
        assert!(
            tree(&mut rig, tab, 1)
                .children
                .get(orders.steps())
                .is_none()
        );
        rig.forget();
        rig.read(Reading::Tree(
            tab,
            TreeDeed::Load(Some(ada.clone()), orders.clone()),
        ));
        assert_eq!(rig.sent(), 1);
        assert!(
            tree(&mut rig, tab, 1)
                .children
                .get(orders.steps())
                .is_some()
        );
        // The panel of the collection has it already.
        goes(&mut rig, tab, &[document("ada"), group("orders")]);
        assert_eq!(rig.sent(), 1);
        let shown = tree(&mut rig, tab, 2);
        assert_eq!((shown.rows.len(), shown.root), (10, None));
        // Everything below the document that the panel is of: what a second page would hold is not
        // asked for twice.
        let needs = of(&mut rig, tab).expanding_needs(Some(&ada), &NodePath::row(0));
        assert!(needs.is_some_and(|needs| needs > 0));
        let deed = TreeDeed::ExpandAll(Some(ada.clone()), NodePath::row(0), 100);
        rig.read(Reading::Tree(tab, deed));
        let open = tree(&mut rig, tab, 1).open;
        assert!(open.contains(&map()) && open.contains(&orders));
        of(&mut rig, tab).collapse_all(Some(&ada), &NodePath::row(0));
        assert!(tree(&mut rig, tab, 1).open.is_empty());
        // Its document is known where it is shown.
        let first = orders.with(Step::Row(0));
        let spot = of(&mut rig, tab).spot_of_node(Some(&ada), &first);
        assert!(spot.is_some_and(|spot| spot.path() == Some("users/ada/orders/o00")));
    }

    #[test]
    fn a_row_is_in_the_table_of_its_own_collection_alone() {
        covers!("FS-053");
        let (mut rig, tab) = users();
        for id in ["ada", "bo"] {
            goes(&mut rig, tab, &[document(id), group("orders")]);
        }
        let place = |rig: &mut Rig, of_table: &str, path: &str| {
            let (table, spot) = (at(rig, of_table), at(rig, path));
            of(rig, tab).place_in(&table, &spot, &mut Sighting::default())
        };
        let (ada, bo) = ("users/ada/orders", "users/bo/orders");
        assert_eq!(place(&mut rig, ada, "users/ada/orders/o01"), Some(1));
        assert_eq!(place(&mut rig, bo, "users/bo/orders/o00"), Some(0));
        assert_eq!(place(&mut rig, ada, "users/bo/orders/o00"), None);
        assert_eq!(place(&mut rig, bo, "users/ada/orders/o00"), None);
        assert_eq!(place(&mut rig, "users", "users/bo"), Some(1));
        assert_eq!(place(&mut rig, "users", "users/bo/orders/o00"), None);
    }

    #[test]
    fn a_text_is_of_what_the_filter_lets_through_and_of_what_is_there() {
        covers!("FS-053", "FS-205");
        let (mut rig, tab) = users();
        goes(&mut rig, tab, &[document("ada"), group("orders")]);
        views(&mut rig, tab, 2, PanelView::Json);
        let first = text(&mut rig, tab, 2);
        assert!(first.contains("o09") && !first.contains("o10"));
        // Written as pages come, it is what is written at once.
        rig.read(Reading::Panel(tab, 2));
        let grown = text(&mut rig, tab, 2);
        assert!(grown.contains("o11"));
        views(&mut rig, tab, 2, PanelView::List);
        let shown = of(&mut rig, tab).shown_panels();
        of(&mut rig, tab).write_panels(&shown.panels);
        assert!(of(&mut rig, tab).panel_text(2).is_none());
        views(&mut rig, tab, 2, PanelView::Json);
        assert_eq!(text(&mut rig, tab, 2), grown);
        of(&mut rig, tab).filter_panel(2, "o1");
        let filtered = text(&mut rig, tab, 2);
        assert!(filtered.contains("o11") && !filtered.contains("o09"));
        views(&mut rig, tab, 2, PanelView::Tree);
        let shown = tree(&mut rig, tab, 2);
        let passes: Vec<usize> = shown.passes.unwrap().iter().copied().collect();
        assert_eq!(passes, [10, 11]);
        // The other form is written anew, and keeps no line of the first.
        views(&mut rig, tab, 2, PanelView::Json);
        let typed = text(&mut rig, tab, 2);
        let json = of(&mut rig, tab).panel_text_mut(2).unwrap();
        json.view.form = JsonForm::Plain;
        let plain = text(&mut rig, tab, 2);
        assert!(plain.contains("o11") && plain != typed && plain.len() < typed.len());
        // A path without a document has no text.
        rig.put("users/cy/orders/o00", json!({}));
        rig.read(Reading::ShowMissing(tab, true));
        views(&mut rig, tab, 0, PanelView::Tree);
        let shown = tree(&mut rig, tab, 0);
        assert_eq!((shown.rows.len(), shown.missing.len()), (3, 1));
        views(&mut rig, tab, 0, PanelView::Json);
        let users = text(&mut rig, tab, 0);
        assert!(users.contains("bo") && !users.contains("cy"));
    }

    #[test]
    fn the_text_of_one_document_or_value_is_no_other_after_a_change() {
        covers!("FS-205");
        let (mut rig, tab) = users();
        goes(&mut rig, tab, &[document("ada"), field("m")]);
        views(&mut rig, tab, 1, PanelView::Json);
        views(&mut rig, tab, 2, PanelView::Json);
        assert!(text(&mut rig, tab, 1).contains("\"m\""));
        let value = text(&mut rig, tab, 2);
        assert!(value.contains("\"in\"") && !value.contains("\"m\""));
        // Another document in the same panel has its own.
        rig.put("users/bo", json!({"other": {"booleanValue": true}}));
        rig.read(Reading::Refresh(tab));
        goes(&mut rig, tab, &[document("bo")]);
        views(&mut rig, tab, 1, PanelView::Json);
        let bo = text(&mut rig, tab, 1);
        assert!(bo.contains("other") && !bo.contains("\"m\""));
        assert!(of(&mut rig, tab).panel_text(2).is_none());
    }

    #[test]
    fn rows_that_come_or_go_move_the_open_nodes_of_no_other_place() {
        covers!("FS-205");
        let (mut rig, tab) = users();
        goes(&mut rig, tab, &[document("bo")]);
        let bo = at(&rig, "users/bo");
        of(&mut rig, tab)
            .open_in_mut(Some(&bo))
            .unwrap()
            .insert(map());
        // A document before it goes, and a new one comes.
        deletes(&mut rig, tab, "users/ada");
        creates(&mut rig, tab, "aa");
        assert!(tree(&mut rig, tab, 1).open.contains(&map()));
        let mut seen = Default::default();
        let nodes = of(&mut rig, tab).nodes_in(Some(&bo), &bo, &mut seen);
        assert!(nodes == [NodePath::row(0)]);
    }

    #[test]
    fn what_is_being_expanded_below_a_document_goes_on_there_when_rows_come() {
        covers!("FS-005", "FS-205");
        let (mut rig, tab) = users();
        rig.put(
            "users/bo/orders/o00/lines/one",
            json!({"m": {"mapValue": {}}}),
        );
        goes(&mut rig, tab, &[document("bo")]);
        let bo = at(&rig, "users/bo");
        let deed = TreeDeed::ExpandAll(Some(bo.clone()), NodePath::row(0), 1);
        rig.read(Reading::Tree(tab, deed));
        assert!(of(&mut rig, tab).expansion().is_some(), "it asks");
        // One comes before all others meanwhile.
        creates(&mut rig, tab, "aa");
        while of(&mut rig, tab).expansion().is_some() {
            rig.read(Reading::Tree(tab, TreeDeed::GoOn(true)));
        }
        let open = tree(&mut rig, tab, 1).open;
        assert!(
            open.iter()
                .all(|it| it.steps().first() == Some(&Step::Row(0)))
        );
        let below = |node: NodePath, group: &str| {
            let node = node.with(Step::Group(group.to_owned()));
            node.with(Step::Row(0))
        };
        let line = below(below(NodePath::row(0), "orders"), "lines");
        assert!(open.contains(&line), "{}", open.len());
    }

    #[test]
    fn the_open_nodes_of_a_document_go_with_its_page() {
        covers!("FS-005");
        let mut rig = Rig::new();
        for number in 0..10 {
            rig.put(&format!("users/a{number}"), json!({}));
        }
        for path in ["users/bo", "users/bo/orders/o00"] {
            rig.put(path, json!({}));
        }
        rig.set("behavior.firestore_page_size", 10);
        let tab = rig.open("users");
        of(&mut rig, tab).looks.view = DataView::Panels;
        rig.read(Reading::MoreInTab(tab));
        goes(&mut rig, tab, &[document("bo"), group("orders")]);
        let bo = at(&rig, "users/bo");
        let open = of(&mut rig, tab).open_in_mut(Some(&bo)).unwrap();
        open.insert(map());
        rig.read(Reading::PreviousInTab(tab));
        assert!(of(&mut rig, tab).open_in(Some(&bo)).is_none());
    }

    #[test]
    fn everything_in_a_tree_is_all_that_is_below_it_too() {
        covers!("SEC-061");
        let (mut rig, tab) = users();
        rig.put("users/bo/orders/odd", json!({"x": {"laterValue": 1}}));
        goes(&mut rig, tab, &[document("bo"), group("orders")]);
        for (level, view, refused) in [
            (2, PanelView::Json, true),
            (2, PanelView::Tree, true),
            (1, PanelView::List, false),
            (1, PanelView::Json, false),
            (1, PanelView::Tree, true),
            (0, PanelView::Table, false),
            (0, PanelView::Json, false),
            (0, PanelView::Tree, true),
        ] {
            views(&mut rig, tab, level, view);
            of(&mut rig, tab).focus_panel(level);
            let why = of(&mut rig, tab).why_not_all();
            assert_eq!(why.is_some(), refused, "{level} {view:?}");
        }
        // Of another document nothing is unread.
        goes(&mut rig, tab, &[document("ada")]);
        views(&mut rig, tab, 1, PanelView::Tree);
        of(&mut rig, tab).focus_panel(1);
        assert!(of(&mut rig, tab).why_not_all().is_none());
    }
}
