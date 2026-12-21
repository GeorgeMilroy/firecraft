//! What the page offers of what keeping data needs (SEC-125): a secure context, IndexedDB,
//! WebCrypto and Web Locks. The browser app reads it once, before it opens the store, and starts
//! in session-only mode when anything is missing: it then saves nothing, and the interface names
//! what is missing from the capability report.
//!
//! The decisions are plain data and compile everywhere, so that desktop tests reach every
//! combination; only [`Basis::here`] reads the page, in the WebAssembly build.

use firecraft_model::{Error, ErrorCode};
use firecraft_ports::capability::reasons;
use firecraft_ports::{CapabilityReport, PortKind, Support};

use crate::indexeddb::{LOCKS_UNAVAILABLE, UNAVAILABLE};
use crate::vault::{INSECURE_CONTEXT, WEBCRYPTO_UNAVAILABLE};

/// What the page offers of what keeping data needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Basis {
    /// `window.isSecureContext`: without it the browser offers neither WebCrypto nor Web Locks
    /// (KC-300, KC-344).
    pub secure_context: bool,
    /// `window.indexedDB`, where the records and the keys are kept (LOC-067).
    pub indexeddb: bool,
    /// `crypto.subtle`, which holds every key (SEC-003).
    pub webcrypto: bool,
    /// `navigator.locks`, which keeps a second tab from writing (ARC-045).
    pub web_locks: bool,
}

impl Basis {
    /// A page that offers everything.
    pub const COMPLETE: Self = Self {
        secure_context: true,
        indexeddb: true,
        webcrypto: true,
        web_locks: true,
    };

    /// Why the page cannot keep data, as a reason of the capability report, or `None` when it
    /// can. One reason only, the first in this order: the secure context (whose absence also
    /// takes WebCrypto and Web Locks away, so it is the cause to name), IndexedDB, WebCrypto,
    /// Web Locks.
    #[must_use]
    pub const fn missing(self) -> Option<ErrorCode> {
        if !self.secure_context {
            Some(reasons::PAGE_NOT_SECURE)
        } else if !self.indexeddb {
            Some(reasons::BROWSER_WITHOUT_INDEXEDDB)
        } else if !self.webcrypto {
            Some(reasons::BROWSER_WITHOUT_WEBCRYPTO)
        } else if !self.web_locks {
            Some(reasons::BROWSER_WITHOUT_WEB_LOCKS)
        } else {
            None
        }
    }

    /// The reason each port that keeps data lacks on this page, or `None` for a port it can
    /// use. A page that is not a secure context lacks them all; otherwise each port lacks what
    /// it rests on: the store IndexedDB, the key protector IndexedDB and WebCrypto, the signer
    /// WebCrypto, the lock Web Locks.
    #[must_use]
    pub const fn lacks(self, port: PortKind) -> Option<ErrorCode> {
        if !self.secure_context {
            return match port {
                PortKind::KvStore
                | PortKind::KeyProtector
                | PortKind::Signer
                | PortKind::InstanceLock => Some(reasons::PAGE_NOT_SECURE),
                _ => None,
            };
        }
        match port {
            PortKind::KvStore if !self.indexeddb => Some(reasons::BROWSER_WITHOUT_INDEXEDDB),
            PortKind::KeyProtector if !self.indexeddb => Some(reasons::BROWSER_WITHOUT_INDEXEDDB),
            PortKind::KeyProtector | PortKind::Signer if !self.webcrypto => {
                Some(reasons::BROWSER_WITHOUT_WEBCRYPTO)
            }
            PortKind::InstanceLock if !self.web_locks => Some(reasons::BROWSER_WITHOUT_WEB_LOCKS),
            _ => None,
        }
    }

