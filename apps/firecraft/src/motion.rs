//! The system's reduced-motion setting as a window's frames follow it (UX-125).

use std::time::Duration;

use firecraft_model::MonotonicTime;
use firecraft_ui_core::appearance::Motion;

/// How long a reading of the system's reduced-motion setting is used before it is read again.
pub const MOTION_READ_INTERVAL: Duration = Duration::from_secs(2);

/// How long the frames wait for the first reading before they take it as failed: a call into the
/// system that never returns must not leave motion reduced for good with no word of why.
pub const FIRST_READING_WAIT: Duration = Duration::from_secs(5);

/// What the frames know of the system's reduced-motion setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Known {
    /// The first reading has not arrived yet.
    NotYet,
    /// The last reading that succeeded: whether the system asks for reduced motion.
    Read(bool),
    /// No reading has ever succeeded: the setting cannot be read here.
    Failed,
}

/// The first reading of the setting with the reader that made it, sent back by the thread that
/// made it.
pub type FirstReading<R> = std::sync::mpsc::Receiver<(Option<bool>, R)>;

/// Makes the first reading of the setting through `read` on a thread of its own, and calls `wake`
/// once it is there. On Windows that first reading loads a Windows Runtime class, which took
/// about 4 ms when measured, as long as a whole frame may take (ARC-040); later readings take
/// microseconds. If the thread cannot start, the reader is lost with it and the reading reads as
/// failed.
pub fn read_first_off_thread<R>(
    mut read: R,
    wake: impl FnOnce() + Send + 'static,
) -> FirstReading<R>
where
    R: FnMut() -> Option<bool> + Send + 'static,
{
    let (send, receive) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("firecraft-motion".to_owned())
        .spawn(move || {
            let reading = read();
            // The interface may be gone already; then nobody needs the answer.
            if send.send((reading, read)).is_ok() {
                wake();
            }
        });
    receive
}

/// The system's reduced-motion setting as the frames see it. The first reading is made off the
/// interface thread ([`read_first_off_thread`]); until it arrives the frames draw with motion
/// reduced, so that a user who asked for it never sees motion while the app finds out, and
/// Settings says nothing about it; once [`FIRST_READING_WAIT`] has passed without it, the
/// setting reads as never read, as after a failed reading, and the first reading is still taken
/// when it comes. From then on a frame drawn [`MOTION_READ_INTERVAL`] or more
/// after the last reading reads it again, on the interface thread, where it takes microseconds.
/// Reading is a call into the operating system, so it is not made on every frame, and it never
/// asks for a frame itself: an idle window stays idle (ARC-043). A reading that fails after one
/// succeeded keeps the last good one: only a setting never read counts as unreadable.
#[derive(Debug)]
pub struct FollowedMotion<R> {
    /// The first reading, until it arrives.
    first: Option<FirstReading<R>>,
    /// When the frames began to wait for the first reading.
    waited_from: MonotonicTime,
    /// The reader, once the first reading has brought it back.
    read: Option<R>,
    read_at: MonotonicTime,
    known: Known,
}

impl<R: FnMut() -> Option<bool>> FollowedMotion<R> {
    /// Waits for `first`, the first reading, without blocking.
    pub const fn new(first: FirstReading<R>, now: MonotonicTime) -> Self {
        Self {
            first: Some(first),
            waited_from: now,
            read: None,
            read_at: now,
            known: Known::NotYet,
        }
    }

    /// Takes in a reading: a failure changes nothing once a reading has succeeded.
    const fn accept(&mut self, reading: Option<bool>) {
        self.known = match (reading, self.known) {
            (Some(reduced), _) => Known::Read(reduced),
            (None, Known::Read(reduced)) => Known::Read(reduced),
            (None, Known::NotYet | Known::Failed) => Known::Failed,
        };
    }

