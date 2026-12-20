//! The OAuth client the user supplies (CON-129, CON-133, SEC-061, KC-394).
//!
//! It comes as the file Google's console offers for download, chosen, dropped or pasted, or as a
//! client ID and secret typed by hand. The file is read with the crate's bounded JSON reader under
//! the limits of a key file (CON-010): the `installed` object gives `client_id` and
//! `client_secret`, and every other member, the URLs `auth_uri`, `token_uri` and `redirect_uris`
//! included, is ignored, as CON-011 ignores the URLs of a key file. Each refusal names the shape
//! and quotes nothing of the file.

use std::fmt;

use firecraft_model::{Category, Error, SecretBytes, error_code, text};

use super::unsettled;
use crate::json::{self, Limits, Location, ReadError};
use crate::key_file::{MAX_KEY_FILE_BYTES, MAX_KEY_FILE_DEPTH};

/// The longest client ID accepted, in bytes (CON-129).
pub const MAX_CLIENT_ID_BYTES: usize = 256;

/// The longest client secret accepted, in bytes (CON-129).
pub const MAX_CLIENT_SECRET_BYTES: usize = 256;

const LIMITS: Limits = Limits {
    max_bytes: MAX_KEY_FILE_BYTES,
    max_depth: MAX_KEY_FILE_DEPTH,
};

/// Why a client file, or a client typed by hand, was refused: one reason, naming the shape and
/// never quoting the content (CON-129).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClientFileRefusal {
    /// Larger than a key file may be (64 KiB).
    TooLarge,
    /// Nested deeper than a key file may be (16).
    TooDeeplyNested(Location),
    /// Not JSON.
    NotJson(Location),
    /// An object names a member twice (SEC-061).
    RepeatedMember(Location),
    /// A file whose `type` is `service_account`: a service account key, which the screen offers
    /// to add as a key instead (CON-010).
    ServiceAccountKey,
    /// A client of the "Web application" type (`web`), which cannot use a loopback redirect.
    WebClient,
    /// An `installed` client without a secret, which Google has not been seen to accept
    /// (KC-365).
    NoSecret,
    /// A client ID that is empty, longer than 256 bytes, or holds anything but letters, digits,
    /// `-`, `_` and `.`.
    InvalidClientId,
    /// A secret that is longer than 256 bytes or holds anything but printable ASCII without a
    /// space.
    InvalidSecret,
    /// Any other shape: no `installed` object, an `installed` that is not an object or names no
    /// client ID, or both an `installed` and a `web` client.
    NotAClient,
}

impl ClientFileRefusal {
    /// The refusal as the application's error: `InvalidInput`, a code per reason, and the line
    /// and column where there is one.
    #[must_use]
    pub fn to_error(&self) -> Error {
        let (code, location) = match *self {
            Self::TooLarge => (error_code!("auth.google.client.too_large"), None),
            Self::TooDeeplyNested(at) => (error_code!("auth.google.client.too_deep"), Some(at)),
            Self::NotJson(at) => (error_code!("auth.google.client.not_json"), Some(at)),
            Self::RepeatedMember(at) => {
                (error_code!("auth.google.client.repeated_member"), Some(at))
            }
            Self::ServiceAccountKey => (error_code!("auth.google.client.service_account"), None),
            Self::WebClient => (error_code!("auth.google.client.web_client"), None),
            Self::NoSecret => (error_code!("auth.google.client.no_secret"), None),
            Self::InvalidClientId => (error_code!("auth.google.client.invalid_id"), None),
            Self::InvalidSecret => (error_code!("auth.google.client.invalid_secret"), None),
            Self::NotAClient => (error_code!("auth.google.client.not_a_client"), None),
        };
        let mut error = Error::new(Category::InvalidInput, code);
        if matches!(self, Self::TooLarge) {
            error = error.with_fact(text!("limit_bytes"), MAX_KEY_FILE_BYTES);
        }
        if let Some(location) = location {
            error = error
                .with_fact(text!("line"), location.line)
                .with_fact(text!("column"), location.column);
        }
        error
    }
}

/// A client ID: 1 to 256 bytes of letters, digits, `-`, `_` and `.` (CON-129). It is the
/// identity of the client that a credential records and renews and revokes with (CON-133).
///
/// It identifies the user's Google Cloud project, so its `Debug` form does not show it (SEC-041).
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ClientId(String);

impl ClientId {
    /// The ID, if `text` is one.
    #[must_use]
    pub fn new(text: &str) -> Option<Self> {
        let valid = !text.is_empty()
            && text.len() <= MAX_CLIENT_ID_BYTES
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'));
        valid.then(|| Self(text.to_owned()))
    }

    /// The ID in full, as the screen shows it before a client is saved (CON-129) and as the
    /// credential records it.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// What the chooser shows beside the client's name when more than one client is saved: the
    /// start of the ID up to the first `.`, the part that differs between clients (CON-133).
    #[must_use]
    pub fn chooser_label(&self) -> &str {
        self.0.split('.').next().unwrap_or(&self.0)
    }
}

impl fmt::Debug for ClientId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ClientId(<identifier>)")
    }
}

/// A client secret: 1 to 256 bytes of printable ASCII without a space (CON-129), held in memory
/// that erases itself and kept in the vault like a refresh token (SEC-001), though Google does
/// not treat a desktop client's secret as one (KC-004). It cannot be cloned or printed.
pub struct ClientSecret(SecretBytes);

