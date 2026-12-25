//! The browser's vault as plain data, so that desktop tests check it: the names under which the
//! key protector keeps its WebCrypto keys (LOC-067), which keys `retain` drops, the error each
//! answer of the browser becomes, the form of what the signer returns, how the text of a key file
//! becomes the bytes WebCrypto imports, and which addresses the opener hands to the browser. The
//! code that calls the browser (`crate::protector`, `crate::signer`, `crate::opener`) only turns
//! these values into JavaScript ones.
//!
//! No function here holds the bytes of a key: the keys live inside WebCrypto, as objects script
//! cannot read (SEC-003), which [`unwrapped`] only sorts. The one secret this module touches is the text of a service account key on its way
//! to `importKey`, which [`pkcs8_from_pem`] decodes into a buffer of its own that the caller
//! overwrites.

use std::collections::{BTreeMap, BTreeSet};

use firecraft_model::{Category, Error, ErrorCode, error_code};
use firecraft_ports::keys::authentication_failed;
use firecraft_ports::vault::{
    IV_LEN, WRAPPED_KEY_LEN, signer_credential, signer_key_name, split_wrapped,
};
use firecraft_ports::{KeyFamily, KeyId, Url};

/// The name of the index key, the HMAC-SHA-256 key of the keyed hash (LOC-067). On the web it is
/// the key whose existence [`firecraft_ports::KeyProtector::state`] reports, and the one
/// [`firecraft_ports::KeyProtector::create`] makes.
pub const INDEX_KEY: &str = "index";

/// The length of every key the protector generates, in bits: AES-256-GCM and HMAC-SHA-256 with a
/// key as long as the hash (LOC-010, LOC-013).
pub const KEY_BITS: u32 = 256;

/// The name under which the key of `key` is kept in the object store `keys` (LOC-067):
/// `family/<family id>/g<generation>` or `meta/g<m>`, the generation in decimal without leading
/// zeros.
#[must_use]
pub fn key_name(key: KeyId) -> String {
    match key {
        KeyId::Family { family, generation } => {
            format!("family/{}/g{generation}", family.name())
        }
        KeyId::Meta { generation } => format!("meta/g{generation}"),
    }
}

/// What a name of the object store `keys` names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyName {
    /// The index key.
    Index,
    /// Generation `generation` of the family `family`.
    Family {
        /// The family identifier.
        family: String,
        /// The generation.
        generation: u32,
    },
    /// Meta generation `generation`.
    Meta {
        /// The generation.
        generation: u32,
    },
}

/// A generation written as [`key_name`] writes it: decimal digits, no leading zero, within 32
/// bits.
fn generation_of(text: &str) -> Option<u32> {
    let canonical = !text.is_empty()
        && text.bytes().all(|byte| byte.is_ascii_digit())
        && (text == "0" || !text.starts_with('0'));
    if canonical { text.parse().ok() } else { None }
}

/// What `name` names, or `None` for a name this adapter never writes, which nothing of the
/// adapter then touches.
#[must_use]
pub fn parse_key_name(name: &str) -> Option<KeyName> {
    if name == INDEX_KEY {
        return Some(KeyName::Index);
    }
    if let Some(rest) = name.strip_prefix("meta/g") {
        return generation_of(rest).map(|generation| KeyName::Meta { generation });
    }
    let rest = name.strip_prefix("family/")?;
    let (family, generation) = rest.rsplit_once("/g")?;
    if family.is_empty() || family.contains('/') {
        return None;
    }
    Some(KeyName::Family {
        family: family.to_owned(),
        generation: generation_of(generation)?,
    })
}

/// The names among `names` that [`firecraft_ports::KeyProtector::retain`]`(family, live)` drops:
/// every key of `family` (meta keys when `None`) whose generation is not in `live`. The index key,
/// keys of other families and names this adapter does not write are never among them.
#[must_use]
pub fn dropped_by_retain(names: &[String], family: Option<KeyFamily>, live: &[u32]) -> Vec<String> {
    names
        .iter()
        .filter(|name| {
            let generation = match (parse_key_name(name), family) {
                (
                    Some(KeyName::Family {
                        family: found,
                        generation,
                    }),
                    Some(wanted),
                ) if found == wanted.name() => generation,
                (Some(KeyName::Meta { generation }), None) => generation,
                _ => return false,
            };
            !live.contains(&generation)
        })
        .cloned()
        .collect()
}

/// The algorithm a kept key must have: AES-GCM for a family or meta key, HMAC for the index key.
#[must_use]
pub const fn algorithm_of(key: Option<KeyId>) -> &'static str {
    match key {
        Some(_) => "AES-GCM",
        None => "HMAC",
    }
}

/// Whether a value kept under a key's name may be used as the key whose algorithm is `wanted`:
/// it must be a WebCrypto key object (`is_key`), of that algorithm, whose `extractable` is
/// `false`. The adapter makes every key so (SEC-003); a key that script could read was put there
/// by something else, or by a defect, and is refused as a damaged key is, never used and never
/// replaced (LOC-062). An `extractable` that is missing or not a boolean is not `false`.
#[must_use]
pub fn usable_key(
    is_key: bool,
    algorithm: Option<&str>,
    extractable: Option<bool>,
    wanted: &str,
) -> bool {
    is_key && algorithm == Some(wanted) && extractable == Some(false)
}

