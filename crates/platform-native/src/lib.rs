//! # firecraft-platform-native (adapter)
//!
//! Desktop implementations of the ports: HTTP, the OS keychain, `redb`, files, dialogs,
//! processes, the loopback listener, the task spawner and the instance lock.
//!
//! May depend only on `firecraft-model` and `firecraft-ports` (ARC-010). Only the desktop app and
//! the CLI may depend on it. It must not depend on any other FireCraft crate or on an interface
//! library.
//!
//! Built so far: [`NativeHttpClient`], [`SystemClock`], [`OsRandom`], [`TokioSpawner`],
//! [`NativeProcess`], the rotating log, [`RotatingFileSink`] in the location [`log_directory`]
//! gives, the vault: [`DesktopKeyProtector`] over the keychain (Windows and macOS) and
//! [`DesktopSigner`], the store's adapters in the location [`store_directory`] gives:
//! [`RedbStore`] for `KvStore` and [`FileInstanceLock`] for `InstanceLock`, for a Google
//! sign-in [`NativeLocalListener`] and [`NativeOpener`], the files the user chooses:
//! [`NativeFilePicker`] with [`PathSource`] and [`PathSink`], and for emulator discovery
//! [`NativeHubLocators`]. Beside the ports,
//! [`SystemMotion`] reads whether the operating system asks for reduced motion. The
//! other ports arrive with the stages that need them; until then [`capabilities`] reports them
//! as not built, and the apps wire them to `firecraft_ports::Unsupported`.
//!
//! The adapters are compiled for desktop targets only; for WebAssembly the crate holds just the
//! capability report, which is plain data.

#[cfg(not(target_arch = "wasm32"))]
pub mod files;
#[cfg(not(target_arch = "wasm32"))]
pub mod http;
#[cfg(not(target_arch = "wasm32"))]
pub mod instance;
#[cfg(not(target_arch = "wasm32"))]
pub mod kv;
#[cfg(not(target_arch = "wasm32"))]
pub mod listener;
#[cfg(not(target_arch = "wasm32"))]
pub mod local_time;
#[cfg(not(target_arch = "wasm32"))]
pub mod locators;
#[cfg(not(target_arch = "wasm32"))]
pub mod log;
#[cfg(not(target_arch = "wasm32"))]
pub mod motion;
#[cfg(not(target_arch = "wasm32"))]
pub mod opener;
#[cfg(not(target_arch = "wasm32"))]
pub mod paths;
#[cfg(not(target_arch = "wasm32"))]
pub mod process;
#[cfg(not(target_arch = "wasm32"))]
mod reply;
/// The test routing and egress record of QA-057: only in a build with the test-only `testkit`
/// feature (ARC-091).
#[cfg(all(feature = "testkit", not(target_arch = "wasm32")))]
mod routing;
#[cfg(not(target_arch = "wasm32"))]
pub mod second_start;
#[cfg(not(target_arch = "wasm32"))]
pub mod store_setup;
#[cfg(not(target_arch = "wasm32"))]
pub mod system;
/// The stand-in browser of a Google sign-in in a test build's program (QA-057): only in a build
/// with the test-only `testkit` feature (ARC-091).
#[cfg(all(feature = "testkit", not(target_arch = "wasm32")))]
pub mod test_browser;
/// The hurried clock of a test build's program (QA-057): only in a build with the test-only
/// `testkit` feature (ARC-091).
#[cfg(all(feature = "testkit", not(target_arch = "wasm32")))]
pub mod test_clock;
#[cfg(not(target_arch = "wasm32"))]
pub mod vault;

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod properties;

use firecraft_ports::capability::reasons;
use firecraft_ports::{CapabilityReport, PlatformKind, PortKind, Support};

/// The kind of platform these adapters serve, for `app.info` (ARC-083).
pub const PLATFORM: PlatformKind = PlatformKind::Desktop;

/// Whether this build compiled the test kit's endpoint redirection and egress record (QA-057),
/// that is this crate's test-only `testkit` feature. For the self-test of packaged artifacts
/// (QA-054), which fails when it is true: no release build may hold the routing (ARC-091), and
/// cargo's feature unification can turn this crate's feature on without the app's own.
pub const TEST_ROUTING: bool = cfg!(feature = "testkit");

#[cfg(not(target_arch = "wasm32"))]
pub use files::{FilterLabels, NativeFilePicker, PathSink, PathSource};
#[cfg(not(target_arch = "wasm32"))]
pub use http::NativeHttpClient;
#[cfg(not(target_arch = "wasm32"))]
pub use instance::FileInstanceLock;
#[cfg(not(target_arch = "wasm32"))]
pub use kv::RedbStore;
#[cfg(not(target_arch = "wasm32"))]
pub use listener::NativeLocalListener;
#[cfg(not(target_arch = "wasm32"))]
pub use local_time::SystemTimeFormat;
#[cfg(not(target_arch = "wasm32"))]
pub use locators::NativeHubLocators;
#[cfg(not(target_arch = "wasm32"))]
pub use log::{RotatingFileSink, RotationPolicy, log_directory};
#[cfg(not(target_arch = "wasm32"))]
pub use motion::SystemMotion;
#[cfg(not(target_arch = "wasm32"))]
pub use opener::NativeOpener;
#[cfg(not(target_arch = "wasm32"))]
pub use paths::store_directory_for;
#[cfg(not(target_arch = "wasm32"))]
pub use process::NativeProcess;
#[cfg(not(target_arch = "wasm32"))]
pub use second_start::{FirstStart, Show, Start, begin};
#[cfg(not(target_arch = "wasm32"))]
pub use store_setup::StoreSetup;
#[cfg(not(target_arch = "wasm32"))]
pub use system::{OsRandom, SystemClock, TokioSpawner, enable_drivers};
#[cfg(not(target_arch = "wasm32"))]
pub use vault::{DesktopKeyProtector, DesktopSigner, SystemKeychain};

