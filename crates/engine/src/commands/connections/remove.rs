//! `connections.remove` and `connections.remove_credential` (CON-054, CON-106, CON-109,
//! CON-132, SEC-007, SEC-124). Both require the connection's name as confirmation, and say in their
//! confirmation's facts what is destroyed and what stays. The driver drops the tokens of every
//! connection removed before the command returns (CON-054). What was saved for each connection
//! goes in the same batch (CON-136, [`crate::connections::removal`]).

use firecraft_auth::google::{
    CredentialDrop, RefreshToken, RevocationDecision, RevocationOutcome, revocation_decision,
    revoke,
};
use firecraft_i18n::key;
use firecraft_model::{Category, Confirm, Effect, Error, FactValue, RunsAs, Scope, StaticText};
use firecraft_model::{Undo, text};
use firecraft_ports::BoxFuture;
use firecraft_store::keeping::{Copies, GivenUp, Removal, SignedOut};
use firecraft_store::records::{ConnectionRecord, CredentialRecord, Method, RecordId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{meant, open};
use crate::command::{Command, ConfirmText, Confirmation, Context};
use crate::commands::google::account_confirmation;
use crate::commands::usage_history::copy_facts;
use crate::connections::google::{
    MANUAL_PAGE, MANUAL_REVOCATION_PAGE, NO_SUCH_ACCOUNT, SigningOut, attention_of, secret_copy,
    sign_in_of,
};
use crate::connections::removal;
use crate::connections::view::{SETTING_INVALID, WRONG_KIND, parse_id};
use crate::connections::{Book, Holding};
use crate::given::{Going, StatedChange};
use crate::local::Slot;
use crate::spec::{CommandMeta, StoreNeed};

/// The name of a credential's kind, as a fact.
const fn kind_of(credential: Option<&CredentialRecord>, method: Method) -> StaticText {
    match (credential, method) {
        (Some(CredentialRecord::ServiceAccountKey(_)), _) => text!("service_account_key"),
        (Some(CredentialRecord::GoogleSignIn(_)), _) => text!("google_sign_in"),
        (Some(CredentialRecord::OAuthClient(_)), _) => text!("oauth_client"),
        (Some(CredentialRecord::GcloudLocation(_)), _) => text!("gcloud"),
        (Some(CredentialRecord::ManualProxy(_)), _) => text!("manual_proxy"),
        (None, Method::PastedToken) => text!("pasted_token"),
        (None, Method::Gcloud) => text!("gcloud"),
        (None, Method::Emulator) => text!("emulator"),
        (None, _) => text!("none"),
    }
}

/// What becomes of the service account key a connection used when it no longer uses it: the
/// connection is removed (CON-054), or its credential is replaced (CON-101, SEC-076).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct OldKey {
    /// The key is saved on this device for the connection. On the web it can be held for the
    /// session only.
    pub on_device: bool,
    /// It is deleted, as no other connection uses it. The same key can still be saved once more:
    /// see `other_copies`.
    pub destroyed: bool,
    /// How many other connections share it, so that it is kept for them.
    pub other_connections: u64,
    /// How many other connections have the same key saved on this device by themselves, because its
    /// file was given more than once. Those stay whatever becomes of this one.
    pub other_copies: u64,
    /// How many other connections have a key of the same service account saved on this device of
    /// which it cannot be told whether it is this one: a key file named no key.
    pub perhaps_copies: u64,
    /// It is kept only because a saved connection that cannot be read may use it (LOC-015).
    pub kept_for_unreadable: bool,
}

impl OldKey {
    /// The key is on this device afterwards, for how many connections that can be read.
    #[must_use]
    pub const fn stays_for(&self) -> u64 {
        let shared = if self.on_device {
            self.other_connections
        } else {
            0
        };
        shared.saturating_add(self.other_copies)
    }

    /// What `connections.remove` says of the key in the refusal that asks for its confirmation;
    /// `None` when the connection uses none.
    #[must_use]
    pub fn asked(error: &Error) -> Option<Self> {
        if error.fact("credential_kind") != Some(text!("service_account_key").into()) {
            return None;
        }
        let flag = |name: &str| matches!(error.fact(name), Some(FactValue::Flag(true)));
        let count = |name: &str| match error.fact(name) {
            Some(FactValue::Unsigned(count)) => count,
            _ => 0,
        };
        Some(Self {
            on_device: flag("on_device"),
            destroyed: flag("credential_destroyed"),
            other_connections: count("other_connections"),
            other_copies: count("other_copies"),
            perhaps_copies: count("perhaps_copies"),
            kept_for_unreadable: flag("kept_for_unreadable"),
        })
    }

