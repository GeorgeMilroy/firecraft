//! `connections.save_credential`: **Save on this device** (SEC-076, SEC-078), possible on the web
//! only, under a passphrase only, for one connection at a time.

use firecraft_auth::key_file::read_key_file;
use firecraft_i18n::key;
use firecraft_model::{
    Category, Confirm, Effect, Error, ErrorCode, RunsAs, Scope, SecretBytes, Undo, error_code, text,
};
use firecraft_ports::{BoxFuture, VaultState, vault};
use firecraft_store::records::{
    CredentialRecord, Method, RecordId, Secret, ServiceAccountKeyRecord,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{meant, open, shown};
use crate::command::{Command, Context};
use crate::connections::Held;
use crate::connections::view::{ConnectionView, WRONG_KIND, parse_id};
use crate::invocation::Progress;
use crate::local::vault::deriving;
use crate::secret::SecretText;
use crate::spec::{CommandMeta, StoreNeed};

/// The key file is another service account's than the connection's:
/// `connections.set_credential` replaces a credential, this command only saves it.
pub const OTHER_PRINCIPAL: ErrorCode = error_code!("connections.save_credential.other_principal");

/// `connections.save_credential`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveCredentialParams {
    /// The connection, which uses a service account key.
    pub connection: String,
    /// The key file's text again: the page holds the key only as one it cannot read, so it cannot
    /// save the key it already uses (SEC-003). Erased once saved; never logged or shown.
    pub key: SecretText,
    /// The passphrase, which every saved credential is wrapped under (SEC-078). Erased once the
    /// key is derived; never logged or shown.
    pub passphrase: SecretText,
}

/// What `connections.save_credential` returns.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SaveCredentialOutput {
    /// The connection, whose credential is now saved on this device.
    pub connection: ConnectionView,
}

/// `connections.save_credential` (SEC-076): keeps the service account key of one connection on
/// this device, wrapped under the passphrase, so that it is there after the vault is unlocked. It
/// is refused with `vault.passphrase.not_set` without a passphrase, and below the root of the
/// origin with `vault.not_at_root` (SEC-079).
#[derive(Clone, Copy, Debug, Default)]
pub struct SaveCredential;

impl Command for SaveCredential {
    type Params = SaveCredentialParams;
    type Output = SaveCredentialOutput;

    const META: CommandMeta = CommandMeta {
        id: text!("connections.save_credential"),
        title: key!("Save a credential on this device"),
        summary: key!(
            "Keeps a connection's service account key in this browser, protected by the \
             passphrase."
        ),
        effect: Effect::Local,
        external: false,
        scope: Scope::Connection,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: true,
        store: StoreNeed::Open,
    };

    fn connection(params: &SaveCredentialParams) -> Option<&str> {
        Some(&params.connection)
    }

    fn run<'a>(
        &'a self,
        params: SaveCredentialParams,
        context: Context,
    ) -> BoxFuture<'a, Result<SaveCredentialOutput, Error>> {
        Box::pin(async move {
            let mut params = params;
            let local = context.local();
            local.needs_a_vault()?;
            let id = parse_id(&params.connection)?;
            let contents =
                read_key_file(&params.key.take()).map_err(|refusal| refusal.to_error())?;
            let mut slot = open(&context).await?;
            if local.below_root() {
                return Err(vault::not_at_root());
            }
            if local.vault_now(&mut slot).await? != Some(VaultState::Unlocked) {
                return Err(vault::not_set());
            }
            let held = meant(&context, &mut slot, &id)?;
            if held.record.method != Method::ServiceAccountKey {
                return Err(Error::new(Category::InvalidInput, WRONG_KIND));
            }
            if held.record.principal.as_deref() != Some(contents.client_email.as_str()) {
                return Err(Error::new(Category::InvalidInput, OTHER_PRINCIPAL));
            }
            deriving(&context).await;
            // From here a cancel drops nothing half written: the key is saved, or refused.
            let kept = context.keep()?;
            context.progress(Progress {
                done: 1,
                total: Some(1),
                waiting: None,
            });
            // A record of its own, for this connection alone: another that shares the session's
            // credential keeps it for the session.
            let credential_id = RecordId::new(&*local.random()?)?;
            let (store, keeper, book) = slot.connections()?;
            let sealed = store
                .save_signing_key(
                    credential_id.as_str(),
                    contents.private_key_pem,
                    params.passphrase.take(),
                )
                .await?;
            let credential = CredentialRecord::ServiceAccountKey(ServiceAccountKeyRecord {
                id: Some(credential_id.clone()),
                client_email: contents.client_email,
                project_id: contents.project_id,
                key_id: contents.key_id,
                sealed_key: Secret::new(SecretBytes::new(sealed.as_bytes().to_vec())),
            });
            let mut record = held.record.clone();
            record.credential = Some(credential_id.clone());
            let written = keeper
                .save_on_device(
                    store,
                    &id,
                    record.clone(),
                    (credential_id, credential.duplicate()),
                )
                .await;
            if let Err(error) = written {
                // The key was written before its record: it goes again, now or at the next start
                // (LOC-067).
                let _ = store.sweep_signing_keys().await;
                return Err(error);
            }
            let holding = local.net().attach(&record, Some(&credential));
            let held = Held {
                record,
                holding,
                ..held
            };
            let view = shown(&context, &held);
            book.entries.insert(id.clone(), held);
            drop(slot);
            drop(kept);
            local.changed(|changes| {
                changes.connections.changed.insert(id.as_str().to_owned());
            });
            Ok(SaveCredentialOutput { connection: view })
        })
    }
}