/// The desktop systems, each with the capabilities its adapters report (ARC-046).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DesktopSystem {
    /// Windows.
    Windows,
    /// macOS.
    MacOs,
    /// Linux, a tier-1 desktop platform from M11.
    Linux,
}

impl DesktopSystem {
    /// Every desktop system, in the order of the columns of `capabilities.txt`.
    pub const ALL: [Self; 3] = [Self::Windows, Self::MacOs, Self::Linux];

    /// The system this build runs on; Linux stands for any system that is not Windows or macOS.
    pub const CURRENT: Self = if cfg!(target_os = "windows") {
        Self::Windows
    } else if cfg!(target_os = "macos") {
        Self::MacOs
    } else {
        Self::Linux
    };

    /// The system's name as `std::env::consts::OS` gives it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::MacOs => "macos",
            Self::Linux => "linux",
        }
    }
}

/// The store directory of spec 004, section 3, for this system and user (LOC-005, LOC-006).
/// Nothing is created: [`RedbStore::open`] and [`FileInstanceLock`] create it when they need it.
///
/// # Errors
///
/// `Unsupported` with code `store.no_location` when the environment does not say where the
/// user's folders are.
#[cfg(not(target_arch = "wasm32"))]
pub fn store_directory() -> Result<std::path::PathBuf, firecraft_model::Error> {
    store_directory_for(paths::Os::current(), |name| std::env::var_os(name)).ok_or_else(|| {
        firecraft_model::Error::new(
            firecraft_model::Category::Unsupported,
            firecraft_model::error_code!("store.no_location"),
        )
    })
}

/// What the desktop adapters can do on the system this build runs on (ARC-022).
#[must_use]
pub fn capabilities() -> CapabilityReport {
    capabilities_on(DesktopSystem::CURRENT)
}

/// What the desktop adapters can do on `system` (ARC-022), so that the test of ARC-046 compares
/// every system's report with the checked-in matrix on any machine.
#[must_use]
pub fn capabilities_on(system: DesktopSystem) -> CapabilityReport {
    let not_built = Support::Unsupported(reasons::NOT_BUILT_YET);
    let mut report = CapabilityReport::new();
    for port in PortKind::ALL {
        let support = match port {
            PortKind::HttpClient
            | PortKind::Clock
            | PortKind::Random
            | PortKind::Spawner
            | PortKind::LogSink
            | PortKind::Process
            | PortKind::Signer
            | PortKind::KvStore
            | PortKind::InstanceLock
            | PortKind::Opener
            | PortKind::LocalListener
            | PortKind::Files
            | PortKind::FilePicker
            | PortKind::HubLocators => Support::Supported,
            // The keychain stores exist for Windows and macOS; Linux's is KC-178, in M11.
            PortKind::KeyProtector => match system {
                DesktopSystem::Windows | DesktopSystem::MacOs => Support::Supported,
                DesktopSystem::Linux => not_built,
            },
        };
        report = report.with(port, None, support);
    }
    report
}

#[cfg(test)]
mod tests {
    use super::{DesktopSystem, capabilities, capabilities_on};
    use firecraft_ports::capability::{operations, reasons};
    use firecraft_ports::{PortKind, Support};
    use firecraft_testkit::covers;

    #[test]
    fn the_report_covers_every_port_with_only_reasons_and_operations_the_interface_names() {
        // The interface puts every reason of `reasons::ALL` and every operation of
        // `operations::ALL` into words, and its tests hold it to both lists.
        covers!("ARC-022", "PRD-003");
        let report = capabilities();
        assert!(report.missing_ports().is_empty());
        for entry in report.entries() {
            if let Support::Unsupported(code) = entry.support {
                assert!(reasons::ALL.contains(&code), "{entry:?}");
            }
            if let Some(operation) = entry.operation {
                assert!(
                    operations::ALL.contains(&(entry.port, operation)),
                    "{entry:?}"
                );
            }
        }
    }

    /// The checked-in copy of the matrix (ARC-046).
    const MATRIX: &str = include_str!("../capabilities.txt");

    fn cell(support: Support) -> &'static str {
        match support {
            Support::Supported => "supported",
            Support::Unsupported(reason) => reason.as_str(),
        }
    }

    #[test]
    fn every_system_reports_what_the_checked_in_matrix_says() {
        // A capability cannot appear or disappear without a change to the checked-in copy, which
        // a reviewer sees. Every system's report is built here, so a machine of one system checks
        // the others' too.
        covers!("ARC-046", "ARC-022");
        let rows: Vec<Vec<&str>> = MATRIX
            .lines()
            .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
            .map(|line| line.split_whitespace().collect())
            .collect();
        let reported: Vec<Vec<&str>> = PortKind::ALL
            .iter()
            .map(|port| {
                let mut row = vec![port.as_str()];
                for system in DesktopSystem::ALL {
                    let support = capabilities_on(system).support(*port, None).unwrap();
                    row.push(cell(support));
                }
                row
            })
            .collect();
        assert_eq!(
            rows, reported,
            "capabilities.txt and capabilities_on differ"
        );
        // The report of this machine is its own column, and names no operation.
        assert_eq!(capabilities(), capabilities_on(DesktopSystem::CURRENT));
        assert_eq!(DesktopSystem::CURRENT.as_str(), std::env::consts::OS);
        for system in DesktopSystem::ALL {
            assert!(
                capabilities_on(system)
                    .entries()
                    .iter()
                    .all(|entry| entry.operation.is_none())
            );
        }
    }
}