    fn of(key: GivenUp) -> Self {
        Self {
            on_device: key.on_device,
            destroyed: key.destroyed,
            other_connections: count(key.others),
            other_copies: count(key.copies.same),
            perhaps_copies: count(key.copies.perhaps),
            kept_for_unreadable: key.kept_for_unreadable,
        }
    }
}

fn count(items: usize) -> u64 {
    u64::try_from(items).unwrap_or(u64::MAX)
}

/// What becomes of the key of the connection `id` when it no longer uses it; `None` when it has
/// none.
pub(super) async fn old_key(slot: &mut Slot, id: &RecordId) -> Result<Option<OldKey>, Error> {
    let (store, keeper, _) = slot.connections()?;
    Ok(keeper.given_up(store, id).await?.map(OldKey::of))
}

/// What removing `connections` takes from what was saved for them, as facts: how many changes
/// lose their undo, and that the copy kept before a migration goes too (CON-136, LOC-073).
async fn saved_facts(
    slot: &mut Slot,
    connections: &[RecordId],
) -> Result<Vec<(StaticText, FactValue)>, Error> {
    let store = slot.store()?;
    let mut facts = vec![(
        text!("undo_lost"),
        removal::undo_lost(store, connections).await?.into(),
    )];
    facts.extend(copy_facts(store.has_copy().await?));
    Ok(facts)
}

/// Refuses a removal of `connections` below the root of the origin while the store holds records
/// the app does not save there (SEC-079), and anywhere while this version does not use all that can
/// hold something of them (CON-136). It is asked before the user is, and before Google is. Where no
/// connection goes, nothing is refused.
async fn removal_allowed(
    context: &Context,
    slot: &mut Slot,
    connections: &[RecordId],
) -> Result<(), Error> {
    if connections.is_empty() {
        return Ok(());
    }
    let kv = slot.kv()?;
    let place = context.local().runner.retention.place();
    let store = slot.store()?;
    removal::allowed(place, store, &*kv).await?;
    removal::searchable(store)
}

/// Forgets what the engine held for connections that are removed: their tokens at once
/// (CON-054), so that writes to them are refused as unknown, and what was not written yet of
/// their usage, views and runs of queries (CON-136).
fn forget(context: &Context, book: &mut Book, removed: &[RecordId]) {
    for id in removed {
        context.local().net().detach(id);
        book.entries.remove(id);
        context.local().background.forget_usage(id);
        context.local().views.forget(id);
        context.local().queries.forget(id);
    }
}

/// What removing `id` alone destroys and keeps, as facts (CON-054, CON-132, SEC-007).
async fn removal_facts(
    context: &Context,
    slot: &mut Slot,
    id: &RecordId,
) -> Result<(String, Vec<(StaticText, FactValue)>), Error> {
    let held = meant(context, slot, id)?;
    let key = old_key(slot, id).await?;
    let (store, keeper, book) = slot.connections()?;
    let credential = match &held.record.credential {
        Some(credential) => keeper.credential(store, credential).await?,
        None => None,
    };
    let others = held.record.credential.as_ref().map_or(0, |credential| {
        book.users_of(credential).len().saturating_sub(1)
    });
    let goes = || {
        let last = CredentialRecord::goes_with_its_last_connection;
        others == 0 && credential.as_ref().is_some_and(last)
    };
    let destroyed = key.map_or_else(goes, |key| key.destroyed);
    let facts = vec![
        (
            text!("credential_kind"),
            kind_of(credential.as_ref(), held.record.method).into(),
        ),
        (text!("credential_destroyed"), destroyed.into()),
        (text!("other_connections"), count(others).into()),
        (
            text!("other_copies"),
            key.map_or(0, |key| key.other_copies).into(),
        ),
        (
            text!("perhaps_copies"),
            key.map_or(0, |key| key.perhaps_copies).into(),
        ),
        (
            text!("on_device"),
            key.is_some_and(|key| key.on_device).into(),
        ),
        (
            text!("kept_for_unreadable"),
            key.is_some_and(|key| key.kept_for_unreadable).into(),
        ),
        (
            text!("google_sign_in_stays"),
            matches!(credential, Some(CredentialRecord::GoogleSignIn(_))).into(),
        ),
        (
            text!("token_discarded"),
            (held.record.method == Method::PastedToken).into(),
        ),
    ];
    Ok((held.record.name, facts))
}

// ----- connections.remove ----------------------------------------------------------------------

/// `connections.remove`: `{"connection": "<ID>"}`; the confirmation is its name (SEC-124), and
/// `"deleteActivity": true` deletes its activity entries too (CON-136).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveConnectionParams {
    /// The connection.
    pub connection: String,
    /// Deletes its activity log entries too; without it they are kept until their retention.
    #[serde(default, rename = "deleteActivity")]
    pub delete_activity: bool,
}

