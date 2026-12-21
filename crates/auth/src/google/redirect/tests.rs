use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

use super::{MAX_REQUEST_HEAD, Page, RedirectAnswer, RequestVerdict, head_end, judge_request};
use crate::google::request::{RedirectAddress, SignInState};

const PORT: u16 = 51_000;
const STATE: &str = "made-up-state-0123456789";

fn state() -> SignInState {
    SignInState::of(STATE.as_bytes())
}

fn request(method: &str, target: &str, host: &str) -> String {
    format!("{method} {target} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: test\r\n\r\n")
}

fn judge(text: &str) -> RequestVerdict {
    judge_request(text.as_bytes(), RedirectAddress::new(PORT), &state())
}

fn to_root(query: &str) -> RequestVerdict {
    judge(&request("GET", &format!("/?{query}"), "127.0.0.1:51000"))
}

#[test]
fn the_matching_request_with_a_code_ends_the_wait_with_the_code() {
    covers!("SEC-127", "CON-080");
    let verdict = to_root(&format!("state={STATE}&code=4%2Fmade-up&scope=email"));
    let RequestVerdict::Ends(RedirectAnswer::Code(code)) = &verdict else {
        panic!("{verdict:?}");
    };
    assert_eq!(code.expose(), b"4/made-up");
    assert_eq!(verdict.page(), Page::Success);
    assert!(!format!("{verdict:?}").contains("made-up"));
}

#[test]
fn a_refusal_and_googles_other_errors_end_the_wait_typed_and_cleaned() {
    covers!("SEC-127", "CON-080", "SEC-128");
    assert!(matches!(
        to_root(&format!(
            "error=access_denied&state={STATE}&error_description=x&error_uri=https%3A%2F%2Fa.invalid"
        )),
        RequestVerdict::Ends(RedirectAnswer::Refused)
    ));
    let verdict = to_root(&format!("state={STATE}&error=server%5Ferror%E2%80%AE%0A"));
    let RequestVerdict::Ends(RedirectAnswer::GoogleError(code)) = &verdict else {
        panic!("{verdict:?}");
    };
    assert_eq!(code.shown(), "server_error\u{25A1}\u{25A1}");
    assert_eq!(verdict.page(), Page::Failure);
}

#[test]
fn a_matching_request_must_name_exactly_one_of_code_and_error_once() {
    covers!("SEC-127");
    for query in [
        format!("state={STATE}"),
        format!("state={STATE}&code=a&error=access_denied"),
        format!("state={STATE}&code=a&code=b"),
        format!("state={STATE}&error=a&error=b"),
        format!("state={STATE}&code="),
    ] {
        let verdict = to_root(&query);
        assert!(
            matches!(verdict, RequestVerdict::Ends(RedirectAnswer::Unusable)),
            "{query}: {verdict:?}"
        );
        assert_eq!(verdict.page(), Page::Failure);
    }
}

#[test]
fn every_other_request_to_root_naming_the_parameters_is_counted_and_does_not_end_the_wait() {
    covers!("SEC-127");
    for query in [
        String::from("state=another&code=a"),
        String::from("code=a"),
        String::from("error=access_denied"),
        format!("state={STATE}&state={STATE}&code=a"),
        format!("state={STATE}x&code=a"),
        format!("state={}&code=a", STATE.trim_start_matches('m')),
        String::from("state=&code=a"),
    ] {
        let verdict = to_root(&query);
        assert!(
            matches!(verdict, RequestVerdict::Unexpected),
            "{query}: {verdict:?}"
        );
        assert_eq!(verdict.page(), Page::Failure);
    }
    // `state` is read after percent-decoding, so a spelled-out name is the same name.
    assert!(matches!(
        to_root(&format!("%73tate={STATE}&code=a")),
        RequestVerdict::Ends(RedirectAnswer::Code(_))
    ));
}

