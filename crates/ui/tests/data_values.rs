//! The pure parts of the data views: how each value type is written (FS-024, FS-025), strings
//! made inert (FS-026), the mark **Shown approximately** (UX-066), the display settings
//! (UX-212), the order of a local sort (UX-202, KC-489), what a copy writes (UX-217), how a paste
//! is read (UX-206), and the columns found in the loaded rows (FS-022).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use std::cmp::Ordering;

use firecraft_model::firestore::query::{
    Direction, SortColumn, SortKey, compare_documents, compare_ids, compare_values,
};
use firecraft_model::firestore::{
    DatabaseName, Document, DocumentPath, FieldPath, GeoPoint, Kind, Map, Reference, Timestamp,
    Value,
};
use firecraft_model::json::Style;
use firecraft_model::outside::{ELLIPSIS, MARK};
use firecraft_model::typed_json::write_value;
use firecraft_testkit::covers;
use firecraft_ui::data_views::DisplaySettings;
use firecraft_ui::data_views::copy::{self, Copied};
use firecraft_ui::data_views::glyphs::{DataIcon, KINDS, type_name};
use firecraft_ui::data_views::layout::{ColumnKey, ColumnLayout, Discovery, nested_names};
use firecraft_ui::data_views::paste::{self, PasteError, PasteTarget};
use firecraft_ui::data_views::settings::{
    DataFont, DataTextSize, FractionDigits, GeopointFormat, TimestampFormat,
};
use firecraft_ui::data_views::value::{self, Approximation, ShowContext, show};

fn this() -> DatabaseName {
    DatabaseName::new("demo-project", "(default)").unwrap()
}

fn text_of(value: &Value, settings: &DisplaySettings) -> String {
    let this = this();
    let cx = ShowContext {
        settings,
        this: &this,
        system: None,
    };
    show(Some(value), &cx).text
}

