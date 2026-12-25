//! How a second start of the app finds the first one and has it show its window (ARC-045).
//!
//! The starts meet in the store's folder, which only its user can enter, and by nothing but its
//! files: no socket and no pipe is opened, so nothing listens (ARC-021). The first start holds the
//! lock of [`LOCK_FILE`] for as long as it runs, which the system releases however it ends. A start
//! that finds it held puts [`ASK_FILE`] beside it. The first one looks for that file a few times a
//! second on a task ([`FirstStart::watch`]), which only wakes the interface: the interface shows the
//! window and takes the file away itself ([`FirstStart::answer`]). So one that hangs gives no answer,
//! and neither does one that is ending ([`FirstStart::leave`]). Whoever asks also tries for the lock,
//! and has the first one's place as soon as that has ended.
//!
//! A start that gives up leaves its question there, since taking it away is the answer: another one
//! may be waiting for that. A question that is left over is answered by the next window that is
//! shown, which changes nothing for the user.
//!
//! The files hold nothing and nothing is read of them. This lock is apart from that of the store
//! ([`crate::instance`]): the CLI may hold the store, and has no window to show.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use firecraft_model::text;
use firecraft_ports::Logger;
use tokio::time::{sleep, timeout};

use crate::kv::log_narrowed;
use crate::paths::{Access, create_private_dir, open_private_file};

/// Locked by the start whose window there is.
pub const LOCK_FILE: &str = "window.lock";
/// There while a later start asks for that window.
pub const ASK_FILE: &str = "window.ask";

/// How often the first start looks whether it is asked.
const LOOKS: Duration = Duration::from_millis(250);
/// How often the second one looks whether it was answered.
const PAUSE: Duration = Duration::from_millis(50);
/// How long the second one waits for an answer: an app that hangs gives none. An app that ends has
/// this time for its last writes, which take two seconds at most.
const LIMIT: Duration = Duration::from_secs(3);

/// Wakes the interface, so that it calls [`FirstStart::answer`]. Called on a thread that is not the
/// interface's.
pub type Ring = Arc<dyn Fn() + Send + Sync>;

/// What a start is among those over the same store.
#[derive(Debug)]
pub enum Start {
    /// No other runs, or the one that did has ended.
    First(Arc<FirstStart>),
    /// The app runs, and showed its window.
    Second,
    /// The app runs and did not answer in time.
    Unanswered,
}

/// The first start, for as long as this is held.
#[derive(Debug)]
pub struct FirstStart {
    ask: PathBuf,
    leaves: AtomicBool,
    #[expect(dead_code, reason = "held for its lock, released on drop")]
    lock: File,
}

/// Which start this is over the store in `directory`, which is made if it is not there yet. An app
/// that runs is asked to show its window. A mode that had to be narrowed is logged through `logger`
/// (LOC-007): this comes before the store looks at the folder.
///
/// # Errors
///
/// The folder or one of the two files cannot be used. The app then runs without being found.
pub async fn begin(directory: &Path, logger: &Logger) -> io::Result<Start> {
    log_narrowed(logger, create_private_dir(directory)?, text!("directory"));
    let open = |name: &str, what| {
        let (file, narrowed) = open_private_file(&directory.join(name), Access::ReadWrite)?;
        log_narrowed(logger, narrowed, what);
        io::Result::Ok(file)
    };
    let mut lock = open(LOCK_FILE, text!("window lock file"))?;
    let ask = directory.join(ASK_FILE);
    let first = |lock| {
        Start::First(Arc::new(FirstStart {
            ask: ask.clone(),
            leaves: AtomicBool::new(false),
            lock,
        }))
    };
    lock = match taken(lock)? {
        Ok(lock) => return Ok(first(lock)),
        Err(held) => held,
    };
    drop(open(ASK_FILE, text!("window request file"))?);
    let settled = async {
        loop {
            // The place comes first: the question is not answered by one that ended.
            lock = match taken(lock)? {
                Ok(lock) => return Ok(first(lock)),
                Err(held) => held,
            };
            if is_gone(&ask) {
                return Ok(Start::Second);
            }
            sleep(PAUSE).await;
        }
    };
    timeout(LIMIT, settled)
        .await
        .unwrap_or(Ok(Start::Unanswered))
}

