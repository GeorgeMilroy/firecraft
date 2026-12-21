//! The delay before a retry (ARC-052): full jitter, drawn uniformly between zero and a bound
//! that doubles with each retry from half a second up to 32 seconds.

use std::time::Duration;

use firecraft_ports::Random;

/// The bound of the delay before the first retry.
pub const FIRST_BOUND: Duration = Duration::from_millis(500);

/// The largest bound of a delay, whatever the retry.
pub const MAX_BOUND: Duration = Duration::from_secs(32);

/// How many times a draw that falls in the biased part of the range is drawn again before the
/// bound itself is taken. One draw in 2^64 / range is redrawn, so this is never reached by a
/// working generator.
const MAX_REDRAWS: usize = 64;

/// The bound of the delay before the `retry`-th retry, counted from 1: min(32 s, 0.5 s ×
/// 2^(retry − 1)). A `retry` of 0 is read as 1.
#[must_use]
pub fn delay_bound(retry: u32) -> Duration {
    let doublings = retry.saturating_sub(1);
    // 2^6 × 0.5 s is 32 s already, so more doublings change nothing and the shift never
    // overflows.
    let factor = 1_u32.checked_shl(doublings.min(6)).unwrap_or(u32::MAX);
    FIRST_BOUND.saturating_mul(factor).min(MAX_BOUND)
}

/// The delay before the `retry`-th retry: drawn from `random` uniformly between zero and
/// [`delay_bound`], both included, to the microsecond. A generator that fails gives the bound
/// itself, the longest wait the rule allows, so that a failing generator never makes the retries
/// come faster.
#[must_use]
pub fn draw_delay(random: &dyn Random, retry: u32) -> Duration {
    let bound = delay_bound(retry);
    let bound_micros = u64::try_from(bound.as_micros()).unwrap_or(u64::MAX);
    uniform_up_to(random, bound_micros).map_or(bound, Duration::from_micros)
}

/// A number drawn uniformly from 0 to `max`, both included, by Lemire's method: a 64-bit draw
/// times the size of the range, whose high half is the result, drawn again when its low half
/// falls in the part of the range that would favour some results.
fn uniform_up_to(random: &dyn Random, max: u64) -> Option<u64> {
    let Some(range) = max.checked_add(1) else {
        // The whole of u64: every draw is uniform as it is.
        return draw(random);
    };
    // 2^64 mod range: the low halves below it would be counted once too often.
    let biased = range.wrapping_neg().checked_rem(range)?;
    for _ in 0..MAX_REDRAWS {
        let product = u128::from(draw(random)?).checked_mul(u128::from(range))?;
        let low = u64::try_from(product & u128::from(u64::MAX)).ok()?;
        if low >= biased {
            return u64::try_from(product.checked_shr(64)?).ok();
        }
    }
    None
}

fn draw(random: &dyn Random) -> Option<u64> {
    let mut bytes = [0_u8; 8];
    random.fill(&mut bytes).ok()?;
    Some(u64::from_le_bytes(bytes))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{FIRST_BOUND, MAX_BOUND, delay_bound, draw_delay, uniform_up_to};
    use firecraft_model::{Category, Error, error_code};
    use firecraft_ports::fakes::FakeRandom;
    use firecraft_testkit::covers;

    #[test]
    fn the_bound_doubles_from_half_a_second_up_to_thirty_two_seconds() {
        covers!("ARC-052");
        let bounds: Vec<u64> = (1..=9)
            .map(|retry| u64::try_from(delay_bound(retry).as_millis()).unwrap())
            .collect();
        assert_eq!(
            bounds,
            [
                500, 1_000, 2_000, 4_000, 8_000, 16_000, 32_000, 32_000, 32_000
            ]
        );
        assert_eq!(delay_bound(0), FIRST_BOUND);
        assert_eq!(delay_bound(u32::MAX), MAX_BOUND);
    }

    #[test]
    fn every_result_of_a_small_range_is_drawn_and_none_beyond_it() {
        covers!("ARC-052");
        let random = FakeRandom::with_seed(7);
        let mut seen = [0_u32; 4];
        for _ in 0..4_000 {
            let drawn = uniform_up_to(&random, 3).unwrap();
            let slot = &mut seen[usize::try_from(drawn).unwrap()];
            *slot = slot.saturating_add(1);
        }
        // Each of the four values about a quarter of the time.
        for count in seen {
            assert!((800..=1_200).contains(&count), "{seen:?}");
        }
        assert!(uniform_up_to(&random, u64::MAX).is_some());
        assert_eq!(uniform_up_to(&random, 0), Some(0));
    }

    #[test]
    fn a_failing_generator_gives_the_longest_delay_allowed() {
        covers!("ARC-052");
        let random = FakeRandom::with_seed(1);
        random.faults().fail_next(
            FakeRandom::FILL,
            Error::new(Category::Internal, error_code!("test.random_failed")),
        );
        assert_eq!(draw_delay(&random, 3), Duration::from_secs(2));
    }
}
