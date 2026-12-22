//! The command registry: every command, stored without its types, listed in a stable order.

use std::any::Any;
use std::collections::BTreeMap;
use std::sync::Arc;

use firecraft_model::{Category, CommandId, Error, error_code};
use firecraft_ports::{BoxFuture, MaybeSend, MaybeSync};
use schemars::{JsonSchema, SchemaGenerator};
use serde_json::Value;

use crate::command::{Command, Context};
use crate::dispatch;
use crate::given::Given;
use crate::params;
use crate::safety::Marks;
use crate::spec::{CommandMeta, CommandSpec};

/// A registered command with its types erased, so that commands of different types share one
/// table.
pub(crate) trait Registered: MaybeSend + MaybeSync {
    fn spec(&self) -> &CommandSpec;

    fn meta(&self) -> &CommandMeta;

    /// Checks `params`, admits the invocation (the caller, the safety policy) and returns the
    /// command's work, which produces its result as JSON. All of it happens here, before
    /// anything is spawned, so that a refusal costs nothing and sends nothing.
    fn start_json(
        &self,
        params: &Value,
        context: Context,
        given: Given,
        marks: &Marks,
    ) -> Result<BoxFuture<'static, Result<Value, Error>>, Error>;

    /// The concrete entry, for typed calls.
    fn as_any(&self) -> &dyn Any;
}

pub(crate) struct Entry<C: Command> {
    pub(crate) command: Arc<C>,
    spec: CommandSpec,
}

impl<C: Command> Registered for Entry<C> {
    fn spec(&self) -> &CommandSpec {
        &self.spec
    }

    fn meta(&self) -> &CommandMeta {
        &C::META
    }

    fn start_json(
        &self,
        params: &Value,
        context: Context,
        given: Given,
        marks: &Marks,
    ) -> Result<BoxFuture<'static, Result<Value, Error>>, Error> {
        let params: C::Params = params::from_value(params)?;
        let work = dispatch::admit(Arc::clone(&self.command), params, context, given, marks)?;
        Ok(Box::pin(async move {
            let output = work.await?;
            serde_json::to_value(output).map_err(|_| {
                Error::new(
                    Category::Internal,
                    error_code!("command.result.not_serializable"),
                )
            })
        }))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// Every command the engine can run, by ID.
#[derive(Default)]
pub struct Registry {
    commands: BTreeMap<&'static str, Arc<dyn Registered>>,
    /// The short forms of registered commands, for typed calls only.
    short_forms: BTreeMap<&'static str, Arc<dyn Registered>>,
}

impl Registry {
    /// An empty registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `command`, generating the JSON Schemas of its parameters and result.
    ///
    /// # Errors
    ///
    /// `Internal`, because both are mistakes in the program rather than in anything a user did:
    /// `registry.malformed_id` when the ID breaks ARC-031, and `registry.duplicate_id` when a
    /// command with the same ID is already registered.
    pub fn register<C: Command>(&mut self, command: C) -> Result<(), Error> {
        let meta = C::META;
        let id = CommandId::new(meta.id.as_str())
            .map_err(|_| Error::new(Category::Internal, error_code!("registry.malformed_id")))?;
        if self.commands.contains_key(meta.id.as_str()) {
            return Err(Error::new(
                Category::Internal,
                error_code!("registry.duplicate_id"),
            ));
        }
        let spec = CommandSpec::new(id, meta, schema::<C::Params>(), schema::<C::Output>());
        let entry = Entry {
            command: Arc::new(command),
            spec,
        };
        self.commands.insert(meta.id.as_str(), Arc::new(entry));
        Ok(())
    }

    /// Adds `command` as the short form of the command registered with the same ID: a Rust caller
    /// may name it in a typed call where it needs none of the other's further parameters. It is
    /// not listed, has no description of its own, and JSON parameters never reach it.
    ///
    /// # Errors
    ///
    /// `Internal`: `registry.malformed_id`, or `registry.no_full_form` when no command with its
    /// ID is registered.
    pub fn register_short_form<C: Command>(&mut self, command: C) -> Result<(), Error> {
        let meta = C::META;
        let id = CommandId::new(meta.id.as_str())
            .map_err(|_| Error::new(Category::Internal, error_code!("registry.malformed_id")))?;
        if !self.commands.contains_key(meta.id.as_str()) {
            return Err(Error::new(
                Category::Internal,
                error_code!("registry.no_full_form"),
            ));
        }
        let spec = CommandSpec::new(id, meta, schema::<C::Params>(), schema::<C::Output>());
        let entry = Entry {
            command: Arc::new(command),
            spec,
        };
        self.short_forms.insert(meta.id.as_str(), Arc::new(entry));
        Ok(())
    }

