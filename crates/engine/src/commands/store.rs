//! `store.open` (ARC-030, LOC-016): opens the local store, or tries again after it could not be
//! opened. The retry of LOC-016 is this command, so that the interface and the CLI reach it the
//! same way as every other operation on the store.

use firecraft_i18n::key;
use firecraft_model::{Confirm, Effect, Error, RunsAs, Scope, Undo, text};
use firecraft_ports::BoxFuture;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::command::{Command, Context};
use crate::spec::{CommandMeta, StoreNeed};

/// `store.open` takes no parameters: `{}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpenParams {}

/// What `store.open` returns: the state the store is in now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct OpenOutput {
    /// `ready`, `read_only`, `held_elsewhere`, `key_unreadable`, `refused`, `failed` or
    /// `absent`.
    pub state: &'static str,
    /// The store did not exist and was created now.
    pub created: bool,
    /// The code of what keeps it from being written or opened, when there is one (LOC-016:
    /// the cause as the keychain reports it is the error's fact `cause`).
    pub cause: Option<&'static str>,
}

/// `store.open`. An open store is left as it is; a store that could not be opened is opened
/// again, which changes nothing stored when it fails (LOC-016).
#[derive(Clone, Copy, Debug, Default)]
pub struct Open;

impl Command for Open {
    type Params = OpenParams;
    type Output = OpenOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("store.open"),
        title: key!("Open saved data"),
        summary: key!("Opens the saved data, or tries again after it could not be read."),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        // It opens the store itself, and reports a failure as its result.
        store: StoreNeed::None,
    };

    fn run<'a>(
        &'a self,
        _params: OpenParams,
        context: Context,
    ) -> BoxFuture<'a, Result<OpenOutput, Error>> {
        Box::pin(async move {
            let state = context.local().open().await;
            Ok(OpenOutput {
                state: state.name().as_str(),
                created: matches!(state, crate::StoreState::Ready { created: true }),
                cause: state.error().map(|error| error.code().as_str()),
            })
        })
    }
}
