//! A paste over a value FireCraft does not edit (UX-206, FS-094): a cell holding a vector, or a
//! map with a reserved name, takes no pasted value whatever the text. It is listed with the
//! values that did not parse, with that reason, and nothing is applied.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use egui::Event;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_model::firestore::{DatabaseName, FieldPath, Kind, Map, Value};
use firecraft_model::json::Style;
use firecraft_model::typed_json::write_value;
use firecraft_testkit::covers;
use firecraft_testkit::ui::Mount;
use firecraft_ui::data_views::paste::{self, PasteError, PasteTarget, Refusal};
use firecraft_ui::data_views::table::CellPlace;
use firecraft_ui::data_views::{
    DataRow, DisplaySettings, More, TableAction, TableInput, TableState, table,
};

fn this() -> DatabaseName {
    DatabaseName::new("demo-project", "(default)").unwrap()
}

/// A map with a reserved name, which FireCraft carries unchanged.
fn reserved_map() -> Value {
    Value::Map(
        [(String::from("__kind__"), Value::String(String::from("x")))]
            .into_iter()
            .collect::<Map>(),
    )
}

fn target(row: usize, before: Option<Value>) -> PasteTarget {
    PasteTarget {
        row,
        row_id: format!("e{row}"),
        column: FieldPath::parse("embedding").unwrap(),
        before,
        place: CellPlace::Open,
    }
}

#[test]
fn a_cell_holding_a_value_not_edited_takes_no_pasted_value() {
    covers!("UX-206", "FS-094");
    let this = this();
    let cells = vec![
        // A vector, with text that reads as a vector and text that does not.
        (
            String::from("[1.0, 2.0]"),
            target(0, Some(Value::Vector(vec![0.5]))),
        ),
        (String::from("7"), target(1, Some(Value::Vector(vec![0.5])))),
        // A map with a reserved name, with text that reads as a plain map.
        (String::from("{\"a\": 1}"), target(2, Some(reserved_map()))),
        // A value that is edited, and parses: not applied either, since the paste is refused.
        (String::from("8"), target(3, Some(Value::Integer(5)))),
    ];
    let Err(PasteError::Unparsed(refused)) = paste::parse_cells(cells, Kind::String, &this) else {
        panic!("the paste is refused");
    };
    let rows: Vec<(usize, Refusal)> = refused
        .iter()
        .map(|cell| (cell.target.row, cell.reason))
        .collect();
    assert_eq!(
        rows,
        [
            (0, Refusal::NotEdited),
            (1, Refusal::NotEdited),
            (2, Refusal::NotEdited),
        ]
    );
}

#[test]
fn a_text_that_reads_as_a_value_not_edited_is_refused_in_an_absent_cell() {
    covers!("UX-206", "FS-094");
    let this = this();
    // A vector and a map with a reserved name, written as Typed JSON writes them.
    for (value, kind) in [
        (Value::Vector(vec![1.0, 2.0]), Kind::Vector),
        (reserved_map(), Kind::Map),
    ] {
        let text = write_value(&value, &this, Style::Compact);
        let cells = vec![(text, target(0, None))];
        let Err(PasteError::Unparsed(refused)) = paste::parse_cells(cells, kind, &this) else {
            panic!("the paste is refused");
        };
        assert_eq!(refused[0].reason, Refusal::NotEdited);
    }
    // A text that is not of the type stays refused for that reason.
    let cells = vec![(String::from("x"), target(0, Some(Value::Integer(1))))];
    let Err(PasteError::Unparsed(refused)) = paste::parse_cells(cells, Kind::String, &this) else {
        panic!("the paste is refused");
    };
    assert_eq!(refused[0].reason, Refusal::NotOfType);
}

struct View {
    state: TableState,
    rows: Vec<DataRow>,
    settings: DisplaySettings,
    editable: bool,
    this: DatabaseName,
    actions: Vec<TableAction>,
}

type Rig = Harness<'static, View>;

fn mount(rows: Vec<DataRow>) -> Rig {
    mount_editable(rows, true)
}

fn mount_editable(rows: Vec<DataRow>, editable: bool) -> Rig {
    let view = View {
        state: TableState::new(None),
        rows,
        settings: DisplaySettings::default(),
        editable,
        this: this(),
        actions: Vec::new(),
    };
    Mount::new(1280.0)
        .height(460.0)
        .still()
        .build(view, |ui, view| {
            let input = TableInput {
                label: "Embeddings",
                rows: &view.rows,
                more: More::None,
                count: None,
                requeryable: true,
                editable: view.editable,
                field_actions: true,
                metadata: &[],
                card_fields: 4,
                compact: false,
                settings: &view.settings,
                this: &view.this,
                system: None,
            };
            let asked = table(ui, "embeddings", &mut view.state, &input);
            view.actions.extend(asked);
        })
}

