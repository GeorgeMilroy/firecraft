//! The description of a command (spec 002, section 6): what the registry lists, the CLI prints
//! with `commands list`, and the interface and the safety policy read.

use firecraft_i18n::Key;
use firecraft_model::{CommandId, Confirm, Effect, RunsAs, Scope, StaticText, Undo};
use serde_json::{Map, Value};

/// What a command declares about itself in its source. Everything here is fixed at compile time;
/// the registry adds the JSON Schemas generated from the command's types to make a
/// [`CommandSpec`].
///
/// The fields are public and every command fills in each of them, so that a field added later
/// (`interactive_only` arrives in M1 with ARC-039) makes each command decide its value instead of
/// inheriting a default. The `estimate` of spec 002 is not a field: it depends on the parameters,
/// so it will be a method of [`Command`](crate::Command) with a default that predicts nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandMeta {
    /// The command ID, in the form of ARC-031. The registry refuses a malformed one. Static
    /// text, so that the engine can log it (ARC-081).
    pub id: StaticText,
    /// A short title in English, a translation key made with `firecraft_i18n::key!` (ARC-070).
    /// The engine does not translate: the interface and the CLI do, with
    /// `firecraft_i18n::translate`.
    pub title: Key,
    /// One sentence in English saying what the command does, a translation key as well.
    pub summary: Key,
    /// The strongest effect any invocation can have.
    pub effect: Effect,
    /// Whether it may also send data to a host that is not a Google API (the `external` mark).
    pub external: bool,
    /// What it acts on.
    pub scope: Scope,
    /// Whether it runs as a call or as a job.
    pub runs_as: RunsAs,
    /// How the activity log can reverse it.
    pub undo: Undo,
    /// Whether a `local` command asks before it deletes saved data.
    pub confirm: Confirm,
}

/// A registered command's full description: its [`CommandMeta`], its checked ID, and the JSON
/// Schemas of its parameters and result, generated from the Rust types.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandSpec {
    id: CommandId,
    meta: CommandMeta,
    params_schema: Value,
    result_schema: Value,
}

impl CommandSpec {
    pub(crate) const fn new(
        id: CommandId,
        meta: CommandMeta,
        params_schema: Value,
        result_schema: Value,
    ) -> Self {
        Self {
            id,
            meta,
            params_schema,
            result_schema,
        }
    }

    /// The command ID.
    #[must_use]
    pub const fn id(&self) -> &CommandId {
        &self.id
    }

    /// What the command declares about itself.
    #[must_use]
    pub const fn meta(&self) -> &CommandMeta {
        &self.meta
    }

    /// The JSON Schema (draft 2020-12) of the parameters.
    #[must_use]
    pub const fn params_schema(&self) -> &Value {
        &self.params_schema
    }

    /// The JSON Schema (draft 2020-12) of the result.
    #[must_use]
    pub const fn result_schema(&self) -> &Value {
        &self.result_schema
    }

    /// The description as JSON, as `firecraft-cli commands list --json` prints it (ARC-035):
    /// the words of spec 002, section 6, with the two schemas under `params` and `result`. The
    /// title and summary are the English keys, so that the JSON is the same in every language.
    #[must_use]
    pub fn to_json(&self) -> Value {
        let meta = &self.meta;
        let mut object = Map::new();
        object.insert(String::from("id"), Value::from(self.id.as_str()));
        object.insert(String::from("title"), Value::from(meta.title.english()));
        object.insert(String::from("summary"), Value::from(meta.summary.english()));
        object.insert(String::from("effect"), Value::from(meta.effect.as_str()));
        object.insert(String::from("external"), Value::from(meta.external));
        object.insert(String::from("scope"), Value::from(meta.scope.as_str()));
        object.insert(String::from("runs_as"), Value::from(meta.runs_as.as_str()));
        object.insert(String::from("undo"), Value::from(meta.undo.as_str()));
        object.insert(String::from("confirm"), Value::from(meta.confirm.as_str()));
        object.insert(String::from("params"), self.params_schema.clone());
        object.insert(String::from("result"), self.result_schema.clone());
        Value::Object(object)
    }
}
