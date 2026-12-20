//! A token the user pastes (CON-026 to CON-029).
//!
//! What is kept: the token, in memory only, as an [`AccessToken`] (CON-027); the connection's
//! project and settings are the engine's. The token is never written to the store, a log or a
//! settings export: no type here can be serialized or printed.
//!
//! What "cannot be renewed" means for the cache: the slot of a pasted token is
//! [`crate::cache::Renewal::Never`]. It is used until the service rejects a request; the
//! connection then needs attention and asks for a new token, which [`crate::cache::TokenSlot::supply`]
//! takes. FireCraft never sends a pasted token anywhere to inspect it (CON-028): nothing here
//! asks the token-information endpoint, and its expiry is not known.
//!
//! What the probes report: a pasted token is a user credential (CON-029). Read-only is enforced by
//! the engine alone ([`read_only_enforcement`]); the `x-goog-user-project` header is sent
//! ([`crate::token_info::sends_user_project`]); and the Realtime Database probe reports the
//! instance listing and says that reading data is not known ([`realtime_database_data`]).

use firecraft_model::{Category, Error, SecretBytes, error_code, text};

use crate::scopes::{ScopeNeed, scope_row};
use crate::token::{AccessToken, MAX_TOKEN_BYTES};
use crate::token_info::{CredentialKind, Principal, same_address};

/// Why a pasted text is not taken as a token.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PastedTokenRefusal {
    /// Nothing but white space.
    Empty,
    /// Longer than [`MAX_TOKEN_BYTES`].
    TooLong,
    /// Not the shape of a bearer token, such as text with spaces or quotes inside.
    NotAToken,
}

impl PastedTokenRefusal {
    /// The refusal as the application's error.
    #[must_use]
    pub fn to_error(&self) -> Error {
        let error = Error::new(
            Category::InvalidInput,
            error_code!("auth.pasted_token.refused"),
        );
        match self {
            Self::Empty => error.with_fact(text!("reason"), text!("empty")),
            Self::TooLong => error
                .with_fact(text!("reason"), text!("too_long"))
                .with_fact(text!("limit_bytes"), MAX_TOKEN_BYTES),
            Self::NotAToken => error.with_fact(text!("reason"), text!("not_a_token")),
        }
    }
}

/// Takes pasted text as a token: white space around it is removed (a copied line ends with a line
/// break), and what remains must have the shape of a bearer token. The pasted text is erased when
/// this returns; the token is copied once into a buffer of its exact size.
///
/// # Errors
///
/// The one [`PastedTokenRefusal`] that applies.
pub fn read_pasted_token(pasted: SecretBytes) -> Result<AccessToken, PastedTokenRefusal> {
    let trimmed = pasted.expose().trim_ascii();
    if trimmed.is_empty() {
        return Err(PastedTokenRefusal::Empty);
    }
    if trimmed.len() > MAX_TOKEN_BYTES {
        return Err(PastedTokenRefusal::TooLong);
    }
    let mut token = Vec::with_capacity(trimmed.len());
    token.extend_from_slice(trimmed);
    AccessToken::from_secret(SecretBytes::new(token)).ok_or(PastedTokenRefusal::NotAToken)
}

/// Who a connection's credential is, for the checks that compare principals.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum CredentialPrincipal {
    /// A service account key: its `client_email`.
    ServiceAccount(String),
    /// A `gcloud` sign-in: the principal CON-021 established, which may be unknown.
    Gcloud(Principal),
    /// A pasted token: shown as "Unknown (pasted token)" unless the user typed a label (CON-029).
    Pasted {
        /// The label the user typed, if any.
        label: Option<String>,
    },
}

impl std::fmt::Debug for CredentialPrincipal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ServiceAccount(_) => f.write_str("ServiceAccount(<identifier>)"),
            Self::Gcloud(principal) => write!(f, "Gcloud({principal:?})"),
            Self::Pasted { label } => write!(
                f,
                "Pasted {{ label: {} }}",
                if label.is_some() { "<label>" } else { "None" }
            ),
        }
    }
}

impl CredentialPrincipal {
    /// The address to compare, when there is one.
    fn address(&self) -> Option<&str> {
        match self {
            Self::ServiceAccount(address) | Self::Gcloud(Principal::Known(address)) => {
                Some(address)
            }
            Self::Gcloud(Principal::Unknown) | Self::Pasted { .. } => None,
        }
    }
}

