//! Property tests of ARC-004 for the engine: the JSON parameters a command receives from the CLI
//! (an argument, a file or standard input) and later from the automation interface, and the
//! command ID they name.
//!
//! The parameter reader's contract (see [`crate::params`]) is that it reads JSON exactly as
//! `serde_json` does, minus what it refuses on purpose: an object that gives a key twice, a
//! struct written as an array, a unit variant written as an object, an `f32` beyond its range,
//! and the integer key `-0`, which serde_json reads as `0` for an `i128` key only. The
//! properties compare it with `serde_json` on the same input, which is built for each parameter
//! type as a value of that type with at most one thing wrong, so that both acceptance and every
//! kind of refusal are reached.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: counts and depths of a few hundred"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::sync::Arc;

use firecraft_model::{Category, FactValue, UtcTime};
use firecraft_ports::fakes::{FakeClock, FakeLogSink, FakeSpawner, block_on};
use firecraft_ports::{CapabilityReport, Logger, PlatformKind};
use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::proptest::sample::Index;
use firecraft_testkit::property::proptest::strategy::{BoxedStrategy, Union};
use firecraft_testkit::property::{
    DELIMITERS, KEYS, config, draw, hostile_text, json_key, json_value,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Number, Value, json};

use crate::params::{PARAMS_DUPLICATE_KEY, PARAMS_MALFORMED, from_value, parse_json};
use crate::{About, BuildInfo, Caller, Engine, NOT_FOUND, Ports, commands};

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

/// Where the first repeated key of a document is, as the reader must report it: the byte just
/// past the key's closing quote, and the steps from the root to the object that holds it (an
/// array index as its number, an object's value as `*`).
type Repeat = (usize, Vec<String>);

