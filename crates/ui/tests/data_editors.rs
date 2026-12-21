//! The typed editors (UX-113, FS-081 to FS-085, FS-029, FS-093, FS-094): what each type's
//! editor reads back as, the rules of nesting and of names, changes of type, the size against
//! the edition's limit, and the editors of one value and of a document's fields mounted alone
//! through the test rig. An editor hands back the edited value and the changed field paths; it
//! builds no request.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a failed unwrap or assertion is how a test reports"
)]

#[path = "support/values.rs"]
mod values;

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_model::firestore::{
    DatabaseName, DocumentPath, Edition, FieldPath, Kind, Map, Reference, Timestamp, Value,
};
use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::ui::{Mount, fit_height, keyboard, snapshot, snapshot_name, tree};
use firecraft_ui::appearance::ThemeChoice;
use firecraft_ui::data_views::diff::DiffPath;
use firecraft_ui::data_views::editors::{
    Entry, Outcome, map_value, may_add, size_report, type_changes,
};
use firecraft_ui::data_views::glyphs::KINDS;
use firecraft_ui::data_views::{
    DisplaySettings, Draft, Edited, EditorContext, FieldsEditorAction, FieldsEditorInput,
    FieldsEditorState, ValueEditorAction, ValueEditorInput, ValueEditorState, fields_editor,
    value_editor,
};