/// The parameters of [`Remove`], which keeps the activity entries.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveParams {
    /// The connection.
    pub connection: String,
}

impl From<RemoveParams> for RemoveConnectionParams {
    fn from(params: RemoveParams) -> Self {
        Self {
            connection: params.connection,
            delete_activity: false,
        }
    }
}

/// What `connections.remove` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RemoveOutput {
    /// The connection removed.
    pub removed: String,
    /// Its credential was deleted with it: it was the last connection to use a service account
    /// key (SEC-007). A Google sign-in stays until it is signed out (CON-132).
    pub credential_destroyed: bool,
    /// Its credential would have been deleted with it, but is kept: some saved connections
    /// cannot be read, and one of them may use it (LOC-015).
    pub kept_for_unreadable: bool,
    /// What became of the service account key it used, if it used one.
    pub key: Option<OldKey>,
}

/// `connections.remove` (CON-054, SEC-007, CON-132, CON-136, SEC-124).
#[derive(Clone, Copy, Debug, Default)]
pub struct RemoveConnection;

impl Command for RemoveConnection {
    type Params = RemoveConnectionParams;
    type Output = RemoveOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.remove"),
        title: key!("Remove a connection"),
        summary: key!(
            "Removes a connection, and the service account key that no other connection uses."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::Connection,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::Required,
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn connection(params: &RemoveConnectionParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn confirmation<'a>(
        &'a self,
        params: &'a RemoveConnectionParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            let id = parse_id(&params.connection)?;
            let mut slot = open(context).await?;
            let (name, mut facts) = removal_facts(context, &mut slot, &id).await?;
            removal_allowed(context, &mut slot, std::slice::from_ref(&id)).await?;
            facts.extend(saved_facts(&mut slot, std::slice::from_ref(&id)).await?);
            facts.push((text!("deletes_activity"), params.delete_activity.into()));
            Ok(Some(Confirmation {
                text: ConfirmText::ConnectionName(name),
                facts,
            }))
        })
    }

    fn run<'a>(
        &'a self,
        params: RemoveConnectionParams,
        context: Context,
    ) -> BoxFuture<'a, Result<RemoveOutput, Error>> {
        Box::pin(async move {
            let id = parse_id(&params.connection)?;
            let mut slot = open(&context).await?;
            meant(&context, &mut slot, &id)?;
            removal_allowed(&context, &mut slot, std::slice::from_ref(&id)).await?;
            let key = old_key(&mut slot, &id).await?;
            // What becomes of the key can have changed since it was said (SEC-076).
            context.still_confirmed(Vec::new(), &[StatedChange::key_given_up(key.as_ref())])?;
            let (store, keeper, book) = slot.connections()?;
            let also = removal::saved_for(store, std::slice::from_ref(&id), params.delete_activity)
                .await?;
            let removal = keeper.remove_with(store, &id, also).await?;
            forget(&context, book, std::slice::from_ref(&id));
            // An emulator host no saved connection names is no longer reachable (CON-035).
            crate::connections::emulators::sync_hosts(context.local().net(), Some(book));
            drop(slot);
            context.local().changed(|changes| {
                changes.connections.went.insert(id.as_str().to_owned());
            });
            Ok(RemoveOutput {
                removed: id.as_str().to_owned(),
                credential_destroyed: removal == Removal::WithCredential,
                kept_for_unreadable: removal == Removal::KeptForUnreadable,
                key,
            })
        })
    }
}

/// The short form of [`RemoveConnection`] for a typed call that keeps the activity entries.
#[derive(Clone, Copy, Debug, Default)]
pub struct Remove;

impl Command for Remove {
    type Params = RemoveParams;
    type Output = RemoveOutput;

    const META: CommandMeta = RemoveConnection::META;

    fn connection(params: &RemoveParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn confirmation<'a>(
        &'a self,
        params: &'a RemoveParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            let params = params.clone().into();
            RemoveConnection.confirmation(&params, context).await
        })
    }

    fn run<'a>(
        &'a self,
        params: RemoveParams,
        context: Context,
    ) -> BoxFuture<'a, Result<RemoveOutput, Error>> {
        Box::pin(async move { RemoveConnection.run(params.into(), context).await })
    }
}

// ----- connections.remove_credential -----------------------------------------------------------

/// `connections.remove_credential`: a connection that uses the credential, or a signed-in Google
/// account by its credential's ID; exactly one. The confirmation is the connection's name, or for
/// an account named alone its address (SEC-124).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveCredentialParams {
    /// A connection that uses the credential.
    #[serde(default)]
    pub connection: Option<String>,
    /// A signed-in Google account: **Sign out** where no connection uses it (CON-106, CON-132).
    #[serde(default)]
    pub account: Option<String>,
}

