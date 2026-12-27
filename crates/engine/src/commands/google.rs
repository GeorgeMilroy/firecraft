//! The Google sign-in commands (CON-080, CON-105, CON-129 to CON-135, SEC-011, SEC-012,
//! SEC-127, SEC-128): the OAuth clients, the sign-in and its decision, one more scope, and the
//! listing of the signed-in accounts. Signing out is `connections.remove_credential`
//! ([`super::connections::remove`]); an account's projects are listed by `projects.list` and
//! added by `connections.add_project` with the account named.
//!
//! - Every command that changes a credential is interactive-only (ARC-039); the listings are
//!   not, and send nothing.
//! - A program without the sign-in ports (the web app) refuses every command that needs them with
//!   [`ARRIVES_LATER`]; its listings are empty, since its credentials are kept for the session,
//!   which keeps no client and no sign-in.
//! - A sign-in holds the store only to read the client and the grants held, and to write what
//!   the user keeps; never while it waits for the browser or for Google, so that the renewals of
//!   the other connections go on (they open their secrets from the store).

use firecraft_auth::google::scopes::RequestedScopes;
use firecraft_auth::google::{
    AccountStanding, ExchangeFailure, GrantedScopes, HeldAccount, HeldGrant, HeldGrantDecision,
    OAuthClient, RefreshOutcome, ServiceSelection, SignInFailureKind, SignInMode, SignInPorts,
    SignInRequest, SignInService, SignedIn, Subject, read_client_file, sign_in,
};
use firecraft_i18n::key;
use firecraft_model::{Category, Confirm, Effect, Error, OutsideText, RunsAs, Scope, Undo, text};
use firecraft_ports::BoxFuture;
use firecraft_store::keeping::{CredentialHome, SIGN_IN_NEEDS_VAULT};
use firecraft_store::records::{
    CredentialRecord, GoogleSignInRecord, OAuthClientRecord, RecordId, Secret,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::command::{Command, ConfirmText, Confirmation, Context};
use crate::commands::connections::open;
use crate::connections::google::{
    ANSWER_INVALID, ARRIVES_LATER, AccountSources, AccountView, Asks, CLIENT_IN_USE,
    CLIENT_MISSING, ClientView, DECISION_LIFETIME, GooglePorts, MANUAL_REVOCATION_PAGE,
    NO_SUCH_ACCOUNT, NO_SUCH_CLIENT, Pending, ServiceGrant, ServiceName, account_view, address_of,
    attention_of, client_of, client_record_of, client_view, granted_of, secret_copy, services_of,
    sign_in_of,
};
use crate::connections::view::{SETTING_INVALID, Shown, parse_id, setting_refused, whole_minutes};
use crate::connections::{Net, NetworkPorts};
use crate::secret::SecretText;
use crate::spec::{CommandMeta, StoreNeed};

/// The network and sign-in ports, or [`ARRIVES_LATER`] for a program that has none.
pub(crate) fn google_ports(net: &Net) -> Result<(NetworkPorts, GooglePorts), Error> {
    let network = net
        .network
        .clone()
        .ok_or_else(|| Error::new(Category::Unsupported, ARRIVES_LATER))?;
    let google = network
        .google
        .clone()
        .ok_or_else(|| Error::new(Category::Unsupported, ARRIVES_LATER))?;
    Ok((network, google))
}

/// Refuses in the session, which keeps no client and no sign-in (SEC-076).
fn vault_only(context: &Context) -> Result<(), Error> {
    if context.local().home() != CredentialHome::Vault {
        return Err(Error::new(Category::Unsupported, SIGN_IN_NEEDS_VAULT));
    }
    Ok(())
}

/// Every credential kept, read with the store held for that moment only.
async fn kept_credentials(context: &Context) -> Result<Vec<CredentialRecord>, Error> {
    let mut slot = context.hold(StoreNeed::Open).await?;
    let (store, keeper) = slot.keeper()?;
    keeper.credentials(store).await
}

/// The accounts kept with the client `id`.
fn users_of_client<'a>(
    credentials: &'a [CredentialRecord],
    id: &'a RecordId,
) -> impl Iterator<Item = &'a GoogleSignInRecord> + 'a {
    credentials
        .iter()
        .filter_map(move |credential| match credential {
            CredentialRecord::GoogleSignIn(sign_in) if sign_in.client == *id => Some(sign_in),
            _ => None,
        })
}

/// The refusal of a client in use (CON-133), with the number of accounts as the fact
/// `accounts`; `connections.google_client.list` names them.
fn in_use(accounts: u64) -> Error {
    Error::new(Category::InvalidInput, CLIENT_IN_USE).with_fact(text!("accounts"), accounts)
}

/// The state of the account `credential` now, as a change notice compares it: the code that puts
/// it or one of its connections into "needs attention", or `None`.
pub(crate) async fn account_standing(
    context: &Context,
    credential: &RecordId,
) -> Result<Option<&'static str>, Error> {
    let mut slot = open(context).await?;
    let (_, _, book) = slot.connections()?;
    let users = book.users_of(credential);
    drop(slot);
    Ok(attention_of(context.local().net(), credential, &users).map(|error| error.code().as_str()))
}

/// Tells the interface that the account `credential` changed.
pub(crate) fn announce_account(context: &Context, credential: &RecordId) {
    context.local().changed(|changes| {
        changes
            .connections
            .accounts
            .insert(credential.as_str().to_owned());
    });
}

