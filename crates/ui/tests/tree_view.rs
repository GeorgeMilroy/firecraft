//! The tree view, driven as a person drives it: records, maps and arrays opened and closed by
//! the keyboard's tree pattern and by the pointer, each node's type (UX-110); children loaded
//! only on request (UX-110); Expand all and Collapse all, the name column (UX-208); the record
//! preview (UX-209, UX-210); editing in place with the table's actions (UX-211); selection,
//! across parents too (UX-104, UX-207, UX-218); copy (UX-105); long values (UX-107); the one
//! find bar (UX-108, UX-315); and what assistive technology is told (UX-128).
//!
//! Every test mounts the tree alone; the clipboard is the rig's log of what the interface asked
//! to copy, never this machine's.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use std::sync::Arc;

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_model::firestore::{DatabaseName, FieldPath, Map, Timestamp, Value};
use firecraft_testkit::covers;
use firecraft_testkit::ui::keyboard::{press, press_with};
use firecraft_testkit::ui::{Mount, snapshot, snapshot_name, tree};
use firecraft_ui::appearance::ThemeChoice;
use firecraft_ui::data_views::{
    DataRow, DisplaySettings, Lazy, LoadedChildren, MetaValue, MetadataColumn, More, NodePath,
    RecordPreview, Step, SystemField, TableAction, TreeAction, TreeInput, TreeState,
    tree as tree_view,
};

/// Widths of the three size classes: Compact, Medium and wide.
const WIDTHS: [f32; 3] = [360.0, 800.0, 1280.0];
/// Tall enough for the toolbar, the find bar and a dozen nodes.
const HEIGHT: f32 = 460.0;

/// What the interface asked the clipboard to hold. The harness has no clipboard; this
/// machine's is never touched.
#[derive(Default)]
struct CopyLog(Vec<String>);

impl egui::Plugin for CopyLog {
    fn debug_name(&self) -> &'static str {
        "copy log"
    }

    fn output_hook(&mut self, _ctx: &egui::Context, output: &mut egui::FullOutput) {
        for command in &output.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = command {
                self.0.push(text.clone());
            }
        }
    }
}

/// A tree of rows: what its caller keeps, and what the tree asked for.
struct View {
    state: TreeState,
    rows: Vec<DataRow>,
    children: LoadedChildren,
    settings: DisplaySettings,
    more: More,
    count: Option<u64>,
    editable: bool,
    lazy: bool,
    preview: RecordPreview,
    limit: u32,
    metadata: Vec<MetadataColumn>,
    system_fields: Vec<(SystemField, String)>,
    this: DatabaseName,
    actions: Vec<TreeAction>,
}

impl View {
    fn new(rows: Vec<DataRow>) -> Self {
        Self {
            state: TreeState::new(None, None),
            rows,
            children: LoadedChildren::default(),
            settings: DisplaySettings::default(),
            more: More::None,
            count: None,
            editable: false,
            lazy: false,
            preview: RecordPreview::None,
            limit: 20,
            metadata: Vec::new(),
            system_fields: Vec::new(),
            this: this(),
            actions: Vec::new(),
        }
    }
}

type Rig = Harness<'static, View>;

fn mount_view(view: View, mount: Mount) -> Rig {
    mount.build(view, |ui, view| {
        ui.ctx().add_plugin(CopyLog::default());
        let system: Vec<(SystemField, &str)> = view
            .system_fields
            .iter()
            .map(|(field, key)| (*field, key.as_str()))
            .collect();
        let input = TreeInput {
            label: "Orders",
            rows: &view.rows,
            more: view.more,
            count: view.count,
            editable: view.editable,
            lazy: view.lazy,
            children: &view.children,
            record_kind: "Document",
            group_kind: "Collection",
            metadata: &view.metadata,
            system_fields: &system,
            record_preview: &view.preview,
            expand_all_requests: view.limit,
            settings: &view.settings,
            this: &view.this,
            system: None,
        };
        let asked = tree_view(ui, "orders", &mut view.state, &input);
        view.actions.extend(asked);
    })
}

fn mount(view: View) -> Rig {
    mount_view(view, Mount::new(1280.0).height(HEIGHT).still())
}

fn copies(harness: &Rig) -> Vec<String> {
    harness
        .ctx
        .with_plugin(|log: &mut CopyLog| log.0.clone())
        .unwrap_or_default()
}

fn this() -> DatabaseName {
    DatabaseName::new("demo-project", "(default)").unwrap()
}

fn string(text: &str) -> Value {
    Value::String(text.to_owned())
}

fn map(entries: &[(&str, Value)]) -> Value {
    Value::Map(
        entries
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect::<Map>(),
    )
}

fn row(id: &str, fields: &[(&str, Value)]) -> DataRow {
    DataRow {
        mark: None,
        gone: None,
        id: id.to_owned(),
        fields: fields
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect(),
        metadata: Vec::new(),
    }
}

