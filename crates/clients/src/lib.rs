//! # firecraft-clients (layer L2)
//!
//! Typed REST clients for Firestore, Identity Toolkit, the Realtime Database, Cloud Storage,
//! project discovery and the emulator hub.
//!
//! May depend only on `firecraft-model` and `firecraft-ports`. It must not depend on the other L2
//! crate (`auth`), on any higher layer, on an adapter or on an interface library. Every request
//! goes out through the `HttpClient` port (ARC-021), never through an HTTP library directly.
//!
//! A client takes `&dyn HttpClient` and sends plain requests of the right destination class. It
//! adds no `Authorization` header, no `x-goog-user-project` header and asks for no scope: the
//! `HttpClient` the engine hands over attaches the token and the quota project, and renews once
//! after a 401 (`firecraft_auth::driver`). A client never follows a redirect.
//!
//! In M1:
//!
//! - [`refusal`]: Google's error answer read into a typed [`Refusal`] (ARC-051, CON-103);
//! - [`remedy`]: what to do about it, the role table and the copyable `gcloud` command;
//! - [`projects`]: the Firebase projects an account can reach, and a project's number
//!   (CON-024, CON-110);
//! - [`probes`]: the connection test of CON-002.

pub mod exchange;
mod join;
pub mod json;
pub mod probes;
pub mod projects;
pub mod received;
pub mod refusal;
pub mod remedy;
pub mod request;

pub use exchange::ClientError;
pub use probes::{ConnectionTest, CredentialKind, Service, ServiceResult, probe, test_connection};
pub use projects::{
    ListedProject, MAX_PAGES, PageToken, ProjectListing, ProjectPage, ProjectState, list_projects,
    list_projects_page, project_number,
};
pub use received::ReceivedText;
pub use refusal::{Refusal, RefusalKind};
pub use remedy::{Principal, Remedy, Role, ServiceName, command, remedy, role_for};
pub use request::{ProjectId, ProjectNumber, Request};
