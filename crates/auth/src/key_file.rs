//! Reading a service account key file and importing its key (CON-010 to CON-012, SEC-006,
//! SEC-061).
//!
//! The file arrives as a buffer that erases itself, whether the user chose it, dropped it or
//! pasted its text. It is read under the limits of SEC-061, checked, and its `private_key` is
//! taken out of the parsed document without a copy and handed to the `Signer` port, which returns
//! the sealed form a connection keeps. Nothing else of the file is kept: no path, no reference,
//! and none of the URLs it names. `token_uri` in particular is never read, because tokens are
//! always requested from the constant endpoint of CON-011 ([`crate::TOKEN_ENDPOINT`]).

use firecraft_model::{Category, Error, SecretBytes, error_code, text};
use firecraft_ports::{SealedSigningKey, Signer};

use crate::json::{self, Limits, Location, ReadError};
use crate::pkcs8;

/// The largest key file accepted, in bytes (CON-010, SEC-061).
pub const MAX_KEY_FILE_BYTES: usize = 64 * 1024;

/// The deepest nesting accepted in a key file (CON-010, SEC-061).
pub const MAX_KEY_FILE_DEPTH: usize = 16;

const LIMITS: Limits = Limits {
    max_bytes: MAX_KEY_FILE_BYTES,
    max_depth: MAX_KEY_FILE_DEPTH,
};

/// The value `type` must have.
const SERVICE_ACCOUNT: &str = "service_account";

/// The one reason a key file is refused: the list of CON-010, in the order it is checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyFileProblem {
    /// Larger than [`MAX_KEY_FILE_BYTES`].
    TooLarge,
    /// Nested deeper than [`MAX_KEY_FILE_DEPTH`].
    TooDeeplyNested,
    /// Not JSON.
    NotJson,
    /// `type` is not `service_account`.
    NotServiceAccount,
    /// `project_id`, `client_email` or `private_key` is missing, empty, or not a string.
    MissingField,
    /// `private_key` is not a PKCS #8 PEM RSA key of 2048 to 8192 bits.
    NotAcceptableKey,
}

/// A field of the key file that a refusal names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyField {
    /// `type`.
    Type,
    /// `project_id`.
    ProjectId,
    /// `client_email`.
    ClientEmail,
    /// `private_key`.
    PrivateKey,
}

impl KeyField {
    /// The field's name in the file.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Type => "type",
            Self::ProjectId => "project_id",
            Self::ClientEmail => "client_email",
            Self::PrivateKey => "private_key",
        }
    }
}

/// Why a key file was refused: one problem, the field it concerns where there is one, and the
/// place in the file where there is one. It holds nothing of the file's content (CON-010).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyFileRefusal {
    /// The one reason.
    pub problem: KeyFileProblem,
    /// The field concerned.
    pub field: Option<KeyField>,
    /// Where in the file.
    pub location: Option<Location>,
}

impl KeyFileRefusal {
    const fn new(problem: KeyFileProblem, field: KeyField, location: Option<Location>) -> Self {
        Self {
            problem,
            field: Some(field),
            location,
        }
    }

