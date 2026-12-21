//! A service account connection whose credential Google refuses, through the CLI built with the
//! test kit (CON-015, CON-053): each refusal the engine can tell apart has its own code or fact
//! and the step to offer, read from the stand-in token endpoint's recorded answers (KC-262 to
//! KC-265) with and without the `Date` header that real answers carry (KC-270).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "test code; a failed assumption fails the test"
)]

mod end_to_end;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use end_to_end::{Google, Machine, ServiceKey, fact, routed_machine};
use firecraft_testkit::covers;
use firecraft_testkit::standins::oauth::{InvalidGrant, TokenAnswer};
use serde_json::{Value, json};

/// `at` as an HTTP date (RFC 9110 section 5.6.7), as Google's answers carry it in `Date`.
fn http_date(at: SystemTime) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let seconds = at.duration_since(UNIX_EPOCH).unwrap().as_secs();
    let days = seconds / 86_400;
    let rest = seconds % 86_400;
    // The civil date of a day count (Howard Hinnant's `civil_from_days`).
    let z = i64::try_from(days).unwrap() + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{}, {day:02} {} {year} {:02}:{:02}:{:02} GMT",
        DAYS[usize::try_from(days % 7).unwrap()],
        MONTHS[usize::try_from(month - 1).unwrap()],
        rest / 3600,
        rest % 3600 / 60,
        rest % 60,
    )
}

/// A machine with a service account connection that works; returns it and the connection's ID.
fn machine_with_key(name: &str, google: &Google, key: &ServiceKey) -> (Machine, String) {
    google.oauth.verify_with(key.public());
    let machine = routed_machine(name, google);
    let added = machine.ok(
        "connections.add_service_account",
        &json!({ "key": key.file(), "name": "Demo", "environment": "staging" }),
    );
    assert_eq!(added["connection"]["state"]["state"], "ready", "{added}");
    let id = added["connection"]["id"].as_str().unwrap().to_owned();
    (machine, id)
}

/// The connection's state once a test met Google's refusal.
fn state_after_test(machine: &Machine, id: &str) -> Value {
    let tested = machine.ok("connections.test", &json!({ "connection": id }));
    tested["connection"]["state"].clone()
}

/// CON-053, CON-015: Google answers a deleted key and an account that does not exist with the
/// same `invalid_grant`, told apart only by a description the engine never reads (ARC-051); so
/// both give one code and one step that names both causes. A disabled key has its own code and
/// step. Without a time on the answer the clock is a cause too, and the step names the clock and
/// the key. Each puts the connection in "needs attention", and its settings stay.
#[test]
fn a_refused_key_names_what_the_answer_can_tell_and_the_step_for_it() {
    covers!(E: "CON-053");
    let now = || http_date(SystemTime::now());
    for (answer, date, code, error, next) in [
        (
            TokenAnswer::InvalidGrant(InvalidGrant::Account),
            Some(now()),
            "auth.token.credential_refused",
            Some("invalid_grant"),
            "replace_key_or_account",
        ),
        (
            TokenAnswer::InvalidGrant(InvalidGrant::Signature),
            Some(now()),
            "auth.token.credential_refused",
            Some("invalid_grant"),
            "replace_key_or_account",
        ),
        (
            TokenAnswer::DisabledClient,
            Some(now()),
            "auth.token.credential_refused",
            Some("disabled_client"),
            "enable_or_replace_key",
        ),
        (
            TokenAnswer::InvalidGrant(InvalidGrant::Account),
            None,
            "auth.token.clock_or_key",
            None,
            "set_clock_or_replace_key",
        ),
    ] {
        let google = Google::start();
        let key = ServiceKey::new("deploy");
        let (machine, id) = machine_with_key("attention-refused-key", &google, &key);
        google.oauth.answer_tokens_with(answer.clone());
        if let Some(date) = &date {
            google.oauth.send_date(date);
        }
        let state = state_after_test(&machine, &id);
        assert_eq!(state["state"], "needs_attention", "{answer:?}: {state}");
        assert_eq!(state["code"], code, "{answer:?}: {state}");
        assert_eq!(state["next"], next, "{answer:?}: {state}");
        // The request that needs a token fails with the same error, its fact included.
        let failed = machine.fails("projects.list", &json!({ "connection": id }));
        assert_eq!(failed["code"], code, "{answer:?}: {failed}");
        assert_eq!(
            fact(&failed, "error").and_then(Value::as_str),
            error,
            "{answer:?}: {failed}"
        );
        assert_eq!(
            fact(&failed, "next").and_then(Value::as_str),
            Some(next),
            "{answer:?}: {failed}"
        );
        assert_eq!(machine.connections().len(), 1, "the connection stays");
    }
}