/// What became of the revocation of a Google sign-in (CON-106).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Revocation {
    /// Google answered 200.
    Confirmed,
    /// Google refused, or did not answer within ten seconds, or could not be reached: the
    /// access is removed by hand on `manual_page` (KC-387, KC-389).
    NotConfirmed,
    /// Google had already ended the grant: nothing was sent (CON-106).
    AlreadyEndedByGoogle,
}

impl Revocation {
    /// The fact of an error that says what became of the revocation before the sign-out failed.
    const FACT: StaticText = text!("revocation");
    /// The fact of such an error that holds [`MANUAL_REVOCATION_PAGE`].
    const PAGE: StaticText = text!("manual_page");

    const fn text(self) -> StaticText {
        match self {
            Self::Confirmed => text!("confirmed"),
            Self::NotConfirmed => text!("not_confirmed"),
            Self::AlreadyEndedByGoogle => text!("already_ended_by_google"),
        }
    }

    /// `error`, which ended a sign-out after its revocation, with what became of that (CON-106).
    fn told_with(self, error: Error) -> Error {
        let error = error.with_fact(Self::FACT, self.text());
        if self == Self::NotConfirmed {
            error.with_fact(Self::PAGE, MANUAL_PAGE)
        } else {
            error
        }
    }

    /// What became of the revocation when a sign-out failed with `error` after it; `None` when it
    /// failed before Google was asked.
    #[must_use]
    pub fn before(error: &Error) -> Option<Self> {
        let told = error.fact(Self::FACT.as_str())?;
        [
            Self::Confirmed,
            Self::NotConfirmed,
            Self::AlreadyEndedByGoogle,
        ]
        .into_iter()
        .find(|one| told == one.text().into())
    }
}

/// What `connections.remove_credential` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RemoveCredentialOutput {
    /// Every connection removed with the credential.
    pub removed: Vec<String>,
    /// For a Google sign-in: what became of its revocation.
    pub revocation: Option<Revocation>,
    /// The Google Account page where the user removes the access by hand, when the revocation
    /// was not confirmed (KC-387).
    pub manual_page: Option<&'static str>,
    /// How many other connections still have the same service account key saved on this device; for
    /// a Google sign-in, how many other sign-ins of the account are kept.
    pub others: u64,
    /// How many other connections have a key of the same service account of which it cannot be told
    /// whether it is the same one.
    pub perhaps: u64,
    /// The connections of a signed-out account that stay: what was confirmed to go did not name them,
    /// or named them where they led before or with the tag or the name they had before.
    pub left: Vec<String>,
    /// The same connections in the same order, each with its name, why it stays, and whether it needs
    /// a sign-in (CON-106).
    pub stayed: Vec<Stayed>,
}

/// Why a connection stayed when its account was signed out: it is not as the confirmation named it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StayReason {
    /// The confirmation did not name it: it came to use the account afterwards.
    NotNamed,
    /// It leads to another project or place.
    AnotherPlace,
    /// It has another environment tag (SEC-051).
    AnotherTag,
    /// It has another name.
    AnotherName,
    /// It no longer uses the account.
    NotItsUser,
}

/// A connection that stayed when its account was signed out.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Stayed {
    /// Its ID.
    pub connection: String,
    /// Its name now.
    pub name: String,
    /// Why it stayed.
    pub reason: StayReason,
    /// Whether it has no credential any more and needs a sign-in (LOC-041).
    pub needs_sign_in: bool,
}

impl Stayed {
    /// The connection `id`, of which `asked` was said when the sign-out of `account` was confirmed and
    /// `now` is what is saved, before the account's credential goes.
    fn of(
        id: &RecordId,
        asked: Option<&Going>,
        now: Option<&ConnectionRecord>,
        account: &RecordId,
    ) -> Self {
        let uses_it = now.is_none_or(|now| now.credential.as_ref() == Some(account));
        let is = now.map(Going::of_record);
        let reason = match (asked, &is) {
            (None, _) => StayReason::NotNamed,
            (Some(asked), Some(is)) if asked.leads != is.leads => StayReason::AnotherPlace,
            (Some(asked), Some(is)) if asked.environment != is.environment => {
                StayReason::AnotherTag
            }
            (Some(asked), Some(is)) if asked.name != is.name => StayReason::AnotherName,
            (Some(_), _) => StayReason::NotItsUser,
        };
        let without =
            now.is_some_and(|now| now.method == Method::GoogleSignIn && now.credential.is_none());
        let name = is.as_ref().or(asked).map(|one| one.name.clone());
        Self {
            connection: id.as_str().to_owned(),
            name: name.unwrap_or_else(|| id.as_str().to_owned()),
            reason,
            needs_sign_in: uses_it || without,
        }
    }
}