fn shown(value: Option<&Value>, settings: &DisplaySettings) -> value::Shown {
    let this = this();
    let cx = ShowContext {
        settings,
        this: &this,
        system: None,
    };
    show(value, &cx)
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

/// 2024-05-01T12:34:56.789012Z.
fn moment() -> Timestamp {
    Timestamp::new(1_714_566_896, 789_012_000).unwrap()
}

fn path(text: &str) -> FieldPath {
    FieldPath::parse(text).unwrap()
}

// ----- How each type is written (FS-024, FS-025) ----------------------------------------------

#[test]
fn each_scalar_type_is_written_exactly() {
    covers!("FS-024");
    let settings = DisplaySettings::default();
    assert_eq!(text_of(&Value::Boolean(true), &settings), "true");
    assert_eq!(text_of(&Value::Integer(1_234_567), &settings), "1234567");
    assert_eq!(
        text_of(&Value::Integer(i64::MIN), &settings),
        "-9223372036854775808"
    );
    // A double always shows a decimal point or an exponent, so 42.0 is not taken for 42.
    assert_eq!(text_of(&Value::Double(42.0), &settings), "42.0");
    assert_eq!(text_of(&Value::Double(0.1), &settings), "0.1");
    assert_eq!(text_of(&Value::Double(-0.0), &settings), "-0.0");
    assert_eq!(text_of(&Value::Double(1e21), &settings), "1e+21");
    assert_eq!(text_of(&Value::Double(f64::NAN), &settings), "NaN");
    assert_eq!(
        text_of(&Value::Double(f64::INFINITY), &settings),
        "Infinity"
    );
    assert_eq!(
        text_of(&Value::Timestamp(moment()), &settings),
        "2024-05-01T12:34:56.789012Z"
    );
    let bytes = (0_u8..20).collect::<Vec<_>>();
    assert_eq!(
        text_of(&Value::Bytes(bytes), &settings),
        format!("20 bytes: 000102030405060708090a0b0c0d0e0f{ELLIPSIS}")
    );
    assert_eq!(text_of(&Value::Bytes(vec![0xff]), &settings), "1 byte: ff");
    let point = GeoPoint {
        latitude: 51.5,
        longitude: -0.12,
    };
    assert_eq!(text_of(&Value::GeoPoint(point), &settings), "51.5, -0.12");
    let reference = Reference {
        database: this(),
        path: DocumentPath::parse("users/alice").unwrap(),
    };
    assert_eq!(
        text_of(&Value::Reference(reference), &settings),
        "users/alice"
    );
}

#[test]
fn a_timestamp_shows_its_utc_form_on_hover() {
    covers!("FS-024");
    let settings = DisplaySettings::default();
    let shown = shown(Some(&Value::Timestamp(moment())), &settings);
    assert_eq!(shown.utc.as_deref(), Some("2024-05-01T12:34:56.789012Z"));
    assert!(shown.tooltip().unwrap().contains("in UTC"));
    assert!(shown.approximate.is_empty());
}

#[test]
fn absent_null_and_the_empty_string_are_told_apart() {
    covers!("FS-024");
    let settings = DisplaySettings::default();
    let absent = shown(None, &settings);
    assert_eq!(absent.text, "");
    assert_eq!(absent.accessible, "absent");
    assert_eq!(absent.kind, None);

    let null = shown(Some(&Value::Null), &settings);
    assert_eq!(null.text, "null");
    assert_eq!(null.accessible, "null");
    assert_eq!(null.kind, Some(Kind::Null));

    let empty = shown(Some(&string("")), &settings);
    assert_eq!(empty.text, "\"\"");
    assert_eq!(empty.accessible, "empty string");
    assert!(empty.stand_in);
    assert_eq!(empty.kind, Some(Kind::String));
}

#[test]
fn maps_and_arrays_show_previews_or_their_size() {
    covers!("FS-024");
    let mut settings = DisplaySettings::default();
    let array = Value::Array(vec![
        Value::Integer(1),
        string("a"),
        Value::Map(map(&[("k", Value::Boolean(true))])),
    ]);
    let nested = Value::Map(map(&[("a", Value::Integer(1)), ("b", string("x"))]));
    assert_eq!(text_of(&array, &settings), "[1, \"a\", {k: true}]");
    assert_eq!(text_of(&nested, &settings), "{a: 1, b: \"x\"}");
    assert_eq!(text_of(&Value::Array(Vec::new()), &settings), "[]");

    settings.inline_previews = false;
    let summary = shown(Some(&array), &settings);
    assert_eq!(summary.text, "3 items");
    assert!(summary.stand_in);
    assert_eq!(text_of(&nested, &settings), "2 fields");
    assert_eq!(
        text_of(&Value::Map(map(&[("a", Value::Null)])), &settings),
        "1 field"
    );
}

#[test]
fn a_preview_of_a_huge_map_stops_at_what_a_cell_can_show() {
    covers!("FS-024");
    let settings = DisplaySettings::default();
    let big = Value::Map(
        (0..10_000)
            .map(|index| (format!("field{index:05}"), Value::Integer(index)))
            .collect(),
    );
    let shown = shown(Some(&big), &settings);
    assert!(shown.cut);
    assert!(shown.text.chars().count() <= 1_001);
    assert!(shown.text.ends_with(ELLIPSIS));
}

#[test]
fn a_vector_shows_its_dimensions_and_first_values() {
    covers!("FS-025");
    let settings = DisplaySettings::default();
    assert_eq!(
        text_of(&Value::Vector(vec![1.0, 2.5]), &settings),
        "2 dimensions: [1, 2.5]"
    );
    let long = Value::Vector((0..12).map(f64::from).collect());
    assert_eq!(
        text_of(&long, &settings),
        format!("12 dimensions: [0, 1, 2, 3, 4, 5, 6, 7, {ELLIPSIS}]")
    );
    assert_eq!(shown(Some(&long), &settings).kind, Some(Kind::Vector));
}

#[test]
fn a_long_value_is_cut_and_says_its_length() {
    covers!("FS-024");
    let settings = DisplaySettings::default();
    let long = string(&"x".repeat(2_000));
    let shown = shown(Some(&long), &settings);
    assert!(shown.cut);
    assert_eq!(shown.full_chars, 2_000);
    assert_eq!(shown.text.chars().count(), 1_001);
    assert!(shown.accessible.contains("2000 characters in all"));
    // Expand value shows the whole of it.
    let this = this();
    let cx = ShowContext {
        settings: &settings,
        this: &this,
        system: None,
    };
    assert_eq!(value::full_text(&long, &cx).len(), 2_000);
    let nested = Value::Map(map(&[("a", Value::Integer(1))]));
    assert!(value::full_text(&nested, &cx).contains('\n'));
}

#[test]
fn identifiers_are_shortened_to_the_setting() {
    covers!("FS-024");
    let mut settings = DisplaySettings::default();
    assert_eq!(
        value::show_id("abcdefghijkl", &settings).text,
        "abcdefghijkl"
    );
    settings.id_length = Some(8);
    let id = value::show_id("abcdefghijkl", &settings);
    assert_eq!(id.text, format!("abcdefgh{ELLIPSIS}"));
    assert!(id.accessible.contains("12 characters in all"));
    // Below the range is held at its lower end.
    settings.id_length = Some(2);
    assert_eq!(settings.id_length(), Some(8));
}

// ----- Display settings (UX-212) --------------------------------------------------------------

#[test]
fn the_display_settings_have_their_defaults() {
    covers!("UX-212");
    let settings = DisplaySettings::default();
    assert_eq!(settings.timestamp_format, TimestampFormat::Iso8601);
    assert_eq!(settings.timestamp_pattern, "yyyy-MM-dd HH:mm:ss.SSSSSS");
    assert!(!settings.number_grouping);
    assert_eq!(settings.fraction_digits, FractionDigits::AsStored);
    assert_eq!(settings.geopoint_format, GeopointFormat::Decimal);
    assert_eq!(settings.id_length, None);
    assert!(!settings.string_quotes);
    assert_eq!(settings.empty_string_label, "\"\"");
    assert!(settings.grid_lines);
    assert_eq!(settings.data_font, DataFont::Monospace);
    assert_eq!(settings.data_text_size, DataTextSize::Regular);
    assert!(settings.inline_previews);
    assert!(!settings.fixed_column_width);
    assert!((settings.column_width() - 160.0).abs() < f32::EPSILON);
    let font = settings.data_font_id();
    assert_eq!(font.family, egui::FontFamily::Monospace);
    assert!((font.size - 14.0).abs() < f32::EPSILON);
}

#[test]
fn display_settings_change_only_how_values_are_drawn() {
    covers!("UX-212");
    let mut settings = DisplaySettings {
        number_grouping: true,
        ..DisplaySettings::default()
    };
    assert_eq!(
        text_of(&Value::Integer(-1_234_567), &settings),
        "-1,234,567"
    );
    assert_eq!(text_of(&Value::Double(1_234.5), &settings), "1,234.5");

    settings.fraction_digits = FractionDigits::Fixed(2);
    let third = shown(Some(&Value::Double(1.0 / 3.0)), &settings);
    assert_eq!(third.text, "0.33");
    assert_eq!(third.approximate, vec![Approximation::Precision]);
    let exact = shown(Some(&Value::Double(2.5)), &settings);
    assert_eq!(exact.text, "2.50");
    assert!(exact.approximate.is_empty());

    settings.string_quotes = true;
    assert_eq!(text_of(&string("hi"), &settings), "\"hi\"");
    settings.empty_string_label = String::from("(empty)");
    assert_eq!(text_of(&string(""), &settings), "(empty)");

    settings.timestamp_format = TimestampFormat::Custom;
    assert_eq!(
        text_of(&Value::Timestamp(moment()), &settings),
        "2024-05-01 12:34:56.789012"
    );
    settings.timestamp_pattern = String::from("dd/MM/yyyy HH:mm 'at' XXX");
    let short = shown(Some(&Value::Timestamp(moment())), &settings);
    assert_eq!(short.text, "01/05/2024 12:34 at Z");
    assert_eq!(short.approximate, vec![Approximation::Precision]);

    settings.timestamp_format = TimestampFormat::Locale;
    assert!(
        text_of(&Value::Timestamp(moment()), &settings).starts_with("2024-05-01 12:34:56.789012")
    );

    settings.geopoint_format = GeopointFormat::DegreesMinutesSeconds;
    let point = GeoPoint {
        latitude: 51.5,
        longitude: -0.5,
    };
    assert_eq!(
        text_of(&Value::GeoPoint(point), &settings),
        "51° 30′ 0.000″ N, 0° 30′ 0.000″ W"
    );

    settings.column_width = 10.0;
    assert!((settings.column_width() - 64.0).abs() < f32::EPSILON);
    settings.column_width = 1_000.0;
    assert!((settings.column_width() - 480.0).abs() < f32::EPSILON);
    settings.data_font = DataFont::Interface;
    settings.data_text_size = DataTextSize::Large;
    let font = settings.data_font_id();
    assert_eq!(font.family, egui::FontFamily::Proportional);
    assert!((font.size - 16.0).abs() < f32::EPSILON);
    settings.data_text_size = DataTextSize::Small;
    assert!((settings.data_font_id().size - 12.0).abs() < f32::EPSILON);
}

// ----- Inert strings and the mark (FS-026, UX-066) --------------------------------------------

#[test]
fn strings_are_inert_and_only_web_addresses_are_links() {
    covers!("FS-026");
    let settings = DisplaySettings::default();
    for text in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "data:text/html,<b>x</b>",
        "https://exa mple.com/",
        "https://example.com/\u{202E}gpj.exe",
        "<script>alert(1)</script>",
    ] {
        let shown = shown(Some(&string(text)), &settings);
        assert_eq!(shown.link, None, "{text:?}");
    }
    let web = shown(Some(&string("https://example.com/a?b=c")), &settings);
    assert_eq!(web.link.as_deref(), Some("https://example.com/a?b=c"));
    assert_eq!(web.text, "https://example.com/a?b=c");
    assert_eq!(
        value::link("HTTP://example.com"),
        Some("HTTP://example.com")
    );
    assert_eq!(value::link("https://"), None);

    // Control and format characters are drawn as a visible mark, never obeyed.
    let shown = shown(Some(&string("a\u{0007}b\u{202E}c\u{200B}d")), &settings);
    assert_eq!(shown.text, format!("a{MARK}b{MARK}c{MARK}d"));
    assert_eq!(shown.approximate, vec![Approximation::Glyph]);
}

