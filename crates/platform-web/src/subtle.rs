//! The calls of WebCrypto that the vault makes, through `crypto.subtle`. Compiled for `wasm32`
//! only. Every algorithm is the platform's (LOC-018): this module only builds the parameter
//! objects and waits for the promises.
//!
//! The methods are reached through `Reflect`, as the probe's prototype reached them, so that the
//! parameter dictionaries need no binding of their own.

use firecraft_model::Error;
use js_sys::futures::JsFuture;
use js_sys::{Array, Function, Object, Promise, Reflect, Uint8Array};
use wasm_bindgen::{JsCast, JsValue};

use crate::vault::{KEY_BITS, crypto_failed, missing_basis, usable_key};

/// The name of what a rejected promise or a throw carried, when it is a `DOMException` or
/// another error with a name. Its message is never kept (SEC-040).
pub(crate) fn name_of(value: &JsValue) -> Option<String> {
    Reflect::get(value, &JsValue::from_str("name"))
        .ok()
        .and_then(|name| name.as_string())
}

/// What the page lacks of what the vault needs, as the error of [`missing_basis`], or `None`.
pub(crate) fn basis() -> Option<Error> {
    let Some(window) = web_sys::window() else {
        return missing_basis(false, false, false);
    };
    let secure = window.is_secure_context();
    let indexeddb = window.indexed_db().ok().flatten().is_some();
    let webcrypto = window
        .crypto()
        .ok()
        .map(JsValue::from)
        .and_then(|crypto| Reflect::get(&crypto, &JsValue::from_str("subtle")).ok())
        .is_some_and(|subtle| subtle.is_object());
    missing_basis(secure, indexeddb, webcrypto)
}

/// `crypto.subtle`.
fn subtle() -> Result<JsValue, Error> {
    if let Some(missing) = basis() {
        return Err(missing);
    }
    let crypto = web_sys::window()
        .ok_or_else(crypto_failed)?
        .crypto()
        .map_err(|_| crypto_failed())?;
    Ok(crypto.subtle().into())
}

/// Calls `method` of `crypto.subtle` with `arguments` and returns its promise, not yet awaited:
/// WebCrypto has copied every buffer it was given once this returns, so the caller may overwrite
/// its own at once. A call that threw is the name of what it threw (`Err(Some(name))`), or
/// `Err(None)` when the page has no WebCrypto at all.
pub(crate) fn call(
    method: &str,
    arguments: &[JsValue],
) -> Result<Promise, Result<Option<String>, Error>> {
    let subtle = subtle().map_err(Err)?;
    let function: Function = Reflect::get(&subtle, &JsValue::from_str(method))
        .ok()
        .and_then(|value| value.dyn_into().ok())
        .ok_or(Err(crypto_failed()))?;
    let list = Array::new();
    for argument in arguments {
        list.push(argument);
    }
    let returned = function
        .apply(&subtle, &list)
        .map_err(|thrown| Ok(name_of(&thrown)))?;
    returned
        .dyn_into::<Promise>()
        .map_err(|_| Err(crypto_failed()))
}

/// Waits for a promise of [`call`]; a rejection is the name of what it was rejected with.
pub(crate) async fn settle(promise: Promise) -> Result<JsValue, Option<String>> {
    JsFuture::from(promise)
        .await
        .map_err(|rejected| name_of(&rejected))
}

/// Calls `method` and waits for it; any refusal is [`crypto_failed`].
pub(crate) async fn run(method: &str, arguments: &[JsValue]) -> Result<JsValue, Error> {
    match call(method, arguments) {
        Ok(promise) => settle(promise).await.map_err(|_| crypto_failed()),
        Err(Ok(_)) => Err(crypto_failed()),
        Err(Err(error)) => Err(error),
    }
}

/// An object with `members`.
pub(crate) fn object(members: &[(&str, JsValue)]) -> JsValue {
    let object = Object::new();
    for (name, value) in members {
        let _ = Reflect::set(&object, &JsValue::from_str(name), value);
    }
    object.into()
}

/// An array of strings.
pub(crate) fn strings(items: &[&str]) -> JsValue {
    let array = Array::new();
    for item in items {
        array.push(&JsValue::from_str(item));
    }
    array.into()
}

/// The parameters of AES-256-GCM key generation.
pub(crate) fn aes_key() -> JsValue {
    object(&[
        ("name", JsValue::from_str("AES-GCM")),
        ("length", JsValue::from(KEY_BITS)),
    ])
}

/// The parameters of HMAC-SHA-256 key generation, with a key as long as the hash.
pub(crate) fn hmac_key() -> JsValue {
    object(&[
        ("name", JsValue::from_str("HMAC")),
        ("hash", JsValue::from_str("SHA-256")),
        ("length", JsValue::from(KEY_BITS)),
    ])
}

/// The parameters of RSASSA-PKCS1-v1_5 with SHA-256 (RS256, KC-337).
pub(crate) fn rs256() -> JsValue {
    object(&[
        ("name", JsValue::from_str("RSASSA-PKCS1-v1_5")),
        ("hash", JsValue::from_str("SHA-256")),
    ])
}

/// The parameters of an AES-GCM seal or open: the 96-bit nonce, the associated data, and the
/// 128-bit tag (LOC-060).
pub(crate) fn gcm(nonce: &Uint8Array, associated_data: &Uint8Array) -> JsValue {
    object(&[
        ("name", JsValue::from_str("AES-GCM")),
        ("iv", nonce.into()),
        ("additionalData", associated_data.into()),
        ("tagLength", JsValue::from(128_u32)),
    ])
}

/// Whether `value` is a WebCrypto key of the algorithm `algorithm` that script cannot read
/// ([`usable_key`]): a key found with `extractable: true` is not one the adapter made (SEC-003).
pub(crate) fn is_key_of(value: &JsValue, algorithm: &str) -> bool {
    let found = Reflect::get(value, &JsValue::from_str("algorithm"))
        .ok()
        .and_then(|found| Reflect::get(&found, &JsValue::from_str("name")).ok())
        .and_then(|name| name.as_string());
    let extractable = Reflect::get(value, &JsValue::from_str("extractable"))
        .ok()
        .and_then(|extractable| extractable.as_bool());
    usable_key(
        value.is_instance_of::<web_sys::CryptoKey>(),
        found.as_deref(),
        extractable,
        algorithm,
    )
}

/// The bytes of an `ArrayBuffer` WebCrypto answered with, copied into a buffer made at its
/// length, after which the browser's copy is overwritten.
pub(crate) fn take_bytes(buffer: &JsValue) -> Vec<u8> {
    let view = Uint8Array::new(buffer);
    let mut bytes = vec![0_u8; usize::try_from(view.length()).unwrap_or_default()];
    view.copy_to(&mut bytes);
    view.fill(0, 0, view.length());
    bytes
}

/// Overwrites `array` with zeros.
pub(crate) fn clear(array: &Uint8Array) {
    array.fill(0, 0, array.length());
}
