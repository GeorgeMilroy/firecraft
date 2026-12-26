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
//! An app that is only slow to open its window cannot answer yet. So the first start marks when it
//! took its place, by the time at which the lock file was last changed, and one that asks has more
//! patience shortly after that ([`gives_up`]). One that could leave its question only late has a
//! moment more for the answer.
//!
//! A start that gives up leaves its question there, since taking it away is the answer: another one
//! may be waiting for that. A question that is left over is answered by the next window that is
//! shown, which changes nothing for the user. One that cannot be taken away, because another program
//! holds the file open, is tried again until it can, and the window does not come forward for it
//! twice. A start that asks meanwhile shares that question and marks it with the time, for which the
//! window does come forward again.
//!
//! The files hold nothing, and nothing but those two times is read of them. This lock is apart from
//! that of the store ([`crate::instance`]): the CLI may hold the store, and has no window to show.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use firecraft_model::text;
use firecraft_ports::Logger;
use tokio::time::sleep;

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
/// How long after an app took its place it may still be opening its window.
const OPENS: Duration = Duration::from_secs(15);
/// How long the second one waits at least once its question is there: the first looks for it only
/// now and then, and shows its window before it takes it away. No start waits longer than [`OPENS`]
/// and this.
const ANSWERS: Duration = Duration::from_secs(1);
/// How often the second one tries again to ask, a [`PAUSE`] apart, where it was refused access: a
/// file that is being taken away refuses it for some milliseconds, one that may not be used always.
const REFUSALS: u8 = 5;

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

/// A question, by the time at which a start last asked it, where the system tells that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Question(Option<SystemTime>);

/// The first start, for as long as this is held.
#[derive(Debug)]
pub struct FirstStart {
    ask: PathBuf,
    /// The question for which the window was shown and which could not be taken away yet.
    shown: Mutex<Option<Question>>,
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
    let first = |lock: File| {
        // Without it, whoever asks has the usual patience.
        let _ = lock.set_modified(SystemTime::now());
        Start::First(Arc::new(FirstStart {
            ask: ask.clone(),
            shown: Mutex::new(None),
            leaves: AtomicBool::new(false),
            lock,
        }))
    };
    lock = match taken(lock)? {
        Ok(lock) => return Ok(first(lock)),
        Err(held) => held,
    };
    let asked = Instant::now();
    // When the question was left, and how often that was refused before.
    let mut left: Option<Instant> = None;
    let mut refusals = 0_u8;
    loop {
        // The place comes first: the question is not answered by one that ended.
        lock = match taken(lock)? {
            Ok(lock) => return Ok(first(lock)),
            Err(held) => held,
        };
        if left.is_none() {
            match open(ASK_FILE, text!("window request file")) {
                Ok(question) => {
                    // The window may have been shown for this question before. Without the time, it
                    // is not shown again.
                    let _ = question.set_modified(SystemTime::now());
                    left = Some(Instant::now());
                }
                Err(error) if passes(&error) => {}
                Err(error) if refusals < REFUSALS && is_refused(&error) && !ask.is_dir() => {
                    refusals = refusals.saturating_add(1);
                }
                Err(error) => return Err(error),
            }
        } else if is_gone(&ask) {
            return Ok(Start::Second);
        }
        let began = lock.metadata().and_then(|it| it.modified()).ok();
        // None for a time that is still to come.
        let runs = began.and_then(|began| SystemTime::now().duration_since(began).ok());
        if gives_up(asked.elapsed(), left.map(|left| left.elapsed()), runs) {
            return Ok(Start::Unanswered);
        }
        sleep(PAUSE).await;
    }
}

/// Whether a start that has `waited` in all waits no more. `there` is how long its question has been
/// there, if it could leave it: that is given [`ANSWERS`] at least. `runs` is how long the app has
/// had its place, where that is known: one that may still be opening its window is given more time.
/// That comes from a clock that can be set to anything, so `waited`, which does not, bounds it.
fn gives_up(waited: Duration, there: Option<Duration>, runs: Option<Duration>) -> bool {
    let may_open = runs.is_some_and(|runs| runs < OPENS);
    waited >= if may_open { OPENS } else { LIMIT } && there.is_none_or(|there| there >= ANSWERS)
}

