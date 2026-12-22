//! The web vault's stored form, as plain data (SEC-078, SEC-129, SEC-130, ADR-0018): the
//! `passphrase` record and its reader, the bounds of the stored cost, the rule a passphrase
//! follows, the names kept in the object store `keys`, the additional data that binds a wrapped
//! key to its name, and every error code of the vault.
//!
//! It is here, and not in the web adapter, because three crates read it and only this one is
//! below all of them: the web adapter, which keeps the record and derives the key
//! (`firecraft-platform-web`); the in-memory vault of the fakes; and the fuzz harness of the
//! record's reader in the test kit (SEC-061), which reads bytes anything on the origin could have
//! written. The port's operations are in
//! [`Vault`]. Nothing here derives, wraps or holds a key: the derivation (Argon2id) is the web
//! adapter's, and wrapping is WebCrypto's.

use firecraft_model::json::{self, Limits};
use firecraft_model::{Category, Error, ErrorCode, error_code, text};

mod operations;

pub use operations::{PendingVault, Unlocking, Vault, VaultState};

/// The name of the `passphrase` record in the object store `keys` (SEC-078, ADR-0018 decision 2).
pub const PASSPHRASE_RECORD: &str = "passphrase";

/// The prefix of the name under which a saved service account key is kept in `keys`:
/// `signer/<credential id>` (SEC-078, ADR-0018 decision 4).
pub const SIGNER_PREFIX: &str = "signer/";

/// The ASCII label that begins the additional data of a wrapped key (ADR-0018 decision 3): 24
/// bytes, so the first length of that additional data is 24, which the first length of a record's
/// associated data (always 1, LOC-011) can never be.
pub const WRAP_LABEL: &str = "firecraft/v1/wrapped-key";

/// The `formatVersion` of the `passphrase` record this build reads and writes.
pub const FORMAT_VERSION: u64 = 1;

/// The `kdf` of the `passphrase` record: Argon2id (RFC 9106).
pub const KDF: &str = "argon2id";

/// The `version` of the `passphrase` record: Argon2 version 0x13.
pub const ARGON2_VERSION: u32 = 19;

/// The length of the salt in bytes (SEC-078).
pub const SALT_LEN: usize = 16;

/// The length of the derived key in bytes (SEC-078).
pub const DERIVED_KEY_LEN: usize = 32;

/// The length of a wrapped key's IV in bytes (ADR-0018 decision 3).
pub const IV_LEN: usize = 12;

/// The length of the tag of AES-GCM in bytes.
pub const TAG_LEN: usize = 16;

/// The length of a wrapped 256-bit key as kept in `keys`: the IV, then the 32 bytes of the key
/// encrypted, then the tag (ADR-0018 decision 3).
pub const WRAPPED_KEY_LEN: usize = 60;

/// The fewest Unicode scalar values a passphrase has after normalization to NFC (SEC-078).
pub const MIN_SCALAR_VALUES: usize = 12;

/// The most the saved records may total for a passphrase to be set, in bytes, measured as
/// **Settings → Data** measures them (SEC-130, ADR-0017 decision 5).
pub const MAX_STORE_BYTES: u64 = 33_554_432;

/// The largest `passphrase` record read, in bytes: the record of the build's form is about 140
/// bytes; anything far larger is not of this form, and is refused before it is parsed.
pub const MAX_RECORD_BYTES: usize = 1024;

