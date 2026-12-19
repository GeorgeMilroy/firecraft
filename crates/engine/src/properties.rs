//! Property tests of ARC-004 for the engine: the JSON parameters a command receives from the CLI
//! (an argument, a file or standard input) and later from the automation interface, and the
//! command ID they name.
//!
//! The parameter reader's contract (see [`crate::params`]) is that it reads JSON exactly as
//! `serde_json` does, minus what it refuses on purpose: an object that gives a key twice, a
//! struct written as an array, a unit variant written as an object, an `f32` beyond its range.
//! The properties compare it with `serde_json` on the same input.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: counts and depths of a few hundred"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::Arc;

use firecraft_model::{Category, UtcTime};
use firecraft_ports::fakes::{FakeClock, FakeLogSink, FakeSpawner, block_on};
use firecraft_ports::{CapabilityReport, Logger, PlatformKind};
use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{DELIMITERS, config, hostile_text, json_key, json_value};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::params::{PARAMS_DUPLICATE_KEY, PARAMS_MALFORMED, from_value, parse_json};
use crate::{About, BuildInfo, Engine, NOT_FOUND, Ports, commands};

/// A JSON document as text is written: an object is a list of entries, so a key can be given
/// twice, and a number is the text of its literal.
#[derive(Clone, Debug)]
enum Node {
    Null,
    Bool(bool),
    Number(String),
    Text(String, Escape),
    Array(Vec<Node>),
    Object(Vec<((String, Escape), Node)>),
}

/// How a string is written.
#[derive(Clone, Copy, Debug)]
enum Escape {
    /// As serde_json writes it: only what must be escaped.
    Minimal,
    /// Every character as `\uXXXX`, characters beyond the BMP as surrogate pairs.
    Everything,
}

fn write_string(out: &mut String, text: &str, escape: Escape) {
    match escape {
        Escape::Minimal => out.push_str(&serde_json::to_string(text).unwrap()),
        Escape::Everything => {
            out.push('"');
            let mut units = [0_u16; 2];
            for c in text.chars() {
                for unit in c.encode_utf16(&mut units) {
                    let _ = write!(out, "\\u{unit:04x}");
                }
            }
            out.push('"');
        }
    }
}

impl Node {
    fn write(&self, out: &mut String, spaced: bool) {
        let comma = if spaced { ", " } else { "," };
        let colon = if spaced { ": " } else { ":" };
        match self {
            Self::Null => out.push_str("null"),
            Self::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
            Self::Number(literal) => out.push_str(literal),
            Self::Text(text, escape) => write_string(out, text, *escape),
            Self::Array(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push_str(comma);
                    }
                    item.write(out, spaced);
                }
                out.push(']');
            }
            Self::Object(entries) => {
                out.push('{');
                for (index, ((key, escape), value)) in entries.iter().enumerate() {
                    if index > 0 {
                        out.push_str(comma);
                    }
                    write_string(out, key, *escape);
                    out.push_str(colon);
                    value.write(out, spaced);
                }
                out.push('}');
            }
        }
    }

    /// Whether any object, at any depth, gives a key twice once escapes are decoded.
    fn repeats_a_key(&self) -> bool {
        match self {
            Self::Array(items) => items.iter().any(Self::repeats_a_key),
            Self::Object(entries) => {
                let mut seen = BTreeSet::new();
                entries
                    .iter()
                    .any(|((key, _), _)| !seen.insert(key.as_str()))
                    || entries.iter().any(|(_, value)| value.repeats_a_key())
            }
            _ => false,
        }
    }
}

fn escape() -> impl Strategy<Value = Escape> {
    prop_oneof![3 => Just(Escape::Minimal), 1 => Just(Escape::Everything)]
}

/// Number literals: ordinary, at the edges of the integer types, and beyond `f64`.
fn number_literal() -> impl Strategy<Value = String> {
    prop_oneof![
        any::<i64>().prop_map(|n| n.to_string()),
        any::<u64>().prop_map(|n| n.to_string()),
        any::<f64>()
            .prop_filter("finite", |f| f.is_finite())
            .prop_map(|f| format!("{f:e}")),
        prop::sample::select(
            &[
                "0",
                "-0",
                "0.0",
                "-0.0",
                "1e308",
                "1.7976931348623157e308",
                "1e309",
                "-1e400",
                "5e-324",
                "1e-400",
                "18446744073709551616",
                "-9223372036854775809",
                "123456789012345678901234567890",
                "3.4028235e38",
                "1E2",
                "1e+2",
                "1.5e-0",
            ][..]
        )
        .prop_map(String::from),
    ]
}

