//! Turning JSON parameters into a command's typed parameters, with errors that say where the
//! problem is without repeating what the caller sent.
//!
//! A [`model::Error`](Error) holds static text only (SEC-040), so an error about parameters cannot
//! quote the offending value, and serde's own messages do ("invalid type: string \"…\""). This
//! module therefore deserializes from a [`serde_json::Value`] with its own deserializer, which
//! records *where* deserialization failed as a path of static segments:
//!
//! - a struct field, by the name the Rust type declares (static text from the source, found by
//!   matching the key against the type's field list; a key that matches no field is not named);
//! - an array element, by its index;
//! - a map key, which is data, as `*`;
//! - an enum variant, by its declared name.
//!
//! The error is `InvalidInput` with code `command.params.invalid` and the facts `problem`
//! (`invalid_type`, `invalid_value`, `invalid_length`, `unknown_field`, `unknown_variant`,
//! `missing_field`, `duplicate_field` or `invalid`) and one `path` fact per segment, outermost
//! first. A missing or duplicate field ends the path with that field's name.

use std::fmt;

use firecraft_model::{Category, Error, FactValue, error_code};
use serde::de::{
    self, DeserializeOwned, DeserializeSeed, EnumAccess, Expected, MapAccess, SeqAccess,
    Unexpected, VariantAccess, Visitor,
};
use serde::forward_to_deserialize_any;
use serde_json::{Map, Value};

/// The code of every parameter validation error.
pub const PARAMS_INVALID: firecraft_model::ErrorCode = error_code!("command.params.invalid");
/// The code of parameters that are not JSON at all.
pub const PARAMS_MALFORMED: firecraft_model::ErrorCode = error_code!("command.params.malformed");

/// Parses `text` as JSON.
///
/// # Errors
///
/// `InvalidInput` with code `command.params.malformed` and the facts `line` and `column` of the
/// first problem.
pub fn parse_json(text: &str) -> Result<Value, Error> {
    serde_json::from_str(text).map_err(|error| {
        Error::new(Category::InvalidInput, PARAMS_MALFORMED)
            .with_fact("line", error.line())
            .with_fact("column", error.column())
    })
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
            Self::Field(name) | Self::Variant(name) => FactValue::Static(name),
            Self::Index(index) => FactValue::from(index),
            Self::Key => FactValue::Static("*"),
        }
    }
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
    const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidType => "invalid_type",
            Self::InvalidValue => "invalid_value",
            Self::InvalidLength => "invalid_length",
            Self::UnknownField => "unknown_field",
            Self::UnknownVariant => "unknown_variant",
            Self::MissingField(_) => "missing_field",
            Self::DuplicateField(_) => "duplicate_field",
            Self::Other => "invalid",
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
            .with_fact("problem", self.problem.as_str());
        for segment in self.path.iter().rev() {
            error = error.with_fact("path", segment.fact());
        }
        if let Problem::MissingField(name) | Problem::DuplicateField(name) = self.problem {
            error = error.with_fact("path", name);
        }
        error
    }
}

impl fmt::Display for DeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.problem.as_str())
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

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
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
        seed.deserialize(KeyDe(key)).map(Some)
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

/// Deserializes an object key, which JSON always writes as a string.
struct KeyDe<'de>(&'de str);

impl<'de> de::Deserializer<'de> for KeyDe<'de> {
    type Error = DeError;

    fn deserialize_any<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, DeError> {
        visitor.visit_borrowed_str(self.0)
    }

    forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf
        option unit unit_struct newtype_struct seq tuple tuple_struct map struct enum identifier
        ignored_any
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
        match self.content {
            None | Some(Value::Null) => Ok(()),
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

    use super::{PARAMS_INVALID, PARAMS_MALFORMED, from_value, parse_json};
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

    fn path(error: &Error) -> Vec<FactValue> {
        error
            .facts()
            .iter()
            .filter(|fact| fact.name == "path")
            .map(|fact| fact.value)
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
            error.fact("problem"),
            Some(FactValue::Static("invalid_type"))
        );
        assert_eq!(
            path(&error),
            [
                FactValue::Static("filters"),
                FactValue::Unsigned(0),
                FactValue::Static("value"),
            ]
        );
        assert!(!error.to_string().contains("secret-value"));
    }

    #[test]
    fn missing_unknown_and_out_of_range_values_each_say_so() {
        covers!("ARC-035", "SEC-040");
        let missing = failure(&json!({"limit": 1}));
        assert_eq!(
            missing.fact("problem"),
            Some(FactValue::Static("missing_field"))
        );
        assert_eq!(path(&missing), [FactValue::Static("collection")]);

        // The unknown key is the caller's text, so it is not repeated.
        let unknown = failure(&json!({"collection": "c", "password": "hunter2"}));
        assert_eq!(
            unknown.fact("problem"),
            Some(FactValue::Static("unknown_field"))
        );
        assert!(!unknown.to_string().contains("password"));

        let range = failure(&json!({"collection": "c", "limit": -1}));
        assert_eq!(
            range.fact("problem"),
            Some(FactValue::Static("invalid_value"))
        );
        assert_eq!(path(&range), [FactValue::Static("limit")]);

        // Map keys are data: shown as `*`.
        let label = failure(&json!({"collection": "c", "labels": {"customer@example.com": 999}}));
        assert_eq!(
            path(&label),
            [FactValue::Static("labels"), FactValue::Static("*")]
        );
        assert!(!label.to_string().contains("customer"));

        let variant = failure(&json!({"collection": "c", "order": "sideways"}));
        assert_eq!(
            variant.fact("problem"),
            Some(FactValue::Static("unknown_variant"))
        );
        assert_eq!(
            path(&variant),
            [FactValue::Static("order"), FactValue::Static("*")]
        );

        let inner = failure(&json!({
            "collection": "c",
            "filters": [{"field": "f", "op": {"between": {"low": 1, "high": true}}, "value": 0}],
        }));
        assert_eq!(
            path(&inner),
            [
                FactValue::Static("filters"),
                FactValue::Unsigned(0),
                FactValue::Static("op"),
                FactValue::Static("between"),
                FactValue::Static("high"),
            ]
        );

        for root in [json!("users"), json!([1, 2]), json!(null)] {
            let root = failure(&root);
            assert_eq!(
                root.fact("problem"),
                Some(FactValue::Static("invalid_type"))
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
}