#[test]
fn values_shown_approximately_say_why() {
    covers!("UX-066");
    let settings = DisplaySettings::default();
    let exact = shown(Some(&string("plain text, café")), &settings);
    assert!(exact.approximate.is_empty());
    assert_eq!(exact.tooltip(), None);
    // A Latin base with a combining acute is drawn well enough.
    assert!(
        shown(Some(&string("e\u{0301}")), &settings)
            .approximate
            .is_empty()
    );

    let hebrew = shown(Some(&string("שלום")), &settings);
    assert_eq!(hebrew.approximate, vec![Approximation::RightToLeft]);
    let devanagari = shown(Some(&string("कि")), &settings);
    assert_eq!(devanagari.approximate, vec![Approximation::CombiningMark]);
    let control = shown(Some(&string("\u{0000}")), &settings);
    assert_eq!(control.approximate, vec![Approximation::Glyph]);

    let tooltip = hebrew.tooltip().unwrap();
    assert!(tooltip.starts_with("Shown approximately"));
    assert!(tooltip.contains("right-to-left"));
    // In a preview, the reasons of the entries are the container's.
    let array = Value::Array(vec![string("שלום"), Value::Integer(1)]);
    assert_eq!(
        shown(Some(&array), &settings).approximate,
        vec![Approximation::RightToLeft]
    );
}

