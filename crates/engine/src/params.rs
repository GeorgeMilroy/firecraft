//! Turning JSON parameters into a command's typed parameters, with errors that say where the
//! problem is without repeating what the caller sent.
//!
//! A [`model::Error`](Error) holds static text only (SEC-040), so an error about parameters cannot
//! quote the offending value, and serde's own messages do ("invalid type: string \"…\""). This
//! module therefore deserializes from a [`serde_json::Value`] with its own deserializer, which
//! records *where* deserialization failed as a path of static segments:
//!
//! - a struct field, by the name the Rust type declares (found by matching the key against the
//!   type's field list; a key that matches no field is not named), as a
//!   [`DeclaredName`](firecraft_model::DeclaredName);
//! - an array element, by its index;
//! - a map key, which is data, as `*`;
//! - an enum variant, by its declared name.
//!
//! The error is `InvalidInput` with code `command.params.invalid` and the facts `problem`
//! (`invalid_type`, `invalid_value`, `invalid_length`, `unknown_field`, `unknown_variant`,
//! `missing_field`, `duplicate_field` or `invalid`) and one `path` fact per segment, outermost
//! first. A missing or duplicate field ends the path with that field's name.
//!
//! # Where this differs from `serde_json::from_value`
//!
//! The rules are serde_json's, so that the JSON Schema that schemars generates from the same
//! types describes what is accepted (ARC-035), except where serde_json accepts more than that
//! schema allows:
//!
//! - a struct is an object only, not also an array of its fields in order;
//! - a unit variant is its name only, not also `{"Variant": null}`;
//! - an `f32` refuses a number beyond its range instead of turning it into infinity.
//!
//! Map keys that are integers, booleans, unit variants or newtypes are read from the key text as
//! serde_json reads them, except that the reader refuses some integer keys that serde_json reads.
//! An integer key is accepted exactly when it is written as JSON writes an integer (an optional
//! `-`, no leading zero, no `+`, space, exponent or fraction), is not `-0`, and is in range for
//! the type. serde_json refuses the same spellings, except `-0` for an `i128` key, which it reads
//! as `0`; the reader refuses `-0` for every integer type. So `{"1": …, "01": …}` and
//! `{"0": …, "-0": …}` cannot name one key twice, and the typed reading of a file is one any
//! other JSON tool agrees with. The schema states the same spelling for integer keys (see
//! [`crate::registry`]), though not the range of the type.
//!
//! Known differences that remain between the schema and what is accepted are listed in
//! [`crate::registry`]'s documentation of the schema.

use std::fmt;

use std::cell::RefCell;

use firecraft_model::{Category, DeclaredName, Error, ErrorCode, FactValue, error_code, text};
use serde::de::{
    self, DeserializeOwned, DeserializeSeed, EnumAccess, Expected, MapAccess, SeqAccess,
    Unexpected, VariantAccess, Visitor,
};
use serde::forward_to_deserialize_any;
use serde_json::{Map, Value};

/// The code of every parameter validation error.
pub const PARAMS_INVALID: ErrorCode = error_code!("command.params.invalid");
/// The code of parameters that are not JSON at all.
pub const PARAMS_MALFORMED: ErrorCode = error_code!("command.params.malformed");
/// The code of parameters whose JSON text gives one key twice in an object.
pub const PARAMS_DUPLICATE_KEY: ErrorCode = error_code!("command.params.duplicate_key");

/// Parses `text` as JSON, refusing an object that gives a key twice at any depth: serde_json
/// would keep the last value silently, and the caller may not have meant either.
///
/// # Errors
///
/// `InvalidInput` with code `command.params.malformed` and the facts `line` and `column` of the
/// first problem, both counted from 1; or with code `command.params.duplicate_key`, the `line`
/// and `column` where the repeated key ends, and one `path` fact per step to the object that
/// holds it, outermost first: an array index as a number, an object key as `*`, because the key
/// is the caller's text and this parser does not know the command's schema.
pub fn parse_json(text: &str) -> Result<Value, Error> {
    let tracker = RefCell::new(Tracker::default());
    let mut deserializer = serde_json::Deserializer::from_str(text);
    let parsed = DeserializeSeed::deserialize(ValueSeed(&tracker), &mut deserializer)
        .and_then(|value| deserializer.end().map(|()| value));
    parsed.map_err(|error| {
        let (code, path) = match tracker.into_inner().duplicate {
            Some(path) => (PARAMS_DUPLICATE_KEY, path),
            None => (PARAMS_MALFORMED, Vec::new()),
        };
        let mut refusal = Error::new(Category::InvalidInput, code)
            .with_fact(text!("line"), error.line())
            // serde_json gives column 0 for a problem at the very start of a line (a file cut
            // off after a line break); columns count from 1 here as everywhere else.
            .with_fact(text!("column"), error.column().max(1));
        for step in path {
            refusal = refusal.with_fact(text!("path"), step);
        }
        refusal
    })
}