/// Documents with keys drawn from a few names, so that repeats are common, written with either
/// escaping.
fn document() -> impl Strategy<Value = Node> {
    let leaf = prop_oneof![
        Just(Node::Null),
        any::<bool>().prop_map(Node::Bool),
        number_literal().prop_map(Node::Number),
        (hostile_text(8), escape()).prop_map(|(text, escape)| Node::Text(text, escape)),
    ];
    leaf.prop_recursive(6, 64, 5, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..5).prop_map(Node::Array),
            prop::collection::vec(
                (
                    (
                        prop_oneof![
                            4 => prop::sample::select(&["a", "b", "A", "\u{e9}", "e\u{301}",
                                                        "\u{1F600}", "", "a\u{0}"][..])
                                .prop_map(String::from),
                            1 => json_key(),
                        ],
                        escape(),
                    ),
                    inner,
                ),
                0..5,
            )
            .prop_map(Node::Object),
        ]
    })
}

/// Text near JSON: a valid document with characters inserted or removed, or any text.
fn json_like_text() -> impl Strategy<Value = String> {
    prop_oneof![
        3 => (
            json_value(5),
            prop::collection::vec(
                (any::<prop::sample::Index>(), prop::option::of(prop::sample::select(DELIMITERS))),
                0..4,
            ),
        )
            .prop_map(|(value, edits)| {
                let mut chars: Vec<char> = value.to_string().chars().collect();
                for (index, edit) in edits {
                    let at = index.index(chars.len() + 1);
                    match edit {
                        Some(c) => chars.insert(at, c),
                        None if at < chars.len() => {
                            chars.remove(at);
                        }
                        None => {}
                    }
                }
                chars.into_iter().collect()
            }),
        1 => hostile_text(40),
        1 => prop::sample::select(&[
            "", " ", "\u{feff}{}", "{} ", "{}{}", "[", "]", "{\"a\":}", "{\"a\" 1}", "[1,]",
            "[01]", "NaN", "Infinity", "\"\\ud800\"", "\"\\udc00\\ud800\"", "\"\\u00\"", "'a'",
            "{\"a\":1,\"a\":2}", "{\"a\":1,\"\\u0061\":2}", "tru", "nul", "-", "1.", ".1",
        ][..])
        .prop_map(String::from),
    ]
}

/// Nesting `depth` deep, of arrays or of objects.
fn deep(depth: usize, objects: bool) -> String {
    if objects {
        format!("{}1{}", "{\"a\":".repeat(depth), "}".repeat(depth))
    } else {
        format!("{}1{}", "[".repeat(depth), "]".repeat(depth))
    }
}