    /// The basis an adapter's refusal shows to be missing: the errors the vault and the lock
    /// give when the page lacks what they need (`keys.insecure_context`, `store.unavailable`,
    /// `keys.webcrypto_unavailable`, `store.locks_unavailable`). `None` for any other error.
    #[must_use]
    pub fn reason_of(error: &Error) -> Option<ErrorCode> {
        let code = error.code();
        if code == INSECURE_CONTEXT {
            Some(reasons::PAGE_NOT_SECURE)
        } else if code == UNAVAILABLE {
            Some(reasons::BROWSER_WITHOUT_INDEXEDDB)
        } else if code == WEBCRYPTO_UNAVAILABLE {
            Some(reasons::BROWSER_WITHOUT_WEBCRYPTO)
        } else if code == LOCKS_UNAVAILABLE {
            Some(reasons::BROWSER_WITHOUT_WEB_LOCKS)
        } else {
            None
        }
    }

    /// What the page offers, read from the page.
    #[cfg(target_arch = "wasm32")]
    #[must_use]
    pub fn here() -> Self {
        use wasm_bindgen::JsValue;

        let Some(window) = web_sys::window() else {
            return Self {
                secure_context: false,
                indexeddb: false,
                webcrypto: false,
                web_locks: false,
            };
        };
        let present = |object: &JsValue, name: &str| {
            js_sys::Reflect::get(object, &JsValue::from_str(name))
                .is_ok_and(|value| value.is_object())
        };
        let crypto = window.crypto().ok().map(JsValue::from);
        let navigator = JsValue::from(window.navigator());
        Self {
            secure_context: window.is_secure_context(),
            indexeddb: window.indexed_db().ok().flatten().is_some(),
            webcrypto: crypto.is_some_and(|crypto| present(&crypto, "subtle")),
            web_locks: present(&navigator, "locks"),
        }
    }
}

/// The browser's report ([`crate::capabilities`]) as this page bears it out: each port that keeps
/// data and lacks what it rests on is unsupported, with the reason (SEC-125, ARC-022). With
/// [`Basis::COMPLETE`] it is the checked-in matrix itself.
#[must_use]
pub fn capabilities_with(basis: Basis) -> CapabilityReport {
    let mut report = crate::capabilities();
    for port in PortKind::ALL {
        if let Some(reason) = basis.lacks(port) {
            report = report.with(port, None, Support::Unsupported(reason));
        }
    }
    report
}

/// What the browser's adapters can do on this page (ARC-022): [`capabilities_with`] the basis
/// read from the page.
#[cfg(target_arch = "wasm32")]
#[must_use]
pub fn capabilities_here() -> CapabilityReport {
    capabilities_with(Basis::here())
}

/// The ports the store cannot open without: the database, its keys and the lock.
pub const STORE_PORTS: [PortKind; 3] = [
    PortKind::KvStore,
    PortKind::KeyProtector,
    PortKind::InstanceLock,
];

/// Whether the app runs in session-only mode on a page with `report` (SEC-125): the reason the
/// first of [`STORE_PORTS`] that the report does not support gives, in which case the app opens
/// no store and saves nothing; `None` when the store can be opened. A port the report does not
/// name counts as missing, with no reason of its own ([`reasons::NOT_BUILT_YET`]): nothing is
/// assumed to work without the adapter saying so (ARC-022).
#[must_use]
pub fn session_only(report: &CapabilityReport) -> Option<ErrorCode> {
    STORE_PORTS
        .iter()
        .find_map(|port| match report.support(*port, None) {
            Some(Support::Supported) => None,
            Some(Support::Unsupported(reason)) => Some(reason),
            None => Some(reasons::NOT_BUILT_YET),
        })
}

#[cfg(test)]
mod tests {
    use super::{Basis, STORE_PORTS, capabilities_with, session_only};
    use crate::indexeddb::{locks_unavailable, unavailable};
    use crate::vault::missing_basis;
    use firecraft_ports::capability::reasons;
    use firecraft_ports::{CapabilityReport, PortKind, Support};
    use firecraft_testkit::covers;

    /// Every page there can be: each of the four present or missing.
    fn every_basis() -> Vec<Basis> {
        (0_u8..16)
            .map(|bits| Basis {
                secure_context: bits & 1 != 0,
                indexeddb: bits & 2 != 0,
                webcrypto: bits & 4 != 0,
                web_locks: bits & 8 != 0,
            })
            .collect()
    }

