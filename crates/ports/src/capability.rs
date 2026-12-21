//! What each platform can do (ARC-022): an adapter set reports, for every port and for the
//! operations that differ, whether it is supported, and if not, why. The engine lists the report
//! so that the interface can hide or explain a feature (PRD-003), and the capability-matrix test
//! of ARC-046 (M1) compares it with spec 002 section 8.
//!
//! A port that a platform lacks is still wired, to [`Unsupported`], which fails every call with an
//! `Unsupported` error carrying the reason. Nothing answers with an empty success.

use firecraft_model::{Category, Error, ErrorCode, SecretBytes};
use url::Url;

use crate::files::{FileFilter, FilePicker, FileSink, FileSource};
use crate::http::{HttpClient, HttpRequest, HttpResponse};
use crate::keys::{
    DeviceKeyState, KeyFamily, KeyId, KeyProtector, NONCE_LEN, SealedSigningKey, Signer,
};
use crate::kv::{KeyRange, KvEntry, KvStore, Precondition, Table, WriteBatch};
use crate::locators::{HubLocators, LocatorFile};
use crate::maybe_send::BoxFuture;
use crate::system::process::{LocationFacts, ProgramLocation, Run, SearchInputs};
use crate::system::{
    InstanceGuard, InstanceLock, LocalListener, LoopbackListener, Opener, Process, ProcessOutput,
};

/// The ports of spec 002, section 5.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PortKind {
    /// `HttpClient`
    HttpClient,
    /// `KeyProtector`
    KeyProtector,
    /// `Signer`
    Signer,
    /// `KvStore`
    KvStore,
    /// `Clock`
    Clock,
    /// `Random`
    Random,
    /// `FileSource` and `FileSink`
    Files,
    /// `FilePicker`
    FilePicker,
    /// `Opener`
    Opener,
    /// `Process`
    Process,
    /// `LocalListener`
    LocalListener,
    /// `Spawner`
    Spawner,
    /// `InstanceLock`
    InstanceLock,
    /// `LogSink`
    LogSink,
    /// `HubLocators`
    HubLocators,
}

impl PortKind {
    /// Every port.
    pub const ALL: [Self; 15] = [
        Self::HttpClient,
        Self::KeyProtector,
        Self::Signer,
        Self::KvStore,
        Self::Clock,
        Self::Random,
        Self::Files,
        Self::FilePicker,
        Self::Opener,
        Self::Process,
        Self::LocalListener,
        Self::Spawner,
        Self::InstanceLock,
        Self::LogSink,
        Self::HubLocators,
    ];

    /// The port's name in lower case with underscores, as `app.info` and diagnostics show it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HttpClient => "http_client",
            Self::KeyProtector => "key_protector",
            Self::Signer => "signer",
            Self::KvStore => "kv_store",
            Self::Clock => "clock",
            Self::Random => "random",
            Self::Files => "files",
            Self::FilePicker => "file_picker",
            Self::Opener => "opener",
            Self::Process => "process",
            Self::LocalListener => "local_listener",
            Self::Spawner => "spawner",
            Self::InstanceLock => "instance_lock",
            Self::LogSink => "log_sink",
            Self::HubLocators => "hub_locators",
        }
    }
}

/// Which kind of platform an adapter set serves. The composition root passes its adapters' kind
/// to the engine, which reports it through `app.info` (ARC-083).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PlatformKind {
    /// The native Windows, macOS or Linux app, or the CLI.
    Desktop,
    /// The browser build.
    Web,
}

impl PlatformKind {
    /// The kind's name in lower case.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        self.text().as_str()
    }

    /// The kind's name as [`StaticText`](firecraft_model::StaticText), for a log record.
    #[must_use]
    pub const fn text(self) -> firecraft_model::StaticText {
        match self {
            Self::Desktop => firecraft_model::text!("desktop"),
            Self::Web => firecraft_model::text!("web"),
        }
    }
}

/// Whether a port or an operation works on this platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Support {
    /// It works.
    Supported,
    /// It does not, for the reason the code names (for example
    /// `platform.browser_cannot_run_programs`). The interface translates the code.
    Unsupported(ErrorCode),
}

/// The reasons an adapter gives for [`Support::Unsupported`], named once so that the interface
/// can explain each in words (PRD-003) without spelling the code itself.
pub mod reasons {
    use firecraft_model::{ErrorCode, error_code};