proptest! {
    #![proptest_config(config(5_000))]

    /// Any text gives the value serde_json gives, or an error with a line and a column that
    /// does not repeat the text; serde_json's refusals are refusals here too.
    #[test]
    fn the_reader_accepts_what_serde_json_accepts_and_says_where_it_fails(
        text in json_like_text(),
    ) {
        covers!(P: "ARC-004");
        let ours = parse_json(&text);
        let theirs = serde_json::from_str::<Value>(&text);
        match (&ours, &theirs) {
            (Ok(value), Ok(expected)) => prop_assert_eq!(value, expected),
            (Ok(_), Err(_)) => prop_assert!(false, "{text:?} accepted, serde_json refuses it"),
            (Err(error), _) => {
                prop_assert_eq!(error.category(), Category::InvalidInput);
                prop_assert!(error.fact("line").is_some() && error.fact("column").is_some());
                if theirs.is_ok() {
                    prop_assert_eq!(error.code(), PARAMS_DUPLICATE_KEY, "{:?}", text);
                } else {
                    prop_assert!(
                        error.code() == PARAMS_MALFORMED || error.code() == PARAMS_DUPLICATE_KEY
                    );
                }
            }
        }
    }

    /// A document is refused for a repeated key exactly when one of its objects gives a key
    /// twice, however the keys are escaped; otherwise it reads as serde_json reads it.
    #[test]
    fn a_repeated_key_is_refused_exactly_when_an_object_repeats_one(
        node in document(),
        spaced in any::<bool>(),
    ) {
        covers!(P: "ARC-004");
        let mut text = String::new();
        node.write(&mut text, spaced);
        let ours = parse_json(&text);
        let theirs = serde_json::from_str::<Value>(&text);
        if node.repeats_a_key() {
            prop_assert!(ours.is_err(), "{text}");
            if theirs.is_ok() {
                prop_assert_eq!(ours.unwrap_err().code(), PARAMS_DUPLICATE_KEY, "{}", text);
            }
        } else {
            prop_assert_eq!(ours.ok(), theirs.ok(), "{}", text);
        }
    }

    /// Nesting of any depth is read as serde_json reads it: up to its limit, and refused beyond,
    /// never by overflowing the stack.
    #[test]
    fn nesting_of_any_depth_is_read_or_refused_as_serde_json_does(
        depth in prop_oneof![0_usize..200, 1_000_usize..20_000],
        objects in any::<bool>(),
    ) {
        covers!(P: "ARC-004");
        let text = deep(depth, objects);
        let ours = parse_json(&text);
        let theirs = serde_json::from_str::<Value>(&text);
        prop_assert_eq!(ours.is_ok(), theirs.is_ok(), "depth {}", depth);
        if let Ok(value) = ours {
            // The value then goes to the typed reader, which must not overflow on it either, and
            // reads it whole at any depth serde_json gives.
            let read = from_value::<Value>(&value).ok();
            prop_assert_eq!(read.as_ref(), Some(&value), "depth {}", depth);
            let _ = from_value::<Query>(&value);
        }
    }

    /// Any number is read as an `f32` exactly when it is within the range of `f32`, and then as
    /// the nearest `f32`, as serde_json reads it; beyond the range it is refused rather than made
    /// infinite.
    #[test]
    fn an_f32_is_read_only_within_its_range(
        number in prop_oneof![
            any::<f64>(),
            -4.0e38_f64..4.0e38,
            Just(f64::from(f32::MAX)),
            Just(-f64::from(f32::MAX)),
            Just(f64::MAX),
        ],
    ) {
        covers!(P: "ARC-004");
        let Some(value) = serde_json::Number::from_f64(number).map(Value::Number) else {
            return Ok(());
        };
        let ours = from_value::<f32>(&value);
        if number.abs() <= f64::from(f32::MAX) {
            prop_assert_eq!(ours.ok(), serde_json::from_value::<f32>(value).ok(), "{}", number);
        } else {
            prop_assert!(ours.is_err(), "{} read as {:?}", number, ours);
        }
    }
}

