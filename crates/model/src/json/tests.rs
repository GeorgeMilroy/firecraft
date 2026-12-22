use super::{Limits, Location, Number, ReadError, Style, Value, compare_utf16, read, write};
use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, hostile_text, json_value};

const LIMITS: Limits = Limits {
    max_bytes: 1024,
    max_depth: 4,
};

fn at(line: u64, column: u64) -> Location {
    Location { line, column }
}

#[test]
fn reads_the_values_of_rfc_8259() {
    covers!("SEC-061");
    let value = read(
        br#" {"a": [1, -0.5e+3, true, false, null], "b": "x\u00e9\ud83d\ude00\n\"", "c": {}} "#,
        LIMITS,
    )
    .unwrap();
    assert_eq!(
        value.get("a").and_then(Value::as_array).map(<[Value]>::len),
        Some(5)
    );
    assert_eq!(value.get("b").and_then(Value::as_str), Some("xé😀\n\""));
    assert!(value.get("c").is_some_and(Value::is_object));
    assert_eq!(value.get("missing"), None);
}

#[test]
fn only_a_plain_whole_number_keeps_its_value() {
    covers!("SEC-061", "ARC-004");
    for (text, kept) in [
        ("0", Some(0)),
        ("8080", Some(8080)),
        ("18446744073709551615", Some(u64::MAX)),
        ("18446744073709551616", None),
        ("-1", None),
        ("-0", None),
        ("1.0", None),
        ("1e3", None),
        ("1E+3", None),
    ] {
        let value = read(text.as_bytes(), LIMITS).unwrap();
        assert_eq!(value, Value::Number(Number::parse(text).unwrap()), "{text}");
        assert_eq!(value.as_u64(), kept, "{text}");
    }
    assert_eq!(Value::String(String::from("1")).as_u64(), None);
}

#[test]
fn each_refusal_names_one_reason_and_a_place() {
    covers!("SEC-061");
    let mut long = b"\"".to_vec();
    long.resize(1025, b'a');
    assert_eq!(read(&long, LIMITS), Err(ReadError::TooLarge));
    assert_eq!(
        read(b"[[[[[1]]]]]", LIMITS),
        Err(ReadError::TooDeep(at(1, 5)))
    );
    assert_eq!(read(b"[[[[1]]]]", LIMITS).map(|_| ()), Ok(()));
    assert_eq!(
        read(b"{\"a\":1,\n \"a\":2}", LIMITS),
        Err(ReadError::RepeatedName(at(2, 2)))
    );
    for (text, place) in [
        (&b"{\"a\" 1}"[..], at(1, 6)),
        (b"[1,]", at(1, 4)),
        (b"01", at(1, 2)),
        (b"1.", at(1, 3)),
        (b"\"\x01\"", at(1, 2)),
        (b"\"\\ud800\"", at(1, 8)),
        (b"\"\\q\"", at(1, 3)),
        (b"tru", at(1, 4)),
        (b"", at(1, 1)),
        (b"{} {}", at(1, 4)),
        (b"\xff", at(1, 1)),
    ] {
        assert_eq!(
            read(text, LIMITS),
            Err(ReadError::NotJson(place)),
            "{:?}",
            String::from_utf8_lossy(text)
        );
    }
}

/// A document's `Debug` form names kinds and sizes, never a name or a value it holds.
#[test]
fn the_debug_form_shows_nothing_a_document_holds() {
    covers!("SEC-041");
    let value = read(
        br#"{"projectId": "demo-shown-nowhere", "owner": "person@example.com", "n": [7001, true]}"#,
        LIMITS,
    )
    .unwrap();
    assert_eq!(format!("{value:?}"), "Object(<3 members>)");
    let inner: Vec<String> = [
        value.get("projectId"),
        value.get("n"),
        value
            .get("n")
            .and_then(Value::as_array)
            .and_then(<[Value]>::first),
    ]
    .into_iter()
    .map(|part| format!("{part:?}"))
    .collect();
    assert_eq!(
        inner,
        [
            "Some(String(<18 characters>))",
            "Some(Array(<2 items>))",
            "Some(Number)"
        ]
    );
    // A number on its own, and the two kinds that hold one of a few values.
    let number = value.get("n").and_then(Value::as_array).unwrap()[0].clone();
    let Value::Number(number) = number else {
        panic!("a number")
    };
    assert_eq!(
        format!("{number:?} {:?} {:?}", Value::Null, Value::Bool(true)),
        "Number Null Bool"
    );
    let all = format!("{value:#?} {inner:?}");
    for hidden in ["demo-shown-nowhere", "person@example.com", "owner", "7001"] {
        assert!(!all.contains(hidden), "{hidden}");
    }
}