/// Where [`ValueSeed`] is in the text, and the path of the first object found with a repeated
/// key.
#[derive(Default)]
struct Tracker {
    path: Vec<FactValue>,
    duplicate: Option<Vec<FactValue>>,
}

/// Builds a [`Value`] as serde_json does, but refuses a repeated key.
#[derive(Clone, Copy)]
struct ValueSeed<'t>(&'t RefCell<Tracker>);

impl ValueSeed<'_> {
    fn enter(self, step: FactValue) {
        self.0.borrow_mut().path.push(step);
    }

    fn leave(self) {
        self.0.borrow_mut().path.pop();
    }
}

impl<'de> DeserializeSeed<'de> for ValueSeed<'_> {
    type Value = Value;

    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for ValueSeed<'_> {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E: de::Error>(self, value: bool) -> Result<Value, E> {
        Ok(Value::Bool(value))
    }

    fn visit_i64<E: de::Error>(self, value: i64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_u64<E: de::Error>(self, value: u64) -> Result<Value, E> {
        Ok(Value::from(value))
    }

    fn visit_f64<E: de::Error>(self, value: f64) -> Result<Value, E> {
        Ok(serde_json::Number::from_f64(value).map_or(Value::Null, Value::Number))
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<Value, E> {
        Ok(Value::String(value.to_owned()))
    }

    fn visit_string<E: de::Error>(self, value: String) -> Result<Value, E> {
        Ok(Value::String(value))
    }

    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_none<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_some<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        deserializer.deserialize_any(self)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        loop {
            self.enter(FactValue::from(items.len()));
            let item = seq.next_element_seed(self);
            self.leave();
            match item? {
                Some(item) => items.push(item),
                None => return Ok(Value::Array(items)),
            }
        }
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut object = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if object.contains_key(&key) {
                let path = self.0.borrow().path.clone();
                self.0.borrow_mut().duplicate = Some(path);
                return Err(de::Error::custom("duplicate key"));
            }
            self.enter(FactValue::Static(text!("*")));
            let value = map.next_value_seed(self);
            self.leave();
            object.insert(key, value?);
        }
        Ok(Value::Object(object))
    }
}

/// Deserializes `value` into `T`.
///
/// # Errors
///
/// `InvalidInput` with code `command.params.invalid`, the `problem` and the `path`, as the
/// [module documentation](self) describes.
pub fn from_value<T: DeserializeOwned>(value: &Value) -> Result<T, Error> {
    T::deserialize(ValueDe(value)).map_err(DeError::into_error)
}

/// One step of the path to the offending value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Segment {
    Field(&'static str),
    Index(usize),
    Key,
    Variant(&'static str),
}

impl Segment {
    fn fact(self) -> FactValue {
        match self {
            Self::Field(name) | Self::Variant(name) => declared_name(name),
            Self::Index(index) => FactValue::from(index),
            Self::Key => FactValue::Static(text!("*")),
        }
    }
}

/// A field or variant name that the parameter type declared, as serde hands it over; `*` if it
/// does not have the shape of one.
#[expect(
    clippy::disallowed_methods,
    reason = "SEC-040: the one place allowed to name a field or variant by the name its type \
              declares; serde passes it as &'static str, which cannot be StaticText"
)]
fn declared_name(name: &'static str) -> FactValue {
    DeclaredName::new(name).map_or(FactValue::Static(text!("*")), FactValue::Declared)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Problem {
    InvalidType,
    InvalidValue,
    InvalidLength,
    UnknownField,
    UnknownVariant,
    MissingField(&'static str),
    DuplicateField(&'static str),
    Other,
}

impl Problem {
    const fn text(self) -> firecraft_model::StaticText {
        match self {
            Self::InvalidType => text!("invalid_type"),
            Self::InvalidValue => text!("invalid_value"),
            Self::InvalidLength => text!("invalid_length"),
            Self::UnknownField => text!("unknown_field"),
            Self::UnknownVariant => text!("unknown_variant"),
            Self::MissingField(_) => text!("missing_field"),
            Self::DuplicateField(_) => text!("duplicate_field"),
            Self::Other => text!("invalid"),
        }
    }
}

/// The deserializer's error: what went wrong and where, with no text from the input.
#[derive(Debug)]
struct DeError {
    problem: Problem,
    /// Innermost segment first, because segments are added as the error travels outwards.
    path: Vec<Segment>,
}

impl DeError {
    const fn new(problem: Problem) -> Self {
        Self {
            problem,
            path: Vec::new(),
        }
    }

    fn at(mut self, segment: Segment) -> Self {
        self.path.push(segment);
        self
    }

    fn into_error(self) -> Error {
        let mut error = Error::new(Category::InvalidInput, PARAMS_INVALID)
            .with_fact(text!("problem"), self.problem.text());
        for segment in self.path.iter().rev() {
            error = error.with_fact(text!("path"), segment.fact());
        }
        if let Problem::MissingField(name) | Problem::DuplicateField(name) = self.problem {
            error = error.with_fact(text!("path"), declared_name(name));
        }
        error
    }
}

impl fmt::Display for DeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.problem.text().as_str())
    }
}

