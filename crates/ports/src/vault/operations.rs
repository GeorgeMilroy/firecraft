//! What a key protector whose keys a passphrase can wrap offers beside its keys (SEC-078,
//! SEC-129, SEC-130, ARC-024): the vault's state, unlocking, and the preparation of setting,
//! changing and removing the passphrase.
//!
//! The adapter alone holds the derived key, and only while one of these calls runs. It writes
//! nothing of a setting, a change or a removal itself: it prepares the changes to the keys
//! ([`PendingVault`]), the store adds its records and commits everything at once with
//! [`WholeStoreWrite`](crate::kv::WholeStoreWrite), and only then do the new keys go live
//! ([`PendingVault::committed`]).

use std::sync::Arc;

use firecraft_model::{Error, SecretBytes};

use crate::keys::{KeyFamily, KeyId, NONCE_LEN, SealedSigningKey};
use crate::kv::{CopyChange, KeyChange, Precondition};
use crate::maybe_send::{BoxFuture, MaybeSend, MaybeSync};

/// The three states of the web vault (SEC-129).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VaultState {
    /// No passphrase is set: the keys are kept as LOC-067 says, and credentials for the session
    /// only (SEC-076).
    NoPassphrase,
    /// A passphrase is set, and this tab has not been given it.
    Locked,
    /// A passphrase is set, and this tab holds the keys it unwrapped.
    Unlocked,
}

/// What an unlock makes and hands over besides the keys it unwraps.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unlocking {
    /// The families the build knows: each that has no key yet gets one of generation 1 (ADR-0018,
    /// decision 5).
    pub families: Vec<KeyFamily>,
    /// Whether the keys after the newest are made too, for a migration, a rewrite or a replaced
    /// meta key.
    pub renew: bool,
    /// Whether the page is below the root of its origin, where the saved signing keys are left
    /// alone: none is unwrapped or handed to the `Signer`, and the store does not tidy them
    /// (SEC-079).
    pub below_root: bool,
}

/// The operations of the passphrase (SEC-129, SEC-130). A passphrase is given as the UTF-8 bytes
/// the user typed: the adapter normalizes it to NFC and checks its length (SEC-078).
pub trait Vault: MaybeSend + MaybeSync {
    /// The state, from the `passphrase` record: nothing is locked, opened or written (ADR-0018
    /// decision 7).
    ///
    /// It is never answered from what this tab holds alone. A tab that was unlocked and finds no
    /// record, because another tab removed the passphrase, has [`VaultState::NoPassphrase`] from
    /// then on and uses the keys kept without one, which are those it held (SEC-129, SEC-130). A
    /// record another tab changed leaves the tab unlocked, since its keys did not change.
    fn state(&self) -> BoxFuture<'_, Result<VaultState, Error>>;

    /// Derives the key from `passphrase`, unwraps every key kept in `keys` as one that script
    /// cannot read, hands each saved signing key to the `Signer`, except below the root, and makes
    /// in memory the key of generation 1 of every one of [`Unlocking::families`] that has no key
    /// yet (ADR-0018 decision 5), which [`Vault::keep_made`] stores once this tab holds the
    /// store. The record and the keys are read at once, so that a change by another tab is seen
    /// whole or not at all.
    ///
    /// With [`Unlocking::renew`] it also makes, in memory, the key after the newest of each family and of the
    /// meta key, for a migration, a rewrite or a replaced meta key: `prepare` then stores the one
    /// it is asked for. An unlocked vault is unlocked again this way when the user gives the
    /// passphrase after [`REQUIRED`](crate::vault::REQUIRED).
    ///
    /// Fails with [`NOT_SET`](crate::vault::NOT_SET) when there is no `passphrase` record; with
    /// the refusals of SEC-078 before anything is derived; with
    /// [`WRONG`](crate::vault::WRONG) when the index key does not unwrap. The state is unchanged
    /// then. Any other key that does not unwrap leaves the vault unlocked, and what it protects
    /// fails authentication (SEC-078).
    fn unlock(
        &self,
        passphrase: SecretBytes,
        unlocking: Unlocking,
    ) -> BoxFuture<'_, Result<(), Error>>;