/// The `passphrase` record is not exactly of its form (SEC-078).
pub const RECORD_UNREADABLE: ErrorCode = error_code!("vault.passphrase.record_unreadable");
/// The stored cost is below the build's least (SEC-078).
pub const COST_TOO_LOW: ErrorCode = error_code!("vault.passphrase.cost_too_low");
/// The stored cost is above what any build sets (SEC-078, ADR-0018 decision 1).
pub const COST_TOO_HIGH: ErrorCode = error_code!("vault.passphrase.cost_too_high");
/// The passphrase has fewer than [`MIN_SCALAR_VALUES`] scalar values after NFC (SEC-078).
pub const TOO_SHORT: ErrorCode = error_code!("vault.passphrase.too_short");
/// The derivation failed, for lack of memory or for another reason; nothing changed (SEC-129).
pub const DERIVATION_FAILED: ErrorCode = error_code!("vault.passphrase.derivation_failed");
/// The passphrase does not unwrap the index key (SEC-078, SEC-129).
pub const WRONG: ErrorCode = error_code!("vault.passphrase.wrong");
/// A change that needs a new key was not given the passphrase; nothing changed (SEC-078).
pub const REQUIRED: ErrorCode = error_code!("vault.passphrase.required");
/// The saved records total more than [`MAX_STORE_BYTES`] (SEC-130).
pub const STORE_TOO_LARGE: ErrorCode = error_code!("vault.passphrase.store_too_large");
/// A record is set aside, a family refused, or a family has a `next` record (SEC-130).
pub const STORE_NOT_CLEAN: ErrorCode = error_code!("vault.passphrase.store_not_clean");
/// Setting or removing is refused while the copy kept before a migration exists (SEC-130).
pub const PREMIGRATION_COPY: ErrorCode = error_code!("vault.passphrase.premigration_copy");
/// The vault is locked: a passphrase is set and this tab has not been given it, so nothing of
/// the store is read or written (SEC-129). One code, so that the interface can turn every
/// refusal of a locked engine into the unlock screen.
pub const LOCKED: ErrorCode = error_code!("vault.locked");
/// The store is under keys this tab does not hold, because another tab set the passphrase, or
/// removed the one this tab was locked by: this tab reads and writes nothing more, and asks to be
/// loaded again (SEC-130).
pub const KEYS_CHANGED: ErrorCode = error_code!("vault.keys_changed");
/// No passphrase is set, and the operation needs one.
pub const NOT_SET: ErrorCode = error_code!("vault.passphrase.not_set");
/// A passphrase is set already: it is changed, not set again.
pub const ALREADY_SET: ErrorCode = error_code!("vault.passphrase.already_set");
/// The page is not at the root of its origin, where nothing that others on the origin could use
/// is saved, read or deleted: a credential is not saved there, and none that the app at the root
/// saved is used or removed (SEC-079).
pub const NOT_AT_ROOT: ErrorCode = error_code!("vault.not_at_root");
/// This platform has no passphrase (ARC-022): desktop, until SEC-004.
pub const UNSUPPORTED: ErrorCode = error_code!("vault.unsupported");

/// The error of [`RECORD_UNREADABLE`].
#[must_use]
pub const fn record_unreadable() -> Error {
    Error::new(Category::InvalidInput, RECORD_UNREADABLE)
}

/// The error of [`COST_TOO_LOW`].
#[must_use]
pub const fn cost_too_low() -> Error {
    Error::new(Category::InvalidInput, COST_TOO_LOW)
}

/// The error of [`COST_TOO_HIGH`].
#[must_use]
pub const fn cost_too_high() -> Error {
    Error::new(Category::InvalidInput, COST_TOO_HIGH)
}

/// The error of [`TOO_SHORT`].
#[must_use]
pub const fn too_short() -> Error {
    Error::new(Category::InvalidInput, TOO_SHORT)
}

/// The error of [`DERIVATION_FAILED`].
#[must_use]
pub const fn derivation_failed() -> Error {
    Error::new(Category::Internal, DERIVATION_FAILED)
}

/// The error of [`WRONG`].
#[must_use]
pub const fn wrong() -> Error {
    Error::new(Category::Auth, WRONG)
}

/// The error of [`REQUIRED`].
#[must_use]
pub const fn required() -> Error {
    Error::new(Category::Cancelled, REQUIRED)
}

/// The error of [`STORE_TOO_LARGE`], with the total that was measured.
#[must_use]
pub fn store_too_large(bytes: u64) -> Error {
    Error::new(Category::InvalidInput, STORE_TOO_LARGE)
        .with_fact(text!("bytes"), bytes)
        .with_fact(text!("limit"), MAX_STORE_BYTES)
}

/// Why the store is not clean enough for a passphrase to be set (SEC-130), each with what the
/// user can do about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotClean {
    /// A record is set aside as unreadable (LOC-015): delete it under **Settings → Data**.
    Unreadable,
    /// A family is refused as newer or unknown (LOC-023): open the store with the build that
    /// wrote it.
    Refused,
    /// A family has a `next` record (LOC-021): let the migration or rewrite finish.
    Migrating,
}

impl NotClean {
    /// The token of the reason, as the error's fact `reason` carries it.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Unreadable => "unreadable",
            Self::Refused => "refused",
            Self::Migrating => "migrating",
        }
    }
}