/// CON-015: a server whose time is far from the device's says that the clock is the cause, with
/// both times and the step of setting the clock right; it is not "needs attention".
#[test]
fn a_clock_far_from_googles_is_named_with_its_step() {
    covers!(E: "CON-053");
    let google = Google::start();
    let key = ServiceKey::new("deploy");
    let (machine, id) = machine_with_key("attention-clock", &google, &key);
    google
        .oauth
        .answer_tokens_with(TokenAnswer::InvalidGrant(InvalidGrant::Time));
    google.oauth.send_date(&http_date(
        SystemTime::now() + Duration::from_secs(3 * 3600),
    ));
    let failed = machine.fails("projects.list", &json!({ "connection": id }));
    assert_eq!(failed["code"], "auth.token.clock_wrong", "{failed}");
    assert_eq!(
        fact(&failed, "next").and_then(Value::as_str),
        Some("set_clock")
    );
    assert!(fact(&failed, "device_time_ms").is_some(), "{failed}");
    assert!(fact(&failed, "server_time_ms").is_some(), "{failed}");
    let state = state_after_test(&machine, &id);
    assert_ne!(state["state"], "needs_attention", "{state}");
}

#[test]
fn the_date_of_the_stand_in_is_written_as_google_writes_it() {
    covers!(E: "CON-015");
    assert_eq!(
        http_date(UNIX_EPOCH + Duration::from_secs(1_798_200_000)),
        "Fri, 25 Dec 2026 12:00:00 GMT"
    );
    assert_eq!(http_date(UNIX_EPOCH), "Thu, 01 Jan 1970 00:00:00 GMT");
    assert_eq!(
        http_date(UNIX_EPOCH + Duration::from_secs(951_782_400)),
        "Tue, 29 Feb 2000 00:00:00 GMT"
    );
}

/// The milliseconds since the epoch of an RFC 3339 time in UTC as the CLI prints it,
/// `YYYY-MM-DDTHH:MM:SS.mmmZ` (Howard Hinnant's `days_from_civil`).
fn millis_of(rfc3339: &str) -> i64 {
    let number =
        |range: std::ops::Range<usize>| rfc3339.get(range).unwrap().parse::<i64>().unwrap();
    let (year, month, day) = (number(0..4), number(5..7), number(8..10));
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let seconds = number(11..13) * 3600 + number(14..16) * 60 + number(17..19);
    (days * 86_400 + seconds) * 1000 + number(20..23)
}

/// CON-015: the CLI prints both times of a clock far from Google's, in the error of a request
/// that needs a token (as milliseconds since the epoch) and in each service's result of the
/// connection test (as RFC 3339); Google's is the time its answer's `Date` named.
#[test]
fn the_cli_prints_both_times_of_a_clock_far_from_googles() {
    covers!(E: "CON-015");
    let google = Google::start();
    let key = ServiceKey::new("deploy");
    let (machine, id) = machine_with_key("attention-clock-times", &google, &key);
    google
        .oauth
        .answer_tokens_with(TokenAnswer::InvalidGrant(InvalidGrant::Time));
    let ahead = SystemTime::now() + Duration::from_secs(3 * 3600);
    google.oauth.send_date(&http_date(ahead));
    let failed = machine.fails("projects.list", &json!({ "connection": id }));
    let device = fact(&failed, "device_time_ms").and_then(Value::as_i64);
    let server = fact(&failed, "server_time_ms").and_then(Value::as_i64);
    let (device, server) = (device.unwrap(), server.unwrap());
    let named = i64::try_from(ahead.duration_since(UNIX_EPOCH).unwrap().as_secs()).unwrap() * 1000;
    assert_eq!(server, named, "Google's time is its `Date`, to the second");
    assert!(
        (server - device - 3 * 3600 * 1000).abs() < 60_000,
        "{device} {server}"
    );
    let tested = machine.ok("connections.test", &json!({ "connection": id }));
    let services = tested["test"]["services"].as_array().unwrap();
    assert!(!services.is_empty(), "{tested}");
    for service in services {
        assert_eq!(service["code"], "auth.token.clock_wrong", "{service}");
        let device = millis_of(service["device_time"].as_str().unwrap());
        assert_eq!(
            millis_of(service["google_time"].as_str().unwrap()),
            named,
            "{service}"
        );
        assert!(
            (named - device - 3 * 3600 * 1000).abs() < 60_000,
            "{service}"
        );
    }
}

/// CON-015: without a `Date` on Google's answer the CLI prints the device's time in the
/// connection's state, which needs attention, and no time of Google's.
#[test]
fn the_cli_prints_the_devices_time_when_googles_answer_has_none() {
    covers!(E: "CON-015");
    let google = Google::start();
    let key = ServiceKey::new("deploy");
    let (machine, id) = machine_with_key("attention-clock-or-key", &google, &key);
    google
        .oauth
        .answer_tokens_with(TokenAnswer::InvalidGrant(InvalidGrant::Account));
    let before = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let state = state_after_test(&machine, &id);
    assert_eq!(state["code"], "auth.token.clock_or_key", "{state}");
    let device = millis_of(state["device_time"].as_str().unwrap());
    assert!((device - before).abs() < 60_000, "{state}");
    assert_eq!(state["google_time"], Value::Null, "{state}");
    let failed = machine.fails("projects.list", &json!({ "connection": id }));
    assert!(fact(&failed, "device_time_ms").is_some(), "{failed}");
    assert!(fact(&failed, "server_time_ms").is_none(), "{failed}");
}