impl ClientSecret {
    /// The secret, if `bytes` is one. Anything else is dropped, and so erased.
    #[must_use]
    pub fn new(bytes: SecretBytes) -> Option<Self> {
        is_secret_text(bytes.expose()).then_some(Self(bytes))
    }

    /// The secret. Every call site is a place where it is sent or stored.
    #[must_use]
    pub fn expose(&self) -> &[u8] {
        self.0.expose()
    }

    /// An explicit copy, for the engine to hand to the vault.
    #[must_use]
    pub fn duplicate(&self) -> Self {
        Self(self.0.duplicate())
    }
}

impl fmt::Debug for ClientSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ClientSecret(<redacted>)")
    }
}

/// Whether `bytes` may be a client secret: 1 to 256 printable ASCII bytes, none a space.
fn is_secret_text(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes.len() <= MAX_CLIENT_SECRET_BYTES
        && bytes.iter().all(|byte| (0x21..=0x7e).contains(byte))
}

/// An OAuth client the user supplied: the name they gave it, its ID and its secret (CON-129,
/// CON-133).
pub struct OAuthClient {
    name: String,
    id: ClientId,
    secret: ClientSecret,
}

impl OAuthClient {
    /// A client from its parts, as the store gives it back or as read from a file.
    #[must_use]
    pub const fn new(name: String, id: ClientId, secret: ClientSecret) -> Self {
        Self { name, id, secret }
    }

    /// A client typed by hand: the ID and the secret are taken without the spaces and line breaks
    /// around them, which a paste often brings, and then checked as a file's are (CON-129).
    /// `secret` is consumed and erased either way.
    ///
    /// # Errors
    ///
    /// [`ClientFileRefusal::InvalidClientId`], [`ClientFileRefusal::NoSecret`] for an empty
    /// secret, or [`ClientFileRefusal::InvalidSecret`].
    pub fn typed(name: String, id: &str, secret: SecretBytes) -> Result<Self, ClientFileRefusal> {
        let id = ClientId::new(id.trim()).ok_or(ClientFileRefusal::InvalidClientId)?;
        let trimmed = secret.expose().trim_ascii();
        if trimmed.is_empty() {
            return Err(ClientFileRefusal::NoSecret);
        }
        let mut exact = SecretBytes::with_capacity(trimmed.len());
        if !exact.extend_within_capacity(trimmed) {
            return Err(ClientFileRefusal::InvalidSecret);
        }
        drop(secret);
        let secret = ClientSecret::new(exact).ok_or(ClientFileRefusal::InvalidSecret)?;
        Ok(Self::new(name, id, secret))
    }

    /// The name the user gave the client.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The client ID, which a credential records (CON-133).
    #[must_use]
    pub const fn id(&self) -> &ClientId {
        &self.id
    }

    /// The secret.
    #[must_use]
    pub const fn secret(&self) -> &ClientSecret {
        &self.secret
    }
}

impl fmt::Debug for OAuthClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OAuthClient")
            .field("name", &self.name)
            .field("id", &self.id)
            .field("secret", &self.secret)
            .finish()
    }
}

/// Reads the client file Google's console offers (CON-129, KC-394): the ID and the secret of its
/// `installed` client. The caller names the client and builds an [`OAuthClient`].
///
/// # Errors
///
/// The one [`ClientFileRefusal`] that applies.
pub fn read_client_file(file: &SecretBytes) -> Result<(ClientId, ClientSecret), ClientFileRefusal> {
    let mut document = json::read(file.expose(), LIMITS).map_err(|error| match error {
        ReadError::TooLarge => ClientFileRefusal::TooLarge,
        ReadError::TooDeep(at) => ClientFileRefusal::TooDeeplyNested(at),
        ReadError::NotJson(at) => ClientFileRefusal::NotJson(at),
        ReadError::RepeatedName(at) => ClientFileRefusal::RepeatedMember(at),
    })?;
    if document
        .member("type")
        .and_then(json::Node::as_text)
        .is_some_and(|kind| kind.as_str() == "service_account")
    {
        return Err(ClientFileRefusal::ServiceAccountKey);
    }
    let web = document.member("web").is_some();
    let Some(mut installed) = document.take_member("installed") else {
        return Err(if web {
            ClientFileRefusal::WebClient
        } else {
            ClientFileRefusal::NotAClient
        });
    };
    if web || !matches!(installed.value, json::Value::Object(_)) {
        return Err(ClientFileRefusal::NotAClient);
    }
    let id = installed
        .member("client_id")
        .and_then(json::Node::as_text)
        .ok_or(ClientFileRefusal::NotAClient)?;
    let id = ClientId::new(id.as_str()).ok_or(ClientFileRefusal::InvalidClientId)?;
    let secret = installed
        .take_member("client_secret")
        .and_then(json::Node::into_text)
        .map(json::Text::into_secret)
        .filter(|secret| !secret.is_empty());
    let secret = unsettled::require_client_secret(secret)?;
    let secret = ClientSecret::new(secret).ok_or(ClientFileRefusal::InvalidSecret)?;
    Ok((id, secret))
}

#[cfg(test)]
mod tests;