/// Orders with a name, a total, a nested map, an array of maps and a vector.
fn orders() -> Vec<DataRow> {
    vec![
        row(
            "o1",
            &[
                ("name", string("Ada Lovelace")),
                ("total", Value::Double(12.5)),
                ("address", map(&[("city", string("London"))])),
                (
                    "items",
                    Value::Array(vec![
                        map(&[("sku", string("A-1"))]),
                        map(&[("sku", string("B-2"))]),
                    ]),
                ),
                ("embedding", Value::Vector(vec![0.5, 1.5])),
            ],
        ),
        row(
            "o2",
            &[
                ("name", string("Grace Hopper")),
                ("total", Value::Integer(7)),
                ("address", map(&[("city", string("Arlington"))])),
            ],
        ),
        row("o3", &[("name", string("Alan Turing"))]),
    ]
}

fn tree_node(harness: &Rig) -> egui_kittest::Node<'_> {
    harness.get_by_role_and_label(Role::Tree, "Orders")
}

/// The node shown at `position`.
fn item(harness: &Rig, position: usize) -> egui_kittest::Node<'_> {
    harness
        .query_all_by_role(Role::TreeItem)
        .find(|node| node.accesskit_node().data().row_index() == Some(position))
        .unwrap_or_else(|| panic!("the node at {position}"))
}

fn labels(harness: &Rig) -> Vec<String> {
    let mut items: Vec<(usize, String)> = harness
        .query_all_by_role(Role::TreeItem)
        .map(|node| {
            let node = node.accesskit_node();
            (
                node.data().row_index().unwrap(),
                node.label().unwrap_or_default(),
            )
        })
        .collect();
    items.sort();
    items.into_iter().map(|(_, label)| label).collect()
}

fn focus_tree(harness: &mut Rig, position: usize) {
    harness.state_mut().state.focus_node(position);
    tree_node(harness).focus();
    harness.run_ok();
}