// ----- The order of a local sort (UX-202, KC-489) ---------------------------------------------

fn every_type_in_order() -> Vec<Value> {
    vec![
        Value::Null,
        Value::Boolean(false),
        Value::Boolean(true),
        Value::Double(f64::NAN),
        Value::Double(f64::NEG_INFINITY),
        Value::Integer(-5),
        Value::Double(1.5),
        Value::Integer(2),
        Value::Double(3.0),
        Value::Timestamp(Timestamp::new(0, 0).unwrap()),
        Value::Timestamp(moment()),
        string(""),
        string("Zebra"),
        string("apple"),
        string("\u{E000}"),
        string("\u{1F600}"),
        Value::Bytes(vec![0]),
        Value::Bytes(vec![0, 1]),
        Value::Reference(Reference {
            database: this(),
            path: DocumentPath::parse("a/b").unwrap(),
        }),
        Value::GeoPoint(GeoPoint {
            latitude: -10.0,
            longitude: 5.0,
        }),
        Value::GeoPoint(GeoPoint {
            latitude: 10.0,
            longitude: 0.0,
        }),
        Value::Array(vec![Value::Integer(1)]),
        Value::Array(vec![Value::Integer(1), Value::Integer(0)]),
        Value::Vector(vec![9.0]),
        Value::Vector(vec![1.0, 2.0]),
        Value::Map(map(&[("a", Value::Integer(2))])),
        Value::Map(map(&[("b", Value::Integer(1))])),
    ]
}