    /// The refusal as the application's error: category `InvalidInput`, a code per problem, and
    /// the field, line and column as facts.
    #[must_use]
    pub fn to_error(&self) -> Error {
        let code = match self.problem {
            KeyFileProblem::TooLarge => error_code!("auth.key_file.too_large"),
            KeyFileProblem::TooDeeplyNested => error_code!("auth.key_file.too_deep"),
            KeyFileProblem::NotJson => error_code!("auth.key_file.not_json"),
            KeyFileProblem::NotServiceAccount => error_code!("auth.key_file.not_service_account"),
            KeyFileProblem::MissingField => error_code!("auth.key_file.field_missing"),
            KeyFileProblem::NotAcceptableKey => error_code!("auth.key_file.key_not_accepted"),
        };
        let mut error = Error::new(Category::InvalidInput, code);
        match self.problem {
            KeyFileProblem::TooLarge => {
                error = error.with_fact(text!("limit_bytes"), MAX_KEY_FILE_BYTES);
            }
            KeyFileProblem::TooDeeplyNested => {
                error = error.with_fact(text!("limit_depth"), MAX_KEY_FILE_DEPTH);
            }
            KeyFileProblem::NotAcceptableKey => {
                error = error
                    .with_fact(text!("min_bits"), pkcs8::MIN_RSA_BITS)
                    .with_fact(text!("max_bits"), pkcs8::MAX_RSA_BITS);
            }
            KeyFileProblem::NotJson
            | KeyFileProblem::NotServiceAccount
            | KeyFileProblem::MissingField => {}
        }
        if let Some(field) = self.field {
            let name = match field {
                KeyField::Type => text!("type"),
                KeyField::ProjectId => text!("project_id"),
                KeyField::ClientEmail => text!("client_email"),
                KeyField::PrivateKey => text!("private_key"),
            };
            error = error.with_fact(text!("field"), name);
        }
        if let Some(location) = self.location {
            error = error
                .with_fact(text!("line"), location.line)
                .with_fact(text!("column"), location.column);
        }
        error
    }
}

/// What a key file holds that FireCraft uses, before the key is imported.
pub struct KeyFileContents {
    /// `client_email`: the service account, the principal of the connection.
    pub client_email: String,
    /// `project_id`: the project the key belongs to.
    pub project_id: String,
    /// `private_key_id`, when the file names one as a non-empty string.
    pub key_id: Option<String>,
    /// `private_key`, the PEM text, never held in a plain string.
    pub private_key_pem: SecretBytes,
}

impl std::fmt::Debug for KeyFileContents {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Identifiers are kept out of `Debug` too (SEC-041): it may end up in a log.
        f.debug_struct("KeyFileContents")
            .field("client_email", &"<identifier>")
            .field("project_id", &"<identifier>")
            .field("key_id", &self.key_id.as_ref().map(|_| "<identifier>"))
            .field("private_key_pem", &self.private_key_pem)
            .finish()
    }
}

/// A non-empty string member, taken out of `document`, or the refusal that names it.
fn required(
    document: &mut json::Node,
    field: KeyField,
    input: &[u8],
) -> Result<json::Text, KeyFileRefusal> {
    let node = document
        .take_member(field.name())
        .ok_or(KeyFileRefusal::new(
            KeyFileProblem::MissingField,
            field,
            None,
        ))?;
    let location = Location::of(input, node.offset);
    match node.into_text() {
        Some(text) if !text.bytes().is_empty() => Ok(text),
        _ => Err(KeyFileRefusal::new(
            KeyFileProblem::MissingField,
            field,
            Some(location),
        )),
    }
}

/// Reads and checks a key file, without importing its key.
///
/// # Errors
///
/// The one [`KeyFileRefusal`] that applies, checked in the order of [`KeyFileProblem`].
pub fn read_key_file(file: &SecretBytes) -> Result<KeyFileContents, KeyFileRefusal> {
    let input = file.expose();
    let mut document = json::read(input, LIMITS).map_err(|error| match error {
        ReadError::TooLarge => KeyFileRefusal {
            problem: KeyFileProblem::TooLarge,
            field: None,
            location: None,
        },
        ReadError::TooDeep(location) => KeyFileRefusal {
            problem: KeyFileProblem::TooDeeplyNested,
            field: None,
            location: Some(location),
        },
        // CON-010: an object that names a member twice is not JSON for a key file.
        ReadError::NotJson(location) | ReadError::RepeatedName(location) => KeyFileRefusal {
            problem: KeyFileProblem::NotJson,
            field: None,
            location: Some(location),
        },
    })?;
    let kind = document.member(KeyField::Type.name());
    if kind.and_then(json::Node::as_text).map(json::Text::as_str) != Some(SERVICE_ACCOUNT) {
        let location = kind.map(|node| Location::of(input, node.offset));
        return Err(KeyFileRefusal::new(
            KeyFileProblem::NotServiceAccount,
            KeyField::Type,
            location,
        ));
    }
    let project_id = required(&mut document, KeyField::ProjectId, input)?;
    let client_email = required(&mut document, KeyField::ClientEmail, input)?;
    let key_offset = document
        .member(KeyField::PrivateKey.name())
        .map(|node| Location::of(input, node.offset));
    let private_key = required(&mut document, KeyField::PrivateKey, input)?;
    if !pkcs8::is_acceptable_rsa_key(private_key.bytes()) {
        return Err(KeyFileRefusal::new(
            KeyFileProblem::NotAcceptableKey,
            KeyField::PrivateKey,
            key_offset,
        ));
    }
    let key_id = document
        .member("private_key_id")
        .and_then(json::Node::as_text)
        .map(json::Text::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_owned);
    Ok(KeyFileContents {
        client_email: client_email.as_str().to_owned(),
        project_id: project_id.as_str().to_owned(),
        key_id,
        private_key_pem: private_key.into_secret(),
    })
}

