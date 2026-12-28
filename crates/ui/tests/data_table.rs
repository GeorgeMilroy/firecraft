//! The data table, the card list and the find bar, driven as a person drives them: values of
//! every type in their cells (FS-023, FS-024, UX-102), selection and the keyboard (UX-104,
//! UX-105), sorting (UX-103, UX-202), the header's menu (UX-205), columns (UX-101, UX-106,
//! UX-200, UX-201, UX-203, FS-022), copy (UX-217) and paste (UX-206), **Expand value** (UX-107),
//! Find (UX-108), the card list (UX-043) and what assistive technology is told (UX-128).
//!
//! Every test mounts the table alone through the test rig; the clipboard is the rig's log of
//! what the interface asked to copy, never this machine's.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_model::firestore::{
    DatabaseName, DocumentPath, FieldPath, GeoPoint, Map, Reference, Timestamp, Value,
};
use firecraft_testkit::covers;
use firecraft_testkit::ui::keyboard::{press, press_with};
use firecraft_testkit::ui::{Mount, snapshot, snapshot_name, tree};
use firecraft_ui::appearance::ThemeChoice;
use firecraft_ui::data_views::settings::DataFace as _;
use firecraft_ui::data_views::{
    ColumnKey, DataRow, DisplaySettings, FieldAction, MetaValue, MetadataColumn, More, TableAction,
    TableInput, TableState, table,
};

/// Widths of the three size classes: Compact, Medium and wide.
const WIDTHS: [f32; 3] = [360.0, 800.0, 1280.0];
/// Tall enough for the toolbar, the find bar and a dozen rows.
const HEIGHT: f32 = 460.0;
/// Below this width a view is in the Compact class.
const COMPACT_BELOW: f32 = 600.0;

/// What the interface asked the clipboard to hold, frame after frame. The harness has no
/// clipboard; this machine's is never touched.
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

/// A view of rows: what its caller keeps, and what the table asked for.
struct View {
    state: TableState,
    rows: Vec<DataRow>,
    settings: DisplaySettings,
    more: More,
    count: Option<u64>,
    metadata: Vec<MetadataColumn>,
    compact: bool,
    editable: bool,
    requeryable: bool,
    this: DatabaseName,
    actions: Vec<TableAction>,
}

impl View {
    fn new(rows: Vec<DataRow>) -> Self {
        Self {
            state: TableState::new(None),
            rows,
            settings: DisplaySettings::default(),
            more: More::None,
            count: None,
            metadata: Vec::new(),
            compact: false,
            editable: false,
            requeryable: true,
            this: this(),
            actions: Vec::new(),
        }
    }
}

type Rig = Harness<'static, View>;

fn mount_view(view: View, mount: Mount) -> Rig {
    mount.build(view, |ui, view| {
        ui.ctx().add_plugin(CopyLog::default());
        let View {
            state,
            rows,
            settings,
            more,
            count,
            metadata,
            compact,
            editable,
            requeryable,
            this,
            actions,
        } = view;
        let input = TableInput {
            label: "Orders",
            rows,
            more: *more,
            count: *count,
            requeryable: *requeryable,
            editable: *editable,
            field_actions: true,
            metadata,
            card_fields: 4,
            compact: *compact,
            settings,
            this,
            system: None,
        };
        actions.extend(table(ui, "orders", state, &input));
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

fn path(text: &str) -> FieldPath {
    FieldPath::parse(text).unwrap()
}

fn field(name: &str) -> ColumnKey {
    ColumnKey::Field(path(name))
}

fn string(text: &str) -> Value {
    Value::String(text.to_owned())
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

fn map(entries: &[(&str, Value)]) -> Value {
    Value::Map(
        entries
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.clone()))
            .collect::<Map>(),
    )
}

/// Rows that hold every value type, an absent field, null and the empty string.
fn every_type() -> Vec<DataRow> {
    let reference = Reference {
        database: this(),
        path: DocumentPath::parse("customers/ada").unwrap(),
    };
    vec![
        row(
            "order-1",
            &[
                ("name", string("Ada Lovelace")),
                ("count", Value::Integer(1_234_567)),
                ("price", Value::Double(42.0)),
                ("paid", Value::Boolean(true)),
                (
                    "at",
                    Value::Timestamp(Timestamp::new(1_714_566_896, 789_012_000).unwrap()),
                ),
                ("note", Value::Null),
                ("data", Value::Bytes(vec![0xde, 0xad, 0xbe, 0xef])),
                ("customer", Value::Reference(reference)),
                (
                    "place",
                    Value::GeoPoint(GeoPoint {
                        latitude: 51.5,
                        longitude: -0.12,
                    }),
                ),
                ("tags", Value::Array(vec![string("new"), Value::Integer(2)])),
                (
                    "address",
                    map(&[("city", string("London")), ("zip", string("N1"))]),
                ),
                ("embedding", Value::Vector(vec![0.25, -1.0, 3.5])),
            ],
        ),
        row(
            "order-2",
            &[
                ("name", string("")),
                ("count", Value::Double(2.5)),
                ("price", Value::Integer(7)),
                ("note", string("שלום")),
                ("address", map(&[("city", string("Rome"))])),
            ],
        ),
        row(
            "order-3",
            &[
                ("name", string("Grace Hopper")),
                ("count", Value::Integer(-3)),
                ("paid", Value::Boolean(false)),
                ("note", string("https://example.com/order/3")),
                ("address", string("unknown")),
            ],
        ),
    ]
}

/// One row for each value type, with its value in the column `value`, and rows for an absent
/// field, the empty string, right-to-left text, a link and a value too long for its cell.
fn one_type_a_row() -> Vec<DataRow> {
    let mut rows = Vec::new();
    let mut add = |id: &str, value: Option<Value>| {
        let mut fields = vec![("kind", string(id))];
        if let Some(value) = value {
            fields.push(("value", value));
        }
        rows.push(row(id, &fields));
    };
    add("absent", None);
    add("null", Some(Value::Null));
    add("boolean", Some(Value::Boolean(true)));
    add("integer", Some(Value::Integer(-9_007_199_254_740_993)));
    add("double", Some(Value::Double(42.0)));
    add(
        "timestamp",
        Some(Value::Timestamp(
            Timestamp::new(1_714_566_896, 789_012_000).unwrap(),
        )),
    );
    add("string", Some(string("Ada Lovelace")));
    add("empty-string", Some(string("")));
    add("bytes", Some(Value::Bytes((0_u8..24).collect())));
    add(
        "reference",
        Some(Value::Reference(Reference {
            database: this(),
            path: DocumentPath::parse("customers/ada").unwrap(),
        })),
    );
    add(
        "geopoint",
        Some(Value::GeoPoint(GeoPoint {
            latitude: 51.5,
            longitude: -0.12,
        })),
    );
    add(
        "array",
        Some(Value::Array(vec![string("new"), Value::Integer(2)])),
    );
    add(
        "map",
        Some(map(&[("city", string("London")), ("zip", string("N1"))])),
    );
    add("vector", Some(Value::Vector(vec![0.25, -1.0, 3.5])));
    add("right-to-left", Some(string("שלום")));
    add("control", Some(string("a\u{202E}b")));
    add("link", Some(string("https://example.com/orders/3")));
    add(
        "long",
        Some(string(
            &"The quick brown fox jumps over the lazy dog. ".repeat(4),
        )),
    );
    rows
}

/// The node of the cell in column `column` (its header's name) of the row at `position`.
fn cell<'a>(harness: &'a Rig, position: usize, column: &str) -> egui_kittest::Node<'a> {
    harness
        .query_all_by_role(Role::Cell)
        .find(|node| {
            let node = node.accesskit_node();
            node.data().row_index() == Some(position) && node.label().as_deref() == Some(column)
        })
        .unwrap_or_else(|| panic!("the cell {column} of row {position}"))
}

