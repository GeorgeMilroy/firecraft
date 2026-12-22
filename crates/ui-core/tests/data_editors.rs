//! The typed editors' drafts (UX-113, FS-081 to FS-085, FS-029, FS-093, FS-094): what each type's
//! editor reads back as, the rules of nesting and of names, changes of type, and the size against
//! the edition's limit. The editors themselves are tested in `crates/ui/tests/data_editors.rs`.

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

use firecraft_model::firestore::{
    DatabaseName, DocumentPath, Edition, FieldPath, Kind, Map, Reference, Timestamp, Value,
};
use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_ui_core::data_views::diff::DiffPath;
use firecraft_ui_core::data_views::editor_ops::{Op, apply};
use firecraft_ui_core::data_views::editors::{
    Draft, Edited, Entry, Outcome, blank, map_value, may_add, retyped, size_report, type_changes,
};
use firecraft_ui_core::data_views::glyphs::KINDS;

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
fn a_draft_that_holds_a_value_not_edited_changes_no_type() {
    covers!("FS-094", "FS-085");
    let holder = Value::Map(map(&[
        ("list", Value::Array(vec![Value::Vector(vec![0.5])])),
        ("n", Value::Integer(1)),
    ]));
    let mut entries = vec![Entry {
        name: String::from("m"),
        draft: Draft::of(&holder, &this()),
    }];
    // The form offers no change of the holder's type.
    assert!(type_changes(&holder, &KINDS, &this()).is_empty());
    for at in [vec![0], vec![0, 0], vec![0, 0, 0]] {
        apply(
            &mut entries,
            Op::Replace(at, Draft::Null),
            &mut None,
            &this(),
        );
        assert_eq!(read(&entries[0].draft), Ok(holder.clone()));
    }
    // What stands beside it is edited as ever.
    apply(
        &mut entries,
        Op::Replace(vec![0, 1], Draft::Null),
        &mut None,
        &this(),
    );
    assert_ne!(read(&entries[0].draft), Ok(holder));
    // And the field that holds it can go: that writes no value (FS-084).
    apply(&mut entries, Op::Remove(vec![0, 0]), &mut None, &this());
    assert_eq!(
        read(&entries[0].draft),
        Ok(Value::Map(map(&[("n", Value::Null)])))
    );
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

#[test]
fn a_new_value_starts_with_nothing_that_was_not_typed() {
    covers!("FS-081");
    for kind in [Kind::Integer, Kind::Double, Kind::Timestamp, Kind::GeoPoint] {
        let draft = blank(kind, &this()).unwrap();
        assert_eq!(draft.kind(), kind);
        assert!(read(&draft).is_err(), "{kind:?}");
    }
    assert_eq!(read(&blank(Kind::String, &this()).unwrap()), Ok(text("")));
}

#[test]
fn a_value_being_written_keeps_its_value_or_its_text_in_another_type() {
    covers!("FS-081");
    let to = |draft: &Draft, kind| retyped(draft, kind, &this(), Edition::Standard).unwrap();
    let typed = |text: &str| Draft::String(text.to_owned());
    assert!(to(&typed("30"), Kind::Integer) == Draft::Integer("30".into()));
    assert_eq!(
        read(&to(&Draft::Integer("30".into()), Kind::Double)),
        Ok(Value::Double(30.0))
    );
    // What has no value there stays as it was typed, to be mended.
    assert!(to(&typed("soon"), Kind::Timestamp) == Draft::Timestamp("soon".into()));
    assert!(to(&Draft::Integer("12x".into()), Kind::String) == typed("12x"));
    // Nothing typed stays nothing, and is no zero.
    assert!(to(&typed(""), Kind::Integer) == Draft::Integer(String::new()));
    assert!(to(&Draft::Boolean(true), Kind::Integer) == Draft::Integer(String::new()));
}