proptest! {
    #![proptest_config(config(512))]

    #[test]
    fn any_bytes_give_a_value_or_a_located_refusal(
        bytes in prop::collection::vec(any::<u8>(), 0..256),
    ) {
        covers!(P: "SEC-061", "ARC-004");
        match read(&bytes, LIMITS) {
            Ok(_) | Err(ReadError::TooLarge) => {}
            Err(refusal) => {
                let place = refusal.location().unwrap();
                prop_assert!(place.line >= 1 && place.column >= 1);
                // The refusal is a place and a reason: nothing of the input is in it.
                let shown = format!("{refusal:?}");
                prop_assert!(!shown.contains('"'));
            }
        }
    }

    #[test]
    fn any_json_document_is_read_back(value in json_value(3)) {
        covers!(P: "SEC-061", "ARC-004");
        let text = value.to_string();
        let limits = Limits { max_bytes: usize::MAX, max_depth: 8 };
        prop_assert!(read(text.as_bytes(), limits).is_ok(), "{}", text);
    }

    #[test]
    fn any_string_is_decoded_as_it_was_encoded(text in hostile_text(40)) {
        covers!(P: "SEC-061");
        let encoded = encode(&text);
        let limits = Limits { max_bytes: usize::MAX, max_depth: 1 };
        prop_assert_eq!(read(encoded.as_bytes(), limits).unwrap(), Value::String(text));
    }
}

