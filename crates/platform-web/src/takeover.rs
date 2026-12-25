//! Taking the store over from another tab, when the user asks for it (ARC-045).
//!
//! The engine opens the store through one call that asks for the lock, and finds it held while
//! another tab has the store. When the user then chooses to take it over, the host has the engine
//! open the store again *during* the asking of a [`TakeOver`]; the store's source reads from it
//! that this one opening takes the lock instead of asking for it. Nothing else ever does: the
//! asking ends with the opening it was made for, whether that finished, failed or was given up.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Whether the store is taken from the tab that has it. Clones share the answer: the host keeps
/// one, the store's source another.
#[derive(Clone, Debug, Default)]
pub struct TakeOver(Arc<AtomicBool>);

/// Ends the asking, also when the opening is dropped before its end.
struct Asking<'a>(&'a AtomicBool);

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

impl TakeOver {
    /// Not asked for.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Runs `opening`, the engine's opening of the store, which takes the store over if another
    /// tab has it.
    pub async fn during<T>(&self, opening: impl Future<Output = T>) -> T {
        let _asking = Asking(&self.0);
        self.0.store(true, Ordering::Relaxed);
        opening.await
    }

    /// Whether the opening that runs now is to take the store over.
    #[must_use]
    pub fn is_asked(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    use super::TakeOver;
    use firecraft_testkit::covers;

    #[test]
    fn only_the_opening_the_user_asked_for_takes_the_store_over() {
        covers!("ARC-045");
        let host = TakeOver::new();
        let source = host.clone();
        let mut context = Context::from_waker(Waker::noop());
        assert!(!source.is_asked());
        {
            let mut opening = pin!(host.during(async { source.is_asked() }));
            assert!(!source.is_asked(), "not before it runs");
            assert_eq!(opening.as_mut().poll(&mut context), Poll::Ready(true));
        }
        assert!(!source.is_asked(), "the next opening asks as any other");
        {
            let mut given_up = pin!(host.during(std::future::pending::<()>()));
            assert!(given_up.as_mut().poll(&mut context).is_pending());
            assert!(source.is_asked());
        }
        assert!(!source.is_asked(), "nor one after an opening given up");
    }
}
