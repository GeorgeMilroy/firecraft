//! A holder for secret bytes, so that ports which take or return a secret (a private key to
//! import, the output of `gcloud`) say so in their signatures.

use std::fmt;

/// Secret bytes: a private key, a token, a program's output that is treated as a secret.
///
/// It cannot be printed, compared or cloned by accident: its `Debug` form is redacted and it
/// implements neither `Display`, `Clone` nor `PartialEq`. The bytes are reachable only through
/// [`SecretBytes::expose`], so every place that reads a secret is easy to find.
///
/// The bytes are overwritten with zeros when the value is dropped. That is best effort: without a
/// dedicated crate the compiler may in principle elide the write, and earlier copies made by a
/// growing `Vec` are not covered. The vault work of M1 decides the memory-erasure mechanism that
/// SEC-005 requires and replaces this.
pub struct SecretBytes(Vec<u8>);

impl SecretBytes {
    /// Takes ownership of `bytes`.
    #[must_use]
    pub const fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    /// The secret bytes. Every call site is a place where a secret is used.
    #[must_use]
    pub fn expose(&self) -> &[u8] {
        &self.0
    }

    /// The number of bytes.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether there are no bytes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for SecretBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretBytes(<redacted>)")
    }
}

impl Drop for SecretBytes {
    fn drop(&mut self) {
        self.0.fill(0);
    }
}

#[cfg(test)]
mod tests {
    use super::SecretBytes;

    #[test]
    fn debug_form_never_shows_the_bytes() {
        firecraft_testkit::covers!("SEC-040");
        let secret = SecretBytes::new(b"private-key-material".to_vec());
        let shown = format!("{secret:?} {secret:#?}");
        assert!(!shown.contains("private"));
        assert!(!shown.contains("112")); // the first byte as a number
        assert_eq!(secret.expose(), b"private-key-material");
        assert_eq!(secret.len(), 20);
        assert!(!secret.is_empty());
    }
}