#[test]
fn another_method_path_or_host_and_a_request_naming_nothing_get_a_404() {
    covers!("SEC-127");
    let good = format!("/?state={STATE}&code=a");
    for text in [
        request("POST", &good, "127.0.0.1:51000"),
        request("HEAD", &good, "127.0.0.1:51000"),
        request(
            "GET",
            &format!("/callback?state={STATE}&code=a"),
            "127.0.0.1:51000",
        ),
        request(
            "GET",
            &format!("//?state={STATE}&code=a"),
            "127.0.0.1:51000",
        ),
        request(
            "GET",
            &format!("http://127.0.0.1:51000/?state={STATE}&code=a"),
            "127.0.0.1:51000",
        ),
        request("GET", &good, "localhost:51000"),
        request("GET", &good, "127.0.0.1:51001"),
        request("GET", &good, "127.0.0.1"),
        request("GET", &good, "[::1]:51000"),
        request("GET", "/", "127.0.0.1:51000"),
        request("GET", "/?scope=email&foo=bar", "127.0.0.1:51000"),
        format!("GET {good} HTTP/1.1\r\nUser-Agent: t\r\n\r\n"),
        format!("GET {good} HTTP/1.1\r\nHost: 127.0.0.1:51000\r\nHost: 127.0.0.1:51000\r\n\r\n"),
        format!("GET {good} HTTP/1.1\r\nHost : 127.0.0.1:51000\r\n\r\n"),
        format!("GET {good} HTTP/1.1\r\nHost: 127.0.0.1:51000\r\n folded\r\n\r\n"),
        format!("GET {good} HTTP/2\r\nHost: 127.0.0.1:51000\r\n\r\n"),
        format!("GET  {good} HTTP/1.1\r\nHost: 127.0.0.1:51000\r\n\r\n"),
        format!("GET {good} HTTP/1.1\nHost: 127.0.0.1:51000\r\n\r\n"),
        String::from("\r\n\r\n"),
    ] {
        let verdict = judge(&text);
        assert!(
            matches!(verdict, RequestVerdict::NotFound),
            "{text:?}: {verdict:?}"
        );
        assert_eq!(verdict.page(), Page::NotFound);
    }
    let long = format!(
        "GET {good} HTTP/1.1\r\nHost: 127.0.0.1:51000\r\nX: {}\r\n\r\n",
        "a".repeat(MAX_REQUEST_HEAD)
    );
    assert!(matches!(judge(&long), RequestVerdict::NotFound));
}

#[test]
fn the_pages_are_fixed_with_exactly_the_four_headers_and_no_script() {
    covers!("SEC-127");
    for (page, status) in [
        (Page::Success, "HTTP/1.1 200 OK"),
        (Page::Failure, "HTTP/1.1 400 Bad Request"),
        (Page::NotFound, "HTTP/1.1 404 Not Found"),
    ] {
        let text = String::from_utf8(page.response()).unwrap();
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        let mut lines = head.lines();
        assert_eq!(lines.next(), Some(status));
        assert_eq!(
            lines.collect::<Vec<_>>(),
            [
                "Content-Type: text/html; charset=utf-8",
                "Content-Security-Policy: default-src 'none'",
                "Cache-Control: no-store",
                "Referrer-Policy: no-referrer",
            ]
        );
        let lower = body.to_ascii_lowercase();
        for forbidden in [
            "<script",
            "<link",
            "<style",
            "<img",
            "<a ",
            "javascript:",
            "http",
        ] {
            assert!(!lower.contains(forbidden), "{forbidden} in {body}");
        }
        assert_eq!(page == Page::NotFound, body.is_empty());
    }
    assert!(
        String::from_utf8(Page::Success.response())
            .unwrap()
            .contains("FireCraft")
    );
}

#[test]
fn the_head_ends_at_the_first_empty_line() {
    covers!("SEC-127");
    assert_eq!(head_end(b"GET / HTTP/1.1\r\n\r\nbody"), Some(18));
    assert_eq!(head_end(b"GET / HTTP/1.1\r\n"), None);
}

proptest! {
    #![proptest_config(config(512))]

    /// Whatever arrives on the listener, the verdict is one of the three and only a request
    /// with this sign-in's `state`, to `/`, with the right `Host`, ends the wait.
    #[test]
    fn any_request_is_judged_and_only_the_right_one_ends_the_wait(
        method in prop::sample::select(vec!["GET", "POST", "get", ""]),
        path in prop::sample::select(vec!["/", "/x", "", "*"]),
        host in prop::sample::select(vec!["127.0.0.1:51000", "127.0.0.1:1", "localhost:51000"]),
        query in firecraft_testkit::property::hostile_text(80),
        with_state in any::<bool>(),
    ) {
        covers!(P: "SEC-127");
        let query = if with_state { format!("state={STATE}&{query}") } else { query };
        let text = request(method, &format!("{path}?{query}"), host);
        let verdict = judge(&text);
        if matches!(verdict, RequestVerdict::Ends(_)) {
            prop_assert_eq!(method, "GET");
            prop_assert_eq!(path, "/");
            prop_assert_eq!(host, "127.0.0.1:51000");
            prop_assert!(with_state);
        }
        let _ = verdict.page().response();
    }
}