    /// FireCraft has not built the adapter for this port yet; a later stage brings it.
    pub const NOT_BUILT_YET: ErrorCode = error_code!("capability.not_built_yet");
    /// A browser page cannot start programs.
    pub const BROWSER_CANNOT_RUN_PROGRAMS: ErrorCode =
        error_code!("platform.browser_cannot_run_programs");
    /// A browser page cannot accept connections.
    pub const BROWSER_CANNOT_LISTEN: ErrorCode = error_code!("platform.browser_cannot_listen");
    /// `fetch` hides where a redirect points.
    pub const REDIRECT_HIDDEN_BY_BROWSER: ErrorCode =
        error_code!("http.redirect_hidden_by_browser");
    /// A browser page cannot read the system's temporary directory, where the Firebase CLI
    /// writes its hub locator files (KC-019).
    pub const BROWSER_CANNOT_READ_TEMPORARY_FILES: ErrorCode =
        error_code!("platform.browser_cannot_read_temporary_files");
    /// The page is not a secure context, so the browser offers it neither WebCrypto nor Web
    /// Locks (SEC-125, KC-300, KC-344).
    pub const PAGE_NOT_SECURE: ErrorCode = error_code!("platform.page_not_secure");
    /// The browser offers the page no IndexedDB, where the store and its keys are kept
    /// (SEC-125, LOC-067).
    pub const BROWSER_WITHOUT_INDEXEDDB: ErrorCode =
        error_code!("platform.browser_without_indexeddb");
    /// The browser offers the page no WebCrypto, which keeps every key (SEC-125, SEC-003).
    pub const BROWSER_WITHOUT_WEBCRYPTO: ErrorCode =
        error_code!("platform.browser_without_webcrypto");
    /// The browser offers the page no Web Locks, without which no tab can show that it alone
    /// writes to the store (SEC-125, ARC-045, KC-342).
    pub const BROWSER_WITHOUT_WEB_LOCKS: ErrorCode =
        error_code!("platform.browser_without_web_locks");

    /// Every reason above. An adapter reports no other, and the interface puts each into words;
    /// the tests of both hold them to this list.
    pub const ALL: [ErrorCode; 9] = [
        NOT_BUILT_YET,
        BROWSER_CANNOT_RUN_PROGRAMS,
        BROWSER_CANNOT_LISTEN,
        REDIRECT_HIDDEN_BY_BROWSER,
        BROWSER_CANNOT_READ_TEMPORARY_FILES,
        PAGE_NOT_SECURE,
        BROWSER_WITHOUT_INDEXEDDB,
        BROWSER_WITHOUT_WEBCRYPTO,
        BROWSER_WITHOUT_WEB_LOCKS,
    ];
}

/// The operations of a port that an adapter may report apart from the port as a whole
/// ([`Capability::operation`]), named once so that the interface can name each in words
/// (PRD-003) and never shows the code.
pub mod operations {
    use super::PortKind;

    /// Reading where a redirect of `HttpClient` points before following it. `fetch` with
    /// `redirect: "manual"` returns an opaque response that hides the target.
    pub const REDIRECT_TARGET: &str = "redirect_target";

    /// Every operation, with the port it belongs to. An adapter reports no other, and the
    /// interface names each; the tests of both hold them to this list.
    pub const ALL: [(PortKind, &str); 1] = [(PortKind::HttpClient, REDIRECT_TARGET)];
}

/// One line of a [`CapabilityReport`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Capability {
    /// The port.
    pub port: PortKind,
    /// An operation of the port, when only that operation differs; `None` for the whole port.
    pub operation: Option<&'static str>,
    /// Whether it works.
    pub support: Support,
}

/// Everything one adapter set says about itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CapabilityReport {
    entries: Vec<Capability>,
}

impl CapabilityReport {
    /// An empty report.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Adds a line, replacing an earlier one for the same port and operation.
    #[must_use]
    pub fn with(
        mut self,
        port: PortKind,
        operation: Option<&'static str>,
        support: Support,
    ) -> Self {
        self.entries
            .retain(|entry| !(entry.port == port && entry.operation == operation));
        self.entries.push(Capability {
            port,
            operation,
            support,
        });
        self
    }

    /// Every line, in the order added.
    #[must_use]
    pub fn entries(&self) -> &[Capability] {
        &self.entries
    }

    /// What the report says about `port` (and `operation`), if anything.
    #[must_use]
    pub fn support(&self, port: PortKind, operation: Option<&str>) -> Option<Support> {
        self.entries
            .iter()
            .find(|entry| entry.port == port && entry.operation == operation)
            .map(|entry| entry.support)
    }

    /// The ports the report says nothing about as a whole. A complete report has none.
    #[must_use]
    pub fn missing_ports(&self) -> Vec<PortKind> {
        PortKind::ALL
            .into_iter()
            .filter(|port| self.support(*port, None).is_none())
            .collect()
    }
}

/// A port implementation for a platform that lacks the capability: every call fails with an
/// `Unsupported` error whose code is the reason (ARC-022).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unsupported {
    reason: ErrorCode,
}