#[test]
fn a_local_sort_orders_types_as_the_server_does() {
    covers!("UX-202");
    let ordered = every_type_in_order();
    let mut shuffled = ordered.clone();
    shuffled.reverse();
    shuffled.rotate_left(7);
    shuffled.sort_by(compare_values);
    assert_eq!(shuffled, ordered);
    for pair in ordered.windows(2) {
        assert_eq!(
            compare_values(&pair[0], &pair[1]),
            Ordering::Less,
            "{:?} before {:?}",
            pair[0],
            pair[1]
        );
    }
    // Integers and doubles compare by value; equal values are equal.
    assert_eq!(
        compare_values(&Value::Integer(3), &Value::Double(3.0)),
        Ordering::Equal
    );
    // Large integers keep their exactness against doubles.
    assert_eq!(
        compare_values(
            &Value::Integer(i64::MAX),
            &Value::Double(9.223_372_036_854_776e18)
        ),
        Ordering::Less
    );
}

#[test]
fn absent_sorts_before_null_and_numeric_identifiers_by_value() {
    covers!("UX-202");
    // The table sorts by the model's order: a document that lacks the field comes before one
    // that holds null, in either direction.
    let lacking = Document {
        path: DocumentPath::parse("people/a").unwrap(),
        fields: Map::default(),
        create_time: None,
        update_time: None,
    };
    let mut holding = lacking.clone();
    holding.fields = map(&[("n", Value::Null)]);
    for direction in [Direction::Ascending, Direction::Descending] {
        let keys = [SortKey {
            column: SortColumn::Field(FieldPath::parse("n").unwrap()),
            direction,
        }];
        assert_eq!(
            compare_documents(&lacking, &holding, &keys, &this()),
            Ordering::Less
        );
        assert_eq!(
            compare_documents(&lacking, &lacking, &keys, &this()),
            Ordering::Equal
        );
    }
    let mut ids = vec!["b", "10", "a", "2", "B", "x1"];
    ids.sort_by(|left, right| compare_ids(left, right));
    assert_eq!(ids, vec!["2", "10", "B", "a", "b", "x1"]);
}

// ----- Copy (UX-217, UX-105) ------------------------------------------------------------------

fn copied() -> Copied {
    Copied {
        headers: vec![String::from("name"), String::from("n")],
        rows: vec![
            vec![Some(string("Ada, Countess")), Some(Value::Integer(1))],
            vec![Some(string("tab\there")), None],
            vec![Some(string("Ada, Countess")), Some(Value::Integer(1))],
            vec![Some(string("\"quoted\"")), Some(Value::Double(2.0))],
        ],
    }
}

#[test]
fn cells_copy_as_tab_separated_text() {
    covers!("UX-217");
    let this = this();
    let text = copy::tab_separated(&copied(), &this);
    assert_eq!(
        text,
        "Ada, Countess\t1\n\"tab\\there\"\t\nAda, Countess\t1\n\"\\\"quoted\\\"\"\t2"
    );
    assert_eq!(copy::cell_text(Some(&Value::Null), &this), "null");
    assert_eq!(copy::cell_text(None, &this), "");
}

