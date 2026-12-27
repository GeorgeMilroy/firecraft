//! # firecraft-engine (layer L4)
//!
//! The session, connections, the command registry, the safety policy, jobs, the activity log
//! with undo, and the cost meter. Everything the user can do is a command registered here and
//! invoked the same way by the interface, the CLI and tests.
//!
//! May depend on layers L0 to L3. It must not depend on `ui`, on an adapter, or on an interface
//! library. It contains no `cfg(target_arch)` branches except the `Send` marker of ARC-041.
//! Command IDs are allocated in `registries/commands.txt` (QA-022).
//!
//! ## Built so far (M0)
//!
//! - A command is a type implementing [`Command`]: typed [`Command::Params`] and
//!   [`Command::Output`], a static [`CommandMeta`], and an asynchronous `run` that receives a
//!   [`Context`] (the [`Ports`], progress and partial results, cancellation).
//! - The [`Registry`] holds commands with their types erased, refuses a duplicate or malformed
//!   ID, and lists each [`CommandSpec`], with the JSON Schemas of its parameters and result, in
//!   order of ID.
//! - The [`Engine`] invokes a command only for a named caller: [`Engine::by`] gives an
//!   [`Invoker`], which invokes by ID with JSON parameters ([`Invoker::invoke`]) or by type
//!   ([`Invoker::call`]). Either returns an [`Invocation`] at once; the command runs as a task on
//!   the `Spawner` port. The handle delivers [`Event`]s in the order its module documents; it
//!   can be polled without blocking ([`Invocation::try_next`], once per frame in the
//!   interface), awaited ([`Invocation::next`], [`Invocation::outcome`], in the CLI) and
//!   cancelled ([`Invocation::cancel`], or a [`Canceller`] from elsewhere). The handle is the
//!   invocation's one consumer, and the queue behind it is bounded (see [`Invocation`]'s module
//!   documentation).
//! - The optional [`Notify`] given to [`Engine::new`] is called when an invocation has events
//!   after having none, and when it ends, so that the interface repaints on demand only
//!   (ARC-043).
//! - Each invocation's start and outcome are logged through the [`Logger`](firecraft_ports::Logger)
//!   of the ports: the command ID, its effect, the duration, and on failure the error's category
//!   and code; never parameters or results (ARC-081).
//! - [`commands::registry`] builds the registry of the built-in commands: `app.info`
//!   ([`commands::AppInfo`]), which reports the [`BuildInfo`] and the platform's capabilities
//!   that the composition root passes in an [`About`], and the settings and local-data commands
//!   of M1 (`settings.*`, `data.*`).
//!
//! ## Added in M1
//!
//! - The local store ([`StorePorts`], [`StoreState`]): opened when first needed, or by
//!   [`Engine::open_store`]; one command holds it at a time.
//! - The safety policy ([`safety`]): every `write` or `destructive` invocation passes one gate
//!   before its body can run (ARC-033), and an interactive-only command is refused to scripts,
//!   automation clients and the assistant (ARC-039). A command that requires a confirmation runs
//!   only when the caller gives exactly the text it names (SEC-124, [`Options`]).
//! - [`settings`]: the typed settings, their table, and the settings file (LOC-040, LOC-045).
//! - [`Changes`]: what the interface must read again ([`Engine::take_changes`]).
//! - [`connections`]: the saved connections, the token driver that holds a source for each,
//!   and the join that hands the clients an `HttpClient` for a connection; the connection
//!   commands and `projects.list` ([`commands::connections`], [`commands::projects`]).
//!
//! ## Added in M2
//!
//! - [`firestore`]: the one way a command reaches Firestore for a connection, and the Firestore
//!   read commands ([`commands::firestore`]).
//! - [`meter`]: the session meter every Firestore call reports to, read and reset by
//!   `usage.session.*` ([`commands::usage`]); an invocation names its tab through
//!   [`Invoker::in_tab`] (PRD-050).
//!
//! - The web vault ([`commands::vault`]): `vault.status`, `vault.unlock` and `vault.passphrase.*`,
//!   and `connections.save_credential`; a locked tab's store fails with `vault.locked`, and
//!   [`Engine::vault_state`] says which state the vault is in (SEC-129).
//!
//! The engine uses no runtime directly: tasks go to the `Spawner` port, time comes from the
//! `Clock` port, so the same code runs on desktop, in the browser and under the fakes.

mod about;
mod command;
pub mod commands;
pub mod connections;
mod dispatch;
mod engine;
pub mod firestore;
mod given;
mod invocation;
mod local;
pub mod meter;
pub mod params;
mod recorded;
mod registry;
pub mod safety;
pub mod secret;
pub mod settings;
mod spec;

pub use about::{About, BuildInfo};
pub use command::{Command, ConfirmText, Confirmation, Context, Ports};
pub use connections::{ConnectionChanges, NetworkPorts};
pub use dispatch::{CONFIRMATION_REQUIRED, Options};
pub use engine::{Engine, Invoker, NOT_FOUND};
/// The most bytes a service account key file or an OAuth client file may hold (CON-010,
/// CON-129, SEC-061): a larger one is refused before it is read.
pub use firecraft_auth::MAX_KEY_FILE_BYTES;
/// The state of the web vault, for [`Engine::vault_state`].
pub use firecraft_ports::VaultState;
/// How the store keeps a second instance from writing, for [`StorePorts`].
pub use firecraft_store::Fencing;
/// Where credentials are kept, for [`StorePorts`].
pub use firecraft_store::keeping::CredentialHome;
pub use given::{Given, Going, LeadsTo, StatedChange};
pub use invocation::{
    CANCELLED, Canceller, Event, Invocation, Next, Notify, PANICKED, PARTIAL_RESULTS_CAPACITY,
    PartialResult, Progress, Waiting,
};
pub use local::{Changes, STORE_UNAVAILABLE, StorePorts, StoreSource, StoreState};
// Retention as the engine runs it, and where the app runs for its limits (LOC-032, SEC-079).
pub use firecraft_store::retention::Place;
pub use local::retention::{RemovedRecords, RetentionReport, SETTINGS_UNREADABLE};
pub use recorded::{Recorded, RunRecord};
pub use registry::Registry;
pub use safety::{Caller, ConnectionMarks, NamedResource};
pub use secret::SecretText;
pub use spec::{CommandMeta, CommandSpec, StoreNeed};

#[cfg(test)]
mod caller_tests;

#[cfg(test)]
mod properties;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod store_tests;
