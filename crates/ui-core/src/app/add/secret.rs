//! A secret on its way to the engine.

use firecraft_engine::SecretText;
use firecraft_model::SecretBytes;
use firecraft_model::secret::erase;

/// `secret` as a command takes it. Bytes that are not UTF-8 become the replacement character,
/// which the engine's own check then refuses with the place of the problem.
#[must_use]
pub fn parameter(secret: &SecretBytes) -> SecretText {
    let text = match String::from_utf8(secret.expose().to_vec()) {
        Ok(text) => text,
        Err(error) => {
            let mut bytes = error.into_bytes();
            let text = String::from_utf8_lossy(&bytes).into_owned();
            erase(&mut bytes);
            text
        }
    };
    SecretText::new(text)
}
