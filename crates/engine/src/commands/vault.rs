//! `vault.status`, `vault.unlock`, `vault.passphrase.set`, `vault.passphrase.change` and
//! `vault.passphrase.remove` (SEC-078, SEC-129, SEC-130). The four that take a passphrase are
//! `local` and `interactive_only` (ARC-039) and exist on the web only: on desktop each fails with
//! `vault.unsupported` before the store or the keychain is touched (ARC-022), until SEC-004.
//!
//! A passphrase is a [`SecretText`]: moved to the key protector as bytes that erase themselves,
//! and in no log, fact or error. While a key is derived the command has reported progress with no
//! total, since a derivation cannot say how far it is (ARC-042).

use firecraft_i18n::key;
use firecraft_model::{Confirm, Effect, Error, RunsAs, Scope, Undo, text};
use firecraft_ports::{BoxFuture, VaultState, vault};
use firecraft_store::records::RecordId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::command::{Command, ConfirmText, Confirmation, Context};
use crate::commands::data::DataFamily;
use crate::local::{Slot, StoreState};
use crate::secret::SecretText;
use crate::spec::{CommandMeta, StoreNeed};

/// The state of the vault, as `vault.status` and every command of the vault return it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct VaultStatus {
    /// `no_passphrase`, `locked` or `unlocked` (SEC-129); `unsupported` where the platform has
    /// no passphrase, and in a tab that goes on without saved data.
    pub state: &'static str,
    /// The store's state, as `store.open` names it.
    pub store: &'static str,
    /// Whether a service account key can be saved on this device now (SEC-076): only under a
    /// passphrase, in the tab that holds the store, at the root of the origin (SEC-079).
    pub can_save_credentials: bool,
    /// Whether the app runs below the root of its origin, where no credential is saved or used
    /// from the store, and no passphrase is set (SEC-079).
    pub below_root: bool,
    /// The families whose migration waits for the passphrase: `vault.unlock` with it, while the
    /// vault is unlocked, lets them go on (SEC-078).
    pub waits_for_passphrase: Vec<DataFamily>,
    /// The connections, by ID, whose credential is saved on this device: those
    /// `vault.passphrase.remove` deletes the credential of, which its confirmation names
    /// (SEC-130). `connections.list` gives their names.
    pub saved_credentials: Vec<String>,
}

/// The connections whose credential is saved on the device.
async fn with_saved_credential(slot: &mut Slot) -> Result<Vec<RecordId>, Error> {
    let Ok((store, keeper, book)) = slot.connections() else {
        return Ok(Vec::new());
    };
    let named: Vec<(RecordId, RecordId)> = book
        .entries
        .values()
        .filter_map(|held| Some((held.record.id.clone(), held.record.credential.clone()?)))
        .collect();
    let credentials: Vec<RecordId> = named.iter().map(|(_, id)| id.clone()).collect();
    let saved = keeper.saved_on_device(store, &credentials).await?;
    Ok(named
        .into_iter()
        .filter(|(_, credential)| saved.contains(credential))
        .map(|(connection, _)| connection)
        .collect())
}

async fn status(context: &Context, slot: &mut Slot) -> Result<VaultStatus, Error> {
    let local = context.local();
    let state = local.vault_now(slot).await?;
    let saved_credentials = if state == Some(VaultState::Unlocked) {
        with_saved_credential(slot).await?
    } else {
        Vec::new()
    };
    let waits_for_passphrase = match &slot.store {
        Some(store) => DataFamily::ALL
            .into_iter()
            .filter(|family| {
                store
                    .stopped(family.spec().id())
                    .is_some_and(|stopped| stopped.code == vault::REQUIRED)
            })
            .collect(),
        None => Vec::new(),
    };
    let below_root = state.is_some() && local.below_root();
    Ok(VaultStatus {
        state: match state {
            None => "unsupported",
            Some(VaultState::NoPassphrase) => "no_passphrase",
            Some(VaultState::Locked) => "locked",
            Some(VaultState::Unlocked) => "unlocked",
        },
        store: slot.state.name().as_str(),
        can_save_credentials: state == Some(VaultState::Unlocked)
            && matches!(slot.state, StoreState::Ready { .. })
            && !below_root,
        below_root,
        waits_for_passphrase,
        saved_credentials: saved_credentials
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect(),
    })
}

// ----- vault.status --------------------------------------------------------------------------

/// `vault.status` takes no parameters: `{}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StatusParams {}

/// `vault.status`: whether a passphrase is set and this tab has been given it (SEC-129). It reads
/// that alone, and opens nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct Status;

impl Command for Status {
    type Params = StatusParams;
    type Output = VaultStatus;

    const META: CommandMeta = CommandMeta {
        id: text!("vault.status"),
        title: key!("Show the passphrase's state"),
        summary: key!(
            "Says whether a passphrase protects the saved data, and whether it has been given."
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
        _params: StatusParams,
        context: Context,
    ) -> BoxFuture<'a, Result<VaultStatus, Error>> {
        Box::pin(async move {
            let mut slot = context.hold(StoreNeed::None).await?;
            status(&context, &mut slot).await
        })
    }
}

// ----- vault.unlock --------------------------------------------------------------------------

/// `vault.unlock`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UnlockParams {
    /// The passphrase. Erased once the key is derived; never logged or shown.
    pub passphrase: SecretText,
}

/// `vault.unlock` (SEC-129): derives the key, unwraps the keys, and opens the store. A wrong
/// passphrase fails with `vault.passphrase.wrong` and leaves the tab locked; there is no limit on
/// attempts. In an unlocked tab it lets a migration go on that waits for the passphrase.
#[derive(Clone, Copy, Debug, Default)]
pub struct Unlock;