    /// Whether the saved signing keys are this page's to tidy: not after an unlock below the root
    /// (SEC-079).
    fn tidies_signing_keys(&self) -> bool;

    /// Stores the keys of generation 1 that [`Vault::unlock`] made, now that this tab holds the
    /// store (SEC-078), in one transaction fenced by `require` and by the `passphrase` record
    /// this tab unlocked with. A name another tab stored meanwhile is kept as it is, and this
    /// tab does not hold its key. Does nothing when no key was made, or no passphrase is set.
    fn keep_made(&self, require: Option<Precondition>) -> BoxFuture<'_, Result<(), Error>>;

    /// Prepares setting `passphrase` (SEC-130): derives, makes a new index key and the keys
    /// `keys`, and wraps them. Fails with [`ALREADY_SET`](crate::vault::ALREADY_SET) when one is
    /// set.
    fn begin_set(
        &self,
        passphrase: SecretBytes,
        keys: Vec<KeyId>,
    ) -> BoxFuture<'_, Result<Arc<dyn PendingVault>, Error>>;

    /// Prepares changing the passphrase from `current` to `new` (SEC-130): every key and saved
    /// service account key, those of a whole copy kept before a migration included (LOC-073),
    /// is wrapped again under a new salt. Fails with [`WRONG`](crate::vault::WRONG).
    fn begin_change(
        &self,
        current: SecretBytes,
        new: SecretBytes,
    ) -> BoxFuture<'_, Result<Arc<dyn PendingVault>, Error>>;

    /// Prepares removing the passphrase `current` (SEC-130): the key objects take the place of
    /// the wrapped keys; every saved service account key and the `passphrase` record go.
    fn begin_removal(
        &self,
        current: SecretBytes,
    ) -> BoxFuture<'_, Result<Arc<dyn PendingVault>, Error>>;

    /// Keeps the service account key `private_key_pem` of the credential `credential_id` under
    /// the derived key (ADR-0018 decision 4), and returns the `Signer`'s sealed form, which names
    /// the key object and holds nothing of the key. The caller writes the credential's record
    /// after it; a key left without its record is dropped at the next start (LOC-067).
    fn save_signing_key(
        &self,
        credential_id: String,
        private_key_pem: SecretBytes,
        passphrase: SecretBytes,
        require: Option<Precondition>,
    ) -> BoxFuture<'_, Result<SealedSigningKey, Error>>;

    /// The IDs of the credentials whose service account key is saved.
    fn signing_keys(&self) -> BoxFuture<'_, Result<Vec<String>, Error>>;

    /// Drops the saved service account keys of `credentials`, whose records are gone (LOC-067),
    /// fenced by `require` as [`KeyProtector::forget`](crate::KeyProtector::forget) is.
    fn drop_signing_keys(
        &self,
        credentials: Vec<String>,
        require: Option<Precondition>,
    ) -> BoxFuture<'_, Result<(), Error>>;
}

/// A setting, change or removal of the passphrase that is prepared and not committed: dropped
/// without [`PendingVault::committed`], it leaves the vault exactly as it was.
pub trait PendingVault: MaybeSend + MaybeSync {
    /// The changes to the keys and to the copy, for the one batch.
    fn changes(&self) -> (Vec<KeyChange>, Vec<CopyChange>);

    /// Seals under a key that is not live yet, as
    /// [`KeyProtector::seal`](crate::KeyProtector::seal) does under a live one. Only a setting
    /// has such keys; otherwise it fails with [`NO_SUCH_KEY`](crate::keys::NO_SUCH_KEY).
    fn seal(
        &self,
        key: KeyId,
        nonce: [u8; NONCE_LEN],
        plaintext: &[u8],
        associated_data: &[u8],
    ) -> BoxFuture<'_, Result<Vec<u8>, Error>>;

    /// The keyed hash under the new index key, as
    /// [`KeyProtector::keyed_hash`](crate::KeyProtector::keyed_hash) under the live one. Only a
    /// setting has one.
    fn keyed_hash(
        &self,
        family: KeyFamily,
        natural_key: &[u8],
    ) -> BoxFuture<'_, Result<[u8; 32], Error>>;

    /// The batch committed: the prepared keys are the live ones from now on.
    fn committed(&self);
}
