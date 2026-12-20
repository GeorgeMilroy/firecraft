//! `testkit.probes.write`: the no-op `write` command that only test builds register, to prove
//! the safety policy (QA-057, ARC-033). Its body counts how often it ran and returns the count,
//! so a test sees that an invocation the policy refused never reached it.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use firecraft_i18n::key;
use firecraft_model::{Confirm, Effect, Error, RunsAs, Scope, Undo, text};
use firecraft_ports::BoxFuture;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::command::{Command, Context};
use crate::spec::{CommandMeta, StoreNeed};

/// `testkit.probes.write`: `{"connection": "<connection ID>"}`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WriteProbeParams {
    /// The connection it writes to, for the safety policy.
    pub connection: String,
}

/// What the probe returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct WriteProbeOutput {
    /// How many times its body has run in this engine, this time included.
    pub runs: u64,
}

/// The probe. It sends nothing and changes nothing; it only counts.
#[derive(Clone, Debug, Default)]
pub struct WriteProbe {
    runs: Arc<AtomicU64>,
}

impl Command for WriteProbe {
    type Params = WriteProbeParams;
    type Output = WriteProbeOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("testkit.probes.write"),
        title: key!("Test write"),
        summary: key!("Writes nothing; proves the safety policy in test builds."),
        effect: Effect::Write,
        external: false,
        scope: Scope::Connection,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::None,
    };

    fn connection(params: &WriteProbeParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn run<'a>(
        &'a self,
        _params: WriteProbeParams,
        _context: Context,
    ) -> BoxFuture<'a, Result<WriteProbeOutput, Error>> {
        Box::pin(async move {
            let runs = self.runs.fetch_add(1, Ordering::SeqCst).saturating_add(1);
            Ok(WriteProbeOutput { runs })
        })
    }
}