impl std::error::Error for DeError {}

/// Serde's messages are dropped on purpose: they quote the offending value.
impl de::Error for DeError {
    fn custom<T: fmt::Display>(_message: T) -> Self {
        Self::new(Problem::Other)
    }

    fn invalid_type(_unexpected: Unexpected<'_>, _expected: &dyn Expected) -> Self {
        Self::new(Problem::InvalidType)
    }

    fn invalid_value(_unexpected: Unexpected<'_>, _expected: &dyn Expected) -> Self {
        Self::new(Problem::InvalidValue)
    }

    fn invalid_length(_length: usize, _expected: &dyn Expected) -> Self {
        Self::new(Problem::InvalidLength)
    }

    fn unknown_variant(_variant: &str, _expected: &'static [&'static str]) -> Self {
        Self::new(Problem::UnknownVariant)
    }

    fn unknown_field(_field: &str, _expected: &'static [&'static str]) -> Self {
        Self::new(Problem::UnknownField)
    }

    fn missing_field(field: &'static str) -> Self {
        Self::new(Problem::MissingField(field))
    }

    fn duplicate_field(field: &'static str) -> Self {
        Self::new(Problem::DuplicateField(field))
    }
}

fn unexpected(value: &Value) -> Unexpected<'_> {
    match value {
        Value::Null => Unexpected::Unit,
        Value::Bool(flag) => Unexpected::Bool(*flag),
        Value::Number(_) => Unexpected::Other("number"),
        Value::String(_) => Unexpected::Other("string"),
        Value::Array(_) => Unexpected::Seq,
        Value::Object(_) => Unexpected::Map,
    }
}

/// Finds the declared, static spelling of `name` in `names`.
fn declared(names: &'static [&'static str], name: &str) -> Option<&'static str> {
    names.iter().copied().find(|declared| *declared == name)
}

/// Deserializes from a borrowed JSON value.
struct ValueDe<'de>(&'de Value);

impl<'de> ValueDe<'de> {
    fn visit_array<V: Visitor<'de>>(items: &'de [Value], visitor: V) -> Result<V::Value, DeError> {
        let mut access = SeqDe {
            items: items.iter(),
            index: 0,
        };
        let value = visitor.visit_seq(&mut access)?;
        if access.items.as_slice().is_empty() {
            Ok(value)
        } else {
            Err(de::Error::invalid_length(items.len(), &"fewer elements"))
        }
    }

    fn visit_object<V: Visitor<'de>>(
        map: &'de Map<String, Value>,
        fields: Option<&'static [&'static str]>,
        visitor: V,
    ) -> Result<V::Value, DeError> {
        visitor.visit_map(MapDe {
            entries: map.iter(),
            fields,
            pending: None,
        })
    }
}

