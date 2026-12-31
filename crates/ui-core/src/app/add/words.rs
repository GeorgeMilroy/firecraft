//! What Add connection says: why a key file or a token was refused (CON-010), the notices the
//! engine returns with a new connection (SEC-013, SEC-033, SEC-076, CON-027, CON-029), and why
//! the store keeps a connection from being added.
//!
//! A refusal names the one problem, the field and the place in the file where the engine gives
//! them, and never anything of the file's content: the engine's error holds none (CON-010), and
//! the file's name is the only part of the file these sentences show.

use firecraft_engine::StoreState;
use firecraft_engine::commands::connections::Notice;
use firecraft_engine::commands::connections::edit::NotGiven;
use firecraft_engine::connections::google::{NO_SUCH_ACCOUNT, SIGNING_OUT};
use firecraft_engine::connections::view::{ConnectionView, HAS_CREDENTIAL, SETTING_INVALID, Tag};
use firecraft_i18n::tr;
use firecraft_model::firestore::DatabaseIdRule;
use firecraft_model::{Error, FactValue};
use firecraft_ports::PlatformKind;

use crate::app::{stored, view};
use crate::status::Environment;
use crate::wire;

/// A number fact of `error`, in digits, or "unknown".
fn number(error: &Error, fact: &str) -> Option<String> {
    match error.fact(fact)? {
        FactValue::Unsigned(value) => Some(value.to_string()),
        other => Some(other.to_string()),
    }
}

/// A text fact of `error`.
fn text<'a>(error: &'a Error, fact: &str) -> Option<&'a str> {
    error.fact(fact).and_then(|value| value.as_text())
}

/// Why no database can have the ID that was typed, as a part of a sentence; `None` when `rule` is
/// not one of a database's ID.
fn database_refusal(rule: &str) -> Option<String> {
    let is = |of: DatabaseIdRule| of.name().as_str() == rule;
    if is(DatabaseIdRule::Length) {
        Some(tr!("a database ID has 4 to 63 characters"))
    } else if is(DatabaseIdRule::Character) {
        Some(tr!(
            "a database ID holds only lower-case letters, digits and hyphens, or is (default)"
        ))
    } else if is(DatabaseIdRule::Start) {
        Some(tr!("a database ID begins with a letter"))
    } else if is(DatabaseIdRule::End) {
        Some(tr!("a database ID ends with a letter or a digit"))
    } else if is(DatabaseIdRule::Uuid) {
        Some(tr!("a database ID may not have the shape of a UUID"))
    } else {
        None
    }
}

/// Why the engine refused a name, a group, a label or a database as it was typed (SEC-128), as a
/// part of a sentence; `None` for any other refusal.
#[must_use]
pub fn text_refusal(error: &Error) -> Option<String> {
    let rule = text(error, wire!("rule")).filter(|_| error.code() == SETTING_INVALID)?;
    if let Some(refused) = database_refusal(rule) {
        return Some(refused);
    }
    let what = text(error, wire!("setting"))?;
    let what = if what == wire!("name") {
        tr!("the name")
    } else if what == wire!("group") {
        tr!("the name of the group")
    } else if what == wire!("default_database") {
        tr!("the database")
    } else {
        tr!("the label")
    };
    if rule == wire!("hidden_character") {
        Some(tr!(
            "{text} holds a line break or another character that cannot be seen",
            text = what
        ))
    } else if rule == wire!("spaces") {
        Some(tr!(
            "{text} holds several spaces in a row, or a space that is not an ordinary one",
            text = what
        ))
    } else if rule == wire!("marks") {
        Some(tr!(
            "{text} holds a letter with more than {limit} accents or other marks on it",
            text = what,
            limit = number(error, wire!("limit"))?
        ))
    } else if rule == wire!("too_long") {
        Some(tr!(
            "{text} is longer than {limit} characters",
            text = what,
            limit = number(error, wire!("limit"))?
        ))
    } else {
        None
    }
}

/// What failed, as a part of a sentence: the text that was refused, or the category and the code of
/// a failure that has no words of its own.
pub fn failure(error: &Error) -> String {
    if let Some(refused) = text_refusal(error) {
        return refused;
    }
    tr!(
        "{problem}, code {code}",
        problem = view::category_name(error.category()).to_lowercase(),
        code = error.code().as_str()
    )
}