#[test]
fn columns_copy_as_csv_json_and_json_lines_with_unique_values() {
    covers!("UX-217");
    let this = this();
    let csv = copy::columns_csv(&copied(), &this);
    assert_eq!(
        csv,
        "name,n\r\n\"Ada, Countess\",1\r\ntab\there,\r\n\"Ada, Countess\",1\r\n\"\"\"quoted\"\"\",2\r\n"
    );
    let unique = copied().unique(&this);
    assert_eq!(unique.rows.len(), 3);
    let lines = copy::columns_json_lines(&unique, &this, false);
    let lines = lines.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 3);
    assert!(lines[0].contains("\"n\":1") && lines[0].contains("\"name\":\"Ada, Countess\""));
    // A row that lacks a column leaves it out.
    assert_eq!(lines[1], "{\"name\":\"tab\\there\"}");
    // One column copies as bare values, and leaves out the rows that lack it.
    let single = Copied {
        headers: vec![String::from("n")],
        rows: vec![vec![Some(Value::Integer(7))], vec![None]],
    };
    assert_eq!(copy::columns_json_lines(&single, &this, false), "7");
    let json = copy::columns_json(&single, &this, false);
    assert_eq!(json.split_whitespace().collect::<String>(), "[7]");
    // Typed JSON keeps the type a plain number loses.
    let typed = copy::columns_json_lines(&single, &this, true);
    assert_eq!(
        typed,
        write_value(&Value::Integer(7), &this, Style::Compact)
    );
}

#[test]
fn cells_copy_as_typed_json_rows() {
    covers!("UX-217");
    let this = this();
    let text = copy::typed_rows(&copied(), &this);
    let read = firecraft_model::json::read(
        text.as_bytes(),
        firecraft_model::json::Limits {
            max_bytes: 1 << 20,
            max_depth: 64,
        },
    )
    .unwrap();
    let firecraft_model::json::Value::Array(rows) = read else {
        panic!("an array: {text}");
    };
    assert_eq!(rows.len(), 4);
    // The second row lacks `n`: it is left out, not written as null.
    let firecraft_model::json::Value::Object(second) = &rows[1] else {
        panic!("an object");
    };
    assert_eq!(second.len(), 1);
}

// ----- Paste (UX-206) -------------------------------------------------------------------------

fn target(row: usize, field: &str, before: Option<Value>) -> PasteTarget {
    PasteTarget {
        row,
        row_id: format!("row{row}"),
        column: path(field),
        before,
    }
}

#[test]
fn pasted_text_splits_into_lines_of_cells() {
    covers!("UX-206");
    assert_eq!(
        paste::split_tab_separated("a\tb\r\nc\td\r\n"),
        vec![vec!["a", "b"], vec!["c", "d"]]
    );
    assert_eq!(paste::split_tab_separated("x"), vec![vec!["x"]]);
    let lines = paste::split_tab_separated(&vec!["1"; 1_001].join("\n"));
    assert_eq!(paste::cell_count(&lines), 1_001);
    let refused = paste::check_size(&lines).unwrap_err();
    assert_eq!(refused, PasteError::TooLarge(1_001));
    assert_eq!(refused.to_error().code().as_str(), "table.paste_too_large");
    let lines = paste::split_tab_separated(&vec!["1"; 1_000].join("\n"));
    assert!(paste::check_size(&lines).is_ok());
}

#[test]
fn each_cell_is_read_as_the_type_it_replaces() {
    covers!("UX-206");
    let this = this();
    let cases = [
        (Kind::Integer, "42", Value::Integer(42)),
        (Kind::Integer, "\"42\"", Value::Integer(42)),
        (Kind::Double, "42", Value::Double(42.0)),
        (Kind::Double, "NaN", Value::Double(f64::NAN)),
        (Kind::Boolean, "false", Value::Boolean(false)),
        (Kind::String, "plain", string("plain")),
        (Kind::String, "\"tab\\there\"", string("tab\there")),
        (Kind::Null, "null", Value::Null),
        (
            Kind::Timestamp,
            "2024-05-01T14:34:56.789012+02:00",
            Value::Timestamp(moment()),
        ),
        (
            Kind::GeoPoint,
            "51.5, -0.12",
            Value::GeoPoint(GeoPoint {
                latitude: 51.5,
                longitude: -0.12,
            }),
        ),
        (
            Kind::GeoPoint,
            "{\"latitude\": 1, \"longitude\": 2}",
            Value::GeoPoint(GeoPoint {
                latitude: 1.0,
                longitude: 2.0,
            }),
        ),
        (Kind::Bytes, "AAEC", Value::Bytes(vec![0, 1, 2])),
        (
            Kind::Reference,
            "users/alice",
            Value::Reference(Reference {
                database: this.clone(),
                path: DocumentPath::parse("users/alice").unwrap(),
            }),
        ),
    ];
    for (kind, text, expected) in cases {
        assert_eq!(paste::parse_as(kind, text, &this), Some(expected), "{text}");
    }
    for (kind, text) in [
        (Kind::Integer, "4.5"),
        (Kind::Integer, "99999999999999999999"),
        (Kind::Boolean, "yes"),
        (Kind::Timestamp, "yesterday"),
        (Kind::GeoPoint, "91, 0"),
        (Kind::Null, "nil"),
        (Kind::Map, "[1]"),
    ] {
        assert_eq!(paste::parse_as(kind, text, &this), None, "{text}");
    }
}