/// The name is the user's (SEC-041).
impl std::fmt::Debug for Stayed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stayed")
            .field("connection", &self.connection)
            .field("reason", &self.reason)
            .field("needs_sign_in", &self.needs_sign_in)
            .finish_non_exhaustive()
    }
}

/// `connections.remove_credential` (CON-106, CON-109, SEC-007, SEC-124): a service account key
/// with every connection that uses it, in one batch; a pasted token with its connection; or a
/// Google sign-in, **Sign out**: its refresh token is revoked first, with ten seconds to answer,
/// and the credential and its connections are deleted whatever the answer.
#[derive(Clone, Copy, Debug, Default)]
pub struct RemoveCredential;

/// What a removal acts on.
enum Target {
    /// A service account key, by ID, or a pasted token (`None`), and the connections that go.
    Kept {
        name: String,
        credential: Option<RecordId>,
        users: Vec<RecordId>,
        /// The other connections that have the same key saved by themselves.
        copies: Copies,
    },
    /// A Google sign-in.
    SignIn {
        confirm: ConfirmText,
        credential: RecordId,
        users: Vec<RecordId>,
        other_credentials: u64,
    },
}

/// The connection or the account the parameters name.
fn named(params: &RemoveCredentialParams) -> Result<(Option<RecordId>, Option<RecordId>), Error> {
    match (&params.connection, &params.account) {
        (Some(connection), None) => Ok((Some(parse_id(connection)?), None)),
        (None, Some(account)) => Ok((None, Some(parse_id(account)?))),
        _ => Err(Error::new(Category::InvalidInput, SETTING_INVALID)),
    }
}

/// The Google sign-in `credential`, as a target; `confirm` when a connection named it.
async fn sign_in_target(
    slot: &mut Slot,
    credential: &RecordId,
    confirm: Option<ConfirmText>,
) -> Result<Target, Error> {
    let (store, keeper, book) = slot.connections()?;
    let credentials = keeper.credentials(store).await?;
    let sign_in = sign_in_of(&credentials, credential)
        .ok_or_else(|| Error::new(Category::NotFound, NO_SUCH_ACCOUNT))?;
    let other_credentials = credentials
        .iter()
        .filter(|other| match other {
            CredentialRecord::GoogleSignIn(other) => {
                other.id != sign_in.id && other.sub == sign_in.sub
            }
            _ => false,
        })
        .count();
    Ok(Target::SignIn {
        confirm: confirm.unwrap_or_else(|| account_confirmation(sign_in)),
        credential: credential.clone(),
        users: book.users_of(credential),
        other_credentials: u64::try_from(other_credentials).unwrap_or(u64::MAX),
    })
}

/// The connections `users`, which go with a credential, as a confirmation states them: the user was
/// shown those, and no others (CON-109, LOC-041, SEC-051).
fn going(book: &Book, users: &[RecordId]) -> Vec<Going> {
    let named = named_users(book, users).into_iter();
    named.map(|(_, going)| going).collect()
}

/// The connections `users`, each with its name, where it leads and its tag.
fn named_users(book: &Book, users: &[RecordId]) -> Vec<(RecordId, Going)> {
    let named = |id: &RecordId| Some((id.clone(), Going::of_record(&book.get(id)?.record)));
    users.iter().filter_map(named).collect()
}

/// What the credential the parameters name is, and which connections go with it.
async fn credential_users(
    context: &Context,
    slot: &mut Slot,
    params: &RemoveCredentialParams,
) -> Result<Target, Error> {
    let (connection, account) = named(params)?;
    let Some(id) = connection else {
        let Some(account) = account else {
            return Err(Error::new(Category::InvalidInput, SETTING_INVALID));
        };
        return sign_in_target(slot, &account, None).await;
    };
    let held = meant(context, slot, &id)?;
    let (store, keeper, book) = slot.connections()?;
    match held.record.method {
        // Every connection that holds the same pasted token goes with it (CON-109).
        Method::PastedToken => Ok(Target::Kept {
            name: held.record.name,
            credential: None,
            users: match held.holding {
                Holding::Pasted { token: Some(token) } => book.holders_of(token),
                _ => vec![id.clone()],
            },
            copies: Copies::default(),
        }),
        Method::ServiceAccountKey | Method::GoogleSignIn => {
            let Some(credential) = held.record.credential.clone() else {
                return Err(Error::new(Category::InvalidInput, WRONG_KIND));
            };
            match keeper.credential(store, &credential).await? {
                Some(CredentialRecord::GoogleSignIn(_)) => {
                    let confirm = ConfirmText::ConnectionName(held.record.name);
                    sign_in_target(slot, &credential, Some(confirm)).await
                }
                Some(CredentialRecord::ServiceAccountKey(_))
                    if held.record.method == Method::ServiceAccountKey =>
                {
                    let users = book.users_of(&credential);
                    let copies = keeper.copies(store, &credential).await?;
                    Ok(Target::Kept {
                        name: held.record.name,
                        credential: Some(credential),
                        users,
                        copies,
                    })
                }
                _ => Err(Error::new(Category::InvalidInput, WRONG_KIND)),
            }
        }
        Method::Gcloud | Method::Emulator => Err(Error::new(Category::InvalidInput, WRONG_KIND)),
    }
}