/// Tells the account `credential` and its connections, as they were when `sources` were taken, what
/// was found out since of the account itself, and the interface which of them changed. Only what they
/// say themselves is what Home and the connections show, with the step it needs (CON-130, CON-133).
pub(crate) fn say_of_account(
    context: &Context,
    credential: &RecordId,
    sources: AccountSources,
    told: Result<(), &Error>,
) {
    let changed = context.local().net().account_told(sources, told);
    if changed.is_empty() {
        return;
    }
    announce_account(context, credential);
    context.local().changed(|changes| {
        let connections = changed.iter().filter(|id| *id != credential);
        let connections = connections.map(|id| id.as_str().to_owned());
        changes.connections.changed.extend(connections);
    });
}

/// Tells the interface about the account `credential` if its state is no longer `before`, as a
/// listing or a test that renewed its token may leave it (CON-130).
pub(crate) async fn announce_if_changed(
    context: &Context,
    credential: &RecordId,
    before: Option<&'static str>,
) {
    // A store that cannot be read now announces nothing: the listing of accounts says why.
    if let Ok(now) = account_standing(context, credential).await
        && now != before
    {
        announce_account(context, credential);
    }
}

/// The view of the account `id`, read now with its connections.
async fn view_of_account(context: &Context, id: &RecordId) -> Result<AccountView, Error> {
    let mut slot = open(context).await?;
    let (store, keeper, book) = slot.connections()?;
    let credentials = keeper.credentials(store).await?;
    let sign_in = sign_in_of(&credentials, id)
        .ok_or_else(|| Error::new(Category::NotFound, NO_SUCH_ACCOUNT))?;
    let users = book.users_of(id);
    Ok(account_view(
        sign_in,
        &credentials,
        users,
        context.local().net(),
    ))
}

// ----- connections.google_client.set -----------------------------------------------------------

/// `connections.google_client.set`: a client from its file, or from its ID and secret typed
/// (CON-129). The secret and the file are secret parameters, erased once read.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetClientParams {
    /// The name the user gives it (CON-133).
    pub name: String,
    /// The text of the client file Google Cloud gave: an `installed` client (CON-129).
    #[serde(default)]
    pub file: Option<SecretText>,
    /// The client ID, typed; with `secret`, instead of `file`.
    #[serde(default)]
    pub client_id: Option<String>,
    /// The client secret, typed.
    #[serde(default)]
    pub secret: Option<SecretText>,
    /// The ID of a saved client this one replaces; a new client when not given. A client used by
    /// a signed-in account is not replaced (CON-133).
    #[serde(default)]
    pub client: Option<String>,
}

/// What `connections.google_client.set` saved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SetClientOutput {
    /// The client saved.
    pub client: ClientView,
}

/// `connections.google_client.set` (CON-129, CON-133, SEC-001, SEC-061).
#[derive(Clone, Copy, Debug, Default)]
pub struct SetClient;

/// The client a file or a typed ID and secret describe, read and checked with every refusal
/// CON-129 names; the secrets given are erased. `name` is the name the user gives it, refused
/// when blank; `None` for a check that names nothing.
fn read_client(
    name: Option<String>,
    file: Option<SecretText>,
    client_id: Option<String>,
    secret: Option<SecretText>,
) -> Result<OAuthClient, Error> {
    if name.as_deref().is_some_and(|name| name.trim().is_empty()) {
        return Err(setting_refused(text!("name")));
    }
    let name = name.unwrap_or_default();
    match (file, client_id, secret) {
        (Some(mut file), None, None) => {
            let bytes = file.take();
            let (id, secret) = read_client_file(&bytes).map_err(|refusal| refusal.to_error())?;
            Ok(OAuthClient::new(name, id, secret))
        }
        (None, Some(id), Some(mut secret)) => {
            OAuthClient::typed(name, &id, secret.take()).map_err(|refusal| refusal.to_error())
        }
        _ => Err(Error::new(Category::InvalidInput, SETTING_INVALID)),
    }
}

/// The client the parameters describe, read and checked; the secrets given are erased.
fn client_from(params: &mut SetClientParams) -> Result<OAuthClient, Error> {
    read_client(
        Some(params.name.clone()),
        params.file.take(),
        params.client_id.take(),
        params.secret.take(),
    )
}

/// The accounts of the saved client `id` that `client_id` is supplied again for, checked
/// (CON-133). A client no account uses is replaced by any client. A client accounts use is
/// supplied again only as the same client, with its secret and name new, whether its record is
/// kept (Google refused the client) or gone: the account keeps its grant, which only that client
/// can renew.
///
/// # Errors
///
/// [`NO_SUCH_CLIENT`] when no client is kept under `id` and no account names it, or when the
/// client is gone and `client_id` is not the one its accounts were issued to (or one of them
/// does not record it); [`CLIENT_IN_USE`] when accounts use the client kept and `client_id` is
/// another.
fn supplied_again(
    credentials: &[CredentialRecord],
    id: &RecordId,
    client_id: &str,
) -> Result<Vec<RecordId>, Error> {
    let users: Vec<&GoogleSignInRecord> = users_of_client(credentials, id).collect();
    let same = users.iter().all(|user| user.client_id == client_id);
    match client_record_of(credentials, id) {
        None if users.is_empty() || !same => Err(Error::new(Category::NotFound, NO_SUCH_CLIENT)),
        Some(kept) if !users.is_empty() && kept.client_id != client_id => {
            Err(in_use(u64::try_from(users.len()).unwrap_or(u64::MAX)))
        }
        _ => Ok(users.iter().map(|user| user.id.clone()).collect()),
    }
}

