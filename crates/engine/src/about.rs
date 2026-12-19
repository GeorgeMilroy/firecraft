//! What the program knows about its own build and platform, for `app.info` (ARC-083, ARC-022).

use firecraft_ports::{CapabilityReport, PlatformKind};

/// The version, commit and date of a build.
///
/// The engine's build script records the commit and that commit's date (or `SOURCE_DATE_EPOCH`),
/// so the same sources always give the same values; see `crates/engine/build.rs`. The engine is
/// the one crate that every app links, so this is the one place they come from. The composition
/// root reads [`BuildInfo::this_build`] and hands it to the engine as a value, which lets tests
/// pass fixed values instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BuildInfo {
    /// The release version, such as `0.0.1`.
    pub version: &'static str,
    /// The full commit hash, or [`BuildInfo::UNKNOWN`] outside a Git checkout.
    pub commit: &'static str,
    /// The commit's date as `YYYY-MM-DD` in UTC, or [`BuildInfo::UNKNOWN`].
    pub date: &'static str,
}

impl BuildInfo {
    /// What a value the build could not find shows as.
    pub const UNKNOWN: &'static str = "unknown";

    /// The values recorded when this program was built.
    #[must_use]
    pub const fn this_build() -> Self {
        Self {
            version: env!("CARGO_PKG_VERSION"),
            commit: env!("FIRECRAFT_BUILD_COMMIT"),
            date: env!("FIRECRAFT_BUILD_DATE"),
        }
    }
}

/// What the composition root tells the engine about the program: its build, the kind of
/// platform, and what the adapters it wired can do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct About {
    /// The build.
    pub build: BuildInfo,
    /// Desktop or web.
    pub platform: PlatformKind,
    /// The adapters' capability report (ARC-022).
    pub capabilities: CapabilityReport,
}
