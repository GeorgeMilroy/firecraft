//! # firecraft-platform-native (adapter)
//!
//! Desktop implementations of the ports: HTTP, the OS keychain, `redb`, files, dialogs,
//! processes, the loopback listener, the task spawner and the instance lock.
//!
//! May depend only on `firecraft-model` and `firecraft-ports` (ARC-010). Only the desktop app and
//! the CLI may depend on it. It must not depend on any other FireCraft crate or on an interface
//! library.
//!
//! Built so far: [`NativeHttpClient`], [`SystemClock`], [`OsRandom`], [`TokioSpawner`] and the
//! rotating log, [`RotatingFileSink`] in the location [`log_directory`] gives. The
//! other ports arrive with the stages that need them; until then [`capabilities`] reports them
//! as not built, and the apps wire them to `firecraft_ports::Unsupported`.
//!
//! The adapters are compiled for desktop targets only; for WebAssembly the crate holds just the
//! capability report, which is plain data.

#[cfg(not(target_arch = "wasm32"))]
pub mod http;
#[cfg(not(target_arch = "wasm32"))]
pub mod log;
#[cfg(not(target_arch = "wasm32"))]
pub mod system;

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod properties;

use firecraft_ports::capability::reasons;
use firecraft_ports::{CapabilityReport, PlatformKind, PortKind, Support};

/// The kind of platform these adapters serve, for `app.info` (ARC-083).
pub const PLATFORM: PlatformKind = PlatformKind::Desktop;

#[cfg(not(target_arch = "wasm32"))]
pub use http::NativeHttpClient;
#[cfg(not(target_arch = "wasm32"))]
pub use log::{RotatingFileSink, RotationPolicy, log_directory};
#[cfg(not(target_arch = "wasm32"))]
pub use system::{OsRandom, SystemClock, TokioSpawner};

/// What the desktop adapters can do (ARC-022).
#[must_use]
pub fn capabilities() -> CapabilityReport {
    let not_built = Support::Unsupported(reasons::NOT_BUILT_YET);
    let mut report = CapabilityReport::new();
    for port in PortKind::ALL {
        let support = match port {
            PortKind::HttpClient
            | PortKind::Clock
            | PortKind::Random
            | PortKind::Spawner
            | PortKind::LogSink => Support::Supported,
            PortKind::KeyProtector
            | PortKind::Signer
            | PortKind::KvStore
            | PortKind::Files
            | PortKind::FilePicker
            | PortKind::Opener
            | PortKind::Process
            | PortKind::LocalListener
            | PortKind::InstanceLock => not_built,
        };
        report = report.with(port, None, support);
    }
    report
}
