//! The passphrase of the web vault on WebCrypto and IndexedDB (SEC-078, SEC-129, SEC-130,
//! ADR-0018). Compiled for `wasm32` only; what can be said without a browser is plain data in
//! [`crate::vault`], [`crate::passphrase`] and [`firecraft_ports::vault`], tested on desktop.
//!
//! **The derived key** exists as bytes only between the end of the derivation and the `importKey`
//! that makes it a key object script cannot read; both copies of the bytes are overwritten at
//! once ([`derived`]). It is imported once for each use the call has for it, never for `decrypt`.
//! The key objects live as long as the call that derived them: no session keeps
//! one, which is why a new generation and a saved credential ask for the passphrase again
//! (`vault.passphrase.required`).
//!
//! **A key** is generated extractable, wrapped, and unwrapped again as one that script cannot
//! read, which alone is kept ([`make_wrapped`]). A change of the passphrase unwraps each key as
//! extractable for the moment it takes to wrap it again (ADR-0005). WebCrypto wraps and unwraps
//! inside itself: no byte of a key reaches this module.
//!
//! **An unlocked tab** seals and opens with the keys it unwrapped, never with what `keys` holds
//! at the moment ([`Session`]), so that a change or a removal of the passphrase by another tab
//! does not disturb it, and a key another tab made is not taken for one it holds. Once it is asked
//! for its state after a removal, it drops them and uses the key objects kept, which are the same
//! keys: it is a tab without a passphrase from then on (SEC-129).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

use firecraft_model::{Error, SecretBytes};
use firecraft_ports::keys::{NONCE_LEN, no_such_key};
use firecraft_ports::kv::{PRECONDITION_FAILED, precondition_failed};
use firecraft_ports::vault::{
    self, IV_LEN, PASSPHRASE_RECORD, PassphraseRecord, SALT_LEN, join_wrapped, signer_credential,
    signer_key_name, wrapped_key_associated_data,
};
use firecraft_ports::{
    BoxFuture, CopyChange, KeyChange, KeyFamily, KeyId, PendingVault, Precondition, Random,
    SealedSigningKey, Unlocking, Vault, VaultState,
};
use js_sys::{Array, JsString, Uint8Array};
use wasm_bindgen::{JsCast, JsValue};

use crate::browser::BrowserRandom;
use crate::indexeddb::{COMPLETE, COPY_KEYS, COPY_STATE, KEYS, RECORDS, engine_failed};
use crate::kv::{Condition, HeldKeys, finished, read_transaction, thrown, value_bytes, write_when};
use crate::passphrase::{checked, derive, needs_normalizing};
use crate::protector::{WebKeyProtector, hash_with, seal_with};
use crate::signer::{WebSigner, import_pkcs8};
use crate::subtle::{
    aes_key, call, clear, gcm, hmac_key, is_key_of, rs256, run, settle, strings, take_bytes,
};
use crate::vault::{
    Added, INDEX_KEY, Shape, algorithm_of, crypto_failed, key_name, key_not_accepted,
    made_at_unlock, pkcs8_from_pem,
};

/// What an unlocked tab holds.
#[derive(Clone)]
pub(crate) struct Session {
    /// The `passphrase` record it unlocked with.
    record: Vec<u8>,
    /// The keys it unwrapped or stored, by name, as key objects script cannot read.
    pub(crate) keys: BTreeMap<String, JsValue>,
    /// The names whose value did not unwrap though the index key's did: what they protect fails
    /// authentication (SEC-078).
    pub(crate) broken: BTreeSet<String>,
    /// The keys it made and has not stored: the key object and the wrapped value.
    made: BTreeMap<String, (JsValue, Vec<u8>)>,
    /// The names in `made` of the keys every family has from the unlock (ADR-0018, decision 5).
    first: Vec<String>,
    /// Whether it was unlocked below the root of the origin (SEC-079).
    below_root: bool,
}

impl Session {
    fn new(record: Vec<u8>) -> Self {
        Self {
            record,
            keys: BTreeMap::new(),
            broken: BTreeSet::new(),
            made: BTreeMap::new(),
            first: Vec::new(),
            below_root: false,
        }
    }
}

/// What the protector and its preparations share.
pub(crate) type SharedSession = Rc<RefCell<Option<Session>>>;