impl Node {
    /// Writes the node with `comma` between items and `colon` after keys, and records in
    /// `repeat` the first key, in the order of the text, that its object has given before: the
    /// one at which a reader of the text meets a repeat. `path` is the way to this node.
    fn write_laid_out(
        &self,
        out: &mut String,
        comma: &str,
        colon: &str,
        path: &mut Vec<String>,
        repeat: &mut Option<Repeat>,
    ) {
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
                    path.push(index.to_string());
                    item.write_laid_out(out, comma, colon, path, repeat);
                    path.pop();
                }
                out.push(']');
            }
            Self::Object(entries) => {
                out.push('{');
                let mut seen = BTreeSet::new();
                for (index, ((key, escape), value)) in entries.iter().enumerate() {
                    if index > 0 {
                        out.push_str(comma);
                    }
                    write_string(out, key, *escape);
                    if !seen.insert(key.as_str()) && repeat.is_none() {
                        *repeat = Some((out.len(), path.clone()));
                    }
                    out.push_str(colon);
                    path.push(String::from("*"));
                    value.write_laid_out(out, comma, colon, path, repeat);
                    path.pop();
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
    /// does not repeat the text (its facts are the line, the column and a path of numbers and
    /// `*`, none of them text from the input); serde_json's refusals are refusals here too.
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
                for fact in error.facts() {
                    let name = fact.name.as_str();
                    prop_assert!(matches!(name, "line" | "column" | "path"), "{name}");
                    if let Some(text) = fact.value.as_text() {
                        prop_assert!(name == "path" && text == "*", "{name}={text:?}");
                    }
                }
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
        (comma, colon) in prop::sample::select(&[(",", ":"), (", ", ": "), (",\n", ":\n  ")][..]),
    ) {
        covers!(P: "ARC-004");
        let mut text = String::new();
        let mut repeat = None;
        node.write_laid_out(&mut text, comma, colon, &mut Vec::new(), &mut repeat);
        let ours = parse_json(&text);
        let theirs = serde_json::from_str::<Value>(&text);
        prop_assert_eq!(node.repeats_a_key(), repeat.is_some());
        if let Some((end, steps)) = repeat {
            prop_assert!(ours.is_err(), "{text}");
            if theirs.is_ok() {
                // The text is JSON but for the repeat, so the refusal is at the repeated key: the
                // line and the column (counted in bytes from 1) of its closing quote, and the
                // path of the object that holds it.
                let error = ours.unwrap_err();
                prop_assert_eq!(error.code(), PARAMS_DUPLICATE_KEY, "{}", text);
                let before = text.get(..end).unwrap_or_default();
                let line = before.matches('\n').count() + 1;
                let column = end - before.rfind('\n').map_or(0, |at| at + 1);
                prop_assert_eq!(error.fact("line"), Some(FactValue::from(line)), "{}", text);
                prop_assert_eq!(error.fact("column"), Some(FactValue::from(column)), "{}", text);
                let path: Vec<String> = error
                    .facts()
                    .iter()
                    .filter(|fact| fact.name == "path")
                    .map(|fact| fact.value.to_string())
                    .collect();
                prop_assert_eq!(path, steps, "{}", text);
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
    /// infinite, also in the band just above `f32::MAX` that rounding would bring back to it
    /// (up to `f32::MAX` plus half a unit in the last place), which serde_json reads as `f32::MAX`.
    #[test]
    fn an_f32_is_read_only_within_its_range(
        number in prop_oneof![
            any::<f64>(),
            -4.0e38_f64..4.0e38,
            Just(f64::from(f32::MAX)),
            Just(-f64::from(f32::MAX)),
            Just(f64::MAX),
            f64::from(f32::MAX)..F32_ROUNDING_LIMIT,
            -F32_ROUNDING_LIMIT..-f64::from(f32::MAX),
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

/// `f32::MAX` plus half a unit in the last place (2^103): an `f64` below it rounds to
/// `f32::MAX` when cast to `f32`, one at or above it to infinity.
const F32_ROUNDING_LIMIT: f64 = 3.402_823_567_797_336_6e38;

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

/// The parameter types the typed property reads every value as, each with a generator of its
/// own values below.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Target {
    Query,
    Shape,
    F32,
    GreekMap,
    U32Map,
    I64Map,
    U128Map,
    I128Map,
    OptionalI64s,
    Triple,
    StringMap,
    BoolMap,
    OptionalChar,
    Wrapped,
    WrappedList,
    F64,
}

const TARGETS: [Target; 16] = [
    Target::Query,
    Target::Shape,
    Target::F32,
    Target::GreekMap,
    Target::U32Map,
    Target::I64Map,
    Target::U128Map,
    Target::I128Map,
    Target::OptionalI64s,
    Target::Triple,
    Target::StringMap,
    Target::BoolMap,
    Target::OptionalChar,
    Target::Wrapped,
    Target::WrappedList,
    Target::F64,
];

fn text() -> impl Strategy<Value = Value> {
    hostile_text(8).prop_map(Value::String)
}

fn u8_value() -> impl Strategy<Value = Value> {
    prop_oneof![any::<u8>(), Just(0_u8), Just(u8::MAX)].prop_map(Value::from)
}

fn i64_value() -> impl Strategy<Value = Value> {
    prop_oneof![any::<i64>(), -3_i64..3, Just(i64::MIN), Just(i64::MAX)].prop_map(Value::from)
}

fn f32_value() -> impl Strategy<Value = Value> {
    prop_oneof![any::<f32>(), Just(f32::MAX), Just(f32::MIN), Just(0.5_f32)]
        .prop_filter_map("finite", |f| {
            Number::from_f64(f64::from(f)).map(Value::Number)
        })
}

fn f64_value() -> impl Strategy<Value = Value> {
    any::<f64>().prop_filter_map("finite", |f| Number::from_f64(f).map(Value::Number))
}

/// An object of up to four entries with keys of `key` and values of `value`.
fn object(
    key: impl Strategy<Value = String>,
    value: impl Strategy<Value = Value>,
) -> impl Strategy<Value = Value> {
    prop::collection::vec((key, value), 0..4)
        .prop_map(|entries| Value::Object(entries.into_iter().collect::<Map<_, _>>()))
}

/// An integer key as JSON writes it.
fn integer_key<T: Arbitrary + ToString>() -> impl Strategy<Value = String> {
    any::<T>().prop_map(|key| key.to_string())
}

fn filter_value() -> impl Strategy<Value = Value> {
    (
        text(),
        prop_oneof![
            Just(json!("equal")),
            (i64_value(), i64_value())
                .prop_map(|(low, high)| json!({"between": {"low": low, "high": high}})),
        ],
        i64_value(),
    )
        .prop_map(|(field, op, value)| json!({"field": field, "op": op, "value": value}))
}

fn wrapped_value() -> impl Strategy<Value = Value> {
    prop_oneof![
        any::<i32>().prop_map(|n| json!({"Number": n})),
        (any::<bool>(), prop::option::of(text()))
            .prop_map(|(flag, text)| json!({"Pair": [flag, text]})),
    ]
}

/// A value that `target` reads: every field, variant and key in a form the type declares.
fn valid(target: Target) -> BoxedStrategy<Value> {
    match target {
        Target::Query => (
            text(),
            prop_oneof![
                Just(None),
                Just(Some(Value::Null)),
                any::<u32>().prop_map(|n| Some(Value::from(n))),
            ],
            prop::option::of(prop::collection::vec(filter_value(), 0..3)),
            prop::option::of(object(hostile_text(6), u8_value())),
            prop::option::of(prop::sample::select(&["ascending", "descending"][..])),
        )
            .prop_map(|(collection, limit, filters, labels, order)| {
                let mut query = Map::new();
                query.insert(String::from("collection"), collection);
                if let Some(limit) = limit {
                    query.insert(String::from("limit"), limit);
                }
                if let Some(filters) = filters {
                    query.insert(String::from("filters"), Value::Array(filters));
                }
                if let Some(labels) = labels {
                    query.insert(String::from("labels"), labels);
                }
                if let Some(order) = order {
                    query.insert(String::from("order"), json!(order));
                }
                Value::Object(query)
            })
            .boxed(),
        Target::Shape => prop_oneof![
            3 => Just(json!("Unit")),
            1 => f32_value().prop_map(|size| json!({"Size": size})),
            1 => (u8_value(), text()).prop_map(|(n, text)| json!({"Pair": [n, text]})),
            1 => f64_value().prop_map(|side| json!({"Box": {"side": side}})),
        ]
        .boxed(),
        Target::F32 => f32_value().boxed(),
        Target::GreekMap => object(Just(String::from("Alpha")), u8_value()).boxed(),
        Target::U32Map => object(integer_key::<u32>(), u8_value()).boxed(),
        Target::I64Map => object(integer_key::<i64>(), any::<bool>().prop_map(Value::Bool)).boxed(),
        Target::U128Map => object(integer_key::<u128>(), json_value(1)).boxed(),
        Target::I128Map => object(integer_key::<i128>(), u8_value()).boxed(),
        Target::OptionalI64s => {
            prop::collection::vec(prop_oneof![Just(Value::Null), i64_value()], 0..5)
                .prop_map(Value::Array)
                .boxed()
        }
        Target::Triple => (u8_value(), text(), any::<bool>())
            .prop_map(|(n, text, flag)| json!([n, text, flag]))
            .boxed(),
        Target::StringMap => object(
            hostile_text(6),
            prop::collection::vec(any::<u16>().prop_map(Value::from), 0..3).prop_map(Value::Array),
        )
        .boxed(),
        Target::BoolMap => object(
            prop::sample::select(&["true", "false"][..]).prop_map(String::from),
            u8_value(),
        )
        .boxed(),
        Target::OptionalChar => prop_oneof![
            Just(Value::Null),
            any::<char>().prop_map(|c| Value::String(c.to_string())),
        ]
        .boxed(),
        Target::Wrapped => wrapped_value().boxed(),
        Target::WrappedList => prop::collection::vec(wrapped_value(), 0..4)
            .prop_map(Value::Array)
            .boxed(),
        Target::F64 => f64_value().boxed(),
    }
}

/// One thing wrong with a value, applied at a node chosen by an index.
#[derive(Clone, Debug)]
enum Mutation {
    /// The node becomes a value of another kind.
    WrongType(Value),
    /// An object loses an entry.
    DropEntry(Index),
    /// An object gains an entry.
    ExtraEntry(String, Value),
    /// A number becomes one at the edge of, or beyond, an integer or float type.
    OutOfRange(Number),
    /// A key of an object is respelled as JSON does not write it, or in another case.
    Respell(Index, u8),
    /// An object is written as the array of its values (a struct as a tuple).
    AsArray,
    /// A string is written as an object holding it (a unit variant as `{"Unit": null}`).
    AsObject,
}

fn mutation() -> impl Strategy<Value = Mutation> {
    prop_oneof![
        2 => json_value(1).prop_map(Mutation::WrongType),
        1 => any::<Index>().prop_map(Mutation::DropEntry),
        1 => (prop::sample::select(KEYS).prop_map(String::from), json_value(0))
            .prop_map(|(key, value)| Mutation::ExtraEntry(key, value)),
        2 => prop::sample::select(&OUT_OF_RANGE[..]).prop_filter_map("finite", |n| {
            Number::from_f64(n).map(|number| {
                // Integers stay integers, so that a key or an integer field reads them as such.
                if n.fract() == 0.0 && n.abs() < 9.0e18 {
                    #[allow(clippy::cast_possible_truncation, reason = "an integer below 2^63")]
                    Number::from(n as i64)
                } else {
                    number
                }
            })
        })
        .prop_map(Mutation::OutOfRange),
        3 => (any::<Index>(), 0_u8..8).prop_map(|(at, how)| Mutation::Respell(at, how)),
        2 => Just(Mutation::AsArray),
        2 => Just(Mutation::AsObject),
    ]
}

/// Numbers just past the ends of the integer types, and floats past `f32`.
const OUT_OF_RANGE: [f64; 14] = [
    256.0,
    -1.0,
    -129.0,
    128.0,
    65_536.0,
    -32_769.0,
    4_294_967_296.0,
    2_147_483_648.0,
    -2_147_483_649.0,
    1.5,
    -0.0,
    1.0e40,
    3.5e38,
    1.0e19,
];

/// `key` as JSON does not write an integer, or as another spelling of a flag or a name.
fn respell(key: &str, how: u8) -> String {
    if key == "true" || key == "false" {
        return String::from(
            ["True", "1", "0", "TRUE", " true", "yes", "False", "false "][usize::from(how % 8)],
        );
    }
    let integer = !key.is_empty()
        && key
            .trim_start_matches('-')
            .bytes()
            .all(|b| b.is_ascii_digit());
    if integer {
        let digits = key.trim_start_matches('-');
        let sign = if key.starts_with('-') { "-" } else { "" };
        return match how % 8 {
            0 => format!("{sign}0{digits}"),
            1 => format!("+{key}"),
            2 => format!(" {key}"),
            3 => format!("{key}.0"),
            4 => format!("{key}e0"),
            5 => String::from("-0"),
            6 => format!("{key} "),
            _ => format!("{sign}{digits}0"),
        };
    }
    match how % 3 {
        0 => key.to_uppercase(),
        1 => key.to_lowercase(),
        _ => format!("{key} "),
    }
}

/// Every node of `value`, as the path of steps from the root (an index into an array or an
/// object's entries), root first.
fn node_paths(value: &Value, path: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
    out.push(path.clone());
    let children: Vec<&Value> = match value {
        Value::Array(items) => items.iter().collect(),
        Value::Object(entries) => entries.values().collect(),
        _ => Vec::new(),
    };
    for (index, child) in children.into_iter().enumerate() {
        path.push(index);
        node_paths(child, path, out);
        path.pop();
    }
}

fn node_mut<'v>(value: &'v mut Value, path: &[usize]) -> Option<&'v mut Value> {
    let Some((first, rest)) = path.split_first() else {
        return Some(value);
    };
    let child = match value {
        Value::Array(items) => items.get_mut(*first)?,
        Value::Object(entries) => entries.values_mut().nth(*first)?,
        _ => return None,
    };
    node_mut(child, rest)
}

/// `value` with `mutation` applied at the node `at` picks among those it applies to: any node
/// for a wrong type, objects for what changes entries, numbers for a number out of range, strings
/// for a name written as an object.
fn mutated(mut value: Value, at: Index, mutation: Mutation) -> Value {
    let mut paths = Vec::new();
    node_paths(&value, &mut Vec::new(), &mut paths);
    let applies = |node: &Value| match mutation {
        Mutation::WrongType(_) => true,
        Mutation::DropEntry(_)
        | Mutation::ExtraEntry(..)
        | Mutation::Respell(..)
        | Mutation::AsArray => node.is_object(),
        Mutation::OutOfRange(_) => node.is_number(),
        Mutation::AsObject => node.is_string(),
    };
    paths.retain(|path| node_mut(&mut value.clone(), path).is_some_and(|node| applies(node)));
    if paths.is_empty() {
        return value;
    }
    let path = paths[at.index(paths.len())].clone();
    let Some(node) = node_mut(&mut value, &path) else {
        return value;
    };
    match (mutation, &mut *node) {
        (Mutation::WrongType(other), _) => *node = other,
        (Mutation::DropEntry(which), Value::Object(entries)) if !entries.is_empty() => {
            let key = entries.keys().nth(which.index(entries.len())).cloned();
            if let Some(key) = key {
                entries.remove(&key);
            }
        }
        (Mutation::ExtraEntry(key, extra), Value::Object(entries)) => {
            entries.insert(key, extra);
        }
        (Mutation::OutOfRange(number), Value::Number(_)) => *node = Value::Number(number),
        (Mutation::Respell(which, how), Value::Object(entries)) if !entries.is_empty() => {
            let key = entries.keys().nth(which.index(entries.len())).cloned();
            if let Some(key) = key
                && let Some(moved) = entries.remove(&key)
            {
                entries.insert(respell(&key, how), moved);
            }
        }
        (Mutation::AsArray, Value::Object(entries)) => {
            *node = Value::Array(entries.values().cloned().collect());
        }
        (Mutation::AsObject, Value::String(name)) => {
            *node = json!({ name.clone(): null });
        }
        _ => {}
    }
    value
}

/// A value of one of the parameter types, with at most one thing wrong.
fn typed_value() -> impl Strategy<Value = (Target, Value)> {
    let valid = Union::new(
        TARGETS
            .iter()
            .map(|target| {
                let target = *target;
                valid(target).prop_map(move |value| (target, value)).boxed()
            })
            .collect::<Vec<_>>(),
    );
    (
        valid,
        prop_oneof![2 => Just(None), 3 => (any::<Index>(), mutation()).prop_map(Some)],
    )
        .prop_map(|((target, value), change)| match change {
            Some((at, mutation)) => (target, mutated(value, at, mutation)),
            None => (target, value),
        })
}

/// What the typed property reads: mostly values of a parameter type with at most one thing
/// wrong, and some JSON of any shape.
fn parameters() -> impl Strategy<Value = Value> {
    prop_oneof![
        4 => typed_value().prop_map(|(_, value)| value),
        1 => json_value(4),
    ]
}

/// Whether any object in `value`, at any depth, has the key `key`.
fn has_key(value: &Value, key: &str) -> bool {
    match value {
        Value::Object(entries) => {
            entries.contains_key(key) || entries.values().any(|child| has_key(child, key))
        }
        Value::Array(items) => items.iter().any(|child| has_key(child, key)),
        _ => false,
    }
}

proptest! {
    #![proptest_config(config(3_000))]

    /// Any JSON value, read as any parameter type, gives what serde_json gives or a refusal that
    /// names the problem and the path without repeating the value; it never accepts what
    /// serde_json refuses, and for types none of its exceptions touches, it refuses nothing that
    /// serde_json accepts. The values are mostly values of these types with at most one thing
    /// wrong (see `the_typed_parameters_reach_every_outcome`).
    #[test]
    fn typed_parameters_are_read_as_serde_json_reads_them(value in parameters()) {
        covers!(P: "ARC-004");
        compare::<Query>(&value, false)?;
        compare::<Shape>(&value, false)?;
        compare::<f32>(&value, false)?;
        compare::<BTreeMap<Greek, u8>>(&value, true)?;
        compare::<BTreeMap<u32, u8>>(&value, true)?;
        compare::<BTreeMap<i64, bool>>(&value, true)?;
        compare::<BTreeMap<u128, Value>>(&value, true)?;
        // serde_json reads the key `-0` as 0 for an `i128` key; the reader refuses it, as it
        // does for every other integer type (see `crate::params`).
        compare::<BTreeMap<i128, u8>>(&value, !has_key(&value, "-0"))?;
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
        // array, a unit variant written as an object, an `f32` beyond its range, and `-0` as an
        // integer key.
        if value.is_array() {
            prop_assert!(from_value::<Query>(&value).is_err(), "{}", value);
        }
        if value.as_object().is_some_and(|map| map.len() == 1 && map.contains_key("Unit")) {
            prop_assert!(from_value::<Shape>(&value).is_err(), "{}", value);
        }
        if let Ok(number) = from_value::<f32>(&value) {
            prop_assert!(number.is_finite(), "{}", value);
        }
        if value.as_object().is_some_and(|map| map.contains_key("-0")) {
            prop_assert!(from_value::<BTreeMap<i128, u8>>(&value).is_err(), "{}", value);
            prop_assert!(from_value::<BTreeMap<i64, bool>>(&value).is_err(), "{}", value);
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

/// The typed property is only as strong as the values it reads: over its own cases (the same
/// seed and count), every parameter type must be read successfully, non-empty maps included, and
/// refused, by serde_json and by the reader alike, many times each.
#[test]
fn the_typed_parameters_reach_every_outcome() {
    covers!("ARC-004");
    let mut counts: BTreeMap<(Target, &str), usize> = BTreeMap::new();
    for value in draw(&parameters(), 3_000) {
        let mut count = |target: Target, accepted: bool, theirs: bool, non_empty: bool| {
            let outcome = match (accepted, theirs) {
                (true, true) => "both accept",
                (false, false) => "both refuse",
                (false, true) => "only serde_json accepts",
                (true, false) => "only the reader accepts",
            };
            *counts.entry((target, outcome)).or_default() += 1;
            if accepted && non_empty {
                *counts.entry((target, "non-empty, accepted")).or_default() += 1;
            }
        };
        let non_empty = value.as_object().is_some_and(|map| !map.is_empty())
            || value.as_array().is_some_and(|items| !items.is_empty());
        macro_rules! tally {
            ($target:expr, $type:ty) => {
                count(
                    $target,
                    from_value::<$type>(&value).is_ok(),
                    serde_json::from_value::<$type>(value.clone()).is_ok(),
                    non_empty,
                )
            };
        }
        tally!(Target::Query, Query);
        tally!(Target::Shape, Shape);
        tally!(Target::F32, f32);
        tally!(Target::GreekMap, BTreeMap<Greek, u8>);
        tally!(Target::U32Map, BTreeMap<u32, u8>);
        tally!(Target::I64Map, BTreeMap<i64, bool>);
        tally!(Target::U128Map, BTreeMap<u128, Value>);
        tally!(Target::I128Map, BTreeMap<i128, u8>);
        tally!(Target::OptionalI64s, Vec<Option<i64>>);
        tally!(Target::Triple, (u8, String, bool));
        tally!(Target::StringMap, BTreeMap<String, Vec<u16>>);
        tally!(Target::BoolMap, BTreeMap<bool, u8>);
        tally!(Target::OptionalChar, Option<char>);
        tally!(Target::Wrapped, Wrapped);
        tally!(Target::WrappedList, Vec<Wrapped>);
        tally!(Target::F64, f64);
    }
    let table: String = counts
        .iter()
        .map(|((target, outcome), count)| format!("{target:?} {outcome}: {count}\n"))
        .collect();
    let get = |target: Target, outcome: &str| counts.get(&(target, outcome)).copied().unwrap_or(0);
    for target in TARGETS {
        assert!(
            get(target, "both accept") >= 25,
            "{target:?} accepted: {table}"
        );
        assert!(
            get(target, "both refuse") >= 25,
            "{target:?} refused: {table}"
        );
        assert_eq!(get(target, "only the reader accepts"), 0, "{target:?}");
    }
    for target in [
        Target::GreekMap,
        Target::U32Map,
        Target::I64Map,
        Target::U128Map,
        Target::I128Map,
        Target::StringMap,
        Target::BoolMap,
        Target::Query,
        Target::Triple,
        Target::OptionalI64s,
        Target::WrappedList,
    ] {
        assert!(
            get(target, "non-empty, accepted") >= 15,
            "{target:?} non-empty: {table}"
        );
    }
    // The reader's documented refusals are reached too.
    assert!(
        get(Target::Query, "only serde_json accepts") >= 3,
        "{table}"
    );
    assert!(
        get(Target::Shape, "only serde_json accepts") >= 3,
        "{table}"
    );
    assert!(
        get(Target::I128Map, "only serde_json accepts") >= 1,
        "{table}"
    );
}

/// A `Query` with one value of the wrong type placed at a known depth, and the path a refusal
/// must name for it: a filter's `value` at any index of `filters` (the index drawn up to the
/// last one on purpose), an element of a list of lists at both indexes, or a top-level field.
fn misplaced() -> impl Strategy<Value = (Value, Vec<String>, bool)> {
    let filters = prop::collection::vec(filter_value(), 1..6);
    prop_oneof![
        (filters, any::<Index>()).prop_map(|(mut filters, at)| {
            let index = at.index(filters.len());
            filters[index]["value"] = json!("not a number");
            let query = json!({"collection": "c", "filters": filters});
            let path = vec![
                String::from("filters"),
                index.to_string(),
                String::from("value"),
            ];
            (query, path, true)
        }),
        (
            prop::collection::vec(prop::collection::vec(any::<u8>(), 1..5), 1..5),
            any::<Index>(),
            any::<Index>(),
        )
            .prop_map(|(lists, outer, inner)| {
                let mut value = json!(lists);
                let i = outer.index(lists.len());
                let j = inner.index(lists[i].len());
                value[i][j] = json!(true);
                (value, vec![i.to_string(), j.to_string()], false)
            }),
        Just((
            json!({"collection": 1}),
            vec![String::from("collection")],
            true
        )),
    ]
}

proptest! {
    #![proptest_config(config(1_000))]

    /// A refusal names the path of the value that is wrong, step by step: the field names the
    /// type declares and the index of each array element on the way, counted from 0.
    #[test]
    fn a_refusal_names_the_path_of_the_wrong_value((value, path, query) in misplaced()) {
        covers!(P: "ARC-004");
        let error = if query {
            from_value::<Query>(&value).unwrap_err()
        } else {
            from_value::<Vec<Vec<u8>>>(&value).unwrap_err()
        };
        prop_assert_eq!(error.fact("problem").and_then(|v| v.as_text()), Some("invalid_type"));
        let named: Vec<String> = error
            .facts()
            .iter()
            .filter(|fact| fact.name == "path")
            .map(|fact| fact.value.to_string())
            .collect();
        prop_assert_eq!(named, path, "{}", value);
    }
}

/// The misplaced values reach the first, a middle and the last element of a list, in both
/// shapes, so that an index counted from 1 or from the end is caught.
#[test]
fn the_misplaced_values_reach_every_position_in_a_list() {
    covers!("ARC-004");
    let mut counts: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    for (value, path, query) in draw(&misplaced(), 1_000) {
        let (shape, list, index) = if query {
            if path.len() == 1 {
                *counts.entry(("query", "a field")).or_default() += 1;
                continue;
            }
            ("query", &value["filters"], &path[1])
        } else {
            ("lists", &value, &path[0])
        };
        let length = list.as_array().map_or(0, Vec::len);
        let index: usize = index.parse().unwrap();
        let position = match index {
            0 => "first",
            _ if index + 1 == length => "last",
            _ => "middle",
        };
        *counts.entry((shape, position)).or_default() += 1;
    }
    for key in [
        ("query", "first"),
        ("query", "middle"),
        ("query", "last"),
        ("lists", "first"),
        ("lists", "middle"),
        ("lists", "last"),
        ("query", "a field"),
    ] {
        assert!(
            counts.get(&key).copied().unwrap_or(0) >= 20,
            "{key:?}: {counts:?}"
        );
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
        let mut invocation = engine.by(Caller::Cli).invoke(&id, &params);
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

/// The repeated keys that the duplicate-key property locates are reached at the top level, inside
/// an array element and inside an object's value, and on a later line than the first, so that
/// each part of the reported position is checked.
#[test]
fn the_generated_documents_reach_repeats_at_every_kind_of_place() {
    covers!("ARC-004");
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for node in draw(&document(), 5_000) {
        let mut text = String::new();
        let mut repeat = None;
        node.write_laid_out(&mut text, ",\n", ":\n  ", &mut Vec::new(), &mut repeat);
        let Some((end, steps)) = repeat else {
            continue;
        };
        if serde_json::from_str::<Value>(&text).is_err() {
            continue;
        }
        let mut hit = |shape: &'static str| *counts.entry(shape).or_default() += 1;
        if steps.is_empty() {
            hit("at the top level");
        }
        if steps.iter().any(|step| step != "*") {
            hit("inside an array element");
        }
        if steps.iter().any(|step| step == "*") {
            hit("inside an object's value");
        }
        if text.get(..end).unwrap_or_default().contains('\n') {
            hit("on a later line");
        }
    }
    for shape in [
        "at the top level",
        "inside an array element",
        "inside an object's value",
        "on a later line",
    ] {
        assert!(
            counts.get(shape).copied().unwrap_or(0) >= 25,
            "{shape}: {counts:?}"
        );
    }
}