/// The page is not a secure context, where the browser offers neither WebCrypto's `subtle` nor
/// Web Locks (SEC-125, KC-300, KC-344).
pub const INSECURE_CONTEXT: ErrorCode = error_code!("keys.insecure_context");
/// The page has no WebCrypto (`crypto.subtle`) (SEC-125).
pub const WEBCRYPTO_UNAVAILABLE: ErrorCode = error_code!("keys.webcrypto_unavailable");
/// The index key already exists: `create` writes nothing (LOC-062). The same code as the
/// desktop's.
pub const KEY_ALREADY_EXISTS: ErrorCode = error_code!("keys.already_exists");
/// A value kept under a key's name is not a WebCrypto key of the algorithm that name needs, or is
/// one that script could read ([`usable_key`]). It is never used and never replaced (LOC-062).
pub const KEY_DAMAGED: ErrorCode = error_code!("keys.damaged");
/// The browser reported a new key stored and did not give the same key back (LOC-062).
pub const KEY_NOT_KEPT: ErrorCode = error_code!("keys.not_kept");
/// WebCrypto refused a call that this adapter makes as the specification allows.
pub const CRYPTO_FAILED: ErrorCode = error_code!("keys.crypto_failed");

/// What a page that lacks what the vault needs reports, in this order: no secure context, no
/// IndexedDB, no WebCrypto; `None` when it has all three (SEC-125). A page without a secure
/// context has no `crypto.subtle` either, so its cause is the context, which the interface can
/// name.
#[must_use]
pub fn missing_basis(secure_context: bool, indexeddb: bool, webcrypto: bool) -> Option<Error> {
    if !secure_context {
        Some(Error::new(Category::Unsupported, INSECURE_CONTEXT))
    } else if !indexeddb {
        Some(crate::indexeddb::unavailable())
    } else if !webcrypto {
        Some(Error::new(Category::Unsupported, WEBCRYPTO_UNAVAILABLE))
    } else {
        None
    }
}

/// The error of `create` when the index key exists.
#[must_use]
pub const fn already_exists() -> Error {
    Error::new(Category::Conflict, KEY_ALREADY_EXISTS)
}

/// The error of a value that is not the key its name needs.
#[must_use]
pub const fn damaged() -> Error {
    Error::new(Category::Internal, KEY_DAMAGED)
}

/// The error of a key the browser did not give back as stored.
#[must_use]
pub const fn not_kept() -> Error {
    Error::new(Category::Internal, KEY_NOT_KEPT)
}

/// The error of a WebCrypto call the browser refused.
#[must_use]
pub const fn crypto_failed() -> Error {
    Error::new(Category::Internal, CRYPTO_FAILED)
}

/// What a refused `decrypt` becomes, from the name of the `DOMException` it was rejected with:
/// `OperationError`, which AES-GCM gives when the tag does not verify, is the port's
/// authentication failure; anything else is a refusal of the browser. Its message is never
/// kept.
#[must_use]
pub fn open_refused(name: Option<&str>) -> Error {
    match name {
        Some("OperationError") => authentication_failed(),
        _ => crypto_failed(),
    }
}

/// How a transaction that adds a key with `add` ended, from the name of the `DOMException` that
/// aborted it (`None` when it committed). A `ConstraintError` means that a key of that name
/// already exists, and nothing was written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Added {
    /// The key was stored.
    Stored,
    /// A key of that name was there already; it is kept as it is.
    Existed,
    /// The browser failed: the error.
    Failed(Error),
}

/// How the transaction of an `add` ended, from the name of what aborted it.
#[must_use]
pub fn added(aborted_with: Option<Option<&str>>) -> Added {
    match aborted_with {
        None => Added::Stored,
        Some(Some("ConstraintError")) => Added::Existed,
        Some(name) => Added::Failed(crate::indexeddb::error_for(name, true)),
    }
}

/// The first byte of every handle [`crate::WebSigner`] returns: the form of what follows. Version
/// 1 is the 16 random bytes that name an entry of the signer's table. The desktop signer's form
/// starts with 0x01, so neither signer takes the other's value for its own.
pub const HANDLE_VERSION: u8 = 0x81;
/// The length of the random name of an entry of the signer's table.
pub const HANDLE_ID_BYTES: usize = 16;

/// The handle of the entry named `id`.
#[must_use]
pub fn handle_bytes(id: [u8; HANDLE_ID_BYTES]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HANDLE_ID_BYTES.saturating_add(1));
    bytes.push(HANDLE_VERSION);
    bytes.extend_from_slice(&id);
    bytes
}

/// The name of the entry a handle names, or `None` when the bytes are no handle of this signer.
#[must_use]
pub fn handle_id(bytes: &[u8]) -> Option<[u8; HANDLE_ID_BYTES]> {
    match bytes.split_first() {
        Some((&HANDLE_VERSION, id)) => <[u8; HANDLE_ID_BYTES]>::try_from(id).ok(),
        _ => None,
    }
}

/// The name of the signer's entry of the saved service account key of the credential
/// `credential_id` (SEC-078): the 16 bytes of its ID, so that the credential's record, which holds
/// the handle, names the same key after every unlock. `None` for a text that is no credential's
/// ID.
#[must_use]
pub fn saved_handle_id(credential_id: &str) -> Option<[u8; HANDLE_ID_BYTES]> {
    signer_key_name(credential_id)?;
    let digits: Vec<u8> = credential_id
        .chars()
        .filter_map(|digit| digit.to_digit(16))
        .filter_map(|digit| u8::try_from(digit).ok())
        .collect();
    let (pairs, _) = digits.as_chunks::<2>();
    let bytes: Vec<u8> = pairs
        .iter()
        .map(|[high, low]| high.wrapping_shl(4) | low)
        .collect();
    bytes.try_into().ok()
}

