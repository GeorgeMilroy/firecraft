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
pub mod firestore;
pub mod http_date;
pub mod json;
pub mod literal;
pub mod log;
pub mod outside;
pub mod secret;
pub mod time;
pub mod typed_json;

#[cfg(test)]
mod properties;

pub use command::{
    CommandId, CommandIdError, Confirm, Effect, ParseEffectError, ParseRunsAsError, RunsAs, Scope,
    Undo,
};
pub use error::{Category, DeclaredName, Error, ErrorCode, Fact, FactItem, FactValue, Retry};
pub use literal::{Literal, StaticText, must_escape};
pub use log::{Level, Record, SourceLocation};
pub use outside::OutsideText;
pub use secret::SecretBytes;
pub use time::{CivilDate, CivilDateTime, MonotonicTime, UtcTime};
