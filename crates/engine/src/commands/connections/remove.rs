//! `connections.remove` and `connections.remove_credential` (CON-054, CON-109, CON-132,
//! SEC-007, SEC-124). Both require the connection's name as confirmation, and say in their
//! confirmation's facts what is destroyed and what stays. The driver drops the tokens of every
//! connection removed before the command returns (CON-054).

use firecraft_i18n::key;
use firecraft_model::{Category, Confirm, Effect, Error, FactValue, RunsAs, Scope, StaticText};
use firecraft_model::{Undo, text};
use firecraft_ports::BoxFuture;
use firecraft_store::keeping::Removal;
use firecraft_store::records::{CredentialRecord, Method, RecordId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{open, saved};
use crate::command::{Command, ConfirmText, Confirmation, Context};
use crate::connections::view::{SIGN_OUT_UNAVAILABLE, WRONG_KIND, parse_id};
use crate::local::Slot;
use crate::spec::{CommandMeta, StoreNeed};

/// The name of a credential's kind, as a fact.
const fn kind_of(credential: Option<&CredentialRecord>, method: Method) -> StaticText {
    match (credential, method) {
        (Some(CredentialRecord::ServiceAccountKey(_)), _) => text!("service_account_key"),
        (Some(CredentialRecord::GoogleSignIn(_)), _) => text!("google_sign_in"),
        (Some(CredentialRecord::OAuthClient(_)), _) => text!("oauth_client"),
        (None, Method::PastedToken) => text!("pasted_token"),
        (None, Method::Gcloud) => text!("gcloud"),
        (None, Method::Emulator) => text!("emulator"),
        (None, _) => text!("none"),
    }
}

/// What removing `id` alone destroys and keeps, as facts (CON-054, CON-132, SEC-007).
async fn removal_facts(
    slot: &mut Slot,
    id: &RecordId,
) -> Result<(String, Vec<(StaticText, FactValue)>), Error> {
    let held = saved(slot, id)?;
    let (store, keeper, book) = slot.connections()?;
    let credential = match &held.record.credential {
        Some(credential) => keeper.credential(store, credential).await?,
        None => None,
    };
    let others = held.record.credential.as_ref().map_or(0, |credential| {
        book.users_of(credential).len().saturating_sub(1)
    });
    let destroyed = others == 0
        && credential
            .as_ref()
            .is_some_and(CredentialRecord::goes_with_its_last_connection);
    let facts = vec![
        (
            text!("credential_kind"),
            kind_of(credential.as_ref(), held.record.method).into(),
        ),
        (text!("credential_destroyed"), destroyed.into()),
        (
            text!("other_connections"),
            u64::try_from(others).unwrap_or(u64::MAX).into(),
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

/// `connections.remove`: `{"connection": "<ID>"}`; the confirmation is its name (SEC-124).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveParams {
    /// The connection.
    pub connection: String,
}

/// What `connections.remove` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RemoveOutput {
    /// The connection removed.
    pub removed: String,
    /// Its credential was deleted with it: it was the last connection to use a service account
    /// key (SEC-007). A Google sign-in stays until it is signed out (CON-132).
    pub credential_destroyed: bool,
}

/// `connections.remove` (CON-054, SEC-007, CON-132, SEC-124).
#[derive(Clone, Copy, Debug, Default)]
pub struct Remove;

impl Command for Remove {
    type Params = RemoveParams;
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

    fn connection(params: &RemoveParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn confirmation<'a>(
        &'a self,
        params: &'a RemoveParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            let id = parse_id(&params.connection)?;
            let mut slot = open(context).await?;
            let (name, facts) = removal_facts(&mut slot, &id).await?;
            Ok(Some(Confirmation {
                text: ConfirmText::ConnectionName(name),
                facts,
            }))
        })
    }

    fn run<'a>(
        &'a self,
        params: RemoveParams,
        context: Context,
    ) -> BoxFuture<'a, Result<RemoveOutput, Error>> {
        Box::pin(async move {
            let id = parse_id(&params.connection)?;
            let mut slot = open(&context).await?;
            saved(&mut slot, &id)?;
            let (store, keeper, book) = slot.connections()?;
            let removal = keeper.remove(store, &id).await?;
            // Its tokens go at once (CON-054), and writes to it are refused as unknown.
            context.local().net().detach(&id);
            book.entries.remove(&id);
            drop(slot);
            context.local().changed(|changes| {
                changes.connections.went.insert(id.as_str().to_owned());
            });
            Ok(RemoveOutput {
                removed: id.as_str().to_owned(),
                credential_destroyed: removal == Removal::WithCredential,
            })
        })
    }
}

