//! The checks of Typed JSON text (UX-112, FS-027, FS-086, FS-094), as pure functions. The view and
//! the editor are tested in `crates/ui/tests/data_json.rs`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use firecraft_model::firestore::{
    DatabaseName, DocumentPath, Edition, Map, Reference, Timestamp, Value,
};
use firecraft_model::must_escape;
use firecraft_testkit::covers;
use firecraft_ui_core::data_views::json::{EditContext, check, fields_text, inert_json};

fn this() -> DatabaseName {
    DatabaseName::new("demo-project", "(default)").unwrap()
}

fn document() -> DocumentPath {
    DocumentPath::parse("orders/o1").unwrap()
}

fn map(fields: &[(&str, Value)]) -> Map {
    fields
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

fn placed() -> Timestamp {
    Timestamp::new(1_714_566_896, 0).unwrap()
}

/// An order: a string, an integer, a timestamp, a reference, a link, a nested map and an array.
fn order() -> Map {
    map(&[
        ("status", text("open")),
        ("count", Value::Integer(2)),
        ("placed", Value::Timestamp(placed())),
        (
            "customer",
            Value::Reference(Reference {
                database: this(),
                path: DocumentPath::parse("customers/c1").unwrap(),
            }),
        ),
        ("site", text("https://example.com/orders/o1")),
        (
            "address",
            Value::Map(map(&[("city", text("Oslo")), ("zip", text("0150"))])),
        ),
        ("tags", Value::Array(vec![text("new"), text("gift")])),
    ])
}

/// A vector, which FireCraft does not edit (FS-094).
fn with_vector() -> Map {
    let mut fields = order();
    fields.insert("embedding".to_owned(), Value::Vector(vec![0.5, 1.5]));
    fields
}

fn check_against(text: &str, opened: &Map) -> firecraft_ui_core::data_views::json::Checked {
    let this = this();
    let path = document();
    check(
        text,
        &EditContext {
            edition: Edition::Standard,
            this: &this,
            path: &path,
            opened,
        },
    )
}

#[test]
fn typed_json_as_written_reads_back_as_the_same_fields() {
    covers!("FS-086", "JOB-040");
    let fields = order();
    let written = fields_text(&fields, &this());
    let checked = check_against(&written, &fields);
    assert!(checked.is_valid(), "{:?}", checked.problems);
    assert_eq!(checked.fields, Some(fields));
    assert!(checked.size.is_some());
}

#[test]
fn text_that_is_not_json_is_refused_at_its_place() {
    covers!("FS-086");
    let broken = "{\n  \"status\": \"open\",\n  \"count\": ,\n}";
    let checked = check_against(broken, &order());
    assert!(!checked.is_valid());
    assert!(checked.fields.is_none());
    let first = &checked.problems[0];
    let at = first.at.expect("a JSON error has a place");
    assert_eq!(at.line, 3, "{at:?}");
    assert!(
        first.said().starts_with("Line 3, column "),
        "{}",
        first.said()
    );
}

#[test]
fn a_typed_json_error_is_placed_at_its_value() {
    covers!("FS-086");
    let text = "{\n  \"status\": \"open\",\n  \"placed\": {\"$timestamp\": \"yesterday\"}\n}";
    let checked = check_against(text, &order());
    assert!(!checked.is_valid());
    let at = checked.problems[0].at.expect("the bad value is found");
    assert_eq!(at.line, 3, "{at:?}");
}

#[test]
fn a_document_that_is_not_one_object_is_refused() {
    covers!("FS-086");
    let checked = check_against("[1, 2]", &order());
    assert!(!checked.is_valid());
    assert_eq!(checked.problems[0].at.map(|at| at.line), Some(1));
}

#[test]
fn a_write_rule_broken_is_said_at_its_field() {
    covers!("FS-086", "FS-093");
    let text = "{\n  \"status\": \"open\",\n  \"__secret__\": 1\n}";
    let checked = check_against(text, &order());
    assert!(!checked.is_valid());
    let problem = checked
        .problems
        .iter()
        .find(|problem| problem.field.as_deref() == Some("__secret__"))
        .expect("the reserved name is a problem at its field");
    assert_eq!(problem.at.map(|at| at.line), Some(3));
}

#[test]
fn a_change_to_a_value_firecraft_does_not_edit_is_refused() {
    covers!("FS-094", "FS-086");
    let opened = with_vector();
    // Unchanged, the vector is kept as it was read.
    let written = fields_text(&opened, &this());
    assert!(check_against(&written, &opened).is_valid());
    // Changed, the text is refused at the vector, saying why.
    let mut changed = opened.clone();
    changed.insert("embedding".to_owned(), Value::Vector(vec![0.5, 2.5]));
    let text = fields_text(&changed, &this());
    let checked = check_against(&text, &opened);
    assert!(!checked.is_valid());
    let problem = &checked.problems[0];
    assert_eq!(problem.field.as_deref(), Some("embedding"));
    assert!(
        problem.message.contains("does not edit"),
        "{}",
        problem.message
    );
    assert!(problem.at.is_some());
    // Removed, too.
    let mut removed = opened.clone();
    removed.remove("embedding");
    assert!(!check_against(&fields_text(&removed, &this()), &opened).is_valid());
}

#[test]
fn invisible_characters_in_strings_are_written_as_escapes() {
    covers!("SEC-030");
    let fields = map(&[("note", text("left\u{202e}right\u{200b}"))]);
    let written = fields_text(&fields, &this());
    assert!(
        !written
            .chars()
            .any(|character| character != '\n' && must_escape(character)),
        "{written:?}"
    );
    assert!(
        written.contains("\\u202e") || written.contains("\\u202E"),
        "{written}"
    );
    // The escapes read back as the characters.
    assert_eq!(check_against(&written, &fields).fields, Some(fields));
    // Outside a string nothing is changed: the model refuses it there.
    assert_eq!(inert_json("{}"), "{}");
}
