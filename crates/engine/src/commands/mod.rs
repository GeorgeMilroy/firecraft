//! The built-in commands, and the registry that holds them all.
//!
//! Every ID registered here is allocated in `registries/commands.txt` (QA-022); a test compares
//! the two. The file is append-only, so a command that is withdrawn (ARC-031) keeps its line and
//! is listed in [`WITHDRAWN`] instead.

mod app_info;

pub use app_info::{AppInfo, AppInfoOutput, AppInfoParams, CapabilityInfo};

use firecraft_model::Error;

use crate::about::About;
use crate::registry::Registry;

/// Commands that were registered once and have been withdrawn, with the release that withdrew
/// each. Their IDs stay allocated in `registries/commands.txt` and are never reused.
pub const WITHDRAWN: &[Withdrawn] = &[];

/// A withdrawn command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Withdrawn {
    /// The command ID.
    pub id: &'static str,
    /// The release that withdrew it, such as `0.4.0`.
    pub release: &'static str,
}

/// A registry holding every built-in command.
///
/// # Errors
///
/// `Internal` if two commands share an ID or one is malformed, which a test rules out.
pub fn registry(about: About) -> Result<Registry, Error> {
    let mut registry = Registry::new();
    registry.register(AppInfo::new(about))?;
    Ok(registry)
}
