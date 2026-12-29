//! `connections.add_service_account`, `connections.add_access_token` and
//! `connections.add_project` (CON-002, CON-003, CON-010 to CON-014, CON-024, CON-026 to CON-029,
//! CON-102, SEC-013, SEC-051, SEC-076).
//!
//! Each saves the connection only with an environment tag the caller chose (CON-003), and tests
//! it first, always: no parameter skips the test (CON-002). Called without a tag, a command
//! checks that the credential can be read, sends nothing and saves nothing. A connection is saved
//! although a service is unreachable: the test reports each service, and the rows ask only that
//! the user sees it; it is not saved when the test says that Google does not know the project at
//! all, since CON-102 asks that a typed project be checked before it is saved.

use firecraft_auth::ScopeSet;
use firecraft_auth::import_key_file;
use firecraft_clients::ProjectId;
use firecraft_i18n::key;
use firecraft_model::{Category, Confirm, Effect, Error, RunsAs, Scope, SecretBytes, Undo, text};
use firecraft_ports::BoxFuture;
use firecraft_store::keeping::CredentialHome;
use firecraft_store::records::{
    ConnectionRecord, CredentialRecord, Environment, Method, RecordId, ServiceAccountKeyRecord,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{Renew, meant, open, real_project_tag, run_test, shown, usable};
use crate::command::{Command, Context};
use crate::connections::texts::typed;
use crate::connections::view::{
    ConnectionView, LastTest, NOT_READY, SETTING_INVALID, Shown, Tag, TestReport,
};
use crate::connections::{Held, Holding, Net};
use crate::secret::SecretText;
use crate::spec::{CommandMeta, StoreNeed};

/// Why a connection was not saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NotSaved {
    /// No environment tag was chosen (CON-003): the test ran, nothing was saved.
    EnvironmentNeeded,
    /// Google does not know the project (CON-102): type another project ID.
    ProjectUnknown,
}

/// What the interface tells the user beside the result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Notice {
    /// A service account key is long-lived and powerful: recommend a least-privilege role, and
    /// the `gcloud` method, Google sign-in or a temporary token instead (SEC-013).
    KeyIsLongLived,
    /// The key was pasted: it is still in the clipboard and its history; offer to clear it
    /// (CON-010, SEC-033).
    ClearClipboard,
    /// The credential is kept for this session only, and asked for again after a reload
    /// (SEC-076): **Save on this device** (`connections.save_credential`) needs a passphrase.
    KeptForSessionOnly,
    /// A pasted token is kept in memory only and asked for again when it is no longer accepted
    /// (CON-027, CON-028).
    TokenInMemoryOnly,
    /// For a read-only connection with this credential, read-only is enforced by FireCraft
    /// alone, not by the token's scopes (SEC-008, CON-029).
    ReadOnlyByEngineAlone,
}

/// What an `add_*` command returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AddOutput {
    /// The connection saved; `None` when it was not.
    pub connection: Option<ConnectionView>,
    /// Why it was not saved.
    pub not_saved: Option<NotSaved>,
    /// What the test found per service (CON-002). The test runs before every save and no
    /// parameter skips it; it is absent only when no tag was given, when nothing could be saved
    /// and nothing was sent.
    pub test: Option<TestReport>,
    /// What to tell the user.
    pub notices: Vec<Notice>,
    /// What the service account key names, cleaned (SEC-128), so that the screen can show it
    /// before the user chooses a tag: given with `not_saved: environment_needed` for a key, and
    /// `None` otherwise (CON-003, CON-010).
    pub key: Option<KeyNames>,
}

/// What a service account key names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct KeyNames {
    /// The project the key file names (`project_id`).
    pub project_id: Shown,
    /// The service account's address (`client_email`).
    pub principal: Shown,
}

/// The settings every new connection is given.
pub(crate) struct Settings {
    pub(crate) environment: Option<Tag>,
    /// What the key names, for an answer that saved nothing for want of a tag.
    pub(crate) key: Option<KeyNames>,
}