    /// Every command's description, ordered by ID.
    pub fn specs(&self) -> impl Iterator<Item = &CommandSpec> {
        self.commands.values().map(|entry| entry.spec())
    }

    /// The description of the command `id`, if it is registered.
    #[must_use]
    pub fn spec(&self, id: &str) -> Option<&CommandSpec> {
        self.commands.get(id).map(|entry| entry.spec())
    }

    /// How many commands are registered.
    #[must_use]
    pub fn len(&self) -> usize {
        self.commands.len()
    }

    /// Whether no command is registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    /// The command `C`, registered as it is or as a short form.
    pub(crate) fn typed<C: Command>(&self) -> Option<Arc<C>> {
        [&self.commands, &self.short_forms]
            .into_iter()
            .filter_map(|forms| forms.get(C::META.id.as_str()))
            .find_map(|entry| entry.as_any().downcast_ref::<Entry<C>>())
            .map(|entry| Arc::clone(&entry.command))
    }

    pub(crate) fn get(&self, id: &str) -> Option<&Arc<dyn Registered>> {
        self.commands.get(id)
    }
}

impl std::fmt::Debug for Registry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.commands.keys()).finish()
    }
}

/// The JSON Schema (draft 2020-12) of `T`, with the range of every fixed-width integer stated.
///
/// schemars marks an integer's width only with a `format` (`uint32`), which validators ignore,
/// so a schema would accept `4294967296` for a `u32` that the deserializer refuses. The bounds
/// are added here from that format. Differences that remain between the schema and what the
/// parameter deserializer accepts:
///
/// - `#[serde(alias)]` names are accepted but not shown (serde lists them with the field names,
///   schemars does not), so parameter types do not use `alias`;
/// - `u128` and `i128` get no bounds, which a JSON number in the schema cannot state exactly;
/// - `usize` and `isize` get the bounds of the platform the schema was generated on;
/// - the patterns of integer map keys, which schemars writes as `^\d+$` and `^-?\d+$`, are
///   replaced by [`UNSIGNED_KEY_PATTERN`] and [`SIGNED_KEY_PATTERN`], which admit what the
///   deserializer admits (no leading zero, no `-0`, ASCII digits only) but not the range of the
///   key's type: `256` matches the pattern of a `u8` key, which the deserializer refuses;
/// - a string pattern or length that a type's own `Deserialize` checks is not in the schema
///   unless the type says so with `#[schemars(...)]`.
fn schema<T: JsonSchema>() -> Value {
    let mut schema = SchemaGenerator::default()
        .into_root_schema_for::<T>()
        .to_value();
    add_integer_bounds(&mut schema);
    tighten_integer_key_patterns(&mut schema);
    schema
}

/// The pattern of an unsigned integer map key, written as JSON writes an integer: `0`, or ASCII
/// digits that do not start with `0`.
pub const UNSIGNED_KEY_PATTERN: &str = "^(0|[1-9][0-9]*)$";

/// The pattern of a signed integer map key: as [`UNSIGNED_KEY_PATTERN`], with an optional `-`
/// before a number other than `0`.
pub const SIGNED_KEY_PATTERN: &str = "^(0|-?[1-9][0-9]*)$";

