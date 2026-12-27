//! The parts of `--self-test` beyond the renderer (QA-054): that the test kit is absent
//! (ARC-091), which means the app's own `testkit` feature and the test routing of the desktop
//! adapter and of the ports, which cargo's feature unification could turn on without the app's
//! feature; a request over loopback through the app's own HTTP adapter to its own loopback
//! listener; and, only when asked, the store and a keychain round trip.
//!
//! The store and the keychain are those of the machine the self-test runs on: a release build
//! keeps the user's store and the user's device key there (LOC-017). So they are checked only
//! when the variable [`ASK`] holds [`ASKED`], which `cargo xtask package verify` sets on a runner
//! of continuous integration and nowhere else (so nowhere today, ADR-0020), as `cargo xtask keychain` keeps the keychain's
//! contract tests from running on a developer's machine. Then:
//!
//! - the store: a store of its own in a new folder of the system's temporary folder, written,
//!   read back, emptied, closed and removed with its folder; never the user's store;
//! - the keychain: an item of its own, under the release service and the account
//!   `self-test/v1` (`SystemKeychain::self_test`), never `device-key/v1`, removed first if a run before left it, then
//!   written, read back and deleted.
//!
//! Each check's outcome is a word of a closed set, logged in one record before the window opens;
//! the self-test fails with its own exit code when one failed, without opening the window.

use std::path::PathBuf;
use std::sync::Arc;

use firecraft_model::{Error, Level, Record, StaticText, text};
#[cfg(test)]
use firecraft_platform_native::vault::SELF_TEST_ACCOUNT;
use firecraft_platform_native::vault::{Fault, Keychain as _};
use firecraft_platform_native::{NativeHttpClient, NativeLocalListener, OsRandom, RedbStore};
use firecraft_ports::{
    DestinationClass, EgressPolicy, HttpClient as _, HttpRequest, KvStore as _, LocalListener as _,
    Logger, Method, Random as _, Table, Url, WriteBatch,
};

/// The variable that asks for the store and keychain checks.
pub const ASK: &str = "FIRECRAFT_SELF_TEST_SYSTEM";
/// Its one value that asks.
pub const ASKED: &str = "store-and-keychain";

/// What the loopback listener answers, and the most of the answer the check reads.
const ANSWER: &[u8] = b"firecraft-self-test";
const ANSWER_LIMIT: usize = 64;
/// The most of the request the listener reads.
const REQUEST_LIMIT: usize = 8 * 1024;
/// The table, key and value of the store check.
const TABLE: Table = Table::new("self_test");
const KEY: &[u8] = b"self-test";
const VALUE: &[u8] = b"written by the self-test";

/// How one check ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    /// Not asked for on this machine ([`ASK`]).
    NotAsked,
    Failed,
}

impl Outcome {
    const fn word(self) -> StaticText {
        match self {
            Self::Passed => text!("passed"),
            Self::NotAsked => text!("not_asked"),
            Self::Failed => text!("failed"),
        }
    }

    fn of(result: &Result<(), Error>) -> Self {
        if result.is_ok() {
            Self::Passed
        } else {
            Self::Failed
        }
    }
}

/// What of the test kit this build compiled (ARC-091): each `true` fails the self-test.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TestKit {
    /// The app's own `testkit` feature.
    pub app: bool,
    /// The endpoint redirection and egress record of the desktop adapter
    /// (`firecraft_platform_native::TEST_ROUTING`).
    pub adapter_routing: bool,
    /// The test routing types of the ports (`firecraft_ports::TEST_ROUTING`).
    pub ports_routing: bool,
}

impl TestKit {
    /// What this build compiled.
    pub const fn compiled() -> Self {
        Self {
            app: cfg!(feature = "testkit"),
            adapter_routing: firecraft_platform_native::TEST_ROUTING,
            ports_routing: firecraft_ports::TEST_ROUTING,
        }
    }
}