#[test]
fn a_paste_with_any_unparsed_cell_applies_nothing_and_lists_them_all() {
    covers!("UX-206");
    let this = this();
    let cells = vec![
        (String::from("7"), target(0, "n", Some(Value::Integer(1)))),
        (
            String::from("seven"),
            target(1, "n", Some(Value::Integer(2))),
        ),
        (
            String::from("x"),
            target(2, "flag", Some(Value::Boolean(true))),
        ),
        (String::from("hello"), target(3, "new", None)),
    ];
    let Err(PasteError::Unparsed(refused)) = paste::parse_cells(cells, Kind::String, &this) else {
        panic!("refused");
    };
    assert_eq!(refused.len(), 2);
    assert_eq!(refused[0].target.row, 1);
    assert_eq!(refused[0].kind, Kind::Integer);
    assert_eq!(refused[1].kind, Kind::Boolean);
    assert_eq!(
        PasteError::Unparsed(refused).to_error().code().as_str(),
        "table.paste_unparsed"
    );

    // A cell the row lacks is read as the type chosen for it.
    let cells = vec![(String::from("12"), target(0, "new", None))];
    let parsed = paste::parse_cells(cells, Kind::Integer, &this).unwrap();
    assert_eq!(parsed[0].after, Value::Integer(12));
    assert_eq!(parsed[0].target.before, None);
}

#[test]
fn what_a_copy_writes_pastes_back_to_the_same_values() {
    covers!("UX-206", "UX-217");
    let this = this();
    // Vectors are carried unchanged and never edited (FS-094), so no paste writes one.
    let values = every_type_in_order()
        .into_iter()
        .filter(|value| value.kind() != Kind::Vector)
        .collect::<Vec<_>>();
    let copied = Copied {
        headers: vec![String::from("v")],
        rows: values
            .iter()
            .map(|value| vec![Some(value.clone())])
            .collect(),
    };
    let text = copy::tab_separated(&copied, &this);
    let lines = paste::split_tab_separated(&text);
    assert_eq!(lines.len(), values.len());
    for (line, value) in lines.iter().zip(&values) {
        let read = paste::parse_as(value.kind(), &line[0], &this);
        assert_eq!(read.as_ref(), Some(value), "{line:?}");
    }
}

// ----- Columns found in the loaded rows (FS-022) ----------------------------------------------

#[test]
fn columns_are_the_union_of_field_names_in_first_appearance_order() {
    covers!("FS-022");
    let first = vec![
        map(&[("b", Value::Null), ("d", Value::Null)]),
        map(&[("a", Value::Null), ("b", Value::Null)]),
    ];
    let mut discovery = Discovery::default();
    discovery.scan(first.iter());
    assert_eq!(discovery.names(), ["b", "d", "a"]);
    // A later page appends its new names without reordering.
    let mut both = first.clone();
    both.push(map(&[("0", Value::Null), ("a", Value::Null)]));
    discovery.scan(both.iter());
    assert_eq!(discovery.names(), ["b", "d", "a", "0"]);
    assert_eq!(discovery.scanned(), 3);
    // Fewer rows are a new result: it starts over.
    discovery.scan(first[1..].iter());
    assert_eq!(discovery.names(), ["a", "b"]);
}

