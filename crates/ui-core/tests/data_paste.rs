//! What a paste may change (UX-206, FS-094): a copy pasted back changes nothing at any depth, a
//! part whose text did not change keeps its value, a cell that holds a value FireCraft does not
//! edit takes none, and a block that does not fit is refused whole. What a copy writes is checked
//! beside it (UX-105, UX-217, SEC-062).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a failed unwrap or assertion is how a test reports"
)]

#[path = "support/values.rs"]
mod values;

use firecraft_model::firestore::{
    DatabaseName, DocumentPath, FieldPath, Kind, Map, Reference, Timestamp, Value,
};
use firecraft_model::json::{Limits, Style};
use firecraft_model::typed_json::{read_value, write_value};
use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, hostile_text};
use firecraft_ui_core::data_views::copy::{self, Copied};
use firecraft_ui_core::data_views::layout::ColumnKey;
use firecraft_ui_core::data_views::paste::{self, BlockSize, PasteError, PastedCell, Refusal};
use firecraft_ui_core::data_views::rows::{CellPlace, DataRow, cell_place, owned_value};
use firecraft_ui_core::tokens::data::{PASTE_BYTES, PASTE_CELLS};

fn this() -> DatabaseName {
    DatabaseName::new("demo-project", "(default)").unwrap()
}