/// The name of a new connection: the one given, or the project ID (spec 005 section 9), which holds
/// nothing that a name may not.
pub(crate) fn name_of(name: Option<String>, project_id: &str) -> Result<String, Error> {
    match name {
        Some(name) => typed(name, text!("name")),
        None => Ok(project_id.to_owned()),
    }
}

/// Tests `record` and saves it with `credential`, when a tag was chosen and Google knows the
/// project. Without a tag nothing can be saved (CON-003), so nothing is sent either: the caller
/// learns only that the credential can be read. Its source is already in the driver; it is taken
/// out again when the connection is not saved.
pub(crate) async fn test_and_save(
    context: &Context,
    mut record: ConnectionRecord,
    credential: Option<(RecordId, CredentialRecord)>,
    holding: Holding,
    settings: &Settings,
    notices: Vec<Notice>,
) -> Result<AddOutput, Error> {
    let net = context.local().net();
    let new_id = record.id.clone();
    let outcome = async {
        let Some(tag) = settings.environment else {
            return Ok(AddOutput {
                connection: None,
                not_saved: Some(NotSaved::EnvironmentNeeded),
                test: None,
                notices: notices.clone(),
                key: settings.key.clone(),
            });
        };
        let test = run_test(net, &record, Renew::WhenNeeded).await?;
        // The overview shows this test as the connection's last one (UX-361).
        let ended = net.clock.now_utc();
        if test.project_unknown {
            return Ok(AddOutput {
                connection: None,
                not_saved: Some(NotSaved::ProjectUnknown),
                test: Some(test),
                notices: notices.clone(),
                key: None,
            });
        }
        let mut slot = open(context).await?;
        // A sign-out can have begun while it was tested.
        net.google.may_use(record.credential.as_ref())?;
        let (store, keeper, book) = slot.connections()?;
        record.position = book.next_position();
        record.environment = real_project_tag(tag)?.into();
        // The test just run used the credential: saved with the connection at once (SEC-009).
        record.last_used = Some(ended.millis_since_epoch());
        keeper
            .save(store, &record.id, record.clone(), credential)
            .await?;
        net.uses.written(&record.id, ended);
        // Saved: now the engine shows it, and the safety policy knows its read-only mark.
        net.mark(&record);
        let id = record.id.clone();
        let held = Held {
            record,
            holding,
            project_gone: false,
            last_test: Some(LastTest {
                at: ended,
                test: test.clone(),
            }),
            last_used: Some(ended),
        };
        let view = shown(context, &held);
        book.entries.insert(id.clone(), held);
        context.local().changed(|changes| {
            changes.connections.appeared.insert(id.as_str().to_owned());
        });
        Ok(AddOutput {
            connection: Some(view),
            not_saved: None,
            test: Some(test),
            notices: notices.clone(),
            key: None,
        })
    }
    .await;
    if !matches!(
        outcome,
        Ok(AddOutput {
            connection: Some(_),
            ..
        })
    ) {
        net.detach(&new_id);
    }
    outcome
}

/// A new record of `method`, its tag still to be chosen.
pub(crate) fn new_record(
    context: &Context,
    name: String,
    project_id: String,
    method: Method,
    principal: Option<String>,
    credential: Option<RecordId>,
    read_only: bool,
) -> Result<ConnectionRecord, Error> {
    let random = context.local().random()?;
    let id = RecordId::new(&*random)?;
    // The tag is set from the caller's choice when it is saved; nothing is saved without one.
    let mut record = ConnectionRecord::new(
        id,
        name,
        project_id,
        method,
        Environment::Production,
        principal,
        credential,
    );
    record.read_only = read_only;
    // When it is saved, it was added now (SEC-009).
    record.added = Some(context.ports().clock.now_utc().millis_since_epoch());
    Ok(record)
}

fn session_notice(context: &Context, notices: &mut Vec<Notice>) {
    if context.local().home() != CredentialHome::Vault {
        notices.push(Notice::KeptForSessionOnly);
    }
}

// ----- connections.add_service_account ---------------------------------------------------------

