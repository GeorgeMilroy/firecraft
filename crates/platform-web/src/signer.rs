//! The `Signer` port on WebCrypto (SEC-003, SEC-076, KC-337). Compiled for `wasm32` only; the
//! form of its handles, the reading of a key file's text and its errors are plain data in
//! [`crate::vault`], tested on desktop.
//!
//! [`Signer::import`] decodes the PEM text of a service account key file's `private_key` into its
//! PKCS #8 bytes, imports them as an RSASSA-PKCS1-v1_5 key with SHA-256, `extractable: false`,
//! for `sign` alone, and overwrites every copy of the key it made: the decoded bytes, and the
//! `Uint8Array` handed to `importKey` right after the call is made (WebCrypto copies it then).
//! The text itself arrives as `SecretBytes`, which erases itself when dropped, here.
//!
//! The key object lives in a table inside the signer for as long as the page does. What `import`
//! returns is a handle: a version byte and 16 random bytes that name the table's entry, nothing
//! of the key, so that even a caller that stored it would store nothing that signs (SEC-076). A
//! key saved under a passphrase (SEC-078) is put here by the key protector at every unlock, under
//! an entry named by its credential's ID ([`saved_handle_id`]), so that the handle its record
//! holds names it again. After a reload the table is new and empty, and
//! [`Signer::sign`] with an old handle fails with `signer.key_not_held`, which the interface turns
//! into "supply the credential again" (CON-127).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use firecraft_model::{Error, SecretBytes};
use firecraft_ports::{BoxFuture, SealedSigningKey, Signer};
use js_sys::{Reflect, Uint8Array};
use wasm_bindgen::JsValue;

use crate::subtle::{call, clear, rs256, settle, strings, take_bytes};
use crate::vault::{
    HANDLE_ID_BYTES, accepted_modulus, crypto_failed, handle_bytes, handle_id, key_not_accepted,
    key_not_held, pkcs8_from_pem, saved_handle_id, signing_failed, unknown_sealed_key,
};

/// The `Signer` port in the browser (see the module documentation).
#[derive(Default)]
pub struct WebSigner {
    keys: RefCell<BTreeMap<[u8; HANDLE_ID_BYTES], JsValue>>,
    /// The entries of `keys` that are saved credentials' and not the session's own.
    saved: RefCell<BTreeSet<[u8; HANDLE_ID_BYTES]>>,
}

impl std::fmt::Debug for WebSigner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WebSigner")
            .field("keys", &self.keys.borrow().len())
            .finish()
    }
}

/// 16 bytes from the browser's random source, which names a table entry no other page made.
fn new_id() -> Result<[u8; HANDLE_ID_BYTES], Error> {
    let mut id = [0_u8; HANDLE_ID_BYTES];
    web_sys::window()
        .ok_or_else(crypto_failed)?
        .crypto()
        .map_err(|_| crypto_failed())?
        .get_random_values_with_u8_array(&mut id)
        .map_err(|_| crypto_failed())?;
    Ok(id)
}

/// The modulus length of an RSA key object, as the browser reports it.
fn modulus_bits(key: &JsValue) -> Option<u32> {
    let algorithm = Reflect::get(key, &JsValue::from_str("algorithm")).ok()?;
    let bits = Reflect::get(&algorithm, &JsValue::from_str("modulusLength"))
        .ok()?
        .as_f64()?;
    // A modulus length is a whole number of bits: written in decimal, a value with a fraction,
    // a sign or beyond 32 bits does not read back as one.
    format!("{bits}").parse().ok()
}

/// The PKCS #8 bytes `der` as a signing key script cannot read, for `sign` alone. The copy handed
/// to WebCrypto is overwritten; `der` is the caller's to overwrite.
///
/// # Errors
///
/// `signer.key_not_accepted` for bytes that are no such key, or a modulus outside the accepted
/// range.
pub(crate) async fn import_pkcs8(der: &[u8]) -> Result<JsValue, Error> {
    let array = Uint8Array::new_from_slice(der);
    let promise = call(
        "importKey",
        &[
            JsValue::from_str("pkcs8"),
            array.clone().into(),
            rs256(),
            JsValue::FALSE,
            strings(&["sign"]),
        ],
    );
    // WebCrypto copied the bytes when it was called.
    clear(&array);
    let key = match promise {
        Ok(promise) => settle(promise).await.map_err(|_| key_not_accepted())?,
        Err(Ok(_)) => return Err(key_not_accepted()),
        Err(Err(error)) => return Err(error),
    };
    if modulus_bits(&key).is_some_and(accepted_modulus) {
        Ok(key)
    } else {
        Err(key_not_accepted())
    }
}