    /// The setting for a frame drawn at `now`: reduced while the first reading has not arrived,
    /// and `None` when it has never been read, or has not arrived [`FIRST_READING_WAIT`] after
    /// the frames began to wait for it.
    pub fn at(&mut self, now: MonotonicTime) -> Option<Motion> {
        if let Some(first) = &self.first {
            match first.try_recv() {
                Ok((reading, read)) => {
                    self.first = None;
                    self.read = Some(read);
                    self.read_at = now;
                    self.accept(reading);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    if self.known == Known::NotYet
                        && now.saturating_duration_since(self.waited_from) >= FIRST_READING_WAIT
                    {
                        self.known = Known::Failed;
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.first = None;
                    self.known = Known::Failed;
                }
            }
        } else if now.saturating_duration_since(self.read_at) >= MOTION_READ_INTERVAL
            && let Some(read) = &mut self.read
        {
            let reading = read();
            self.read_at = now;
            self.accept(reading);
        }
        match self.known {
            Known::NotYet | Known::Read(true) => Some(Motion::Reduced),
            Known::Read(false) => Some(Motion::Full),
            Known::Failed => None,
        }
    }
}

/// Reads the system's reduced-motion setting: `platform-native`'s reader in the app.
pub type ReadMotion = Box<dyn FnMut() -> Option<bool> + Send>;

#[cfg(test)]
#[allow(
    clippy::arithmetic_side_effects,
    reason = "test code: counters and a deadline"
)]
mod tests {
    use super::{
        FIRST_READING_WAIT, FirstReading, FollowedMotion, MOTION_READ_INTERVAL,
        read_first_off_thread,
    };
    use firecraft_model::MonotonicTime;
    use firecraft_testkit::covers;
    use firecraft_ui_core::appearance::Motion;
    use std::cell::Cell;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    fn at(millis: u64) -> MonotonicTime {
        MonotonicTime::from_nanos(0).saturating_add(Duration::from_millis(millis))
    }

    /// A first reading that has arrived, of `reading`, with `read` as the reader for later ones.
    fn arrived<R>(reading: Option<bool>, read: R) -> FirstReading<R> {
        let (send, receive) = mpsc::channel();
        send.send((reading, read)).unwrap();
        receive
    }

    #[test]
    fn the_reduced_motion_setting_is_read_at_start_and_again_after_two_seconds_of_frames() {
        covers!("UX-125", "ARC-043");
        let system = Cell::new(Some(true));
        let reads = Cell::new(0_u32);
        let read = || {
            reads.set(reads.get() + 1);
            system.get()
        };
        let mut motion = FollowedMotion::new(arrived(Some(true), read), at(0));
        assert_eq!(motion.at(at(0)), Some(Motion::Reduced));
        assert_eq!(reads.get(), 0, "the first reading came from elsewhere");

        // A change is not read before two seconds have passed, however many frames are drawn.
        system.set(Some(false));
        for millis in [16, 500, 1_999] {
            assert_eq!(motion.at(at(millis)), Some(Motion::Reduced), "{millis}");
        }
        assert_eq!(reads.get(), 0);
        let interval = u64::try_from(MOTION_READ_INTERVAL.as_millis()).unwrap();
        assert_eq!(interval, 2_000);
        assert_eq!(motion.at(at(2_000)), Some(Motion::Full), "read again");
        assert_eq!(reads.get(), 1);
        // The next reading waits two seconds from this one.
        system.set(Some(true));
        assert_eq!(motion.at(at(3_999)), Some(Motion::Full));
        assert_eq!(motion.at(at(4_000)), Some(Motion::Reduced));
        assert_eq!(reads.get(), 2);
    }

