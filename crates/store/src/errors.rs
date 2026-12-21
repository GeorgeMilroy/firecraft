//! The errors of the store. Each has a stable code; none carries a key, a plaintext, a natural key
//! or a store key, only static text and numbers (SEC-040).

use firecraft_model::{Category, Error, ErrorCode, StaticText, error_code, text};
use firecraft_ports::KeyUnavailable;
use firecraft_ports::keys::{NO_SUCH_KEY, keychain_unavailable_cause};

/// The store exists and a key it needs does not (LOC-016, LOC-062): the keychain reports that
/// the device's key does not exist, or, while records exist, the key port answers that the key
/// of a record does not ([`firecraft_ports::keys::NO_SUCH_KEY`]). The fact `cause` is
/// `not_found`.
pub const KEY_NOT_FOUND: ErrorCode = error_code!("store.key.not_found");
/// The device's key exists, or may exist, but cannot be used: the key port reports the state
/// `Unavailable`, or answers a seal, an open or a keyed hash with
/// [`firecraft_ports::keys::KEYCHAIN_UNAVAILABLE`]. The fact `cause` says why: `denied`,
/// `locked`, `failed` or `timed_out` (LOC-016, SEC-122).
pub const KEY_UNAVAILABLE: ErrorCode = error_code!("store.key.unavailable");
/// The device's key was created but cannot be read back (LOC-062).
pub const KEY_NOT_CREATED: ErrorCode = error_code!("store.key.not_created");
/// The key that was read does not open the store's own records: a store from another device
/// (LOC-016, LOC-023).
pub const KEY_WRONG: ErrorCode = error_code!("store.key.wrong");
/// The store's format version is newer than this build's; the fact `found` gives it (LOC-023).
pub const FORMAT_NEWER: ErrorCode = error_code!("store.format.newer");
/// The store holds records but no own records, or no readable format record (LOC-023).
pub const FORMAT_UNREADABLE: ErrorCode = error_code!("store.format.unreadable");
/// The store holds own records of two meta generations (LOC-023).
pub const TWO_META_GENERATIONS: ErrorCode = error_code!("store.meta.two_generations");
/// An own record other than a pointer cannot be read, or one the format does not define exists.
pub const META_DAMAGED: ErrorCode = error_code!("store.meta.damaged");
/// The meta key cannot be replaced while a pointer record cannot be read: replacing it would
/// delete that record (LOC-015, LOC-061).
pub const META_REPLACEMENT_BLOCKED: ErrorCode = error_code!("store.meta.replacement_blocked");
/// The family is not one the store was opened with, or is declared differently.
pub const FAMILY_UNKNOWN: ErrorCode = error_code!("store.family.unknown");
/// The family is refused (LOC-023); the fact `reason` says why.
pub const FAMILY_REFUSED: ErrorCode = error_code!("store.family.refused");
/// The family's records are at an older schema version and must be migrated first (LOC-021).
pub const FAMILY_NEEDS_MIGRATION: ErrorCode = error_code!("store.family.needs_migration");
/// A migration or rewrite stopped at a record that fails authentication (LOC-021, LOC-015).
pub const MIGRATION_STOPPED: ErrorCode = error_code!("store.family.migration_stopped");
/// The record key does not fit how the family's records are found (LOC-063).
pub const WRONG_RECORD_KEY: ErrorCode = error_code!("store.record.wrong_key");
/// The stored record fails authentication or is not valid for its schema version, so it is set
/// aside and not replaced or deleted by this change (LOC-015).
pub const RECORD_UNREADABLE: ErrorCode = error_code!("store.record.unreadable");
/// The record asked to be deleted as unreadable can be read (LOC-015).
pub const RECORD_READABLE: ErrorCode = error_code!("store.record.readable");
/// Another browser tab took the store over (ARC-045).
pub const STORE_LOST: ErrorCode = error_code!("store.epoch.lost");
/// Another window took the store: taking it over kept meeting another tab's changes, through
/// every attempt and wait that opening allows (ARC-045).
pub const TAKEOVER_FAILED: ErrorCode = error_code!("store.epoch.takeover_failed");
/// [`crate::Store::write_pair`] was given one family twice.
pub const SAME_FAMILY: ErrorCode = error_code!("store.write.same_family");
/// The record a conditional write replaces is no longer the one read before: it was changed or
/// removed meanwhile, and nothing was written.
pub const RECORD_CHANGED: ErrorCode = error_code!("store.record.changed");
/// A conditional write was asked of a store fenced by its epoch, where the batch's one
/// precondition already guards against another tab (ARC-045).
pub const CONDITION_UNFENCED: ErrorCode = error_code!("store.write.condition_unfenced");
/// A count or generation number cannot grow any further.
pub const EXHAUSTED: ErrorCode = error_code!("store.count.exhausted");
/// The copy kept before a migration could not be deleted, so the deletion that was to take it
/// with it was not made (LOC-073); the fact `cause` names the adapter's code.
pub const PREMIGRATION_NOT_REMOVED: ErrorCode = error_code!("store.premigration.not_removed");
/// A natural key whose part is too long to be framed (spec 004, section 2).
pub const KEY_TOO_LONG: ErrorCode = error_code!("store.record.key_too_long");
/// An adapter returned something its port does not allow, such as a sealed value of the wrong
/// length.
pub const ADAPTER_CONTRACT: ErrorCode = error_code!("store.adapter.contract");

pub fn error(category: Category, code: ErrorCode) -> Error {
    Error::new(category, code)
}

pub fn key_unavailable(cause: KeyUnavailable) -> Error {
    let cause: StaticText = match cause {
        KeyUnavailable::Denied => text!("denied"),
        KeyUnavailable::Locked => text!("locked"),
        KeyUnavailable::Failed => text!("failed"),
        KeyUnavailable::TimedOut => text!("timed_out"),
    };
    Error::new(Category::Permission, KEY_UNAVAILABLE).with_fact(text!("cause"), cause)
}

/// The saved data cannot be read because a key it needs does not exist (LOC-016, LOC-062).
pub fn key_not_found() -> Error {
    Error::new(Category::NotFound, KEY_NOT_FOUND).with_fact(text!("cause"), text!("not_found"))
}

/// `error`, or the outcome LOC-016 asks for when the key port answered that a key does not exist
/// ([`key_not_found`]) or that the keychain cannot be used now ([`key_unavailable`], with the
/// cause the adapter gave): the store names both itself, never passing the adapter's code on.
pub fn unusable_key_or(error: Error) -> Error {
    if error.code() == NO_SUCH_KEY {
        key_not_found()
    } else if let Some(cause) = keychain_unavailable_cause(&error) {
        key_unavailable(cause)
    } else {
        error
    }
}

pub fn exhausted() -> Error {
    Error::new(Category::Internal, EXHAUSTED)
}

pub fn adapter_contract() -> Error {
    Error::new(Category::Internal, ADAPTER_CONTRACT)
}

pub fn damaged() -> Error {
    Error::new(Category::Internal, META_DAMAGED)
}

pub fn format_unreadable() -> Error {
    Error::new(Category::Internal, FORMAT_UNREADABLE)
}

pub fn unreadable() -> Error {
    Error::new(Category::Conflict, RECORD_UNREADABLE)
}
