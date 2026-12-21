#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the times, sizes and offsets here are small and fixed by the test"
)]

use std::time::Duration;

use firecraft_model::{Category, UtcTime};
use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

use super::{GrantError, MAX_TOKEN_ANSWER_BYTES, TokenFailure, read_token_answer};

/// 2026-12-25T12:00:00Z.
const NOW_MS: i64 = 1_798_200_000_000;
const NOW_DATE: &str = "Fri, 25 Dec 2026 12:00:00 GMT";

fn now() -> UtcTime {
    UtcTime::from_millis_since_epoch(NOW_MS)
}

fn at(offset_seconds: i64) -> UtcTime {
    UtcTime::from_millis_since_epoch(NOW_MS + offset_seconds * 1000)
}

/// The documented description of a wrong clock (KC-262), which must not decide anything.
const CLOCK_TEXT: &str = "Invalid JWT: Token must be a short-lived token (60 minutes) and in a \
                          reasonable timeframe. Check your 'iat' and 'exp' values and use a clock \
                          with skew to account for clock differences between systems.";
/// The documented description of a bad key (KC-263).
const KEY_TEXT: &str = "Invalid JWT Signature.";

fn error_body(error: &str, description: &str) -> String {
    format!(r#"{{"error": "{error}", "error_description": "{description}"}}"#)
}

fn grant(body: &str, date: Option<&str>) -> TokenFailure {
    read_token_answer(400, body.as_bytes(), date, now()).unwrap_err()
}

#[test]
fn a_success_gives_the_token_and_its_lifetime() {
    covers!("CON-050", "CON-011");
    let body =
        br#"{"access_token": "test-token-1.abc_DEF", "expires_in": 3599, "token_type": "Bearer"}"#;
    let issued = read_token_answer(200, body, Some(NOW_DATE), now()).unwrap();
    assert_eq!(issued.token.expose(), b"test-token-1.abc_DEF");
    assert_eq!(issued.lifetime, Duration::from_secs(3599));
    assert!(!format!("{issued:?}").contains("test-token"));
    // Other members are allowed, and `token_type` is compared without regard to case.
    let body = br#"{"token_type": "bearer", "expires_in": 60, "access_token": "t", "x": [1]}"#;
    assert!(read_token_answer(200, body, None, now()).is_ok());
}

#[test]
fn a_success_that_lacks_what_is_needed_is_an_unexpected_answer() {
    covers!("CON-050", "SEC-061");
    for body in [
        r#"{"access_token": "t", "expires_in": 3599}"#,
        r#"{"access_token": "t", "expires_in": 3599, "token_type": "mac"}"#,
        r#"{"access_token": "t", "token_type": "Bearer"}"#,
        r#"{"access_token": "t", "expires_in": 0, "token_type": "Bearer"}"#,
        r#"{"access_token": "t", "expires_in": -5, "token_type": "Bearer"}"#,
        r#"{"access_token": "t", "expires_in": 1.5, "token_type": "Bearer"}"#,
        r#"{"access_token": "", "expires_in": 3599, "token_type": "Bearer"}"#,
        r#"{"access_token": "a b", "expires_in": 3599, "token_type": "Bearer"}"#,
        r#"{"access_token": 7, "expires_in": 3599, "token_type": "Bearer"}"#,
        r#"{"expires_in": 3599, "token_type": "Bearer"}"#,
        r#"["access_token"]"#,
        "not json",
        "",
    ] {
        let read = read_token_answer(200, body.as_bytes(), None, now()).map(|_| ());
        assert_eq!(
            read,
            Err(TokenFailure::Unexpected { status: 200 }),
            "{body}"
        );
    }
    // An answer above the limit is not read at all.
    let padded = format!(
        r#"{{"access_token": "t", "expires_in": 3599, "token_type": "Bearer"{}}}"#,
        " ".repeat(MAX_TOKEN_ANSWER_BYTES)
    );
    assert_eq!(
        read_token_answer(200, padded.as_bytes(), None, now()).map(|_| ()),
        Err(TokenFailure::Unexpected { status: 200 })
    );
}

#[test]
fn invalid_grant_blames_the_clock_only_when_the_date_header_says_so() {
    covers!("CON-015");
    let body = error_body("invalid_grant", KEY_TEXT);
    // Within five minutes either way: the key, and the connection needs attention.
    for offset in [0, 299, -299, 300, -300] {
        let date = at(offset).to_civil();
        let date = imf(date);
        assert_eq!(
            grant(&body, Some(&date)),
            TokenFailure::CredentialRefused {
                error: GrantError::InvalidGrant
            },
            "{offset}"
        );
    }
    // More than five minutes either way: the clock, with both times.
    for offset in [301, -301, 3 * 3600, -86_400] {
        let date = imf(at(offset).to_civil());
        assert_eq!(
            grant(&body, Some(&date)),
            TokenFailure::ClockWrong {
                device: now(),
                server: at(offset)
            },
            "{offset}"
        );
    }
    // No `Date`, or one that cannot be read: the clock or the key, with the device's time.
    for date in [None, Some("not a date"), Some("")] {
        assert_eq!(
            grant(&body, date),
            TokenFailure::ClockOrKey { device: now() },
            "{date:?}"
        );
    }
}

/// `t` as an IMF-fixdate, as a server writes `Date`.
fn imf(t: firecraft_model::CivilDateTime) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    // The day name is not checked; any valid one will do.
    format!(
        "Mon, {:02} {} {:04} {:02}:{:02}:{:02} GMT",
        t.day,
        MONTHS[usize::from(t.month) - 1],
        t.year,
        t.hour,
        t.minute,
        t.second
    )
}