    #[test]
    fn until_the_first_reading_arrives_motion_is_reduced_and_nothing_is_read_on_the_frame() {
        covers!("UX-125", "ARC-040");
        let reads = Cell::new(0_u32);
        let (send, receive) = mpsc::channel();
        let mut motion = FollowedMotion::new(receive, at(0));
        // Not read yet: reduced, not unknown, so that Settings shows no notice, for up to five
        // seconds, and no frame reads the setting itself.
        for millis in [0, 16, 2_000, 4_999] {
            assert_eq!(motion.at(at(millis)), Some(Motion::Reduced), "{millis}");
        }
        // It arrives: full motion from the next frame, read again two seconds after it arrived.
        let read = || {
            reads.set(reads.get() + 1);
            Some(true)
        };
        send.send((Some(false), read)).unwrap();
        assert_eq!(motion.at(at(5_016)), Some(Motion::Full));
        assert_eq!(reads.get(), 0);
        assert_eq!(motion.at(at(7_015)), Some(Motion::Full));
        assert_eq!(motion.at(at(7_016)), Some(Motion::Reduced));
        assert_eq!(reads.get(), 1);

        // Made on a thread of its own: the frame does not wait for it.
        let (release, wait) = mpsc::channel::<()>();
        let woken = Arc::new(AtomicBool::new(false));
        let woke = Arc::clone(&woken);
        let first = read_first_off_thread(
            move || {
                wait.recv().unwrap();
                Some(false)
            },
            move || woke.store(true, Ordering::SeqCst),
        );
        let mut motion = FollowedMotion::new(first, at(0));
        assert_eq!(motion.at(at(16)), Some(Motion::Reduced), "the frame waited");
        assert!(!woken.load(Ordering::SeqCst));
        release.send(()).unwrap();
        // A wake that never comes fails here, rather than holding the test until the runner
        // ends it.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !woken.load(Ordering::SeqCst) {
            assert!(
                std::time::Instant::now() < deadline,
                "the reading thread never woke the frames"
            );
            std::thread::yield_now();
        }
        assert_eq!(motion.at(at(32)), Some(Motion::Full), "the reading arrived");
    }

    #[test]
    fn a_first_reading_that_does_not_arrive_in_five_seconds_reads_as_failed_until_it_comes() {
        covers!("UX-125");
        let interval = u64::try_from(FIRST_READING_WAIT.as_millis()).unwrap();
        assert_eq!(interval, 5_000);
        let system = Cell::new(Some(true));
        let (send, receive) = mpsc::channel();
        let mut motion = FollowedMotion::new(receive, at(1_000));
        assert_eq!(motion.at(at(5_999)), Some(Motion::Reduced));
        // A call into the system that hangs: after five seconds Settings says the setting could
        // not be read, as after a failed reading, rather than keeping motion reduced in silence.
        assert_eq!(motion.at(at(6_000)), None);
        assert_eq!(motion.at(at(60_000)), None);
        // It comes after all: it is taken, and read again two seconds later.
        send.send((Some(false), || system.get())).unwrap();
        assert_eq!(motion.at(at(61_000)), Some(Motion::Full));
        assert_eq!(motion.at(at(63_000)), Some(Motion::Reduced));
        // A late answer that is a failure leaves the setting unknown.
        let (send, receive) = mpsc::channel();
        let mut motion = FollowedMotion::new(receive, at(0));
        assert_eq!(motion.at(at(5_000)), None);
        send.send((None, || None)).unwrap();
        assert_eq!(motion.at(at(6_000)), None);
    }

    #[test]
    fn a_setting_never_read_is_unknown_and_a_later_failure_keeps_the_last_good_reading() {
        covers!("UX-125");
        // Never read: the first reading failed, and the later ones fail too.
        let mut motion = FollowedMotion::new(arrived(None, || None), at(0));
        assert_eq!(motion.at(at(0)), None);
        assert_eq!(motion.at(at(2_000)), None);
        // The thread that was to read it never sent anything: the same.
        let (send, receive) = mpsc::channel::<(Option<bool>, fn() -> Option<bool>)>();
        drop(send);
        let mut motion = FollowedMotion::new(receive, at(0));
        assert_eq!(motion.at(at(0)), None);
        assert_eq!(motion.at(at(2_000)), None);
        // A first reading that failed, then one that succeeded: that one is used.
        let system = Cell::new(Some(true));
        let mut motion = FollowedMotion::new(arrived(None, || system.get()), at(0));
        assert_eq!(motion.at(at(0)), None);
        assert_eq!(motion.at(at(2_000)), Some(Motion::Reduced));
        // A reading that fails after one succeeded keeps it: a user who asked for reduced
        // motion is not switched to full motion by a failed call.
        system.set(None);
        assert_eq!(motion.at(at(4_000)), Some(Motion::Reduced));
        assert_eq!(motion.at(at(60_000)), Some(Motion::Reduced));
        system.set(Some(false));
        assert_eq!(motion.at(at(62_000)), Some(Motion::Full));
    }
}
