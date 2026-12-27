//! A jump of the fake clock beside real loopback I/O: the test says what must have happened
//! first. A clock that moved on after a while of real time would pass a time limit before an
//! answer that is on its way, whenever the machine is slower than that while.

use std::pin::pin;
use std::time::{Duration, Instant};

use firecraft_ports::fakes::FakeClock;

/// How often the reason is looked at. It moves no clock.
const LOOK: Duration = Duration::from_millis(5);

/// How long the reason is waited for, in real time. Longer than any machine needs, and there only so
/// that a reason that never comes fails the test by its name instead of holding up the whole run.
const LIMIT: Duration = Duration::from_secs(30);

/// Runs `work` until `reason` holds, moves `clock` on once, by `wait`, and gives what `work` then
/// ends with. `wait` must be exactly what the nearest sleep still waits, so that the jump ends the
/// time limit the test is about and no other.
///
/// # Panics
///
/// When `work` ends before the jump, when `reason` does not hold within [`LIMIT`], or when the nearest sleep waits for another time.
pub async fn jump_once<T>(
    clock: &FakeClock,
    wait: Duration,
    mut reason: impl FnMut() -> bool,
    work: impl Future<Output = T>,
) -> T {
    let mut work = pin!(work);
    let began = Instant::now();
    loop {
        tokio::select! {
            _ = &mut work => panic!("the work ended before the clock had a reason to jump"),
            () = tokio::time::sleep(LOOK) => {}
        }
        if reason() {
            break;
        }
        assert!(
            began.elapsed() < LIMIT,
            "the clock had no reason to jump within {LIMIT:?}: what the test waits for never happened"
        );
    }
    assert_eq!(clock.nearest_sleeper(), Some(wait), "the wait that ends");
    clock.advance(wait);
    work.await
}
