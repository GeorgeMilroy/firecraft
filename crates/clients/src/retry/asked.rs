//! The wait an error answer asks for (ARC-052): a `Retry-After` header, in either of its forms
//! (RFC 9110 section 10.2.3), or a `google.rpc.RetryInfo` detail of the AIP-193 error body,
//! whose `retryDelay` is a protocol buffer `Duration` in its JSON form (`"1.5s"`).
//!
//! The register does not record whether Google's APIs send either, so neither is needed: an
//! answer that has neither, or one that cannot be read, asks for nothing, and the drawn delay
//! stands.

use std::time::Duration;

use firecraft_model::{UtcTime, http_date};
use firecraft_ports::Header;

use crate::json::Value;

/// The most digits of the seconds of a `retryDelay`: those of the largest `Duration` the
/// protocol buffer type allows (315,576,000,000 seconds).
const MAX_SECONDS_DIGITS: usize = 12;

/// The most digits of the fraction of a `retryDelay`: nanoseconds.
const MAX_FRACTION_DIGITS: usize = 9;

/// The longest wait that `headers` and the AIP-193 `error` object of the body ask for, at `now`
/// by the device's wall clock; `None` when they ask for none. Of several `Retry-After` headers,
/// the longest that can be read is taken: one that cannot be read hides none of the others.
pub(crate) fn asked_wait(
    headers: &[Header],
    error: Option<&Value>,
    now: UtcTime,
) -> Option<Duration> {
    let header = headers
        .iter()
        .filter(|header| header.name() == "retry-after")
        .filter_map(|header| retry_after(header.value(), now))
        .max();
    let detail = error.and_then(retry_info);
    header.max(detail)
}

/// A `Retry-After` value: a number of seconds, or the date after which to try again, read
/// against `now`. A date already past asks for no wait; a number too large for a duration asks
/// for the longest one.
pub(crate) fn retry_after(value: &[u8], now: UtcTime) -> Option<Duration> {
    let text = std::str::from_utf8(value)
        .ok()?
        .trim_matches(|c| c == ' ' || c == '\t');
    if !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Some(text.parse().map_or(Duration::MAX, Duration::from_secs));
    }
    let at = http_date::parse(text, now)?.checked_mul(1000)?;
    let millis = at.saturating_sub(now.millis_since_epoch());
    Some(Duration::from_millis(u64::try_from(millis).unwrap_or(0)))
}

/// The `retryDelay` of the first `google.rpc.RetryInfo` among the `details` of `error`.
fn retry_info(error: &Value) -> Option<Duration> {
    let info = error
        .get("details")
        .and_then(Value::as_array)?
        .iter()
        .find(|item| {
            item.get("@type")
                .and_then(Value::as_str)
                .is_some_and(|name| name.ends_with("google.rpc.RetryInfo"))
        })?;
    protobuf_duration(info.get("retryDelay").and_then(Value::as_str)?)
}

