//! `connections.test` (CON-002, CON-051, CON-102, CON-103).

use firecraft_i18n::key;
use firecraft_model::{Category, Confirm, Effect, Error, RunsAs, Scope, Undo, text};
use firecraft_ports::BoxFuture;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{open, run_test, saved, shown, usable};
use crate::command::{Command, Context};
use crate::connections::view::{ConnectionView, NOT_READY, TestReport, parse_id};
use crate::spec::{CommandMeta, StoreNeed};

/// `connections.test`: `{"connection": "<ID>"}`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TestParams {
    /// The connection.
    pub connection: String,
}

/// What `connections.test` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct TestOutput {
    /// The report, per service.
    pub test: TestReport,
    /// The connection after the test, whose state may have changed (CON-053).
    pub connection: ConnectionView,
}

/// `connections.test`: sends the probe of each service and reports each (CON-002). The pause
/// after a failed renewal and "needs attention" end first, so that the test renews at once
/// (CON-051). The answers are not kept.
#[derive(Clone, Copy, Debug, Default)]
pub struct Test;

impl Command for Test {
    type Params = TestParams;
    type Output = TestOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.test"),
        title: key!("Test a connection"),
        summary: key!("Checks whether each service of the connection's project can be reached."),
        effect: Effect::Read,
        external: false,
        scope: Scope::Connection,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::Open,
    };

    fn connection(params: &TestParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn run<'a>(
        &'a self,
        params: TestParams,
        context: Context,
    ) -> BoxFuture<'a, Result<TestOutput, Error>> {
        Box::pin(async move {
            let id = parse_id(&params.connection)?;
            // The store is not held while the probes run.
            let held = {
                let mut slot = open(&context).await?;
                saved(&mut slot, &id)?
            };
            if !usable(held.holding) {
                return Err(Error::new(Category::InvalidInput, NOT_READY));
            }
            let test = run_test(context.local().net(), &held.record, true).await?;
            context.local().changed(|changes| {
                changes.connections.changed.insert(id.as_str().to_owned());
            });
            Ok(TestOutput {
                test,
                connection: shown(&context, &held),
            })
        })
    }
}
