//! The table sorts loaded rows by the model's order (UX-202, UX-103): in either direction, the
//! rows it shows come in the order the model's own sort gives the same documents, a row that
//! lacks the field first.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_model::firestore::query::{Direction, SortColumn, SortKey, sort_documents};
use firecraft_model::firestore::{DatabaseName, Document, DocumentPath, FieldPath, Map, Value};
use firecraft_testkit::covers;
use firecraft_testkit::ui::Mount;
use firecraft_ui::data_views::{DataRow, DisplaySettings, More, TableInput, TableState, table};

fn this() -> DatabaseName {
    DatabaseName::new("demo-project", "(default)").unwrap()
}

/// Rows lacking the field, holding null, and holding strings and numbers, some equal.
fn fields() -> Vec<(&'static str, Option<Value>)> {
    vec![
        ("10", Some(Value::String(String::from("Oslo")))),
        ("2", Some(Value::String(String::from("Rome")))),
        ("a", Some(Value::String(String::from("Oslo")))),
        ("b", None),
        ("c", Some(Value::Null)),
        ("d", Some(Value::Integer(3))),
        ("e", None),
    ]
}

fn rows() -> Vec<DataRow> {
    fields()
        .into_iter()
        .map(|(id, value)| DataRow {
            mark: None,
            gone: None,
            id: id.to_owned(),
            fields: value
                .map(|value| (String::from("city"), value))
                .into_iter()
                .collect::<Map>(),
            metadata: Vec::new(),
        })
        .collect()
}

/// The model's sort of the same documents.
fn model_order(direction: Direction) -> Vec<String> {
    let mut documents: Vec<Document> = fields()
        .into_iter()
        .map(|(id, value)| Document {
            path: DocumentPath::parse(&format!("places/{id}")).unwrap(),
            fields: value
                .map(|value| (String::from("city"), value))
                .into_iter()
                .collect::<Map>(),
            create_time: None,
            update_time: None,
        })
        .collect();
    let keys = [SortKey {
        column: SortColumn::Field(FieldPath::parse("city").unwrap()),
        direction,
    }];
    sort_documents(&mut documents, &keys, &this());
    documents
        .iter()
        .map(|document| document.path.id().to_owned())
        .collect()
}

type Rig = Harness<'static, (TableState, Vec<DataRow>)>;

fn mount() -> Rig {
    let settings = DisplaySettings::default();
    let this = this();
    Mount::new(1280.0).height(460.0).still().build(
        (TableState::new(None), rows()),
        move |ui, (state, rows)| {
            let input = TableInput {
                label: "Places",
                rows,
                more: More::None,
                count: None,
                requeryable: true,
                editable: false,
                field_actions: true,
                metadata: &[],
                card_fields: 4,
                compact: false,
                settings: &settings,
                this: &this,
                system: None,
            };
            let _ = table(ui, "places", state, &input);
        },
    )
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

fn sort_mark(harness: &Rig) -> String {
    harness
        .get_by_role_and_label(Role::ColumnHeader, "city")
        .accesskit_node()
        .description()
        .unwrap_or_default()
}

#[test]
fn the_table_sorts_as_the_model_does_in_either_direction() {
    covers!(UI: "UX-202", "UX-103");
    let mut harness = mount();
    harness
        .get_by_role_and_label(Role::ColumnHeader, "city")
        .click();
    harness.run_ok();
    assert!(sort_mark(&harness).starts_with("Sorted ascending"));
    let ascending = ids_in_view(&harness);
    assert_eq!(ascending, model_order(Direction::Ascending));
    assert_eq!(ascending[..2], ["b", "e"]);
    harness
        .get_by_role_and_label(Role::ColumnHeader, "city")
        .click();
    harness.run_ok();
    assert!(sort_mark(&harness).starts_with("Sorted descending"));
    let descending = ids_in_view(&harness);
    assert_eq!(descending, model_order(Direction::Descending));
    // Rows lacking the field come first in this direction too; null comes last.
    assert_eq!(descending[..2], ["b", "e"]);
    assert_eq!(descending.last().map(String::as_str), Some("c"));
}