#[test]
fn at_most_500_field_columns_are_made() {
    covers!("FS-022");
    let wide: Map = (0..600)
        .map(|index| (format!("f{index:03}"), Value::Null))
        .collect();
    let mut discovery = Discovery::default();
    discovery.scan(std::iter::once(&wide));
    assert_eq!(discovery.names().len(), 500);
    assert_eq!(discovery.not_shown(), 100);
}

#[test]
fn the_layout_keeps_the_identifier_column_pinned_and_shown() {
    covers!("FS-022");
    let mut layout = ColumnLayout::automatic();
    assert_eq!(layout.shown().len(), 1);
    assert!(layout.get(&ColumnKey::Id).unwrap().pinned);
    layout.set_hidden(&ColumnKey::Id, true);
    assert!(!layout.get(&ColumnKey::Id).unwrap().hidden);

    let a = ColumnKey::Field(path("a"));
    let b = ColumnKey::Field(path("b"));
    let c = ColumnKey::Field(path("c"));
    for key in [&a, &b, &c] {
        layout.ensure(key.clone(), false);
    }
    layout.ensure(a.clone(), true);
    layout.ensure(ColumnKey::Metadata(String::from("updated")), true);
    let keys = |layout: &ColumnLayout| {
        layout
            .shown()
            .iter()
            .map(|column| column.key.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        keys(&layout),
        vec![ColumnKey::Id, a.clone(), b.clone(), c.clone()]
    );

    layout.set_pinned(&c, true);
    assert_eq!(
        keys(&layout),
        vec![ColumnKey::Id, c.clone(), a.clone(), b.clone()]
    );
    assert!(layout.move_shown(&b, true));
    assert_eq!(
        keys(&layout),
        vec![ColumnKey::Id, c.clone(), b.clone(), a.clone()]
    );
    layout.set_hidden(&a, true);
    assert_eq!(keys(&layout), vec![ColumnKey::Id, c.clone(), b.clone()]);
    layout.set_width(&b, Some(200.0));
    assert_eq!(layout.get(&b).unwrap().width, Some(200.0));
}

#[test]
fn a_map_column_splits_into_its_nested_fields_and_back() {
    covers!("FS-022");
    let rows = [
        map(&[("address", Value::Map(map(&[("city", string("Oslo"))])))]),
        map(&[(
            "address",
            Value::Map(map(&[("city", string("Rome")), ("zip", string("00100"))])),
        )]),
        map(&[("address", string("none"))]),
    ];
    let address = path("address");
    let nested = nested_names(rows.iter(), &address);
    assert_eq!(nested, vec![path("address.city"), path("address.zip")]);
    let mut layout = ColumnLayout::automatic();
    let key = ColumnKey::Field(address);
    layout.ensure(key.clone(), false);
    layout.split(&key, nested);
    let shown = layout
        .shown()
        .iter()
        .map(|column| column.key.clone())
        .collect::<Vec<_>>();
    assert_eq!(
        shown,
        vec![
            ColumnKey::Id,
            ColumnKey::Field(path("address.city")),
            ColumnKey::Field(path("address.zip")),
        ]
    );
    layout.unsplit_all();
    assert_eq!(layout.shown().len(), 2);
    assert_eq!(layout.shown()[1].key, key);
}

// ----- Type icons (FS-023) --------------------------------------------------------------------

#[test]
fn every_icon_of_the_data_views_is_in_the_embedded_font() {
    covers!("FS-024");
    let ctx = egui::Context::default();
    firecraft_ui::install(&ctx);
    let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
    output.textures_delta.clear();
    ctx.fonts_mut(|fonts| {
        let font = egui::FontId::new(16.0, firecraft_ui::fonts::icons());
        for icon in DataIcon::ALL {
            assert!(
                fonts.has_glyph(&font, icon.glyph()),
                "no glyph for {icon:?}"
            );
        }
    });
    // Each type has its own icon and its own name.
    let icons = KINDS.map(|kind| DataIcon::of(kind).glyph());
    let names = KINDS.map(type_name);
    for index in 0..KINDS.len() {
        for other in index + 1..KINDS.len() {
            assert_ne!(icons[index], icons[other]);
            assert_ne!(names[index], names[other]);
        }
    }
}