    #[test]
    fn a_page_that_lacks_anything_the_store_needs_starts_in_session_only_mode() {
        // Every combination: the store opens only on a page with all four, and otherwise the
        // reason is the first missing one, the secure context before the rest.
        covers!("SEC-125", "ARC-022");
        for basis in every_basis() {
            let report = capabilities_with(basis);
            let decided = session_only(&report);
            assert_eq!(decided, basis.missing(), "{basis:?}");
            assert_eq!(decided.is_none(), basis == Basis::COMPLETE, "{basis:?}");
            let expected = if !basis.secure_context {
                Some(reasons::PAGE_NOT_SECURE)
            } else if !basis.indexeddb {
                Some(reasons::BROWSER_WITHOUT_INDEXEDDB)
            } else if !basis.webcrypto {
                Some(reasons::BROWSER_WITHOUT_WEBCRYPTO)
            } else if !basis.web_locks {
                Some(reasons::BROWSER_WITHOUT_WEB_LOCKS)
            } else {
                None
            };
            assert_eq!(decided, expected, "{basis:?}");
        }
    }

    #[test]
    fn each_port_that_keeps_data_reports_what_it_rests_on_and_no_other_port_changes() {
        covers!("SEC-125", "ARC-022");
        let full = crate::capabilities();
        assert_eq!(capabilities_with(Basis::COMPLETE), full);
        for basis in every_basis() {
            let report = capabilities_with(basis);
            for port in PortKind::ALL {
                let expected = basis.lacks(port).map_or_else(
                    || full.support(port, None),
                    |reason| Some(Support::Unsupported(reason)),
                );
                assert_eq!(report.support(port, None), expected, "{basis:?} {port:?}");
            }
            // Every reason given is one the interface has words for.
            for entry in report.entries() {
                if let Support::Unsupported(code) = entry.support {
                    assert!(reasons::ALL.contains(&code), "{entry:?}");
                }
            }
        }
        let no_locks = Basis {
            web_locks: false,
            ..Basis::COMPLETE
        };
        assert_eq!(
            no_locks.lacks(PortKind::InstanceLock),
            Some(reasons::BROWSER_WITHOUT_WEB_LOCKS)
        );
        assert_eq!(no_locks.lacks(PortKind::KvStore), None);
        let no_crypto = Basis {
            webcrypto: false,
            ..Basis::COMPLETE
        };
        assert_eq!(
            no_crypto.lacks(PortKind::Signer),
            Some(reasons::BROWSER_WITHOUT_WEBCRYPTO)
        );
        assert_eq!(no_crypto.lacks(PortKind::KvStore), None);
    }

    #[test]
    fn a_report_that_does_not_name_a_store_port_keeps_nothing() {
        covers!("SEC-125", "ARC-022");
        assert_eq!(
            session_only(&CapabilityReport::new()),
            Some(reasons::NOT_BUILT_YET)
        );
        for port in STORE_PORTS {
            let report = crate::capabilities().with(
                port,
                None,
                Support::Unsupported(reasons::BROWSER_WITHOUT_WEB_LOCKS),
            );
            assert_eq!(
                session_only(&report),
                Some(reasons::BROWSER_WITHOUT_WEB_LOCKS),
                "{port:?}"
            );
        }
    }

    #[test]
    fn the_adapters_refusals_name_the_same_reasons_as_the_page() {
        // The vault and the lock refuse at run time with their own codes; each maps to the
        // reason the report gives for the same page.
        covers!("SEC-125", "ARC-022");
        for basis in every_basis() {
            if let Some(error) =
                missing_basis(basis.secure_context, basis.indexeddb, basis.webcrypto)
            {
                assert_eq!(
                    Basis::reason_of(&error),
                    basis.lacks(PortKind::KeyProtector),
                    "{basis:?}"
                );
            }
        }
        assert_eq!(
            Basis::reason_of(&locks_unavailable()),
            Some(reasons::BROWSER_WITHOUT_WEB_LOCKS)
        );
        assert_eq!(
            Basis::reason_of(&unavailable()),
            Some(reasons::BROWSER_WITHOUT_INDEXEDDB)
        );
        assert_eq!(Basis::reason_of(&crate::vault::already_exists()), None);
    }
}
