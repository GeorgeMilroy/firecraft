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

use firecraft_model::outside::{MARK, SHOWN_CHARACTERS};
use firecraft_model::{Error, OutsideText, StaticText, must_escape, text};
use firecraft_store::records::{ConnectionRecord, DEFAULT_DATABASE, Method};

use super::view::setting_refused;
use marks::Joined;

mod marks;

/// The longest address of an account: what a mail server takes (RFC 5321, section 4.5.3.1.3, less
/// its angle brackets).
const MAX_ADDRESS_CHARACTERS: usize = 254;

/// The longest name of a resource: that of a host. A database ID, an instance's name and a
/// bucket's name are shorter.
const MAX_RESOURCE_NAME_CHARACTERS: usize = 253;

/// The most marks that one character takes in a text of a connection. A line is only broken between
/// characters, each with all its marks, so a long run of them would leave the place of the text.
/// The most that the writing of a language needs is about five, on a Hebrew letter with its points
/// and its accent.
const MAX_MARKS: usize = 8;

/// Whether a character of `text` has more marks than [`MAX_MARKS`].
fn has_many_marks(text: &str) -> bool {
    let mut joined = Joined::default();
    text.chars().any(|c| joined.with(c) > MAX_MARKS)
}

/// Whether `c` is a letter or a sign that draws nothing but takes a place, as a space does, though
/// Unicode does not call it white space: the fillers of Hangul, the empty pattern of Braille and
/// the empty notehead. With them two unassigned code points that the interface font of Windows
/// draws as an empty place, and those that Unicode reserves for characters to be ignored where they
/// are drawn. No text has a use for any of these.
const fn is_blank_sign(c: char) -> bool {
    matches!(
        c,
        '\u{115F}'
            | '\u{1160}'
            | '\u{1CBB}'..='\u{1CBC}'
            | '\u{2065}'
            | '\u{2800}'
            | '\u{3164}'
            | '\u{FFA0}'
            | '\u{FFF0}'..='\u{FFF8}'
            | '\u{1D159}'
            | '\u{E0000}'
            | '\u{E0002}'..='\u{E001F}'
            | '\u{E0080}'..='\u{E00FF}'
            | '\u{E01F0}'..='\u{E0FFF}'
    )
}

/// Whether `c` is a mark that draws nothing of its own and only belongs to the character before
/// it: the joiner of graphemes, the inherent vowels of Khmer, the filler of Khitan and the
/// selectors of a variation, one of which many emoji have.
const fn is_silent_mark(c: char) -> bool {
    matches!(
        c,
        '\u{34F}'
            | '\u{17B4}'..='\u{17B5}'
            | '\u{180B}'..='\u{180D}'
            | '\u{180F}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{16FE4}'
            | '\u{E0100}'..='\u{E01EF}'
    )
}

/// Whether `c` is white space that does not end a line: a space of any width.
fn is_space(c: char) -> bool {
    c.is_whitespace() && !must_escape(c)
}

/// Whether `text` holds a silent mark that has nothing to belong to: at its start or after a
/// space. There it would only keep two spaces from being one.
fn has_lone_mark(text: &str) -> bool {
    let mut alone = true;
    text.chars().any(|c| {
        let lone = alone && is_silent_mark(c);
        alone = is_space(c);
        lone
    })
}

/// `text` as it is kept: with a visible mark for every character that hides or disguises or that
/// draws nothing, and one for what follows the eighth mark on one character, one ordinary space for
/// spaces that follow each other or are of another width, and cut at 200 characters with an ellipsis (SEC-128). So a text cannot push a part of itself to a
/// line of its own with what nobody sees. A text in this form stays as it is.
#[must_use]
pub fn kept(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    // Those on the character before.
    let mut joined = Joined::default();
    for c in text.chars() {
        // Nothing a silent mark could belong to stands before it.
        let alone = shown.is_empty() || shown.ends_with(' ');
        let is_lone = alone && is_silent_mark(c);
        if is_lone {
            joined.replaced();
        } else {
            let marks = joined.with(c);
            if marks > MAX_MARKS {
                if marks == MAX_MARKS.saturating_add(1) {
                    shown.push(MARK);
                }
                continue;
            }
        }
        if is_space(c) {
            if !shown.ends_with(' ') {
                shown.push(' ');
            }
        } else if is_blank_sign(c) || is_lone {
            shown.push(MARK);
        } else {
            shown.push(c);
        }
    }
    OutsideText::clean(&shown).shown().to_owned()
}