#[test]
fn the_description_never_decides() {
    covers!("CON-015", "ARC-051");
    // The clock's own description, with a clock that agrees: still the key.
    assert_eq!(
        grant(&error_body("invalid_grant", CLOCK_TEXT), Some(NOW_DATE)),
        TokenFailure::CredentialRefused {
            error: GrantError::InvalidGrant
        }
    );
    // The key's description, with a clock an hour off: the clock.
    let late = imf(at(3600).to_civil());
    assert!(matches!(
        grant(&error_body("invalid_grant", KEY_TEXT), Some(&late)),
        TokenFailure::ClockWrong { .. }
    ));
    // No description at all decides the same.
    assert_eq!(
        grant(r#"{"error": "invalid_grant"}"#, Some(NOW_DATE)),
        grant(&error_body("invalid_grant", "anything"), Some(NOW_DATE))
    );
}

#[test]
fn disabled_client_needs_attention_whatever_the_clock() {
    covers!("CON-053");
    for date in [None, Some(NOW_DATE), Some("Mon, 01 Jan 2024 00:00:00 GMT")] {
        let failure = grant(
            &error_body("disabled_client", "The OAuth client was disabled."),
            date,
        );
        assert_eq!(
            failure,
            TokenFailure::CredentialRefused {
                error: GrantError::DisabledClient
            }
        );
        assert!(failure.needs_attention());
    }
}

#[test]
fn other_answers_are_transient_or_unexpected_and_never_need_attention() {
    covers!("CON-053", "ARC-051");
    let cases: &[(u16, &str, TokenFailure)] = &[
        (
            400,
            r#"{"error": "invalid_scope"}"#,
            TokenFailure::Unexpected { status: 400 },
        ),
        (
            401,
            r#"{"error": "invalid_client"}"#,
            TokenFailure::Unexpected { status: 401 },
        ),
        (400, "not json", TokenFailure::Unexpected { status: 400 }),
        (
            400,
            r#"{"error": ["invalid_grant"]}"#,
            TokenFailure::Unexpected { status: 400 },
        ),
        (
            403,
            r#"{"error": "invalid_grant"}"#,
            TokenFailure::Unexpected { status: 403 },
        ),
        (302, "", TokenFailure::Unexpected { status: 302 }),
        (429, "", TokenFailure::Unavailable { status: 429 }),
        (500, "", TokenFailure::Unavailable { status: 500 }),
        (
            503,
            r#"{"error": "invalid_grant"}"#,
            TokenFailure::Unavailable { status: 503 },
        ),
    ];
    for (status, body, expected) in cases {
        let failure =
            read_token_answer(*status, body.as_bytes(), Some(NOW_DATE), now()).unwrap_err();
        assert_eq!(failure, *expected, "{status} {body}");
        assert!(!failure.needs_attention());
    }
    // A 401 that names `invalid_grant` is read like a 400.
    assert!(
        read_token_answer(401, br#"{"error": "invalid_grant"}"#, None, now())
            .unwrap_err()
            .needs_attention()
    );
}

#[test]
fn each_failure_is_one_error_and_only_credential_faults_need_attention() {
    covers!("CON-015", "CON-053", "SEC-040");
    let cases = [
        (
            TokenFailure::ClockWrong {
                device: now(),
                server: at(600),
            },
            Category::Auth,
            "auth.token.clock_wrong",
            false,
        ),
        (
            TokenFailure::ClockOrKey { device: now() },
            Category::Auth,
            "auth.token.clock_or_key",
            true,
        ),
        (
            TokenFailure::CredentialRefused {
                error: GrantError::InvalidGrant,
            },
            Category::Auth,
            "auth.token.credential_refused",
            true,
        ),
        (
            TokenFailure::Unavailable { status: 429 },
            Category::Quota,
            "auth.token.rate_limited",
            false,
        ),
        (
            TokenFailure::Unavailable { status: 502 },
            Category::Network,
            "auth.token.unavailable",
            false,
        ),
        (
            TokenFailure::Unexpected { status: 400 },
            Category::Internal,
            "auth.token.unexpected_answer",
            false,
        ),
    ];
    for (failure, category, code, attention) in cases {
        let error = failure.to_error();
        assert_eq!(error.category(), category);
        assert_eq!(error.code().as_str(), code);
        assert_eq!(failure.needs_attention(), attention, "{failure:?}");
    }
    let error = TokenFailure::ClockWrong {
        device: now(),
        server: at(600),
    }
    .to_error();
    assert_eq!(
        error.to_string(),
        format!(
            "auth: auth.token.clock_wrong device_time_ms={NOW_MS} server_time_ms={} \
             next=set_clock",
            NOW_MS + 600_000
        )
    );
    assert_eq!(
        TokenFailure::CredentialRefused {
            error: GrantError::DisabledClient
        }
        .to_error()
        .fact("error")
        .and_then(|v| v.as_text()),
        Some("disabled_client")
    );
}

proptest! {
    #![proptest_config(config(1024))]

    #[test]
    fn every_answer_has_exactly_one_reading(
        status in prop_oneof![Just(200_u16), Just(400), Just(401), Just(429), Just(503), any::<u16>()],
        body in prop_oneof![
            prop::collection::vec(any::<u8>(), 0..200),
            Just(br#"{"error": "invalid_grant"}"#.to_vec()),
            Just(br#"{"access_token": "t", "expires_in": 1, "token_type": "Bearer"}"#.to_vec()),
        ],
        date in prop::option::of(prop_oneof![Just(NOW_DATE.to_owned()), ".{0,40}"]),
    ) {
        covers!(P: "CON-015", "CON-053");
        match read_token_answer(status, &body, date.as_deref(), now()) {
            Ok(issued) => {
                prop_assert_eq!(status, 200);
                prop_assert!(issued.lifetime >= Duration::from_secs(1));
            }
            Err(failure) => {
                if failure.needs_attention() || matches!(failure, TokenFailure::ClockWrong { .. }) {
                    prop_assert!(status == 400 || status == 401);
                }
                let _ = failure.to_error();
            }
        }
    }
}

/// CON-015: the device's time is carried in the "clock or key" outcome, so that it can be shown.
#[test]
fn the_clock_or_key_outcome_carries_the_devices_time() {
    covers!("CON-015");
    let body = error_body("invalid_grant", KEY_TEXT);
    let failure = grant(&body, None);
    assert_eq!(failure, TokenFailure::ClockOrKey { device: now() });
    let error = failure.to_error();
    assert_eq!(
        error.fact("device_time_ms").map(|v| v.to_string()),
        Some(NOW_MS.to_string())
    );
    assert_eq!(
        error.to_string(),
        format!(
            "auth: auth.token.clock_or_key device_time_ms={NOW_MS} next=set_clock_or_replace_key"
        )
    );
}

/// CON-015, CON-053: each failure the user can act on names its step as the fact `next`. The
/// causes an answer cannot tell apart share one step that names both: a deleted key and a
/// deleted service account give the same `invalid_grant`, whatever their descriptions say, and a
/// wrong clock without a `Date` cannot be told from a bad key.
#[test]
fn each_failure_the_user_can_act_on_names_its_step() {
    covers!("CON-015", "CON-053");
    let next = |failure: TokenFailure| {
        failure
            .to_error()
            .fact("next")
            .and_then(|value| value.as_text())
    };
    assert_eq!(
        next(TokenFailure::ClockWrong {
            device: now(),
            server: at(600),
        }),
        Some("set_clock")
    );
    assert_eq!(
        next(TokenFailure::ClockOrKey { device: now() }),
        Some("set_clock_or_replace_key")
    );
    assert_eq!(
        next(TokenFailure::CredentialRefused {
            error: GrantError::DisabledClient,
        }),
        Some("enable_or_replace_key")
    );
    // A deleted key (KC-263) and an account that does not exist (KC-265), read from their
    // recorded answers with a server time that agrees with the device: one outcome, one step.
    for description in [KEY_TEXT, "Not a valid email or Invalid email or User ID."] {
        let body = error_body("invalid_grant", description);
        let failure = grant(&body, Some(NOW_DATE));
        assert_eq!(
            failure,
            TokenFailure::CredentialRefused {
                error: GrantError::InvalidGrant,
            },
            "{description}"
        );
        assert_eq!(
            next(failure),
            Some("replace_key_or_account"),
            "{description}"
        );
    }
    for failure in [
        TokenFailure::Unavailable { status: 503 },
        TokenFailure::Unexpected { status: 400 },
    ] {
        assert_eq!(next(failure), None, "{failure:?}");
    }
}

/// ARC-050: the token endpoint's answers by status. A server failure (500 to 599) is a transient
/// failure of the service, category `Network` as the table has no other category that is retried
/// for it, with its own code and the status as a fact so that it is never read as the device
/// being offline; 429 is `Quota`; nothing in this range needs attention.
#[test]
fn a_failure_of_googles_service_is_told_by_its_status() {
    covers!("ARC-051", "CON-053");
    for status in [429_u16, 500, 501, 502, 503, 504, 599] {
        let failure =
            read_token_answer(status, b"<html>busy</html>", Some(NOW_DATE), now()).unwrap_err();
        assert_eq!(failure, TokenFailure::Unavailable { status }, "{status}");
        let error = failure.to_error();
        let (category, code) = if status == 429 {
            (Category::Quota, "auth.token.rate_limited")
        } else {
            (Category::Network, "auth.token.unavailable")
        };
        assert_eq!(error.category(), category, "{status}");
        assert_eq!(error.code().as_str(), code, "{status}");
        assert_eq!(
            error.fact("status"),
            Some(firecraft_model::FactValue::Unsigned(u64::from(status))),
            "{status}"
        );
        assert_eq!(error.fact("next"), None, "{status}");
        assert!(!failure.needs_attention(), "{status}");
    }
}

/// CON-050: a lifetime is never read as more than twelve hours, however large the answer says
/// it is, the largest number the reader accepts included.
#[test]
fn a_lifetime_above_twelve_hours_is_cut_to_twelve() {
    covers!("CON-050");
    for (expires_in, expected) in [
        ("43200", 43_200),
        ("43201", 43_200),
        ("86400", 43_200),
        ("18446744073709551615", 43_200),
        ("3599", 3599),
    ] {
        let body = format!(
            r#"{{"access_token": "t", "token_type": "Bearer", "expires_in": {expires_in}}}"#
        );
        let issued = read_token_answer(200, body.as_bytes(), None, now()).unwrap();
        assert_eq!(
            issued.lifetime,
            Duration::from_secs(expected),
            "{expires_in}"
        );
    }
}
