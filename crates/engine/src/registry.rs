//! The command registry: every command, stored without its types, listed in a stable order.

use std::any::Any;
use std::collections::BTreeMap;
use std::sync::Arc;

use firecraft_model::{Category, CommandId, Error, error_code};
use firecraft_ports::{BoxFuture, MaybeSend, MaybeSync};
use schemars::{JsonSchema, SchemaGenerator};
use serde_json::Value;

use crate::command::{Command, Context};
use crate::params;
use crate::spec::{CommandMeta, CommandSpec};

/// A registered command with its types erased, so that commands of different types share one
/// table.
pub(crate) trait Registered: MaybeSend + MaybeSync {
    fn spec(&self) -> &CommandSpec;

    fn meta(&self) -> &CommandMeta;

    /// Checks `params` and returns the command's work, which produces its result as JSON. The
    /// parameters are checked here, before anything is spawned, so that a refusal costs nothing.
    fn start_json(
        &self,
        params: &Value,
        context: Context,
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
    ) -> Result<BoxFuture<'static, Result<Value, Error>>, Error> {
        let params: C::Params = params::from_value(params)?;
        let command = Arc::clone(&self.command);
        Ok(Box::pin(async move {
            let output = command.run(params, context).await?;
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
/// - the patterns of integer map keys (`^\d+$`, `^-?\d+$`) allow a leading zero, and `-0`,
///   which the deserializer refuses, as serde_json does;
/// - a string pattern or length that a type's own `Deserialize` checks is not in the schema
///   unless the type says so with `#[schemars(...)]`.
fn schema<T: JsonSchema>() -> Value {
    let mut schema = SchemaGenerator::default()
        .into_root_schema_for::<T>()
        .to_value();
    add_integer_bounds(&mut schema);
    schema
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
