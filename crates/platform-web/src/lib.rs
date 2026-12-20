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
//! `browser` module, which exists only in the WebAssembly build because the browser's handles
//! are not `Send` and the desktop build requires it of every port; and the `page` module, also
//! WebAssembly only, through which the browser app reaches the document: whether it is framed by
//! another origin (SEC-075), its canvas, the user's motion and pointer preferences, and the
//! marks and messages it leaves in the page. The [`capabilities`] report and the reading of
//! response headers ([`headers`]) are plain data and compile everywhere, so desktop tests check
//! them.
//!
//! What can be tested without a browser lives in `firecraft-ports` (the egress policy, the request
//! and header rules, redirect decisions) and is tested there. The code in `browser` itself is
//! checked by the compiler for `wasm32` only; running it needs a browser test harness, which a
//! later work package brings.

#[cfg(target_arch = "wasm32")]
mod browser;
pub mod headers;
#[cfg(target_arch = "wasm32")]
pub mod page;

#[cfg(target_arch = "wasm32")]
pub use browser::{BrowserClock, BrowserRandom, BrowserSpawner, WebHttpClient};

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
            | PortKind::LogSink => Support::Supported,
            PortKind::Process => Support::Unsupported(reasons::BROWSER_CANNOT_RUN_PROGRAMS),
            PortKind::LocalListener => Support::Unsupported(reasons::BROWSER_CANNOT_LISTEN),
            PortKind::KeyProtector
            | PortKind::Signer
            | PortKind::KvStore
            | PortKind::Files
            | PortKind::FilePicker
            | PortKind::Opener
            | PortKind::InstanceLock => not_built,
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
    use super::{REDIRECT_TARGET, capabilities};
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
}