impl Command for SetClient {
    type Params = SetClientParams;
    type Output = SetClientOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.google_client.set"),
        title: key!("Save an OAuth client"),
        summary: key!("Saves an OAuth client for Google sign-in, from its file or typed."),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn run<'a>(
        &'a self,
        params: SetClientParams,
        context: Context,
    ) -> BoxFuture<'a, Result<SetClientOutput, Error>> {
        Box::pin(async move {
            let mut params = params;
            google_ports(context.local().net())?;
            vault_only(&context)?;
            let client = client_from(&mut params)?;
            let replaced = params.client.as_deref().map(parse_id).transpose()?;
            let mut slot = context.hold(StoreNeed::Open).await?;
            let (store, keeper) = slot.keeper()?;
            let credentials = keeper.credentials(store).await?;
            let (id, accounts) = match replaced {
                Some(id) => {
                    let accounts = supplied_again(&credentials, &id, client.id().as_str())?;
                    (id, accounts)
                }
                None => (RecordId::new(&*context.local().random()?)?, Vec::new()),
            };
            let record = OAuthClientRecord {
                id,
                name: client.name().to_owned(),
                client_id: client.id().as_str().to_owned(),
                client_secret: Secret::new(secret_copy(client.secret().expose())),
            };
            drop(client);
            let view = client_view(&record, &credentials);
            // A client is a credential: nothing is released by this write. It is one write under
            // the ID the accounts name, so that no account is ever without its client.
            let _written = keeper
                .keep_credential(store, CredentialRecord::OAuthClient(record))
                .await?;
            drop(slot);
            // The accounts' renewals that the old secret failed start again with the new one
            // (CON-130, CON-133).
            for account in &accounts {
                reattach(&context, account).await?;
            }
            Ok(SetClientOutput { client: view })
        })
    }
}

// ----- connections.google_client.check ---------------------------------------------------------

/// `connections.google_client.check`: the parameters of `connections.google_client.set` without
/// `client`, and with `name` optional.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckClientParams {
    /// The name the user gives it; refused when blank, as saving refuses it.
    #[serde(default)]
    pub name: Option<String>,
    /// The text of the client file Google Cloud gave: an `installed` client (CON-129).
    #[serde(default)]
    pub file: Option<SecretText>,
    /// The client ID, typed; with `secret`, instead of `file`.
    #[serde(default)]
    pub client_id: Option<String>,
    /// The client secret, typed.
    #[serde(default)]
    pub secret: Option<SecretText>,
}

/// What `connections.google_client.check` read: what the screen shows before the client is
/// saved (CON-129, CON-133). Never the secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CheckClientOutput {
    /// The client ID in full.
    pub client_id: String,
    /// The start of the client ID up to the first `.`, as the chooser would show it.
    pub chooser_label: String,
}

/// `connections.google_client.check` (CON-129, SEC-061): reads a client file, or a typed ID and
/// secret, with every refusal `connections.google_client.set` gives, and answers the client ID.
/// It is a command of its own rather than a flag of `set` because it needs neither the store nor
/// the sign-in ports, and its answer is not a saved client: it saves nothing, keeps nothing in
/// memory once it answers, and sends nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct CheckClient;

impl Command for CheckClient {
    type Params = CheckClientParams;
    type Output = CheckClientOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.google_client.check"),
        title: key!("Check an OAuth client"),
        summary: key!("Reads an OAuth client file, or a typed client, without saving it."),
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
        params: CheckClientParams,
        _context: Context,
    ) -> BoxFuture<'a, Result<CheckClientOutput, Error>> {
        Box::pin(async move {
            let CheckClientParams {
                name,
                file,
                client_id,
                secret,
            } = params;
            let client = read_client(name, file, client_id, secret)?;
            let output = CheckClientOutput {
                client_id: client.id().as_str().to_owned(),
                chooser_label: client.id().chooser_label().to_owned(),
            };
            // The secret goes with the client, erased.
            drop(client);
            Ok(output)
        })
    }
}

// ----- connections.google_client.remove --------------------------------------------------------

/// `connections.google_client.remove`: `{"client": "<ID>"}`; the confirmation is the client's
/// name (SEC-124).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveClientParams {
    /// The client.
    pub client: String,
}

/// What `connections.google_client.remove` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RemoveClientOutput {
    /// The client removed.
    pub removed: String,
}

/// `connections.google_client.remove` (CON-133): refused while a signed-in account uses it.
#[derive(Clone, Copy, Debug, Default)]
pub struct RemoveClient;

/// The client `id` and the number of accounts that use it.
async fn client_and_users(context: &Context, id: &RecordId) -> Result<(String, u64), Error> {
    let credentials = kept_credentials(context).await?;
    let client = client_record_of(&credentials, id)
        .ok_or_else(|| Error::new(Category::NotFound, NO_SUCH_CLIENT))?;
    let users = users_of_client(&credentials, id).count();
    Ok((
        client.name.clone(),
        u64::try_from(users).unwrap_or(u64::MAX),
    ))
}

