use super::{Limits, Location, ReadError, Value, read};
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
        assert_eq!(value, Value::Number(kept), "{text}");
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
