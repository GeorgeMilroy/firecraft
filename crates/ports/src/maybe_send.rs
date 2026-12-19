//! The one place in layers L0 to L4 where desktop and web differ in code (ARC-013, ARC-041).
//!
//! On desktop the engine runs on a multi-threaded runtime: futures move between threads, so they
//! must be `Send`, and ports shared through `Arc<dyn Port>` must be `Send` and `Sync`. In the
//! browser there is one thread and the platform's handles (promises, streams) are neither, so the
//! same bounds would make the web adapters impossible to write.
//!
//! [`MaybeSend`] and [`MaybeSync`] are `Send` and `Sync` on desktop and empty on WebAssembly, and
//! [`BoxFuture`] is the boxed future every asynchronous port method returns. Engine code written
//! against these compiles unchanged for both targets. Nothing else in the shared layers may branch
//! on the target architecture: `cargo xtask layers` refuses a `cfg(target_arch …)` outside this
//! module.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// `Send` on desktop; no requirement on WebAssembly.
#[cfg(not(target_arch = "wasm32"))]
pub trait MaybeSend: Send {}
#[cfg(not(target_arch = "wasm32"))]
impl<T: Send + ?Sized> MaybeSend for T {}

/// `Send` on desktop; no requirement on WebAssembly.
#[cfg(target_arch = "wasm32")]
pub trait MaybeSend {}
#[cfg(target_arch = "wasm32")]
impl<T: ?Sized> MaybeSend for T {}

/// `Sync` on desktop; no requirement on WebAssembly. Ports require it so that the engine can share
/// one adapter between tasks through `Arc<dyn Port>`.
#[cfg(not(target_arch = "wasm32"))]
pub trait MaybeSync: Sync {}
#[cfg(not(target_arch = "wasm32"))]
impl<T: Sync + ?Sized> MaybeSync for T {}

/// `Sync` on desktop; no requirement on WebAssembly. Ports require it so that the engine can share
/// one adapter between tasks through `Arc<dyn Port>`.
#[cfg(target_arch = "wasm32")]
pub trait MaybeSync {}
#[cfg(target_arch = "wasm32")]
impl<T: ?Sized> MaybeSync for T {}

/// A future that is [`MaybeSend`]. It exists because a trait object may name only one non-auto
/// trait, so `dyn Future + MaybeSend` cannot be written directly; every future that is
/// `MaybeSend` implements it.
pub trait MaybeSendFuture: Future + MaybeSend {}
impl<F: Future + MaybeSend + ?Sized> MaybeSendFuture for F {}

/// The boxed future that every asynchronous port method returns: `Send` on desktop, not
/// necessarily on the web. Create one with `Box::pin(async move { … })`.
pub type BoxFuture<'a, T> = Pin<Box<dyn MaybeSendFuture<Output = T> + 'a>>;

/// `Arc::new` for a value that tasks share, such as the engine's state or an invocation's queue.
///
/// On desktop the bound makes the value `Send` and `Sync`, as sharing between threads requires. On
/// WebAssembly there is one thread, the platform's handles are neither, and Clippy's
/// `arc_with_non_send_sync` would ask for `Rc` instead, which would make the shared code differ
/// between the targets. This is the one place where that lint is allowed, for the same reason as
/// the rest of this module (ARC-041).
#[allow(
    clippy::arc_with_non_send_sync,
    reason = "on WebAssembly `MaybeSend` and `MaybeSync` are empty by design (ARC-041)"
)]
pub fn shared<T: MaybeSend + MaybeSync>(value: T) -> Arc<T> {
    Arc::new(value)
}