/// What a connection keeps of a service account key: who it is, which project it names, the
/// key's id, and the key sealed by the `Signer` adapter. The private key itself is not here.
#[derive(Clone, PartialEq, Eq)]
pub struct ServiceAccountKey {
    client_email: String,
    project_id: String,
    key_id: Option<String>,
    sealed: SealedSigningKey,
}

impl ServiceAccountKey {
    /// A key as the store gives it back.
    #[must_use]
    pub const fn from_parts(
        client_email: String,
        project_id: String,
        key_id: Option<String>,
        sealed: SealedSigningKey,
    ) -> Self {
        Self {
            client_email,
            project_id,
            key_id,
            sealed,
        }
    }

    /// The service account's address: the connection's principal and the assertion's issuer.
    #[must_use]
    pub fn client_email(&self) -> &str {
        &self.client_email
    }

    /// The project the key file named.
    #[must_use]
    pub fn project_id(&self) -> &str {
        &self.project_id
    }

    /// The key's id, which the assertion names in its header.
    #[must_use]
    pub fn key_id(&self) -> Option<&str> {
        self.key_id.as_deref()
    }

    /// The key, sealed by the `Signer` adapter.
    #[must_use]
    pub const fn sealed(&self) -> &SealedSigningKey {
        &self.sealed
    }
}

impl std::fmt::Debug for ServiceAccountKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServiceAccountKey")
            .field("client_email", &"<identifier>")
            .field("project_id", &"<identifier>")
            .field("key_id", &self.key_id.as_ref().map(|_| "<identifier>"))
            .field("sealed", &self.sealed)
            .finish()
    }
}

/// Reads a key file and imports its key through `signer` (CON-010, CON-012).
///
/// `file` is consumed and erased when this returns; the key leaves this function only inside the
/// signer, and FireCraft keeps no reference to the file (SEC-006).
///
/// # Errors
///
/// The refusal of [`read_key_file`] as an error ([`KeyFileRefusal::to_error`]). A key the signer
/// refuses as input (`InvalidInput`) is refused as [`KeyFileProblem::NotAcceptableKey`]; any other
/// failure of the signer, such as a keychain that cannot be reached, is returned as it is.
pub async fn import_key_file(
    file: SecretBytes,
    signer: &dyn Signer,
) -> Result<ServiceAccountKey, Error> {
    let contents = read_key_file(&file).map_err(|refusal| refusal.to_error())?;
    drop(file);
    let KeyFileContents {
        client_email,
        project_id,
        key_id,
        private_key_pem,
    } = contents;
    let sealed = signer
        .import(private_key_pem)
        .await
        .map_err(|error| match error.category() {
            Category::InvalidInput => {
                KeyFileRefusal::new(KeyFileProblem::NotAcceptableKey, KeyField::PrivateKey, None)
                    .to_error()
            }
            _ => error,
        })?;
    Ok(ServiceAccountKey {
        client_email,
        project_id,
        key_id,
        sealed,
    })
}

#[cfg(test)]
mod tests;