/// One use of a derived key, which has a key object of its own for it (SEC-078).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Use {
    /// Wrapping a key made or changed now.
    Wrap,
    /// Unwrapping what `keys` holds.
    Unwrap,
    /// Sealing the bytes of a service account key.
    Encrypt,
}

impl Use {
    /// WebCrypto's name for it.
    const fn usage(self) -> &'static str {
        match self {
            Self::Wrap => "wrapKey",
            Self::Unwrap => "unwrapKey",
            Self::Encrypt => "encrypt",
        }
    }
}

/// A key derived from the passphrase, as key objects script cannot read, each for one use.
struct Derived(Vec<(Use, JsValue)>);

impl Derived {
    /// The key object for `usage`, which the call that derived the key asked for.
    fn key(&self, usage: Use) -> Result<JsValue, Error> {
        self.0
            .iter()
            .find(|(other, _)| *other == usage)
            .map(|(_, key)| key.clone())
            .ok_or_else(crypto_failed)
    }
}

/// What the object store `keys` or its copy held at one moment: names and values.
type Kept = Vec<(String, JsValue)>;

/// The value of `name` in `kept`.
fn value_of<'a>(kept: &'a Kept, name: &str) -> Option<&'a JsValue> {
    kept.iter()
        .find_map(|(other, value)| (other == name).then_some(value))
}

/// The bytes of the `passphrase` record in `kept`, `None` when no passphrase is set. A value there
/// that is not bytes is a record of another form.
fn record_in(kept: &Kept) -> Result<Option<Vec<u8>>, Error> {
    match value_of(kept, PASSPHRASE_RECORD) {
        None => Ok(None),
        Some(value) => value_bytes(value).map_err(|_| vault::record_unreadable()),
    }
}

/// A passphrase that opened the vault: its key, and the one reading of `keys` it opened, so that
/// a change by another tab is seen whole or not at all (SEC-130).
struct Admitted {
    under: Derived,
    record: Vec<u8>,
    kept: Kept,
}

/// `passphrase` in NFC, checked against the rule of SEC-078. Text outside ASCII is normalized by
/// the browser, whose copies of it, strings of the page's script, cannot be overwritten; text in
/// ASCII never becomes one.
fn normalized(passphrase: SecretBytes) -> Result<SecretBytes, Error> {
    let text = std::str::from_utf8(passphrase.expose()).map_err(|_| vault::derivation_failed())?;
    let passphrase = if needs_normalizing(text) {
        let normal = JsString::from(text).normalize("NFC");
        SecretBytes::new(String::from(normal).into_bytes())
    } else {
        passphrase
    };
    checked(passphrase.expose())?;
    Ok(passphrase)
}

/// Derives the key of `record` from `passphrase`, in NFC, and imports it once for each of `uses`,
/// after the last of which its bytes are overwritten (SEC-078). The derivation runs on
/// the page's own thread and holds it for its whole time (KC-410): the caller lets the page draw
/// its progress first (ARC-042).
async fn derived(
    passphrase: &SecretBytes,
    record: &PassphraseRecord,
    uses: &[Use],
) -> Result<Derived, Error> {
    let bytes = derive(passphrase.expose(), record)?;
    let array = Uint8Array::new_from_slice(bytes.expose());
    drop(bytes);
    let imports: Vec<_> = uses
        .iter()
        .map(|usage| {
            let promise = call(
                "importKey",
                &[
                    JsValue::from_str("raw"),
                    array.clone().into(),
                    JsValue::from_str("AES-GCM"),
                    JsValue::FALSE,
                    strings(&[usage.usage()]),
                ],
            );
            (*usage, promise)
        })
        .collect();
    // WebCrypto copied the bytes at each call.
    clear(&array);
    let mut keys = Vec::with_capacity(imports.len());
    for (usage, promise) in imports {
        let key = match promise {
            Ok(promise) => settle(promise)
                .await
                .map_err(|_| vault::derivation_failed())?,
            Err(Ok(_)) => return Err(vault::derivation_failed()),
            Err(Err(error)) => return Err(error),
        };
        keys.push((usage, key));
    }
    Ok(Derived(keys))
}