/// `connections.add_service_account`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddServiceAccountParams {
    /// The key file's text (CON-010). Erased once imported; never logged or shown.
    pub key: SecretText,
    /// The project: the key file's own when not given; another one the service account can
    /// reach (CON-014).
    #[serde(default)]
    pub project_id: Option<String>,
    /// The connection's name; the project ID when not given.
    #[serde(default)]
    pub name: Option<String>,
    /// The environment tag. Without it nothing is tested and nothing is saved (CON-003).
    #[serde(default)]
    pub environment: Option<Tag>,
    /// Whether the connection is read-only (SEC-050).
    #[serde(default)]
    pub read_only: bool,
    /// Whether the key was pasted rather than chosen or dropped, so that the user is offered to
    /// clear the clipboard (CON-010).
    #[serde(default)]
    pub pasted: bool,
}

/// `connections.add_service_account` (CON-010 to CON-013, SEC-013).
#[derive(Clone, Copy, Debug, Default)]
pub struct AddServiceAccount;

impl Command for AddServiceAccount {
    type Params = AddServiceAccountParams;
    type Output = AddOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.add_service_account"),
        title: key!("Add a service account key"),
        summary: key!(
            "Imports a service account key, tests the connection and saves it with its \
             environment tag."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::Inverse,
        confirm: Confirm::None,
        // It changes connections and credentials (ARC-039).
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn run<'a>(
        &'a self,
        params: AddServiceAccountParams,
        context: Context,
    ) -> BoxFuture<'a, Result<AddOutput, Error>> {
        Box::pin(async move {
            let mut params = params;
            let net = context.local().net();
            let network = super::network(net)?;
            if let Some(tag) = params.environment {
                real_project_tag(tag)?;
            }
            // The key is handed to the signer and the text erased (CON-012, SEC-005).
            let key = import_key_file(params.key.take(), &*network.signer).await?;
            let project_id = params
                .project_id
                .take()
                .unwrap_or_else(|| key.project_id().to_owned());
            ProjectId::parse(&project_id)?;
            let random = context.local().random()?;
            let credential_id = RecordId::new(&*random)?;
            let name = name_of(params.name.take(), &project_id)?;
            let record = new_record(
                &context,
                name,
                project_id,
                Method::ServiceAccountKey,
                Some(key.client_email().to_owned()),
                Some(credential_id.clone()),
                params.read_only,
            )?;
            let credential = CredentialRecord::ServiceAccountKey(ServiceAccountKeyRecord::of(&key));
            let names = KeyNames {
                project_id: Shown::of(key.project_id()),
                principal: Shown::of(key.client_email()),
            };
            drop(key);
            let holding = net.attach(&record, Some(&credential));
            let mut notices = vec![Notice::KeyIsLongLived];
            if params.pasted {
                notices.push(Notice::ClearClipboard);
            }
            session_notice(&context, &mut notices);
            let settings = Settings {
                environment: params.environment,
                key: Some(names),
            };
            test_and_save(
                &context,
                record,
                Some((credential_id, credential)),
                holding,
                &settings,
                notices,
            )
            .await
        })
    }
}

// ----- connections.add_access_token ------------------------------------------------------------

/// `connections.add_access_token`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddAccessTokenParams {
    /// The access token the user obtained (CON-026). Held in memory only; never written,
    /// logged, shown or sent anywhere to be inspected (CON-027, CON-028).
    pub token: SecretText,
    /// The project.
    pub project_id: String,
    /// The connection's name; the project ID when not given.
    #[serde(default)]
    pub name: Option<String>,
    /// A label for the principal, which is otherwise shown as unknown (CON-029).
    #[serde(default)]
    pub label: Option<String>,
    /// The environment tag. Without it nothing is tested and nothing is saved (CON-003).
    #[serde(default)]
    pub environment: Option<Tag>,
    /// Whether the connection is read-only (SEC-050), which the engine alone enforces.
    #[serde(default)]
    pub read_only: bool,
}

/// `connections.add_access_token` (CON-026 to CON-029).
#[derive(Clone, Copy, Debug, Default)]
pub struct AddAccessToken;