/// What a value of the object store `keys` that a passphrase wraps is, from its name: how
/// WebCrypto writes and reads it (ADR-0018, decisions 3 and 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// The AES-256-GCM key of a family generation or a meta generation.
    Sealing,
    /// The HMAC-SHA-256 index key.
    Index,
    /// A saved service account key.
    Signing,
}

impl Shape {
    /// The shape of what is kept under `name`; `None` for the `passphrase` record and for a name
    /// this adapter does not write.
    #[must_use]
    pub fn of(name: &str) -> Option<Self> {
        if signer_credential(name).is_some() {
            return Some(Self::Signing);
        }
        Some(match parse_key_name(name)? {
            KeyName::Index => Self::Index,
            KeyName::Family { .. } | KeyName::Meta { .. } => Self::Sealing,
        })
    }

    /// The format of `wrapKey` and `unwrapKey`.
    #[must_use]
    pub const fn format(self) -> &'static str {
        match self {
            Self::Sealing | Self::Index => "raw",
            Self::Signing => "pkcs8",
        }
    }

    /// What the key is for.
    #[must_use]
    pub const fn usages(self) -> &'static [&'static str] {
        match self {
            Self::Sealing => &["encrypt", "decrypt"],
            Self::Index => &["sign", "verify"],
            Self::Signing => &["sign"],
        }
    }

    /// The IV and the wrapped bytes of `kept`, or `None` when its length alone shows that it is
    /// not a value of this shape: a wrapped 256-bit key is 60 bytes.
    #[must_use]
    pub fn split(self, kept: &[u8]) -> Option<(&[u8; IV_LEN], &[u8])> {
        if self != Self::Signing && kept.len() != WRAPPED_KEY_LEN {
            return None;
        }
        split_wrapped(kept)
    }
}

/// What an unlock unwrapped, with the keys of the store as `K`.
#[derive(Debug)]
pub struct Unwrapped<K> {
    /// The names it met, those of the saved service account keys among them.
    pub names: Vec<String>,
    /// The keys of the store that unwrapped, by name.
    pub keys: BTreeMap<String, K>,
    /// The names of the store's keys that did not unwrap.
    pub broken: BTreeSet<String>,
}

/// Unwraps with `open` what `kept` holds, then has `make` do the rest of what an unlock waits for,
/// and only then hands each saved service account key to `hold`, with the ID of its credential. So
/// an unlock that fails, or is dropped at any `await`, leaves the signer no key: the vault is
/// locked then, and a locked vault signs nothing (SEC-078). Nothing is awaited after the first key
/// was handed over.
///
/// The `passphrase` record, and a name this adapter never writes, hold no key. Below the root of
/// the origin the saved service account keys are left alone (SEC-079).
///
/// # Errors
///
/// The first error of `open` or `make`.
pub async fn unwrapped<V, K, M>(
    kept: Vec<(String, V)>,
    below_root: bool,
    mut open: impl AsyncFnMut(&str, Shape, &V) -> Result<Option<K>, Error>,
    make: impl AsyncFnOnce(&Unwrapped<K>) -> Result<M, Error>,
    mut hold: impl FnMut(&str, K),
) -> Result<(Unwrapped<K>, M), Error> {
    let mut store = Unwrapped {
        names: Vec::new(),
        keys: BTreeMap::new(),
        broken: BTreeSet::new(),
    };
    let mut signing = Vec::new();
    for (name, value) in kept {
        let Some(shape) = Shape::of(&name) else {
            continue;
        };
        if below_root && shape == Shape::Signing {
            continue;
        }
        let key = open(&name, shape, &value).await?;
        match (signer_credential(&name), key) {
            (Some(credential), Some(key)) => signing.push((credential.to_owned(), key)),
            (Some(_), None) => {}
            (None, Some(key)) => {
                store.keys.insert(name.clone(), key);
            }
            (None, None) => {
                store.broken.insert(name.clone());
            }
        }
        store.names.push(name);
    }
    let made = make(&store).await?;
    for (credential, key) in signing {
        hold(&credential, key);
    }
    Ok((store, made))
}

/// The names of the keys an unlock makes in memory (ADR-0018, decision 5), given the names kept in
/// `keys`: generation 1 of every one of `families` that has no key, first; then, with `renew`, the
/// generation after the newest of each other family and of the meta key.
#[must_use]
pub fn made_at_unlock(
    names: &[String],
    families: &[KeyFamily],
    renew: bool,
) -> (Vec<String>, Vec<String>) {
    let newest = |wanted: Option<KeyFamily>| {
        names
            .iter()
            .filter_map(|name| match (parse_key_name(name)?, wanted) {
                (KeyName::Family { family, generation }, Some(wanted))
                    if family == wanted.name() =>
                {
                    Some(generation)
                }
                (KeyName::Meta { generation }, None) => Some(generation),
                _ => None,
            })
            .max()
    };
    let (mut first, mut next) = (Vec::new(), Vec::new());
    for family in families {
        let family = *family;
        match newest(Some(family)) {
            None => first.push(key_name(KeyId::Family {
                family,
                generation: 1,
            })),
            Some(newest) if renew => next.push(key_name(KeyId::Family {
                family,
                generation: newest.saturating_add(1),
            })),
            Some(_) => {}
        }
    }
    if renew {
        next.push(key_name(KeyId::Meta {
            generation: newest(None).unwrap_or(0).saturating_add(1),
        }));
    }
    (first, next)
}