/// What replacing a connection's credential asks of the user (CON-101).
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum ReplacementConfirmation {
    /// Nothing: both principals are known and the same, or a pasted token follows a pasted token
    /// (the next token of CON-028 is not a replacement).
    NotNeeded,
    /// Both principals are known and differ: name both and ask.
    BothNamed {
        /// The principal the connection had.
        old: String,
        /// The principal of the new credential.
        new: String,
    },
    /// Only the old principal is known: name it, say that the new one is not known, and ask.
    OldNamedNewUnknown {
        /// The principal the connection had.
        old: String,
    },
    /// Only the new principal is known: name it, say that the old one is not known, and ask.
    NewNamedOldUnknown {
        /// The principal of the new credential.
        new: String,
    },
    /// Neither principal is known: say so, and ask. The row names no case for this; asking is
    /// the stricter reading, since the two may be different accounts.
    NeitherKnown,
}

impl ReplacementConfirmation {
    /// Whether the user is asked to confirm.
    #[must_use]
    pub const fn asks(&self) -> bool {
        !matches!(self, Self::NotNeeded)
    }
}

/// Addresses are identifiers, kept out of anything that may reach a log (SEC-041).
impl std::fmt::Debug for ReplacementConfirmation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotNeeded => "NotNeeded",
            Self::BothNamed { .. } => "BothNamed(<identifiers>)",
            Self::OldNamedNewUnknown { .. } => "OldNamedNewUnknown(<identifier>)",
            Self::NewNamedOldUnknown { .. } => "NewNamedOldUnknown(<identifier>)",
            Self::NeitherKnown => "NeitherKnown",
        })
    }
}

/// What replacing a connection's credential `old` with `new` asks of the user (CON-101): when
/// the principals are both known and differ, name both and ask; when only one is known, name it,
/// say the other is not known, and ask. A pasted token's principal is not known, whatever its
/// label says (CON-029), and the next token pasted for a pasted-token connection asks nothing.
#[must_use]
pub fn replacement_confirmation(
    old: &CredentialPrincipal,
    new: &CredentialPrincipal,
) -> ReplacementConfirmation {
    if matches!(
        (old, new),
        (
            CredentialPrincipal::Pasted { .. },
            CredentialPrincipal::Pasted { .. }
        )
    ) {
        return ReplacementConfirmation::NotNeeded;
    }
    match (old.address(), new.address()) {
        (Some(old), Some(new)) if same_address(old, new) => ReplacementConfirmation::NotNeeded,
        (Some(old), Some(new)) => ReplacementConfirmation::BothNamed {
            old: old.to_owned(),
            new: new.to_owned(),
        },
        (Some(old), None) => ReplacementConfirmation::OldNamedNewUnknown {
            old: old.to_owned(),
        },
        (None, Some(new)) => ReplacementConfirmation::NewNamedOldUnknown {
            new: new.to_owned(),
        },
        (None, None) => ReplacementConfirmation::NeitherKnown,
    }
}

/// How a read-only connection is kept from writing (SEC-008, SEC-050).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReadOnlyEnforcement {
    /// The token's scope lets it read only, and the engine checks as well.
    ScopeAndEngine,
    /// The engine alone, and the connection says so.
    EngineAlone,
}

/// How read-only is enforced for `need` on a read-only connection with a credential of `kind`.
/// A `gcloud` or pasted token carries the scopes of the user's own sign-in, so only a service
/// account's read-only scope does more than the engine (CON-013, CON-029, SEC-008).
#[must_use]
pub fn read_only_enforcement(kind: CredentialKind, need: ScopeNeed) -> ReadOnlyEnforcement {
    match kind {
        CredentialKind::ServiceAccountKey if scope_row(need).read_only_by_scope => {
            ReadOnlyEnforcement::ScopeAndEngine
        }
        CredentialKind::ServiceAccountKey
        | CredentialKind::Gcloud
        | CredentialKind::PastedToken
        | CredentialKind::GoogleSignIn => ReadOnlyEnforcement::EngineAlone,
    }
}

/// What the connection test reports about reading Realtime Database data (CON-002, CON-029).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RealtimeDatabaseData {
    /// Reported from the probe's answer, as for every other service.
    FromProbe,
    /// The instance listing is reported, and reading data with this token is "not known", never
    /// "denied": whether the Realtime Database accepts a token without `firebase.database` is
    /// KC-095, which is open.
    NotKnown,
}

/// What the Realtime Database result of the connection test says about data for a credential of
/// `kind` (CON-029). Rests on KC-095 (Open): a `gcloud` or pasted token carries the scopes of the
/// user's sign-in (by default `cloud-platform`, KC-285), and whether that reads data is not known.
#[must_use]
pub const fn realtime_database_data(kind: CredentialKind) -> RealtimeDatabaseData {
    match kind {
        // A Google sign-in asks for the Realtime Database's own scopes (section 4 of spec 005).
        CredentialKind::ServiceAccountKey | CredentialKind::GoogleSignIn => {
            RealtimeDatabaseData::FromProbe
        }
        CredentialKind::Gcloud | CredentialKind::PastedToken => RealtimeDatabaseData::NotKnown,
    }
}

#[cfg(test)]
mod tests;
