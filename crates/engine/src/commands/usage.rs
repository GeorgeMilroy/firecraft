//! `usage.session.get` and `usage.session.reset` (PRD-016, PRD-050): the session meter, read and
//! zeroed. Both are `local`: they change nothing saved and send nothing.

use firecraft_i18n::key;
use firecraft_model::{Confirm, Effect, Error, RunsAs, Scope, Undo, text};
use firecraft_ports::BoxFuture;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::command::{Command, Context};
use crate::meter::SessionUsage;
use crate::spec::{CommandMeta, StoreNeed};

/// `usage.session.get` takes no parameters: `{}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetParams {}

/// `usage.session.get` (PRD-016, PRD-050): the totals per connection and database, and per tab.
#[derive(Clone, Copy, Debug, Default)]
pub struct GetSession;

impl Command for GetSession {
    type Params = GetParams;
    type Output = SessionUsage;

    const META: CommandMeta = CommandMeta {
        id: text!("usage.session.get"),
        title: key!("Show the session meter"),
        summary: key!(
            "Shows what this session's requests have cost, per connection, database and tab."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::None,
    };

    fn run<'a>(
        &'a self,
        _params: GetParams,
        context: Context,
    ) -> BoxFuture<'a, Result<SessionUsage, Error>> {
        Box::pin(async move { Ok(context.local().net().meter.session()) })
    }
}

/// `usage.session.reset`: `{"connection": "<ID>"}` for one connection, `{}` for every one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResetParams {
    /// The connection whose figures are set to zero; every connection's when not given.
    #[serde(default)]
    pub connection: Option<String>,
}

/// `usage.session.reset` (PRD-016, PRD-050): sets the figures of one connection, or of every
/// connection, and every tab's figure of it, to zero, with no confirmation; returns the meter
/// after.
#[derive(Clone, Copy, Debug, Default)]
pub struct ResetSession;

impl Command for ResetSession {
    type Params = ResetParams;
    type Output = SessionUsage;

    const META: CommandMeta = CommandMeta {
        id: text!("usage.session.reset"),
        title: key!("Reset the session meter"),
        summary: key!("Sets the session meter of one connection, or of every connection, to zero."),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::None,
    };

    fn run<'a>(
        &'a self,
        params: ResetParams,
        context: Context,
    ) -> BoxFuture<'a, Result<SessionUsage, Error>> {
        Box::pin(async move {
            let meter = &context.local().net().meter;
            meter.reset(params.connection.as_deref());
            Ok(meter.session())
        })
    }
}