impl<'de> de::Deserializer<'de> for ValueDe<'de> {
    type Error = DeError;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeError> {
        match self.0 {
            Value::Null => visitor.visit_unit(),
            Value::Bool(flag) => visitor.visit_bool(*flag),
            Value::Number(number) => {
                if let Some(unsigned) = number.as_u64() {
                    visitor.visit_u64(unsigned)
                } else if let Some(signed) = number.as_i64() {
                    visitor.visit_i64(signed)
                } else if let Some(float) = number.as_f64() {
                    visitor.visit_f64(float)
                } else {
                    Err(DeError::new(Problem::InvalidValue))
                }
            }
            Value::String(text) => visitor.visit_borrowed_str(text),
            Value::Array(items) => Self::visit_array(items, visitor),
            Value::Object(map) => Self::visit_object(map, None, visitor),
        }
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeError> {
        match self.0 {
            Value::Null => visitor.visit_none(),
            _ => visitor.visit_some(self),
        }
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, DeError> {
        visitor.visit_newtype_struct(self)
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, DeError> {
        // Serde would also accept an array of the fields in order; the schema says object, so
        // only an object is accepted.
        match self.0 {
            Value::Object(map) => Self::visit_object(map, Some(fields), visitor),
            other => Err(de::Error::invalid_type(unexpected(other), &"an object")),
        }
    }

    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, DeError> {
        let (variant, content) = match self.0 {
            Value::String(variant) => (variant, None),
            Value::Object(map) if map.len() == 1 => match map.iter().next() {
                Some((variant, content)) => (variant, Some(content)),
                None => return Err(de::Error::invalid_length(0, &"one key")),
            },
            other => {
                return Err(de::Error::invalid_type(
                    unexpected(other),
                    &"a variant name or an object with one key",
                ));
            }
        };
        let segment = declared(variants, variant).map_or(Segment::Key, Segment::Variant);
        visitor
            .visit_enum(EnumDe { variant, content })
            .map_err(|error| error.at(segment))
    }

    fn deserialize_ignored_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeError> {
        visitor.visit_unit()
    }

    /// A number beyond the range of `f32` is refused, where serde_json would make it infinite.
    fn deserialize_f32<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeError> {
        match self.0 {
            Value::Number(number) => match number.as_f64() {
                Some(float) if float.is_finite() && float.abs() <= f64::from(f32::MAX) => {
                    // Within the range of f32, as just checked: only precision is lost, as
                    // serde_json loses it.
                    let narrow = float as f32;
                    visitor.visit_f32(narrow)
                }
                _ => Err(de::Error::invalid_value(
                    Unexpected::Other("number"),
                    &"a number within the range of f32",
                )),
            },
            _ => self.deserialize_any(visitor),
        }
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f64 char str string bytes byte_buf
        unit unit_struct seq tuple tuple_struct map identifier
    }
}

struct SeqDe<'de> {
    items: std::slice::Iter<'de, Value>,
    index: usize,
}

impl<'de> SeqAccess<'de> for SeqDe<'de> {
    type Error = DeError;

    fn next_element_seed<T: DeserializeSeed<'de>>(
        &mut self,
        seed: T,
    ) -> Result<Option<T::Value>, DeError> {
        let Some(item) = self.items.next() else {
            return Ok(None);
        };
        let index = self.index;
        self.index = self.index.saturating_add(1);
        seed.deserialize(ValueDe(item))
            .map(Some)
            .map_err(|error| error.at(Segment::Index(index)))
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.items.len())
    }
}

struct MapDe<'de> {
    entries: serde_json::map::Iter<'de>,
    /// The declared fields when the map is a struct, so that a key can be named by them.
    fields: Option<&'static [&'static str]>,
    pending: Option<(&'de Value, Segment)>,
}

impl<'de> MapAccess<'de> for MapDe<'de> {
    type Error = DeError;

    fn next_key_seed<K: DeserializeSeed<'de>>(
        &mut self,
        seed: K,
    ) -> Result<Option<K::Value>, DeError> {
        let Some((key, value)) = self.entries.next() else {
            return Ok(None);
        };
        let segment = self
            .fields
            .and_then(|fields| declared(fields, key))
            .map_or(Segment::Key, Segment::Field);
        self.pending = Some((value, segment));
        seed.deserialize(KeyDe(key))
            .map(Some)
            .map_err(|error| error.at(segment))
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, DeError> {
        let Some((value, segment)) = self.pending.take() else {
            return Err(DeError::new(Problem::Other));
        };
        seed.deserialize(ValueDe(value))
            .map_err(|error| error.at(segment))
    }

    fn size_hint(&self) -> Option<usize> {
        Some(self.entries.len())
    }
}

/// Deserializes an object key, which JSON always writes as a string. A key read as a number, a
/// flag, a newtype or a unit variant is parsed from its text, as serde_json's own map keys are.
struct KeyDe<'de>(&'de str);

/// Whether `text` is an integer as JSON writes one: an optional `-`, then `0` or digits that do
/// not start with `0`, and not `-0`. Anything else (`01`, `-007`, `+1`, ` 1`, `1e2`, `1.0`) is
/// refused, as serde_json refuses it, and so is `-0`, which serde_json reads as `0` for an `i128`
/// key only; so two keys of one object cannot name the same integer.
fn is_canonical_integer(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let all_digits = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
    all_digits && (digits == "0" || !digits.starts_with('0')) && text != "-0"
}

/// Reads the key as an integer of the type the method asks for, written as JSON writes an
/// integer (see [`is_canonical_integer`]) and in range for the type.
macro_rules! integer_key {
    ($($method:ident: $type:ty => $visit:ident),* $(,)?) => {$(
        fn $method<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeError> {
            if !is_canonical_integer(self.0) {
                return Err(de::Error::invalid_type(Unexpected::Other("string"), &"an integer"));
            }
            match self.0.parse::<$type>() {
                Ok(number) => visitor.$visit(number),
                Err(_) => Err(de::Error::invalid_type(Unexpected::Other("string"), &"an integer")),
            }
        }
    )*};
}

