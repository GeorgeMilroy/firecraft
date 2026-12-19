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
//! - The [`Engine`] invokes a command by ID with JSON parameters ([`Engine::invoke`]) or by type
//!   ([`Engine::call`]). Either returns an [`Invocation`] at once; the command runs as a task on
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
//! - [`commands::registry`] builds the registry of the built-in commands: so far `app.info`
//!   ([`commands::AppInfo`]), which reports the [`BuildInfo`] and the platform's capabilities
//!   that the composition root passes in an [`About`].
//!
//! The engine uses no runtime directly: tasks go to the `Spawner` port, time comes from the
//! `Clock` port, so the same code runs on desktop, in the browser and under the fakes.

mod about;
mod command;
pub mod commands;
mod engine;
mod invocation;
pub mod params;
mod registry;
mod spec;

pub use about::{About, BuildInfo};
pub use command::{Command, Context, Ports};
pub use engine::{Engine, NOT_FOUND};
pub use invocation::{
    CANCELLED, Canceller, Event, Invocation, Next, Notify, PANICKED, PARTIAL_RESULTS_CAPACITY,
    PartialResult, Progress,
};
pub use registry::Registry;
pub use spec::{CommandMeta, CommandSpec};

#[cfg(test)]
mod properties;

#[cfg(test)]
mod tests;