impl Command for AddAccessToken {
    type Params = AddAccessTokenParams;
    type Output = AddOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.add_access_token"),
        title: key!("Add a connection with a pasted token"),
        summary: key!(
            "Takes an access token the user obtained, tests the connection and saves it without \
             the token."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::Inverse,
        confirm: Confirm::None,
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn run<'a>(
        &'a self,
        params: AddAccessTokenParams,
        context: Context,
    ) -> BoxFuture<'a, Result<AddOutput, Error>> {
        Box::pin(async move {
            let mut params = params;
            let net = context.local().net();
            super::network(net)?;
            if let Some(tag) = params.environment {
                real_project_tag(tag)?;
            }
            ProjectId::parse(&params.project_id)?;
            let name = name_of(params.name.take(), &params.project_id)?;
            let label = params.label.take().filter(|label| !label.is_empty());
            let label = label
                .map(|label| typed(label, text!("label")))
                .transpose()?;
            let mut record = new_record(
                &context,
                name,
                params.project_id.clone(),
                Method::PastedToken,
                None,
                None,
                params.read_only,
            )?;
            record.principal_label = label;
            net.attach(&record, None);
            // The token goes to the driver alone (CON-027).
            if let Err(error) = net.driver.supply_pasted(&record.id, params.token.take()) {
                net.detach(&record.id);
                return Err(error);
            }
            let mut notices = vec![Notice::TokenInMemoryOnly];
            if params.read_only {
                notices.push(Notice::ReadOnlyByEngineAlone);
            }
            let settings = Settings {
                environment: params.environment,
                key: None,
            };
            test_and_save(
                &context,
                record,
                None,
                Holding::Pasted {
                    token: Some(net.pasted()),
                },
                &settings,
                notices,
            )
            .await
        })
    }
}

// ----- connections.add_project -----------------------------------------------------------------

/// `connections.add_project`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddProjectParams {
    /// A saved connection whose credential reaches the project (CON-014); or `account`.
    #[serde(default)]
    pub from: Option<String>,
    /// A signed-in Google account, by its credential's ID, whose projects were listed
    /// (CON-024, UX-363); or `from`.
    #[serde(default)]
    pub account: Option<String>,
    /// The project, listed (CON-024) or typed (CON-102).
    pub project_id: String,
    /// The connection's name; the project ID when not given.
    #[serde(default)]
    pub name: Option<String>,
    /// The environment tag. Without it nothing is tested and nothing is saved (CON-003).
    #[serde(default)]
    pub environment: Option<Tag>,
    /// Whether the connection is read-only (SEC-050).
    #[serde(default)]
    pub read_only: bool,
}

/// `connections.add_project`: another project reached with a credential already held (CON-014,
/// CON-024, CON-102). The new connection shares the credential: a service account key is kept
/// once; a pasted token is given to the new connection too, in memory.
#[derive(Clone, Copy, Debug, Default)]
pub struct AddProject;

/// The copy of `from`'s pasted token, for a connection that uses the same account.
pub(crate) async fn pasted_token(net: &Net, from: &RecordId) -> Option<SecretBytes> {
    net.driver
        .with_token(from, ScopeSet::NONE, |token, _, _| {
            let bytes = token.expose();
            let mut copy = SecretBytes::with_capacity(bytes.len());
            let _ = copy.extend_within_capacity(bytes);
            copy
        })
        .await
        .ok()
}

/// Gives `record`, which shares `from`'s credential, its source: the credential record for a
/// key, the same token for a pasted token.
pub(crate) async fn attach_shared(
    context: &Context,
    from: &Held,
    record: &ConnectionRecord,
) -> Result<Holding, Error> {
    let net = context.local().net();
    match from.record.method {
        Method::PastedToken => {
            net.attach(record, None);
            // The copy holds the same token, by its identity too (CON-109).
            let shared = match from.holding {
                Holding::Pasted { token } => token,
                _ => None,
            };
            let token = match (shared, pasted_token(net, &from.record.id).await) {
                (Some(shared), Some(token)) => net
                    .driver
                    .supply_pasted(&record.id, token)
                    .is_ok()
                    .then_some(shared),
                _ => None,
            };
            Ok(Holding::Pasted { token })
        }
        _ => {
            let credential = match &record.credential {
                Some(id) => {
                    let mut slot = open(context).await?;
                    net.google.may_use(Some(id))?;
                    let (store, keeper, _) = slot.connections()?;
                    keeper.credential(store, id).await?
                }
                None => None,
            };
            let holding = net.attach(record, credential.as_ref());
            if usable(holding) {
                Ok(holding)
            } else {
                net.detach(&record.id);
                Err(Error::new(Category::InvalidInput, NOT_READY))
            }
        }
    }
}