/// The outcome of every check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub testkit: Outcome,
    /// Which parts of the test kit the build holds, named in the record when present.
    pub testkit_parts: TestKit,
    pub loopback: Outcome,
    pub store: Outcome,
    pub keychain: Outcome,
}

impl Report {
    /// Whether no check failed.
    pub fn passed(&self) -> bool {
        [self.testkit, self.loopback, self.store, self.keychain]
            .iter()
            .all(|outcome| *outcome != Outcome::Failed)
    }

    /// The record of the checks: words of a closed set only.
    pub fn record(&self) -> Record {
        let level = if self.passed() {
            Level::Info
        } else {
            Level::Error
        };
        let mut record = Record::new(level, text!("self-test system checks"))
            .with_fact(text!("testkit_absent"), self.testkit.word())
            .with_fact(text!("loopback"), self.loopback.word())
            .with_fact(text!("store"), self.store.word())
            .with_fact(text!("keychain"), self.keychain.word());
        // Which part of the test kit failed the check, only when one is present.
        let parts = self.testkit_parts;
        for (present, name) in [
            (parts.app, text!("testkit_app_feature")),
            (parts.adapter_routing, text!("testkit_adapter_routing")),
            (parts.ports_routing, text!("testkit_ports_routing")),
        ] {
            if present {
                record = record.with_fact(name, text!("present"));
            }
        }
        record
    }
}

/// Whether the variable's value `value` asks for the store and keychain checks: exactly
/// [`ASKED`], nothing else.
pub fn asked(value: Option<&std::ffi::OsStr>) -> bool {
    value.is_some_and(|value| value == ASKED)
}

/// ARC-091: a build with the test-kit feature keeps its store and key elsewhere and routes its
/// requests to stand-ins; it must never be what a package holds. Fails when any part is present.
pub const fn testkit(parts: TestKit) -> Outcome {
    if parts.app || parts.adapter_routing || parts.ports_routing {
        Outcome::Failed
    } else {
        Outcome::Passed
    }
}

/// Runs every check on `runtime`, the store and the keychain only when `asked`.
pub fn run(runtime: &tokio::runtime::Runtime, logger: &Logger, asked: bool) -> Report {
    let loopback = runtime.block_on(loopback());
    let (store, keychain) = if asked {
        (
            Outcome::of(&runtime.block_on(store(logger.clone()))),
            Outcome::of(&keychain_round_trip()),
        )
    } else {
        (Outcome::NotAsked, Outcome::NotAsked)
    };
    let parts = TestKit::compiled();
    Report {
        testkit: testkit(parts),
        testkit_parts: parts,
        loopback: Outcome::of(&loopback),
        store,
        keychain,
    }
}

fn failed(code: firecraft_model::ErrorCode) -> Error {
    Error::new(firecraft_model::Category::Internal, code)
}

/// A request over loopback: the app's HTTP adapter, under its egress policy, to the app's own
/// loopback listener, which answers [`ANSWER`].
async fn loopback() -> Result<(), Error> {
    let mut listener = NativeLocalListener::new().bind().await?;
    let port = listener.port();
    let serve = async move {
        let mut stream = listener.accept().await?;
        let _request = stream.read(REQUEST_LIMIT).await?;
        let mut answer = format!(
            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            ANSWER.len()
        )
        .into_bytes();
        answer.extend_from_slice(ANSWER);
        stream.write(answer).await
    };
    let client = NativeHttpClient::new(EgressPolicy::fixed())?;
    let url = Url::parse(&format!("http://127.0.0.1:{port}/self-test"))
        .map_err(|_| failed(firecraft_model::error_code!("self_test.loopback_url")))?;
    let request = HttpRequest::new(DestinationClass::Emulator, Method::Get, url)?;
    let ask = async {
        let response = client.send(request).await?;
        let status = response.status;
        let body = response.read_to_end(ANSWER_LIMIT).await?;
        if status == 200 && body == ANSWER {
            Ok(())
        } else {
            Err(failed(firecraft_model::error_code!(
                "self_test.loopback_answer"
            )))
        }
    };
    // The listener answers on a task of its own while the request is sent here.
    let served = tokio::spawn(serve);
    let asked = ask.await;
    let served = served
        .await
        .map_err(|_| failed(firecraft_model::error_code!("self_test.loopback_listener")))?;
    served.and(asked)
}