/// The algorithm of a key of `shape`, for `generateKey` and `unwrapKey`.
fn algorithm(shape: Shape) -> JsValue {
    match shape {
        Shape::Sealing => aes_key(),
        Shape::Index => hmac_key(),
        Shape::Signing => rs256(),
    }
}

/// The AES-GCM parameters that bind what is wrapped to `name` under `iv`.
fn bound_to(name: &str, iv: &[u8; IV_LEN]) -> JsValue {
    gcm(
        &Uint8Array::new_from_slice(iv),
        &Uint8Array::new_from_slice(&wrapped_key_associated_data(name)),
    )
}

/// `key`, an extractable key of `shape`, wrapped under `under` as it is kept at `name`.
async fn wrap(under: &Derived, name: &str, shape: Shape, key: &JsValue) -> Result<Vec<u8>, Error> {
    let mut iv = [0_u8; IV_LEN];
    BrowserRandom.fill(&mut iv)?;
    let wrapped = run(
        "wrapKey",
        &[
            JsValue::from_str(shape.format()),
            key.clone(),
            under.key(Use::Wrap)?,
            bound_to(name, &iv),
        ],
    )
    .await?;
    Ok(join_wrapped(&iv, &take_bytes(&wrapped)))
}

/// The key that `kept` holds at `name`, `None` when it does not unwrap there under `under`: a
/// value of another length, of another passphrase, moved from another name or altered.
async fn unwrap(
    under: &Derived,
    name: &str,
    shape: Shape,
    kept: &[u8],
    extractable: bool,
) -> Result<Option<JsValue>, Error> {
    let Some((iv, wrapped)) = shape.split(kept) else {
        return Ok(None);
    };
    let promise = call(
        "unwrapKey",
        &[
            JsValue::from_str(shape.format()),
            Uint8Array::new_from_slice(wrapped).into(),
            under.key(Use::Unwrap)?,
            bound_to(name, iv),
            algorithm(shape),
            JsValue::from_bool(extractable),
            strings(shape.usages()),
        ],
    );
    match promise {
        Ok(promise) => Ok(settle(promise).await.ok()),
        Err(Ok(_)) => Ok(None),
        Err(Err(error)) => Err(error),
    }
}

/// A new key for `name`: the key object script cannot read, and the value kept for it.
async fn make_wrapped(under: &Derived, name: &str) -> Result<(JsValue, Vec<u8>), Error> {
    let shape = Shape::of(name)
        .filter(|shape| *shape != Shape::Signing)
        .ok_or_else(crypto_failed)?;
    let key = run(
        "generateKey",
        &[algorithm(shape), JsValue::TRUE, strings(shape.usages())],
    )
    .await?;
    let kept = wrap(under, name, shape, &key).await?;
    drop(key);
    let key = unwrap(under, name, shape, &kept, false)
        .await?
        .ok_or_else(crypto_failed)?;
    Ok((key, kept))
}

/// A record for a passphrase set or changed now, with a new salt.
fn new_record() -> Result<PassphraseRecord, Error> {
    let mut salt = [0_u8; SALT_LEN];
    BrowserRandom.fill(&mut salt)?;
    Ok(PassphraseRecord::new(salt))
}

/// Whether what `keys` holds under a name is bytes: something a passphrase wraps.
pub(crate) fn is_wrapped(value: &JsValue) -> bool {
    value.is_instance_of::<Uint8Array>()
}

impl WebKeyProtector {
    /// The key objects the session holds, those not stored yet included, with their names: for the
    /// browser tests, which show that script can read none (SEC-078). Empty without a passphrase.
    #[must_use]
    pub fn held_objects(&self) -> Vec<(String, JsValue)> {
        let session = self.session.borrow();
        let Some(session) = session.as_ref() else {
            return Vec::new();
        };
        let made = session.made.iter().map(|(name, (key, _))| (name, key));
        session
            .keys
            .iter()
            .chain(made)
            .map(|(name, key)| (name.clone(), key.clone()))
            .collect()
    }

    /// The bytes of the `passphrase` record, `None` when no passphrase is set.
    pub(crate) async fn passphrase_record(&self) -> Result<Option<Vec<u8>>, Error> {
        match self.read(PASSPHRASE_RECORD).await? {
            None => Ok(None),
            Some(value) => value_bytes(&value).map_err(|_| vault::record_unreadable()),
        }
    }