/// Whether the account's last renewal was answered with the end of its grant (CON-106).
fn grant_ended(error: Option<&Error>) -> bool {
    error.is_some_and(|error| {
        matches!(
            error.code().as_str(),
            "auth.google.renewal.grant_ended" | "auth.google.renewal.organization_requires_sign_in"
        )
    })
}

/// Whether signing `credential` out revokes it.
fn sign_out_decision(
    context: &Context,
    credential: &RecordId,
    users: &[RecordId],
) -> RevocationDecision {
    let attention = attention_of(context.local().net(), credential, users);
    revocation_decision(CredentialDrop::SignOut, grant_ended(attention.as_ref()))
}

/// **Sign out** (CON-106): revokes the refresh token first, with ten seconds on the clock, then
/// deletes the credential whatever Google answered, with the connections `named` that still are as
/// they were named when that was confirmed. The store is let go meanwhile: any other connection that
/// uses the credential by then stays, and needs a sign-in. `_running` refuses new ones.
async fn sign_out(
    context: &Context,
    credential: &RecordId,
    named: &[(RecordId, Going)],
    others: u64,
    _running: SigningOut,
) -> Result<RemoveCredentialOutput, Error> {
    let net = context.local().net();
    let users: Vec<RecordId> = named.iter().map(|(id, _)| id.clone()).collect();
    // Refused before anything is revoked, when its connections cannot be removed here.
    if !users.is_empty() {
        let mut slot = context.hold(StoreNeed::Open).await?;
        removal_allowed(context, &mut slot, &users).await?;
    }
    let revocation = match sign_out_decision(context, credential, &users) {
        RevocationDecision::AlreadyEndedByGoogle => Revocation::AlreadyEndedByGoogle,
        RevocationDecision::DeleteWithoutRevoking | RevocationDecision::Revoke => {
            let refresh = {
                let mut slot = context.hold(StoreNeed::Open).await?;
                let (store, keeper) = slot.keeper()?;
                match keeper.credential(store, credential).await? {
                    Some(CredentialRecord::GoogleSignIn(sign_in)) => {
                        RefreshToken::from_secret(secret_copy(sign_in.refresh_token.expose()))
                    }
                    _ => return Err(Error::new(Category::NotFound, NO_SUCH_ACCOUNT)),
                }
            };
            match (refresh, &net.network) {
                (Some(refresh), Some(network)) => {
                    let outcome = revoke(&*network.http, &*context.ports().clock, &refresh).await;
                    drop(refresh);
                    match outcome {
                        RevocationOutcome::Confirmed => Revocation::Confirmed,
                        RevocationOutcome::NotConfirmed => Revocation::NotConfirmed,
                    }
                }
                _ => Revocation::NotConfirmed,
            }
        }
    };
    let ended = end_sign_out(context, credential, named).await;
    // Google was asked already, and nobody else will say so: the account may still be here.
    let (removed, stayed) = ended.map_err(|error| revocation.told_with(error))?;
    Ok(RemoveCredentialOutput {
        removed,
        revocation: Some(revocation),
        manual_page: (revocation == Revocation::NotConfirmed).then_some(MANUAL_REVOCATION_PAGE),
        others,
        perhaps: 0,
        left: stayed.iter().map(|one| one.connection.clone()).collect(),
        stayed,
    })
}