/// Why the connection `view` was not given the Google account `address`, with which its test reached
/// no service (CON-101); what each service answered is told beside it.
pub fn not_given(reason: NotGiven, address: &str, view: &ConnectionView) -> String {
    let project = view.project_id.as_str();
    let why = match reason {
        NotGiven::ProjectUnknown => tr!(
            "Google does not know the project {project} for {address}.",
            project = project,
            address = address
        ),
        NotGiven::NotGranted => tr!(
            "{address} has granted FireCraft none of the project's services. Sign in with it again \
             and choose the services.",
            address = address
        ),
        NotGiven::Refused => tr!(
            "Google refused {address} every service of the project {project}. What each one needs \
             is below.",
            address = address,
            project = project
        ),
        NotGiven::SignInEnded => tr!(
            "FireCraft can no longer use the sign-in of {address}, so no service could be tested. \
             Sign in with this account again.",
            address = address
        ),
        NotGiven::ClientRefused => tr!(
            "Google refused the OAuth client of {address}, or the client is no longer on this \
             device. Supply the client again, here or at the account on Home.",
            address = address
        ),
        NotGiven::Failed => tr!(
            "The project {project} could not be reached with {address}.",
            project = project,
            address = address
        ),
    };
    as_it_was(&why, view)
}

fn as_it_was(why: &str, view: &ConnectionView) -> String {
    tr!(
        "{why} The connection {name} was left as it is.",
        why = why,
        name = view.name.as_str()
    )
}

/// Why the connection `view` was not given the Google account `address`, in full; `None` for an
/// `error` that is not about the account (CON-101, LOC-041).
pub fn account_refusal(error: &Error, address: &str, view: &ConnectionView) -> Option<String> {
    let code = error.code();
    let why = if code == HAS_CREDENTIAL {
        tr!("The connection has a Google account by now.")
    } else if code == NO_SUCH_ACCOUNT {
        tr!(
            "{address} is not signed in here any more.",
            address = address
        )
    } else if code == SIGNING_OUT {
        tr!("{address} is being signed out.", address = address)
    } else {
        return None;
    };
    Some(as_it_was(&why, view))
}

/// Why the key in `source` (a file's name, or the pasted text) was not used (CON-010).
pub fn key_refusal(error: &Error, source: &str) -> String {
    let code = error.code().as_str();
    let place = match (number(error, wire!("line")), number(error, wire!("column"))) {
        (Some(line), Some(column)) => Some(tr!(
            "The problem is at line {line}, column {column}.",
            line = line,
            column = column
        )),
        _ => None,
    };
    let field = text(error, wire!("field")).unwrap_or_default();
    let reason = if code == wire!("auth.key_file.too_large") {
        tr!(
            "it is larger than {limit} bytes, the most a key file may be.",
            limit = number(error, wire!("limit_bytes")).unwrap_or_default()
        )
    } else if code == wire!("auth.key_file.too_deep") {
        tr!(
            "it nests deeper than {limit} levels, the most a key file may.",
            limit = number(error, wire!("limit_depth")).unwrap_or_default()
        )
    } else if code == wire!("auth.key_file.not_json") {
        tr!("it is not JSON, or it names a member twice.")
    } else if code == wire!("auth.key_file.not_service_account") {
        tr!("its field “type” is not “service_account”, so it is not a service account key.")
    } else if code == wire!("auth.key_file.field_missing") {
        tr!(
            "its field “{field}” is missing, empty or not text.",
            field = field
        )
    } else if code == wire!("auth.key_file.key_not_accepted") {
        tr!(
            "its field “{field}” is not an RSA private key of {min} to {max} bits in PKCS #8 PEM \
             form.",
            field = field,
            min = number(error, wire!("min_bits")).unwrap_or_default(),
            max = number(error, wire!("max_bits")).unwrap_or_default()
        )
    } else {
        tr!("{failure}.", failure = failure(error))
    };
    let sentence = tr!(
        "{source} was not used: {reason}",
        source = source,
        reason = reason
    );
    match place {
        Some(place) => tr!("{sentence} {place}", sentence = sentence, place = place),
        None => sentence,
    }
}

/// Why a pasted token was not used (CON-026).
pub fn token_refusal(error: &Error) -> String {
    if error.code().as_str() != wire!("auth.pasted_token.refused") {
        return tr!(
            "The token was not used: {failure}.",
            failure = failure(error)
        );
    }
    let reason = text(error, wire!("reason")).unwrap_or_default();
    if reason == wire!("empty") {
        tr!("The token was not used: nothing was pasted.")
    } else if reason == wire!("too_long") {
        tr!(
            "The token was not used: it is longer than {limit} bytes, the most an access token \
             may be.",
            limit = number(error, wire!("limit_bytes")).unwrap_or_default()
        )
    } else {
        tr!(
            "The token was not used: it does not have the form of an access token. Paste the \
             token alone, without quotes or other words."
        )
    }
}