fn row(id: &str, value: Value) -> DataRow {
    field_row(id, "embedding", value)
}

fn field_row(id: &str, name: &str, value: Value) -> DataRow {
    DataRow {
        mark: None,
        gone: None,
        id: id.to_owned(),
        fields: [(name.to_owned(), value)].into_iter().collect(),
        metadata: Vec::new(),
    }
}

fn focus_grid_at(harness: &mut Rig, position: usize, column: usize) {
    harness.state_mut().state.focus_cell(position, column);
    harness
        .get_by_role_and_label(Role::Grid, "Embeddings")
        .focus();
    harness.run_ok();
}

fn pastes(harness: &Rig) -> Vec<&TableAction> {
    harness
        .state()
        .actions
        .iter()
        .filter(|action| matches!(action, TableAction::Paste(_)))
        .collect()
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
        .join("\n")
}

#[test]
fn the_table_lists_a_paste_over_a_value_not_edited_and_applies_nothing() {
    covers!(UI: "UX-206", "FS-094");
    let mut harness = mount(vec![
        row("e1", Value::Vector(vec![0.5, 1.5])),
        row("e2", reserved_map()),
        row("e3", Value::Integer(5)),
    ]);
    harness.state_mut().state.focus_cell(0, 1);
    harness
        .get_by_role_and_label(Role::Grid, "Embeddings")
        .focus();
    harness.run_ok();
    harness.event(Event::Paste(String::from("[1.0, 2.0]\n{\"a\": 1}\n8")));
    harness.run_ok();
    assert!(
        !harness
            .state()
            .actions
            .iter()
            .any(|action| matches!(action, TableAction::Paste(_))),
        "nothing is applied"
    );
    let said = everything(&harness);
    assert!(said.contains("2 pasted values cannot be applied"), "{said}");
    assert!(said.contains("Nothing was pasted."), "{said}");
    for id in ["e1", "e2"] {
        assert!(
            said.contains(&format!(
                "Row {id}, field embedding: holds a value FireCraft does not edit"
            )),
            "{said}"
        );
    }
    assert!(!said.contains("Row e3"), "{said}");
}

#[test]
fn a_paste_into_a_result_that_cannot_be_edited_plans_nothing_and_says_why() {
    covers!(UI: "UX-206", "UX-105");
    let mut harness = mount_editable(
        vec![
            field_row("p1", "age", Value::Integer(36)),
            field_row("p2", "age", Value::Integer(85)),
        ],
        false,
    );
    focus_grid_at(&mut harness, 0, 1);
    harness.event(Event::Paste(String::from("50")));
    harness.run_ok();
    assert!(pastes(&harness).is_empty(), "{:?}", pastes(&harness));
    let said = everything(&harness);
    assert!(
        said.contains("This view's values cannot be edited, so nothing was pasted."),
        "{said}"
    );
}

#[test]
fn a_paste_over_a_map_with_a_reserved_name_is_listed_and_applies_nothing() {
    covers!(UI: "UX-206", "FS-094");
    let mut harness = mount(vec![
        field_row("p1", "tag", Value::String(String::from("a"))),
        field_row("p2", "tag", reserved_map()),
    ]);
    focus_grid_at(&mut harness, 0, 1);
    harness.event(Event::Paste(String::from("x\ny")));
    harness.run_ok();
    assert!(pastes(&harness).is_empty(), "{:?}", pastes(&harness));
    let said = everything(&harness);
    assert!(
        said.contains("Row p2, field tag: holds a value FireCraft does not edit"),
        "{said}"
    );
    assert!(said.contains("Nothing was pasted."), "{said}");
}

#[test]
fn a_block_that_does_not_fit_is_refused_with_both_sizes() {
    covers!(UI: "UX-206");
    let mut harness = mount(vec![
        field_row("p1", "n", Value::Integer(1)),
        field_row("p2", "n", Value::Integer(2)),
    ]);
    focus_grid_at(&mut harness, 1, 1);
    harness.event(Event::Paste(String::from("5\t6\n7\t8\n9\t10")));
    harness.run_ok();
    assert!(pastes(&harness).is_empty(), "{:?}", pastes(&harness));
    let said = everything(&harness);
    assert!(
        said.contains(
            "The pasted block is 3 rows by 2 columns, but from the focused cell there are 1 rows \
             and 1 columns. Nothing was pasted."
        ),
        "{said}"
    );
}