/// Replaces schemars' patterns of integer map keys (`^\d+$`, `^-?\d+$`), which admit `01`, `-0`
/// and, in validators whose `\d` is Unicode, other digits, with the ones the deserializer
/// follows.
fn tighten_integer_key_patterns(schema: &mut Value) {
    match schema {
        Value::Object(object) => {
            if let Some(Value::Object(patterns)) = object.get_mut("patternProperties") {
                for (loose, tight) in [
                    (r"^\d+$", UNSIGNED_KEY_PATTERN),
                    (r"^-?\d+$", SIGNED_KEY_PATTERN),
                ] {
                    if let Some(value) = patterns.remove(loose) {
                        patterns.insert(String::from(tight), value);
                    }
                }
            }
            for value in object.values_mut() {
                tighten_integer_key_patterns(value);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(tighten_integer_key_patterns),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

/// Adds `minimum` and `maximum` to every schema object whose `format` names an integer width.
fn add_integer_bounds(schema: &mut Value) {
    match schema {
        Value::Object(object) => {
            let bounds: Option<(Value, Value)> = match object.get("format").and_then(Value::as_str)
            {
                Some("uint8") => Some((0.into(), u8::MAX.into())),
                Some("uint16") => Some((0.into(), u16::MAX.into())),
                Some("uint32") => Some((0.into(), u32::MAX.into())),
                Some("uint64") => Some((0.into(), u64::MAX.into())),
                Some("uint") => Some((0.into(), usize::MAX.into())),
                Some("int8") => Some((i8::MIN.into(), i8::MAX.into())),
                Some("int16") => Some((i16::MIN.into(), i16::MAX.into())),
                Some("int32") => Some((i32::MIN.into(), i32::MAX.into())),
                Some("int64") => Some((i64::MIN.into(), i64::MAX.into())),
                Some("int") => Some((isize::MIN.into(), isize::MAX.into())),
                _ => None,
            };
            if let Some((minimum, maximum)) = bounds {
                object.entry("minimum").or_insert(minimum);
                object.entry("maximum").or_insert(maximum);
            }
            for value in object.values_mut() {
                add_integer_bounds(value);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(add_integer_bounds),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use schemars::JsonSchema;
    use serde_json::{Value, json};

    use super::{SIGNED_KEY_PATTERN, UNSIGNED_KEY_PATTERN, schema};
    use firecraft_testkit::covers;

    #[derive(JsonSchema)]
    #[allow(dead_code, reason = "read through its schema only")]
    struct Keys {
        unsigned: BTreeMap<u32, u8>,
        signed: BTreeMap<i64, u8>,
        named: BTreeMap<String, u8>,
    }

    #[derive(JsonSchema)]
    #[allow(dead_code, reason = "read through its schema only")]
    struct Widths {
        i8: i8,
        i16: i16,
        i32: i32,
        i64: i64,
        u16: u16,
        u32: u32,
        u64: u64,
    }

    /// Every integer is described with the range its type holds, the only one the reader takes.
    #[test]
    fn integers_are_described_with_the_range_of_their_type() {
        covers!("ARC-035");
        let schema = schema::<Widths>();
        let range = |field: &str| {
            let described = &schema["properties"][field];
            (described["minimum"].clone(), described["maximum"].clone())
        };
        assert_eq!(range("i8"), (json!(-128), json!(127)));
        assert_eq!(range("i16"), (json!(-32_768), json!(32_767)));
        assert_eq!(range("i32"), (json!(i32::MIN), json!(i32::MAX)));
        assert_eq!(range("i64"), (json!(i64::MIN), json!(i64::MAX)));
        assert_eq!(range("u16"), (json!(0), json!(65_535)));
        assert_eq!(range("u32"), (json!(0), json!(u32::MAX)));
        assert_eq!(range("u64"), (json!(0), json!(u64::MAX)));
    }

    /// The patterns of integer keys admit what the parameter reader admits: no leading zero,
    /// no `-0`, and ASCII digits only.
    #[test]
    fn integer_keys_are_described_as_the_reader_reads_them() {
        covers!("ARC-035");
        let schema = schema::<Keys>();
        let patterns = |field: &str| -> Vec<String> {
            schema["properties"][field]["patternProperties"]
                .as_object()
                .map(|patterns| patterns.keys().cloned().collect())
                .unwrap_or_default()
        };
        assert_eq!(patterns("unsigned"), [UNSIGNED_KEY_PATTERN]);
        assert_eq!(patterns("signed"), [SIGNED_KEY_PATTERN]);
        assert_eq!(UNSIGNED_KEY_PATTERN, "^(0|[1-9][0-9]*)$");
        assert_eq!(SIGNED_KEY_PATTERN, "^(0|-?[1-9][0-9]*)$");
        assert_eq!(
            schema["properties"]["unsigned"]["patternProperties"][UNSIGNED_KEY_PATTERN],
            json!({"type": "integer", "format": "uint8", "minimum": 0, "maximum": 255})
        );
        assert_eq!(
            schema["properties"]["named"].get("patternProperties"),
            None::<&Value>
        );
        assert!(!schema.to_string().contains(r"\\d"), "{schema}");
    }
}