impl Command for RemoveClient {
    type Params = RemoveClientParams;
    type Output = RemoveClientOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.google_client.remove"),
        title: key!("Remove an OAuth client"),
        summary: key!("Removes an OAuth client that no signed-in account uses."),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::Required,
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn confirmation<'a>(
        &'a self,
        params: &'a RemoveClientParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            let id = parse_id(&params.client)?;
            let (name, users) = client_and_users(context, &id).await?;
            if users > 0 {
                return Err(in_use(users));
            }
            let copy = {
                let mut slot = context.hold(StoreNeed::Open).await?;
                slot.store()?.has_copy().await?
            };
            let mut facts = vec![(text!("credential_kind"), text!("oauth_client").into())];
            // The copy kept before a migration may hold the client too: it goes first (LOC-073).
            facts.extend(super::usage_history::copy_facts(copy));
            Ok(Some(Confirmation {
                text: ConfirmText::Typed {
                    kind: text!("client_name"),
                    text: name,
                },
                facts,
            }))
        })
    }

    fn run<'a>(
        &'a self,
        params: RemoveClientParams,
        context: Context,
    ) -> BoxFuture<'a, Result<RemoveClientOutput, Error>> {
        Box::pin(async move {
            let id = parse_id(&params.client)?;
            let (_, users) = client_and_users(&context, &id).await?;
            if users > 0 {
                return Err(in_use(users));
            }
            let mut slot = context.hold(StoreNeed::Open).await?;
            let (store, keeper) = slot.keeper()?;
            // The store checks again, with the store held, that no sign-in names it.
            keeper.remove_client(store, &id).await.map_err(|error| {
                if error.code() == firecraft_store::keeping::CLIENT_IN_USE {
                    in_use(1)
                } else {
                    error
                }
            })?;
            Ok(RemoveClientOutput {
                removed: id.as_str().to_owned(),
            })
        })
    }
}

// ----- connections.google_client.list ----------------------------------------------------------

/// `connections.google_client.list` takes no parameters: `{}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListClientsParams {}

/// What `connections.google_client.list` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ListClientsOutput {
    /// The saved clients, by name. Empty in a program that keeps credentials for the session.
    pub clients: Vec<ClientView>,
}

/// `connections.google_client.list` (CON-133): the saved clients, never their secrets.
#[derive(Clone, Copy, Debug, Default)]
pub struct ListClients;

impl Command for ListClients {
    type Params = ListClientsParams;
    type Output = ListClientsOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.google_client.list"),
        title: key!("List OAuth clients"),
        summary: key!("Lists the saved OAuth clients and the accounts that use each."),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::Open,
    };

    fn run<'a>(
        &'a self,
        _params: ListClientsParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ListClientsOutput, Error>> {
        Box::pin(async move {
            let credentials = kept_credentials(&context).await?;
            let mut clients: Vec<ClientView> = credentials
                .iter()
                .filter_map(|credential| match credential {
                    CredentialRecord::OAuthClient(client) => {
                        Some(client_view(client, &credentials))
                    }
                    _ => None,
                })
                .collect();
            clients.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
            Ok(ListClientsOutput { clients })
        })
    }
}

// ----- connections.google_account.list ---------------------------------------------------------

/// `connections.google_account.list` takes no parameters: `{}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListAccountsParams {}

/// What `connections.google_account.list` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ListAccountsOutput {
    /// The signed-in accounts, by address, whether or not a connection uses them (CON-132).
    pub accounts: Vec<AccountView>,
}

/// `connections.google_account.list` (CON-132, UX-363, CON-108): the signed-in accounts for
/// Home. It sends nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct ListAccounts;

impl Command for ListAccounts {
    type Params = ListAccountsParams;
    type Output = ListAccountsOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.google_account.list"),
        title: key!("List signed-in accounts"),
        summary: key!("Lists the signed-in Google accounts, with their services and state."),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::Open,
    };

    fn run<'a>(
        &'a self,
        _params: ListAccountsParams,
        context: Context,
    ) -> BoxFuture<'a, Result<ListAccountsOutput, Error>> {
        Box::pin(async move {
            let mut slot = open(&context).await?;
            let (store, keeper, book) = slot.connections()?;
            let credentials = keeper.credentials(store).await?;
            let net = context.local().net();
            let mut accounts: Vec<AccountView> = credentials
                .iter()
                .filter_map(|credential| match credential {
                    CredentialRecord::GoogleSignIn(sign_in) => Some(account_view(
                        sign_in,
                        &credentials,
                        book.users_of(&sign_in.id),
                        net,
                    )),
                    _ => None,
                })
                .collect();
            accounts.sort_by(|a, b| {
                let address = |view: &AccountView| {
                    view.address
                        .as_ref()
                        .map(|shown| shown.details.clone())
                        .unwrap_or_default()
                };
                (address(a), &a.id).cmp(&(address(b), &b.id))
            });
            Ok(ListAccountsOutput { accounts })
        })
    }
}

// ----- the sign-in -----------------------------------------------------------------------------

/// What a decision asks, as the interface shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DecisionKind {
    /// A new account: `keep` or `decline` (CON-132).
    KeepNewAccount,
    /// An account held, whose grant would lose services: `replace` or `keep_held` (CON-135).
    ReplaceOrKeep,
}

