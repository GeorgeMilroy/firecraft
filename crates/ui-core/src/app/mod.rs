//! The application's models and words: the workspace, the connections, the preferences, and what
//! each place says of what the engine answered. The module names are those of `firecraft-ui`'s
//! `app`, which draws them.

pub mod about;
pub mod add;
pub mod asked;
pub mod capability;
pub mod confirming;
pub mod connections;
pub mod data;
pub mod diagnostics;
pub mod emulators;
pub mod exporting_log;
pub mod following;
pub mod front;
pub mod google;
pub mod home;
pub mod importing;
pub mod kept;
pub mod layout;
pub mod old_key;
pub mod overview;
pub mod page;
pub mod palette;
pub mod persist;
pub mod preferences;
pub mod privacy;
pub mod settings;
pub mod shell;
pub mod stored;
pub mod suggest;
pub mod vault;
pub mod view;
pub mod window;
pub mod workspace;

use crate::appearance::{Motion, Pointer};

/// What the platform reports about the user's preferences, passed with every frame because it
/// may change while the app runs. A platform that cannot tell passes the default. The user's
/// own settings win over it (see `Preferences::appearance`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct System {
    /// Whether the operating system or browser asks for reduced motion, or `None` when the host
    /// cannot read that setting (Linux at this stage, a browser without `matchMedia`, or
    /// readings that never succeeded). Then "Follow the system" means full motion, and Settings
    /// says so (PRD-003). A host that has not read the setting yet passes reduced motion, so
    /// that a user who asked for it never sees motion while the host finds out.
    pub motion: Option<Motion>,
    /// Whether the primary pointer is coarse (a touch screen).
    pub pointer: Pointer,
}