    /// Every name and value of the object store `store`, `keys` or its copy, read in one
    /// transaction. A key that is no string is none this adapter wrote.
    async fn all_kept(&self, store: &str) -> Result<Kept, Error> {
        let link = self.database().await?;
        let (_transaction, reading) = read_transaction(&link.database, store)?;
        let names = reading
            .get_all_keys()
            .map_err(|value| thrown(&value, false))?;
        let values = reading.get_all().map_err(|value| thrown(&value, false))?;
        let array = |value: JsValue| value.dyn_into::<Array>().map_err(|_| engine_failed());
        let names = array(finished(&names, false).await?)?;
        let values = array(finished(&values, false).await?)?;
        if names.length() != values.length() {
            return Err(engine_failed());
        }
        Ok(names
            .iter()
            .zip(values.iter())
            .filter_map(|(name, value)| Some((name.as_string()?, value)))
            .collect())
    }

    /// Whether the copy kept before a migration is whole.
    async fn copy_is_whole(&self) -> Result<bool, Error> {
        let link = self.database().await?;
        let (_transaction, state) = read_transaction(&link.database, COPY_STATE)?;
        let request = state
            .get(&JsValue::from_str(COMPLETE))
            .map_err(|value| thrown(&value, false))?;
        Ok(!finished(&request, false).await?.is_undefined())
    }

    /// The key derived from `passphrase` under the stored record for `uses`, unwrapping among
    /// them, once it unwraps the index key (SEC-078). The record and every key are read in one
    /// transaction, and nothing of `keys` is read again. A wrong passphrase costs a whole
    /// derivation (SEC-129).
    async fn admit(&self, passphrase: SecretBytes, uses: &[Use]) -> Result<Admitted, Error> {
        let kept = self.all_kept(KEYS).await?;
        let stored = record_in(&kept)?.ok_or_else(vault::not_set)?;
        let record = PassphraseRecord::read(&stored)?;
        let passphrase = normalized(passphrase)?;
        let under = derived(&passphrase, &record, uses).await?;
        drop(passphrase);
        let index = match value_of(&kept, INDEX_KEY) {
            Some(value) if is_wrapped(value) => value_bytes(value)?.unwrap_or_default(),
            _ => Vec::new(),
        };
        unwrap(&under, INDEX_KEY, Shape::Index, &index, false)
            .await?
            .ok_or_else(vault::wrong)?;
        Ok(Admitted {
            under,
            record: stored,
            kept,
        })
    }

    /// The state, from one reading of `keys`. A tab that was unlocked, and whose passphrase
    /// another tab removed, goes on with the key objects that tab kept (SEC-130). Where the record
    /// alone is missing and the keys are wrapped still, the tab keeps those it holds, which nothing
    /// else opens; it claims no passphrase either way.
    async fn read_vault_state(&self) -> Result<VaultState, Error> {
        if self.session.borrow().is_none() {
            // A record of another form is still a passphrase that is set: the tab is locked, and
            // unlocking says what is wrong.
            return Ok(match self.read(PASSPHRASE_RECORD).await? {
                Some(_) => VaultState::Locked,
                None => VaultState::NoPassphrase,
            });
        }
        let kept = self.all_kept(KEYS).await?;
        if value_of(&kept, PASSPHRASE_RECORD).is_some() {
            return Ok(VaultState::Unlocked);
        }
        if value_of(&kept, INDEX_KEY).is_some_and(|value| is_key_of(value, algorithm_of(None))) {
            self.session.replace(None);
        }
        Ok(VaultState::NoPassphrase)
    }