/// `file` with its lock, or without it while another start has that.
fn taken(file: File) -> io::Result<Result<File, File>> {
    match file.try_lock() {
        Ok(()) => Ok(Ok(file)),
        Err(TryLockError::WouldBlock) => Ok(Err(file)),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

/// Whether there is no such file. One that cannot be looked at is there.
fn is_gone(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
}

impl FirstStart {
    /// Calls `ring` a few times a second while another start asks for the window, for as long as
    /// this is polled or until the app is ending.
    pub async fn watch(self: Arc<Self>, ring: Ring) {
        while !self.is_leaving() {
            if self.is_asked() {
                ring();
            }
            sleep(LOOKS).await;
        }
    }

    /// Whether another start waits for the window.
    #[must_use]
    pub fn is_asked(&self) -> bool {
        !self.is_leaving() && fs::symlink_metadata(&self.ask).is_ok()
    }

    /// Answers a start that waits, on the interface's thread: calls `show` and, when that says that
    /// the window is shown, takes the question away.
    pub fn answer(&self, show: impl FnOnce() -> bool) {
        if !self.is_asked() || !show() {
            return;
        }
        let stays =
            fs::remove_file(&self.ask).is_err_and(|error| error.kind() != io::ErrorKind::NotFound);
        if stays {
            // The window would come to the front again and again.
            self.leave();
        }
    }

    /// The app is ending: it answers no one any more, and whoever asks has its place once it ended.
    pub fn leave(&self) {
        self.leaves.store(true, Ordering::Release);
    }

    fn is_leaving(&self) -> bool {
        self.leaves.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::{ASK_FILE, FirstStart, LOCK_FILE, Start, begin};
    use crate::SystemClock;
    use firecraft_ports::{Logger, RingBufferSink};
    use firecraft_testkit::{TempDir, covers};
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    const HALF: Duration = Duration::from_millis(1_500);

    fn logger() -> (Logger, Arc<RingBufferSink>) {
        let sink = Arc::new(RingBufferSink::default());
        (
            Logger::new(sink.clone(), Arc::new(SystemClock::new())),
            sink,
        )
    }

    async fn start(folder: &Path) -> Start {
        begin(folder, &logger().0).await.unwrap()
    }

    async fn first(folder: &Path) -> Arc<FirstStart> {
        let Start::First(first) = start(folder).await else {
            panic!("no app runs");
        };
        first
    }

    #[tokio::test]
    async fn every_later_start_has_the_first_show_its_window_until_that_ends() {
        covers!("ARC-045");
        let folder = TempDir::new("second-start").unwrap();
        let other = TempDir::new("second-start").unwrap();
        let app = first(folder.path()).await;
        let shown = Arc::new(AtomicUsize::new(0));
        let (counts, answers) = (Arc::clone(&shown), Arc::clone(&app));
        let watch = tokio::spawn(Arc::clone(&app).watch(Arc::new(move || {
            answers.answer(|| {
                counts.fetch_add(1, Ordering::SeqCst);
                true
            });
        })));
        tokio::task::yield_now().await;
        assert_eq!(shown.load(Ordering::SeqCst), 0);
        for asked in 1..=3 {
            assert!(matches!(start(folder.path()).await, Start::Second));
            assert_eq!(shown.load(Ordering::SeqCst), asked);
        }
        // The app over another store is another app.
        assert!(matches!(start(other.path()).await, Start::First(_)));

        watch.abort();
        let _ = watch.await;
        drop(app);
        assert!(matches!(start(folder.path()).await, Start::First(_)));
    }

    /// The task that looks for the question goes on while the interface hangs, and that is no
    /// answer. Neither is a window that could not be shown.
    #[tokio::test]
    async fn an_app_that_does_not_answer_holds_no_one_up_for_long() {
        covers!("ARC-045");
        let folder = TempDir::new("second-start").unwrap();
        let hangs = first(folder.path()).await;
        let rung = Arc::new(AtomicUsize::new(0));
        let (counts, fails) = (Arc::clone(&rung), Arc::clone(&hangs));
        let watch = tokio::spawn(Arc::clone(&hangs).watch(Arc::new(move || {
            counts.fetch_add(1, Ordering::SeqCst);
            fails.answer(|| false);
        })));
        assert!(matches!(start(folder.path()).await, Start::Unanswered));
        assert!(rung.load(Ordering::SeqCst) > 1, "it is told again");
        watch.abort();
    }

    #[tokio::test]
    async fn one_that_gives_up_is_no_answer_for_another_that_asks() {
        covers!("ARC-045");
        let folder = TempDir::new("second-start").unwrap();
        let hangs = first(folder.path()).await;
        let later = async {
            tokio::time::sleep(HALF).await;
            start(folder.path()).await
        };
        let (second, third) = tokio::join!(start(folder.path()), later);
        assert!(matches!(second, Start::Unanswered));
        assert!(matches!(third, Start::Unanswered), "{third:?}");
        // The app is well again: its window comes once, for all who asked.
        assert!(hangs.is_asked());
        hangs.answer(|| true);
        assert!(!folder.path().join(ASK_FILE).exists());
        assert!(!hangs.is_asked());
    }

    /// An app that is ending answers no one, though its interface still runs, and whoever asked
    /// meanwhile takes its place as soon as it has ended.
    #[tokio::test]
    async fn a_start_that_asks_an_app_that_is_ending_takes_its_place() {
        covers!("ARC-045");
        let folder = TempDir::new("second-start").unwrap();
        let ends = first(folder.path()).await;
        ends.leave();
        let end = async {
            for _ in 0..10 {
                ends.answer(|| panic!("its window is going"));
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            drop(ends);
            Instant::now()
        };
        let next = async { (start(folder.path()).await, Instant::now()) };
        let (ended, (next, began)) = tokio::join!(end, next);
        assert!(matches!(next, Start::First(_)), "{next:?}");
        assert!(began.saturating_duration_since(ended) < HALF);
    }

    /// LOC-007 on macOS and Linux: this looks at the folder before the store does, so what it
    /// narrows is logged here or nowhere.
    #[tokio::test]
    async fn a_folder_that_others_could_read_is_narrowed_and_logged() {
        covers!("LOC-007");
        let temp = TempDir::new("second-start").unwrap();
        let folder = temp.path().join("store");
        let (logger, sink) = logger();
        drop(begin(&folder, &logger).await.unwrap());
        assert!(sink.entries().is_empty());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let set = |path: &Path, mode| {
                std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
            };
            set(&folder, 0o755);
            set(&folder.join(LOCK_FILE), 0o644);
            drop(begin(&folder, &logger).await.unwrap());
            let logged: Vec<String> = sink.entries().iter().map(ToString::to_string).collect();
            assert_eq!(logged.len(), 2, "{logged:?}");
        }
        assert!(folder.join(LOCK_FILE).exists());
    }
}
