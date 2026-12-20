//! `app.info`: the version, commit and build date, the platform, and what the adapters can do
//! (ARC-083, ARC-022).

use firecraft_i18n::key;
use firecraft_model::{Confirm, Effect, Error, RunsAs, Scope, Undo, text};
use firecraft_ports::{BoxFuture, Support};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::about::About;
use crate::command::{Command, Context};
use crate::spec::{CommandMeta, StoreNeed};

/// `app.info` takes no parameters: `{}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppInfoParams {}

/// What `app.info` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AppInfoOutput {
    /// The release version, such as `0.0.1`.
    pub version: &'static str,
    /// The full hash of the commit the program was built from, or `unknown`.
    pub commit: &'static str,
    /// The date of that commit as `YYYY-MM-DD` in UTC, or `unknown`.
    pub build_date: &'static str,
    /// `desktop` or `web`.
    pub platform: &'static str,
    /// What the platform's adapters can do, port by port.
    pub capabilities: Vec<CapabilityInfo>,
}

/// One line of the capability report.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CapabilityInfo {
    /// The port, such as `http_client`.
    pub port: &'static str,
    /// The operation of the port, when only that operation differs.
    pub operation: Option<&'static str>,
    /// Whether it works on this platform.
    pub supported: bool,
    /// Why not, as an error code, when it does not.
    pub reason: Option<&'static str>,
}

/// The `app.info` command.
#[derive(Debug)]
pub struct AppInfo {
    output: AppInfoOutput,
}

impl AppInfo {
    /// The command, answering from `about`.
    #[must_use]
    pub fn new(about: About) -> Self {
        let capabilities = about
            .capabilities
            .entries()
            .iter()
            .map(|entry| {
                let reason = match entry.support {
                    Support::Supported => None,
                    Support::Unsupported(code) => Some(code.as_str()),
                };
                CapabilityInfo {
                    port: entry.port.as_str(),
                    operation: entry.operation,
                    supported: reason.is_none(),
                    reason,
                }
            })
            .collect();
        Self {
            output: AppInfoOutput {
                version: about.build.version,
                commit: about.build.commit,
                build_date: about.build.date,
                platform: about.platform.as_str(),
                capabilities,
            },
        }
    }
}

impl Command for AppInfo {
    type Params = AppInfoParams;
    type Output = AppInfoOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("app.info"),
        title: key!("Show app information"),
        summary: key!(
            "Shows the version, commit and build date of this program, the platform it runs on, \
             and what that platform can do."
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
        _params: AppInfoParams,
        _context: Context,
    ) -> BoxFuture<'a, Result<AppInfoOutput, Error>> {
        Box::pin(async move { Ok(self.output.clone()) })
    }
}
