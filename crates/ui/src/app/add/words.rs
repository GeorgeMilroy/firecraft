//! What Add connection says: why a key file or a token was refused (CON-010), the notices the
//! engine returns with a new connection (SEC-013, SEC-033, SEC-076, CON-027, CON-029), and why
//! the store keeps a connection from being added.
//!
//! A refusal names the one problem, the field and the place in the file where the engine gives
//! them, and never anything of the file's content: the engine's error holds none (CON-010), and
//! the file's name is the only part of the file these sentences show.

use firecraft_engine::StoreState;
use firecraft_engine::commands::connections::Notice;
use firecraft_engine::connections::view::{ConnectionView, MethodName, Tag};
use firecraft_i18n::tr;
use firecraft_model::{Error, FactValue};
use firecraft_ports::PlatformKind;

use crate::app::{stored, view};
use crate::components::chip::Environment;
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

/// The sentence of a failure that has no words of its own: its category and code.
pub(crate) fn failure(error: &Error) -> String {
    tr!(
        "{problem}, code {code}",
        problem = view::category_name(error.category()).to_lowercase(),
        code = error.code().as_str()
    )
}

/// Why the key in `source` (a file's name, or the pasted text) was not used (CON-010).
pub(crate) fn key_refusal(error: &Error, source: &str) -> String {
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
pub(crate) fn token_refusal(error: &Error) -> String {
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
pub(crate) fn notice(notice: Notice) -> String {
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
pub(crate) fn long_lived() -> String {
    tr!(
        "A service account key is long-lived and powerful: whoever holds the file can act as the \
         service account until the key is deleted. Give the account the least-privileged role \
         it needs, and where you can, use the Google Cloud CLI sign-in, a Google account or a \
         temporary access token instead."
    )
}

/// That read-only is enforced by the engine alone (SEC-008, CON-029).
pub(crate) fn read_only_by_engine() -> String {
    tr!(
        "With a pasted token, read-only is enforced by FireCraft alone: the token itself still \
         allows writing."
    )
}

/// That Security Rules do not apply to what FireCraft does (CON-107).
pub(crate) fn rules_do_not_apply() -> String {
    tr!(
        "FireCraft acts with the permissions of the connection's credential in Google Cloud, so \
         your Security Rules do not apply to what it reads or writes."
    )
}

/// That the Firebase CLI's sign-in is not used, and what to use instead (CON-124): in the web
/// app, which cannot run the Google Cloud CLI, its sign-in is in the desktop app.
pub(crate) fn firebase_cli_not_used(platform: PlatformKind) -> String {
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
pub(crate) fn store_reason(state: &StoreState, platform: PlatformKind) -> Option<String> {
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
        other => Some(match stored::notice(other) {
            Some(notice) => tr!(
                "{notice} A connection can be added once your saved data can be changed.",
                notice = notice.message
            ),
            None => tr!("A connection can be added once your saved data can be changed."),
        }),
    }
}

/// The tags a real project's connection may have: Local is the emulators' (CON-033).
pub(crate) const TAGS: [Tag; 3] = [Tag::Production, Tag::Staging, Tag::Development];

/// The design system's environment of `tag`.
pub(crate) const fn environment(tag: Tag) -> Environment {
    match tag {
        Tag::Production => Environment::Production,
        Tag::Staging => Environment::Staging,
        Tag::Development => Environment::Development,
        Tag::Local => Environment::Local,
    }
}

/// The principal of `connection` in words: its address cleaned, the label typed for a pasted
/// token, or that it is not known (CON-029).
pub(crate) fn principal(connection: &ConnectionView) -> String {
    if let Some(principal) = &connection.principal {
        return principal.shown.clone();
    }
    match (connection.method, &connection.principal_label) {
        (MethodName::PastedToken, Some(label)) => tr!(
            "{label} (pasted token, not checked)",
            label = label.as_str()
        ),
        (MethodName::PastedToken, None) => tr!("Unknown (pasted token)"),
        _ => tr!("Unknown"),
    }
}