/// A private key the signer does not accept: not a PEM `PRIVATE KEY` block, not a PKCS #8 RSA
/// key that WebCrypto imports for RS256, or a modulus outside 2048 to 8192 bits. The same code as
/// the desktop's.
pub const KEY_NOT_ACCEPTED: ErrorCode = error_code!("signer.key_not_accepted");
/// Bytes that are not a handle of this signer. The same code as the desktop's.
pub const UNKNOWN_SEALED_KEY: ErrorCode = error_code!("signer.unknown_sealed_key");
/// A handle of this signer whose key the page does not hold: the page was loaded again since
/// the key was imported, or the key was released. The credential must be supplied again
/// (SEC-076, CON-127).
pub const KEY_NOT_HELD: ErrorCode = firecraft_ports::KEY_NOT_HELD;
/// A signature WebCrypto did not make. The same code as the desktop's.
pub const SIGNING_FAILED: ErrorCode = error_code!("signer.signing_failed");

/// The smallest and largest RSA modulus accepted, in bits, as on desktop (CON-010, KC-324).
pub const MIN_RSA_BITS: u32 = 2048;
/// See [`MIN_RSA_BITS`].
pub const MAX_RSA_BITS: u32 = 8192;

/// The error of a key the signer does not accept.
#[must_use]
pub const fn key_not_accepted() -> Error {
    Error::new(Category::InvalidInput, KEY_NOT_ACCEPTED)
}

/// The error of bytes that are not a handle of this signer.
#[must_use]
pub const fn unknown_sealed_key() -> Error {
    Error::new(Category::InvalidInput, UNKNOWN_SEALED_KEY)
}

/// The error of a handle whose key the page does not hold.
#[must_use]
pub const fn key_not_held() -> Error {
    Error::new(Category::NotFound, KEY_NOT_HELD)
}

/// The error of a signature WebCrypto did not make.
#[must_use]
pub const fn signing_failed() -> Error {
    Error::new(Category::Internal, SIGNING_FAILED)
}

/// Whether an RSA modulus of `bits` is in the accepted range.
#[must_use]
pub const fn accepted_modulus(bits: u32) -> bool {
    bits >= MIN_RSA_BITS && bits <= MAX_RSA_BITS
}

/// The line that opens a PKCS #8 PEM block (RFC 7468). Written in two pieces so that the
/// repository's scan for private keys does not take this constant for one.
pub const PEM_BEGIN: &str = concat!("-----", "BEGIN PRIVATE KEY-----");
/// The line that closes it.
pub const PEM_END: &str = "-----END PRIVATE KEY-----";

/// The value of one character of standard Base64 (RFC 4648, section 4), `None` for any other.
const fn sextet(character: u8) -> Option<u32> {
    let value = match character {
        b'A'..=b'Z' => character.wrapping_sub(b'A'),
        b'a'..=b'z' => character.wrapping_sub(b'a').wrapping_add(26),
        b'0'..=b'9' => character.wrapping_sub(b'0').wrapping_add(52),
        b'+' => 62,
        b'/' => 63,
        _ => return None,
    };
    Some(value as u32)
}

/// The position of `needle` in `haystack`.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// The DER bytes of the one PEM `PRIVATE KEY` block (PKCS #8, RFC 7468) of `pem`, the
/// `private_key` of a service account key file, as `importKey('pkcs8', …)` takes them.
///
/// The result is written into one buffer allocated once at its final size, so that no copy of
/// the key is left behind by a reallocation; the caller overwrites it once WebCrypto has its
/// copy. On every refusal that buffer is overwritten before it is freed, and the error says
/// nothing of the text. Whitespace between the lines is skipped; padding may end the body only.
///
/// # Errors
///
/// `signer.key_not_accepted` when the text holds no such block, or its body is not Base64.
pub fn pkcs8_from_pem(pem: &[u8]) -> Result<Vec<u8>, Error> {
    let start = find(pem, PEM_BEGIN.as_bytes()).ok_or_else(key_not_accepted)?;
    let body_start = start.saturating_add(PEM_BEGIN.len());
    let body = pem.get(body_start..).ok_or_else(key_not_accepted)?;
    let end = find(body, PEM_END.as_bytes()).ok_or_else(key_not_accepted)?;
    let body = body.get(..end).ok_or_else(key_not_accepted)?;
    let capacity = body
        .len()
        .checked_div(4)
        .unwrap_or_default()
        .saturating_mul(3)
        .saturating_add(3);
    let mut der = Vec::with_capacity(capacity);
    let decoded = decode_into(body, &mut der);
    if decoded.is_err() || der.is_empty() {
        firecraft_model::secret::erase(&mut der);
        return Err(key_not_accepted());
    }
    Ok(der)
}