fn cell_value(harness: &Rig, position: usize, column: &str) -> String {
    cell(harness, position, column)
        .accesskit_node()
        .value()
        .unwrap_or_default()
}

fn grid(harness: &Rig) -> egui_kittest::Node<'_> {
    harness.get_by_role_and_label(Role::Grid, "Orders")
}

/// Gives the grid the keyboard, as a click on its first cell does.
fn focus_grid(harness: &mut Rig) {
    harness.state_mut().state.focus_cell(0, 0);
    grid(harness).focus();
    harness.run_ok();
}

fn has_text(harness: &Rig, text: &str) -> bool {
    harness.root().children_recursive().any(|node| {
        let node = node.accesskit_node();
        [node.label(), node.value(), node.description()]
            .into_iter()
            .flatten()
            .any(|part| part.contains(text))
    })
}

fn click_label(harness: &mut Rig, label: &str) {
    harness.get_by_label(label).click();
    harness.run_ok();
}

fn take_pictures(subject: &str, build: impl Fn(f32) -> View, after: impl Fn(&mut Rig)) {
    take_tall_pictures(subject, HEIGHT, build, after);
}

fn take_tall_pictures(
    subject: &str,
    height: f32,
    build: impl Fn(f32) -> View,
    after: impl Fn(&mut Rig),
) {
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        for width in WIDTHS {
            let mount = Mount::new(width).height(height).theme(theme).still();
            let mut view = build(width);
            if width < COMPACT_BELOW {
                view.compact = true;
                view.state.show_as_table = true;
            }
            let mut harness = mount_view(view, mount);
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

// ----- Values (FS-023, FS-024, UX-102, UX-066, UX-128, UX-346) --------------------------------

#[test]
fn every_value_type_is_shown_with_its_type_and_named() {
    covers!(UI: "FS-023", "FS-024", "UX-102", "FS-026", "UX-066", "UX-128", "UX-346", "UX-204");
    // Wide enough for every column.
    let harness = mount_view(
        View::new(every_type()),
        Mount::new(4_000.0).height(HEIGHT).still(),
    );
    assert!(
        tree::problems(&harness).is_empty(),
        "{:#?}",
        tree::problems(&harness)
    );

    // Absent, null and the empty string are told apart, in words.
    assert_eq!(cell_value(&harness, 0, "note"), "null");
    assert_eq!(cell_value(&harness, 1, "name"), "empty string");
    assert_eq!(cell_value(&harness, 1, "paid"), "absent");
    assert_eq!(cell_value(&harness, 0, "price"), "42.0");
    // Each cell names its own type, which may differ down a column.
    let description = |position, column| {
        cell(&harness, position, column)
            .accesskit_node()
            .description()
            .unwrap_or_default()
    };
    assert!(description(0, "count").starts_with("Integer"));
    assert!(description(1, "count").starts_with("Double"));
    assert!(description(0, "note").starts_with("Null"));
    // Right-to-left text is marked as shown approximately, and says why.
    assert!(description(1, "note").contains("Shown approximately"));
    // A timestamp tells its UTC form.
    assert!(description(0, "at").contains("in UTC"));
    // Previews of maps and arrays are on by default.
    assert_eq!(cell_value(&harness, 0, "tags"), "[\"new\", 2]");

    // The grid tells how many rows are loaded and whether more may exist.
    let grid = grid(&harness);
    let node = grid.accesskit_node();
    assert_eq!(node.data().row_count(), Some(3));
    assert_eq!(node.description().as_deref(), Some("3 rows loaded"));
}

#[test]
fn the_grid_says_whether_more_rows_may_exist_and_the_count() {
    covers!(UI: "UX-128");
    let mut view = View::new(every_type());
    view.more = More::MayExist;
    view.count = Some(1_200);
    let harness = mount(view);
    let description = grid(&harness).accesskit_node().description().unwrap();
    assert!(description.contains("more may exist"), "{description}");
    assert!(
        description.contains("1200") || description.contains("1,200"),
        "{description}"
    );
    // Each visible row and cell says its position.
    let rows = harness.query_all_by_role(Role::Row).count();
    assert_eq!(rows, 3);
}

#[test]
fn pictures_of_every_value_type() {
    covers!(UI: "FS-024", "UX-102", "UX-346");
    take_tall_pictures(
        "data-table-values",
        720.0,
        |_| View::new(one_type_a_row()),
        |_| {},
    );
}

#[test]
fn previews_switch_off_from_the_toolbar() {
    covers!(UI: "UX-204");
    let mut harness = mount_view(
        View::new(every_type()),
        Mount::new(4_000.0).height(HEIGHT).still(),
    );
    click_label(&mut harness, "Previews");
    assert_eq!(cell_value(&harness, 0, "tags"), "2 items");
    assert_eq!(harness.state().state.previews, Some(false));
}

#[test]
fn data_values_use_the_monospace_face_unless_set_otherwise() {
    covers!(UI: "UX-346");
    let settings = DisplaySettings::default();
    assert_eq!(settings.data_font_id().family, egui::FontFamily::Monospace);
    take_pictures(
        "data-table-interface-face",
        |_| {
            let mut view = View::new(every_type());
            view.settings.data_font = firecraft_ui::data_views::settings::DataFont::Interface;
            view.settings.data_text_size = firecraft_ui::data_views::settings::DataTextSize::Large;
            view
        },
        |_| {},
    );
}

// ----- Expand value (UX-107) ------------------------------------------------------------------

fn wide_rows() -> Vec<DataRow> {
    let long = "The quick brown fox jumps over the lazy dog. ".repeat(60);
    vec![
        row("wide", &[("text", string(&long)), ("n", Value::Integer(1))]),
        row(
            "short",
            &[("text", string("short")), ("n", Value::Integer(2))],
        ),
    ]
}

#[test]
fn a_wide_value_is_cut_and_expands_from_the_keyboard() {
    covers!(UI: "UX-107");
    let mut harness = mount(View::new(wide_rows()));
    let value = cell_value(&harness, 0, "text");
    assert!(value.contains("cut short"), "{value}");
    assert!(value.contains("2700 characters in all"), "{value}");

    focus_grid_at(&mut harness, 0, 2);
    press_with(&mut harness, Modifiers::SHIFT, Key::F10);
    assert!(has_text(&harness, "Expand value"));
    harness.get_by_label("Expand value").focus();
    harness.run_ok();
    press(&mut harness, Key::Enter);
    assert!(has_text(&harness, "Expand value: text"));
    harness.get_by_label("Copy value").click();
    harness.run_ok();
    let copied = copies(&harness);
    assert_eq!(copied.last().map(String::len), Some(2_700));
    press(&mut harness, Key::Escape);
    assert!(!has_text(&harness, "Expand value: text"));
}

#[test]
fn pictures_of_a_wide_value_expanded() {
    covers!(UI: "UX-107");
    take_pictures(
        "data-table-expand",
        |_| View::new(wide_rows()),
        |harness| {
            focus_grid_at(harness, 0, 2);
            press_with(harness, Modifiers::SHIFT, Key::F10);
            harness.get_by_label("Expand value").click();
            harness.run_ok();
        },
    );
}

fn focus_grid_at(harness: &mut Rig, position: usize, column: usize) {
    harness.state_mut().state.focus_cell(position, column);
    grid(harness).focus();
    harness.run_ok();
}

// ----- Selection, the keyboard, copy and edit (UX-104, UX-105, UX-207) ------------------------

fn people() -> Vec<DataRow> {
    vec![
        row(
            "p1",
            &[("name", string("Ada")), ("age", Value::Integer(36))],
        ),
        row(
            "p2",
            &[("name", string("Grace")), ("age", Value::Integer(85))],
        ),
        row(
            "p3",
            &[("name", string("Alan")), ("age", Value::Integer(41))],
        ),
        row("p4", &[("name", string("tab\tin")), ("age", Value::Null)]),
    ]
}

#[test]
fn rows_select_and_copy_from_the_keyboard_alone() {
    covers!(UI: "UX-104", "UX-105");
    let mut harness = mount(View::new(people()));
    focus_grid(&mut harness);
    assert_eq!(harness.state().state.focused_cell(), Some((0, 0)));
    press(&mut harness, Key::ArrowRight);
    press_with(&mut harness, Modifiers::SHIFT, Key::ArrowDown);
    assert_eq!(harness.state().state.selected(), vec![0, 1]);
    press_with(&mut harness, Modifiers::SHIFT, Key::ArrowRight);
    press_with(&mut harness, Modifiers::COMMAND, Key::C);
    assert_eq!(copies(&harness).last().unwrap(), "36\tAda\n85\tGrace");

    // The copy-as-JSON shortcut writes Typed JSON, one map per row.
    press_with(&mut harness, Modifiers::COMMAND | Modifiers::SHIFT, Key::C);
    let typed = copies(&harness).last().unwrap().clone();
    assert!(typed.starts_with('['), "{typed}");
    assert!(typed.contains("\"name\""), "{typed}");

    // Home, End, Page Down and the ends of the grid.
    press(&mut harness, Key::Home);
    assert_eq!(harness.state().state.focused_cell(), Some((1, 0)));
    press(&mut harness, Key::End);
    assert_eq!(harness.state().state.focused_cell(), Some((1, 2)));
    press_with(&mut harness, Modifiers::COMMAND, Key::End);
    assert_eq!(harness.state().state.focused_cell(), Some((3, 2)));
    press(&mut harness, Key::PageUp);
    assert_eq!(
        harness.state().state.focused_cell().map(|cell| cell.0),
        Some(0)
    );

    // Select all loaded states the count; Space selects the focused row alone.
    press_with(&mut harness, Modifiers::COMMAND, Key::A);
    assert_eq!(harness.state().state.selected(), vec![0, 1, 2, 3]);
    assert!(has_text(&harness, "Selected all 4 loaded rows"));
    press(&mut harness, Key::Space);
    assert_eq!(harness.state().state.selected(), vec![0]);
}

#[test]
fn rows_select_with_clicks_singly_by_range_and_by_toggling() {
    covers!(UI: "UX-104");
    let mut harness = mount(View::new(people()));
    cell(&harness, 0, "name").click();
    harness.run_ok();
    assert_eq!(harness.state().state.selected(), vec![0]);
    cell(&harness, 2, "name").click_modifiers(Modifiers::SHIFT);
    harness.run_ok();
    assert_eq!(harness.state().state.selected(), vec![0, 1, 2]);
    cell(&harness, 1, "name").click_modifiers(Modifiers::COMMAND);
    harness.run_ok();
    assert_eq!(harness.state().state.selected(), vec![0, 2]);
}

#[test]
fn a_dragged_rectangle_selects_rows_and_escape_cancels_it() {
    covers!(UI: "UX-207");
    let mut harness = mount(View::new(people()));
    cell(&harness, 3, "age").click();
    harness.run_ok();
    let from = cell(&harness, 0, "name").rect().center();
    let to = cell(&harness, 2, "name").rect().center();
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
    assert_eq!(harness.state().state.selected(), vec![0, 1, 2]);
    harness.key_press(Key::Escape);
    harness.step();
    harness.event(Event::PointerButton {
        pos: to,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    harness.run_ok();
    assert_eq!(harness.state().state.selected(), vec![3]);
}

#[test]
fn loading_the_result_again_clears_the_selection() {
    covers!(UI: "UX-207");
    let mut harness = mount(View::new(people()));
    focus_grid(&mut harness);
    press_with(&mut harness, Modifiers::COMMAND, Key::A);
    assert_eq!(harness.state().state.selected().len(), 4);
    harness.state_mut().state.reloaded();
    harness.run_ok();
    assert!(harness.state().state.selected().is_empty());
}

#[test]
fn enter_starts_an_edit_and_escape_cancels_it() {
    covers!(UI: "UX-105", "FS-023");
    let mut view = View::new(people());
    view.editable = true;
    let mut harness = mount(view);
    focus_grid(&mut harness);
    press(&mut harness, Key::ArrowRight);
    press(&mut harness, Key::Enter);
    assert!(harness.state().actions.contains(&TableAction::StartEdit {
        row: 0,
        column: path("age"),
    }));
    assert!(harness.state().state.editing().is_some());
    press(&mut harness, Key::Escape);
    assert!(harness.state().actions.contains(&TableAction::CancelEdit));
    harness.state_mut().state.finish_edit();
    harness.run_ok();
    press(&mut harness, Key::F2);
    press_with(&mut harness, Modifiers::COMMAND, Key::S);
    assert!(harness.state().actions.contains(&TableAction::CommitEdit));
    // The identifier is not a value: Enter on it starts nothing.
    let mut view = View::new(people());
    view.editable = true;
    let mut harness = mount(view);
    focus_grid(&mut harness);
    press(&mut harness, Key::Enter);
    assert!(
        !harness
            .state()
            .actions
            .iter()
            .any(|action| matches!(action, TableAction::StartEdit { .. }))
    );
}

// ----- Paste (UX-206) -------------------------------------------------------------------------

#[test]
fn a_paste_is_parsed_by_each_cells_type() {
    covers!(UI: "UX-206", "FS-023");
    let mut view = View::new(people());
    view.editable = true;
    let mut harness = mount(view);
    focus_grid_at(&mut harness, 0, 1);
    harness.event(Event::Paste(String::from("50\n60\n")));
    harness.run_ok();
    let plan = harness
        .state()
        .actions
        .iter()
        .find_map(|action| match action {
            TableAction::Paste(plan) => Some(plan.clone()),
            _ => None,
        })
        .expect("a paste");
    assert_eq!(plan.cells.len(), 2);
    assert_eq!(plan.cells[0].after, Value::Integer(50));
    assert_eq!(plan.cells[1].target.row_id, "p2");
    assert_eq!(plan.cells[1].target.before, Some(Value::Integer(85)));
}

#[test]
fn a_paste_with_unparsed_cells_lists_them_and_applies_nothing() {
    covers!(UI: "UX-206");
    let mut view = View::new(people());
    view.editable = true;
    let mut harness = mount(view);
    focus_grid_at(&mut harness, 0, 1);
    harness.event(Event::Paste(String::from("fifty\n60")));
    harness.run_ok();
    assert!(
        !harness
            .state()
            .actions
            .iter()
            .any(|action| matches!(action, TableAction::Paste(_)))
    );
    let tree_text = everything(&harness);
    assert!(tree_text.contains("Nothing was pasted."), "{tree_text}");
    assert!(
        tree_text.contains("Row p1, field age: fifty is not of type Integer"),
        "{tree_text}"
    );
}

#[test]
fn a_paste_of_more_than_1000_cells_is_refused() {
    covers!(UI: "UX-206");
    let mut view = View::new(people());
    view.editable = true;
    let mut harness = mount(view);
    focus_grid_at(&mut harness, 0, 2);
    harness.event(Event::Paste(vec!["1"; 1_001].join("\n")));
    harness.run_ok();
    assert!(
        !harness
            .state()
            .actions
            .iter()
            .any(|action| matches!(action, TableAction::Paste(_)))
    );
    // How many there are is not known: splitting stops at the first cell too many.
    let tree_text = everything(&harness);
    assert!(
        tree_text.contains("more than the 1000 cells"),
        "{tree_text}"
    );
}

/// Every label, value and description in the tree, one per line.
fn everything(harness: &Rig) -> String {
    let mut text = String::new();
    for node in harness.root().children_recursive() {
        let node = node.accesskit_node();
        for part in [node.label(), node.value(), node.description()]
            .into_iter()
            .flatten()
        {
            text.push_str(&part);
            text.push('\n');
        }
    }
    text
}

// ----- Sorting (UX-103, UX-202) ---------------------------------------------------------------

fn header<'a>(harness: &'a Rig, name: &'a str) -> egui_kittest::Node<'a> {
    harness.get_by_role_and_label(Role::ColumnHeader, name)
}

fn cities() -> Vec<DataRow> {
    vec![
        row("10", &[("city", string("Oslo")), ("n", Value::Integer(2))]),
        row("2", &[("city", string("Rome")), ("n", Value::Integer(1))]),
        row("a", &[("city", string("Oslo")), ("n", Value::Double(1.5))]),
        row("b", &[("n", Value::Integer(9))]),
        row("c", &[("city", Value::Null), ("n", Value::Integer(0))]),
    ]
}

fn ids_in_view(harness: &Rig) -> Vec<String> {
    let mut rows = harness
        .query_all_by_role(Role::Row)
        .map(|node| {
            let node = node.accesskit_node();
            (node.data().row_index().unwrap(), node.label().unwrap())
        })
        .collect::<Vec<_>>();
    rows.sort();
    rows.into_iter().map(|(_, id)| id).collect()
}

#[test]
fn a_header_click_sorts_loaded_rows_and_says_so() {
    covers!(UI: "UX-103", "UX-202");
    let mut harness = mount(View::new(cities()));
    header(&harness, "city").click();
    harness.run_ok();
    // Absent first, then null, then strings by their bytes.
    assert_eq!(ids_in_view(&harness), vec!["b", "c", "10", "a", "2"]);
    assert!(has_text(&harness, "Sorted loaded rows"));
    // A row without the field first is FireCraft's own order, and the view says so.
    assert!(everything(&harness).contains("FireCraft"));
    // Shift adds a column to the sort.
    header(&harness, "n").click_modifiers(Modifiers::SHIFT);
    harness.run_ok();
    assert_eq!(harness.state().state.sort().len(), 2);
    assert_eq!(ids_in_view(&harness), vec!["b", "c", "a", "10", "2"]);
    let marks = header(&harness, "n")
        .accesskit_node()
        .description()
        .unwrap();
    assert_eq!(marks, "Sorted ascending, 2 in the sort");
    // A second click on the first column turns its direction.
    header(&harness, "city").click_modifiers(Modifiers::SHIFT);
    harness.run_ok();
    let marks = header(&harness, "city")
        .accesskit_node()
        .description()
        .unwrap();
    assert_eq!(marks, "Sorted descending, 1 in the sort");
    // Identifiers that hold only digits come first, by value.
    header(&harness, "ID").click();
    harness.run_ok();
    assert_eq!(ids_in_view(&harness), vec!["2", "10", "a", "b", "c"]);
}

#[test]
fn with_more_rows_a_header_click_asks_where_to_sort() {
    covers!(UI: "UX-103");
    let mut view = View::new(cities());
    view.more = More::MayExist;
    let mut harness = mount(view);
    header(&harness, "city").click();
    harness.run_ok();
    // Nothing is sorted without saying so.
    assert!(harness.state().state.sort().is_empty());
    assert!(has_text(&harness, "Sort loaded rows only"));
    assert!(has_text(&harness, "may need an index"));
    click_label(&mut harness, "Sort on the server");
    let asked = harness
        .state()
        .actions
        .iter()
        .find_map(|action| match action {
            TableAction::SortOnServer(keys) => Some(keys.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].column, field("city"));

    header(&harness, "n").click();
    harness.run_ok();
    click_label(&mut harness, "Sort loaded rows only");
    assert_eq!(harness.state().state.sort().len(), 1);
    assert!(has_text(&harness, "Loaded rows only"));
}

#[test]
fn pictures_of_a_sort_by_two_columns() {
    covers!(UI: "UX-202");
    take_pictures(
        "data-table-sort",
        |_| View::new(cities()),
        |harness| {
            header(harness, "city").click();
            harness.run_ok();
            header(harness, "n").click_modifiers(Modifiers::SHIFT);
            harness.run_ok();
        },
    );
}

// ----- The header's menu and the columns (UX-205, UX-101, UX-106, UX-200, UX-201) ------------

#[test]
fn the_header_menu_offers_every_column_action() {
    covers!(UI: "UX-205", "UX-101");
    let mut harness = mount(View::new(every_type()));
    header(&harness, "address").click_secondary();
    harness.run_ok();
    for label in [
        "Sort ascending",
        "Sort descending",
        "Filter by this column",
        "Hide column",
        "Pin column",
        "Move left",
        "Move right",
        "Split into nested fields",
        "Unsplit all",
        "Add a field…",
        "Rename field…",
        "Remove field…",
    ] {
        assert!(has_text(&harness, label), "{label}");
    }
    click_label(&mut harness, "Filter by this column");
    assert!(
        harness
            .state()
            .actions
            .contains(&TableAction::FilterByColumn {
                column: path("address"),
                in_query: true,
            })
    );
    assert!(has_text(&harness, "to the query builder"));

    // For a result that cannot be queried again, it is a local filter, and the view says so.
    let mut view = View::new(every_type());
    view.requeryable = false;
    let mut harness = mount_view(view, Mount::new(4_000.0).height(HEIGHT).still());
    header(&harness, "name").click_secondary();
    harness.run_ok();
    click_label(&mut harness, "Filter by this column");
    assert!(
        harness
            .state()
            .actions
            .contains(&TableAction::FilterByColumn {
                column: path("name"),
                in_query: false,
            })
    );
    assert!(has_text(&harness, "loaded rows only"));

    header(&harness, "name").click_secondary();
    harness.run_ok();
    click_label(&mut harness, "Remove field…");
    assert!(harness.state().actions.iter().any(|action| matches!(
        action,
        TableAction::Field {
            action: FieldAction::Remove,
            ..
        }
    )));
}

#[test]
fn columns_hide_pin_move_and_their_layout_is_handed_back() {
    covers!(UI: "UX-101", "UX-205");
    let mut harness = mount(View::new(people()));
    let shown = |harness: &Rig| {
        harness
            .state()
            .state
            .layout()
            .shown()
            .iter()
            .map(|column| column.key.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        shown(&harness),
        vec![ColumnKey::Id, field("age"), field("name")]
    );
    header(&harness, "name").click_secondary();
    harness.run_ok();
    click_label(&mut harness, "Move left");
    assert_eq!(
        shown(&harness),
        vec![ColumnKey::Id, field("name"), field("age")]
    );
    assert!(
        harness
            .state()
            .actions
            .iter()
            .any(|action| matches!(action, TableAction::LayoutChanged(_)))
    );
    header(&harness, "age").click_secondary();
    harness.run_ok();
    click_label(&mut harness, "Pin column");
    assert_eq!(
        shown(&harness),
        vec![ColumnKey::Id, field("age"), field("name")]
    );
    assert!(
        harness
            .state()
            .state
            .layout()
            .get(&field("age"))
            .unwrap()
            .pinned
    );
    header(&harness, "age").click_secondary();
    harness.run_ok();
    click_label(&mut harness, "Hide column");
    assert_eq!(shown(&harness), vec![ColumnKey::Id, field("name")]);

    // The identifier column can be unpinned but not hidden.
    header(&harness, "ID").click_secondary();
    harness.run_ok();
    assert!(has_text(
        &harness,
        "The identifier column cannot be hidden."
    ));
    click_label(&mut harness, "Unpin column");
    assert!(
        !harness
            .state()
            .state
            .layout()
            .get(&ColumnKey::Id)
            .unwrap()
            .pinned
    );

    // A remembered layout opens as it was left.
    let layout = harness.state().state.layout().clone();
    let mut view = View::new(people());
    view.state = TableState::new(Some(layout.clone()));
    let harness = mount(view);
    assert_eq!(harness.state().state.layout(), &layout);
    assert!(
        harness
            .query_by_role_and_label(Role::ColumnHeader, "age")
            .is_none()
    );
}

#[test]
fn a_map_column_splits_into_one_column_per_nested_field() {
    covers!(UI: "UX-106", "UX-205");
    let mut harness = mount(View::new(every_type()));
    header(&harness, "address").click_secondary();
    harness.run_ok();
    click_label(&mut harness, "Split into nested fields");
    assert!(
        harness
            .query_by_role_and_label(Role::ColumnHeader, "address")
            .is_none()
    );
    assert_eq!(cell_value(&harness, 0, "address.city"), "London");
    assert_eq!(cell_value(&harness, 1, "address.zip"), "absent");
    header(&harness, "address.city").click_secondary();
    harness.run_ok();
    click_label(&mut harness, "Unsplit column");
    assert!(
        harness
            .query_by_role_and_label(Role::ColumnHeader, "address")
            .is_some()
    );
}

#[test]
fn pictures_of_pinned_and_split_columns() {
    covers!(UI: "UX-101", "UX-106");
    take_pictures(
        "data-table-pinned-split",
        |_| {
            let mut view = View::new(every_type());
            let mut layout = firecraft_ui::data_views::ColumnLayout::automatic();
            for name in ["name", "address", "count"] {
                layout.ensure(field(name), false);
            }
            layout.set_pinned(&field("name"), true);
            layout.split(
                &field("address"),
                vec![path("address.city"), path("address.zip")],
            );
            view.state = TableState::new(Some(layout));
            view
        },
        |_| {},
    );
}

#[test]
fn the_column_chooser_adds_any_field_path_and_offers_metadata_hidden() {
    covers!(UI: "UX-200", "UX-203", "UX-101");
    let mut view = View::new(people());
    view.metadata = vec![MetadataColumn {
        key: String::from("updated"),
        label: String::from("Updated"),
        estimate: false,
    }];
    for row in &mut view.rows {
        row.metadata = vec![Some(MetaValue::NotKnown)];
    }
    let mut harness = mount(view);
    // Metadata columns are hidden by default.
    assert!(
        harness
            .query_by_role_and_label(Role::ColumnHeader, "Updated")
            .is_none()
    );
    click_label(&mut harness, "Columns");
    assert!(has_text(&harness, "Updated"));
    harness
        .get_by_label("Add a column for a field path")
        .focus();
    harness.run_ok();
    harness
        .get_by_label("Add a column for a field path")
        .type_text("address.`zip code`");
    harness.run_ok();
    click_label(&mut harness, "Add column");
    // No loaded row has it: every cell shows it absent.
    assert_eq!(cell_value(&harness, 0, "address.`zip code`"), "absent");
    // A malformed path is refused with the reason.
    harness
        .get_by_label("Add a column for a field path")
        .focus();
    harness.run_ok();
    harness
        .get_by_label("Add a column for a field path")
        .type_text("a..b");
    harness.run_ok();
    click_label(&mut harness, "Add column");
    assert!(has_text(&harness, "A segment is empty"));
    // Showing the metadata column from the chooser.
    harness
        .get_by_role_and_label(Role::CheckBox, "Updated")
        .click();
    harness.run_ok();
    press(&mut harness, Key::Escape);
    assert_eq!(cell_value(&harness, 0, "Updated"), "not known");
}

#[test]
fn widths_are_automatic_resizable_and_can_be_fixed() {
    covers!(UI: "UX-201");
    let mut harness = mount(View::new(wide_rows()));
    let width = |harness: &Rig, name: &str| header(harness, name).rect().width();
    let text = width(&harness, "text");
    let n = width(&harness, "n");
    assert!((64.0..=480.0).contains(&text), "{text}");
    assert!((64.0..=480.0).contains(&n), "{n}");
    assert!(text > n);
    // Dragging the right edge resizes the column.
    let edge = header(&harness, "n").rect().right_center() - egui::vec2(2.0, 0.0);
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
            edge + egui::vec2(10.0 * step as f32, 0.0),
        ));
        harness.step();
    }
    harness.event(Event::PointerButton {
        pos: edge + egui::vec2(50.0, 0.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    harness.run_ok();
    let resized = width(&harness, "n");
    assert!(resized > n + 20.0, "{n} to {resized}");
    assert!(
        harness
            .state()
            .state
            .layout()
            .get(&field("n"))
            .unwrap()
            .width
            .is_some()
    );
    // A double click on the edge gives the column its automatic width again.
    let edge = header(&harness, "n").rect().right_center() - egui::vec2(2.0, 0.0);
    harness.event(Event::PointerMoved(edge));
    harness.step();
    // The harness's frames are a quarter of a second apart, longer than a double click takes:
    // these four are 50 ms apart.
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
    assert_eq!(
        harness
            .state()
            .state
            .layout()
            .get(&field("n"))
            .unwrap()
            .width,
        None
    );
    assert!((width(&harness, "n") - n).abs() < 1.0);

    // With fixed widths on, every column without a width of its own has the set width.
    let mut view = View::new(wide_rows());
    view.settings.fixed_column_width = true;
    view.settings.column_width = 120.0;
    let harness = mount(view);
    assert!((width(&harness, "text") - 120.0).abs() < 1.0);
    assert!((width(&harness, "n") - 120.0).abs() < 1.0);
}

#[test]
fn columns_follow_the_first_appearance_of_each_field_and_stop_at_500() {
    covers!(UI: "FS-022");
    let harness = mount(View::new(vec![
        row("1", &[("b", Value::Null)]),
        row("2", &[("a", Value::Null), ("b", Value::Null)]),
    ]));
    let mut headers = harness
        .query_all_by_role(Role::ColumnHeader)
        .map(|node| {
            let node = node.accesskit_node();
            (node.data().column_index().unwrap(), node.label().unwrap())
        })
        .collect::<Vec<_>>();
    headers.sort();
    let names = headers
        .into_iter()
        .map(|(_, name)| name)
        .collect::<Vec<_>>();
    assert_eq!(names, vec!["ID", "b", "a"]);

    let wide = (0..520)
        .map(|index| (format!("f{index:03}"), Value::Null))
        .collect::<Map>();
    let harness = mount(View::new(vec![DataRow {
        mark: None,
        gone: None,
        id: String::from("wide"),
        fields: wide,
        metadata: Vec::new(),
    }]));
    assert!(has_text(
        &harness,
        "20 more fields are not shown as columns"
    ));
}

// ----- Copying columns (UX-217) ---------------------------------------------------------------

#[test]
fn columns_copy_as_csv_json_and_json_lines() {
    covers!(UI: "UX-217");
    let mut harness = mount(View::new(people()));
    focus_grid_at(&mut harness, 0, 2);
    press_with(&mut harness, Modifiers::COMMAND, Key::A);
    press_with(&mut harness, Modifiers::SHIFT, Key::F10);
    assert!(has_text(
        &harness,
        "Copy columns as CSV (does not preserve types)"
    ));
    click_label(
        &mut harness,
        "Copy columns as CSV (does not preserve types)",
    );
    assert_eq!(
        copies(&harness).last().unwrap(),
        "name\r\nAda\r\nGrace\r\nAlan\r\ntab\tin\r\n"
    );
    press_with(&mut harness, Modifiers::SHIFT, Key::F10);
    click_label(
        &mut harness,
        "Copy columns as JSON Lines (plain, does not preserve types)",
    );
    assert_eq!(
        copies(&harness).last().unwrap(),
        "\"Ada\"\n\"Grace\"\n\"Alan\"\n\"tab\\tin\""
    );
}

#[test]
fn unique_values_only_keeps_the_first_of_equal_rows() {
    covers!(UI: "UX-217");
    let mut harness = mount(View::new(cities()));
    focus_grid_at(&mut harness, 0, 1);
    press_with(&mut harness, Modifiers::COMMAND, Key::A);
    press_with(&mut harness, Modifiers::SHIFT, Key::F10);
    harness
        .get_by_role_and_label(Role::CheckBox, "Unique values only")
        .click();
    harness.run_ok();
    click_label(
        &mut harness,
        "Copy columns as JSON Lines (plain, does not preserve types)",
    );
    assert_eq!(copies(&harness).last().unwrap(), "\"Oslo\"\n\"Rome\"\nnull");
}

// ----- Find (UX-108, UX-315) ------------------------------------------------------------------

#[test]
fn find_searches_displayed_text_of_every_loaded_row() {
    covers!(UI: "UX-108", "UX-315");
    let rows = (0..200)
        .map(|index| {
            row(
                &format!("row{index:03}"),
                &[(
                    "name",
                    string(if index % 50 == 0 {
                        "Ada Lovelace"
                    } else {
                        "someone"
                    }),
                )],
            )
        })
        .collect();
    let mut harness = mount(View::new(rows));
    focus_grid(&mut harness);
    press_with(&mut harness, Modifiers::COMMAND, Key::F);
    assert!(has_text(&harness, "Searches loaded content only"));
    harness.event(Event::Text(String::from("ada")));
    harness.run_ok();
    // Rows scrolled out of sight are searched too; case is ignored.
    assert_eq!(harness.state().state.matches().len(), 4);
    assert!(has_text(&harness, "1 of 4"), "{}", everything(&harness));
    press(&mut harness, Key::Enter);
    assert!(has_text(&harness, "2 of 4"));
    assert_eq!(harness.state().state.focused_cell(), Some((50, 1)));
    press_with(&mut harness, Modifiers::SHIFT, Key::Enter);
    assert!(has_text(&harness, "1 of 4"));
    harness
        .get_by_role_and_label(Role::CheckBox, "Match case")
        .click();
    harness.run_ok();
    assert!(has_text(&harness, "No matches"));
    harness
        .get_by_role_and_label(Role::CheckBox, "Match case")
        .focus();
    harness.run_ok();
    press_with(&mut harness, Modifiers::SHIFT, Key::Tab);
    press(&mut harness, Key::Escape);
    assert!(!has_text(&harness, "Searches loaded content only"));
}

#[test]
fn find_searches_values_as_the_display_settings_write_them() {
    covers!(UI: "UX-108", "UX-212");
    let mut view = View::new(every_type());
    view.settings.number_grouping = true;
    view.settings.string_quotes = true;
    let mut harness = mount(view);
    // The cells draw what the settings say; the copy keeps the exact value.
    assert_eq!(cell_value(&harness, 0, "count"), "1,234,567");
    assert_eq!(cell_value(&harness, 2, "address"), "\"unknown\"");
    focus_grid_at(&mut harness, 0, 3);
    press_with(&mut harness, Modifiers::COMMAND, Key::C);
    assert_eq!(copies(&harness).last().unwrap(), "1234567");
    press(&mut harness, Key::Escape);
    focus_grid(&mut harness);
    press_with(&mut harness, Modifiers::COMMAND, Key::F);
    harness.event(Event::Text(String::from("1,234,567")));
    harness.run_ok();
    assert_eq!(harness.state().state.matches().len(), 1);
}

#[test]
fn pictures_of_the_find_bar_with_matches() {
    covers!(UI: "UX-108");
    take_pictures(
        "data-table-find",
        |_| View::new(cities()),
        |harness| {
            harness.state_mut().state.find.open();
            harness.state_mut().state.find.query = String::from("oslo");
            harness.run_ok();
        },
    );
}

// ----- The card list (UX-043) -----------------------------------------------------------------

#[test]
fn the_compact_class_shows_cards_and_switches_to_the_table() {
    covers!(UI: "UX-043");
    let mut view = View::new(every_type());
    view.compact = true;
    let mut harness = mount_view(view, Mount::new(360.0).height(HEIGHT).still());
    let list = harness.get_by_role(Role::List);
    assert_eq!(list.accesskit_node().label().as_deref(), Some("Orders"));
    assert_eq!(harness.query_all_by_role(Role::ListItem).count(), 3);
    assert!(harness.query_by_role(Role::Grid).is_none());
    assert!(
        tree::problems(&harness).is_empty(),
        "{:#?}",
        tree::problems(&harness)
    );
    click_label(&mut harness, "Show as table");
    assert!(harness.state().state.show_as_table);
    assert!(harness.query_by_role(Role::Grid).is_some());
    click_label(&mut harness, "Show as table");
    assert!(harness.query_by_role(Role::List).is_some());
}

#[test]
fn pictures_of_the_card_list() {
    covers!(UI: "UX-043");
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        let mount = Mount::new(360.0).height(HEIGHT).theme(theme).still();
        let mut view = View::new(every_type());
        view.compact = true;
        let harness = mount_view(view, mount);
        snapshot(&harness, &snapshot_name("data-cards", &mount)).unwrap();
    }
}

#[test]
fn one_copy_for_the_key_and_the_platforms_copy_event_together() {
    covers!(UI: "UX-105");
    let mut harness = mount(View::new(people()));
    focus_grid_at(&mut harness, 0, 2);
    // A platform sends `Mod+C` as the key and as its copy event in the same frame.
    let events = &mut harness.input_mut().events;
    events.push(Event::Key {
        key: Key::C,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    });
    events.push(Event::Copy);
    harness.run_ok();
    assert_eq!(copies(&harness), vec![String::from("Ada")]);
    // The copy event alone copies too, as the browser sends it.
    harness.event(Event::Copy);
    harness.run_ok();
    assert_eq!(copies(&harness).len(), 2);
}

#[test]
fn with_the_find_bar_open_enter_on_the_grid_still_edits() {
    covers!(UI: "UX-105", "UX-108");
    let mut view = View::new(people());
    view.editable = true;
    view.state.find.open();
    view.state.find.query = String::from("ada");
    let mut harness = mount(view);
    focus_grid_at(&mut harness, 0, 2);
    press(&mut harness, Key::Enter);
    assert!(harness.state().actions.contains(&TableAction::StartEdit {
        row: 0,
        column: path("name"),
    }));
}