    async fn open_vault(&self, passphrase: SecretBytes, unlocking: Unlocking) -> Result<(), Error> {
        let Admitted {
            under,
            record,
            kept,
        } = self.admit(passphrase, &[Use::Unwrap, Use::Wrap]).await?;
        let mut session = Session::new(record);
        session.below_root = unlocking.below_root;
        let mut names = Vec::new();
        for (name, value) in kept {
            // The record itself, and a name this adapter never writes, hold no key.
            let Some(shape) = Shape::of(&name) else {
                continue;
            };
            // Below the root the saved service account keys are left alone (SEC-079).
            if unlocking.below_root && shape == Shape::Signing {
                continue;
            }
            let key = if is_wrapped(&value) {
                let kept = value_bytes(&value)?.unwrap_or_default();
                unwrap(&under, &name, shape, &kept, false).await?
            } else {
                None
            };
            match (signer_credential(&name), key) {
                (Some(credential), Some(key)) => {
                    // A key the signer refuses is one whose connection cannot sign: its error is
                    // the signer's, when it is asked.
                    let _ = self.signer.hold(credential, key);
                }
                (Some(_), None) => {}
                (None, Some(key)) => {
                    session.keys.insert(name.clone(), key);
                }
                (None, None) => {
                    session.broken.insert(name.clone());
                }
            }
            names.push(name);
        }
        let (first, next) = made_at_unlock(&names, &unlocking.families, unlocking.renew);
        for name in first.iter().chain(&next) {
            let made = make_wrapped(&under, name).await?;
            session.made.insert(name.clone(), made);
        }
        session.first = first;
        self.session.replace(Some(session));
        Ok(())
    }