/// The part of **Sign out** that follows the revocation: deletes the credential with the connections
/// `named` that still have the name and the tag they had and lead where they led. Returns the
/// connections that went and those that stay, each with the reason.
async fn end_sign_out(
    context: &Context,
    credential: &RecordId,
    named: &[(RecordId, Going)],
) -> Result<(Vec<String>, Vec<Stayed>), Error> {
    let net = context.local().net();
    let mut slot = open(context).await?;
    let (store, keeper, book) = slot.connections()?;
    let stands = |(id, asked): &&(RecordId, Going)| {
        let held = book.get(id).map(|held| &held.record);
        held.is_some_and(|record| {
            record.credential.as_ref() == Some(credential) && Going::of_record(record) == *asked
        })
    };
    let going: Vec<RecordId> = named
        .iter()
        .filter(stands)
        .map(|(id, _)| id.clone())
        .collect();
    let also = removal::saved_for(store, &going, false).await?;
    let SignedOut { removed, left } = keeper
        .sign_out_with(store, credential, &going, also)
        .await?;
    forget(context, book, &removed);
    // With the store still held, so that no answer to it is written in between.
    net.google.end_decision_about(credential);
    // One that was named and is not as it was then stays too, though it was said to go.
    let kept = named
        .iter()
        .map(|(id, _)| id)
        .filter(|id| !left.contains(id) && book.entries.contains_key(id));
    // What they are is read before their credential goes from them below.
    let stayed: Vec<Stayed> = left
        .iter()
        .chain(kept)
        .map(|id| {
            let asked = named.iter().find(|(one, _)| one == id);
            let now = book.get(id).map(|held| &held.record);
            Stayed::of(id, asked.map(|(_, going)| going), now, credential)
        })
        .collect();
    for id in &left {
        if let Some(held) = book.entries.get_mut(id) {
            held.record.credential = None;
            held.holding = net.attach(&held.record, None);
        }
    }
    drop(slot);
    net.detach_account(credential);
    crate::commands::google::announce_account(context, credential);
    let removed: Vec<String> = removed.iter().map(|id| id.as_str().to_owned()).collect();
    if !removed.is_empty() || !stayed.is_empty() {
        context.local().changed(|changes| {
            changes.connections.went.extend(removed.iter().cloned());
            let stayed = stayed.iter().map(|one| one.connection.clone());
            changes.connections.changed.extend(stayed);
        });
    }
    Ok((removed, stayed))
}

impl Command for RemoveCredential {
    type Params = RemoveCredentialParams;
    type Output = RemoveCredentialOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.remove_credential"),
        title: key!("Remove a credential"),
        summary: key!("Destroys a credential together with every connection that uses it."),
        effect: Effect::Local,
        external: false,
        scope: Scope::Connection,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::Required,
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn connection(params: &RemoveCredentialParams) -> Option<&str> {
        params.connection.as_deref()
    }

    fn confirmation<'a>(
        &'a self,
        params: &'a RemoveCredentialParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            let mut slot = open(context).await?;
            let target = credential_users(context, &mut slot, params).await?;
            let (Target::Kept { users, .. } | Target::SignIn { users, .. }) = &target;
            removal_allowed(context, &mut slot, users).await?;
            let saved = saved_facts(&mut slot, users).await?;
            drop(slot);
            let mut confirmation = match target {
                Target::Kept {
                    name,
                    users,
                    copies,
                    ..
                } => Confirmation {
                    text: ConfirmText::ConnectionName(name),
                    facts: vec![
                        (text!("credential_destroyed"), true.into()),
                        (text!("connections"), count(users.len()).into()),
                        (text!("other_copies"), count(copies.same).into()),
                        (text!("perhaps_copies"), count(copies.perhaps).into()),
                    ],
                },
                Target::SignIn {
                    confirm,
                    credential,
                    users,
                    other_credentials,
                } => {
                    let revokes = sign_out_decision(context, &credential, &users)
                        == RevocationDecision::Revoke;
                    Confirmation {
                        text: confirm,
                        facts: vec![
                            (text!("credential_kind"), text!("google_sign_in").into()),
                            (text!("credential_destroyed"), true.into()),
                            (text!("connections"), count(users.len()).into()),
                            (text!("revokes"), revokes.into()),
                            (text!("other_credentials"), other_credentials.into()),
                        ],
                    }
                }
            };
            confirmation.facts.extend(saved);
            Ok(Some(confirmation))
        })
    }

    fn run<'a>(
        &'a self,
        params: RemoveCredentialParams,
        context: Context,
    ) -> BoxFuture<'a, Result<RemoveCredentialOutput, Error>> {
        Box::pin(async move {
            let mut slot = open(&context).await?;
            let target = credential_users(&context, &mut slot, &params).await?;
            let (Target::Kept { users, .. } | Target::SignIn { users, .. }) = &target;
            let (_, _, book) = slot.connections()?;
            let named = StatedChange::removed_with_credential(&going(book, users));
            context.still_confirmed(Vec::new(), &[named])?;
            let (credential, users, copies) = match target {
                Target::SignIn {
                    credential,
                    users,
                    other_credentials,
                    ..
                } => {
                    let running = context.local().net().google.begin_sign_out(&credential)?;
                    let named = named_users(book, &users);
                    // The store is not held while Google is asked to revoke.
                    drop(slot);
                    let others = other_credentials;
                    return sign_out(&context, &credential, &named, others, running).await;
                }
                Target::Kept {
                    credential,
                    users,
                    copies,
                    ..
                } => (credential, users, copies),
            };
            removal_allowed(&context, &mut slot, &users).await?;
            let (store, keeper, book) = slot.connections()?;
            let mut failed = None;
            let removed = match credential {
                Some(credential) => {
                    let also = removal::saved_for(store, &users, false).await?;
                    keeper
                        .remove_credential_with(store, &credential, also)
                        .await?
                }
                None => {
                    if users.is_empty() {
                        return Err(Error::new(Category::InvalidInput, WRONG_KIND));
                    }
                    // Those removed before a failure are gone: the engine forgets them too.
                    let mut removed = Vec::with_capacity(users.len());
                    for id in users {
                        let gone = match removal::saved_for(store, std::slice::from_ref(&id), false)
                            .await
                        {
                            Ok(also) => keeper.remove_with(store, &id, also).await,
                            Err(error) => Err(error),
                        };
                        match gone {
                            Ok(_) => removed.push(id),
                            Err(error) => {
                                failed = Some(error);
                                break;
                            }
                        }
                    }
                    removed
                }
            };
            forget(&context, book, &removed);
            drop(slot);
            let removed: Vec<String> = removed.iter().map(|id| id.as_str().to_owned()).collect();
            context.local().changed(|changes| {
                changes.connections.went.extend(removed.iter().cloned());
            });
            if let Some(error) = failed {
                return Err(error);
            }
            Ok(RemoveCredentialOutput {
                removed,
                revocation: None,
                manual_page: None,
                others: count(copies.same),
                perhaps: count(copies.perhaps),
                left: Vec::new(),
                stayed: Vec::new(),
            })
        })
    }
}

