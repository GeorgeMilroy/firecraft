//! `connections.test` (CON-002, CON-051, CON-102, CON-103).

use firecraft_i18n::key;
use firecraft_model::{Category, Confirm, Effect, Error, Level, Record, RunsAs, Scope, Undo, text};
use firecraft_ports::BoxFuture;
use firecraft_store::records::Method;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::account::had_token;
use super::{Renew, meant, open, probes_need_attention, run_test, shown, usable};
use crate::command::{Command, Context};
use crate::commands::google::{account_standing, announce_if_changed, say_of_account};
use crate::connections::view::{ConnectionView, LastTest, NOT_READY, TestReport, parse_id};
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

/// `connections.test`: sends the probe of each service and reports each (CON-002). Called by the
/// interface or the CLI, the pause after a failed renewal and "needs attention" end first, so
/// that the test renews at once (CON-051); a script or an automation client waits as any other. The answers are not kept; the report is, in memory, as the connection's last test
/// (UX-361).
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
            let net = context.local().net();
            let (held, used, sources) = {
                let mut slot = open(&context).await?;
                let held = meant(&context, &mut slot, &id)?;
                let sources = match &held.record.credential {
                    Some(account) if held.record.method == Method::GoogleSignIn => {
                        let (_, _, book) = slot.connections()?;
                        Some(net.account_sources(account, book.users_of(account)))
                    }
                    _ => None,
                };
                (held, net.uses.now(&id), sources)
            };
            if !usable(held.holding) {
                return Err(Error::new(Category::InvalidInput, NOT_READY));
            }
            // The test renews a Google account's token, which may change the account's state
            // (CON-130).
            let account = match &held.record.credential {
                Some(credential) if held.record.method == Method::GoogleSignIn => Some((
                    credential.clone(),
                    account_standing(&context, credential).await?,
                )),
                _ => None,
            };
            // Only the user's own test ends the pause after a failed renewal (CON-051).
            let renew = match &account {
                _ if !context.caller().is_interactive() => Renew::WhenNeeded,
                Some((_, Some(_))) => Renew::First,
                _ => Renew::Now,
            };
            let tested = run_test(net, &held.record, renew).await;
            // A token that Google gave for this test shows that the account is well, whatever was
            // found before of it or of another of its connections (CON-130).
            if let (Some((credential, _)), Some(sources), Ok(test)) = (&account, sources, &tested)
                && had_token(test)
                && net.renewed_since(&id, &sources)
                && !probes_need_attention(net, &held.record)
            {
                say_of_account(&context, credential, sources, Ok(()));
            }
            if let Some((credential, before)) = &account {
                announce_if_changed(&context, credential, *before).await;
            }
            let test = tested?;
            let ended = net.clock.now_utc();
            // Kept as the connection's last test (UX-361), unless the connection went or its
            // credential was replaced while the probes ran: this test is not of that one.
            let connection = {
                let mut slot = open(&context).await?;
                let (store, keeper, book) = slot.connections()?;
                match book.entries.get_mut(&id) {
                    Some(now)
                        if net.uses.is(&id, used)
                            && now.record.credential == held.record.credential
                            && now.record.method == held.record.method =>
                    {
                        now.last_test = Some(LastTest {
                            at: ended,
                            test: test.clone(),
                        });
                        now.last_used = Some(ended);
                        // A test's use is saved with the connection at once (SEC-009). A write
                        // that fails is logged and fails nothing: the test was run.
                        let mut record = now.record.clone();
                        record.last_used = Some(ended.millis_since_epoch());
                        match keeper.save(store, &id, record.clone(), None).await {
                            Ok(_) => {
                                now.record = record;
                                net.uses.written(&id, ended);
                            }
                            Err(error) => context.ports().logger.log(
                                Record::new(Level::Warn, text!("last use not saved"))
                                    .with_code(error.code())
                                    .with_fact(text!("category"), error.category().text()),
                            ),
                        }
                        shown(&context, now)
                    }
                    Some(now) => shown(&context, now),
                    None => shown(&context, &held),
                }
            };
            context.local().changed(|changes| {
                changes.connections.changed.insert(id.as_str().to_owned());
            });
            Ok(TestOutput { test, connection })
        })
    }
}
