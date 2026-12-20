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

use std::fmt;

use firecraft_model::SecretBytes;
use firecraft_model::secret::erase;
use schemars::JsonSchema;
use serde::Deserialize;

/// Text that is a secret, as a command's parameter.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct SecretText(String);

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
}
