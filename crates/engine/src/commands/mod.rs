//! The built-in commands, and the registry that holds them all.
//!
//! Every ID registered here is allocated in `registries/commands.txt` (QA-022); a test compares
//! the two.

mod app_info;

pub use app_info::{AppInfo, AppInfoOutput, AppInfoParams, CapabilityInfo};

use firecraft_model::Error;

use crate::about::About;
use crate::registry::Registry;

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