fn everything(harness: &Rig) -> String {
    harness
        .root()
        .children_recursive()
        .flat_map(|node| {
            let node = node.accesskit_node();
            [node.label(), node.value(), node.description()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>()
        .join(" | ")
}

fn has_text(harness: &Rig, text: &str) -> bool {
    everything(harness).contains(text)
}

fn take_actions(harness: &mut Rig) -> Vec<TreeAction> {
    std::mem::take(&mut harness.state_mut().actions)
}

fn take_pictures(subject: &str, build: impl Fn() -> View, after: impl Fn(&mut Rig)) {
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        for width in WIDTHS {
            let mount = Mount::new(width).height(HEIGHT).theme(theme).still();
            let mut harness = mount_view(build(), mount);
            after(&mut harness);
            harness.run_ok();
            assert!(
                tree::problems(&harness).is_empty(),
                "{:#?}",
                tree::problems(&harness)
            );
            snapshot(&harness, &snapshot_name(subject, &mount)).unwrap();
        }
    }
}

// ----- Opening and closing, types, the tree pattern (UX-110, UX-128) -------------------------

#[test]
fn the_keyboard_opens_and_closes_nodes_by_the_tree_pattern() {
    covers!(UI: "UX-110", "UX-128");
    let mut harness = mount(View::new(orders()));
    assert_eq!(labels(&harness), ["o1", "o2", "o3"]);
    focus_tree(&mut harness, 0);
    // Right opens a closed record; its fields follow, each with its type.
    press(&mut harness, Key::ArrowRight);
    assert_eq!(
        labels(&harness),
        [
            "o1",
            "address",
            "embedding",
            "items",
            "name",
            "total",
            "o2",
            "o3"
        ]
    );
    let record = item(&harness, 0).accesskit_node();
    assert_eq!(record.data().is_expanded(), Some(true));
    assert_eq!(record.data().level(), Some(1));
    assert_eq!(record.data().position_in_set(), Some(1));
    assert_eq!(record.data().size_of_set(), Some(3));
    let total = item(&harness, 5).accesskit_node();
    assert_eq!(total.data().level(), Some(2));
    assert_eq!(total.value().as_deref(), Some("12.5"));
    assert!(total.description().unwrap().contains("Double"));
    assert!(
        item(&harness, 0)
            .accesskit_node()
            .description()
            .unwrap()
            .contains("Document")
    );
    // Right on an open node moves to its first child; Right again opens that map.
    press(&mut harness, Key::ArrowRight);
    assert_eq!(harness.state().state.focused(), Some(1));
    press(&mut harness, Key::ArrowRight);
    assert_eq!(labels(&harness)[2], "city");
    assert_eq!(item(&harness, 2).accesskit_node().data().level(), Some(3));
    // Left on a leaf moves to its parent; Left on an open node closes it.
    press(&mut harness, Key::ArrowRight);
    assert_eq!(harness.state().state.focused(), Some(2));
    press(&mut harness, Key::ArrowLeft);
    assert_eq!(harness.state().state.focused(), Some(1));
    press(&mut harness, Key::ArrowLeft);
    assert!(!labels(&harness).contains(&String::from("city")));
    press(&mut harness, Key::ArrowLeft);
    assert_eq!(harness.state().state.focused(), Some(0));
    press(&mut harness, Key::ArrowLeft);
    assert_eq!(labels(&harness), ["o1", "o2", "o3"]);
    // Home and End.
    press(&mut harness, Key::End);
    assert_eq!(harness.state().state.focused(), Some(2));
    press(&mut harness, Key::Home);
    assert_eq!(harness.state().state.focused(), Some(0));
    // Enter opens a node that opens, as Right does.
    press(&mut harness, Key::Enter);
    assert_eq!(labels(&harness).len(), 8);
}

#[test]
fn the_tree_says_what_is_loaded_and_the_count() {
    covers!(UI: "UX-128");
    let mut view = View::new(orders());
    view.more = More::MayExist;
    view.count = Some(40);
    let harness = mount(view);
    let description = tree_node(&harness).accesskit_node().description().unwrap();
    assert!(
        description.contains("3 rows loaded, more may exist"),
        "{description}"
    );
    assert!(description.contains("of 40 counted"), "{description}");
    assert!(description.contains("3 items shown"), "{description}");
}

#[test]
fn a_click_on_the_mark_opens_a_node_and_a_click_on_the_node_selects_it() {
    covers!(UI: "UX-110");
    let mut harness = mount(View::new(orders()));
    let rect = item(&harness, 1).rect();
    // The disclosure mark sits at the left of the name, after its padding.
    let mark = egui::pos2(rect.left() + 12.0, rect.center().y);
    harness.event(Event::PointerMoved(mark));
    harness.event(Event::PointerButton {
        pos: mark,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    harness.event(Event::PointerButton {
        pos: mark,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    harness.run_ok();
    assert!(harness.state().state.is_expanded(&[Step::Row(1)]));
    item(&harness, 1).click();
    harness.run_ok();
    assert_eq!(harness.state().state.selected(), vec![NodePath::row(1)]);
}

#[test]
fn only_the_nodes_in_view_are_laid_out() {
    covers!(UI: "UX-110");
    let rows: Vec<DataRow> = (0..2_000)
        .map(|index| {
            row(
                &format!("r{index:04}"),
                &[("a", Value::Integer(index)), ("b", string("x"))],
            )
        })
        .collect();
    let mut view = View::new(rows);
    for index in 0..2_000 {
        view.state.expand(NodePath::row(index));
    }
    let mut harness = mount(view);
    assert_eq!(harness.state().state.shown(), 6_000);
    let laid_out = harness.query_all_by_role(Role::TreeItem).count();
    assert!(laid_out < 40, "{laid_out} nodes laid out");
    focus_tree(&mut harness, 5_000);
    assert!(labels(&harness).iter().any(|label| label == "r1666"));
}

// ----- Children loaded on request (UX-110) ----------------------------------------------------

#[test]
fn children_load_only_when_a_node_is_opened() {
    covers!(UI: "UX-110");
    let mut view = View::new(orders());
    view.lazy = true;
    let mut harness = mount(view);
    assert!(
        take_actions(&mut harness).is_empty(),
        "nothing asked before opening"
    );
    focus_tree(&mut harness, 2);
    press(&mut harness, Key::ArrowRight);
    let record = NodePath::row(2);
    assert_eq!(
        take_actions(&mut harness),
        [TreeAction::LoadChildren(vec![record.clone()])]
    );
    assert!(has_text(&harness, "Not loaded"));
    harness
        .state_mut()
        .children
        .set(record.clone(), Lazy::Loading);
    harness.run_ok();
    assert!(has_text(&harness, "Loading…"));
    harness
        .state_mut()
        .children
        .set(record.clone(), Lazy::Groups(vec![String::from("lines")]));
    harness.run_ok();
    assert_eq!(labels(&harness), ["o1", "o2", "o3", "name", "lines"]);
    // The group opens and asks for its records, once.
    focus_tree(&mut harness, 4);
    press(&mut harness, Key::ArrowRight);
    let group = record.with(Step::Group(String::from("lines")));
    assert_eq!(
        take_actions(&mut harness),
        [TreeAction::LoadChildren(vec![group.clone()])]
    );
    press(&mut harness, Key::ArrowLeft);
    press(&mut harness, Key::ArrowRight);
    assert!(take_actions(&mut harness).is_empty(), "asked once");
    harness.state_mut().children.set(
        group.clone(),
        Lazy::Rows {
            rows: [row("l1", &[("qty", Value::Integer(2))])]
                .map(Arc::new)
                .into_iter()
                .collect(),
            more: More::MayExist,
            deleted: 0,
            unread: 0,
        },
    );
    harness.run_ok();
    assert_eq!(labels(&harness)[5], "l1");
    assert!(has_text(&harness, "1 record loaded, more may exist"));
    // The line that says more may exist loads more on Enter.
    focus_tree(&mut harness, 6);
    press(&mut harness, Key::Enter);
    assert_eq!(take_actions(&mut harness), [TreeAction::LoadMore(group)]);
    // A failure says why and loads again on Enter.
    harness.state_mut().children.set(
        record.clone(),
        Lazy::Failed(String::from("The request timed out")),
    );
    harness.run_ok();
    assert!(has_text(&harness, "Could not load: The request timed out"));
}

#[test]
fn pictures_of_children_not_loaded_loading_and_loaded() {
    covers!(UI: "UX-110", "UX-128");
    take_pictures(
        "tree-lazy",
        || {
            let mut view = View::new(orders());
            view.lazy = true;
            for index in 0..3 {
                view.state.expand(NodePath::row(index));
            }
            view.children.set(NodePath::row(0), Lazy::Loading);
            let group = NodePath::row(1).with(Step::Group(String::from("lines")));
            view.children
                .set(NodePath::row(1), Lazy::Groups(vec![String::from("lines")]));
            view.children.set(
                group.clone(),
                Lazy::Rows {
                    rows: [row("l1", &[("qty", Value::Integer(2))])]
                        .map(Arc::new)
                        .into_iter()
                        .collect(),
                    more: More::MayExist,
                    deleted: 0,
                    unread: 0,
                },
            );
            view.state.expand(group);
            view
        },
        |_| {},
    );
}

// ----- Expand all, Collapse all and the name column (UX-208) ----------------------------------

fn lazy_with_groups(groups: usize) -> View {
    let mut view = View::new(orders());
    view.lazy = true;
    view.limit = 2;
    view.children.set(
        NodePath::row(0),
        Lazy::Groups((0..groups).map(|index| format!("g{index}")).collect()),
    );
    view
}

#[test]
fn expand_all_opens_everything_below_and_loads_what_is_missing() {
    covers!(UI: "UX-208");
    let mut harness = mount(lazy_with_groups(2));
    focus_tree(&mut harness, 0);
    press_with(&mut harness, Modifiers::SHIFT, Key::F10);
    harness.get_by_label("Expand all").click();
    harness.run_ok();
    let record = NodePath::row(0);
    let asked = take_actions(&mut harness);
    assert_eq!(
        asked,
        [TreeAction::LoadChildren(vec![
            record.with(Step::Group(String::from("g0"))),
            record.with(Step::Group(String::from("g1"))),
        ])]
    );
    assert!(harness.state().state.is_expanded(&[Step::Row(0)]));
    assert!(
        harness
            .state()
            .state
            .is_expanded(&[Step::Row(0), Step::Field(String::from("items"))])
    );
    assert!(has_text(&harness, "Expanding all"));
    // As records arrive they are opened too, and the requests their groups need are sent.
    for index in 0..2 {
        let group = record.with(Step::Group(format!("g{index}")));
        harness.state_mut().children.set(
            group,
            Lazy::Rows {
                rows: [row("c", &[("n", Value::Integer(1))])]
                    .map(Arc::new)
                    .into_iter()
                    .collect(),
                more: More::None,
                deleted: 0,
                unread: 0,
            },
        );
    }
    harness.run_ok();
    let next = take_actions(&mut harness);
    assert_eq!(next.len(), 1, "{next:?}");
    let TreeAction::LoadChildren(paths) = &next[0] else {
        panic!("{next:?}");
    };
    assert_eq!(paths.len(), 2);
    for path in paths.clone() {
        harness
            .state_mut()
            .children
            .set(path, Lazy::Groups(Vec::new()));
    }
    harness.run_ok();
    harness.run_ok();
    assert!(has_text(&harness, "Expanded every node below"));
    // Collapse all closes the node and everything below it.
    focus_tree(&mut harness, 0);
    press_with(&mut harness, Modifiers::SHIFT, Key::F10);
    harness.get_by_label("Collapse all").click();
    harness.run_ok();
    assert!(!harness.state().state.is_expanded(&[Step::Row(0)]));
    assert!(
        !harness
            .state()
            .state
            .is_expanded(&[Step::Row(0), Step::Field(String::from("items"))])
    );
}

#[test]
fn expand_all_asks_before_more_requests_than_the_setting_and_can_be_cancelled() {
    covers!(UI: "UX-208");
    let mut harness = mount(lazy_with_groups(3));
    focus_tree(&mut harness, 0);
    press_with(&mut harness, Modifiers::SHIFT, Key::F10);
    harness.get_by_label("Expand all").click();
    harness.run_ok();
    assert!(
        take_actions(&mut harness).is_empty(),
        "nothing sent before the answer"
    );
    let said = everything(&harness);
    assert!(said.contains("needs 3 requests"), "{said}");
    assert!(said.contains("more than the 2"), "{said}");
    assert!(said.contains("Deeper levels may need more"), "{said}");
    harness.get_by_label("Load them").click();
    harness.run_ok();
    let asked = take_actions(&mut harness);
    assert!(
        matches!(&asked[..], [TreeAction::LoadChildren(paths)] if paths.len() == 3),
        "{asked:?}"
    );
    // Cancelling keeps what loaded.
    harness.state_mut().children.set(
        NodePath::row(0).with(Step::Group(String::from("g0"))),
        Lazy::Rows {
            rows: [row("kept", &[])].map(Arc::new).into_iter().collect(),
            more: More::None,
            deleted: 0,
            unread: 0,
        },
    );
    harness.run_ok();
    harness.get_by_label("Cancel expand all").click();
    harness.run_ok();
    assert!(take_actions(&mut harness).contains(&TreeAction::CancelLoads));
    assert!(has_text(&harness, "what loaded is kept"));
    let group = [Step::Row(0), Step::Group(String::from("g0"))];
    assert!(harness.state().state.is_expanded(&group));
    assert!(harness.state().children.get(&group).is_some());
}

#[test]
fn the_name_column_sizes_to_its_content_resizes_and_returns_to_automatic() {
    covers!(UI: "UX-208");
    let mut harness = mount(View::new(orders()));
    let name = || -> f32 { 0.0 };
    let _ = name;
    let header = |harness: &Rig| {
        harness
            .get_by_role_and_label(Role::ColumnHeader, "Name")
            .rect()
    };
    let automatic = header(&harness).width();
    assert!((96.0..=640.0).contains(&automatic), "{automatic}");
    let edge = header(&harness).right_center();
    harness.event(Event::PointerMoved(edge));
    harness.event(Event::PointerButton {
        pos: edge,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    harness.step();
    for step in 1..=5 {
        harness.event(Event::PointerMoved(
            edge + egui::vec2(20.0 * step as f32, 0.0),
        ));
        harness.step();
    }
    harness.event(Event::PointerButton {
        pos: edge + egui::vec2(100.0, 0.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    harness.run_ok();
    let resized = header(&harness).width();
    assert!(resized > automatic + 40.0, "{automatic} to {resized}");
    assert!(
        take_actions(&mut harness)
            .iter()
            .any(|action| matches!(action, TreeAction::NameWidth(Some(_))))
    );
    assert!(harness.state().state.name_width().is_some());
    // A double click on the edge gives the automatic width back.
    let edge = header(&harness).right_center();
    harness.event(Event::PointerMoved(edge));
    harness.step();
    let start = harness.ctx.input(|input| input.time);
    for (index, pressed) in [true, false, true, false].into_iter().enumerate() {
        harness.input_mut().time = Some(start + 0.05 * (index + 1) as f64);
        harness.event(Event::PointerButton {
            pos: edge,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        harness.step();
    }
    harness.input_mut().time = None;
    harness.run_ok();
    assert_eq!(harness.state().state.name_width(), None);
    assert!(take_actions(&mut harness).contains(&TreeAction::NameWidth(None)));
    assert!((header(&harness).width() - automatic).abs() < 1.0);
    // The width the pattern's layout kept opens the tree with it.
    let mut view = View::new(orders());
    view.state = TreeState::new(Some(300.0), None);
    let harness = mount(view);
    assert!((header(&harness).width() - 300.0).abs() < 1.0);
}

#[test]
fn in_a_narrow_pane_the_names_narrow_and_the_values_stay_in_view() {
    covers!(UI: "UX-208");
    let long = "a_field_name_that_is_long_enough_to_fill_a_narrow_pane_by_itself";
    let mut view = View::new(vec![row("o1", &[(long, string("shown"))])]);
    view.state.expand(NodePath::row(0));
    let harness = mount_view(view, Mount::new(360.0).height(HEIGHT).still());
    let value = harness
        .get_by_role_and_label(Role::ColumnHeader, "Value")
        .rect();
    assert!(value.right() <= 360.0, "{value:?}");
    assert!(value.width() >= 60.0, "{value:?}");
}

// ----- The record preview (UX-209, UX-210) ----------------------------------------------------

#[test]
fn a_collapsed_record_shows_the_preview_the_app_or_the_pattern_chose() {
    covers!(UI: "UX-209");
    let mut view = View::new(orders());
    view.preview = RecordPreview::Fields(vec![FieldPath::parse("name").unwrap()]);
    let mut harness = mount(view);
    assert_eq!(
        item(&harness, 0).accesskit_node().value().as_deref(),
        Some("name: Ada Lovelace")
    );
    // An open record shows its fields instead.
    focus_tree(&mut harness, 0);
    press(&mut harness, Key::ArrowRight);
    assert_eq!(item(&harness, 0).accesskit_node().value(), None);
    press(&mut harness, Key::ArrowLeft);
    // None is the default.
    harness.state_mut().preview = RecordPreview::None;
    harness.run_ok();
    assert_eq!(item(&harness, 0).accesskit_node().value(), None);
    // The whole record, cut as a long value is.
    harness.state_mut().preview = RecordPreview::Whole;
    harness.run_ok();
    let whole = item(&harness, 0).accesskit_node().value().unwrap();
    assert!(whole.contains("Ada Lovelace"), "{whole}");
}

#[test]
fn a_template_is_chosen_for_the_pattern_and_its_error_says_where() {
    covers!(UI: "UX-209", "UX-210");
    let mut view = View::new(orders());
    view.metadata = vec![MetadataColumn {
        key: String::from("path"),
        label: String::from("Path"),
        estimate: false,
    }];
    view.system_fields = vec![(SystemField::Path, String::from("path"))];
    for row in &mut view.rows {
        row.metadata = vec![Some(MetaValue::Value(Value::String(format!(
            "orders/{}",
            row.id
        ))))];
    }
    let mut harness = mount(view);
    harness.get_by_label("Record preview…").click();
    harness.run_ok();
    harness.get_by_label("Template").click();
    harness.run_ok();
    harness
        .get_by_role_and_label(Role::TextInput, "Template")
        .focus();
    harness.run_ok();
    harness.event(Event::Text(String::from("{name} {total")));
    harness.run_ok();
    let said = everything(&harness);
    assert!(said.contains("At character 8"), "{said}");
    assert!(said.contains("not closed"), "{said}");
    harness.event(Event::Text(String::from("|.2} at {$path}")));
    harness.run_ok();
    harness.get_by_label("Apply").click();
    harness.run_ok();
    let template = String::from("{name} {total|.2} at {$path}");
    assert!(
        take_actions(&mut harness).contains(&TreeAction::PreviewChanged(Some(
            RecordPreview::Template(template)
        )))
    );
    assert_eq!(
        item(&harness, 0).accesskit_node().value().as_deref(),
        Some("Ada Lovelace 12.50 at orders/o1")
    );
    assert_eq!(
        item(&harness, 2).accesskit_node().value().as_deref(),
        Some("Alan Turing  at orders/o3")
    );
    // Back to the app's setting, from the context menu of a record.
    focus_tree(&mut harness, 0);
    press_with(&mut harness, Modifiers::SHIFT, Key::F10);
    // The toolbar's button and the menu's item share the name; the menu's comes last.
    harness
        .query_all_by_label("Record preview…")
        .last()
        .unwrap()
        .click();
    harness.run_ok();
    harness.get_by_label("Use the app's setting").click();
    harness.run_ok();
    assert!(take_actions(&mut harness).contains(&TreeAction::PreviewChanged(None)));
    assert_eq!(harness.state().state.preview(), None);
}

#[test]
fn pictures_of_record_previews() {
    covers!(UI: "UX-209");
    take_pictures(
        "tree-preview",
        || {
            let mut view = View::new(orders());
            view.preview = RecordPreview::Template(String::from("{name} · {total|.2}"));
            view
        },
        |_| {},
    );
}

// ----- Editing in place (UX-211) --------------------------------------------------------------

#[test]
fn values_edit_in_place_with_the_tables_actions() {
    covers!(UI: "UX-211", "UX-105");
    let mut view = View::new(orders());
    view.editable = true;
    view.state.expand(NodePath::row(0));
    view.state
        .expand(NodePath::row(0).with(Step::Field(String::from("address"))));
    view.state
        .expand(NodePath::row(0).with(Step::Field(String::from("items"))));
    let mut harness = mount(view);
    // o1, address, city, embedding, items, [0], [1], name, total
    assert_eq!(labels(&harness)[2], "city");
    focus_tree(&mut harness, 2);
    press(&mut harness, Key::Enter);
    let record = NodePath::row(0);
    assert_eq!(
        take_actions(&mut harness),
        [TreeAction::Cell {
            record: record.clone(),
            action: TableAction::StartEdit {
                row: 0,
                column: FieldPath::parse("address.city").unwrap(),
            },
        }]
    );
    assert!(harness.state().state.editing().is_some());
    press(&mut harness, Key::Enter);
    assert_eq!(
        take_actions(&mut harness),
        [TreeAction::Cell {
            record: record.clone(),
            action: TableAction::CommitEdit,
        }]
    );
    harness.state_mut().state.finish_edit();
    harness.run_ok();
    // F2 starts, Escape cancels.
    focus_tree(&mut harness, 8);
    press(&mut harness, Key::F2);
    press(&mut harness, Key::Escape);
    let asked = take_actions(&mut harness);
    assert_eq!(
        asked.last(),
        Some(&TreeAction::Cell {
            record,
            action: TableAction::CancelEdit,
        })
    );
    harness.state_mut().state.finish_edit();
    harness.run_ok();
    // A vector is never edited, nor a value inside an array: the menu says why.
    focus_tree(&mut harness, 3);
    press(&mut harness, Key::Enter);
    assert!(take_actions(&mut harness).is_empty());
    press_with(&mut harness, Modifiers::SHIFT, Key::F10);
    let said = everything(&harness);
    assert!(said.contains("This value is read-only"), "{said}");
    press(&mut harness, Key::Escape);
    focus_tree(&mut harness, 5);
    press(&mut harness, Key::F2);
    assert!(take_actions(&mut harness).is_empty());
    press_with(&mut harness, Modifiers::SHIFT, Key::F10);
    let said = everything(&harness);
    assert!(
        said.contains("Values inside an array are edited in the inspector"),
        "{said}"
    );
}

// ----- Selection, across parents (UX-104, UX-207, UX-218) -------------------------------------

fn two_open() -> View {
    let mut view = View::new(orders());
    view.state.expand(NodePath::row(0));
    view.state.expand(NodePath::row(1));
    view
}

fn name_of(record: usize) -> NodePath {
    NodePath::row(record).with(Step::Field(String::from("name")))
}

#[test]
fn selection_stays_under_one_parent_unless_across_parents_is_on() {
    covers!(UI: "UX-218", "UX-104");
    let mut harness = mount(two_open());
    // o1, address, embedding, items, name, total, o2, address, name, total, o3
    item(&harness, 4).click();
    harness.run_ok();
    item(&harness, 5).click_modifiers(Modifiers::COMMAND);
    harness.run_ok();
    assert_eq!(harness.state().state.selected().len(), 2);
    // A node of another parent starts the selection again.
    item(&harness, 8).click_modifiers(Modifiers::COMMAND);
    harness.run_ok();
    assert_eq!(harness.state().state.selected(), vec![name_of(1)]);
    // Select across parents is off by default and lives in the toolbar.
    assert!(!harness.state().state.across_parents);
    harness
        .get_by_role_and_label(Role::CheckBox, "Select across parents")
        .click();
    harness.run_ok();
    item(&harness, 4).click_modifiers(Modifiers::COMMAND);
    harness.run_ok();
    assert_eq!(
        harness.state().state.selected(),
        vec![name_of(0), name_of(1)]
    );
    // By keyboard alone: the command key moves the focus and leaves the selection, Mod+Space
    // adds the focused node, and so does the menu's Add to selection.
    focus_tree(&mut harness, 4);
    for _ in 0..4 {
        press_with(&mut harness, Modifiers::COMMAND, Key::ArrowDown);
    }
    assert_eq!(harness.state().state.focused(), Some(8));
    assert_eq!(harness.state().state.selected(), vec![name_of(0)]);
    press_with(&mut harness, Modifiers::COMMAND, Key::Space);
    assert_eq!(
        harness.state().state.selected(),
        vec![name_of(0), name_of(1)]
    );
    press_with(&mut harness, Modifiers::COMMAND, Key::Space);
    assert_eq!(harness.state().state.selected(), vec![name_of(0)]);
    press_with(&mut harness, Modifiers::SHIFT, Key::F10);
    harness.get_by_label("Add to selection").click();
    harness.run_ok();
    assert_eq!(
        harness.state().state.selected(),
        vec![name_of(0), name_of(1)]
    );
    // Every action on such a selection says that it applies to each selected path.
    press_with(&mut harness, Modifiers::SHIFT, Key::F10);
    assert!(has_text(&harness, "Copy each of the 2 selected paths"));
    press(&mut harness, Key::Escape);
    press_with(&mut harness, Modifiers::COMMAND, Key::C);
    assert!(has_text(&harness, "Copied each of the 2 selected paths"));
    assert_eq!(
        copies(&harness).last().unwrap(),
        "Ada Lovelace\nGrace Hopper"
    );
}

#[test]
fn ranges_select_siblings_from_the_keyboard_and_select_all_states_the_count() {
    covers!(UI: "UX-104");
    let mut harness = mount(two_open());
    focus_tree(&mut harness, 1);
    press_with(&mut harness, Modifiers::SHIFT, Key::ArrowDown);
    press_with(&mut harness, Modifiers::SHIFT, Key::ArrowDown);
    assert_eq!(harness.state().state.selected().len(), 3);
    // The range stops at its parent's children.
    for _ in 0..4 {
        press_with(&mut harness, Modifiers::SHIFT, Key::ArrowDown);
    }
    assert_eq!(harness.state().state.selected().len(), 5);
    press_with(&mut harness, Modifiers::COMMAND, Key::A);
    assert!(has_text(
        &harness,
        "Selected all 3 loaded items at this level"
    ));
    press(&mut harness, Key::Home);
    press(&mut harness, Key::Space);
    assert_eq!(harness.state().state.selected(), vec![NodePath::row(0)]);
    assert_eq!(harness.state().state.selected_rows(), vec![0]);
}

#[test]
fn a_dragged_rectangle_selects_nodes_and_escape_cancels_it() {
    covers!(UI: "UX-207");
    let mut harness = mount(two_open());
    item(&harness, 10).click();
    harness.run_ok();
    let from = item(&harness, 1).rect().center();
    let to = item(&harness, 3).rect().center();
    harness.event(Event::PointerMoved(from));
    harness.event(Event::PointerButton {
        pos: from,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    harness.step();
    for step in 1..=4 {
        let at = from + (to - from) * (step as f32 / 4.0);
        harness.event(Event::PointerMoved(at));
        harness.step();
    }
    assert_eq!(harness.state().state.selected().len(), 3);
    harness.key_press(Key::Escape);
    harness.step();
    harness.event(Event::PointerButton {
        pos: to,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    harness.run_ok();
    assert_eq!(harness.state().state.selected(), vec![NodePath::row(2)]);
    // Loading the result again clears the selection.
    item(&harness, 1).click();
    harness.run_ok();
    harness.state_mut().state.reloaded();
    harness.run_ok();
    assert!(harness.state().state.selected().is_empty());
}

// ----- Copy, long values (UX-105, UX-107) -----------------------------------------------------

#[test]
fn copies_write_the_tables_forms() {
    covers!(UI: "UX-105");
    let mut harness = mount(two_open());
    focus_tree(&mut harness, 4);
    press_with(&mut harness, Modifiers::SHIFT, Key::ArrowDown);
    press_with(&mut harness, Modifiers::COMMAND, Key::C);
    assert_eq!(copies(&harness).last().unwrap(), "Ada Lovelace\t12.5");
    press_with(&mut harness, Modifiers::COMMAND | Modifiers::SHIFT, Key::C);
    let typed = copies(&harness).last().unwrap().clone();
    assert!(typed.starts_with('['), "{typed}");
    assert!(typed.contains("\"name\""), "{typed}");
    assert!(typed.contains("\"total\""), "{typed}");
    // A record copies as all its fields.
    press(&mut harness, Key::Home);
    press(&mut harness, Key::Space);
    press_with(&mut harness, Modifiers::COMMAND, Key::C);
    let record = copies(&harness).last().unwrap().clone();
    assert!(record.contains("Ada Lovelace\t12.5"), "{record}");
    assert!(record.contains("London"), "{record}");
}

#[test]
fn a_long_value_is_cut_and_expands_from_the_menu() {
    covers!(UI: "UX-107");
    let long = "The quick brown fox jumps over the lazy dog. ".repeat(60);
    let mut view = View::new(vec![row("long", &[("text", string(&long))])]);
    view.state.expand(NodePath::row(0));
    let mut harness = mount(view);
    let value = item(&harness, 1).accesskit_node().value().unwrap();
    assert!(
        value.contains("2,700 characters") || value.contains("2700"),
        "{value}"
    );
    focus_tree(&mut harness, 1);
    press_with(&mut harness, Modifiers::SHIFT, Key::F10);
    harness.get_by_label("Expand value").click();
    harness.run_ok();
    assert!(has_text(&harness, "Expand value: text"));
    harness.get_by_label("Copy value").click();
    harness.run_ok();
    assert_eq!(copies(&harness).last().unwrap(), &long);
    press(&mut harness, Key::Escape);
    assert!(!has_text(&harness, "Expand value: text"));
}

// ----- Find (UX-108, UX-315) ------------------------------------------------------------------

#[test]
fn find_searches_every_loaded_node_closed_ones_too() {
    covers!(UI: "UX-108", "UX-315");
    let mut harness = mount(View::new(orders()));
    focus_tree(&mut harness, 0);
    press_with(&mut harness, Modifiers::COMMAND, Key::F);
    assert!(has_text(&harness, "Searches loaded content only"));
    harness.event(Event::Text(String::from("lond")));
    harness.run_ok();
    // The city is under a closed record and a closed map: found, and shown when stepped to.
    assert_eq!(harness.state().state.matches().len(), 1);
    assert!(has_text(&harness, "1 of 1"), "{}", everything(&harness));
    assert!(labels(&harness).contains(&String::from("city")));
    let focused = harness.state().state.focused().unwrap();
    assert_eq!(labels(&harness)[focused], "city");
    // Names are searched as well as values, and case is ignored unless asked.
    harness.state_mut().state.find.query = String::from("SKU");
    harness.run_ok();
    assert_eq!(harness.state().state.matches().len(), 2);
    harness
        .get_by_role_and_label(Role::CheckBox, "Match case")
        .click();
    harness.run_ok();
    assert!(has_text(&harness, "No matches"));
}

#[test]
fn pictures_of_the_find_bar_in_the_tree() {
    covers!(UI: "UX-108");
    take_pictures(
        "tree-find",
        || {
            let mut view = two_open();
            view.state.find.open();
            view.state.find.query = String::from("a");
            view
        },
        |harness| {
            harness.run_ok();
        },
    );
}

// ----- Pictures of values (UX-110) ------------------------------------------------------------

#[test]
fn pictures_of_every_kind_of_node() {
    covers!(UI: "UX-110", "UX-128");
    take_pictures(
        "tree-values",
        || {
            let mut rows = orders();
            rows[1].fields.insert(
                "at",
                Value::Timestamp(Timestamp::new(1_714_566_896, 789_012_000).unwrap()),
            );
            rows[1].fields.insert("note", string("שלום"));
            rows[1].fields.insert("nothing", Value::Null);
            let mut view = View::new(rows);
            view.state.expand(NodePath::row(0));
            view.state
                .expand(NodePath::row(0).with(Step::Field(String::from("items"))));
            view.state.expand(NodePath::row(1));
            view.state.select_rows(&[1]);
            view
        },
        |_| {},
    );
}

#[test]
fn data_values_in_the_tree_follow_the_data_face_setting() {
    covers!(UI: "UX-346");
    take_pictures(
        "tree-interface-face",
        || {
            let mut view = two_open();
            view.settings.data_font = firecraft_ui::data_views::settings::DataFont::Interface;
            view.settings.data_text_size = firecraft_ui::data_views::settings::DataTextSize::Large;
            view
        },
        |_| {},
    );
}