/// Decodes the Base64 of `body` into `der`, never past its capacity.
fn decode_into(body: &[u8], der: &mut Vec<u8>) -> Result<(), ()> {
    // Four characters make three bytes: the low 24 bits of `group`, most significant first.
    let mut group = 0_u32;
    let mut filled = 0_u8;
    let mut padding = 0_u8;
    let mut outcome = Ok(());
    for &character in body {
        if character.is_ascii_whitespace() {
            continue;
        }
        let value = if character == b'=' {
            padding = padding.saturating_add(1);
            0
        } else if padding > 0 {
            // Padding ends the body: nothing but whitespace may follow it.
            outcome = Err(());
            break;
        } else if let Some(value) = sextet(character) {
            value
        } else {
            outcome = Err(());
            break;
        };
        if padding > 2 {
            outcome = Err(());
            break;
        }
        group = group.wrapping_shl(6) | value;
        filled = filled.saturating_add(1);
        if filled == 4 {
            let bytes = group.to_be_bytes();
            let take = usize::from(3_u8.saturating_sub(padding));
            let decoded = bytes.get(1..take.saturating_add(1)).unwrap_or_default();
            if der.len().saturating_add(decoded.len()) > der.capacity() {
                outcome = Err(());
                break;
            }
            der.extend_from_slice(decoded);
            group = 0;
            filled = 0;
            if padding > 0 {
                // A later character, even `=`, would start a second value.
                padding = 3;
            }
        }
    }
    if filled == 0 { outcome } else { Err(()) }
}

/// The opener hands the browser only `https` addresses (SEC-011): every other scheme is refused
/// before the browser is asked. The same code as the desktop's refusal.
pub const SCHEME_REFUSED: ErrorCode = error_code!("opener.scheme_refused");
/// The browser would not open a new browsing context: the page had no transient activation, the
/// condition under which browsers block a pop-up, or the browser refused the call. The interface
/// shows the address to copy.
pub const POPUP_BLOCKED: ErrorCode = error_code!("opener.popup_blocked");
/// The browsing context the opener asks for: a new one.
pub const OPEN_TARGET: &str = "_blank";
/// What the new browsing context is opened with: no handle back to this page and no `Referer`.
pub const OPEN_FEATURES: &str = "noopener,noreferrer";

/// Whether the opener may hand `url` to the browser: only an `https` address.
///
/// # Errors
///
/// `opener.scheme_refused` for any other scheme.
pub fn openable(url: &Url) -> Result<(), Error> {
    if url.scheme() == "https" {
        Ok(())
    } else {
        Err(Error::new(Category::InvalidInput, SCHEME_REFUSED))
    }
}

/// The error of an address the browser would not open.
#[must_use]
pub const fn popup_blocked() -> Error {
    Error::new(Category::Permission, POPUP_BLOCKED)
}

#[cfg(test)]
mod tests {
    use super::{
        Added, HANDLE_ID_BYTES, HANDLE_VERSION, INDEX_KEY, KeyName, MAX_RSA_BITS, MIN_RSA_BITS,
        PEM_BEGIN, PEM_END, Shape, accepted_modulus, added, algorithm_of, crypto_failed,
        dropped_by_retain, handle_bytes, handle_id, key_name, made_at_unlock, missing_basis,
        open_refused, openable, parse_key_name, pkcs8_from_pem, saved_handle_id, unwrapped,
        usable_key,
    };
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::task::{Context, Poll, Waker};

    use firecraft_model::Category;
    use firecraft_ports::keys::AUTHENTICATION_FAILED;
    use firecraft_ports::{KeyFamily, KeyId, Url};
    use firecraft_testkit::covers;

    const CONNECTIONS: KeyFamily = KeyFamily::new("connections");
    const SETTINGS: KeyFamily = KeyFamily::new("settings");

    fn family(family: KeyFamily, generation: u32) -> KeyId {
        KeyId::Family { family, generation }
    }

    #[test]
    fn keys_are_kept_under_the_names_of_loc_067_and_read_back() {
        covers!("LOC-067");
        assert_eq!(key_name(family(CONNECTIONS, 1)), "family/connections/g1");
        assert_eq!(
            key_name(family(CONNECTIONS, u32::MAX)),
            "family/connections/g4294967295"
        );
        assert_eq!(key_name(KeyId::Meta { generation: 10 }), "meta/g10");
        assert_eq!(INDEX_KEY, "index");
        for key in [
            family(CONNECTIONS, 1),
            family(SETTINGS, 42),
            KeyId::Meta { generation: 1 },
            KeyId::Meta {
                generation: u32::MAX,
            },
        ] {
            let parsed = parse_key_name(&key_name(key));
            let expected = match key {
                KeyId::Family { family, generation } => KeyName::Family {
                    family: family.name().to_owned(),
                    generation,
                },
                KeyId::Meta { generation } => KeyName::Meta { generation },
            };
            assert_eq!(parsed, Some(expected), "{key:?}");
        }
        assert_eq!(parse_key_name("index"), Some(KeyName::Index));
        // A name this adapter never writes is no key of its, and nothing of it touches one.
        for foreign in [
            "",
            "meta/g",
            "meta/g01",
            "meta/g4294967296",
            "meta/gx",
            "family//g1",
            "family/a/b/g1",
            "family/connections/g",
            "family/connections/g07",
            "family/connections",
            "records",
            "Index",
            "meta/g1/",
            "family/connections/g1 ",
        ] {
            assert_eq!(parse_key_name(foreign), None, "{foreign:?}");
        }
        // Every key has its algorithm: AES-GCM for family and meta keys, HMAC for the index key.
        assert_eq!(algorithm_of(Some(family(CONNECTIONS, 1))), "AES-GCM");
        assert_eq!(algorithm_of(Some(KeyId::Meta { generation: 1 })), "AES-GCM");
        assert_eq!(algorithm_of(None), "HMAC");
    }