impl Command for Unlock {
    type Params = UnlockParams;
    type Output = VaultStatus;

    const META: CommandMeta = CommandMeta {
        id: text!("vault.unlock"),
        title: key!("Unlock saved data"),
        summary: key!("Opens the saved data of this browser with its passphrase."),
        effect: Effect::Local,
        external: false,
        scope: Scope::App,
        runs_as: RunsAs::Call,
        undo: Undo::None,
        confirm: Confirm::None,
        interactive_only: true,
        // It reads the vault before the store may be opened, and opens it itself.
        store: StoreNeed::None,
    };

    fn run<'a>(
        &'a self,
        params: UnlockParams,
        context: Context,
    ) -> BoxFuture<'a, Result<VaultStatus, Error>> {
        Box::pin(async move {
            let mut params = params;
            let passphrase = params.passphrase.take();
            let mut slot = context.local().unlock(&context, passphrase).await?;
            status(&context, &mut slot).await
        })
    }
}

// ----- vault.passphrase.set --------------------------------------------------------------------

/// `vault.passphrase.set`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetParams {
    /// The passphrase to set: at least 12 characters, counted as Unicode scalar values after
    /// normalization to NFC (SEC-078). Erased once the key is derived; never logged or shown.
    pub passphrase: SecretText,
}

/// `vault.passphrase.set` (SEC-130): seals everything saved again under keys that only the
/// passphrase opens, in one batch.
#[derive(Clone, Copy, Debug, Default)]
pub struct Set;

impl Command for Set {
    type Params = SetParams;
    type Output = VaultStatus;

    const META: CommandMeta = CommandMeta {
        id: text!("vault.passphrase.set"),
        title: key!("Set a passphrase"),
        summary: key!(
            "Protects the data saved in this browser with a passphrase, which cannot be recovered \
             when it is forgotten."
        ),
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
        params: SetParams,
        context: Context,
    ) -> BoxFuture<'a, Result<VaultStatus, Error>> {
        Box::pin(async move {
            let mut params = params;
            let passphrase = params.passphrase.take();
            let mut slot = context.local().set_passphrase(&context, passphrase).await?;
            status(&context, &mut slot).await
        })
    }
}

// ----- vault.passphrase.change -----------------------------------------------------------------

/// `vault.passphrase.change`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeParams {
    /// The passphrase now. Erased once the key is derived; never logged or shown.
    pub current_passphrase: SecretText,
    /// The new passphrase, under the same rule as when one is set.
    pub new_passphrase: SecretText,
}

/// `vault.passphrase.change` (SEC-130): wraps every key again under the new passphrase, those of
/// the copy kept before a migration included, in one batch. The records stay as they are.
#[derive(Clone, Copy, Debug, Default)]
pub struct Change;

impl Command for Change {
    type Params = ChangeParams;
    type Output = VaultStatus;

    const META: CommandMeta = CommandMeta {
        id: text!("vault.passphrase.change"),
        title: key!("Change the passphrase"),
        summary: key!("Replaces the passphrase that protects the data saved in this browser."),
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
        params: ChangeParams,
        context: Context,
    ) -> BoxFuture<'a, Result<VaultStatus, Error>> {
        Box::pin(async move {
            let mut params = params;
            let (current, new) = (
                params.current_passphrase.take(),
                params.new_passphrase.take(),
            );
            let local = context.local();
            let mut slot = local.change_passphrase(&context, current, new).await?;
            status(&context, &mut slot).await
        })
    }
}

// ----- vault.passphrase.remove -----------------------------------------------------------------

/// `vault.passphrase.remove`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveParams {
    /// The passphrase now. Erased once the key is derived; never logged or shown.
    pub current_passphrase: SecretText,
}

/// `vault.passphrase.remove` (SEC-130): keeps the saved data without a passphrase, and deletes
/// every saved credential, since none is kept without one (SEC-076). Its confirmation is the word
/// `remove`; the refusal without it says how many connections lose their credential
/// (`saved_credentials`), which `vault.status` lists.
#[derive(Clone, Copy, Debug, Default)]
pub struct Remove;

impl Command for Remove {
    type Params = RemoveParams;
    type Output = VaultStatus;

    const META: CommandMeta = CommandMeta {
        id: text!("vault.passphrase.remove"),
        title: key!("Remove the passphrase"),
        summary: key!(
            "Keeps the data saved in this browser without a passphrase, and deletes the saved \
             credentials."
        ),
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
        _params: &'a RemoveParams,
        context: &'a Context,
    ) -> BoxFuture<'a, Result<Option<Confirmation>, Error>> {
        Box::pin(async move {
            context.local().needs_a_vault()?;
            let mut slot = super::connections::open(context).await?;
            context.local().removal_allowed(slot.store()?).await?;
            let saved = with_saved_credential(&mut slot).await?;
            let saved = u64::try_from(saved.len()).unwrap_or(u64::MAX);
            Ok(Some(Confirmation {
                text: ConfirmText::Fixed(text!("remove")),
                facts: vec![(text!("saved_credentials"), saved.into())],
            }))
        })
    }

    fn run<'a>(
        &'a self,
        params: RemoveParams,
        context: Context,
    ) -> BoxFuture<'a, Result<VaultStatus, Error>> {
        Box::pin(async move {
            let mut params = params;
            let current = params.current_passphrase.take();
            let local = context.local();
            let mut slot = local.remove_passphrase(&context, current).await?;
            status(&context, &mut slot).await
        })
    }
}
