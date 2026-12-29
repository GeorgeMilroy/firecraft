//! The texts of a connection, in the form they are kept, shown and compared in (SEC-128): its
//! name, its group, the label of a pasted token, the database opened first, the account that it
//! names and the names of its resources.
//!
//! A settings file can hold any text in their place, and so can a store that such a file was
//! imported into by an earlier version. Every record goes through [`as_kept`] where it enters the
//! engine, from a file and from the store, so that each interface, the texts that confirm, an
//! export and the CLI have the same one. The store is not written for it: a record is kept in this
//! form once something else of it changes.
//!
//! A text that the user types is refused by [`typed`] instead of being changed silently.

use firecraft_model::outside::SHOWN_CHARACTERS;
use firecraft_model::{Error, OutsideText, StaticText, must_escape, text};
use firecraft_store::records::{ConnectionRecord, Method};

use super::view::setting_refused;

/// The longest address of an account: what a mail server takes (RFC 5321, section 4.5.3.1.3, less
/// its angle brackets).
const MAX_ADDRESS_CHARACTERS: usize = 254;

/// The longest name of a resource: that of a host. A database ID, an instance's name and a
/// bucket's name are shorter.
const MAX_RESOURCE_NAME_CHARACTERS: usize = 253;

/// `text` as it is kept: with a visible mark for every character that hides or disguises, and cut
/// at 200 characters with an ellipsis (SEC-128). A text in this form stays as it is.
#[must_use]
pub fn kept(text: &str) -> String {
    OutsideText::clean(text).shown().to_owned()
}

/// `value` of the setting `setting` as the user typed it.
///
/// # Errors
///
/// [`SETTING_INVALID`](super::view::SETTING_INVALID) with the setting, when it is blank or not in
/// the form it would be kept in; for the latter the fact `rule` says why: `hidden_character`, or
/// `too_long` with the `limit`.
pub(crate) fn typed(value: String, setting: StaticText) -> Result<String, Error> {
    if value.trim().is_empty() {
        return Err(setting_refused(setting));
    }
    if value.contains(must_escape) {
        return Err(setting_refused(setting).with_fact(text!("rule"), text!("hidden_character")));
    }
    if kept(&value) != value {
        return Err(setting_refused(setting)
            .with_fact(text!("rule"), text!("too_long"))
            .with_fact(text!("limit"), SHOWN_CHARACTERS));
    }
    Ok(value)
}

/// Whether a connection of `method` names an account at all: a pasted token's is never learned
/// (CON-029), and an emulator has none (CON-032).
const fn names_account(method: Method) -> bool {
    match method {
        Method::ServiceAccountKey | Method::Gcloud | Method::GoogleSignIn => true,
        Method::PastedToken | Method::Emulator => false,
    }
}

/// Whether `text` can be the address of an account at Google, of a user or of a service account:
/// one `@`, before it the characters that an address takes without quotes (RFC 5322, section
/// 3.2.3), after it a host's. None of them is a space, a comma or a mark that would end the address
/// and begin a sentence.
fn is_address(text: &str) -> bool {
    let local = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-/=?^_`{|}~.".contains(c);
    let host = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '.');
    text.len() <= MAX_ADDRESS_CHARACTERS
        && text.split_once('@').is_some_and(|(name, domain)| {
            !name.is_empty()
                && name.chars().all(local)
                && !domain.is_empty()
                && domain.chars().all(host)
        })
}

/// Whether a file may say that the account of a connection of `method` is `principal`.
pub(crate) fn may_claim(method: Method, principal: &str) -> bool {
    names_account(method) && is_address(principal)
}

/// Whether `name` can be the name of a resource at all, whatever its kind: not empty, no longer
/// than a host, and without a space or a character that hides.
pub(crate) fn is_resource_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().nth(MAX_RESOURCE_NAME_CHARACTERS).is_none()
        && !name.chars().any(|c| c.is_whitespace() || must_escape(c))
}

/// `record` with its texts in the form they are kept.
///
/// An account that it only claims, for it never used a credential here, is forgotten when it cannot
/// be one: nothing is known of the account then (CON-101). An account that a credential named stays
/// as it is, for the tokens are compared with it (CON-021); the view shows it cleaned. A resource
/// name that names nothing is left out: no request can carry it, so its mark protects nothing.
pub(crate) fn as_kept(mut record: ConnectionRecord) -> ConnectionRecord {
    record.name = kept(&record.name);
    record.group = record.group.as_deref().map(kept);
    record.principal_label = record.principal_label.as_deref().map(kept);
    record.default_database = kept(&record.default_database);
    let never_used = record.credential.is_none() && record.last_used.is_none();
    let method = record.method;
    record.principal = record
        .principal
        .filter(|principal| names_account(method) && (!never_used || is_address(principal)));
    for resources in [&mut record.added_resources, &mut record.read_only_resources] {
        resources.retain(|resource| is_resource_name(&resource.name));
    }
    record
        .resource_set
        .retain(|entry| is_resource_name(&entry.name));
    record
}

#[cfg(test)]
mod tests;
