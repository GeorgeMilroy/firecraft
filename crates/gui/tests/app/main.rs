//! The application over an engine that reaches fakes only.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test code: a failed unwrap is the report"
)]

mod adding;
mod firestore;
mod firestore_states;
mod home;
mod overview;
mod pictures;
mod rig;
mod shell;