/// A folder of the system's temporary folder that no other run names.
fn fresh_folder() -> Result<PathBuf, Error> {
    let mut bytes = [0_u8; 8];
    OsRandom.fill(&mut bytes)?;
    let suffix: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(std::env::temp_dir().join(format!("firecraft-self-test-{suffix}")))
}

/// A store of its own in a new temporary folder: written, read back, emptied, closed, and
/// removed with its folder, whatever happened.
async fn store(logger: Logger) -> Result<(), Error> {
    let folder = fresh_folder()?;
    let checked = async {
        let kv = Arc::new(RedbStore::open(folder.clone(), logger).await?);
        let round_trip = async {
            kv.write(WriteBatch::new().put(TABLE, KEY.to_vec(), VALUE.to_vec()))
                .await?;
            let read = kv.get(TABLE, KEY).await?;
            kv.write(WriteBatch::new().delete(TABLE, KEY.to_vec()))
                .await?;
            let after = kv.get(TABLE, KEY).await?;
            if read.as_deref() == Some(VALUE) && after.is_none() {
                Ok(())
            } else {
                Err(failed(firecraft_model::error_code!("self_test.store")))
            }
        }
        .await;
        kv.close();
        round_trip
    }
    .await;
    let removed = std::fs::remove_dir_all(&folder)
        .map_err(|_| failed(firecraft_model::error_code!("self_test.store_removal")));
    checked.and(removed)
}