impl Unsupported {
    /// Fails every call with `reason`.
    #[must_use]
    pub const fn new(reason: ErrorCode) -> Self {
        Self { reason }
    }

    /// The reason.
    #[must_use]
    pub const fn reason(&self) -> ErrorCode {
        self.reason
    }

    /// The error every call returns.
    #[must_use]
    pub const fn error(&self) -> Error {
        Error::new(Category::Unsupported, self.reason)
    }

    fn fail<'a, T: 'a>(&self) -> BoxFuture<'a, Result<T, Error>> {
        let error = self.error();
        Box::pin(async move { Err(error) })
    }
}

impl HttpClient for Unsupported {
    fn send(&self, _request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        self.fail()
    }
}

impl KeyProtector for Unsupported {
    fn state(&self) -> BoxFuture<'_, Result<DeviceKeyState, Error>> {
        self.fail()
    }

    fn create(&self) -> BoxFuture<'_, Result<(), Error>> {
        self.fail()
    }

    fn erase(&self) -> BoxFuture<'_, Result<(), Error>> {
        self.fail()
    }

    fn prepare(&self, _: KeyId) -> BoxFuture<'_, Result<(), Error>> {
        self.fail()
    }

    fn forget(&self, _: KeyId, _: Option<Precondition>) -> BoxFuture<'_, Result<(), Error>> {
        self.fail()
    }

    fn retain(
        &self,
        _: Option<KeyFamily>,
        _: Vec<u32>,
        _: Option<Precondition>,
    ) -> BoxFuture<'_, Result<(), Error>> {
        self.fail()
    }

    fn seal(
        &self,
        _: KeyId,
        _: [u8; NONCE_LEN],
        _: &[u8],
        _: &[u8],
    ) -> BoxFuture<'_, Result<Vec<u8>, Error>> {
        self.fail()
    }

    fn open(
        &self,
        _: KeyId,
        _: [u8; NONCE_LEN],
        _: &[u8],
        _: &[u8],
    ) -> BoxFuture<'_, Result<SecretBytes, Error>> {
        self.fail()
    }

    fn keyed_hash(&self, _: KeyFamily, _: &[u8]) -> BoxFuture<'_, Result<[u8; 32], Error>> {
        self.fail()
    }
}

impl Signer for Unsupported {
    fn import(&self, _: SecretBytes) -> BoxFuture<'_, Result<SealedSigningKey, Error>> {
        self.fail()
    }

    fn sign(&self, _: &SealedSigningKey, _: &[u8]) -> BoxFuture<'_, Result<Vec<u8>, Error>> {
        self.fail()
    }
}

impl KvStore for Unsupported {
    fn get(&self, _: Table, _: &[u8]) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        self.fail()
    }

    fn scan(&self, _: Table, _: KeyRange, _: usize) -> BoxFuture<'_, Result<Vec<KvEntry>, Error>> {
        self.fail()
    }

    fn write(&self, _: WriteBatch) -> BoxFuture<'_, Result<(), Error>> {
        self.fail()
    }

    fn make_backup(&self, _: Option<Precondition>) -> BoxFuture<'_, Result<(), Error>> {
        self.fail()
    }

    fn has_backup(&self) -> BoxFuture<'_, Result<bool, Error>> {
        self.fail()
    }

    fn remove_backup(&self, _: Option<Precondition>) -> BoxFuture<'_, Result<(), Error>> {
        self.fail()
    }

    fn destroy(&self) -> BoxFuture<'_, Result<(), Error>> {
        self.fail()
    }
}

impl FilePicker for Unsupported {
    fn pick_open(
        &self,
        _: Vec<FileFilter>,
        _: bool,
    ) -> BoxFuture<'_, Result<Vec<Box<dyn FileSource>>, Error>> {
        self.fail()
    }

    fn pick_save(
        &self,
        _: String,
        _: Vec<FileFilter>,
    ) -> BoxFuture<'_, Result<Option<Box<dyn FileSink>>, Error>> {
        self.fail()
    }

    fn open_dropped(
        &self,
        _: std::path::PathBuf,
    ) -> BoxFuture<'_, Result<Box<dyn FileSource>, Error>> {
        self.fail()
    }
}

impl Opener for Unsupported {
    fn open_url(&self, _: &Url) -> BoxFuture<'_, Result<(), Error>> {
        self.fail()
    }
}

impl Process for Unsupported {
    fn search_inputs(&self) -> BoxFuture<'_, Result<SearchInputs, Error>> {
        self.fail()
    }

    fn is_file(&self, _: &ProgramLocation) -> BoxFuture<'_, Result<bool, Error>> {
        self.fail()
    }

    fn inspect(&self, _: &ProgramLocation) -> BoxFuture<'_, Result<LocationFacts, Error>> {
        self.fail()
    }

    fn sign_in_files(&self) -> BoxFuture<'_, Result<crate::system::process::SignInFiles, Error>> {
        self.fail()
    }

    fn run(&self, _: Run) -> BoxFuture<'_, Result<ProcessOutput, Error>> {
        self.fail()
    }
}

