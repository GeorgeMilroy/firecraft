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
        let id = CommandId::new(meta.id)
            .map_err(|_| Error::new(Category::Internal, error_code!("registry.malformed_id")))?;
        if self.commands.contains_key(meta.id) {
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
        self.commands.insert(meta.id, Arc::new(entry));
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

/// The JSON Schema (draft 2020-12) of `T`.
fn schema<T: JsonSchema>() -> Value {
    SchemaGenerator::default()
        .into_root_schema_for::<T>()
        .to_value()
}