/// A decision that waits for the user (CON-132, CON-135), answered with
/// `connections.answer_sign_in`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct DecisionView {
    /// The decision's ID, for the answer.
    pub id: String,
    /// What it asks.
    pub asks: DecisionKind,
    /// The account that signed in, cleaned (SEC-128).
    pub address: Option<Shown>,
    /// The client it signed in with.
    pub client_name: String,
    /// Each service, with whether this sign-in granted it (CON-105).
    pub services: Vec<ServiceGrant>,
    /// For `replace_or_keep`: the services the account would lose.
    pub losing: Vec<ServiceName>,
    /// How long the decision waits, in milliseconds; then what the sign-in brought is dropped.
    pub expires_in_ms: u64,
    /// The same, in whole minutes, rounded up.
    pub expires_in_minutes: u64,
    /// The answers it takes.
    pub answers: Vec<Answer>,
}

/// How a sign-in ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum SignInOutput {
    /// The account was held with this client and the new grant covers the one held: it replaced
    /// the refresh token and the scopes, and its connections stay (CON-135).
    Replaced {
        /// The account now.
        account: AccountView,
        /// How many unexpected requests reached the listener (SEC-127).
        unexpected_requests: u32,
    },
    /// Nothing was saved: the user decides (CON-132, CON-135). Until then no request can use
    /// the account's token.
    DecisionNeeded {
        /// The decision.
        decision: DecisionView,
        /// How many unexpected requests reached the listener.
        unexpected_requests: u32,
    },
    /// One more scope was asked for and Google gave no new refresh token: the stored one is
    /// kept and the service is not granted (CON-105).
    NotGranted {
        /// The service asked for.
        service: Option<ServiceName>,
        /// How many unexpected requests reached the listener.
        unexpected_requests: u32,
    },
    /// Another account answered than the one held (CON-130, CON-101): nothing was saved.
    DifferentAccount {
        /// The address held.
        held: Option<Shown>,
        /// The address that signed in.
        signed_in: Option<Shown>,
        /// How many unexpected requests reached the listener.
        unexpected_requests: u32,
    },
    /// Google's page answered with an error code (CON-080), cleaned.
    GoogleError {
        /// The code.
        code: Shown,
        /// How many unexpected requests reached the listener.
        unexpected_requests: u32,
    },
}

/// That the sign-in waits for the browser, as the partial result of the command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Waiting {
    /// Always `true`: the browser was opened, and the sign-in waits for its answer.
    pub waiting_for_browser: bool,
}

/// What a sign-in needs, read from the store before it starts.
struct Plan {
    client: OAuthClient,
    client_id: RecordId,
    scopes: RequestedScopes,
    mode: SignInMode,
    held: Vec<HeldGrant>,
    service: Option<ServiceName>,
}

/// The grants FireCraft holds with the client `id` (CON-132, CON-135).
fn held_grants(credentials: &[CredentialRecord], id: &RecordId) -> Vec<HeldGrant> {
    users_of_client(credentials, id)
        .filter_map(|sign_in| {
            Some(HeldGrant {
                sub: Subject::new(&sign_in.sub)?,
                scopes: granted_of(sign_in),
            })
        })
        .collect()
}

/// The account held, as a sign-in again names it.
fn held_account(sign_in: &GoogleSignInRecord) -> Result<HeldAccount, Error> {
    let sub = Subject::new(&sign_in.sub)
        .ok_or_else(|| Error::new(Category::NotFound, NO_SUCH_ACCOUNT))?;
    Ok(HeldAccount {
        sub,
        address: (!sign_in.email.is_empty()).then(|| OutsideText::clean(&sign_in.email)),
    })
}

/// The client to sign in with: the one named, or the only one saved.
fn chosen_client<'a>(
    credentials: &'a [CredentialRecord],
    named: Option<&str>,
) -> Result<&'a OAuthClientRecord, Error> {
    let not_found = || Error::new(Category::NotFound, NO_SUCH_CLIENT);
    if let Some(named) = named {
        let id = parse_id(named)?;
        return client_record_of(credentials, &id).ok_or_else(not_found);
    }
    let mut clients = credentials
        .iter()
        .filter_map(|credential| match credential {
            CredentialRecord::OAuthClient(client) => Some(client),
            _ => None,
        });
    match (clients.next(), clients.next()) {
        (Some(only), None) => Ok(only),
        (None, _) => Err(not_found()),
        (Some(_), Some(_)) => Err(not_found().with_fact(text!("client_needed"), true)),
    }
}

/// Reads the client and the account of a sign-in again or a grant of one more scope.
fn plan_for_account<'a>(
    credentials: &'a [CredentialRecord],
    account: &RecordId,
) -> Result<(&'a GoogleSignInRecord, OAuthClient), Error> {
    let sign_in = sign_in_of(credentials, account)
        .ok_or_else(|| Error::new(Category::NotFound, NO_SUCH_ACCOUNT))?;
    let client = client_record_of(credentials, &sign_in.client)
        .ok_or_else(|| Error::new(Category::Auth, CLIENT_MISSING))?;
    Ok((sign_in, client_of(client)?))
}