// ----- connections.remove_credential -----------------------------------------------------------

/// `connections.remove_credential`: a connection that uses the credential; the confirmation is
/// that connection's name (SEC-124).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveCredentialParams {
    /// A connection that uses the credential.
    pub connection: String,
}

/// What `connections.remove_credential` did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RemoveCredentialOutput {
    /// Every connection removed with the credential.
    pub removed: Vec<String>,
}

/// `connections.remove_credential` (CON-109, SEC-007): a service account key with every
/// connection that uses it, in one batch, or a pasted token with its connection. A Google
/// sign-in is refused with [`SIGN_OUT_UNAVAILABLE`] until signing out exists (CON-106).
#[derive(Clone, Copy, Debug, Default)]
pub struct RemoveCredential;

/// What the credential of `id` is, and which connections go with it.
async fn credential_users(
    slot: &mut Slot,
    id: &RecordId,
) -> Result<(String, Option<RecordId>, Vec<RecordId>), Error> {
    let held = saved(slot, id)?;
    let (store, keeper, book) = slot.connections()?;
    match held.record.method {
        Method::PastedToken => Ok((held.record.name, None, vec![id.clone()])),
        Method::ServiceAccountKey => {
            let Some(credential) = held.record.credential.clone() else {
                return Err(Error::new(Category::InvalidInput, WRONG_KIND));
            };
            match keeper.credential(store, &credential).await? {
                Some(CredentialRecord::GoogleSignIn(_)) => {
                    Err(Error::new(Category::Unsupported, SIGN_OUT_UNAVAILABLE))
                }
                _ => {
                    let users = book.users_of(&credential);
                    Ok((held.record.name, Some(credential), users))
                }
            }
        }
        Method::GoogleSignIn => Err(Error::new(Category::Unsupported, SIGN_OUT_UNAVAILABLE)),
        Method::Gcloud | Method::Emulator => Err(Error::new(Category::InvalidInput, WRONG_KIND)),
    }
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
        Some(&params.connection)
    }

    fn confirmation<'a>(
        &'a self,
        params: &'a RemoveCredentialParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            let id = parse_id(&params.connection)?;
            let mut slot = open(context).await?;
            let (name, _, users) = credential_users(&mut slot, &id).await?;
            Ok(Some(Confirmation {
                text: ConfirmText::ConnectionName(name),
                facts: vec![
                    (text!("credential_destroyed"), true.into()),
                    (
                        text!("connections"),
                        u64::try_from(users.len()).unwrap_or(u64::MAX).into(),
                    ),
                ],
            }))
        })
    }

    fn run<'a>(
        &'a self,
        params: RemoveCredentialParams,
        context: Context,
    ) -> BoxFuture<'a, Result<RemoveCredentialOutput, Error>> {
        Box::pin(async move {
            let id = parse_id(&params.connection)?;
            let mut slot = open(&context).await?;
            let (_, credential, _) = credential_users(&mut slot, &id).await?;
            let (store, keeper, book) = slot.connections()?;
            let removed = match credential {
                Some(credential) => keeper.remove_credential(store, &credential).await?,
                None => {
                    keeper.remove(store, &id).await?;
                    vec![id.clone()]
                }
            };
            for gone in &removed {
                context.local().net().detach(gone);
                book.entries.remove(gone);
            }
            drop(slot);
            let removed: Vec<String> = removed.iter().map(|id| id.as_str().to_owned()).collect();
            context.local().changed(|changes| {
                changes.connections.went.extend(removed.iter().cloned());
            });
            Ok(RemoveCredentialOutput { removed })
        })
    }
}