// Types that parameters are made of, as in the reader's own tests.

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Query {
    collection: String,
    limit: Option<u32>,
    #[serde(default)]
    filters: Vec<Filter>,
    #[serde(default)]
    labels: BTreeMap<String, u8>,
    #[serde(default)]
    order: Order,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Filter {
    field: String,
    op: Op,
    value: i64,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Op {
    Equal,
    Between { low: i64, high: i64 },
}

#[derive(Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Order {
    #[default]
    Ascending,
    Descending,
}

#[derive(Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
enum Greek {
    Alpha,
    Beta(u8),
}

#[derive(Debug, Deserialize, PartialEq)]
enum Shape {
    Unit,
    Size(f32),
    Pair(u8, String),
    Box { side: f64 },
}

/// Newtype and tuple variants only: no exception of the reader applies to them.
#[derive(Debug, Deserialize, PartialEq)]
enum Wrapped {
    Number(i32),
    Pair(bool, Option<String>),
}

/// What the reader and serde_json make of `value` as a `T`: when both accept they agree, and the
/// reader accepts nothing serde_json refuses. With `exact`, they accept the same values, for types
/// that none of the reader's documented refusals touches.
fn compare<T: DeserializeOwned + PartialEq + std::fmt::Debug>(
    value: &Value,
    exact: bool,
) -> Result<(), TestCaseError> {
    let ours = from_value::<T>(value);
    let theirs = serde_json::from_value::<T>(value.clone());
    match (&ours, &theirs) {
        (Ok(a), Ok(b)) => prop_assert_eq!(a, b, "{}", value),
        (Ok(_), Err(_)) => {
            return Err(TestCaseError::fail(format!(
                "{value} accepted as {}, serde_json refuses it",
                std::any::type_name::<T>()
            )));
        }
        (Err(error), Ok(_)) if exact => {
            return Err(TestCaseError::fail(format!(
                "{value} refused as {} ({error}), serde_json accepts it",
                std::any::type_name::<T>()
            )));
        }
        (Err(error), _) => {
            prop_assert_eq!(error.category(), Category::InvalidInput);
            prop_assert_eq!(error.code().as_str(), "command.params.invalid");
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(config(3_000))]

    /// Any JSON value, read as any parameter type, gives what serde_json gives or a refusal that
    /// names the problem and the path without repeating the value; it never accepts what
    /// serde_json refuses, and for types none of its exceptions touches, it refuses nothing that
    /// serde_json accepts.
    #[test]
    fn typed_parameters_are_read_as_serde_json_reads_them(value in json_value(4)) {
        covers!(P: "ARC-004");
        compare::<Query>(&value, false)?;
        compare::<Shape>(&value, false)?;
        compare::<f32>(&value, false)?;
        compare::<BTreeMap<Greek, u8>>(&value, false)?;
        compare::<BTreeMap<u32, u8>>(&value, true)?;
        compare::<BTreeMap<i64, bool>>(&value, true)?;
        compare::<BTreeMap<u128, Value>>(&value, true)?;
        compare::<Vec<Option<i64>>>(&value, true)?;
        compare::<(u8, String, bool)>(&value, true)?;
        compare::<BTreeMap<String, Vec<u16>>>(&value, true)?;
        compare::<BTreeMap<bool, u8>>(&value, true)?;
        compare::<Option<char>>(&value, true)?;
        compare::<Wrapped>(&value, true)?;
        compare::<Vec<Wrapped>>(&value, true)?;
        compare::<f64>(&value, true)?;
        compare::<Value>(&value, true)?;
        // What the reader refuses on purpose (see its documentation): a struct written as an
        // array, a unit variant written as an object, and an `f32` beyond its range.
        if value.is_array() {
            prop_assert!(from_value::<Query>(&value).is_err(), "{}", value);
        }
        if value.as_object().is_some_and(|map| map.len() == 1 && map.contains_key("Unit")) {
            prop_assert!(from_value::<Shape>(&value).is_err(), "{}", value);
        }
        if let Ok(number) = from_value::<f32>(&value) {
            prop_assert!(number.is_finite(), "{}", value);
        }
        // A refusal names only what the type declares, and `*` for data (SEC-040).
        if let Err(error) = from_value::<Query>(&value) {
            for fact in error.facts() {
                if let Some(text) = fact.value.as_text() {
                    prop_assert!(text == "*" || DECLARED.contains(&text), "{text:?} in {error}");
                }
            }
        }
    }
}

/// The text a refusal of a `Query` may show: the names its types declare and the problems.
const DECLARED: &[&str] = &[
    "collection",
    "limit",
    "filters",
    "labels",
    "order",
    "field",
    "op",
    "value",
    "equal",
    "between",
    "low",
    "high",
    "ascending",
    "descending",
    "invalid_type",
    "invalid_value",
    "invalid_length",
    "unknown_field",
    "unknown_variant",
    "missing_field",
    "duplicate_field",
    "invalid",
];

/// An engine with the built-in commands, on the fakes.
fn engine() -> (Engine, FakeSpawner) {
    let spawner = FakeSpawner::new();
    let clock = FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000));
    let registry = commands::registry(About {
        build: BuildInfo {
            version: "1.2.3",
            commit: "0123456789abcdef0123456789abcdef01234567",
            date: "2026-12-19",
        },
        platform: PlatformKind::Desktop,
        capabilities: CapabilityReport::new(),
    })
    .unwrap();
    let ports = Ports {
        spawner: Arc::new(spawner.clone()),
        clock: Arc::new(clock.clone()),
        logger: Logger::new(Arc::new(FakeLogSink::new()), Arc::new(clock)),
    };
    (Engine::new(registry, ports, None), spawner)
}

proptest! {
    #![proptest_config(config(500))]

    /// Any command ID with any parameters, as the CLI passes them on, ends with an outcome: a
    /// result, or a refusal of the ID or of the parameters.
    #[test]
    fn any_command_id_with_any_parameters_ends_with_an_outcome(
        id in prop_oneof![
            prop::sample::select(&["app.info", "app.infos", "App.info", "app.info ", "app..info",
                                   "a.b", "a.b.c.d", "", ".", "app.info\u{0}"][..])
                .prop_map(String::from),
            hostile_text(80),
        ],
        params in prop_oneof![Just(Value::Object(serde_json::Map::new())), json_value(4)],
    ) {
        covers!(P: "ARC-004");
        let (engine, spawner) = engine();
        let mut invocation = engine.invoke(&id, &params);
        spawner.run_until_stalled();
        let outcome = block_on(invocation.outcome());
        prop_assert!(outcome.is_some(), "{id:?} with {params} did not end");
        let outcome = outcome.unwrap();
        if id == "app.info" {
            let empty = params.as_object().is_some_and(serde_json::Map::is_empty);
            prop_assert_eq!(outcome.is_ok(), empty, "{}", params);
            if let Err(error) = outcome {
                prop_assert_eq!(error.code().as_str(), "command.params.invalid");
            }
        } else {
            let error = outcome.unwrap_err();
            prop_assert_eq!(error.category(), Category::NotFound);
            prop_assert_eq!(error.code(), NOT_FOUND);
        }
    }
}