/// Runs the sign-in of `plan` and turns its end into the command's answer. The store is not
/// held while it waits.
async fn run_sign_in(context: &Context, plan: Plan) -> Result<SignInOutput, Error> {
    let net = context.local().net();
    let (network, google) = google_ports(net)?;
    let random = context.local().random()?;
    let clock = std::sync::Arc::clone(&context.ports().clock);
    // A new sign-in ends the one that waited, and the decision that waited (CON-080).
    let ticket = net.google.gate.begin();
    net.google.end_decision();
    context
        .partial_result(&Waiting {
            waiting_for_browser: true,
        })
        .await?;
    let Plan {
        client,
        client_id,
        scopes,
        mode,
        held,
        service,
    } = plan;
    let ended = sign_in(
        SignInPorts {
            listener: &*google.listener,
            opener: &*google.opener,
            http: &*network.http,
            clock: &*clock,
            random: &*random,
        },
        SignInRequest {
            client: &client,
            scopes,
            mode,
            held: &held,
        },
        ticket,
    )
    .await;
    let signed = match ended {
        Ok(signed) => signed,
        Err(failure) => {
            let unexpected_requests = failure.unexpected_requests;
            return match failure.kind {
                SignInFailureKind::Exchange(ExchangeFailure::DifferentAccount {
                    held,
                    signed_in,
                }) => Ok(SignInOutput::DifferentAccount {
                    held: held.map(Shown::from),
                    signed_in: signed_in.map(Shown::from),
                    unexpected_requests,
                }),
                SignInFailureKind::GoogleError(code) => Ok(SignInOutput::GoogleError {
                    code: code.into(),
                    unexpected_requests,
                }),
                _ => Err(failure.to_error()),
            };
        }
    };
    let SignedIn {
        account,
        refresh,
        access,
        granted,
        standing,
        unexpected_requests,
    } = signed;
    let RefreshOutcome::New(refresh) = refresh else {
        // The stored refresh token stays; the token of this exchange is dropped with `access`.
        drop(access);
        return Ok(SignInOutput::NotGranted {
            service,
            unexpected_requests,
        });
    };
    let held_id = {
        let credentials = kept_credentials(context).await?;
        users_of_client(&credentials, &client_id)
            .find(|sign_in| sign_in.sub == account.sub().stored_form())
            .map(|sign_in| sign_in.id.clone())
    };
    let asks = match (standing, held_id) {
        (AccountStanding::Held(HeldGrantDecision::Replace), Some(held)) => {
            let record = sign_in_record(
                held.clone(),
                (client_id, client.id().as_str().to_owned()),
                &account,
                &granted,
                &refresh,
            );
            drop(refresh);
            keep_and_release(context, record, access).await?;
            reattach(context, &held).await?;
            return Ok(SignInOutput::Replaced {
                account: view_of_account(context, &held).await?,
                unexpected_requests,
            });
        }
        (AccountStanding::Held(HeldGrantDecision::WouldNarrow { losing }), Some(held)) => {
            Asks::ReplaceOrKeep {
                credential: held,
                losing,
            }
        }
        // A held account whose credential went meanwhile is a new one.
        _ => Asks::KeepNew,
    };
    let client_name = client.name().to_owned();
    let oauth_client_id = client.id().as_str().to_owned();
    drop(client);
    let id = RecordId::new(&*random)?;
    let pending = Pending {
        id: id.clone(),
        asks: asks.clone(),
        client: client_id,
        client_name: client_name.clone(),
        client_id: oauth_client_id,
        account,
        granted,
        refresh,
        access,
        until: clock.monotonic().saturating_add(DECISION_LIFETIME),
    };
    let decision = decision_view(&pending);
    net.hold_google(pending);
    Ok(SignInOutput::DecisionNeeded {
        decision,
        unexpected_requests,
    })
}

fn decision_view(pending: &Pending) -> DecisionView {
    let (asks, losing, answers) = match &pending.asks {
        Asks::KeepNew => (
            DecisionKind::KeepNewAccount,
            Vec::new(),
            vec![Answer::Keep, Answer::Decline],
        ),
        Asks::ReplaceOrKeep { losing, .. } => (
            DecisionKind::ReplaceOrKeep,
            losing.iter().copied().map(ServiceName::from).collect(),
            vec![Answer::Replace, Answer::KeepHeld],
        ),
    };
    DecisionView {
        id: pending.id.as_str().to_owned(),
        asks,
        address: pending.account.address().cloned().map(Shown::from),
        client_name: pending.client_name.clone(),
        services: services_of(&pending.granted),
        losing,
        expires_in_ms: u64::try_from(DECISION_LIFETIME.as_millis()).unwrap_or(u64::MAX),
        expires_in_minutes: whole_minutes(DECISION_LIFETIME),
        answers,
    }
}

/// The credential of a sign-in, to keep under `id`.
fn sign_in_record(
    id: RecordId,
    (client, client_id): (RecordId, String),
    account: &firecraft_auth::google::AccountIdentity,
    granted: &GrantedScopes,
    refresh: &firecraft_auth::google::RefreshToken,
) -> CredentialRecord {
    CredentialRecord::GoogleSignIn(GoogleSignInRecord {
        id,
        client,
        client_id,
        sub: account.sub().stored_form().to_owned(),
        email: account
            .address()
            .map(|address| address.details().to_owned())
            .unwrap_or_default(),
        scopes: granted.scopes().map(str::to_owned).collect(),
        refresh_token: Secret::new(secret_copy(refresh.expose())),
    })
}

/// Keeps `record` in the vault, and only with the proof of that write releases the access token
/// of the sign-in (CON-132, CON-135). The token is not used further: the account's requests
/// renew their own.
async fn keep_and_release(
    context: &Context,
    record: CredentialRecord,
    access: firecraft_auth::google::PendingToken,
) -> Result<(), Error> {
    let mut slot = context.hold(StoreNeed::Open).await?;
    if let CredentialRecord::GoogleSignIn(sign_in) = &record {
        context.local().net().google.may_use(Some(&sign_in.id))?;
    }
    let (store, keeper) = slot.keeper()?;
    let written = keeper.keep_credential(store, record).await?;
    drop(slot);
    drop(access.stored(written));
    Ok(())
}