    /// Stores the key `name` that this tab made, while the passphrase is the one it unlocked with
    /// and `require` holds; as a key object when the passphrase was removed since. It fails with
    /// `vault.passphrase.required` when the tab made none, the passphrase was changed, or another
    /// tab stored a key under the name, which stays.
    pub(crate) async fn store_made(
        &self,
        name: &str,
        require: Option<&Precondition>,
    ) -> Result<(), Error> {
        let (record, key, kept) = {
            let session = self.session.borrow();
            let session = session.as_ref().ok_or_else(vault::required)?;
            let (key, kept) = session.made.get(name).ok_or_else(vault::required)?;
            (session.record.clone(), key.clone(), kept.clone())
        };
        let wrapped: JsValue = Uint8Array::new_from_slice(&kept).into();
        for (expected, value) in [(Some(record.clone()), &wrapped), (None, &key)] {
            let mut conditions = vec![Condition::on_key(PASSPHRASE_RECORD, expected.clone())];
            conditions.extend(require.map(Condition::of));
            match self.add_when(&conditions, name, value).await {
                Ok(Added::Stored) => {
                    if let Some(session) = self.session.borrow_mut().as_mut() {
                        session.made.remove(name);
                        session.keys.insert(name.to_owned(), key.clone());
                    }
                    return Ok(());
                }
                Ok(Added::Existed) => return Err(vault::required()),
                Ok(Added::Failed(error)) => return Err(error),
                Err(error) if error.code() == PRECONDITION_FAILED => {
                    if self.passphrase_record().await? == expected {
                        // The record is as expected, so `require` did not hold.
                        return Err(precondition_failed());
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Err(vault::required())
    }

    async fn store_first(&self, require: Option<Precondition>) -> Result<(), Error> {
        let first = self
            .session
            .borrow_mut()
            .as_mut()
            .map(|session| std::mem::take(&mut session.first))
            .unwrap_or_default();
        for name in first {
            match self.store_made(&name, require.as_ref()).await {
                // Another tab's key, or another passphrase: this tab does not hold it, and says
                // so when it needs it.
                Err(error) if error.code() == vault::REQUIRED => {}
                other => other?,
            }
        }
        Ok(())
    }

    fn pending(
        &self,
        keys: Vec<KeyChange>,
        copy: Vec<CopyChange>,
        session: Option<Session>,
        ends: Ends,
    ) -> Pending {
        Pending {
            live: Rc::clone(&self.session),
            held: self.held.clone(),
            signer: Arc::clone(&self.signer),
            keys,
            copy,
            session,
            ends,
        }
    }

    async fn setting(&self, passphrase: SecretBytes, keys: Vec<KeyId>) -> Result<Pending, Error> {
        if self.passphrase_record().await?.is_some() {
            return Err(vault::already_set());
        }
        let passphrase = normalized(passphrase)?;
        let record = new_record()?;
        let under = derived(&passphrase, &record, &[Use::Unwrap, Use::Wrap]).await?;
        drop(passphrase);
        let mut session = Session::new(record.text().into_bytes());
        // Everything there is goes: no old key opens a record that is left.
        let mut changes: Vec<KeyChange> = self
            .all_kept(KEYS)
            .await?
            .into_iter()
            .map(|(name, _)| KeyChange::Delete { name })
            .collect();
        for name in std::iter::once(INDEX_KEY.to_owned()).chain(keys.into_iter().map(key_name)) {
            let (key, value) = make_wrapped(&under, &name).await?;
            changes.push(KeyChange::PutBytes {
                name: name.clone(),
                value,
            });
            session.keys.insert(name, key);
        }
        changes.push(KeyChange::PutBytes {
            name: PASSPHRASE_RECORD.to_owned(),
            value: session.record.clone(),
        });
        Ok(self.pending(changes, Vec::new(), Some(session), Ends::Set))
    }

    /// What was `kept`, wrapped again under `new`, with the record `record`. A value that does not
    /// unwrap stays as it is: nothing opens it either way.
    async fn wrapped_again(
        kept: Kept,
        old: &Derived,
        new: &Derived,
        record: &[u8],
    ) -> Result<Vec<KeyChange>, Error> {
        let mut changes = Vec::new();
        for (name, value) in kept {
            if name == PASSPHRASE_RECORD {
                changes.push(KeyChange::PutBytes {
                    name,
                    value: record.to_vec(),
                });
                continue;
            }
            let Some(shape) = Shape::of(&name).filter(|_| is_wrapped(&value)) else {
                continue;
            };
            let kept = value_bytes(&value)?.unwrap_or_default();
            // Extractable for this moment alone (ADR-0005): WebCrypto wraps no other key.
            if let Some(key) = unwrap(old, &name, shape, &kept, true).await? {
                let value = wrap(new, &name, shape, &key).await?;
                changes.push(KeyChange::PutBytes { name, value });
            }
        }
        Ok(changes)
    }

    async fn changing(&self, current: SecretBytes, new: SecretBytes) -> Result<Pending, Error> {
        let new = normalized(new)?;
        let Admitted {
            under: old, kept, ..
        } = self.admit(current, &[Use::Unwrap]).await?;
        let record = new_record()?;
        let text = record.text().into_bytes();
        let under = derived(&new, &record, &[Use::Wrap]).await?;
        drop(new);
        let keys = Self::wrapped_again(kept, &old, &under, &text).await?;
        let copy = if self.copy_is_whole().await? {
            let kept = self.all_kept(COPY_KEYS).await?;
            Self::wrapped_again(kept, &old, &under, &text)
                .await?
                .into_iter()
                .map(CopyChange::Key)
                .collect()
        } else {
            // A copy cut short is of no use, and would keep keys under the old passphrase.
            vec![CopyChange::Clear]
        };
        let session = self.session.borrow().clone().map(|session| Session {
            record: text,
            // What it made is wrapped under the old passphrase: it is made again when asked for.
            made: BTreeMap::new(),
            first: Vec::new(),
            ..session
        });
        Ok(self.pending(keys, copy, session, Ends::Change))
    }

    async fn removing(&self, current: SecretBytes) -> Result<Pending, Error> {
        let Admitted { under, kept, .. } = self.admit(current, &[Use::Unwrap]).await?;
        let mut held = BTreeMap::new();
        let mut saved = Vec::new();
        let mut changes = Vec::new();
        for (name, value) in kept {
            if let Some(credential) = signer_credential(&name) {
                saved.push(credential.to_owned());
            }
            let shape = Shape::of(&name)
                .filter(|shape| *shape != Shape::Signing)
                .filter(|_| is_wrapped(&value));
            let key = match shape {
                Some(shape) => {
                    let kept = value_bytes(&value)?.unwrap_or_default();
                    unwrap(&under, &name, shape, &kept, false).await?
                }
                None => None,
            };
            changes.push(match key {
                Some(key) => {
                    held.insert(name.clone(), key);
                    KeyChange::PutHeld { name }
                }
                None => KeyChange::Delete { name },
            });
        }
        self.held.hold(held);
        Ok(self.pending(changes, Vec::new(), None, Ends::Removal(saved)))
    }

    async fn save_signer(
        &self,
        credential_id: String,
        private_key_pem: SecretBytes,
        passphrase: SecretBytes,
        require: Option<Precondition>,
    ) -> Result<SealedSigningKey, Error> {
        let name = signer_key_name(&credential_id).ok_or_else(key_not_accepted)?;
        let der = SecretBytes::new(pkcs8_from_pem(private_key_pem.expose())?);
        drop(private_key_pem);
        let Admitted { under, record, .. } =
            self.admit(passphrase, &[Use::Unwrap, Use::Encrypt]).await?;
        // The key the signer holds; it refuses what is no RSA key of an accepted size before
        // anything is kept.
        let key = import_pkcs8(der.expose()).await?;
        let mut iv = [0_u8; IV_LEN];
        BrowserRandom.fill(&mut iv)?;
        let sealed = seal_with(
            &under.key(Use::Encrypt)?,
            &iv,
            der,
            &wrapped_key_associated_data(&name),
        )
        .await?;
        let value: JsValue = Uint8Array::new_from_slice(&join_wrapped(&iv, &sealed)).into();
        let mut conditions = vec![Condition::on_key(PASSPHRASE_RECORD, Some(record))];
        conditions.extend(require.as_ref().map(Condition::of));
        self.put_when(&conditions, &name, &value).await?;
        self.signer.hold(&credential_id, key)
    }

    async fn drop_saved(
        &self,
        credentials: Vec<String>,
        require: Option<Precondition>,
    ) -> Result<(), Error> {
        let names: Vec<JsValue> = credentials
            .iter()
            .filter_map(|id| signer_key_name(id))
            .map(|name| JsValue::from_str(&name))
            .collect();
        let delete = move |transaction: &web_sys::IdbTransaction| {
            let keys = transaction.object_store(KEYS)?;
            for name in &names {
                keys.delete(name)?;
            }
            Ok(())
        };
        match &require {
            None => self.write(&[KEYS], delete).await?,
            Some(require) => {
                let link = self.database().await?;
                let condition = Condition::of(require);
                write_when(&link.database, &[RECORDS, KEYS], &condition, delete).await?;
            }
        }
        for id in &credentials {
            self.signer.drop_saved(id);
        }
        Ok(())
    }
}

/// What a preparation is of, and what goes when it commits.
enum Ends {
    /// Setting: records are sealed under its keys.
    Set,
    Change,
    /// Removing, with the credentials whose saved keys go.
    Removal(Vec<String>),
}

/// A setting, change or removal that is prepared.
struct Pending {
    live: SharedSession,
    held: HeldKeys,
    signer: Arc<WebSigner>,
    keys: Vec<KeyChange>,
    copy: Vec<CopyChange>,
    /// What the tab holds once the batch has committed; `None` without a passphrase.
    session: Option<Session>,
    ends: Ends,
}

impl Drop for Pending {
    fn drop(&mut self) {
        if matches!(self.ends, Ends::Removal(_)) {
            self.held.hold(BTreeMap::new());
        }
    }
}

impl Pending {
    /// The key `name` that is not live yet.
    fn key(&self, name: &str) -> Result<JsValue, Error> {
        self.session
            .as_ref()
            .filter(|_| matches!(self.ends, Ends::Set))
            .and_then(|session| session.keys.get(name).cloned())
            .ok_or_else(no_such_key)
    }
}

impl PendingVault for Pending {
    fn changes(&self) -> (Vec<KeyChange>, Vec<CopyChange>) {
        (self.keys.clone(), self.copy.clone())
    }

    fn seal(
        &self,
        key: KeyId,
        nonce: [u8; NONCE_LEN],
        plaintext: &[u8],
        associated_data: &[u8],
    ) -> BoxFuture<'_, Result<Vec<u8>, Error>> {
        let key = self.key(&key_name(key));
        let plaintext = SecretBytes::new(plaintext.to_vec());
        let associated_data = associated_data.to_vec();
        Box::pin(async move { seal_with(&key?, &nonce, plaintext, &associated_data).await })
    }

    fn keyed_hash(
        &self,
        family: KeyFamily,
        natural_key: &[u8],
    ) -> BoxFuture<'_, Result<[u8; 32], Error>> {
        let index = self.key(INDEX_KEY);
        let natural_key = natural_key.to_vec();
        Box::pin(hash_with(index, family, natural_key))
    }

    fn committed(&self) {
        self.live.replace(self.session.clone());
        if let Ends::Removal(saved) = &self.ends {
            for id in saved {
                self.signer.drop_saved(id);
            }
        }
    }
}

/// A preparation as the port hands it over.
fn boxed(pending: Pending) -> Arc<dyn PendingVault> {
    firecraft_ports::shared(pending)
}

impl Vault for WebKeyProtector {
    fn state(&self) -> BoxFuture<'_, Result<VaultState, Error>> {
        Box::pin(self.read_vault_state())
    }

    fn unlock(
        &self,
        passphrase: SecretBytes,
        unlocking: Unlocking,
    ) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(self.open_vault(passphrase, unlocking))
    }

