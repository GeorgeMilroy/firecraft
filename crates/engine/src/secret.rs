//! A parameter that carries a secret: the text of a service account key file, or a pasted access
//! token (CON-010, CON-026, SEC-005).
//!
//! The parameter reader gives a command its own copy of the text, which [`SecretText`] erases
//! when it is dropped and hands on without a further copy ([`SecretText::take`]). It cannot be
//! printed, logged or serialized, and no error says what it held (SEC-040).
//!
//! Two copies exist that the engine cannot erase, because it never owns them:
//!
//! - the caller's own buffer: the interface's text field, the CLI's argument, file or standard
//!   input buffer;
//! - for a command invoked with JSON ([`Engine::invoke`](crate::Engine::invoke)), the string
//!   inside the JSON value the caller built, which lives until the caller drops that value.
//!
//! The interface therefore calls the command with typed parameters
//! ([`Engine::call`](crate::Engine::call)), building the [`SecretText`] from its field's buffer,
//! so that no JSON value holds the secret at all; the CLI reads the parameters from standard
//! input or a file rather than an argument, which other programs of the same user can read, and
//! drops the parsed value as soon as the invocation has started.

use std::borrow::Cow;
use std::fmt;

use firecraft_model::SecretBytes;
use firecraft_model::secret::erase;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Deserialize;

/// The member of a parameter's JSON Schema that marks it as holding a private key, a token, a
/// secret or a passphrase (ARC-095). The CLI refuses such a parameter on its command line.
pub const SECRET_MARK: &str = "x-firecraft-secret";

/// Text that is a secret, as a command's parameter. Its JSON Schema is a string marked with
/// [`SECRET_MARK`], so every parameter of this type is marked wherever it appears (ARC-095).
#[derive(Default, Deserialize)]
#[serde(transparent)]
pub struct SecretText(String);

impl JsonSchema for SecretText {
    // Written into each parameter's own schema, so that the mark is read from the property
    // itself and not from a definition elsewhere.
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("SecretText")
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        // The member is [`SECRET_MARK`]; a test holds the two together.
        json_schema!({
            "type": "string",
            "x-firecraft-secret": true,
        })
    }
}

impl SecretText {
    /// Takes `text` as a secret: from now on it is erased when dropped.
    #[must_use]
    pub const fn new(text: String) -> Self {
        Self(text)
    }

    /// Whether nothing is left in it.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The text as bytes in a buffer that erases itself, moved and not copied; this one is left
    /// empty.
    #[must_use]
    pub fn take(&mut self) -> SecretBytes {
        SecretBytes::new(std::mem::take(&mut self.0).into_bytes())
    }

    /// A copy in a buffer of its own that erases itself, for a check that reads it before it is
    /// used, such as the principal of a key file (CON-101).
    #[must_use]
    pub fn duplicate(&self) -> SecretBytes {
        let mut copy = SecretBytes::with_capacity(self.0.len());
        // The capacity was made for exactly these bytes.
        let _ = copy.extend_within_capacity(self.0.as_bytes());
        copy
    }
}

impl Drop for SecretText {
    fn drop(&mut self) {
        let mut bytes = std::mem::take(&mut self.0).into_bytes();
        erase(&mut bytes);
    }
}

impl fmt::Debug for SecretText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretText(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::SecretText;
    use crate::params::from_value;
    use firecraft_testkit::covers;
    use serde_json::json;

    #[test]
    fn a_secret_parameter_is_never_shown_and_moves_out_whole() {
        covers!("SEC-005", "SEC-040");
        let mut secret: SecretText = from_value(&json!("ya29.synthetic-token")).unwrap();
        assert_eq!(format!("{secret:?}"), "SecretText(<redacted>)");
        assert_eq!(secret.duplicate().expose(), b"ya29.synthetic-token");
        let taken = secret.take();
        assert_eq!(taken.expose(), b"ya29.synthetic-token");
        assert!(secret.is_empty());
        // A value of the wrong type is refused without being quoted.
        let refused = from_value::<SecretText>(&json!(17)).unwrap_err();
        assert!(!refused.to_string().contains("17"), "{refused}");
    }

    /// Every command's parameter schema marks each field that holds a private key, a token, a
    /// secret or a passphrase with `"x-firecraft-secret": true` (ARC-095). The list of marked
    /// fields is held here: a secret-typed field without the mark fails, a field whose name says
    /// it is a credential and that is not marked fails, and a field newly marked must be added
    /// here, where it is read.
    #[test]
    fn every_secret_parameter_is_marked_in_its_schema() {
        covers!("ARC-095", "SEC-005");
        use std::collections::BTreeSet;
        let schema = serde_json::to_value(schemars::schema_for!(SecretText)).unwrap();
        assert_eq!(schema[super::SECRET_MARK], json!(true));
        assert_eq!(schema["type"], "string");

        let registry = crate::commands::registry(crate::store_tests::about()).unwrap();
        let mut marked = BTreeSet::new();
        let mut named_like_credentials = BTreeSet::new();
        for spec in registry.specs() {
            let id = spec.id().as_str();
            for name in spec.secret_params() {
                marked.insert(format!("{id} {name}"));
            }
            let properties = spec.params_schema()["properties"]
                .as_object()
                .cloned()
                .unwrap_or_default();
            for name in properties.keys() {
                let lower = name.to_ascii_lowercase();
                if [
                    "key",
                    "token",
                    "secret",
                    "passphrase",
                    "password",
                    "private",
                    "file",
                ]
                .iter()
                .any(|word| lower.contains(word))
                {
                    named_like_credentials.insert(format!("{id} {name}"));
                }
            }
        }
        let expected: BTreeSet<String> = [
            "connections.add_access_token token",
            "connections.add_service_account key",
            "connections.check_credential key",
            "connections.check_credential token",
            "connections.google_client.check file",
            "connections.google_client.check secret",
            "connections.google_client.set file",
            "connections.google_client.set secret",
            "connections.save_credential key",
            "connections.save_credential passphrase",
            "connections.set_credential key",
            "connections.set_credential token",
            "vault.passphrase.change current_passphrase",
            "vault.passphrase.change new_passphrase",
            "vault.passphrase.remove current_passphrase",
            "vault.passphrase.set passphrase",
            "vault.unlock passphrase",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        assert_eq!(marked, expected);
        // Named like a credential and not one: the key of a setting, and the token of a
        // listing's next page, which is the server's place in the listing (KC-465).
        let not_secret: BTreeSet<String> = [
            "settings.get key",
            "settings.set key",
            "firestore.collections.list page_token",
            "firestore.documents.list page_token",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let unmarked: Vec<&String> = named_like_credentials
            .difference(&marked)
            .filter(|field| !not_secret.contains(*field))
            .collect();
        assert!(
            unmarked.is_empty(),
            "named like a credential, not marked: {unmarked:?}"
        );
    }
}