/// `text` as a JSON string, every character below U+0020 and every quote and backslash escaped,
/// characters outside the BMP as surrogate pairs every other time.
fn encode(text: &str) -> String {
    let mut out = String::from("\"");
    for (index, c) in text.chars().enumerate() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c if u32::from(c) > 0xffff && index % 2 == 0 => {
                let mut units = [0_u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04X}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn number(text: &str) -> Number {
    match read(text.as_bytes(), LIMITS).unwrap() {
        Value::Number(number) => number,
        other => panic!("not a number: {other:?}"),
    }
}

/// Every number token is kept exactly as written, so an integer beyond 2⁵³ and a double both
/// survive; the accessors convert only on request (JOB-040's reader rule needs the form).
#[test]
fn a_number_keeps_its_token_and_converts_on_request() {
    covers!("SEC-061", "JOB-262");
    // token, fraction or exponent, as i64, as f64
    let cases: [(&str, bool, Option<i64>, Option<f64>); 11] = [
        ("-0", false, Some(0), Some(-0.0)),
        ("0", false, Some(0), Some(0.0)),
        ("1e400", true, None, None),
        ("-1e400", true, None, None),
        ("1e-400", true, None, Some(0.0)),
        (
            "9223372036854775807",
            false,
            Some(i64::MAX),
            Some(9.223_372_036_854_776e18),
        ),
        (
            "9223372036854775808",
            false,
            None,
            Some(9.223_372_036_854_776e18),
        ),
        (
            "-9223372036854775808",
            false,
            Some(i64::MIN),
            Some(-9.223_372_036_854_776e18),
        ),
        (
            "9007199254740993",
            false,
            Some(9_007_199_254_740_993),
            Some(9_007_199_254_740_992.0),
        ),
        // The emulator writes a large double with a capital E (KC-617).
        (
            "9.007199254740992E15",
            true,
            None,
            Some(9_007_199_254_740_992.0),
        ),
        ("42.5", true, None, Some(42.5)),
    ];
    for (text, marked, as_i64, as_f64) in cases {
        let number = number(text);
        assert_eq!(number.as_text(), text);
        assert_eq!(number.has_fraction_or_exponent(), marked, "{text}");
        assert_eq!(number.as_i64(), as_i64, "{text}");
        assert_eq!(
            number.as_f64().map(f64::to_bits),
            as_f64.map(f64::to_bits),
            "{text}"
        );
        assert_eq!(Number::parse(text).as_ref(), Some(&number), "{text}");
        // Written back as the token it was.
        assert_eq!(write(&Value::Number(number), Style::Compact), text);
    }
    for refused in [
        "01", "-01", "00", "+1", ".5", "1.", "1e", "1e+", "-", "--1", " 1", "1 ", "0x10", "NaN",
        "Infinity", "",
    ] {
        assert_eq!(Number::parse(refused), None, "{refused:?}");
    }
    assert!(matches!(read(b"012", LIMITS), Err(ReadError::NotJson(_))));
    assert!(matches!(read(b"-", LIMITS), Err(ReadError::NotJson(_))));
}

/// The examples of RFC 8785, appendix B, by their IEEE 754 bits, and the boundary cases of
/// JOB-262: ECMAScript's shortest form, written by hand from the shortest digits.
#[test]
fn a_double_is_written_in_the_shortest_form_of_rfc_8785() {
    covers!("JOB-262");
    for (bits, expected) in [
        (0x0000_0000_0000_0000_u64, Some("0")),
        (0x8000_0000_0000_0000, Some("0")),
        (0x0000_0000_0000_0001, Some("5e-324")),
        (0x8000_0000_0000_0001, Some("-5e-324")),
        (0x7fef_ffff_ffff_ffff, Some("1.7976931348623157e+308")),
        (0xffef_ffff_ffff_ffff, Some("-1.7976931348623157e+308")),
        (0x4340_0000_0000_0000, Some("9007199254740992")),
        (0xc340_0000_0000_0000, Some("-9007199254740992")),
        (0x4430_0000_0000_0000, Some("295147905179352830000")),
        (0x7fff_ffff_ffff_ffff, None),
        (0x7ff0_0000_0000_0000, None),
        (0x44b5_2d02_c7e1_4af5, Some("9.999999999999997e+22")),
        (0x44b5_2d02_c7e1_4af6, Some("1e+23")),
        (0x44b5_2d02_c7e1_4af7, Some("1.0000000000000001e+23")),
        (0x444b_1ae4_d6e2_ef4e, Some("999999999999999700000")),
        (0x444b_1ae4_d6e2_ef4f, Some("999999999999999900000")),
        (0x444b_1ae4_d6e2_ef50, Some("1e+21")),
        (0x3eb0_c6f7_a0b5_ed8c, Some("9.999999999999997e-7")),
        (0x3eb0_c6f7_a0b5_ed8d, Some("0.000001")),
        (0x41b3_de43_5555_5553, Some("333333333.3333332")),
        (0x41b3_de43_5555_5554, Some("333333333.33333325")),
        (0x41b3_de43_5555_5555, Some("333333333.3333333")),
        (0x41b3_de43_5555_5556, Some("333333333.3333334")),
        (0x41b3_de43_5555_5557, Some("333333333.33333343")),
        (0xbecb_f647_612f_3696, Some("-0.0000033333333333333333")),
        (0x4314_3ff3_c1cb_0959, Some("1424953923781206.2")),
    ] {
        let written = Number::from_f64(f64::from_bits(bits));
        assert_eq!(
            written.as_ref().map(Number::as_text),
            expected,
            "{bits:#018x}"
        );
    }
    for (value, expected) in [
        (1e21, "1e+21"),
        (1e20, "100000000000000000000"),
        (1e-7, "1e-7"),
        (1e-6, "0.000001"),
        (1.5e-7, "1.5e-7"),
        (5e-324, "5e-324"),
        (1.797_693_134_862_315_7e308, "1.7976931348623157e+308"),
        (0.1, "0.1"),
        (42.0, "42"),
        (-42.5, "-42.5"),
        (123_456.789, "123456.789"),
        (f64::NEG_INFINITY, ""),
    ] {
        let written = Number::from_f64(value).map(|number| number.as_text().to_owned());
        assert_eq!(written.unwrap_or_default(), expected, "{value:e}");
    }
    // 9007199254740993 has no double: as a double it is 2⁵³, which is why Typed JSON writes
    // such an integer as `$int`.
    assert_eq!(
        number("9007199254740993").as_f64(),
        Some(9_007_199_254_740_992.0)
    );
}

/// Strings are escaped exactly as RFC 8785, section 3.2.2.2, says, by the one string writer.
#[test]
fn strings_are_escaped_as_rfc_8785_says() {
    covers!("JOB-262");
    let text = "\u{8}\t\n\u{c}\r\u{0}\u{1}\u{1f}\"\\/\u{7f}\u{2028}é😀";
    let written = write(&Value::String(text.to_owned()), Style::Compact);
    assert_eq!(
        written,
        "\"\\b\\t\\n\\f\\r\\u0000\\u0001\\u001f\\\"\\\\/\u{7f}\u{2028}é😀\""
    );
    assert_eq!(
        read(written.as_bytes(), LIMITS).unwrap(),
        Value::String(text.to_owned())
    );
}

/// The three layouts: compact, indented by two spaces, and canonical with members sorted by
/// UTF-16 code units, which differs from UTF-8 order past U+FFFF.
#[test]
fn the_writer_lays_out_compact_indented_and_canonical() {
    covers!("JOB-262");
    let value = read(
        "{\"b\": [1, {}, []], \"a\": {\"\u{ff61}\": 1, \"\u{1f600}\": 2, \"\": 3}}".as_bytes(),
        LIMITS,
    )
    .unwrap();
    assert_eq!(
        write(&value, Style::Compact),
        "{\"b\":[1,{},[]],\"a\":{\"\u{ff61}\":1,\"\u{1f600}\":2,\"\":3}}"
    );
    assert_eq!(
        write(&value, Style::Indented),
        "{\n  \"b\": [\n    1,\n    {},\n    []\n  ],\n  \"a\": {\n    \"\u{ff61}\": 1,\n    \"\u{1f600}\": 2,\n    \"\": 3\n  }\n}"
    );
    assert_eq!(
        write(&value, Style::Canonical),
        "{\"a\":{\"\":3,\"\u{1f600}\":2,\"\u{ff61}\":1},\"b\":[1,{},[]]}"
    );
    assert!(compare_utf16("\u{1f600}", "\u{ff61}").is_lt());
    assert!("\u{1f600}" > "\u{ff61}");
    for style in [Style::Compact, Style::Indented, Style::Canonical] {
        let text = write(&value, style);
        let again = read(text.as_bytes(), LIMITS).unwrap();
        assert_eq!(
            write(&again, Style::Canonical),
            write(&value, Style::Canonical)
        );
    }
}