/// The error of [`STORE_NOT_CLEAN`] for `reason`, which its fact `reason` names
/// ([`NotClean::token`]) so that the message can say what to do.
#[must_use]
pub fn store_not_clean(reason: NotClean) -> Error {
    let token = match reason {
        NotClean::Unreadable => text!("unreadable"),
        NotClean::Refused => text!("refused"),
        NotClean::Migrating => text!("migrating"),
    };
    Error::new(Category::Conflict, STORE_NOT_CLEAN).with_fact(text!("reason"), token)
}

/// The error of [`PREMIGRATION_COPY`].
#[must_use]
pub const fn premigration_copy() -> Error {
    Error::new(Category::Conflict, PREMIGRATION_COPY)
}

/// The error of [`LOCKED`].
#[must_use]
pub const fn locked() -> Error {
    Error::new(Category::Permission, LOCKED)
}

/// The error of [`KEYS_CHANGED`].
#[must_use]
pub const fn keys_changed() -> Error {
    Error::new(Category::Conflict, KEYS_CHANGED)
}

/// The error of [`NOT_SET`].
#[must_use]
pub const fn not_set() -> Error {
    Error::new(Category::InvalidInput, NOT_SET)
}

/// The error of [`ALREADY_SET`].
#[must_use]
pub const fn already_set() -> Error {
    Error::new(Category::Conflict, ALREADY_SET)
}

/// The error of [`NOT_AT_ROOT`].
#[must_use]
pub const fn not_at_root() -> Error {
    Error::new(Category::Unsupported, NOT_AT_ROOT)
}

/// The error of [`UNSUPPORTED`].
#[must_use]
pub const fn unsupported() -> Error {
    Error::new(Category::Unsupported, UNSUPPORTED)
}

/// The cost of the derivation, as the `passphrase` record keeps it (SEC-078, ADR-0018 decision
/// 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cost {
    /// Memory, in KiB.
    pub memory_kib: u32,
    /// Passes over the memory.
    pub passes: u32,
    /// Lanes; always 1, since a page derives on one thread (KC-410).
    pub lanes: u32,
}

impl Cost {
    /// The cost every passphrase is set and changed with: 64 MiB, 3 passes, one lane.
    pub const BUILD: Self = Self {
        memory_kib: 65_536,
        passes: 3,
        lanes: 1,
    };
    /// The least memory a stored cost may name, in KiB.
    pub const MIN_MEMORY_KIB: u32 = 65_536;
    /// The most memory a stored cost may name, in KiB.
    pub const MAX_MEMORY_KIB: u32 = 262_144;
    /// The fewest passes a stored cost may name.
    pub const MIN_PASSES: u32 = 3;
    /// The most passes a stored cost may name.
    pub const MAX_PASSES: u32 = 12;

    /// Checks the bounds of a stored cost before anything is derived (SEC-078): memory before
    /// passes, and for each the low bound before the high, so a cost that breaks two bounds is
    /// refused by the first of them in that order.
    ///
    /// # Errors
    ///
    /// [`COST_TOO_LOW`] or [`COST_TOO_HIGH`].
    pub const fn check(self) -> Result<(), Error> {
        if self.memory_kib < Self::MIN_MEMORY_KIB {
            return Err(cost_too_low());
        }
        if self.memory_kib > Self::MAX_MEMORY_KIB {
            return Err(cost_too_high());
        }
        if self.passes < Self::MIN_PASSES {
            return Err(cost_too_low());
        }
        if self.passes > Self::MAX_PASSES {
            return Err(cost_too_high());
        }
        Ok(())
    }
}

/// The `passphrase` record: the cost and the salt of the derivation, kept unsealed in `keys`,
/// since nothing can be opened before it is read (SEC-078, ADR-0018 decision 2). Neither is a
/// secret: the cost is the build's, and a salt only keeps two derivations apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PassphraseRecord {
    /// The cost.
    pub cost: Cost,
    /// The salt, 16 bytes from the `Random` port, new at every set and change.
    pub salt: [u8; SALT_LEN],
}

/// The members of the record, in the order the build writes them.
const MEMBERS: [&str; 7] = [
    "formatVersion",
    "kdf",
    "version",
    "memoryKiB",
    "passes",
    "lanes",
    "salt",
];

impl PassphraseRecord {
    /// The record of a passphrase set or changed by this build, with `salt`.
    #[must_use]
    pub const fn new(salt: [u8; SALT_LEN]) -> Self {
        Self {
            cost: Cost::BUILD,
            salt,
        }
    }