/// A protocol buffer `Duration` in its JSON form: seconds, an optional fraction of up to nine
/// digits, and `s`. A negative one asks for nothing.
pub(crate) fn protobuf_duration(text: &str) -> Option<Duration> {
    let number = text.strip_suffix('s')?;
    let (seconds, fraction) = number.split_once('.').unwrap_or((number, ""));
    let digits = |part: &str, max: usize| {
        part.len() <= max && part.bytes().all(|byte| byte.is_ascii_digit())
    };
    if seconds.is_empty()
        || !digits(seconds, MAX_SECONDS_DIGITS)
        || !digits(fraction, MAX_FRACTION_DIGITS)
        || (number.contains('.') && fraction.is_empty())
    {
        return None;
    }
    let seconds: u64 = seconds.parse().ok()?;
    let mut nanos: u32 = if fraction.is_empty() {
        0
    } else {
        fraction.parse().ok()?
    };
    for _ in fraction.len()..MAX_FRACTION_DIGITS {
        nanos = nanos.checked_mul(10)?;
    }
    Some(Duration::new(seconds, nanos))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{asked_wait, protobuf_duration, retry_after};
    use crate::json::{self, Limits};
    use firecraft_model::UtcTime;
    use firecraft_ports::Header;
    use firecraft_testkit::covers;

    /// 2026-12-25T12:00:00Z.
    fn now() -> UtcTime {
        UtcTime::from_millis_since_epoch(1_798_200_000_000)
    }

    fn error(body: &str) -> json::Value {
        json::read(
            body.as_bytes(),
            Limits {
                max_bytes: 4096,
                max_depth: 16,
            },
        )
        .unwrap()
        .get("error")
        .unwrap()
        .clone()
    }

    #[test]
    fn retry_after_is_read_in_both_of_its_forms() {
        covers!("ARC-052");
        assert_eq!(retry_after(b"120", now()), Some(Duration::from_secs(120)));
        assert_eq!(retry_after(b" 0\t", now()), Some(Duration::ZERO));
        assert_eq!(
            retry_after(b"99999999999999999999999", now()),
            Some(Duration::MAX)
        );
        assert_eq!(
            retry_after(b"Fri, 25 Dec 2026 12:00:45 GMT", now()),
            Some(Duration::from_secs(45))
        );
        // The obsolete forms are dates too.
        assert_eq!(
            retry_after(b"Friday, 25-Dec-26 12:01:00 GMT", now()),
            Some(Duration::from_secs(60))
        );
        assert_eq!(
            retry_after(b"Fri Dec 25 12:00:10 2026", now()),
            Some(Duration::from_secs(10))
        );
        // A date already past asks for no wait.
        assert_eq!(
            retry_after(b"Fri, 25 Dec 2026 11:00:00 GMT", now()),
            Some(Duration::ZERO)
        );
        for bad in [&b""[..], b"-1", b"1.5", b"soon", b"\xff", b"12 s"] {
            assert_eq!(retry_after(bad, now()), None, "{bad:?}");
        }
    }

    #[test]
    fn retry_info_is_read_from_the_details_of_the_error() {
        covers!("ARC-052");
        let body = r#"{"error":{"code":429,"status":"RESOURCE_EXHAUSTED","details":[
            {"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"RATE_LIMIT_EXCEEDED"},
            {"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay":"7.250s"}]}}"#;
        assert_eq!(
            asked_wait(&[], Some(&error(body)), now()),
            Some(Duration::from_millis(7_250))
        );
        // The longer of the two wins.
        let header = Header::new("retry-after", "9").unwrap();
        assert_eq!(
            asked_wait(&[header], Some(&error(body)), now()),
            Some(Duration::from_secs(9))
        );
        // Neither: nothing asked.
        let plain = r#"{"error":{"code":503,"status":"UNAVAILABLE"}}"#;
        assert_eq!(asked_wait(&[], Some(&error(plain)), now()), None);
        assert_eq!(asked_wait(&[], None, now()), None);
        let unreadable = r#"{"error":{"details":[
            {"@type":"type.googleapis.com/google.rpc.RetryInfo","retryDelay":"soon"}]}}"#;
        assert_eq!(asked_wait(&[], Some(&error(unreadable)), now()), None);
    }

    #[test]
    fn of_several_retry_after_headers_the_longest_readable_one_is_taken() {
        covers!("ARC-052");
        let headers = |values: &[&str]| {
            values
                .iter()
                .map(|value| Header::new("retry-after", *value).unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            asked_wait(&headers(&["3", "20", "7"]), None, now()),
            Some(Duration::from_secs(20))
        );
        // A first value that cannot be read hides nothing.
        assert_eq!(
            asked_wait(&headers(&["soon", "12"]), None, now()),
            Some(Duration::from_secs(12))
        );
        // Both forms compete: the date is 45 seconds ahead.
        assert_eq!(
            asked_wait(
                &headers(&["30", "Fri, 25 Dec 2026 12:00:45 GMT"]),
                None,
                now()
            ),
            Some(Duration::from_secs(45))
        );
        assert_eq!(asked_wait(&headers(&["soon", "-1"]), None, now()), None);
    }

    #[test]
    fn a_protobuf_duration_is_read_as_its_json_form_says() {
        covers!("ARC-052");
        assert_eq!(protobuf_duration("3s"), Some(Duration::from_secs(3)));
        assert_eq!(protobuf_duration("0.5s"), Some(Duration::from_millis(500)));
        assert_eq!(
            protobuf_duration("1.000340012s"),
            Some(Duration::new(1, 340_012))
        );
        for bad in [
            "",
            "s",
            "3",
            "-1s",
            ".5s",
            "1.s",
            "1.0000000001s",
            "1e3s",
            "1 s",
            "9999999999999s",
        ] {
            assert_eq!(protobuf_duration(bad), None, "{bad:?}");
        }
    }
}