/// Adds `params.project_id` as a connection of the signed-in account `account` (CON-014,
/// CON-024): the connection names the account's credential, which stays one record.
async fn add_from_account(
    context: &Context,
    account: &RecordId,
    name: String,
    params: &AddProjectParams,
) -> Result<AddOutput, Error> {
    let credential = {
        let mut slot = open(context).await?;
        context.local().net().google.may_use(Some(account))?;
        let (store, keeper, _) = slot.connections()?;
        keeper.credential(store, account).await?
    };
    let Some(CredentialRecord::GoogleSignIn(sign_in)) = &credential else {
        return Err(Error::new(
            Category::NotFound,
            crate::connections::google::NO_SUCH_ACCOUNT,
        ));
    };
    let principal = (!sign_in.email.is_empty()).then(|| sign_in.email.clone());
    let record = new_record(
        context,
        name,
        params.project_id.clone(),
        Method::GoogleSignIn,
        principal,
        Some(account.clone()),
        params.read_only,
    )?;
    let net = context.local().net();
    let holding = net.attach(&record, credential.as_ref());
    drop(credential);
    if !usable(holding) {
        net.detach(&record.id);
        return Err(Error::new(Category::InvalidInput, NOT_READY));
    }
    let mut notices = Vec::new();
    session_notice(context, &mut notices);
    let settings = Settings {
        environment: params.environment,
        key: None,
    };
    test_and_save(context, record, None, holding, &settings, notices).await
}

impl Command for AddProject {
    type Params = AddProjectParams;
    type Output = AddOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.add_project"),
        title: key!("Add another project"),
        summary: key!("Adds a project reached with the credential of a saved connection."),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::Inverse,
        confirm: Confirm::None,
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn run<'a>(
        &'a self,
        params: AddProjectParams,
        context: Context,
    ) -> BoxFuture<'a, Result<AddOutput, Error>> {
        Box::pin(async move {
            let mut params = params;
            super::network(context.local().net())?;
            if let Some(tag) = params.environment {
                real_project_tag(tag)?;
            }
            ProjectId::parse(&params.project_id)?;
            let from_id = match (params.from.as_deref(), params.account.as_deref()) {
                (Some(from), None) => crate::connections::view::parse_id(from)?,
                (None, Some(account)) => {
                    let account = crate::connections::view::parse_id(account)?;
                    let name = name_of(params.name.take(), &params.project_id)?;
                    return add_from_account(&context, &account, name, &params).await;
                }
                _ => return Err(Error::new(Category::InvalidInput, SETTING_INVALID)),
            };
            let from = {
                let mut slot = open(&context).await?;
                meant(&context, &mut slot, &from_id)?
            };
            let name = name_of(params.name.take(), &params.project_id)?;
            let mut record = new_record(
                &context,
                name,
                params.project_id.clone(),
                from.record.method,
                from.record.principal.clone(),
                from.record.credential.clone(),
                params.read_only,
            )?;
            record
                .principal_label
                .clone_from(&from.record.principal_label);
            let holding = attach_shared(&context, &from, &record).await?;
            let mut notices = Vec::new();
            if from.record.method == Method::ServiceAccountKey {
                notices.push(Notice::KeyIsLongLived);
            } else {
                notices.push(Notice::TokenInMemoryOnly);
                if params.read_only {
                    notices.push(Notice::ReadOnlyByEngineAlone);
                }
            }
            session_notice(&context, &mut notices);
            let settings = Settings {
                environment: params.environment,
                key: None,
            };
            test_and_save(&context, record, None, holding, &settings, notices).await
        })
    }
}
