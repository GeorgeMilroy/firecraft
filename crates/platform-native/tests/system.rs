//! The desktop `Clock`, `Random` and `Spawner`, the capability report, and the reading of the
//! system's reduced-motion setting.

#![allow(
    clippy::unwrap_used,
    reason = "test code; a failed assumption fails the test"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use firecraft_platform_native::{OsRandom, SystemClock, SystemMotion, TokioSpawner, capabilities};
use firecraft_ports::fakes::FakeLogSink;
use firecraft_ports::{Clock, Logger, PortKind, Random, Spawner, Support};
use firecraft_testkit::covers;

#[test]
fn monotonic_time_never_goes_back_and_utc_is_after_2026() {
    covers!("ARC-014");
    let clock = SystemClock::new();
    let mut last = clock.monotonic();
    for _ in 0..1_000 {
        let now = clock.monotonic();
        assert!(now >= last);
        last = now;
    }
    // 2026-01-01T00:00:00Z.
    assert!(clock.now_utc().millis_since_epoch() > 1_767_225_600_000);
}

#[test]
fn random_bytes_differ_between_calls() {
    covers!("ARC-020");
    let mut a = [0_u8; 32];
    let mut b = [0_u8; 32];
    OsRandom.fill(&mut a).unwrap();
    OsRandom.fill(&mut b).unwrap();
    assert_ne!(a, b);
    assert_ne!(a, [0_u8; 32]);
    OsRandom.fill(&mut []).unwrap();
}

#[tokio::test]
async fn spawned_tasks_run_and_yield() {
    covers!("ARC-040", "ARC-041");
    let spawner = TokioSpawner::current().unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let (done, finished) = tokio::sync::oneshot::channel();
    let counter = Arc::clone(&count);
    let inner = spawner.clone();
    spawner
        .spawn(Box::pin(async move {
            counter.fetch_add(1, Ordering::SeqCst);
            inner.yield_now().await;
            counter.fetch_add(1, Ordering::SeqCst);
            let _ = done.send(());
        }))
        .unwrap();
    finished.await.unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 2);
}

#[test]
fn spawner_needs_a_runtime() {
    covers!("ARC-022");
    let error = TokioSpawner::current().unwrap_err();
    assert_eq!(error.code().as_str(), "spawner.no_runtime");
}

#[test]
fn the_capability_report_covers_every_port_and_never_claims_what_is_not_built() {
    covers!("ARC-022");
    let report = capabilities();
    assert!(report.missing_ports().is_empty());
    for port in [
        PortKind::HttpClient,
        PortKind::Clock,
        PortKind::Random,
        PortKind::Spawner,
        PortKind::LogSink,
        PortKind::Signer,
        PortKind::Process,
        PortKind::KvStore,
        PortKind::InstanceLock,
    ] {
        assert_eq!(report.support(port, None), Some(Support::Supported));
    }
    for port in [PortKind::Opener, PortKind::LocalListener] {
        assert!(matches!(
            report.support(port, None),
            Some(Support::Unsupported(_))
        ));
    }
    // The keychain stores exist for Windows and macOS only (KC-178).
    let keychain = report.support(PortKind::KeyProtector, None);
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        assert_eq!(keychain, Some(Support::Supported));
    } else {
        assert!(matches!(keychain, Some(Support::Unsupported(_))));
    }
}

#[test]
fn windows_and_macos_report_their_reduced_motion_setting_and_other_systems_none() {
    // Which way the setting is turned cannot be checked without changing it, which a test must
    // not do; this proves that the call succeeds where the system offers the setting, and logs
    // nothing.
    covers!("UX-125");
    let sink = Arc::new(FakeLogSink::new());
    let mut motion = SystemMotion::new(Logger::new(sink.clone(), Arc::new(SystemClock::new())));
    let first = motion.reduced();
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        assert!(first.is_some(), "the setting was not read");
    } else {
        assert_eq!(first, None);
    }
    // Reading again gives the same answer while the setting is unchanged.
    assert_eq!(motion.reduced(), first);
    assert!(sink.records().is_empty(), "{:?}", sink.records());
}
