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
//! - [`probes`]: the connection test of CON-002;
//! - [`emulators`]: finding running emulators and testing an emulator connection (CON-030,
//!   CON-117 to CON-120, CON-002), the admin token of a request to an emulator (CON-032), and the
//!   address of an emulator the user types (CON-031, CON-035, CON-121, CON-122).
//!
//! From M2:
//!
//! - [`retry`]: the request discipline of ARC-052 and ARC-053 that every client runs its requests
//!   through: retries with full-jitter backoff, the limits on attempts and time, and for a
//!   request that changes remote data the limit of each attempt and the deadline of its start;
//!   and which Firestore writes may be retried;
//! - [`firestore`]: the typed Firestore client: values on the wire, the database listing, the IDs
//!   of collections, the listing of paths without documents, every read of a document by name
//!   (`batchGet`) and every write (`commit`), each sent through [`retry`].

pub mod emulators;
pub mod exchange;
pub mod firestore;
mod join;
pub mod json;
pub mod probes;
pub mod projects;
pub mod received;
pub mod refusal;
pub mod remedy;
pub mod request;
pub mod retry;

pub use emulators::address::{
    AddedHosts, EmulatorAddress, EmulatorHost, Scheme, usable_address, usable_host,
};
pub use emulators::admin::{admin_authorization, attach_admin, check_emulator_request};
pub use emulators::check::{EmulatorResult, check_emulator, test_emulators};
pub use emulators::discovery::{
    Discovery, DiscoveryOptions, FoundBy, FoundEmulator, FoundHub, discover,
};
pub use emulators::requests::{EmulatorRequest, Target};
pub use emulators::{Cancellation, EmulatorPorts, EmulatorService, TimeLimit};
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
pub use retry::{
    Answered, Change, ChangeWatch, Failure, Idempotence, Retrier, RetryAttempts, RetryProgress,
    RetryWait,
};