fn map(entries: &[(&str, Value)]) -> Map {
    entries
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

fn string(text: &str) -> Value {
    Value::String(text.to_owned())
}

fn moment() -> Value {
    Value::Timestamp(Timestamp::new(1_714_566_896, 789_012_000).unwrap())
}

/// A map with a reserved name, which FireCraft carries unchanged.
fn reserved_map() -> Value {
    Value::Map(map(&[("__key__", string("k"))]))
}

fn row(fields: Map) -> DataRow {
    DataRow {
        mark: None,
        gone: None,
        id: String::from("r"),
        fields,
        metadata: Vec::new(),
    }
}

fn columns(paths: &[&str]) -> Vec<ColumnKey> {
    paths
        .iter()
        .map(|path| ColumnKey::Field(FieldPath::parse(path).unwrap()))
        .collect()
}

/// What a copy of every cell writes.
fn copied(rows: &[DataRow], columns: &[ColumnKey]) -> String {
    let cells = Copied {
        headers: columns.iter().map(|_| String::from("c")).collect(),
        rows: rows
            .iter()
            .map(|row| {
                columns
                    .iter()
                    .map(|key| owned_value(row, key, &[]))
                    .collect()
            })
            .collect(),
    };
    copy::tab_separated(&cells, &this())
}

/// `text` pasted at the first cell, cells without a value as strings.
fn pasted(
    text: &str,
    rows: &[DataRow],
    columns: &[ColumnKey],
) -> Result<Vec<PastedCell>, PasteError> {
    let order: Vec<usize> = (0..rows.len()).collect();
    let laid = paste::lay_out(
        paste::split_tab_separated(text),
        (0, 0),
        &order,
        columns,
        rows,
    )?;
    paste::parse_cells(laid.cells, Kind::String, &this())
}

/// `text` pasted over a field that holds `before`.
fn over(before: &Value, text: &str) -> Result<Value, Refusal> {
    let rows = [row(map(&[("f", before.clone())]))];
    // One cell whatever it holds, so the text is not split.
    let laid = paste::lay_out(
        vec![vec![text.to_owned()]],
        (0, 0),
        &[0],
        &columns(&["f"]),
        &rows,
    )
    .unwrap();
    match paste::parse_cells(laid.cells, Kind::String, &this()) {
        Ok(cells) => Ok(cells[0].after.clone()),
        Err(PasteError::Unparsed(refused)) => Err(refused[0].reason),
        Err(other) => panic!("{other:?}"),
    }
}

/// The exact value, zeros' signs included.
fn exact(value: &Value) -> String {
    write_value(value, &this(), Style::Compact)
}

#[test]
fn an_edited_part_of_a_pasted_map_changes_alone() {
    covers!("UX-206");
    let before = Value::Map(map(&[
        ("at", moment()),
        ("count", Value::Integer(1)),
        ("raw", Value::Bytes(vec![0, 255])),
        ("whole", Value::Double(2.0)),
        (
            "items",
            Value::Array(vec![
                moment(),
                Value::Reference(Reference {
                    database: this(),
                    path: DocumentPath::parse("a/b").unwrap(),
                }),
            ]),
        ),
    ]));
    let text = copy::cell_text(Some(&before), &this());
    let edited = text.replace("\"count\":1", "\"count\":5");
    assert_ne!(text, edited);
    let Value::Map(mut expected) = before.clone() else {
        panic!("a map")
    };
    expected.insert(String::from("count"), Value::Integer(5));
    assert_eq!(over(&before, &edited), Ok(Value::Map(expected)));
}

#[test]
fn a_value_not_edited_is_found_at_any_depth_and_around_the_cell() {
    covers!("UX-206", "FS-094");
    for inner in [Value::Vector(vec![1.0]), reserved_map()] {
        let holder = Value::Map(map(&[
            ("list", Value::Array(vec![Value::Null, inner.clone()])),
            ("n", Value::Integer(1)),
        ]));
        // Whatever the text: changed, equal, or no text of the type at all.
        let same = copy::cell_text(Some(&holder), &this());
        for text in ["{\"n\":2}", same.as_str(), "x", ""] {
            assert_eq!(over(&holder, text), Err(Refusal::NotEdited), "{text}");
        }
        // Nor does a text bring one, at any depth.
        let plain = Value::Map(map(&[("n", Value::Integer(1))]));
        assert_eq!(over(&plain, &exact(&holder)), Err(Refusal::NotEdited));
    }
    let fields = map(&[
        ("kept", reserved_map()),
        ("vector", Value::Vector(vec![1.0])),
        ("scalar", Value::Integer(1)),
        ("open", Value::Map(map(&[("n", Value::Integer(1))]))),
    ]);
    for (path, place) in [
        ("kept", CellPlace::NotEdited),
        ("kept.other", CellPlace::NotEdited),
        ("kept.__key__", CellPlace::NotEdited),
        ("absent.__key__", CellPlace::NotEdited),
        ("vector.x", CellPlace::NotEdited),
        ("scalar.x", CellPlace::NotAMap),
        ("scalar", CellPlace::Open),
        ("open", CellPlace::Open),
        ("open.n", CellPlace::Open),
        ("open.new", CellPlace::Open),
        ("absent.new", CellPlace::Open),
    ] {
        assert_eq!(
            cell_place(&fields, &FieldPath::parse(path).unwrap()),
            place,
            "{path}"
        );
    }
    let rows = [row(fields)];
    let refused = pasted("a\tb", &rows, &columns(&["kept.other", "scalar.x"]));
    let Err(PasteError::Unparsed(refused)) = refused else {
        panic!("the paste is refused");
    };
    assert_eq!(
        refused.iter().map(|cell| cell.reason).collect::<Vec<_>>(),
        [Refusal::NotEdited, Refusal::NotAMap]
    );
}

/// The type that the user chooses for a field that is not there does not let one in either.
#[test]
fn a_text_that_reads_as_a_value_not_edited_is_refused_in_an_absent_cell() {
    covers!("UX-206", "FS-094");
    let rows = [row(Map::new())];
    let paste = |text: String, kind| {
        let order = [0];
        let keys = columns(&["f"]);
        let laid = paste::lay_out(vec![vec![text]], (0, 0), &order, &keys, &rows).unwrap();
        paste::parse_cells(laid.cells, kind, &this())
    };
    for (value, kind) in [
        (Value::Vector(vec![1.0, 2.0]), Kind::Vector),
        (reserved_map(), Kind::Map),
    ] {
        let Err(PasteError::Unparsed(refused)) = paste(exact(&value), kind) else {
            panic!("{kind:?} is pasted");
        };
        assert_eq!(refused[0].reason, Refusal::NotEdited, "{kind:?}");
    }
    let open = Value::Map(map(&[("a", Value::Integer(1))]));
    let taken = paste(exact(&open), Kind::Map).unwrap();
    assert_eq!(taken[0].after, open);
}

#[test]
fn an_empty_text_over_an_absent_field_writes_nothing() {
    covers!("UX-206");
    let rows = [row(map(&[("a", Value::Integer(1))]))];
    let keys = columns(&["a", "b"]);
    let order = [0];
    let lay = |text: &str| {
        paste::lay_out(
            paste::split_tab_separated(text),
            (0, 0),
            &order,
            &keys,
            &rows,
        )
        .unwrap()
    };
    assert!(!lay("2\t").needs_type());
    let cells = pasted("2\t", &rows, &keys).unwrap();
    assert_eq!(cells.len(), 1);
    assert_eq!(cells[0].after, Value::Integer(2));
    // The empty string is what a copy writes for it.
    assert!(lay("2\t\"\"").needs_type());
    let cells = pasted("2\t\"\"", &rows, &keys).unwrap();
    assert_eq!(cells[1].after, string(""));
}

#[test]
fn a_block_larger_than_the_room_from_the_focused_cell_is_refused() {
    covers!("UX-206");
    let rows: Vec<DataRow> = (0..3)
        .map(|n| row(map(&[("a", Value::Integer(n)), ("b", Value::Integer(n))])))
        .collect();
    let mut keys = vec![ColumnKey::Id];
    keys.extend(columns(&["a", "b"]));
    let order = [2, 1, 0];
    let lay = |text: &str, focus| {
        paste::lay_out(
            paste::split_tab_separated(text),
            focus,
            &order,
            &keys,
            &rows,
        )
    };
    let laid = lay("9\t1\t2\n9\t3\t4", (1, 0)).unwrap();
    assert_eq!(laid.left_out, 2);
    let rows_hit: Vec<usize> = laid.cells.iter().map(|(_, target)| target.row).collect();
    assert_eq!(rows_hit, [1, 1, 0, 0]);
    for (text, focus, block, room) in [
        ("1\t2\t3", (0, 1), (1, 3), (3, 2)),
        ("1\n2\n3", (1, 1), (3, 1), (2, 2)),
        ("1", (7, 9), (1, 1), (0, 0)),
    ] {
        let refused = lay(text, focus).unwrap_err();
        let size = |(rows, columns)| BlockSize { rows, columns };
        assert_eq!(
            refused,
            PasteError::DoesNotFit {
                block: size(block),
                room: size(room)
            }
        );
        assert_eq!(
            refused.to_error().code().as_str(),
            "table.paste_does_not_fit"
        );
    }
}

#[test]
fn a_cell_a_spreadsheet_quoted_is_one_cell() {
    covers!("UX-206");
    assert_eq!(
        paste::split_tab_separated("\"two\nlines\"\tb\r\n\"a \"\"b\"\"\tc\"\td\r\n"),
        vec![vec!["two\nlines", "b"], vec!["a \"b\"\tc", "d"]]
    );
    // What a copy wrote comes first: this literal ends in an escaped quote and a quote, which a
    // spreadsheet's rule would read on into the next cell.
    assert_eq!(
        paste::split_tab_separated("\"\\\"\"\tb\"\tc"),
        vec![vec!["\"\\\"\"", "b\"", "c"]]
    );
}

#[test]
fn a_pasted_text_in_quotes_keeps_them_unless_a_copy_wrote_them() {
    covers!("UX-206");
    let this = this();
    let read = |text: &str| paste::parse_as(Kind::String, text, &this);
    assert_eq!(read("\"quoted\""), Some(string("\"quoted\"")));
    assert_eq!(read("\"\""), Some(string("")));
    assert_eq!(read("\"a\\tb\""), Some(string("a\tb")));
    assert_eq!(read("\"\\\"q\\\"\""), Some(string("\"q\"")));
    // However long: a megabyte reads as a short text does.
    let long = string(&format!("\t{}", "x".repeat(1 << 20)));
    assert_eq!(read(&copy::cell_text(Some(&long), &this)), Some(long));
}

#[test]
fn a_csv_copy_keeps_a_spreadsheet_from_running_a_formula() {
    covers!("SEC-062");
    for (text, neutral) in [
        ("=1+2", "'=1+2"),
        ("+1", "'+1"),
        ("-1", "'-1"),
        ("@SUM(A1)", "'@SUM(A1)"),
        ("\t=1", "'\t=1"),
        ("\r=1", "'\r=1"),
        ("a=1", "a=1"),
        ("", ""),
    ] {
        assert_eq!(copy::neutralize_formula(text), neutral);
    }
    let this = this();
    let copied = Copied {
        headers: vec![String::from("=name"), String::from("n")],
        rows: vec![vec![Some(string("=1+2")), Some(Value::Integer(1))]],
    };
    assert_eq!(copy::columns_csv(&copied, &this), "'=name,n\r\n'=1+2,1\r\n");
    assert_eq!(
        copy::columns_csv_with(&copied, &this, false),
        "=name,n\r\n=1+2,1\r\n"
    );
}

#[test]
fn a_json_copy_writes_nested_columns_and_the_identifier_under_their_names() {
    covers!("UX-217");
    let copied = Copied {
        headers: vec![
            copy::id_name(),
            String::from("address.city"),
            String::from("address.zip"),
            String::from("`first name`"),
        ],
        rows: vec![vec![
            Some(string("r1")),
            Some(string("Oslo")),
            Some(string("0150")),
            Some(string("Ada")),
        ]],
    };
    assert_eq!(
        copy::columns_json_lines(&copied, &this(), false),
        "{\"__id__\":\"r1\",\"address\":{\"city\":\"Oslo\",\"zip\":\"0150\"},\"first name\":\"Ada\"}"
    );
}

/// Rows of the same columns, some fields absent.
fn grid() -> impl Strategy<Value = (Vec<DataRow>, Vec<ColumnKey>)> {
    (1_usize..4).prop_flat_map(|width| {
        let names: Vec<String> = (0..width).map(|index| format!("c{index}")).collect();
        let keys = columns(&names.iter().map(String::as_str).collect::<Vec<_>>());
        prop::collection::vec(
            prop::collection::vec(prop::option::of(values::value(3)), width),
            1..5,
        )
        .prop_map(move |rows| {
            let rows = rows
                .into_iter()
                .map(|cells| {
                    row(names
                        .iter()
                        .cloned()
                        .zip(cells)
                        .filter_map(|(name, value)| Some((name, value?)))
                        .collect())
                })
                .collect();
            (rows, keys.clone())
        })
    })
}

proptest! {
    #![proptest_config(config(400))]

    /// Copying and pasting any value back leaves it unchanged: every cell is read as the value it
    /// holds, or takes no paste because it holds one FireCraft does not edit; an absent field
    /// stays absent.
    #[test]
    fn any_block_copied_and_pasted_back_changes_nothing((rows, columns) in grid()) {
        covers!("UX-206", "FS-094");
        let text = copied(&rows, &columns);
        let order: Vec<usize> = (0..rows.len()).collect();
        let laid = paste::lay_out(
            paste::split_tab_separated(&text), (0, 0), &order, &columns, &rows,
        ).unwrap();
        prop_assert!(!laid.needs_type());
        let (held, open): (Vec<_>, Vec<_>) = laid.cells.into_iter().partition(|(_, target)| {
            target.before.as_ref().is_some_and(Value::holds_read_only)
        });
        let present = open.iter().filter(|(_, target)| target.before.is_some()).count();
        let cells = paste::parse_cells(open, Kind::String, &this()).unwrap();
        prop_assert_eq!(cells.len(), present);
        for cell in cells {
            let before = cell.target.before.unwrap();
            prop_assert_eq!(exact(&cell.after), exact(&before));
        }
        let count = held.len();
        if let Err(PasteError::Unparsed(refused)) = paste::parse_cells(held, Kind::String, &this()) {
            prop_assert_eq!(refused.len(), count);
            prop_assert!(refused.iter().all(|cell| cell.reason == Refusal::NotEdited));
        } else {
            prop_assert_eq!(count, 0);
        }
    }

    /// Typed JSON, which keeps every type, pasted over any value of its type gives the value it
    /// was written from, unless it is one FireCraft does not edit.
    #[test]
    fn any_value_pasted_as_typed_json_over_its_plain_copy_is_kept(value in values::value(3)) {
        covers!("UX-206");
        if matches!(value, Value::Map(_) | Value::Array(_)) {
            match over(&value, &exact(&value)) {
                Ok(after) => prop_assert_eq!(exact(&after), exact(&value)),
                Err(reason) => {
                    prop_assert_eq!(reason, Refusal::NotEdited);
                    prop_assert!(value.holds_read_only());
                }
            }
        }
    }

    /// Typed JSON rows read back as the fields they were copied from, each under its own name.
    #[test]
    fn any_typed_json_copy_reads_back_as_the_fields_copied(fields in values::fields(2)) {
        covers!("UX-217");
        let copied = Copied {
            headers: fields
                .names()
                .map(|name| FieldPath::of(name).unwrap().format())
                .collect(),
            rows: vec![fields.iter().map(|(_, value)| Some(value.clone())).collect()],
        };
        let text = copy::typed_rows(&copied, &this());
        let limits = Limits { max_bytes: text.len(), max_depth: 140 };
        let read = read_value(text.as_bytes(), limits, &this()).unwrap();
        prop_assert_eq!(read, Value::Array(vec![Value::Map(fields)]));
    }

    /// No cell of a CSV copy starts as a formula, whatever it holds.
    #[test]
    fn no_text_starts_a_formula_once_neutralized(text in hostile_text(12), sign in "[=+@\t\r-]?") {
        covers!("SEC-062");
        let text = format!("{sign}{text}");
        let neutral = copy::neutralize_formula(&text);
        prop_assert!(!neutral.starts_with(['=', '+', '-', '@', '\t', '\r']));
        prop_assert!(neutral.ends_with(&text));
    }
}

#[test]
fn a_text_that_nobody_bounded_is_split_only_as_far_as_it_is_taken() {
    covers!("UX-206");
    let longest = "x".repeat(PASTE_BYTES);
    assert_eq!(paste::split_bounded(&longest).unwrap().len(), 1);
    assert_eq!(
        paste::split_bounded(&format!("{longest}x")),
        Err(PasteError::TooLong(PASTE_BYTES + 1))
    );
    let lines = |count: usize| "1\t2\n".repeat(count);
    assert_eq!(
        paste::split_bounded(&lines(PASTE_CELLS / 2)).unwrap().len(),
        PASTE_CELLS / 2
    );
    // It says that there are more, not how many: the rest was not looked at.
    let refused = paste::split_bounded(&lines(PASTE_CELLS)).unwrap_err();
    assert_eq!(refused, PasteError::TooLarge(PASTE_CELLS + 1));
    for error in [refused, PasteError::TooLong(1)] {
        assert_eq!(error.to_error().code().as_str(), "table.paste_too_large");
    }
}