    #[test]
    fn only_a_key_object_of_its_algorithm_that_script_cannot_read_is_used() {
        // SEC-003: the adapter makes every key with `extractable: false`. A key found under a
        // key's name that script could read, of the right class and algorithm or not, is refused
        // as a damaged key is.
        covers!("SEC-003", "LOC-062");
        for wanted in ["AES-GCM", "HMAC"] {
            assert!(usable_key(true, Some(wanted), Some(false), wanted));
            assert!(
                !usable_key(true, Some(wanted), Some(true), wanted),
                "{wanted}"
            );
            assert!(!usable_key(true, Some(wanted), None, wanted), "{wanted}");
            assert!(
                !usable_key(false, Some(wanted), Some(false), wanted),
                "{wanted}"
            );
            assert!(!usable_key(true, None, Some(false), wanted), "{wanted}");
        }
        assert!(!usable_key(true, Some("HMAC"), Some(false), "AES-GCM"));
        assert!(!usable_key(true, Some("AES-GCM"), Some(false), "HMAC"));
        assert!(!usable_key(true, Some("aes-gcm"), Some(false), "AES-GCM"));
    }

    #[test]
    fn retain_drops_exactly_the_generations_of_the_family_named_that_are_not_live() {
        // LOC-067: at start, a key whose generation neither `current` nor `next` names, and a
        // meta key of a generation other than the live one, is deleted; the index key and keys of
        // families not named are never touched.
        covers!("LOC-067", "LOC-062");
        let names: Vec<String> = [
            "index",
            "family/connections/g1",
            "family/connections/g2",
            "family/connections/g3",
            "family/connections2/g1",
            "family/settings/g1",
            "meta/g1",
            "meta/g2",
            "unknown/g1",
        ]
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
        assert_eq!(
            dropped_by_retain(&names, Some(CONNECTIONS), &[1, 3]),
            ["family/connections/g2"]
        );
        assert_eq!(
            dropped_by_retain(&names, Some(CONNECTIONS), &[]),
            [
                "family/connections/g1",
                "family/connections/g2",
                "family/connections/g3"
            ]
        );
        assert_eq!(dropped_by_retain(&names, None, &[2]), ["meta/g1"]);
        assert_eq!(
            dropped_by_retain(&names, Some(SETTINGS), &[1]),
            Vec::<String>::new()
        );
        // A family whose name begins like another's is another family.
        assert_eq!(
            dropped_by_retain(&names, Some(KeyFamily::new("connections2")), &[]),
            ["family/connections2/g1"]
        );
    }

    #[test]
    fn a_page_without_a_secure_context_indexeddb_or_webcrypto_names_what_it_lacks() {
        covers!("ARC-022", "SEC-125");
        let code = |secure, indexeddb, webcrypto| {
            missing_basis(secure, indexeddb, webcrypto)
                .map(|error| (error.category(), error.code().as_str()))
        };
        assert_eq!(code(true, true, true), None);
        assert_eq!(
            code(false, true, false),
            Some((Category::Unsupported, "keys.insecure_context"))
        );
        assert_eq!(
            code(true, false, true),
            Some((Category::Unsupported, "store.unavailable"))
        );
        assert_eq!(
            code(true, true, false),
            Some((Category::Unsupported, "keys.webcrypto_unavailable"))
        );
    }

    #[test]
    fn a_tag_that_does_not_verify_is_the_ports_authentication_failure_and_nothing_else_is() {
        covers!("LOC-011", "ARC-023");
        assert_eq!(
            open_refused(Some("OperationError")).code(),
            AUTHENTICATION_FAILED
        );
        for other in [None, Some("InvalidAccessError"), Some("NotSupportedError")] {
            let error = open_refused(other);
            assert_ne!(error.code(), AUTHENTICATION_FAILED, "{other:?}");
            assert_eq!(error.code().as_str(), "keys.crypto_failed");
        }
    }