impl<'de> de::Deserializer<'de> for KeyDe<'de> {
    type Error = DeError;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeError> {
        visitor.visit_borrowed_str(self.0)
    }

    fn deserialize_bool<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeError> {
        match self.0 {
            "true" => visitor.visit_bool(true),
            "false" => visitor.visit_bool(false),
            _ => Err(de::Error::invalid_type(
                Unexpected::Other("string"),
                &"true or false",
            )),
        }
    }

    integer_key! {
        deserialize_i8: i8 => visit_i8,
        deserialize_i16: i16 => visit_i16,
        deserialize_i32: i32 => visit_i32,
        deserialize_i64: i64 => visit_i64,
        deserialize_i128: i128 => visit_i128,
        deserialize_u8: u8 => visit_u8,
        deserialize_u16: u16 => visit_u16,
        deserialize_u32: u32 => visit_u32,
        deserialize_u64: u64 => visit_u64,
        deserialize_u128: u128 => visit_u128,
    }

    fn deserialize_option<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeError> {
        visitor.visit_some(self)
    }

    fn deserialize_newtype_struct<V: Visitor<'de>>(
        self,
        _name: &'static str,
        visitor: V,
    ) -> Result<V::Value, DeError> {
        visitor.visit_newtype_struct(self)
    }

    /// A key names a unit variant; any other kind of variant needs a value a key cannot hold.
    /// The key's own segment is added by the map.
    fn deserialize_enum<V: Visitor<'de>>(
        self,
        _name: &'static str,
        _variants: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, DeError> {
        visitor.visit_enum(EnumDe {
            variant: self.0,
            content: None,
        })
    }

    forward_to_deserialize_any! {
        f32 f64 char str string bytes byte_buf unit unit_struct seq tuple tuple_struct map
        struct identifier ignored_any
    }
}

struct EnumDe<'de> {
    variant: &'de str,
    content: Option<&'de Value>,
}

impl<'de> EnumAccess<'de> for EnumDe<'de> {
    type Error = DeError;
    type Variant = VariantDe<'de>;

    fn variant_seed<V: DeserializeSeed<'de>>(
        self,
        seed: V,
    ) -> Result<(V::Value, Self::Variant), DeError> {
        let value = seed.deserialize(KeyDe(self.variant))?;
        Ok((
            value,
            VariantDe {
                content: self.content,
            },
        ))
    }
}

struct VariantDe<'de> {
    content: Option<&'de Value>,
}