/// `value` of the setting `setting` as the user typed it.
///
/// # Errors
///
/// [`SETTING_INVALID`](super::view::SETTING_INVALID) with the setting, when it is blank or not in
/// the form it would be kept in; for the latter the fact `rule` says why: `hidden_character`,
/// `spaces` for spaces that follow each other or are no ordinary ones, `marks` with the `limit` of
/// those on one character, or `too_long` with the `limit`.
pub(crate) fn typed(value: String, setting: StaticText) -> Result<String, Error> {
    if value.trim().is_empty() {
        return Err(setting_refused(setting));
    }
    if value.contains(|c| must_escape(c) || is_blank_sign(c)) || has_lone_mark(&value) {
        return Err(setting_refused(setting).with_fact(text!("rule"), text!("hidden_character")));
    }
    let is_odd = |c: char| is_space(c) && c != ' ';
    if value.contains("  ") || value.contains(is_odd) {
        return Err(setting_refused(setting).with_fact(text!("rule"), text!("spaces")));
    }
    if has_many_marks(&value) {
        return Err(setting_refused(setting)
            .with_fact(text!("rule"), text!("marks"))
            .with_fact(text!("limit"), MAX_MARKS));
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

/// Why no resource, whatever its kind, can have the name `name`: the rule it breaks, and the limit
/// of that rule when it has one; `None` when one can. A name is not empty, is no longer than a host,
/// and has no space, no character that hides or draws nothing, wherever it stands, and no run of
/// marks on one character: two names that differ would look alike.
pub(crate) fn resource_name_fault(name: &str) -> Option<(StaticText, Option<usize>)> {
    if name.is_empty() {
        Some((text!("empty"), None))
    } else if name.contains(|c| must_escape(c) || is_blank_sign(c) || is_silent_mark(c)) {
        Some((text!("hidden_character"), None))
    } else if name.contains(char::is_whitespace) {
        Some((text!("spaces"), None))
    } else if has_many_marks(name) {
        Some((text!("marks"), Some(MAX_MARKS)))
    } else if name.chars().nth(MAX_RESOURCE_NAME_CHARACTERS).is_some() {
        Some((text!("too_long"), Some(MAX_RESOURCE_NAME_CHARACTERS)))
    } else {
        None
    }
}

/// Whether `name` can be the name of a resource at all, whatever its kind.
pub(crate) fn is_resource_name(name: &str) -> bool {
    resource_name_fault(name).is_none()
}

/// The name `name` of a resource as it is shown and asked for: as it is, or in the cleaned form
/// when no resource can have it (SEC-128). There a mark that draws nothing is visible after another
/// character too, where [`kept`] leaves it: the name would look like that of another resource.
pub(crate) fn resource_shown(name: &str) -> String {
    if is_resource_name(name) {
        name.to_owned()
    } else {
        kept_name(name)
    }
}

/// `name` as [`kept`] gives it, with a visible mark for every character that draws nothing,
/// wherever it stands: so it does not look like another name.
fn kept_name(name: &str) -> String {
    kept(&name.replace(is_silent_mark, MARK.encode_utf8(&mut [0; 4])))
}

/// `id`, that of the database opened first, as [`kept_name`] gives it, without the spaces around
/// it, which nobody sees and the settings do not take: so it is the one that they show. What is
/// blank names none, and is the one that every project may have.
fn kept_database(id: &str) -> String {
    match id.trim_matches(is_space) {
        "" => DEFAULT_DATABASE.to_owned(),
        id => kept_name(id),
    }
}

/// `record` with its texts in the form they are kept.
///
/// An account that it only claims, for it never used a credential here, is forgotten when it cannot
/// be one: nothing is known of the account then (CON-101). An account that a credential named stays
/// as it is, for the tokens are compared with it (CON-021); the view shows it cleaned.
///
/// A resource whose name is refused today is left out of those that were added by hand and of the
/// resource set, where it only gives access. Its read-only mark stays, for an earlier version took
/// such a name, and a request for a bucket can carry it: the mark still protects it (SEC-110). It
/// is shown cleaned, and can be taken away.
pub(crate) fn as_kept(mut record: ConnectionRecord) -> ConnectionRecord {
    record.name = kept(&record.name);
    record.group = record.group.as_deref().map(kept);
    record.principal_label = record.principal_label.as_deref().map(kept);
    record.default_database = kept_database(&record.default_database);
    let never_used = record.credential.is_none() && record.last_used.is_none();
    let method = record.method;
    record.principal = record
        .principal
        .filter(|principal| names_account(method) && (!never_used || is_address(principal)));
    record
        .added_resources
        .retain(|resource| is_resource_name(&resource.name));
    record
        .resource_set
        .retain(|entry| is_resource_name(&entry.name));
    record
}

#[cfg(test)]
mod tests;