    /// The record's text, exactly as SEC-078 writes it:
    /// `{"formatVersion": 1, "kdf": "argon2id", "version": 19, "memoryKiB": <n>, "passes": <n>,
    /// "lanes": <n>, "salt": "<s>"}`, kept as its UTF-8 bytes.
    #[must_use]
    pub fn text(&self) -> String {
        format!(
            "{{\"formatVersion\": {FORMAT_VERSION}, \"kdf\": \"{KDF}\", \"version\": \
             {ARGON2_VERSION}, \"memoryKiB\": {}, \"passes\": {}, \"lanes\": {}, \"salt\": \
             \"{}\"}}",
            self.cost.memory_kib,
            self.cost.passes,
            self.cost.lanes,
            base64url(&self.salt)
        )
    }

    /// Reads a record kept in `keys` and checks its cost, before anything is derived (SEC-078).
    /// White space and the order of members carry no meaning, as in any JSON text.
    ///
    /// # Errors
    ///
    /// [`RECORD_UNREADABLE`] for a record that is not exactly of the form of [`Self::text`]: not
    /// UTF-8 JSON, not one object, a member missing, unknown or named twice, a `formatVersion`
    /// other than 1, a `kdf` other than `argon2id`, a `version` other than 19, a number that is
    /// not a whole decimal number from 1 to 4,294,967,295, `lanes` other than 1, or a salt that
    /// is not 16 bytes as base64url without padding. Then [`Cost::check`]'s errors.
    pub fn read(bytes: &[u8]) -> Result<Self, Error> {
        let record = Self::read_form(bytes).ok_or_else(record_unreadable)?;
        record.cost.check()?;
        Ok(record)
    }

    /// The record if it is exactly of its form, whatever its cost.
    fn read_form(bytes: &[u8]) -> Option<Self> {
        let value = json::read(
            bytes,
            Limits {
                max_bytes: MAX_RECORD_BYTES,
                max_depth: 1,
            },
        )
        .ok()?;
        let members = value.as_object()?;
        // The reader refuses a name given twice; so seven members, each one of the seven names,
        // are exactly the seven.
        if members.len() != MEMBERS.len()
            || !members
                .iter()
                .all(|(name, _)| MEMBERS.contains(&name.as_str()))
        {
            return None;
        }
        let member = |name: &str| value.get(name);
        let number = |name: &str| -> Option<u32> {
            let number = member(name)?.as_u64()?;
            u32::try_from(number).ok().filter(|number| *number >= 1)
        };
        if member("formatVersion")?.as_u64()? != FORMAT_VERSION
            || member("kdf")?.as_str()? != KDF
            || number("version")? != ARGON2_VERSION
        {
            return None;
        }
        let cost = Cost {
            memory_kib: number("memoryKiB")?,
            passes: number("passes")?,
            lanes: number("lanes")?,
        };
        if cost.lanes != 1 {
            return None;
        }
        let salt = from_base64url(member("salt")?.as_str()?)?;
        Some(Self {
            cost,
            salt: salt.try_into().ok()?,
        })
    }
}

/// Checks the rule of SEC-078 on a passphrase already normalized to NFC: at least
/// [`MIN_SCALAR_VALUES`] Unicode scalar values. A Rust `char` is one scalar value.
///
/// # Errors
///
/// [`TOO_SHORT`].
pub fn check_passphrase(normalized: &str) -> Result<(), Error> {
    if normalized
        .chars()
        .nth(MIN_SCALAR_VALUES.saturating_sub(1))
        .is_some()
    {
        Ok(())
    } else {
        Err(too_short())
    }
}

/// The name under which the saved service account key of the credential `credential_id` is kept
/// in `keys`, `signer/<credential id>`, or `None` when the ID is not a credential's 36-character
/// text: lower-case hexadecimal digits in groups of 8, 4, 4, 4 and 12 joined by `-`.
#[must_use]
pub fn signer_key_name(credential_id: &str) -> Option<String> {
    is_credential_id(credential_id).then(|| format!("{SIGNER_PREFIX}{credential_id}"))
}

/// The credential ID that a name of [`signer_key_name`] holds, or `None` for any other name.
#[must_use]
pub fn signer_credential(name: &str) -> Option<&str> {
    name.strip_prefix(SIGNER_PREFIX)
        .filter(|id| is_credential_id(id))
}

/// Whether `id` is a credential's ID as the store writes it.
fn is_credential_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
            }
        })
}