impl WebSigner {
    /// A signer with an empty table.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Drops the key `key` names from the table, when a connection is removed or signed out;
    /// whether it was there. A later [`Signer::sign`] with it fails with `signer.key_not_held`.
    pub fn release(&self, key: &SealedSigningKey) -> bool {
        handle_id(key.as_bytes()).is_some_and(|id| self.keys.borrow_mut().remove(&id).is_some())
    }

    /// The key object `key` names, for the browser tests, which show that it is not extractable,
    /// is for `sign` alone, and refuses `exportKey` and `wrapKey` (KC-337). It is the object
    /// WebCrypto made, which script cannot read.
    #[must_use]
    pub fn held_key(&self, key: &SealedSigningKey) -> Option<JsValue> {
        let id = handle_id(key.as_bytes())?;
        self.keys.borrow().get(&id).cloned()
    }

    /// Holds `key`, a signing key WebCrypto unwrapped as one that script cannot read, for the
    /// credential `credential_id` (SEC-078), and returns the handle its record keeps.
    ///
    /// # Errors
    ///
    /// `signer.key_not_accepted` for a modulus outside the accepted range, or a text that is no
    /// credential's ID.
    pub(crate) fn hold(
        &self,
        credential_id: &str,
        key: JsValue,
    ) -> Result<SealedSigningKey, Error> {
        let id = saved_handle_id(credential_id).ok_or_else(key_not_accepted)?;
        if !modulus_bits(&key).is_some_and(accepted_modulus) {
            return Err(key_not_accepted());
        }
        self.keys.borrow_mut().insert(id, key);
        self.saved.borrow_mut().insert(id);
        Ok(SealedSigningKey::from_bytes(handle_bytes(id)))
    }

    /// Drops every saved key, when everything is erased (SEC-092). A key the session holds is its
    /// credential's to release.
    pub(crate) fn drop_all_saved(&self) {
        let mut keys = self.keys.borrow_mut();
        for id in self.saved.take() {
            keys.remove(&id);
        }
    }

    /// Drops the saved key of the credential `credential_id`, when its saved form goes.
    pub(crate) fn drop_saved(&self, credential_id: &str) {
        if let Some(id) = saved_handle_id(credential_id) {
            self.keys.borrow_mut().remove(&id);
        }
    }

    async fn import_now(&self, private_key_pem: SecretBytes) -> Result<SealedSigningKey, Error> {
        let mut der = pkcs8_from_pem(private_key_pem.expose())?;
        drop(private_key_pem);
        let key = import_pkcs8(&der).await;
        firecraft_model::secret::erase(&mut der);
        let key = key?;
        let id = new_id()?;
        self.keys.borrow_mut().insert(id, key);
        Ok(SealedSigningKey::from_bytes(handle_bytes(id)))
    }

    async fn sign_now(&self, key: Vec<u8>, message: Vec<u8>) -> Result<Vec<u8>, Error> {
        let id = handle_id(&key).ok_or_else(unknown_sealed_key)?;
        let held = self
            .keys
            .borrow()
            .get(&id)
            .cloned()
            .ok_or_else(key_not_held)?;
        let data = Uint8Array::new_from_slice(&message);
        let promise = call(
            "sign",
            &[JsValue::from_str("RSASSA-PKCS1-v1_5"), held, data.into()],
        );
        match promise {
            Ok(promise) => settle(promise)
                .await
                .map(|signature| take_bytes(&signature))
                .map_err(|_| signing_failed()),
            Err(Ok(_)) => Err(signing_failed()),
            Err(Err(error)) => Err(error),
        }
    }
}

impl Signer for WebSigner {
    fn import(
        &self,
        private_key_pem: SecretBytes,
    ) -> BoxFuture<'_, Result<SealedSigningKey, Error>> {
        Box::pin(self.import_now(private_key_pem))
    }

    fn sign(
        &self,
        key: &SealedSigningKey,
        message: &[u8],
    ) -> BoxFuture<'_, Result<Vec<u8>, Error>> {
        Box::pin(self.sign_now(key.as_bytes().to_vec(), message.to_vec()))
    }

    fn release(&self, key: &SealedSigningKey) {
        let _ = Self::release(self, key);
    }
}
