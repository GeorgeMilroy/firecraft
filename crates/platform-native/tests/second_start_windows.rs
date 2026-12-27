//! What a second start of the app does while Windows keeps the file of its question from it or from
//! the first one (ARC-045). Only Windows lets a program hold a file so that no other may write or
//! remove it, so this binary is compiled there only; elsewhere it is empty. The tests of
//! `src/second_start.rs` run on every system.

#![cfg(windows)]
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test code; a failed assumption fails the test"
)]

use std::os::windows::fs::OpenOptionsExt as _;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use firecraft_platform_native::second_start::{ASK_FILE, LOCK_FILE};
use firecraft_platform_native::{FirstStart, Start, SystemClock, begin};
use firecraft_ports::{Logger, RingBufferSink};
use firecraft_testkit::{TempDir, covers};

/// How long a start waits for an answer, and how long for an app that may still be opening its
/// window: the values the module keeps to itself.
const LIMIT: Duration = Duration::from_secs(3);
const OPENS: Duration = Duration::from_secs(15);
const HALF: Duration = Duration::from_millis(1_500);

fn logger() -> Logger {
    let sink = Arc::new(RingBufferSink::default());
    Logger::new(sink, Arc::new(SystemClock::new()))
}

async fn start(folder: &Path) -> Start {
    begin(folder, &logger()).await.unwrap()
}

async fn first(folder: &Path) -> Arc<FirstStart> {
    let Start::First(first) = start(folder).await else {
        panic!("no app runs");
    };
    first
}

/// Has the app over `folder` have its place for an hour.
fn has_run_for_an_hour(folder: &Path) {
    let lock = std::fs::File::options()
        .write(true)
        .open(folder.join(LOCK_FILE))
        .unwrap();
    let began = SystemTime::now().checked_sub(Duration::from_secs(3600));
    lock.set_modified(began.unwrap()).unwrap();
}

/// As a scanner or a program that copies files does.
#[tokio::test]
async fn a_question_that_another_program_holds_open_is_taken_away_later() {
    covers!("ARC-045");
    /// `FILE_SHARE_READ` and `FILE_SHARE_WRITE`, without `FILE_SHARE_DELETE`.
    const NO_DELETE: u32 = 3;
    let folder = TempDir::new("second-start").unwrap();
    let app = first(folder.path()).await;
    let shown = Arc::new(AtomicUsize::new(0));
    let mut options = std::fs::File::options();
    options.write(true).create(true).truncate(false);
    let ask = folder.path().join(ASK_FILE);
    let held = options.share_mode(NO_DELETE).open(ask).unwrap();
    let (counts, answers) = (Arc::clone(&shown), Arc::clone(&app));
    let watch = tokio::spawn(Arc::clone(&app).watch(Arc::new(move || {
        answers.answer(|| {
            counts.fetch_add(1, Ordering::SeqCst);
            true
        });
    })));
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(app.is_asked(), "it could be taken away");
    assert_eq!(shown.load(Ordering::SeqCst), 1);
    drop(held);
    while app.is_asked() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // The app looks once while there is no question.
    tokio::time::sleep(HALF).await;
    assert!(matches!(start(folder.path()).await, Start::Second));
    assert_eq!(shown.load(Ordering::SeqCst), 2);
    watch.abort();
}

/// As a program that reads the file and lets no other write to it.
#[tokio::test]
async fn a_question_that_another_program_keeps_from_being_asked_is_asked_later() {
    covers!("ARC-045");
    /// `FILE_SHARE_READ` alone.
    const NO_WRITE: u32 = 1;
    let folder = TempDir::new("second-start").unwrap();
    let app = first(folder.path()).await;
    let ask = folder.path().join(ASK_FILE);
    std::fs::write(&ask, "").unwrap();
    let mut options = std::fs::File::options();
    let held = options.read(true).share_mode(NO_WRITE).open(&ask).unwrap();
    let old = held.metadata().unwrap().modified().unwrap();
    let interface = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        drop(held);
        while std::fs::metadata(&ask).unwrap().modified().unwrap() == old {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        app.answer(|| true);
    };
    let both = async { tokio::join!(start(folder.path()), interface) };
    let (next, ()) = tokio::time::timeout(LIMIT, both).await.unwrap();
    assert!(matches!(next, Start::Second), "{next:?}");
}

/// The other program lets go of the file shortly before the limit, and the app answers after it.
#[tokio::test]
async fn a_question_that_could_be_left_only_late_is_answered() {
    covers!("ARC-045");
    let folder = TempDir::new("second-start").unwrap();
    let app = first(folder.path()).await;
    has_run_for_an_hour(folder.path());
    let ask = folder.path().join(ASK_FILE);
    let mut options = std::fs::File::options();
    options.write(true).create(true).truncate(false);
    let held = options.share_mode(0).open(ask).unwrap();
    let interface = async {
        tokio::time::sleep(LIMIT.saturating_sub(Duration::from_millis(300))).await;
        drop(held);
        tokio::time::sleep(Duration::from_millis(700)).await;
        app.answer(|| true);
    };
    let (next, ()) = tokio::join!(start(folder.path()), interface);
    assert!(matches!(next, Start::Second), "{next:?}");
}

/// Windows refuses access to a file that is being taken away for some milliseconds. A file that
/// may only be read is refused the same way for as long as the test wants.
#[tokio::test]
async fn a_question_that_is_refused_is_asked_again_a_few_times_only() {
    covers!("ARC-045");
    let folder = TempDir::new("second-start").unwrap();
    let app = first(folder.path()).await;
    let ask = folder.path().join(ASK_FILE);
    std::fs::write(&ask, "").unwrap();
    let usual = std::fs::metadata(&ask).unwrap().permissions();
    let mut refused = usual.clone();
    refused.set_readonly(true);

    std::fs::set_permissions(&ask, refused.clone()).unwrap();
    let asked = Instant::now();
    let error = begin(folder.path(), &logger()).await.unwrap_err();
    assert_eq!(error.raw_os_error(), Some(5));
    assert!(asked.elapsed() < HALF, "{:?}", asked.elapsed());

    let interface = async {
        tokio::time::sleep(Duration::from_millis(120)).await;
        std::fs::set_permissions(&ask, usual).unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        app.answer(|| true);
    };
    let (next, ()) = tokio::join!(start(folder.path()), interface);
    assert!(matches!(next, Start::Second), "{next:?}");
}

/// The same limit holds for a start that never gets to ask.
#[tokio::test]
async fn a_start_that_is_kept_from_asking_does_not_wait_for_ever() {
    covers!("ARC-045");
    let folder = TempDir::new("second-start").unwrap();
    let _app = first(folder.path()).await;
    has_run_for_an_hour(folder.path());
    let mut options = std::fs::File::options();
    options.write(true).create(true).truncate(false);
    let ask = folder.path().join(ASK_FILE);
    let _held = options.share_mode(0).open(ask).unwrap();
    let asked = Instant::now();
    assert!(matches!(start(folder.path()).await, Start::Unanswered));
    assert!((LIMIT..OPENS).contains(&asked.elapsed()));
}
