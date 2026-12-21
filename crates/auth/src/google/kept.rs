//! The proof that what came with an access token was written where FireCraft keeps it (CON-132,
//! CON-135).
//!
//! Two orderings of the rows hold by types, not by names: the access token of a renewal that
//! rotated the refresh token is used only after the new refresh token is stored (CON-135), and
//! the access token of a sign-in is used only after the account was kept, for a new account, or
//! its credential replaced, for one FireCraft holds (CON-132). In both cases the token waits in a
//! [`PendingToken`](super::renewal::PendingToken), whose one way out,
//! [`PendingToken::stored`](super::renewal::PendingToken::stored), consumes a value of a type
//! that implements [`Kept`].
//!
//! This crate does not know the store, which depends on it. The store's write of a credential
//! returns its proof (`firecraft_store::keeping::Written`), a type with no public constructor that
//! implements this trait; nothing else in the workspace implements it outside tests. Code that
//! skips the write has no value to give, so it cannot reach the token:
//!
//! ```compile_fail
//! use firecraft_auth::google::renewal::PendingToken;
//! fn skip(pending: PendingToken) {
//!     // There is no way out without a proof of the write: a value of any other type is
//!     // refused.
//!     let _token = pending.stored(());
//! }
//! ```

use firecraft_ports::MaybeSend;

/// A proof that a credential record was written where it is kept. See the module.
pub trait Kept: MaybeSend {}