/// What the engine asks the interface to tell the user beside a new connection.
pub fn notice(notice: Notice) -> String {
    match notice {
        Notice::KeyIsLongLived => long_lived(),
        Notice::ClearClipboard => tr!(
            "The key you pasted is still in the clipboard, and in its history where your system \
             keeps one."
        ),
        Notice::KeptForSessionOnly => tr!(
            "The key is kept for this session only: after the page is reloaded, the connection \
             asks for it again."
        ),
        Notice::TokenInMemoryOnly => tr!(
            "The token is kept in memory only and never saved. When Google stops accepting it, \
             the connection asks you for the next one."
        ),
        Notice::ReadOnlyByEngineAlone => read_only_by_engine(),
    }
}

/// The warning of SEC-013.
pub fn long_lived() -> String {
    tr!(
        "A service account key is long-lived and powerful: whoever holds the file can act as the \
         service account until the key is deleted. Give the account the least-privileged role \
         it needs, and where you can, use the Google Cloud CLI sign-in, a Google account or a \
         temporary access token instead."
    )
}

/// That read-only is enforced by the engine alone (SEC-008, CON-029).
pub fn read_only_by_engine() -> String {
    tr!(
        "With a pasted token, read-only is enforced by FireCraft alone: the token itself still \
         allows writing."
    )
}

/// That Security Rules do not apply to what FireCraft does (CON-107).
pub fn rules_do_not_apply() -> String {
    tr!(
        "FireCraft acts with the IAM permissions of the connection's credential in Google Cloud, \
         so your Security Rules do not apply to what it reads or writes."
    )
}

/// That the Firebase CLI's sign-in is not used, and what to use instead (CON-124): in the web
/// app, which cannot run the Google Cloud CLI, its sign-in is in the desktop app.
pub fn firebase_cli_not_used(platform: PlatformKind) -> String {
    match platform {
        PlatformKind::Desktop => tr!(
            "FireCraft does not use the Firebase CLI's sign-in, because that CLI gives no \
             short-lived token: use the Google Cloud CLI sign-in or a service account key instead."
        ),
        PlatformKind::Web => tr!(
            "FireCraft does not use the Firebase CLI's sign-in, because that CLI gives no \
             short-lived token: use the Google Cloud CLI sign-in in the desktop app, or a service \
             account key, instead."
        ),
    }
}

/// Why a connection cannot be added while the store is in `state`, or `None` when it can.
pub fn store_reason(state: &StoreState, platform: PlatformKind) -> Option<String> {
    match state {
        StoreState::Ready { .. } => None,
        StoreState::Absent => Some(match platform {
            PlatformKind::Web => tr!(
                "FireCraft keeps nothing in this browser, so a connection cannot be added here; \
                 Home says why."
            ),
            PlatformKind::Desktop => tr!(
                "This copy of FireCraft keeps nothing on this device, so a connection cannot be \
                 added."
            ),
        }),
        StoreState::Closed | StoreState::Opening => Some(tr!(
            "Your saved data is being opened; a connection can be added once it is open."
        )),
        other => Some(match stored::notice(other, platform) {
            Some(notice) => tr!(
                "{notice} A connection can be added once your saved data can be changed.",
                notice = notice.message
            ),
            None => tr!("A connection can be added once your saved data can be changed."),
        }),
    }
}

/// The tags a real project's connection may have: Local is the emulators' (CON-033).
pub const TAGS: [Tag; 3] = [Tag::Production, Tag::Staging, Tag::Development];

/// The design system's environment of `tag`.
pub const fn environment(tag: Tag) -> Environment {
    match tag {
        Tag::Production => Environment::Production,
        Tag::Staging => Environment::Staging,
        Tag::Development => Environment::Development,
        Tag::Local => Environment::Local,
    }
}

#[cfg(test)]
mod tests {
    use super::text_refusal;
    use firecraft_engine::connections::view::SETTING_INVALID;
    use firecraft_model::firestore::check_database_id;
    use firecraft_model::{Category, Error, text};
    use firecraft_testkit::covers;

    /// Each rule of a database's ID that a typed one breaks has words of its own (SEC-128).
    #[test]
    fn every_rule_of_a_database_id_is_said() {
        covers!("SEC-128");
        for (typed, said) in [
            ("abc", "a database ID has 4 to 63 characters"),
            (
                "Orders",
                "a database ID holds only lower-case letters, digits and hyphens, or is (default)",
            ),
            ("1orders", "a database ID begins with a letter"),
            ("orders-", "a database ID ends with a letter or a digit"),
            (
                "a0000000-0000-4000-8000-000000000000",
                "a database ID may not have the shape of a UUID",
            ),
        ] {
            let rule = check_database_id(typed).unwrap_err();
            let refused = Error::new(Category::InvalidInput, SETTING_INVALID)
                .with_fact(text!("setting"), text!("default_database"))
                .with_fact(text!("rule"), rule.name());
            assert_eq!(text_refusal(&refused).as_deref(), Some(said), "{typed}");
        }
    }
}
