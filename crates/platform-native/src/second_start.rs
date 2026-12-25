//! How a second start of the app finds the first one and has it show its window (ARC-045).
//!
//! The starts meet in the store's folder, which only its user can enter, and by nothing but its
//! files: no socket and no pipe is opened, so nothing listens (ARC-021). The first start holds the
//! lock of [`LOCK_FILE`] for as long as it runs, which the system releases however it ends. A start
//! that finds it held puts [`ASK_FILE`] beside it; the first one looks for that file a few times a
//! second, takes it away and shows its window. The files hold nothing and nothing is read of them.
//!
//! This lock is apart from that of the store ([`crate::instance`]): the CLI may hold the store, and
//! has no window to show.

use std::fs::{self, File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::time::{sleep, timeout};

use crate::paths::{Access, create_private_dir, open_private_file};

/// Locked by the start whose window there is.
pub const LOCK_FILE: &str = "window.lock";
/// There while a later start asks for that window.
pub const ASK_FILE: &str = "window.ask";

/// How often the first start looks whether it is asked.
const LOOKS: Duration = Duration::from_millis(250);
/// How often the second one looks whether it was answered.
const PAUSE: Duration = Duration::from_millis(50);
/// How long the second one waits for an answer: an app that hangs gives none.
const LIMIT: Duration = Duration::from_secs(3);

/// What the first start does when another one asks for its window.
pub type Show = Arc<dyn Fn() + Send + Sync>;

/// What a start is among those over the same store.
#[derive(Debug)]
pub enum Start {
    /// None ran before.
    First(FirstStart),
    /// The app runs, and took the question for its window.
    Second,
    /// The app runs and did not answer in time.
    Unanswered,
}

/// The first start, for as long as this is held.
#[derive(Debug)]
pub struct FirstStart {
    ask: PathBuf,
    #[expect(dead_code, reason = "held for its lock, released on drop")]
    lock: File,
}

/// Which start this is over the store in `directory`, which is made if it is not there yet. An app
/// that runs is asked to show its window.
///
/// # Errors
///
/// The folder or one of the two files cannot be used. The app then runs without being found.
pub async fn begin(directory: &Path) -> io::Result<Start> {
    create_private_dir(directory)?;
    let ask = directory.join(ASK_FILE);
    let (lock, _) = open_private_file(&directory.join(LOCK_FILE), Access::ReadWrite)?;
    match lock.try_lock() {
        Ok(()) => {
            // Left by a start that was ended while it asked an earlier app.
            let _ = fs::remove_file(&ask);
            return Ok(Start::First(FirstStart { ask, lock }));
        }
        Err(TryLockError::WouldBlock) => {}
        Err(TryLockError::Error(error)) => return Err(error),
    }
    drop(open_private_file(&ask, Access::ReadWrite)?);
    let taken = async {
        while fs::symlink_metadata(&ask).is_ok() {
            sleep(PAUSE).await;
        }
    };
    if timeout(LIMIT, taken).await.is_ok() {
        return Ok(Start::Second);
    }
    let _ = fs::remove_file(&ask);
    Ok(Start::Unanswered)
}

impl FirstStart {
    /// Calls `show` whenever another start asks for the window, for as long as this is polled.
    pub async fn answer(self, show: Show) {
        loop {
            // Taking the question away is the answer, so that each one is answered once.
            if fs::remove_file(&self.ask).is_ok() {
                show();
            }
            sleep(LOOKS).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ASK_FILE, Start, begin};
    use firecraft_testkit::{TempDir, covers};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test]
    async fn every_later_start_has_the_first_show_its_window_until_that_ends() {
        covers!("ARC-045");
        let folder = TempDir::new("second-start").unwrap();
        let other = TempDir::new("second-start").unwrap();
        // A question to an app that is gone is no question to the next one.
        std::fs::write(folder.path().join(ASK_FILE), "").unwrap();
        let Start::First(first) = begin(folder.path()).await.unwrap() else {
            panic!("no app runs");
        };
        let shown = Arc::new(AtomicUsize::new(0));
        let counts = Arc::clone(&shown);
        let answers = tokio::spawn(first.answer(Arc::new(move || {
            counts.fetch_add(1, Ordering::SeqCst);
        })));
        tokio::task::yield_now().await;
        assert_eq!(shown.load(Ordering::SeqCst), 0);
        for asked in 1..=3 {
            assert!(matches!(begin(folder.path()).await.unwrap(), Start::Second));
            assert_eq!(shown.load(Ordering::SeqCst), asked);
        }
        // The app over another store is another app.
        assert!(matches!(
            begin(other.path()).await.unwrap(),
            Start::First(_)
        ));

        answers.abort();
        let _ = answers.await;
        assert!(matches!(
            begin(folder.path()).await.unwrap(),
            Start::First(_)
        ));
    }

    #[tokio::test]
    async fn an_app_that_does_not_answer_holds_no_one_up_for_long() {
        covers!("ARC-045");
        let folder = TempDir::new("second-start").unwrap();
        let hangs = begin(folder.path()).await.unwrap();
        let second = begin(folder.path()).await.unwrap();
        assert!(matches!(second, Start::Unanswered));
        assert!(!folder.path().join(ASK_FILE).exists());
        drop(hangs);
    }
}