impl<'de> VariantAccess<'de> for VariantDe<'de> {
    type Error = DeError;

    fn unit_variant(self) -> Result<(), DeError> {
        // Only the variant's name, as the schema says; serde_json would also take
        // `{"Variant": null}`.
        match self.content {
            None => Ok(()),
            Some(other) => Err(de::Error::invalid_type(
                unexpected(other),
                &"a unit variant",
            )),
        }
    }

    fn newtype_variant_seed<T: DeserializeSeed<'de>>(self, seed: T) -> Result<T::Value, DeError> {
        match self.content {
            Some(content) => seed.deserialize(ValueDe(content)),
            None => Err(de::Error::invalid_type(
                Unexpected::UnitVariant,
                &"a newtype variant",
            )),
        }
    }

    fn tuple_variant<V: Visitor<'de>>(self, _len: usize, visitor: V) -> Result<V::Value, DeError> {
        match self.content {
            Some(Value::Array(items)) => ValueDe::visit_array(items, visitor),
            Some(other) => Err(de::Error::invalid_type(unexpected(other), &"an array")),
            None => Err(de::Error::invalid_type(
                Unexpected::UnitVariant,
                &"a tuple variant",
            )),
        }
    }

    fn struct_variant<V: Visitor<'de>>(
        self,
        fields: &'static [&'static str],
        visitor: V,
    ) -> Result<V::Value, DeError> {
        match self.content {
            Some(Value::Object(map)) => ValueDe::visit_object(map, Some(fields), visitor),
            Some(other) => Err(de::Error::invalid_type(unexpected(other), &"an object")),
            None => Err(de::Error::invalid_type(
                Unexpected::UnitVariant,
                &"a struct variant",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use std::collections::HashMap;

    use super::{PARAMS_DUPLICATE_KEY, PARAMS_INVALID, PARAMS_MALFORMED, from_value, parse_json};
    use firecraft_model::{Category, Error, FactValue};
    use firecraft_testkit::covers;
    use serde::Deserialize;
    use serde_json::json;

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

    fn failure(value: &serde_json::Value) -> Error {
        from_value::<Query>(value).unwrap_err()
    }

    /// The `path` facts as text, numbers in digits.
    fn path(error: &Error) -> Vec<String> {
        error
            .facts()
            .iter()
            .filter(|fact| fact.name == "path")
            .map(|fact| fact.value.to_string())
            .collect()
    }

    #[test]
    fn valid_parameters_deserialize() {
        covers!("ARC-035");
        let query: Query = from_value(&json!({
            "collection": "users",
            "limit": 10,
            "filters": [{"field": "age", "op": "equal", "value": -3}],
            "labels": {"a": 1},
            "order": "descending",
        }))
        .unwrap();
        assert_eq!(query.collection, "users");
        assert_eq!(query.limit, Some(10));
        assert_eq!(query.filters[0].value, -3);
        assert_eq!(query.filters[0].op, Op::Equal);
        assert_eq!(query.order, Order::Descending);
        let between: Filter = from_value(&json!({
            "field": "f", "op": {"between": {"low": 1, "high": 2}}, "value": 0
        }))
        .unwrap();
        assert_eq!(between.op, Op::Between { low: 1, high: 2 });
        let unit: () = from_value(&json!(null)).unwrap();
        assert_eq!(unit, ());
    }

    #[test]
    fn a_wrong_type_names_the_field_by_its_declared_name_and_not_the_value() {
        covers!("ARC-035", "SEC-040");
        let error = failure(&json!({
            "collection": "users",
            "filters": [{"field": "age", "op": "equal", "value": "secret-value"}],
        }));
        assert_eq!(error.category(), Category::InvalidInput);
        assert_eq!(error.code(), PARAMS_INVALID);
        assert_eq!(
            error.fact("problem").and_then(|value| value.as_text()),
            Some("invalid_type")
        );
        assert_eq!(path(&error), ["filters", "0", "value",]);
        assert!(!error.to_string().contains("secret-value"));
    }

    #[test]
    fn missing_unknown_and_out_of_range_values_each_say_so() {
        covers!("ARC-035", "SEC-040");
        let missing = failure(&json!({"limit": 1}));
        assert_eq!(
            missing.fact("problem").and_then(|value| value.as_text()),
            Some("missing_field")
        );
        assert_eq!(path(&missing), ["collection"]);

        // The unknown key is the caller's text, so it is not repeated.
        let unknown = failure(&json!({"collection": "c", "password": "hunter2"}));
        assert_eq!(
            unknown.fact("problem").and_then(|value| value.as_text()),
            Some("unknown_field")
        );
        assert!(!unknown.to_string().contains("password"));

        let range = failure(&json!({"collection": "c", "limit": -1}));
        assert_eq!(
            range.fact("problem").and_then(|value| value.as_text()),
            Some("invalid_value")
        );
        assert_eq!(path(&range), ["limit"]);

        // Map keys are data: shown as `*`.
        let label = failure(&json!({"collection": "c", "labels": {"customer@example.com": 999}}));
        assert_eq!(path(&label), ["labels", "*"]);
        assert!(!label.to_string().contains("customer"));

        let variant = failure(&json!({"collection": "c", "order": "sideways"}));
        assert_eq!(
            variant.fact("problem").and_then(|value| value.as_text()),
            Some("unknown_variant")
        );
        assert_eq!(path(&variant), ["order", "*"]);

        let inner = failure(&json!({
            "collection": "c",
            "filters": [{"field": "f", "op": {"between": {"low": 1, "high": true}}, "value": 0}],
        }));
        assert_eq!(path(&inner), ["filters", "0", "op", "between", "high",]);

        for root in [json!("users"), json!([1, 2]), json!(null)] {
            let root = failure(&root);
            assert_eq!(
                root.fact("problem").and_then(|value| value.as_text()),
                Some("invalid_type")
            );
            assert!(path(&root).is_empty());
        }
    }

    #[test]
    fn malformed_json_reports_where_without_the_text() {
        covers!("ARC-035", "SEC-040");
        let error = parse_json("{\"token\": ya29").unwrap_err();
        assert_eq!(error.category(), Category::InvalidInput);
        assert_eq!(error.code(), PARAMS_MALFORMED);
        assert_eq!(error.fact("line"), Some(FactValue::Unsigned(1)));
        assert!(error.fact("column").is_some());
        assert!(!error.to_string().contains("ya29"));
        assert_eq!(parse_json(" {} ").unwrap(), json!({}));
    }

    #[test]
    fn text_cut_off_after_a_line_break_is_refused_at_a_column_counted_from_1() {
        covers!("ARC-035");
        for text in ["{\n", "[1,\n", "{\"a\": 1,\r\n"] {
            let error = parse_json(text).unwrap_err();
            assert_eq!(error.code(), PARAMS_MALFORMED);
            assert_eq!(error.fact("line"), Some(FactValue::Unsigned(2)));
            assert_eq!(error.fact("column"), Some(FactValue::Unsigned(1)));
        }
    }

    #[derive(Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
    enum Greek {
        Alpha,
        Beta(u8),
    }

    #[derive(Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
    struct Name(String);

    /// What serde_json makes of `value` as a `T`, for comparison.
    fn serde_json_reads<T: serde::de::DeserializeOwned>(value: &serde_json::Value) -> Option<T> {
        serde_json::from_value(value.clone()).ok()
    }

    /// An integer key is read only when it is written as JSON writes an integer, and never as
    /// `-0` (which serde_json reads for an `i128` key only). The property `typed_parameters_are_read_as_serde_json_reads_them` found that
    /// `{"01": null}` and `{"-0": false}` were read as the integers they spell; so `{"1": …,
    /// "01": …}` named one key twice without being refused.
    #[test]
    fn an_integer_key_is_read_only_as_json_writes_an_integer() {
        covers!("ARC-035", "SEC-040");
        for key in [
            "01", "-007", "-0", "+1", " 1", "1 ", "1e2", "1.0", "", "-", "0x1", "１",
        ] {
            let value = json!({ key: 1 });
            let error = from_value::<BTreeMap<i64, u8>>(&value).unwrap_err();
            assert_eq!(
                serde_json_reads::<BTreeMap<i64, u8>>(&value),
                None,
                "{key:?}"
            );
            assert_eq!(
                error.fact("problem").and_then(|v| v.as_text()),
                Some("invalid_type"),
                "{key:?}"
            );
            assert_eq!(path(&error), ["*"], "{key:?}");
            assert!(from_value::<BTreeMap<u64, u8>>(&value).is_err(), "{key:?}");
            assert!(from_value::<BTreeMap<u128, u8>>(&value).is_err(), "{key:?}");
        }
        // Two spellings of one integer are not two keys: the second spelling is refused.
        let twice = json!({"1": "a", "01": "b"});
        assert!(from_value::<BTreeMap<u32, String>>(&twice).is_err());
        assert!(from_value::<BTreeMap<i64, String>>(&twice).is_err());
        assert_eq!(serde_json_reads::<BTreeMap<u32, String>>(&twice), None);
        // The one spelling serde_json reads and the reader refuses: `-0` as an `i128` key.
        let zero = json!({"-0": 1});
        assert!(from_value::<BTreeMap<i128, u8>>(&zero).is_err());
        assert_eq!(
            serde_json_reads::<BTreeMap<i128, u8>>(&zero),
            Some(BTreeMap::from([(0, 1)]))
        );

        // Every width reads 0 and its limits, as serde_json does.
        macro_rules! limits {
            ($($type:ty),*) => {$(
                for number in [<$type>::MIN, 0, <$type>::MAX] {
                    let value = json!({ number.to_string(): 1 });
                    let read: BTreeMap<$type, u8> = from_value(&value).unwrap();
                    assert_eq!(read, BTreeMap::from([(number, 1)]), "{number}");
                    assert_eq!(Some(read), serde_json_reads::<BTreeMap<$type, u8>>(&value));
                }
            )*};
        }
        limits!(u8, u16, u32, u64, u128, i8, i16, i32, i64, i128);
    }

    #[test]
    fn map_keys_that_are_not_strings_are_read_as_serde_json_reads_them() {
        covers!("ARC-035");
        let unsigned = json!({"1": 1, "42": 2});
        let read: BTreeMap<u32, u8> = from_value(&unsigned).unwrap();
        assert_eq!(
            Some(&read),
            serde_json_reads::<BTreeMap<u32, u8>>(&unsigned).as_ref()
        );
        assert_eq!(read, BTreeMap::from([(1, 1), (42, 2)]));

        let signed = json!({"-1": 1});
        let read: HashMap<i64, u8> = from_value(&signed).unwrap();
        assert_eq!(Some(read), serde_json_reads::<HashMap<i64, u8>>(&signed));

        let flags = json!({"true": 1, "false": 0});
        let read: BTreeMap<bool, u8> = from_value(&flags).unwrap();
        assert_eq!(Some(read), serde_json_reads::<BTreeMap<bool, u8>>(&flags));

        let variants = json!({"Alpha": 1});
        let read: BTreeMap<Greek, u8> = from_value(&variants).unwrap();
        assert_eq!(
            Some(read),
            serde_json_reads::<BTreeMap<Greek, u8>>(&variants)
        );

        let names = json!({"x": 1});
        let read: BTreeMap<Name, u8> = from_value(&names).unwrap();
        assert_eq!(Some(read), serde_json_reads::<BTreeMap<Name, u8>>(&names));

        let wide = json!({"340282366920938463463374607431768211455": 1});
        let read: BTreeMap<u128, u8> = from_value(&wide).unwrap();
        assert_eq!(read, BTreeMap::from([(u128::MAX, 1)]));

        // Refusals name the map key as `*` and never repeat it.
        for (value, problem) in [
            (json!({"x": 1}), "invalid_type"),
            (json!({"+1": 1}), "invalid_type"),
            (json!({"4294967296": 1}), "invalid_type"),
        ] {
            let error = from_value::<BTreeMap<u32, u8>>(&value).unwrap_err();
            assert_eq!(
                error.fact("problem").and_then(|v| v.as_text()),
                Some(problem)
            );
            assert_eq!(path(&error), ["*"]);
        }

        let error = from_value::<BTreeMap<Greek, u8>>(&json!({"Beta": 1})).unwrap_err();
        assert_eq!(path(&error), ["*"]);
        let error = from_value::<BTreeMap<Greek, u8>>(&json!({"secret-key": 1})).unwrap_err();
        assert_eq!(
            error.fact("problem").and_then(|v| v.as_text()),
            Some("unknown_variant")
        );
        assert!(!error.to_string().contains("secret"));
    }

    #[test]
    fn a_repeated_key_is_refused_at_any_depth_with_the_path_of_its_object() {
        covers!("ARC-035", "SEC-040");
        let error = parse_json(r#"{"a": 1, "a": 2}"#).unwrap_err();
        assert_eq!(error.category(), Category::InvalidInput);
        assert_eq!(error.code(), PARAMS_DUPLICATE_KEY);
        assert!(path(&error).is_empty());
        assert_eq!(error.fact("line"), Some(FactValue::Unsigned(1)));

        let nested =
            "{\"filters\": [{\"op\": 1}, {\"op\": 1,\n \"secret_name\": 2, \"secret_name\": 3}]}";
        let error = parse_json(nested).unwrap_err();
        assert_eq!(error.code(), PARAMS_DUPLICATE_KEY);
        assert_eq!(path(&error), ["*", "1"]);
        assert_eq!(error.fact("line"), Some(FactValue::Unsigned(2)));
        assert!(!error.to_string().contains("secret"), "{error}");
        assert!(!error.to_string().contains("filters"), "{error}");

        // Equal keys in different objects are not repeats, and values come through unchanged.
        let value = parse_json(r#"{"a": {"a": [1, -2, 3.5, "x", null, true]}, "b": {}}"#).unwrap();
        assert_eq!(
            value,
            json!({"a": {"a": [1, -2, 3.5, "x", null, true]}, "b": {}})
        );
        // Trailing text is still malformed.
        assert_eq!(parse_json("{} x").unwrap_err().code(), PARAMS_MALFORMED);
    }

    /// A variant that holds members or items is refused where its name stands alone or what it
    /// holds has another shape, by the name of the variant.
    #[test]
    fn a_variant_with_content_is_refused_without_it() {
        covers!("ARC-035", "SEC-040");
        #[derive(Debug, Deserialize, PartialEq)]
        enum Range {
            Pair(u8, u8),
            Bounds { low: u8, high: u8 },
        }
        assert_eq!(
            from_value::<Range>(&json!({"Pair": [1, 2]})).unwrap(),
            Range::Pair(1, 2)
        );
        assert_eq!(
            from_value::<Range>(&json!({"Bounds": {"low": 1, "high": 2}})).unwrap(),
            Range::Bounds { low: 1, high: 2 }
        );
        for value in [
            json!("Pair"),
            json!("Bounds"),
            json!({"Pair": "secret"}),
            json!({"Bounds": "secret"}),
        ] {
            let error = from_value::<Range>(&value).unwrap_err();
            assert_eq!(
                error.fact("problem").and_then(|v| v.as_text()),
                Some("invalid_type"),
                "{value}"
            );
            assert!(!error.to_string().contains("secret"));
        }
        assert_eq!(
            from_value::<Name>(&json!("x")).unwrap(),
            Name("x".to_owned())
        );
    }

    #[derive(Debug, Deserialize, PartialEq)]
    enum Shape {
        Unit,
        Size(f32),
    }

    #[test]
    fn a_unit_variant_is_its_name_and_an_f32_stays_in_range() {
        covers!("ARC-035");
        assert_eq!(from_value::<Shape>(&json!("Unit")).unwrap(), Shape::Unit);
        // serde_json also takes `{"Unit": null}`, which the schema refuses.
        let error = from_value::<Shape>(&json!({"Unit": null})).unwrap_err();
        assert_eq!(
            error.fact("problem").and_then(|v| v.as_text()),
            Some("invalid_type")
        );
        assert_eq!(path(&error), ["Unit"]);

        assert_eq!(from_value::<f32>(&json!(1.5)).unwrap(), 1.5);
        assert_eq!(from_value::<f32>(&json!(3)).unwrap(), 3.0);
        assert_eq!(from_value::<f32>(&json!(-3.4e38)).unwrap(), -3.4e38);
        for beyond in [json!(1e300), json!(-1e39)] {
            let error = from_value::<f32>(&beyond).unwrap_err();
            assert_eq!(
                error.fact("problem").and_then(|v| v.as_text()),
                Some("invalid_value")
            );
        }
        let error = from_value::<Shape>(&json!({"Size": 1e300})).unwrap_err();
        assert_eq!(path(&error), ["Size"]);
        // f64 keeps serde_json's range.
        assert_eq!(from_value::<f64>(&json!(1e300)).unwrap(), 1e300);
    }
}
