//! # firecraft-platform-web (adapter)
//!
//! Browser implementations of the ports: `fetch`, WebCrypto, IndexedDB, file pickers, the task
//! queue and the Web Locks API. It must compile for `wasm32-unknown-unknown` (ARC-012), and it
//! also compiles on desktop targets so that workspace-wide checks cover it.
//!
//! May depend only on `firecraft-model` and `firecraft-ports` (ARC-010). Only the browser app may
//! depend on it. It must not depend on any other FireCraft crate or on an interface library.
//!
//! The log sink of the web build is `firecraft_ports::RingBufferSink`, which needs no browser API
//! (ARC-080).
//!
//! Built so far: `WebHttpClient`, `BrowserClock`, `BrowserRandom` and `BrowserSpawner`, in the
//! `browser` module; the store's `KvStore` on IndexedDB (`IndexedDbStore`, in `kv`) and the
//! `InstanceLock` on Web Locks (`WebInstanceLock`, in `lock`), whose layout and errors are the
//! plain data of [`indexeddb`]; which exists only in the WebAssembly build because the browser's handles
//! are not `Send` and the desktop build requires it of every port; and the `page` module, also
//! WebAssembly only, through which the browser app reaches the document: whether it is framed by
//! another origin (SEC-075), its canvas, the user's motion and pointer preferences, and the
//! marks and messages it leaves in the page; and the files the user chooses (`WebFilePicker`,
//! `BlobSource`, `DownloadSink`, in [`files`], whose plain-data rules compile everywhere). The
//! [`capabilities`] report and the reading of
//! response headers ([`headers`]) are plain data and compile everywhere, so desktop tests check
//! them.
//!
//! What can be tested without a browser lives in `firecraft-ports` (the egress policy, the request
//! and header rules, redirect decisions) and is tested there. The code in `browser` itself is
//! checked by the compiler for `wasm32` only; running it needs a browser test harness, which a
//! later work package brings.

#[cfg(target_arch = "wasm32")]
mod browser;
pub mod files;
pub mod headers;
pub mod indexeddb;
#[cfg(target_arch = "wasm32")]
pub mod kv;
#[cfg(target_arch = "wasm32")]
pub mod lock;
#[cfg(target_arch = "wasm32")]
pub mod page;

#[cfg(target_arch = "wasm32")]
pub use browser::{BrowserClock, BrowserRandom, BrowserSpawner, WebHttpClient};
#[cfg(target_arch = "wasm32")]
pub use files::web::{BlobSource, DownloadSink, WebFilePicker};
#[cfg(target_arch = "wasm32")]
pub use kv::IndexedDbStore;
#[cfg(target_arch = "wasm32")]
pub use lock::{WebInstanceGuard, WebInstanceLock};

use firecraft_ports::capability::{operations, reasons};
use firecraft_ports::{CapabilityReport, PlatformKind, PortKind, Support};

/// The operation of `HttpClient` that the browser cannot perform: reading where a redirect
/// points. `fetch` with `redirect: "manual"` returns an opaque response that hides the target.
pub const REDIRECT_TARGET: &str = operations::REDIRECT_TARGET;

/// The kind of platform these adapters serve, for `app.info` (ARC-083).
pub const PLATFORM: PlatformKind = PlatformKind::Web;

/// What the browser adapters can do (ARC-022).
#[must_use]
pub fn capabilities() -> CapabilityReport {
    let not_built = Support::Unsupported(reasons::NOT_BUILT_YET);
    let mut report = CapabilityReport::new();
    for port in PortKind::ALL {
        let support = match port {
            // The log is the ring buffer of `firecraft-ports`, which needs nothing from the
            // browser (ARC-080).
            PortKind::HttpClient
            | PortKind::Clock
            | PortKind::Random
            | PortKind::Spawner
            | PortKind::LogSink
            | PortKind::KvStore
            | PortKind::InstanceLock
            | PortKind::Files
            | PortKind::FilePicker => Support::Supported,
            PortKind::Process => Support::Unsupported(reasons::BROWSER_CANNOT_RUN_PROGRAMS),
            PortKind::LocalListener => Support::Unsupported(reasons::BROWSER_CANNOT_LISTEN),
            // A page cannot read the temporary directory where the Firebase CLI writes its hub
            // locator files (KC-019): the web app asks the hub on its port alone (CON-030).
            PortKind::HubLocators => {
                Support::Unsupported(reasons::BROWSER_CANNOT_READ_TEMPORARY_FILES)
            }
            PortKind::KeyProtector | PortKind::Signer | PortKind::Opener => not_built,
        };
        report = report.with(port, None, support);
    }
    report.with(
        PortKind::HttpClient,
        Some(REDIRECT_TARGET),
        Support::Unsupported(reasons::REDIRECT_HIDDEN_BY_BROWSER),
    )
}

#[cfg(test)]
mod tests {
    use super::{PLATFORM, REDIRECT_TARGET, capabilities};
    use firecraft_ports::capability::{operations, reasons};
    use firecraft_ports::{PortKind, Support};
    use firecraft_testkit::covers;

    #[test]
    fn the_report_covers_every_port_and_says_why_the_browser_cannot() {
        covers!("ARC-022");
        let report = capabilities();
        assert!(report.missing_ports().is_empty());
        for (port, reason) in [
            (PortKind::Process, "platform.browser_cannot_run_programs"),
            (PortKind::LocalListener, "platform.browser_cannot_listen"),
            (
                PortKind::HubLocators,
                "platform.browser_cannot_read_temporary_files",
            ),
        ] {
            match report.support(port, None) {
                Some(Support::Unsupported(code)) => assert_eq!(code.as_str(), reason),
                other => panic!("{port:?}: {other:?}"),
            }
        }
        assert!(matches!(
            report.support(PortKind::HttpClient, Some(REDIRECT_TARGET)),
            Some(Support::Unsupported(_))
        ));
        assert_eq!(
            report.support(PortKind::HttpClient, None),
            Some(Support::Supported)
        );
    }

    #[test]
    fn the_report_gives_only_reasons_and_operations_the_interface_names() {
        // The interface puts every reason of `reasons::ALL` and every operation of
        // `operations::ALL` into words, and its tests hold it to both lists.
        covers!("ARC-022", "PRD-003");
        for entry in capabilities().entries() {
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
    fn the_report_matches_the_checked_in_matrix() {
        // A capability of the browser cannot appear or disappear without a change to the
        // checked-in copy, which a reviewer sees. One column: the browser, whichever it is; an
        // operation that differs from its port has a line of its own, `port/operation`.
        covers!("ARC-046", "ARC-022");
        let rows: Vec<Vec<&str>> = MATRIX
            .lines()
            .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
            .map(|line| line.split_whitespace().collect())
            .collect();
        let report = capabilities();
        let mut reported: Vec<Vec<String>> = PortKind::ALL
            .iter()
            .map(|port| {
                let support = report.support(*port, None).unwrap();
                vec![port.as_str().to_owned(), cell(support).to_owned()]
            })
            .collect();
        for entry in report.entries() {
            if let Some(operation) = entry.operation {
                reported.push(vec![
                    format!("{}/{operation}", entry.port.as_str()),
                    cell(entry.support).to_owned(),
                ]);
            }
        }
        let reported: Vec<Vec<&str>> = reported
            .iter()
            .map(|row| row.iter().map(String::as_str).collect())
            .collect();
        assert_eq!(rows, reported, "capabilities.txt and capabilities differ");
        assert_eq!(PLATFORM.as_str(), "web");
    }
}