/// Gives the account `credential` and its connections new sources, so that the state of the
/// grant they replaced ends (CON-130, CON-135).
async fn reattach(context: &Context, credential: &RecordId) -> Result<(), Error> {
    let net = context.local().net();
    let mut slot = open(context).await?;
    let (store, keeper, book) = slot.connections()?;
    let record = keeper.credential(store, credential).await?;
    let users = book.users_of(credential);
    for user in &users {
        if let Some(held) = book.entries.get_mut(user) {
            held.holding = net.attach(&held.record, record.as_ref());
        }
    }
    drop(slot);
    net.renew_account(credential);
    announce_account(context, credential);
    if !users.is_empty() {
        context.local().changed(|changes| {
            changes
                .connections
                .changed
                .extend(users.iter().map(|id| id.as_str().to_owned()));
        });
    }
    Ok(())
}

// ----- connections.add_google ------------------------------------------------------------------

/// `connections.add_google`: sign a Google account in with a saved client (CON-080), or the
/// account named in again (CON-130).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddGoogleParams {
    /// The client; the only one saved when not given.
    #[serde(default)]
    pub client: Option<String>,
    /// The services to ask for besides the listing of projects, which is always asked for
    /// (CON-105).
    #[serde(default)]
    pub services: Vec<ServiceName>,
    /// A signed-in account to sign in again, with its own client, asking for the scopes it
    /// holds and `services` (CON-130).
    #[serde(default)]
    pub account: Option<String>,
}

/// `connections.add_google` (CON-080, CON-105, CON-130 to CON-132, CON-135, SEC-011, SEC-012,
/// SEC-127, SEC-128). One sign-in waits at a time: a new one, or cancelling, ends the wait and
/// closes the listener.
#[derive(Clone, Copy, Debug, Default)]
pub struct AddGoogle;

impl Command for AddGoogle {
    type Params = AddGoogleParams;
    type Output = SignInOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.add_google"),
        title: key!("Sign in with Google"),
        summary: key!("Signs a Google account in through the browser, with a saved OAuth client."),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn run<'a>(
        &'a self,
        params: AddGoogleParams,
        context: Context,
    ) -> BoxFuture<'a, Result<SignInOutput, Error>> {
        Box::pin(async move {
            google_ports(context.local().net())?;
            vault_only(&context)?;
            let asked: Vec<SignInService> = params
                .services
                .iter()
                .copied()
                .map(SignInService::from)
                .collect();
            let account = params.account.as_deref().map(parse_id).transpose()?;
            let credentials = kept_credentials(&context).await?;
            let plan = match account {
                Some(account) => {
                    // Not after a browser was opened for it.
                    context.local().net().google.may_use(Some(&account))?;
                    let (sign_in, client) = plan_for_account(&credentials, &account)?;
                    let mut selection = ServiceSelection::of_credential(&granted_of(sign_in));
                    for service in &asked {
                        selection.select(*service);
                    }
                    Plan {
                        client,
                        client_id: sign_in.client.clone(),
                        scopes: selection.requested(),
                        mode: SignInMode::Again {
                            held: held_account(sign_in)?,
                        },
                        held: held_grants(&credentials, &sign_in.client),
                        service: None,
                    }
                }
                None => {
                    let record = chosen_client(&credentials, params.client.as_deref())?;
                    Plan {
                        client: client_of(record)?,
                        client_id: record.id.clone(),
                        scopes: ServiceSelection::of(&asked).requested(),
                        mode: SignInMode::First,
                        held: held_grants(&credentials, &record.id),
                        service: None,
                    }
                }
            };
            drop(credentials);
            run_sign_in(&context, plan).await
        })
    }
}

// ----- connections.grant_scopes ----------------------------------------------------------------

/// `connections.grant_scopes`: `{"account": "<ID>", "service": "firestore"}`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GrantScopesParams {
    /// The signed-in account.
    pub account: String,
    /// The service to grant.
    pub service: ServiceName,
}

/// `connections.grant_scopes` (CON-105, CON-135): asks the same account, with its own client,
/// for every scope it holds and the service's.
#[derive(Clone, Copy, Debug, Default)]
pub struct GrantScopes;

impl Command for GrantScopes {
    type Params = GrantScopesParams;
    type Output = SignInOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.grant_scopes"),
        title: key!("Grant access to a service"),
        summary: key!("Asks a signed-in Google account for the access one more service needs."),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn run<'a>(
        &'a self,
        params: GrantScopesParams,
        context: Context,
    ) -> BoxFuture<'a, Result<SignInOutput, Error>> {
        Box::pin(async move {
            google_ports(context.local().net())?;
            vault_only(&context)?;
            let account = parse_id(&params.account)?;
            context.local().net().google.may_use(Some(&account))?;
            let credentials = kept_credentials(&context).await?;
            let (sign_in, client) = plan_for_account(&credentials, &account)?;
            let granted = granted_of(sign_in);
            let plan = Plan {
                client,
                client_id: sign_in.client.clone(),
                scopes: granted.grant_one_more(params.service.into()),
                mode: SignInMode::GrantMore {
                    held: held_account(sign_in)?,
                    granted,
                },
                held: held_grants(&credentials, &sign_in.client),
                service: Some(params.service),
            };
            drop(credentials);
            run_sign_in(&context, plan).await
        })
    }
}

