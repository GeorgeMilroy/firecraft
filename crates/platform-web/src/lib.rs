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
//! The vault (ADR-0005, LOC-067, SEC-003, SEC-076), WebAssembly only: `WebKeyProtector`, whose
//! keys are WebCrypto keys that script cannot read, kept in the object store `keys` of the
//! store's database; `WebSigner`, which holds a service account key for the session only as such
//! a key and returns a handle that names it; and `WebOpener`, which opens an `https` address in a
//! new browsing context. Under a passphrase (SEC-078) the keys are kept wrapped and unwrapped at
//! an unlock: [`passphrase`] derives, `vault_web` wraps, unwraps and prepares setting, changing and
//! removing it. Their names, choices and errors are the plain data of [`vault`]. The
//! [`storage`] module asks for and reads persistent storage (SEC-077).
//!
//! What the page has open in the browser's database and under the store's lock is recorded by
//! [`leaving`], whose one `pagehide` listener ends it when the page is left, so that a page the
//! browser keeps in its back/forward cache cannot make the next page's transactions wait
//! (LOC-069); its bookkeeping is plain data and compiles everywhere.
//!
//! What the page offers of what keeping data needs (a secure context, IndexedDB, WebCrypto, Web
//! Locks) is read once at start by [`basis`]: [`capabilities_here`] is the report of
//! [`capabilities`] as the page bears it out, and [`session_only`] decides from it whether the
//! app opens its store at all (SEC-125).
//!
//! Whether the page's origin is the deployment's canonical one (REL-034) is read at start by
//! [`canonical`], whose decision is plain data. Which browser the page runs in, as far as reaching
//! this computer from an HTTPS page goes (CON-030), is read by [`agent`], also plain data.
//!
//! What a host of the interface needs of the page beside its canvas: [`unsaved`] asks before the
//! page is left while an edit is unsaved (UX-365), [`drops`] hands over files dropped on it,
//! [`online`] tells whether the browser has a network (PRD-017), [`takeover`] lets one opening of
//! the store take it from another tab (ARC-045), [`clipboard`] writes the clipboard, and
//! [`graphics`] finds out that a toolkit has none to draw with (PRD-002). None of them names an
//! interface library, and what each decides is plain data.
//!
//! What can be tested without a browser lives in `firecraft-ports` (the egress policy, the request
//! and header rules, redirect decisions) and is tested there. The code in `browser` itself is
//! checked by the compiler for `wasm32` only; running it needs a browser test harness, which a
//! later work package brings.

pub mod agent;
pub mod basis;
#[cfg(target_arch = "wasm32")]
mod browser;
pub mod canonical;
pub mod clipboard;
pub mod drops;
pub mod files;
pub mod graphics;
pub mod headers;
pub mod indexeddb;
#[cfg(target_arch = "wasm32")]
pub mod kv;
pub mod leaving;
#[cfg(target_arch = "wasm32")]
mod listening;
#[cfg(target_arch = "wasm32")]
pub mod lock;
pub mod online;
#[cfg(target_arch = "wasm32")]
mod opener;
#[cfg(target_arch = "wasm32")]
pub mod page;
pub mod passphrase;
#[cfg(target_arch = "wasm32")]
mod protector;
#[cfg(target_arch = "wasm32")]
mod signer;
pub mod storage;
#[cfg(target_arch = "wasm32")]
mod subtle;
pub mod takeover;
pub mod unsaved;
pub mod vault;
#[cfg(target_arch = "wasm32")]
pub mod vault_web;

#[cfg(target_arch = "wasm32")]
pub use basis::capabilities_here;
pub use basis::{Basis, capabilities_with, session_only};
#[cfg(target_arch = "wasm32")]
pub use browser::{BrowserClock, BrowserRandom, BrowserSpawner, BrowserTimeFormat, WebHttpClient};
#[cfg(target_arch = "wasm32")]
pub use clipboard::WebClipboard;
#[cfg(target_arch = "wasm32")]
pub use files::web::{BlobSource, DownloadSink, WebFilePicker};
#[cfg(target_arch = "wasm32")]
pub use kv::{HeldKeys, IndexedDbStore};
#[cfg(target_arch = "wasm32")]
pub use lock::{WebInstanceGuard, WebInstanceLock};
#[cfg(target_arch = "wasm32")]
pub use opener::WebOpener;
#[cfg(target_arch = "wasm32")]
pub use protector::WebKeyProtector;
#[cfg(target_arch = "wasm32")]
pub use signer::WebSigner;
pub use takeover::TakeOver;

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
    let mut report = CapabilityReport::new();
    for port in PortKind::ALL {
        let support = match port {
            // The log is the ring buffer of `firecraft-ports`, which needs nothing from the
            // browser (ARC-080). The vault needs a secure context, IndexedDB and WebCrypto, the
            // lock Web Locks: this is the report of a page that offers them all, and
            // `basis::capabilities_with` gives the report of a page that lacks one (SEC-125).
            PortKind::HttpClient
            | PortKind::KeyProtector
            | PortKind::Signer
            | PortKind::Opener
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
        // The vault and the opener are built (SEC-003, SEC-076); a page that lacks what they
        // need is told at run time (SEC-125), not here.
        for port in [PortKind::KeyProtector, PortKind::Signer, PortKind::Opener] {
            assert_eq!(
                report.support(port, None),
                Some(Support::Supported),
                "{port:?}"
            );
        }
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