/// Whether the question may be asked a moment after this `error`: another program keeps the file to
/// itself, or, on macOS and Linux, the first start took away the question of another one while this
/// one opened it.
fn passes(error: &io::Error) -> bool {
    /// `ERROR_SHARING_VIOLATION` of the Windows API.
    const SHARING_VIOLATION: i32 = 32;
    if cfg!(windows) {
        error.raw_os_error() == Some(SHARING_VIOLATION)
    } else {
        error.kind() == io::ErrorKind::NotFound
    }
}

/// Whether `error` is that access was refused on Windows, as it also is to a file that the first
/// start is just taking away.
fn is_refused(error: &io::Error) -> bool {
    /// `ERROR_ACCESS_DENIED` of the Windows API.
    const ACCESS_DENIED: i32 = 5;
    cfg!(windows) && error.raw_os_error() == Some(ACCESS_DENIED)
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
            } else {
                self.set_shown(None);
            }
            sleep(LOOKS).await;
        }
    }

    /// Whether another start waits for the window.
    #[must_use]
    pub fn is_asked(&self) -> bool {
        self.question().is_some()
    }

    fn question(&self) -> Option<Question> {
        if self.is_leaving() {
            return None;
        }
        let file = fs::symlink_metadata(&self.ask).ok()?;
        Some(Question(file.modified().ok()))
    }

    fn set_shown(&self, question: Option<Question>) {
        *self.shown.lock().unwrap_or_else(PoisonError::into_inner) = question;
    }

    /// Answers a start that waits, on the interface's thread: calls `show` and, when that says that
    /// the window is shown, takes the question away. A question that stays, as while another program
    /// holds the file open, is tried again at the next call, which calls `show` only if another start has asked meanwhile.
    pub fn answer(&self, show: impl FnOnce() -> bool) {
        self.answer_with(show, |ask| fs::remove_file(ask));
    }

    fn answer_with(
        &self,
        show: impl FnOnce() -> bool,
        remove: impl FnOnce(&Path) -> io::Result<()>,
    ) {
        // Read before the window is shown: a start that asks after that is not answered by it.
        let Some(question) = self.question() else {
            return;
        };
        let shown = *self.shown.lock().unwrap_or_else(PoisonError::into_inner);
        if shown != Some(question) && !show() {
            return;
        }
        let stays = remove(&self.ask).is_err_and(|error| error.kind() != io::ErrorKind::NotFound);
        self.set_shown(stays.then_some(question));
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
    use super::{ANSWERS, ASK_FILE, FirstStart, LIMIT, LOCK_FILE, OPENS, Start, begin, gives_up};
    use crate::SystemClock;
    use firecraft_ports::{Logger, RingBufferSink};
    use firecraft_testkit::{TempDir, covers};
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant, SystemTime};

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

    /// Has the app over `folder` have its place since `began`.
    fn has_run_since(folder: &Path, began: SystemTime) {
        let lock = std::fs::File::options()
            .write(true)
            .open(folder.join(LOCK_FILE))
            .unwrap();
        lock.set_modified(began).unwrap();
    }

    fn an_hour_ago() -> SystemTime {
        SystemTime::now()
            .checked_sub(Duration::from_secs(3600))
            .unwrap()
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
        has_run_since(folder.path(), an_hour_ago());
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
        has_run_since(folder.path(), an_hour_ago());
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

    /// An app that has just been started and is slow to open its window is waited for.
    #[tokio::test]
    async fn an_app_that_is_still_opening_its_window_is_given_time() {
        covers!("ARC-045");
        let folder = TempDir::new("second-start").unwrap();
        // One that ran long ago leaves its time, which is not that of the next one.
        drop(first(folder.path()).await);
        has_run_since(folder.path(), an_hour_ago());
        let opens = first(folder.path()).await;
        let window = async {
            tokio::time::sleep(LIMIT.saturating_add(HALF)).await;
            opens.answer(|| true);
        };
        let (next, ()) = tokio::join!(start(folder.path()), window);
        assert!(matches!(next, Start::Second), "{next:?}");
    }

    /// The time in the file may be anything: a clock was set, or another program changed the file.
    #[tokio::test]
    async fn a_time_that_cannot_be_right_gives_no_one_more_patience() {
        covers!("ARC-045");
        let now = SystemTime::now();
        let times = [
            now.checked_add(Duration::from_secs(3600)),
            now.checked_sub(Duration::from_secs(3600 * 24 * 365 * 9)),
        ];
        let [ahead, ago] = times.map(async |began| {
            let folder = TempDir::new("second-start").unwrap();
            let hangs = first(folder.path()).await;
            has_run_since(folder.path(), began.unwrap());
            let asked = Instant::now();
            let next = start(folder.path()).await;
            drop(hangs);
            (next, asked.elapsed())
        });
        for (next, waited) in <[_; 2]>::from(tokio::join!(ahead, ago)) {
            assert!(matches!(next, Start::Unanswered), "{next:?}");
            assert!(waited < OPENS, "{waited:?}");
        }
    }

    #[test]
    fn no_start_waits_longer_than_an_app_may_take_to_open_its_window() {
        covers!("ARC-045");
        let short = Duration::from_millis(1);
        let before = |time: Duration| time.saturating_sub(short);
        for unknown in [None, Some(OPENS), Some(Duration::MAX)] {
            assert!(!gives_up(before(LIMIT), Some(before(LIMIT)), unknown));
            assert!(gives_up(LIMIT, Some(LIMIT), unknown), "{unknown:?}");
        }
        // Also when the clock stands still.
        for opening in [Duration::ZERO, before(OPENS)] {
            assert!(!gives_up(before(OPENS), Some(before(OPENS)), Some(opening)));
            assert!(gives_up(OPENS, Some(OPENS), Some(opening)));
        }
    }

    #[test]
    fn a_question_that_was_left_late_is_given_time_for_its_answer() {
        covers!("ARC-045");
        let nearly = ANSWERS.saturating_sub(Duration::from_millis(1));
        for (limit, runs) in [(LIMIT, OPENS), (OPENS, Duration::ZERO)] {
            for there in [Duration::ZERO, nearly] {
                let waited = limit.saturating_add(there);
                assert!(!gives_up(waited, Some(there), Some(runs)), "{waited:?}");
            }
            // The question is left before the limit, so this is the longest wait there is.
            let longest = limit.saturating_add(ANSWERS);
            assert!(gives_up(longest, Some(ANSWERS), Some(runs)));
            // One that never got to ask waits for no answer.
            assert!(gives_up(limit, None, Some(runs)));
        }
    }

    /// `hold` keeps the question from being taken away until what it gives is called. The window
    /// comes once for it, and a start that asks once it is gone is answered.
    async fn is_answered_though_held(hold: impl FnOnce(&Path) -> Box<dyn FnOnce()>) {
        let folder = TempDir::new("second-start").unwrap();
        let app = first(folder.path()).await;
        let shown = Arc::new(AtomicUsize::new(0));
        let release = hold(&folder.path().join(ASK_FILE));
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
        release();
        while app.is_asked() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // The app looks once while there is no question.
        tokio::time::sleep(HALF).await;
        assert!(matches!(start(folder.path()).await, Start::Second));
        assert_eq!(shown.load(Ordering::SeqCst), 2);
        watch.abort();
    }

    /// A folder in place of the file is what no system removes as a file.
    #[tokio::test]
    async fn a_question_that_cannot_be_taken_away_shows_the_window_once() {
        covers!("ARC-045");
        is_answered_though_held(|ask| {
            std::fs::create_dir(ask).unwrap();
            let ask = ask.to_path_buf();
            Box::new(move || std::fs::remove_dir(ask).unwrap())
        })
        .await;
    }

    /// As a scanner or a program that copies files does. The requirement is held by the test above,
    /// which runs on every system.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_question_that_another_program_holds_open_is_taken_away_later() {
        use std::os::windows::fs::OpenOptionsExt as _;
        /// `FILE_SHARE_READ` and `FILE_SHARE_WRITE`, without `FILE_SHARE_DELETE`.
        const NO_DELETE: u32 = 3;
        is_answered_though_held(|ask| {
            let mut options = std::fs::File::options();
            options.write(true).create(true).truncate(false);
            let held = options.share_mode(NO_DELETE).open(ask).unwrap();
            Box::new(move || drop(held))
        })
        .await;
    }

    /// A start that asks while the question of another one cannot be taken away shares it, and is not
    /// answered by the window that was shown before.
    #[tokio::test]
    async fn a_start_that_asks_while_a_question_is_held_has_the_window_shown_again() {
        covers!("ARC-045");
        let folder = TempDir::new("second-start").unwrap();
        let app = first(folder.path()).await;
        std::fs::write(folder.path().join(ASK_FILE), "").unwrap();
        let shown = AtomicUsize::new(0);
        let show = || {
            shown.fetch_add(1, Ordering::SeqCst);
            true
        };
        let looks_twice_while_held = || {
            for _ in 0..2 {
                app.answer_with(show, |_| Err(std::io::ErrorKind::ResourceBusy.into()));
            }
            shown.load(Ordering::SeqCst)
        };
        assert_eq!(looks_twice_while_held(), 1);
        let interface = async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert_eq!(looks_twice_while_held(), 2);
            app.answer(|| panic!("it was shown for both"));
        };
        let (next, ()) = tokio::join!(start(folder.path()), interface);
        assert!(matches!(next, Start::Second), "{next:?}");
    }

    /// The app then opens its window without being found, and nobody waits for that.
    #[tokio::test]
    async fn a_question_that_can_never_be_asked_is_not_tried_again() {
        covers!("ARC-045");
        let folder = TempDir::new("second-start").unwrap();
        let _app = first(folder.path()).await;
        std::fs::create_dir(folder.path().join(ASK_FILE)).unwrap();
        // Without one pause.
        let logger = logger().0;
        let asks = begin(folder.path(), &logger);
        let ended = tokio::time::timeout(Duration::ZERO, asks).await;
        assert!(ended.expect("it tried again").is_err());
    }

    /// As a program that reads the file and lets no other write to it.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_question_that_another_program_keeps_from_being_asked_is_asked_later() {
        use std::os::windows::fs::OpenOptionsExt as _;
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
    #[cfg(windows)]
    #[tokio::test]
    async fn a_question_that_could_be_left_only_late_is_answered() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let folder = TempDir::new("second-start").unwrap();
        let app = first(folder.path()).await;
        has_run_since(folder.path(), an_hour_ago());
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
    #[cfg(windows)]
    #[tokio::test]
    async fn a_question_that_is_refused_is_asked_again_a_few_times_only() {
        let folder = TempDir::new("second-start").unwrap();
        let app = first(folder.path()).await;
        let ask = folder.path().join(ASK_FILE);
        std::fs::write(&ask, "").unwrap();
        let usual = std::fs::metadata(&ask).unwrap().permissions();
        let mut refused = usual.clone();
        refused.set_readonly(true);

        std::fs::set_permissions(&ask, refused.clone()).unwrap();
        let asked = Instant::now();
        let error = begin(folder.path(), &logger().0).await.unwrap_err();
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
    #[cfg(windows)]
    #[tokio::test]
    async fn a_start_that_is_kept_from_asking_does_not_wait_for_ever() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let folder = TempDir::new("second-start").unwrap();
        let _app = first(folder.path()).await;
        has_run_since(folder.path(), an_hour_ago());
        let mut options = std::fs::File::options();
        options.write(true).create(true).truncate(false);
        let ask = folder.path().join(ASK_FILE);
        let _held = options.share_mode(0).open(ask).unwrap();
        let asked = Instant::now();
        assert!(matches!(start(folder.path()).await, Start::Unanswered));
        assert!((LIMIT..OPENS).contains(&asked.elapsed()));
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