fn this() -> DatabaseName {
    DatabaseName::new("demo-project", "(default)").unwrap()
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

fn read(draft: &Draft) -> Result<Value, String> {
    draft
        .value(&this(), Edition::Standard)
        .map_err(|error| error.message)
}

/// One value of every type FireCraft edits.
fn samples() -> Vec<Value> {
    vec![
        Value::Null,
        Value::Boolean(true),
        Value::Integer(i64::MIN),
        Value::Double(f64::NAN),
        Value::Double(-0.0),
        Value::Timestamp(Timestamp::new(1_714_566_896, 123_456_000).unwrap()),
        text("Oslo"),
        Value::Bytes(vec![0, 1, 254, 255]),
        Value::Reference(Reference {
            database: this(),
            path: DocumentPath::parse("customers/c1").unwrap(),
        }),
        Value::Reference(Reference {
            database: DatabaseName::new("demo-project", "other-db").unwrap(),
            path: DocumentPath::parse("customers/c1").unwrap(),
        }),
        Value::Reference(Reference {
            database: DatabaseName::new("other-project", "(default)").unwrap(),
            path: DocumentPath::parse("customers/c1").unwrap(),
        }),
        Value::GeoPoint(firecraft_model::firestore::GeoPoint {
            latitude: -90.0,
            longitude: 180.0,
        }),
        Value::Array(vec![Value::Integer(1), text("a")]),
        Value::Map(map(&[("a", Value::Integer(1))])),
    ]
}

// ----- What the editors read back as -----------------------------------------------------------

#[test]
fn every_type_has_an_editor_that_reads_back_its_value() {
    covers!("FS-081");
    for value in samples() {
        let draft = Draft::of(&value, &this());
        assert_eq!(draft.kind(), value.kind());
        assert_eq!(read(&draft), Ok(value.clone()), "{:?}", value.kind());
    }
    // Every type but the vector starts as a new, valid value.
    for kind in KINDS {
        let draft = Draft::new(kind, &this());
        if kind == Kind::Vector {
            assert!(draft.is_none());
        } else if kind == Kind::Reference {
            // An empty path is not yet a reference: the editor says so.
            assert!(read(&draft.unwrap()).is_err());
        } else {
            let value = read(&draft.unwrap()).unwrap();
            assert_eq!(value.kind(), kind);
        }
    }
}

#[test]
fn a_value_outside_its_range_is_refused_naming_the_range() {
    covers!("FS-081");
    let refused = read(&Draft::Integer("9223372036854775808".to_owned())).unwrap_err();
    assert!(
        refused.contains("9223372036854775807") || refused.contains("2⁶³"),
        "{refused}"
    );
    let refused = read(&Draft::Timestamp("10000-01-01T00:00:00Z".to_owned())).unwrap_err();
    assert!(!refused.is_empty());
    let refused = read(&Draft::GeoPoint {
        latitude: "90.5".to_owned(),
        longitude: "0".to_owned(),
    })
    .unwrap_err();
    assert!(refused.contains("90"), "{refused}");
    let refused = read(&Draft::Double("forty-two".to_owned())).unwrap_err();
    assert!(refused.starts_with("Enter a number"), "{refused}");
    // A time in any zone is read, and kept in UTC.
    let moment = read(&Draft::Timestamp("2024-05-01T14:34:56+02:00".to_owned())).unwrap();
    assert_eq!(
        moment,
        Value::Timestamp(Timestamp::new(1_714_566_896, 0).unwrap())
    );
}

#[test]
fn a_string_or_bytes_above_the_value_limit_is_refused_naming_the_limit() {
    covers!("FS-081", "FS-093");
    let limit = Edition::Standard.max_value_bytes();
    let at_limit = "x".repeat(usize::try_from(limit).unwrap());
    assert!(read(&Draft::String(at_limit.clone())).is_ok());
    let refused = read(&Draft::String(format!("{at_limit}x"))).unwrap_err();
    let digits = refused.replace([',', '\u{a0}', '\u{202f}', ' '], "");
    assert!(digits.contains(&limit.to_string()), "{refused}");
    // Enterprise allows more.
    assert!(
        Draft::String(format!("{at_limit}x"))
            .value(&this(), Edition::Enterprise)
            .is_ok()
    );
}

#[test]
fn integer_and_double_stay_apart() {
    covers!("FS-082");
    assert_eq!(
        read(&Draft::Double("42".to_owned())),
        Ok(Value::Double(42.0))
    );
    assert_eq!(
        read(&Draft::Integer("42".to_owned())),
        Ok(Value::Integer(42))
    );
    assert!(read(&Draft::Integer("42.0".to_owned())).is_err());
    // Read back as written: a whole double stays a double.
    assert_eq!(
        Draft::of(&Value::Double(42.0), &this()),
        Draft::Double("42".to_owned())
    );
}

#[test]
fn a_reference_to_another_database_needs_the_explicit_choice() {
    covers!("FS-081");
    let reference = |path: &str, other: bool, database: &str| Draft::Reference {
        path: path.to_owned(),
        other_database: other,
        database: database.to_owned(),
        project: None,
    };
    assert!(read(&reference("customers/c1", false, "")).is_ok());
    let other = read(&reference("customers/c1", true, "other-db")).unwrap();
    let Value::Reference(other) = other else {
        panic!("a reference");
    };
    assert_eq!(other.database.database(), "other-db");
    // The same database chosen as "another" is refused; so is a path that is not a document's.
    assert!(read(&reference("customers/c1", true, "(default)")).is_err());
    assert!(read(&reference("customers", false, "")).is_err());
}

#[test]
fn nesting_and_arrays_in_arrays_are_refused_with_the_reason() {
    covers!("FS-083");
    assert!(may_add(Kind::Map, 19, Kind::Map, Edition::Standard).is_ok());
    let deep = may_add(Kind::Map, 20, Kind::Array, Edition::Standard).unwrap_err();
    assert!(deep.contains("20 levels"), "{deep}");
    // A value that is not a container may still be added at the limit.
    assert!(may_add(Kind::Map, 20, Kind::String, Edition::Standard).is_ok());
    let inside = may_add(Kind::Array, 1, Kind::Array, Edition::Standard).unwrap_err();
    assert!(inside.contains("Standard"), "{inside}");
    assert!(may_add(Kind::Array, 1, Kind::Array, Edition::Enterprise).is_ok());
    assert!(may_add(Kind::Map, 1, Kind::Vector, Edition::Enterprise).is_err());
}

#[test]
fn a_name_used_twice_or_against_the_rules_is_refused() {
    covers!("FS-084");
    let entry = |name: &str| Entry {
        name: name.to_owned(),
        draft: Draft::Integer("1".to_owned()),
    };
    let twice = map_value(
        &[entry("a"), entry("a")],
        &this(),
        Edition::Standard,
        &DiffPath::default(),
    )
    .unwrap_err();
    assert_eq!(
        twice.message,
        "Another field of this map has the same name."
    );
    assert!(
        map_value(
            &[entry("__name__")],
            &this(),
            Edition::Standard,
            &DiffPath::default()
        )
        .is_err()
    );
    // Any name KC-482 allows is kept as it is.
    let fields = map_value(
        &[entry("a.b"), entry("`x`"), entry("ünï")],
        &this(),
        Edition::Standard,
        &DiffPath::default(),
    )
    .unwrap();
    assert_eq!(fields.len(), 3);
}

#[test]
fn a_change_of_type_is_exact_lossy_refused_or_not_listed() {
    covers!("FS-085");
    let changes = type_changes(&Value::Integer(2), &KINDS, &this());
    let outcome = |kind: Kind| {
        changes
            .iter()
            .find(|change| change.kind == kind)
            .map(|change| change.outcome.clone())
    };
    assert_eq!(
        outcome(Kind::Double),
        Some(Outcome::Exact(Value::Double(2.0)))
    );
    assert_eq!(outcome(Kind::String), Some(Outcome::Exact(text("2"))));
    assert_eq!(outcome(Kind::Null), Some(Outcome::Lossy(Value::Null)));
    // What FS-085 does not offer is not listed.
    assert_eq!(outcome(Kind::GeoPoint), None);
    assert_eq!(outcome(Kind::Vector), None);
    // A refusal says why.
    let from_text = type_changes(&text("forty-two"), &[Kind::Integer], &this());
    let [change] = from_text.as_slice() else {
        panic!("one change");
    };
    let Outcome::Refused(reason) = &change.outcome else {
        panic!("refused");
    };
    assert!(!reason.is_empty());
}

#[test]
fn the_size_is_warned_of_from_90_percent_and_refused_above_the_limit() {
    covers!("FS-093", "FS-028");
    let limit = Edition::Standard.max_document_bytes();
    let below = size_report(limit * 89 / 100, Edition::Standard);
    assert!(!below.warn && !below.over);
    let near = size_report((limit * 9).div_ceil(10), Edition::Standard);
    assert!(near.warn && !near.over);
    assert_eq!(near.percent(), 90);
    let over = size_report(limit + 1, Edition::Standard);
    assert!(over.warn && over.over);
    assert!(!size_report(limit + 1, Edition::Enterprise).warn);
}

#[test]
fn a_value_firecraft_does_not_edit_is_carried_as_it_was_read() {
    covers!("FS-094");
    let vector = Value::Vector(vec![0.5, 1.5]);
    let reserved = Value::Map(map(&[("__key__", text("k"))]));
    for value in [vector, reserved] {
        let draft = Draft::of(&value, &this());
        assert!(matches!(draft, Draft::ReadOnly(_)));
        assert_eq!(read(&draft), Ok(value));
    }
}

#[test]
fn an_edit_hands_back_the_fields_and_the_paths_it_changed() {
    covers!("FS-084", "FS-086");
    let opened = map(&[
        ("status", text("open")),
        ("address", Value::Map(map(&[("city", text("Oslo"))]))),
        ("note", text("door")),
    ]);
    let mut fields = opened.clone();
    fields.insert("status".to_owned(), text("shipped"));
    fields.insert(
        "address".to_owned(),
        Value::Map(map(&[("city", text("Bergen"))])),
    );
    fields.remove("note");
    let edited = Edited::of(&opened, fields.clone()).unwrap();
    assert_eq!(edited.fields, fields);
    let mask = edited
        .mask
        .iter()
        .map(FieldPath::format)
        .collect::<Vec<_>>();
    assert_eq!(mask, ["address.city", "note", "status"]);
    assert!(Edited::of(&opened, opened.clone()).is_none());
}

#[test]
fn no_debug_form_shows_the_data_it_holds() {
    covers!("SEC-091");
    use firecraft_ui::data_views::diff::{diff_fields, diff_lines};
    use firecraft_ui::data_views::json::{EditContext, check};
    use firecraft_ui::data_views::{DiffState, JsonEditorAction, JsonEditorState};
    let secret = "held-secret";
    let fields = map(&[(secret, text(secret))]);
    let opened = map(&[(secret, Value::Integer(1))]);
    let path = DocumentPath::parse("orders/o1").unwrap();
    let checked = check(
        &format!("{{\"{secret}\": {{\"$int\": \"{secret}\"}}}}"),
        &EditContext {
            edition: Edition::Standard,
            this: &this(),
            path: &path,
            opened: &opened,
        },
    );
    assert!(!checked.problems.is_empty());
    let forms = [
        format!("{:?}", Draft::of(&text(secret), &this())),
        format!("{:?}", FieldsEditorState::open(&fields, &this())),
        format!("{:?}", ValueEditorState::open(&text(secret), &this())),
        format!("{:?}", Edited::of(&opened, fields.clone())),
        format!("{:?}", diff_fields(Some(&opened), Some(&fields))),
        format!("{:?}", diff_lines(secret, "other")),
        format!("{:?}", DiffState::records(Some(&opened), Some(&fields))),
        format!("{:?}", DiffState::texts(secret, "other")),
        format!("{checked:?}"),
        format!(
            "{:?}",
            JsonEditorAction::OpenLink(format!("https://example.com/{secret}"))
        ),
        format!(
            "{:?}",
            map_value(
                &[Entry {
                    name: secret.to_owned(),
                    draft: Draft::Integer(secret.to_owned())
                }],
                &this(),
                Edition::Standard,
                &DiffPath::default(),
            )
        ),
    ];
    for form in forms {
        assert!(!form.contains(secret), "{form}");
    }
    // The editor's state has no Debug form at all; its text is the data.
    let _ = JsonEditorState::open(&fields, &this());
}

proptest! {
    #![proptest_config(config(256))]

    /// What an editor shows for a value reads back to the same value (JOB-040's equality).
    #[test]
    fn what_an_editor_shows_reads_back_to_the_same_value(value in values::value(3)) {
        covers!(P: "FS-085");
        let this = values::this_database();
        let draft = Draft::of(&value, &this);
        prop_assert_eq!(draft.kind(), value.kind());
        prop_assert_eq!(draft.value(&this, Edition::Enterprise).ok(), Some(value));
    }
}

// ----- The editor of one value -----------------------------------------------------------------

/// Widths of the three size classes: Compact, Medium and wide.
const WIDTHS: [f32; 3] = [360.0, 800.0, 1280.0];
const HEIGHT: f32 = 720.0;

/// The one visible node of `label`: a disabled control has a hidden twin.
fn visible<'h, State>(harness: &'h Harness<'_, State>, label: &str) -> egui_kittest::Node<'h> {
    let label = label.to_owned();
    harness
        .query_all_by(move |node| {
            !node.is_hidden() && node.label().as_deref() == Some(label.as_str())
        })
        .next()
        .unwrap_or_else(|| panic!("no visible node of that label"))
}

fn disabled<State>(harness: &Harness<'_, State>, label: &str) -> Option<String> {
    let node = visible(harness, label);
    let node = node.accesskit_node();
    node.is_disabled()
        .then(|| node.description().unwrap_or_default())
}

/// What the live regions say.
fn statuses<State>(harness: &Harness<'_, State>) -> Vec<String> {
    harness
        .query_all_by_role(Role::Status)
        .map(|node| {
            let node = node.accesskit_node();
            node.label().or_else(|| node.value()).unwrap_or_default()
        })
        .collect()
}

struct One {
    state: ValueEditorState,
    actions: Vec<ValueEditorAction>,
}

type OneRig = Harness<'static, One>;

fn mount_value(value: &Value, mount: Mount) -> OneRig {
    let settings = DisplaySettings::default();
    let this = this();
    let one = One {
        state: ValueEditorState::open(value, &this),
        actions: Vec::new(),
    };
    mount.build(one, move |ui, one| {
        let input = ValueEditorInput {
            label: "count",
            level: 1,
            parent: Kind::Map,
            cx: EditorContext {
                edition: Edition::Standard,
                settings: &settings,
                this: &this,
                system: None,
            },
        };
        let actions = value_editor(ui, "value", &mut one.state, &input);
        one.actions.extend(actions);
    })
}

fn input_of<'h, State>(harness: &'h Harness<'_, State>, label: &str) -> egui_kittest::Node<'h> {
    visible(harness, label)
}

#[test]
fn the_editor_of_a_value_prevents_an_invalid_value_and_commits_a_valid_one() {
    covers!(UI: "UX-113", "FS-081");
    let mut harness = mount_value(&Value::Integer(2), Mount::new(800.0).height(HEIGHT).still());
    assert!(
        tree::problems(&harness).is_empty(),
        "{:#?}",
        tree::problems(&harness)
    );
    // The type is said beside the value.
    assert!(harness.query_by_label("Integer").is_some());
    let field = input_of(&harness, "count: Integer");
    field.focus();
    harness.run_ok();
    keyboard::press_with(&mut harness, Modifiers::COMMAND, Key::A);
    harness.event(egui::Event::Text(String::from("two")));
    harness.run_ok();
    harness.run_ok();
    let why = disabled(&harness, "Done").expect("Done is off");
    assert!(why.starts_with("Enter a whole number"), "{why}");
    keyboard::press_with(&mut harness, Modifiers::COMMAND, Key::S);
    assert!(harness.state().actions.is_empty());
    // A valid value commits, from the keyboard too.
    keyboard::press_with(&mut harness, Modifiers::COMMAND, Key::A);
    harness.event(egui::Event::Text(String::from("-42")));
    harness.run_ok();
    keyboard::press_with(&mut harness, Modifiers::COMMAND, Key::S);
    assert_eq!(
        harness.state().actions,
        vec![ValueEditorAction::Commit(Value::Integer(-42))]
    );
    keyboard::press(&mut harness, Key::Escape);
    assert_eq!(
        harness.state().actions.last(),
        Some(&ValueEditorAction::Cancel)
    );
}

#[test]
fn typing_42_into_a_double_keeps_a_double() {
    covers!(UI: "FS-082", "UX-113");
    let mut harness = mount_value(
        &Value::Double(0.5),
        Mount::new(800.0).height(HEIGHT).still(),
    );
    input_of(&harness, "count: Double").focus();
    harness.run_ok();
    keyboard::press_with(&mut harness, Modifiers::COMMAND, Key::A);
    harness.event(egui::Event::Text(String::from("42")));
    harness.run_ok();
    visible(&harness, "Done").click();
    harness.run_ok();
    assert_eq!(
        harness.state().actions,
        vec![ValueEditorAction::Commit(Value::Double(42.0))]
    );
}

#[test]
fn changing_the_type_is_a_separate_action_that_shows_the_result_and_asks_for_a_loss() {
    covers!(UI: "FS-085", "UX-113");
    let mut harness = mount_value(
        &Value::Double(2.5),
        Mount::new(800.0).height(HEIGHT).still(),
    );
    visible(&harness, "Change type").click();
    harness.run_ok();
    assert!(
        tree::problems(&harness).is_empty(),
        "{:#?}",
        tree::problems(&harness)
    );
    // Integer: 2.5 loses its fraction, so the change waits for the loss to be accepted.
    harness.get_by_label("Integer").click();
    harness.run_ok();
    assert!(harness.query_by_label("Becomes: 2").is_some());
    let why = disabled(&harness, "Apply new type").expect("waits for the confirmation");
    assert_eq!(why, "Confirm the loss first.");
    visible(
        &harness,
        "I accept that this change loses part of the value.",
    )
    .click();
    harness.run_ok();
    visible(&harness, "Apply new type").click();
    harness.run_ok();
    assert_eq!(harness.state().state.draft, Draft::Integer("2".to_owned()));
    // String: exact, applied at once.
    visible(&harness, "Change type").click();
    harness.run_ok();
    harness.get_by_label("String").click();
    harness.run_ok();
    assert!(disabled(&harness, "Apply new type").is_none());
    visible(&harness, "Apply new type").click();
    harness.run_ok();
    assert_eq!(harness.state().state.draft, Draft::String("2".to_owned()));
}

#[test]
fn a_vector_is_shown_read_only_with_the_reason() {
    covers!(UI: "FS-094");
    let harness = mount_value(
        &Value::Vector(vec![0.5, 1.5]),
        Mount::new(800.0).height(HEIGHT).still(),
    );
    assert!(
        tree::problems(&harness).is_empty(),
        "{:#?}",
        tree::problems(&harness)
    );
    assert!(
        harness
            .query_by_label("FireCraft does not edit a vector yet; it is kept as it was read.")
            .is_some()
    );
    assert!(harness.query_by_label("Change type").is_none());
}

// ----- The form of a document's fields ---------------------------------------------------------

struct Form {
    state: FieldsEditorState,
    opened: Map,
    edition: Edition,
    actions: Vec<FieldsEditorAction>,
}

type FormRig = Harness<'static, Form>;

fn mount_form(opened: Map, edition: Edition, mount: Mount) -> FormRig {
    let settings = DisplaySettings::default();
    let this = this();
    let path = DocumentPath::parse("orders/o1").unwrap();
    let form = Form {
        state: FieldsEditorState::open(&opened, &this),
        opened,
        edition,
        actions: Vec::new(),
    };
    mount.build(form, move |ui, form| {
        let input = FieldsEditorInput {
            label: "Fields of orders/o1",
            path: &path,
            create_time: None,
            update_time: None,
            opened: &form.opened,
            cx: EditorContext {
                edition: form.edition,
                settings: &settings,
                this: &this,
                system: None,
            },
        };
        let actions = fields_editor(ui, "form", &mut form.state, &input);
        form.actions.extend(actions);
    })
}

fn order() -> Map {
    map(&[
        ("status", text("open")),
        ("count", Value::Integer(2)),
        (
            "placed",
            Value::Timestamp(Timestamp::new(1_714_566_896, 0).unwrap()),
        ),
        ("address", Value::Map(map(&[("city", text("Oslo"))]))),
        ("tags", Value::Array(vec![text("new"), text("gift")])),
        ("embedding", Value::Vector(vec![0.5, 1.5])),
    ])
}

/// The form, in a window as tall as it is, so every control is in view.
fn form(width: f32) -> FormRig {
    let mut harness = mount_form(
        order(),
        Edition::Standard,
        Mount::new(width).height(HEIGHT).still(),
    );
    fit_height(&mut harness);
    harness
}

/// The item `label` of the open menu.
fn menu_item<'h, State>(harness: &'h Harness<'_, State>, label: &str) -> egui_kittest::Node<'h> {
    let label = label.to_owned();
    harness
        .query_all_by(move |node| {
            node.role() == Role::MenuItem && node.label().as_deref() == Some(label.as_str())
        })
        .next()
        .unwrap_or_else(|| panic!("no menu item of that label"))
}

fn names(harness: &FormRig) -> Vec<String> {
    harness
        .state()
        .state
        .entries()
        .iter()
        .map(|entry| entry.name.clone())
        .collect()
}

fn save(harness: &mut FormRig) -> Option<Edited> {
    fit_height(harness);
    visible(harness, "Save").click();
    harness.run_ok();
    match harness.state().actions.last() {
        Some(FieldsEditorAction::Save(edited)) => Some(edited.clone()),
        _ => None,
    }
}

#[test]
fn a_field_is_added_renamed_and_removed_and_the_save_names_them() {
    covers!(UI: "FS-084", "UX-113");
    let mut harness = form(1280.0);
    assert!(
        tree::problems(&harness).is_empty(),
        "{:#?}",
        tree::problems(&harness)
    );
    let why = disabled(&harness, "Save").expect("nothing to save yet");
    assert_eq!(why, "Nothing has changed.");

    // Add a string field and name it; the menu opens below the form, so the window grows.
    let size = harness.ctx.content_rect().size();
    harness.set_size(size + egui::Vec2::new(0.0, HEIGHT));
    harness.run_ok();
    // The document's own Add field is the last: each map has one.
    harness
        .query_all_by(|node| !node.is_hidden() && node.label().as_deref() == Some("Add field"))
        .last()
        .unwrap()
        .click();
    harness.run_ok();
    menu_item(&harness, "String").click();
    harness.run_ok();
    harness.run_ok();
    let added = names(&harness).len();
    assert_eq!(added, order().len() + 1);
    visible(&harness, &format!("Name of field {added}")).focus();
    harness.run_ok();
    harness.event(egui::Event::Text(String::from("note")));
    harness.run_ok();
    // Rename `count` to `quantity`: its name is the second field's.
    visible(&harness, "Name of field 2").focus();
    harness.run_ok();
    keyboard::press_with(&mut harness, Modifiers::COMMAND, Key::A);
    harness.event(egui::Event::Text(String::from("quantity")));
    harness.run_ok();
    // Remove `status`.
    let status = names(&harness)
        .iter()
        .position(|name| name == "status")
        .unwrap();
    harness.state_mut().state.entries_mut().remove(status);
    harness.run_ok();

    let names_now = names(&harness);
    let edited = save(&mut harness)
        .unwrap_or_else(|| panic!("{names_now:?} {:?}", disabled(&harness, "Save")));
    let mask = edited
        .mask
        .iter()
        .map(FieldPath::format)
        .collect::<Vec<_>>();
    assert_eq!(mask, ["count", "note", "quantity", "status"]);
    assert_eq!(edited.fields.get("note"), Some(&text("")));
    assert_eq!(edited.fields.get("quantity"), Some(&Value::Integer(2)));
}

#[test]
fn the_remove_button_takes_a_field_away() {
    covers!(UI: "FS-084");
    let mut harness = form(1280.0);
    let before = names(&harness);
    harness
        .query_all_by(|node| !node.is_hidden() && node.label().as_deref() == Some("Remove field"))
        .find(|node| !node.accesskit_node().is_disabled())
        .unwrap()
        .click();
    harness.run_ok();
    assert_eq!(names(&harness).len(), before.len() - 1);
}

#[test]
fn a_name_used_twice_is_refused_until_the_replacement_is_confirmed() {
    covers!(UI: "FS-084");
    let mut harness = form(1280.0);
    // Rename `count` onto `status`.
    let count = names(&harness)
        .iter()
        .position(|name| name == "count")
        .unwrap();
    harness.state_mut().state.entries_mut()[count].name = "status".to_owned();
    harness.run_ok();
    harness.run_ok();
    let why = disabled(&harness, "Save").expect("refused");
    assert!(why.contains("same name"), "{why}");
    harness
        .query_all_by(|node| {
            !node.is_hidden()
                && node.label().as_deref() == Some("Replace the other field of this name")
        })
        .next()
        .unwrap()
        .click();
    harness.run_ok();
    assert_eq!(
        names(&harness)
            .iter()
            .filter(|name| *name == "status")
            .count(),
        1
    );
    assert!(save(&mut harness).is_some());
}

#[test]
fn array_items_are_added_anywhere_reordered_and_removed() {
    covers!(UI: "FS-084", "FS-081");
    let mut harness = form(1280.0);
    let tags = || {
        move |harness: &FormRig| -> Vec<Value> {
            let entry = harness
                .state()
                .state
                .entries()
                .iter()
                .find(|entry| entry.name == "tags")
                .unwrap()
                .clone();
            let Value::Array(items) = entry.draft.value(&this(), Edition::Standard).unwrap() else {
                panic!("an array");
            };
            items
        }
    };
    let tags = tags();
    // The first item cannot move up, and says why.
    let ups = harness
        .query_all_by(|node| !node.is_hidden() && node.label().as_deref() == Some("Move up"))
        .map(|node| node.accesskit_node().is_disabled())
        .collect::<Vec<_>>();
    assert_eq!(ups, [true, false]);
    // Move "gift" up.
    harness
        .query_all_by(|node| !node.is_hidden() && node.label().as_deref() == Some("Move up"))
        .nth(1)
        .unwrap()
        .click();
    harness.run_ok();
    assert_eq!(tags(&harness), [text("gift"), text("new")]);
    // Insert a null before the second item.
    harness
        .query_all_by(|node| {
            !node.is_hidden() && node.label().as_deref() == Some("Insert item before")
        })
        .nth(1)
        .unwrap()
        .click();
    harness.run_ok();
    menu_item(&harness, "Null").click();
    harness.run_ok();
    assert_eq!(tags(&harness), [text("gift"), Value::Null, text("new")]);
    // An array inside it is not allowed on Standard, and the menu says why.
    visible(&harness, "Add item").click();
    harness.run_ok();
    let array = harness
        .query_all_by(|node| {
            node.role() == Role::MenuItem && node.label().as_deref() == Some("Array")
        })
        .next()
        .unwrap();
    assert!(array.accesskit_node().is_disabled());
    harness.key_press(Key::Escape);
    harness.run_ok();
    // Remove the first.
    harness
        .query_all_by(|node| !node.is_hidden() && node.label().as_deref() == Some("Remove item"))
        .next()
        .unwrap()
        .click();
    harness.run_ok();
    assert_eq!(tags(&harness), [Value::Null, text("new")]);
}

#[test]
fn a_value_firecraft_does_not_edit_cannot_be_removed_and_says_why() {
    covers!(UI: "FS-094");
    let harness = form(1280.0);
    let refused = harness
        .query_all_by(|node| {
            !node.is_hidden()
                && node.is_disabled()
                && node.label().as_deref() == Some("Remove field")
        })
        .map(|node| node.accesskit_node().description().unwrap_or_default())
        .collect::<Vec<_>>();
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(refused[0].contains("does not edit"), "{refused:?}");
}

#[test]
fn a_broken_rule_is_said_at_its_field() {
    covers!(UI: "UX-113", "FS-029");
    let mut harness = form(1280.0);
    harness.state_mut().state.entries_mut()[0].name = "__secret__".to_owned();
    harness.run_ok();
    harness.run_ok();
    let field = visible(&harness, "Name of field 1");
    assert!(field.accesskit_node().data().invalid().is_some());
    assert!(disabled(&harness, "Save").is_some());
}

#[test]
fn a_document_near_its_limit_is_warned_of_with_its_size_and_the_limit() {
    covers!(UI: "FS-029");
    let limit = Edition::Standard.max_value_bytes();
    let big = "x".repeat(usize::try_from(limit * 95 / 100).unwrap());
    let harness = mount_form(
        map(&[("blob", Value::String(big))]),
        Edition::Standard,
        Mount::new(1280.0).height(HEIGHT).still(),
    );
    let said = statuses(&harness);
    assert!(
        said.iter().any(|status| status.contains("1,048,576")
            || status.contains("1048576")
            || status.contains("1 MiB")),
        "{said:?}"
    );
}

// ----- Pictures --------------------------------------------------------------------------------

fn form_pictures(subject: &str, after: impl Fn(&mut FormRig)) {
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        for width in WIDTHS {
            let mount_at = Mount::new(width).height(HEIGHT).theme(theme).still();
            let mut harness = mount_form(order(), Edition::Standard, mount_at);
            after(&mut harness);
            harness.run_ok();
            fit_height(&mut harness);
            assert!(
                tree::problems(&harness).is_empty(),
                "{:#?}",
                tree::problems(&harness)
            );
            snapshot(&harness, &snapshot_name(subject, &mount_at)).unwrap();
        }
    }
}