    #[test]
    fn an_add_refused_because_the_name_is_taken_keeps_the_key_there() {
        // `prepare` keeps a key that exists; `create` refuses to write when the index key exists
        // (LOC-062). Both read that from the `ConstraintError` of `add`, which writes nothing.
        covers!("LOC-062", "LOC-067");
        assert_eq!(added(None), Added::Stored);
        assert_eq!(added(Some(Some("ConstraintError"))), Added::Existed);
        match added(Some(Some("QuotaExceededError"))) {
            Added::Failed(error) => assert_eq!(error.code().as_str(), "store.disk_full"),
            other => panic!("{other:?}"),
        }
        match added(Some(None)) {
            Added::Failed(error) => assert_eq!(error.code().as_str(), "store.write_aborted"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_saved_key_is_named_by_its_credential_and_by_no_other_text() {
        covers!("SEC-078");
        let id = "0f1e2d3c-4b5a-4968-8778-695a4b3c2d1e";
        assert_eq!(
            saved_handle_id(id),
            Some([
                0x0f, 0x1e, 0x2d, 0x3c, 0x4b, 0x5a, 0x49, 0x68, 0x87, 0x78, 0x69, 0x5a, 0x4b, 0x3c,
                0x2d, 0x1e
            ])
        );
        for other in ["", "0f1e2d3c", &id.to_uppercase(), &format!("{id}0")] {
            assert_eq!(saved_handle_id(other), None, "{other}");
        }
    }

    #[test]
    fn a_wrapped_value_has_the_shape_its_name_gives_it() {
        covers!("SEC-078", "LOC-067");
        assert_eq!(Shape::of("index"), Some(Shape::Index));
        assert_eq!(Shape::of("meta/g2"), Some(Shape::Sealing));
        assert_eq!(Shape::of("family/connections/g1"), Some(Shape::Sealing));
        let signer = "signer/0f1e2d3c-4b5a-4968-8778-695a4b3c2d1e";
        assert_eq!(Shape::of(signer), Some(Shape::Signing));
        for name in ["passphrase", "signer/x", "other", "meta/g01"] {
            assert_eq!(Shape::of(name), None, "{name}");
        }
        assert_eq!(Shape::Index.format(), "raw");
        assert_eq!(Shape::Signing.format(), "pkcs8");
        // A private key can never be used for anything but signing.
        assert_eq!(Shape::Signing.usages(), ["sign"]);
        // A wrapped 256-bit key has one length; a private key has any.
        for (length, sealing, signing) in [(27, false, false), (59, false, true), (60, true, true)]
        {
            let kept = vec![7_u8; length];
            assert_eq!(Shape::Sealing.split(&kept).is_some(), sealing, "{length}");
            assert_eq!(Shape::Index.split(&kept).is_some(), sealing, "{length}");
            assert_eq!(Shape::Signing.split(&kept).is_some(), signing, "{length}");
        }
    }

    /// How an unlock ends in the test below.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum End {
        Whole,
        BelowRoot,
        /// A key after the saved one cannot be read.
        Fails,
        /// The keys it makes cannot be made.
        MakesNone,
        /// It is dropped while it waits for the key after the saved one, or for those it makes.
        DroppedUnwrapping,
        DroppedMaking,
    }

    #[test]
    fn only_an_unlock_that_is_whole_hands_over_the_saved_service_account_keys() {
        covers!("SEC-078");
        const ID: &str = "0f1e2d3c-4b5a-4968-8778-695a4b3c2d1e";
        for end in [
            End::Whole,
            End::BelowRoot,
            End::Fails,
            End::MakesNone,
            End::DroppedUnwrapping,
            End::DroppedMaking,
        ] {
            let kept: Vec<(String, bool)> = [
                ("passphrase", true),
                (&format!("signer/{ID}"), true),
                ("index", true),
                ("meta/g1", false),
            ]
            .map(|(name, opens)| (name.to_owned(), opens))
            .into();
            let held = RefCell::new(Vec::new());
            // Every key is a count of this one, so that those let go of are seen.
            let key = Rc::new(());
            let mut unlock = Box::pin(unwrapped(
                kept,
                end == End::BelowRoot,
                async |name, _, opens| {
                    if name == "index" && end == End::Fails {
                        return Err(crypto_failed());
                    }
                    if name == "index" && end == End::DroppedUnwrapping {
                        std::future::pending::<()>().await;
                    }
                    Ok(opens.then(|| Rc::clone(&key)))
                },
                async |found| {
                    assert!(held.borrow().is_empty(), "{end:?}");
                    match end {
                        End::MakesNone => Err(crypto_failed()),
                        End::DroppedMaking => std::future::pending().await,
                        _ => Ok(found.names.len()),
                    }
                },
                |credential, key| held.borrow_mut().push((credential.to_owned(), key)),
            ));
            let mut context = Context::from_waker(Waker::noop());
            let ended = match unlock.as_mut().poll(&mut context) {
                Poll::Ready(ended) => Some(ended),
                Poll::Pending => None,
            };
            drop(unlock);
            let names: Vec<String> = held.borrow().iter().map(|(id, _)| id.clone()).collect();
            if !matches!(end, End::Whole | End::BelowRoot) {
                assert!(!matches!(ended, Some(Ok(_))), "{end:?}");
                assert!(names.is_empty(), "{end:?}");
                drop(ended);
                assert_eq!(Rc::strong_count(&key), 1, "{end:?}");
                continue;
            }
            let (found, made) = ended.unwrap().unwrap();
            let whole = end == End::Whole;
            assert_eq!(names, if whole { vec![ID] } else { vec![] });
            assert_eq!(made, if whole { 3 } else { 2 });
            assert_eq!(found.keys.keys().collect::<Vec<_>>(), ["index"]);
            assert_eq!(found.broken.iter().collect::<Vec<_>>(), ["meta/g1"]);
        }
    }

    #[test]
    fn an_unlock_makes_the_key_of_every_family_that_has_none() {
        covers!("SEC-078");
        let text = |names: &[&str]| -> Vec<String> {
            names.iter().map(|name| (*name).to_owned()).collect()
        };
        let names = text(&[
            "index",
            "passphrase",
            "family/connections/g2",
            "family/connections/g10",
            "meta/g3",
        ]);
        let families = [CONNECTIONS, SETTINGS];
        assert_eq!(
            made_at_unlock(&names, &families, false),
            (text(&["family/settings/g1"]), Vec::new())
        );
        // For a migration, a rewrite or a new meta key: the generation after the newest.
        assert_eq!(
            made_at_unlock(&names, &families, true),
            (
                text(&["family/settings/g1"]),
                text(&["family/connections/g11", "meta/g4"])
            )
        );
    }

    #[test]
    fn a_handle_names_an_entry_and_holds_nothing_of_the_key() {
        // SEC-076: what the web signer returns is a version byte and 16 random bytes, whatever
        // the key; the desktop's form, which starts with 0x01, is not taken for one.
        covers!("SEC-076");
        let id = [7_u8; HANDLE_ID_BYTES];
        let handle = handle_bytes(id);
        assert_eq!(handle.len(), 17);
        assert_eq!(handle.first(), Some(&HANDLE_VERSION));
        assert_eq!(handle_id(&handle), Some(id));
        assert_eq!(handle_id(&[0x01, 1, 2, 3]), None);
        assert_eq!(handle_id(&[HANDLE_VERSION; 16]), None);
        assert_eq!(handle_id(&[HANDLE_VERSION; 18]), None);
        assert_eq!(handle_id(&[]), None);
    }

    #[test]
    fn a_modulus_is_accepted_from_2048_to_8192_bits_as_on_desktop() {
        covers!("CON-010");
        assert!(!accepted_modulus(1024));
        assert!(!accepted_modulus(2047));
        assert!(accepted_modulus(MIN_RSA_BITS));
        assert!(accepted_modulus(4096));
        assert!(accepted_modulus(MAX_RSA_BITS));
        assert!(!accepted_modulus(8193));
    }

    /// A PEM block of `der`, its Base64 in lines of 64 characters, as a key file holds it.
    fn pem_of(der: &[u8]) -> Vec<u8> {
        const ALPHABET: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut text = Vec::new();
        for chunk in der.chunks(3) {
            let mut word = [0_u8; 4];
            word[1..=chunk.len()].copy_from_slice(chunk);
            let group = u32::from_be_bytes(word);
            for (index, shift) in [18_u32, 12, 6, 0].into_iter().enumerate() {
                if index <= chunk.len() {
                    let sextet = usize::try_from(group.wrapping_shr(shift) & 63).unwrap();
                    text.push(ALPHABET[sextet]);
                } else {
                    text.push(b'=');
                }
            }
        }
        let mut pem = format!("{PEM_BEGIN}\n").into_bytes();
        for line in text.chunks(64) {
            pem.extend_from_slice(line);
            pem.push(b'\n');
        }
        pem.extend_from_slice(format!("{PEM_END}\n").as_bytes());
        pem
    }

    #[test]
    fn the_text_of_a_key_file_becomes_the_der_bytes_webcrypto_imports() {
        // The browser offers no PEM reader to Rust without copying the text into a JavaScript
        // string, which cannot be overwritten; the adapter decodes it itself into one buffer.
        covers!("CON-010");
        for length in [1_usize, 2, 3, 4, 5, 6, 64, 1217, 1218, 1219] {
            let der: Vec<u8> = (0..length)
                .map(|index| u8::try_from(index.wrapping_rem(251)).unwrap())
                .collect();
            let pem = pem_of(&der);
            let decoded = pkcs8_from_pem(&pem).unwrap();
            assert_eq!(decoded, der, "{length}");
            // One allocation made before decoding, from the text's length: a buffer that had
            // grown by reallocation would be larger, and would have left a copy behind.
            let bound = pem
                .len()
                .saturating_mul(3)
                .checked_div(4)
                .unwrap()
                .saturating_add(3);
            assert!(decoded.capacity() <= bound, "{length}");
            // Windows line ends and text around the block, as in a key file's JSON value.
            let mut framed = b"{\"private_key\": \"".to_vec();
            framed.extend(pem.iter().flat_map(|byte| {
                if *byte == b'\n' {
                    vec![b'\r', b'\n']
                } else {
                    vec![*byte]
                }
            }));
            framed.extend_from_slice(b"\"}");
            assert_eq!(pkcs8_from_pem(&framed).unwrap(), der, "{length}");
        }
    }

    /// A PEM block whose body is `body`.
    fn block(body: &str) -> Vec<u8> {
        format!("{PEM_BEGIN}\n{body}\n{PEM_END}\n").into_bytes()
    }

    #[test]
    fn text_that_is_not_one_pkcs8_pem_block_is_refused_without_saying_what_it_held() {
        covers!("CON-010");
        let refused = |text: &[u8]| {
            let error = pkcs8_from_pem(text).unwrap_err();
            assert_eq!(error.code().as_str(), "signer.key_not_accepted");
            assert_eq!(error.category(), Category::InvalidInput);
            assert!(!format!("{error:?}").contains("QUJD"), "{error:?}");
        };
        refused(b"");
        refused(b"QUJD");
        refused(
            format!(
                "{}\nQUJD\n-----END RSA PRIVATE KEY-----\n",
                concat!("-----", "BEGIN RSA PRIVATE KEY-----")
            )
            .as_bytes(),
        );
        refused(format!("{PEM_BEGIN}\nQUJD\n").as_bytes());
        refused(&block(""));
        refused(&block("QU*D"));
        refused(&block("QUJ"));
        refused(&block("QQ==QUJD"));
        refused(&block("Q==="));
    }

    #[test]
    fn only_an_https_address_is_handed_to_the_browser() {
        covers!("SEC-011");
        assert!(openable(&Url::parse("https://console.firebase.google.com/").unwrap()).is_ok());
        for refused in [
            "http://example.com/",
            "javascript:alert(1)",
            "data:text/html,hello",
            "file:///C:/Windows/win.ini",
            "blob:https://example.com/0",
            "ftp://example.com/",
        ] {
            let error = openable(&Url::parse(refused).unwrap()).unwrap_err();
            assert_eq!(error.code().as_str(), "opener.scheme_refused", "{refused}");
            assert_eq!(error.category(), Category::InvalidInput);
        }
    }
}
