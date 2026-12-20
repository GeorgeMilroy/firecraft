//! A holder for secret bytes, so that ports which take or return a secret (a private key to
//! import, the output of `gcloud`, a token) say so in their signatures, and the one function that
//! erases a buffer (SEC-005).

use std::fmt;
use std::sync::atomic::{Ordering, compiler_fence};

/// Secret bytes: a private key, a token, a program's output that is treated as a secret.
///
/// It cannot be printed, compared or cloned by accident: its `Debug` form is redacted and it
/// implements neither `Display`, `Clone` nor `PartialEq`. The bytes are reachable only through
/// [`SecretBytes::expose`], so every place that reads a secret is easy to find.
///
/// When the value is dropped, [`erase`] overwrites the whole allocation, its unused capacity
/// included. A buffer made with [`SecretBytes::with_capacity`] and filled with
/// [`SecretBytes::extend_within_capacity`] never grows, so no copy of the secret is left behind
/// in memory that a growing `Vec` freed.
pub struct SecretBytes(Vec<u8>);

impl SecretBytes {
    /// Takes ownership of `bytes`.
    #[must_use]
    pub const fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    /// An empty buffer with room for `capacity` bytes, allocated once.
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self(Vec::with_capacity(capacity))
    }

    /// Appends `bytes` if they fit in the room left, and returns whether they did. The buffer
    /// never grows: bytes that do not fit are not appended, so the secret is never moved to a new
    /// allocation that leaves the old one behind unerased.
    #[must_use]
    pub fn extend_within_capacity(&mut self, bytes: &[u8]) -> bool {
        let room = self.0.capacity().saturating_sub(self.0.len());
        if bytes.len() > room {
            return false;
        }
        self.0.extend_from_slice(bytes);
        true
    }

    /// A copy of the bytes in a buffer of their exact size, which erases itself in turn. Every
    /// call is a place where a secret is duplicated on purpose.
    #[must_use]
    pub fn duplicate(&self) -> Self {
        let mut copy = Self::with_capacity(self.0.len());
        let copied = copy.extend_within_capacity(&self.0);
        debug_assert!(copied, "a buffer of the exact size holds the bytes");
        copy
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

    /// The number of bytes the buffer can hold without growing.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.0.capacity()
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
        erase(&mut self.0);
    }
}

/// Overwrites the whole allocation of `buffer` with zeros, its unused capacity included, and
/// leaves it at that length: afterwards `buffer.len() == buffer.capacity()` and every byte is
/// zero, which a caller (and a test) can see without `unsafe`.
///
/// The unused capacity is reached by filling it with zeros up to the capacity, which never
/// reallocates. Then every byte is written once more, and the buffer is handed to
/// [`std::hint::black_box`] with a compiler fence on each side, so that the compiler must treat
/// the zeros as read and cannot remove the writes as dead stores before the memory is freed.
/// Without `unsafe` (forbidden in the workspace) no volatile write is available; `black_box` is
/// the standard library's way of keeping a value's stores.
pub fn erase(buffer: &mut Vec<u8>) {
    let capacity = buffer.capacity();
    buffer.resize(capacity, 0);
    compiler_fence(Ordering::SeqCst);
    buffer.fill(0);
    std::hint::black_box(buffer.as_mut_slice());
    compiler_fence(Ordering::SeqCst);
    #[cfg(test)]
    tests::note_erased(buffer);
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::{SecretBytes, erase};

    thread_local! {
        /// How many bytes the last call of `erase` on this thread left at zero, and whether all
        /// of them were. Exists only in the tests of this crate.
        static LAST_ERASED: Cell<Option<(usize, bool)>> = const { Cell::new(None) };
    }

    pub(super) fn note_erased(buffer: &[u8]) {
        let all_zero = buffer.iter().all(|byte| *byte == 0);
        LAST_ERASED.with(|last| last.set(Some((buffer.len(), all_zero))));
    }

    fn take_last_erased() -> Option<(usize, bool)> {
        LAST_ERASED.with(Cell::take)
    }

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

    /// The erasing step on a live buffer: every byte of the allocation, the unused capacity
    /// included, is zero afterwards, and the buffer did not move.
    #[test]
    fn erasing_zeroes_the_whole_capacity_of_a_live_buffer() {
        firecraft_testkit::covers!("SEC-005");
        let mut buffer = Vec::with_capacity(64);
        buffer.extend_from_slice(&[0xa5; 64]);
        // Shorten it: the tail still holds the secret, outside the length.
        buffer.truncate(10);
        let address = buffer.as_ptr();
        let capacity = buffer.capacity();
        erase(&mut buffer);
        assert_eq!(buffer.as_ptr(), address, "erasing must not reallocate");
        assert_eq!(buffer.capacity(), capacity);
        assert_eq!(buffer.len(), capacity, "the unused capacity is reached too");
        assert!(buffer.iter().all(|byte| *byte == 0));
    }

    /// Dropping a secret runs the erasing step over its whole allocation.
    #[test]
    fn dropping_a_secret_erases_all_of_its_buffer() {
        firecraft_testkit::covers!("SEC-005");
        let mut bytes = Vec::with_capacity(100);
        bytes.extend_from_slice(b"synthetic-token");
        let capacity = bytes.capacity();
        let _ = take_last_erased();
        drop(SecretBytes::new(bytes));
        assert_eq!(take_last_erased(), Some((capacity, true)));
    }

    #[test]
    fn a_buffer_of_fixed_room_never_grows() {
        firecraft_testkit::covers!("SEC-005");
        let mut secret = SecretBytes::with_capacity(8);
        let capacity = secret.capacity();
        let address = secret.expose().as_ptr();
        assert!(secret.extend_within_capacity(b"abcd"));
        assert!(secret.extend_within_capacity(&b"efghijklmnop"[..capacity.saturating_sub(4)]));
        assert!(
            !secret.extend_within_capacity(b"x"),
            "full: refused, not grown"
        );
        assert_eq!(secret.capacity(), capacity);
        assert_eq!(secret.expose().as_ptr(), address);
        assert_eq!(secret.len(), capacity);
        let copy = secret.duplicate();
        assert_eq!(copy.expose(), secret.expose());
        assert_eq!(copy.capacity(), copy.len());
    }
}