impl LocalListener for Unsupported {
    fn bind(&self) -> BoxFuture<'_, Result<Box<dyn LoopbackListener>, Error>> {
        self.fail()
    }
}

impl InstanceLock for Unsupported {
    fn try_acquire(&self) -> BoxFuture<'_, Result<Option<Box<dyn InstanceGuard>>, Error>> {
        self.fail()
    }
}

impl HubLocators for Unsupported {
    fn read(&self) -> BoxFuture<'_, Result<Vec<LocatorFile>, Error>> {
        self.fail()
    }
}

#[cfg(test)]
mod tests {
    use super::{CapabilityReport, PlatformKind, PortKind, Support, Unsupported};
    use crate::fakes::block_on;
    use crate::locators::HubLocators;
    use crate::system::process::{HostSystem, ProgramLocation, Run, VERSION_ARGS};
    use crate::system::{LocalListener, Process};
    use firecraft_model::{Category, error_code};
    use firecraft_testkit::covers;

    #[test]
    fn unsupported_fails_with_its_reason_never_with_success() {
        covers!("ARC-022");
        let reason = error_code!("platform.browser_cannot_run_programs");
        let port = Unsupported::new(reason);
        let run = Run {
            location: ProgramLocation::new(HostSystem::Linux, "/usr/bin/gcloud").unwrap(),
            args: VERSION_ARGS,
            output_limit: 1,
            time_limit: std::time::Duration::from_secs(1),
        };
        let error = block_on(port.run(run.clone())).unwrap().unwrap_err();
        assert_eq!(error.category(), Category::Unsupported);
        assert_eq!(error.code(), reason);
        for error in [
            block_on(port.search_inputs()).unwrap().unwrap_err(),
            block_on(port.inspect(&run.location)).unwrap().unwrap_err(),
            block_on(port.is_file(&run.location)).unwrap().unwrap_err(),
        ] {
            assert_eq!(error.code(), reason);
        }
        let error = block_on(port.bind()).unwrap().err().unwrap();
        assert_eq!(error.code(), reason);
        let error = block_on(port.read()).unwrap().unwrap_err();
        assert_eq!(error.code(), reason);
    }

    #[test]
    fn the_lists_of_reasons_and_operations_hold_each_once() {
        covers!("ARC-022", "PRD-003");
        let mut reasons: Vec<&str> = super::reasons::ALL
            .iter()
            .map(|code| code.as_str())
            .collect();
        reasons.sort_unstable();
        reasons.dedup();
        assert_eq!(reasons.len(), super::reasons::ALL.len());
        let mut operations = super::operations::ALL.to_vec();
        operations.sort_unstable();
        operations.dedup();
        assert_eq!(operations.len(), super::operations::ALL.len());
    }

    #[test]
    fn port_and_platform_names_are_distinct_and_lower_case() {
        covers!("ARC-022", "ARC-083");
        let mut names: Vec<&str> = PortKind::ALL.iter().map(|port| port.as_str()).collect();
        assert!(
            names
                .iter()
                .all(|name| name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
        );
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), PortKind::ALL.len());
        assert_eq!(PlatformKind::Desktop.as_str(), "desktop");
        assert_eq!(PlatformKind::Web.as_str(), "web");
    }

    #[test]
    fn report_lists_ports_and_operations_and_finds_gaps() {
        covers!("ARC-022");
        let no = error_code!("platform.browser_cannot_listen");
        let mut report = CapabilityReport::new();
        for port in PortKind::ALL {
            report = report.with(port, None, Support::Supported);
        }
        assert!(report.missing_ports().is_empty());
        let report = report
            .with(PortKind::LocalListener, None, Support::Unsupported(no))
            .with(
                PortKind::HttpClient,
                Some("redirect_target"),
                Support::Unsupported(no),
            );
        assert_eq!(
            report.support(PortKind::LocalListener, None),
            Some(Support::Unsupported(no))
        );
        assert_eq!(
            report.support(PortKind::HttpClient, Some("redirect_target")),
            Some(Support::Unsupported(no))
        );
        assert_eq!(
            report.support(PortKind::HttpClient, None),
            Some(Support::Supported)
        );
        // Replacing keeps one line per port and operation.
        assert_eq!(
            report.entries().len(),
            PortKind::ALL.len().saturating_add(1)
        );
        assert_eq!(
            CapabilityReport::new().missing_ports(),
            PortKind::ALL.to_vec()
        );
    }
}