/// One part framed as LOC-011 frames a part: its length in bytes as a 32-bit unsigned big-endian
/// integer, then the part.
fn frame(into: &mut Vec<u8>, part: &[u8]) {
    // A name kept in `keys` is a short text of the build or a credential's ID; none reaches
    // 2^32 bytes, so the saturation never changes a real input.
    let length = u32::try_from(part.len()).unwrap_or(u32::MAX);
    into.extend_from_slice(&length.to_be_bytes());
    into.extend_from_slice(part);
}

/// The additional data with which the key kept under `name` in `keys` is wrapped (ADR-0018
/// decision 3, SEC-078): [`WRAP_LABEL`] and `name`, each framed by its length, so that a wrapped
/// key moved to another name does not unwrap. The same for a saved service account key
/// (decision 4).
#[must_use]
pub fn wrapped_key_associated_data(name: &str) -> Vec<u8> {
    let mut data = Vec::with_capacity(
        8_usize
            .saturating_add(WRAP_LABEL.len())
            .saturating_add(name.len()),
    );
    frame(&mut data, WRAP_LABEL.as_bytes());
    frame(&mut data, name.as_bytes());
    data
}

/// The IV and the output of WebCrypto that a value kept in `keys` under a passphrase is made of,
/// or `None` when it is shorter than an IV and a tag: the IV comes first (ADR-0018 decisions 3
/// and 4).
#[must_use]
pub fn split_wrapped(kept: &[u8]) -> Option<(&[u8; IV_LEN], &[u8])> {
    if kept.len() < IV_LEN.saturating_add(TAG_LEN) {
        return None;
    }
    let (iv, wrapped) = kept.split_at_checked(IV_LEN)?;
    Some((iv.try_into().ok()?, wrapped))
}

/// The value kept in `keys` for `wrapped` under `iv`.
#[must_use]
pub fn join_wrapped(iv: &[u8; IV_LEN], wrapped: &[u8]) -> Vec<u8> {
    let mut kept = Vec::with_capacity(IV_LEN.saturating_add(wrapped.len()));
    kept.extend_from_slice(iv);
    kept.extend_from_slice(wrapped);
    kept
}

/// The base64url alphabet (RFC 4648 section 5).
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Where each of the four characters of a group sits in its 24 bits.
const SHIFTS: [u32; 4] = [18, 12, 6, 0];

/// `bytes` as base64url without padding (RFC 4648 section 5).
#[must_use]
pub fn base64url(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for chunk in bytes.chunks(3) {
        let mut group = [0_u8; 4];
        for (slot, byte) in group.iter_mut().skip(1).zip(chunk) {
            *slot = *byte;
        }
        let bits = u32::from_be_bytes(group);
        // One byte gives two characters, two give three, three give four.
        for shift in SHIFTS.iter().take(chunk.len().saturating_add(1)) {
            let sextet = bits.wrapping_shr(*shift) & 0x3f;
            if let Some(character) = usize::try_from(sextet)
                .ok()
                .and_then(|index| ALPHABET.get(index))
            {
                out.push(char::from(*character));
            }
        }
    }
    out
}

/// The bytes of `text` read as base64url without padding, or `None` for any text that
/// [`base64url`] would not have written: another character, padding, a length that leaves one
/// character over, or bits set beyond the last byte.
#[must_use]
pub fn from_base64url(text: &str) -> Option<Vec<u8>> {
    let sextets: Vec<u32> = text
        .bytes()
        .map(|byte| {
            ALPHABET
                .iter()
                .position(|known| *known == byte)
                .and_then(|value| u32::try_from(value).ok())
        })
        .collect::<Option<_>>()?;
    let mut out = Vec::with_capacity(sextets.len());
    for chunk in sextets.chunks(4) {
        let mut bits = 0_u32;
        for (sextet, shift) in chunk.iter().zip(SHIFTS) {
            bits |= sextet.wrapping_shl(shift);
        }
        // The bits below the last whole byte must be zero, or two texts would give one value.
        let (bytes, unused) = match chunk.len() {
            2 => (1, 0xffff),
            3 => (2, 0xff),
            4 => (3, 0),
            _ => return None,
        };
        if bits & unused != 0 {
            return None;
        }
        let [_, first, second, third] = bits.to_be_bytes();
        out.extend_from_slice([first, second, third].get(..bytes)?);
    }
    Some(out)
}

#[cfg(test)]
mod tests;