// ----- connections.credential_users ------------------------------------------------------------

/// The kind of credential a removal would destroy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RemovedKind {
    /// A service account key.
    ServiceAccountKey,
    /// A pasted token, with every connection that holds it (CON-109).
    PastedToken,
    /// A Google sign-in: **Sign out** (CON-106).
    GoogleSignIn,
}

/// What `connections.credential_users` found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CredentialUsersOutput {
    /// The IDs of the connections `connections.remove_credential` with the same parameters would
    /// remove, in the order of their IDs: the confirmation lists exactly these (CON-109).
    pub connections: Vec<String>,
    /// The kind of the credential that would be destroyed.
    pub kind: RemovedKind,
    /// What becomes of the service account key when the connection named alone no longer uses it, as
    /// when its credential is replaced (CON-101); `None` for another kind, or an account.
    pub key: Option<OldKey>,
    /// The same connections in the same order, each with its name, where it leads and its environment
    /// tag, so that a question can name one that the list of connections cannot show (LOC-015).
    pub going: Vec<Going>,
}

/// `connections.credential_users` (CON-109, CON-106): which connections go with a credential,
/// read with the very rule `connections.remove_credential` follows, so that its confirmation
/// lists what the engine will remove. A read of its own rather than a fact of the refusal: an
/// error holds no list, and a read changes nothing and asks no confirmation.
#[derive(Clone, Copy, Debug, Default)]
pub struct CredentialUsers;

impl Command for CredentialUsers {
    type Params = RemoveCredentialParams;
    type Output = CredentialUsersOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.credential_users"),
        title: key!("List the connections of a credential"),
        summary: key!(
            "Lists the connections that would be removed together with a credential, without \
             removing anything."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::Connection,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: false,
        store: StoreNeed::Open,
    };

    fn connection(params: &RemoveCredentialParams) -> Option<&str> {
        params.connection.as_deref()
    }

    fn run<'a>(
        &'a self,
        params: RemoveCredentialParams,
        context: Context,
    ) -> BoxFuture<'a, Result<CredentialUsersOutput, Error>> {
        Box::pin(async move {
            let mut slot = open(&context).await?;
            let target = credential_users(&context, &mut slot, &params).await?;
            let key = match &params.connection {
                Some(connection) => old_key(&mut slot, &parse_id(connection)?).await?,
                None => None,
            };
            let (Target::Kept { users, .. } | Target::SignIn { users, .. }) = &target;
            let (_, _, book) = slot.connections()?;
            let going = going(book, users);
            drop(slot);
            let (users, kind) = match target {
                Target::Kept {
                    credential: Some(_),
                    users,
                    ..
                } => (users, RemovedKind::ServiceAccountKey),
                Target::Kept {
                    credential: None,
                    users,
                    ..
                } => (users, RemovedKind::PastedToken),
                Target::SignIn { users, .. } => (users, RemovedKind::GoogleSignIn),
            };
            Ok(CredentialUsersOutput {
                connections: users.iter().map(|id| id.as_str().to_owned()).collect(),
                kind,
                key,
                going,
            })
        })
    }
}
