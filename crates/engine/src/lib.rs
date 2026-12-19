//! # firecraft-engine (layer L4)
//!
//! The session, connections, the command registry, the safety policy, jobs, the activity log
//! with undo, and the cost meter. Everything the user can do is a command registered here and
//! invoked the same way by the interface, the CLI and tests.
//!
//! May depend on layers L0 to L3. It must not depend on `ui`, on an adapter, or on an interface
//! library. It contains no `cfg(target_arch)` branches except the `Send` marker of ARC-041.
//! Command IDs are allocated in `registries/commands.txt` (QA-022).