    fn tidies_signing_keys(&self) -> bool {
        !self
            .session
            .borrow()
            .as_ref()
            .is_some_and(|session| session.below_root)
    }

    fn keep_made(&self, require: Option<Precondition>) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(self.store_first(require))
    }

    fn begin_set(
        &self,
        passphrase: SecretBytes,
        keys: Vec<KeyId>,
    ) -> BoxFuture<'_, Result<Arc<dyn PendingVault>, Error>> {
        Box::pin(async move { self.setting(passphrase, keys).await.map(boxed) })
    }

    fn begin_change(
        &self,
        current: SecretBytes,
        new: SecretBytes,
    ) -> BoxFuture<'_, Result<Arc<dyn PendingVault>, Error>> {
        Box::pin(async move { self.changing(current, new).await.map(boxed) })
    }

    fn begin_removal(
        &self,
        current: SecretBytes,
    ) -> BoxFuture<'_, Result<Arc<dyn PendingVault>, Error>> {
        Box::pin(async move { self.removing(current).await.map(boxed) })
    }

    fn save_signing_key(
        &self,
        credential_id: String,
        private_key_pem: SecretBytes,
        passphrase: SecretBytes,
        require: Option<Precondition>,
    ) -> BoxFuture<'_, Result<SealedSigningKey, Error>> {
        Box::pin(self.save_signer(credential_id, private_key_pem, passphrase, require))
    }

    fn signing_keys(&self) -> BoxFuture<'_, Result<Vec<String>, Error>> {
        Box::pin(async move {
            Ok(self
                .all_kept(KEYS)
                .await?
                .iter()
                .filter_map(|(name, _)| signer_credential(name))
                .map(str::to_owned)
                .collect())
        })
    }

    fn drop_signing_keys(
        &self,
        credentials: Vec<String>,
        require: Option<Precondition>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(self.drop_saved(credentials, require))
    }
}