/// The keychain round trip on the self-test's own item. An item a run before left is removed
/// first; the item is deleted again at the end, also after a failed read.
fn keychain_round_trip() -> Result<(), Error> {
    let item = firecraft_platform_native::SystemKeychain::self_test()?;
    let refused = || failed(firecraft_model::error_code!("self_test.keychain"));
    match item.delete() {
        Ok(()) | Err(Fault::Absent) => {}
        Err(Fault::Unavailable(_)) => return Err(refused()),
    }
    let mut secret = [0_u8; 32];
    OsRandom.fill(&mut secret)?;
    item.write(&secret).map_err(|_| refused())?;
    let read = item.read();
    let deleted = item.delete();
    let gone = matches!(item.read(), Err(Fault::Absent));
    match (read, deleted) {
        (Ok(bytes), Ok(())) if bytes.as_slice() == secret && gone => Ok(()),
        _ => Err(refused()),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ASKED, Outcome, Report, SELF_TEST_ACCOUNT, TestKit, asked, loopback, store, testkit,
    };
    use firecraft_testkit::covers;
    use std::ffi::OsStr;

    fn report(store: Outcome, keychain: Outcome) -> Report {
        Report {
            testkit: Outcome::Passed,
            testkit_parts: TestKit::default(),
            loopback: Outcome::Passed,
            store,
            keychain,
        }
    }

    /// The store and the keychain are checked only when the variable holds the one value that
    /// asks for them: a developer's machine, which never sets it, is never touched.
    #[test]
    fn the_store_and_keychain_are_checked_only_when_asked() {
        covers!("QA-054");
        assert!(asked(Some(OsStr::new(ASKED))));
        for value in [
            None,
            Some(""),
            Some("1"),
            Some("store-and-keychain "),
            Some("yes"),
        ] {
            assert!(!asked(value.map(OsStr::new)), "{value:?}");
        }
    }

    /// The loopback check itself: the app's HTTP adapter reaches the app's loopback listener and
    /// reads its answer. Loopback only; nothing leaves this machine.
    #[test]
    fn the_loopback_request_reaches_the_apps_own_listener() {
        covers!("QA-054");
        let mut builder = tokio::runtime::Builder::new_multi_thread();
        builder.worker_threads(2);
        let runtime = firecraft_platform_native::enable_drivers(&mut builder)
            .build()
            .unwrap();
        assert_eq!(runtime.block_on(loopback()), Ok(()));
    }

    /// The store check on a store of its own in the system's temporary folder, never the user's
    /// store: it is written, read back, emptied and removed with its folder. (The keychain round
    /// trip is not run here: it runs only on a runner, see the module documentation.)
    #[test]
    fn the_store_check_round_trips_a_store_of_its_own_and_removes_it() {
        covers!("QA-054");
        let mut builder = tokio::runtime::Builder::new_multi_thread();
        builder.worker_threads(2);
        let runtime = firecraft_platform_native::enable_drivers(&mut builder)
            .build()
            .unwrap();
        let logger = firecraft_ports::Logger::new(
            std::sync::Arc::new(firecraft_ports::RingBufferSink::new(16)),
            std::sync::Arc::new(firecraft_platform_native::SystemClock::new()),
        );
        assert_eq!(runtime.block_on(store(logger)), Ok(()));
    }

    #[test]
    fn a_failed_check_fails_the_self_test_and_one_not_asked_does_not() {
        covers!("QA-054");
        assert!(report(Outcome::NotAsked, Outcome::NotAsked).passed());
        assert!(report(Outcome::Passed, Outcome::Passed).passed());
        assert!(!report(Outcome::Passed, Outcome::Failed).passed());
        assert!(!report(Outcome::Failed, Outcome::NotAsked).passed());
        let line = report(Outcome::Passed, Outcome::NotAsked)
            .record()
            .to_string();
        assert!(
            line.ends_with(
                "self-test system checks testkit_absent=passed loopback=passed store=passed \
                 keychain=not_asked"
            ),
            "{line}"
        );
    }

    #[test]
    fn a_build_with_the_test_kit_fails_and_the_item_is_the_self_tests_own() {
        covers!("QA-054", "ARC-091");
        let app = TestKit {
            app: true,
            ..TestKit::default()
        };
        assert_eq!(testkit(app), Outcome::Failed);
        assert_eq!(testkit(TestKit::default()), Outcome::Passed);
        // The round trip names the self-test's own item, never the device key's.
        assert_eq!(SELF_TEST_ACCOUNT, "self-test/v1");
        assert_ne!(SELF_TEST_ACCOUNT, firecraft_platform_native::vault::ACCOUNT);
    }

    /// The routing of the adapter or of the ports fails the check without the app's own feature,
    /// as feature unification could build it, and the record names which part is present.
    #[test]
    fn the_test_routing_of_a_dependency_fails_the_self_test_and_is_named() {
        covers!("QA-054", "ARC-091");
        for (parts, fact) in [
            (
                TestKit {
                    adapter_routing: true,
                    ..TestKit::default()
                },
                "testkit_adapter_routing=present",
            ),
            (
                TestKit {
                    ports_routing: true,
                    ..TestKit::default()
                },
                "testkit_ports_routing=present",
            ),
            (
                TestKit {
                    app: true,
                    ..TestKit::default()
                },
                "testkit_app_feature=present",
            ),
        ] {
            assert_eq!(testkit(parts), Outcome::Failed, "{parts:?}");
            let report = Report {
                testkit: testkit(parts),
                testkit_parts: parts,
                ..report(Outcome::NotAsked, Outcome::NotAsked)
            };
            assert!(!report.passed());
            let line = report.record().to_string();
            assert!(line.contains("testkit_absent=failed"), "{line}");
            assert!(line.ends_with(fact), "{line}");
        }
        // A build without any part names none.
        let line = report(Outcome::NotAsked, Outcome::NotAsked)
            .record()
            .to_string();
        assert!(!line.contains("=present"), "{line}");
    }
}