// ----- connections.answer_sign_in --------------------------------------------------------------

/// An answer to a decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// Keep the new account (CON-132).
    Keep,
    /// Do not keep it: its refresh token is deleted without revoking (KC-388).
    Decline,
    /// Replace the grant held with the narrower one (CON-135).
    Replace,
    /// Keep the grant held: the new refresh token is deleted without revoking.
    KeepHeld,
}

/// `connections.answer_sign_in`: `{"decision": "<ID>", "answer": "keep"}`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnswerParams {
    /// The decision.
    pub decision: String,
    /// The answer.
    pub answer: Answer,
}

/// What the answer did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum AnswerOutput {
    /// The account was kept; its projects can now be listed (CON-132).
    Kept {
        /// The account.
        account: AccountView,
    },
    /// The new grant replaced the one held (CON-135).
    Replaced {
        /// The account.
        account: AccountView,
    },
    /// The grant held stays; the new refresh token was deleted without revoking.
    KeptHeld {
        /// The account.
        account: AccountView,
    },
    /// Nothing was kept, and nothing revoked (KC-388): the access stays listed in the Google
    /// Account until the user removes it on this page (KC-387).
    Declined {
        /// The Google Account page.
        manual_page: &'static str,
    },
}

/// `connections.answer_sign_in` (CON-132, CON-135): the answer to the decision a sign-in left.
#[derive(Clone, Copy, Debug, Default)]
pub struct AnswerSignIn;

impl Command for AnswerSignIn {
    type Params = AnswerParams;
    type Output = AnswerOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.answer_sign_in"),
        title: key!("Answer a sign-in"),
        summary: key!("Keeps or declines the Google account a sign-in brought."),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn run<'a>(
        &'a self,
        params: AnswerParams,
        context: Context,
    ) -> BoxFuture<'a, Result<AnswerOutput, Error>> {
        Box::pin(async move {
            let id = parse_id(&params.decision)?;
            let net = context.local().net();
            // A store to be opened anew is opened first: a decision that another tab made void goes
            // with it (ARC-045).
            drop(context.hold(StoreNeed::Open).await?);
            let now = context.ports().clock.monotonic();
            let pending = net.google.take(&id, now)?;
            match (&pending.asks, params.answer) {
                (Asks::KeepNew, Answer::Keep) => {
                    let credential = RecordId::new(&*context.local().random()?)?;
                    let Pending {
                        client,
                        client_id,
                        account,
                        granted,
                        refresh,
                        access,
                        ..
                    } = pending;
                    let record = sign_in_record(
                        credential.clone(),
                        (client, client_id),
                        &account,
                        &granted,
                        &refresh,
                    );
                    drop(refresh);
                    keep_and_release(&context, record, access).await?;
                    net.attach_account(&credential);
                    announce_account(&context, &credential);
                    Ok(AnswerOutput::Kept {
                        account: view_of_account(&context, &credential).await?,
                    })
                }
                (Asks::ReplaceOrKeep { credential, .. }, Answer::Replace) => {
                    let credential = credential.clone();
                    let Pending {
                        client,
                        client_id,
                        account,
                        granted,
                        refresh,
                        access,
                        ..
                    } = pending;
                    let record = sign_in_record(
                        credential.clone(),
                        (client, client_id),
                        &account,
                        &granted,
                        &refresh,
                    );
                    drop(refresh);
                    keep_and_release(&context, record, access).await?;
                    reattach(&context, &credential).await?;
                    Ok(AnswerOutput::Replaced {
                        account: view_of_account(&context, &credential).await?,
                    })
                }
                (Asks::ReplaceOrKeep { credential, .. }, Answer::KeepHeld) => {
                    let credential = credential.clone();
                    // Dropped without revoking: revoking would end the grant held too (KC-388).
                    drop(pending);
                    Ok(AnswerOutput::KeptHeld {
                        account: view_of_account(&context, &credential).await?,
                    })
                }
                (Asks::KeepNew, Answer::Decline) => {
                    // Dropped without revoking (CON-132, KC-388).
                    drop(pending);
                    Ok(AnswerOutput::Declined {
                        manual_page: MANUAL_REVOCATION_PAGE,
                    })
                }
                _ => {
                    net.google.put_back(pending);
                    Err(Error::new(Category::InvalidInput, ANSWER_INVALID))
                }
            }
        })
    }
}

/// The confirmation words of signing out an account that no connection uses (SEC-124): its
/// address, or its credential's ID when Google named none.
///
/// The address is the one every listing shows: cleaned (SEC-128), in full, as the `details` of
/// [`AccountView::address`]. It is compared exactly, so that a control or bidirectional
/// character Google's answer held is confirmed only by the visible mark that replaced it, and a
/// text that only looks like the address (the raw one with its hidden characters, or one without
/// the mark) confirms nothing.
pub(crate) fn account_confirmation(sign_in: &GoogleSignInRecord) -> ConfirmText {
    match address_of(sign_in) {
        None => ConfirmText::Typed {
            kind: text!("account_id"),
            text: sign_in.id.as_str().to_owned(),
        },
        Some(address) => ConfirmText::Typed {
            kind: text!("account_address"),
            text: address.details,
        },
    }
}