/// What the browser tests check of the stored form (ADR-0018, decision 6): the bytes `wrapped`,
/// kept as `kept`, that WebCrypto makes of the key `key` at `name` with the IV `iv` under the key
/// that `passphrase` derives with `record`, and whether what is kept unwraps at `name` and at
/// `other`. `key` is a test vector's, never a key of a store.
///
/// # Errors
///
/// An error of the derivation or of the browser.
pub async fn wrap_vector(
    passphrase: &str,
    record: &[u8],
    (name, other): (&str, &str),
    key: &[u8],
    iv: [u8; IV_LEN],
) -> Result<(Vec<u8>, bool, bool), Error> {
    let record = PassphraseRecord::read(record)?;
    let passphrase = normalized(SecretBytes::new(passphrase.as_bytes().to_vec()))?;
    let under = derived(&passphrase, &record, &[Use::Unwrap, Use::Wrap]).await?;
    let imported = run(
        "importKey",
        &[
            JsValue::from_str("raw"),
            Uint8Array::new_from_slice(key).into(),
            JsValue::from_str("AES-GCM"),
            JsValue::TRUE,
            strings(Shape::Sealing.usages()),
        ],
    )
    .await?;
    let wrapped = run(
        "wrapKey",
        &[
            JsValue::from_str("raw"),
            imported,
            under.key(Use::Wrap)?,
            bound_to(name, &iv),
        ],
    )
    .await?;
    let kept = join_wrapped(&iv, &take_bytes(&wrapped));
    let there = unwrap(&under, name, Shape::Sealing, &kept, false).await?;
    let moved = unwrap(&under, other, Shape::Sealing, &kept, false).await?;
    Ok((kept, there.is_some(), moved.is_some()))
}