fn value_pictures(subject: &str, value: &Value, after: impl Fn(&mut OneRig)) {
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        for width in WIDTHS {
            let mount_at = Mount::new(width).height(HEIGHT).theme(theme).still();
            let mut harness = mount_value(value, mount_at);
            after(&mut harness);
            harness.run_ok();
            assert!(
                tree::problems(&harness).is_empty(),
                "{:#?}",
                tree::problems(&harness)
            );
            snapshot(&harness, &snapshot_name(subject, &mount_at)).unwrap();
        }
    }
}

#[test]
fn pictures_of_the_form() {
    covers!(UI: "UX-113", "FS-094");
    form_pictures("data-editors-form", |_| {});
}

#[test]
fn pictures_of_the_form_with_problems() {
    covers!(UI: "UX-113", "FS-084");
    form_pictures("data-editors-form-problems", |harness| {
        let entries = harness.state_mut().state.entries_mut();
        entries[0].name = "__secret__".to_owned();
        let count = entries
            .iter()
            .position(|entry| entry.name == "count")
            .unwrap();
        entries[count].name = "status".to_owned();
    });
}

#[test]
fn pictures_of_a_change_of_type() {
    covers!(UI: "FS-085");
    value_pictures("data-editors-type-change", &Value::Double(2.5), |harness| {
        visible(harness, "Change type").click();
        harness.run_ok();
        harness.get_by_label("Integer").click();
        harness.run_ok();
    });
}

#[test]
fn pictures_of_a_timestamp_and_a_reference() {
    covers!(UI: "FS-081");
    value_pictures(
        "data-editors-timestamp",
        &Value::Timestamp(Timestamp::new(1_714_566_896, 123_456_000).unwrap()),
        |_| {},
    );
    value_pictures(
        "data-editors-geopoint-invalid",
        &Value::GeoPoint(firecraft_model::firestore::GeoPoint {
            latitude: 59.9,
            longitude: 10.7,
        }),
        |harness| {
            if let Draft::GeoPoint { latitude, .. } = &mut harness.state_mut().state.draft {
                *latitude = "91".to_owned();
            }
        },
    );
}
