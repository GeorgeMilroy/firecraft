//! # firecraft-model (layer L0)
//!
//! Data types and pure logic shared by every other crate. Nothing here performs I/O, awaits,
//! reads the clock or generates randomness: time and random values reach this crate as arguments
//! (ARC-014), which keeps it deterministic and testable without fakes.
//!
//! It must not depend on any other FireCraft crate (except `firecraft-testkit`, as a
//! dev-dependency) or on an interface library. Each external dependency must be on the allow list
//! that `cargo xtask layers` enforces.

pub mod command;
pub mod error;
pub mod secret;
pub mod time;

pub use command::{CommandId, CommandIdError, Effect, ParseEffectError, ParseRunsAsError, RunsAs};
pub use error::{Category, Error, ErrorCode, Fact, FactValue, Retry};
pub use secret::SecretBytes;
pub use time::{MonotonicTime, UtcTime};
