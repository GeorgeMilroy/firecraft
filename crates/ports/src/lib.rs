//! # firecraft-ports (layer L1)
//!
//! Traits for everything outside the process (HTTP, key protection, signing, key-value storage,
//! clock, randomness, files, pickers, opener, processes, local listener, spawner, instance lock,
//! log sink, hub locator files),
//! each with an in-memory fake for deterministic tests (ARC-020). Layers L2 to L4 see the outside
//! world only through these traits, which is what lets one engine run on desktop, on the web and
//! under test.
//!
//! May depend only on `firecraft-model`. It must not depend on any higher layer, on an adapter, on
//! an interface library, or on a crate that performs I/O itself: adapters provide the I/O. Its
//! external dependencies are `url`, the parser whose view of a host the egress policy must share
//! with the HTTP stack, and `serde_json`, which reads the documented JSON shape of Google's error
//! answers ([`google_error`]).
//!
//! Every port is object-safe, so the engine holds `Arc<dyn Port>`. Asynchronous methods return
//! [`BoxFuture`], which is `Send` on desktop and not on the web ([`maybe_send`], ARC-041).
//!
//! The fakes are in [`fakes`], compiled only for this crate's tests and behind the `fakes`
//! feature, which other crates enable as a dev-dependency only (ARC-091).

pub mod capability;
pub mod crash;
pub mod egress;
pub mod files;
pub mod google_error;
pub mod http;
pub mod keys;
pub mod kv;
pub mod locators;
pub mod log;
pub mod maybe_send;
pub mod request_log;
pub mod system;
pub mod vault;

/// Test routing and the egress record of QA-057, for test builds only (ARC-091).
#[cfg(any(test, feature = "testkit"))]
pub mod routing;

/// Whether this build compiled the test routing and egress record of QA-057 for the desktop
/// adapter, that is this crate's test-only `testkit` feature (this crate's own unit tests see the
/// module without it). For the self-test of packaged artifacts (QA-054), which fails when it is
/// true: no release build may hold the routing (ARC-091).
pub const TEST_ROUTING: bool = cfg!(feature = "testkit");

#[cfg(any(test, feature = "fakes"))]
pub mod fakes;

#[cfg(test)]
mod properties;

pub use capability::{Capability, CapabilityReport, PlatformKind, PortKind, Support, Unsupported};
pub use crash::{AfterCrash, CrashNote, install_crash_hook};
pub use egress::{
    AddedEmulatorHost, ConditionalHosts, Destination, DestinationClass, EgressPolicy,
    EgressRefusal, Redirect,
};
pub use files::{FileFilter, FilePicker, FileSink, FileSource};
pub use google_error::{ApiError, ApiErrorDetails, map_error_answer};
pub use http::{
    BodyStream, Departures, Header, HttpClient, HttpRequest, HttpResponse, Method,
    REQUEST_WITHDRAWN, ResourceScope, RetryCutoff, USER_AGENT,
};
pub use keys::{
    DeviceKeyState, KEY_NOT_HELD, KeyFamily, KeyId, KeyProtector, KeyUnavailable, SealedSigningKey,
    Signer,
};
pub use kv::{
    CopyChange, KeyChange, KeyRange, KvEntry, KvStore, Precondition, Table, WholeBatch,
    WholeStoreWrite, WriteBatch, WriteOp,
};
pub use locators::{HubLocators, LocatorFile};
pub use log::{LogEntry, LogSink, Logger, RingBufferSink};
pub use maybe_send::{BoxFuture, MaybeSend, MaybeSendFuture, MaybeSync, shared};
pub use system::process::{HostSystem, ProgramLocation};
pub use system::{
    Clock, InstanceGuard, InstanceLock, LocalListener, LoopbackListener, LoopbackStream, Opener,
    Process, ProcessOutput, Random, Spawner,
};
pub use system::{ClockHours, LocalTimeFormat, UnknownTimeFormat, offset_of_timezone_offset};
pub use url::Url;
pub use vault::{PendingVault, Unlocking, Vault, VaultState};

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::fakes::{
        FakeClock, FakeFilePicker, FakeHttpClient, FakeHubLocators, FakeInstanceLock,
        FakeKeyProtector, FakeKvStore, FakeLocalListener, FakeLogSink, FakeOpener, FakeProcess,
        FakeRandom, FakeSigner, FakeSpawner,
    };
    use super::{
        BoxFuture, Clock, FilePicker, HttpClient, HubLocators, InstanceLock, KeyProtector, KvStore,
        LocalListener, LogSink, Opener, Process, Random, Signer, Spawner,
    };
    use firecraft_testkit::covers;

    /// Compiles only if every port can be held as `Arc<dyn Port>`, and, on desktop, only if that
    /// handle and the futures it returns can move between threads.
    #[test]
    fn every_port_is_object_safe_and_shareable() {
        covers!("ARC-020", "ARC-041");
        fn shareable<T: Send + Sync + ?Sized>(_: &Arc<T>) {}
        fn sendable<T: Send>(_: &T) {}

        let http: Arc<dyn HttpClient> = Arc::new(FakeHttpClient::default());
        let keys: Arc<dyn KeyProtector> = Arc::new(FakeKeyProtector::new());
        let signer: Arc<dyn Signer> = Arc::new(FakeSigner::new());
        let kv: Arc<dyn KvStore> = Arc::new(FakeKvStore::new());
        let clock: Arc<dyn Clock> = Arc::new(FakeClock::default());
        let random: Arc<dyn Random> = Arc::new(FakeRandom::with_seed(0));
        let picker: Arc<dyn FilePicker> = Arc::new(FakeFilePicker::new());
        let opener: Arc<dyn Opener> = Arc::new(FakeOpener::new());
        let process: Arc<dyn Process> = Arc::new(FakeProcess::new());
        let listener: Arc<dyn LocalListener> = Arc::new(FakeLocalListener::new());
        let spawner: Arc<dyn Spawner> = Arc::new(FakeSpawner::new());
        let lock: Arc<dyn InstanceLock> = Arc::new(FakeInstanceLock::new());
        let log: Arc<dyn LogSink> = Arc::new(FakeLogSink::new());
        let locators: Arc<dyn HubLocators> = Arc::new(FakeHubLocators::new());
        shareable(&http);
        shareable(&keys);
        shareable(&signer);
        shareable(&kv);
        shareable(&clock);
        shareable(&random);
        shareable(&picker);
        shareable(&opener);
        shareable(&process);
        shareable(&listener);
        shareable(&spawner);
        shareable(&lock);
        shareable(&log);
        shareable(&locators);

        let future: BoxFuture<'static, ()> = spawner.yield_now();
        sendable(&future);
    }
}
