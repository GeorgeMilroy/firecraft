use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::time::Duration;

use firecraft_ports::{Clock as _, Opener, Url};
use firecraft_testkit::covers;
use firecraft_testkit::standins::oauth::{HOST, OAuth};
use firecraft_testkit::standins::signin::{CLIENT_ID, PageRefusal};

use super::{Script, TestBrowser, UserAnswer, check_address};
use crate::test_clock::HurriedClock;

/// A challenge of the 43 characters S256 gives.
const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

fn address(port: u16, extra: &str) -> Url {
    Url::parse(&format!(
        "https://accounts.google.com/o/oauth2/v2/auth?client_id={CLIENT_ID}&redirect_uri=\
         http%3A%2F%2F127.0.0.1%3A{port}&response_type=code&scope=openid%20email&code_challenge=\
         {CHALLENGE}&code_challenge_method=S256&state=st4te{extra}"
    ))
    .unwrap()
}

fn block_on<T>(future: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(future)
}

/// The first request that reaches `listener`, as text, answered with a page.
fn first_request(listener: &TcpListener) -> String {
    let (mut stream, _) = listener.accept().unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        assert_eq!(stream.read(&mut byte).unwrap(), 1);
        head.push(byte[0]);
    }
    stream
        .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
        .unwrap();
    String::from_utf8(head).unwrap()
}

#[test]
fn a_script_is_read_from_its_words_and_nothing_else() {
    covers!("QA-057");
    assert_eq!(Script::parse("consent").unwrap(), Script::default());
    let script = Script::parse("other-state, error=temporarily_unavailable").unwrap();
    assert!(script.other_state_first);
    assert_eq!(
        script.answer,
        UserAnswer::Error(String::from("temporarily_unavailable"))
    );
    assert_eq!(
        Script::parse("nothing").unwrap().answer,
        UserAnswer::Nothing
    );
    assert_eq!(
        Script::parse("decline").unwrap().answer,
        UserAnswer::Decline
    );
    assert!(Script::parse("unopenable").unwrap().unopenable);
    for refused in [
        "",
        "other-state",
        "consent,decline",
        "unopenable,consent",
        "error=",
        "error=a b",
        "error=%41",
        "maybe",
    ] {
        assert!(Script::parse(refused).is_err(), "{refused:?}");
    }
}

#[test]
fn only_googles_page_with_the_listed_parameters_is_opened() {
    covers!("QA-057", "CON-080");
    let visit = check_address(&address(4321, "")).unwrap();
    assert_eq!(visit.port, 4321);
    assert_eq!(visit.state, "st4te");
    assert!(check_address(&address(4321, "&login_hint=1234")).is_ok());
    for refused in [
        // A parameter Google does not list for installed apps, one named twice, an empty one.
        address(4321, "&prompt=consent"),
        address(4321, "&state=again"),
        address(4321, "&login_hint="),
        // Another page, or Google's page over HTTP.
        Url::parse("https://example.com/o/oauth2/v2/auth?state=x").unwrap(),
        Url::parse(&address(4321, "").as_str().replace("https://", "http://")).unwrap(),
        // A redirect address that is not this machine's loopback address.
        Url::parse(&address(4321, "").as_str().replace("127.0.0.1", "192.0.2.1")).unwrap(),
    ] {
        assert!(check_address(&refused).is_err(), "{refused}");
    }
    let missing = address(4321, "")
        .as_str()
        .replace("&code_challenge_method=S256", "");
    assert!(check_address(&Url::parse(&missing).unwrap()).is_err());
}

/// The browser shows the address to the stand-in page over HTTP and follows its redirect to the
/// listener the address names, with `state` and the code the page issued.
#[test]
fn consent_follows_the_pages_redirect_to_the_listener() {
    covers!("QA-057", "CON-080");
    let oauth = OAuth::start().unwrap();
    let page = oauth.routing().unwrap().address_for(HOST);
    let listener = firecraft_testkit::loopback_listener().unwrap();
    let port = listener.local_addr().unwrap().port();
    let browser = TestBrowser::new(page, Script::parse("other-state,consent").unwrap());
    block_on(browser.open_url(&address(port, ""))).unwrap();
    let hostile = first_request(&listener);
    assert!(
        hostile.starts_with("GET /?state=another-sign-in&code=x "),
        "{hostile}"
    );
    let answer = first_request(&listener);
    assert!(
        answer.starts_with("GET /?state=st4te&code=standin-code-"),
        "{answer}"
    );
    assert!(answer.contains("scope=openid+email"), "{answer}");
    let pages = oauth.sign_in().pages();
    let shown = pages[0].as_ref().unwrap();
    assert_eq!(shown.scopes, ["openid", "email"]);
    assert_eq!(shown.redirect_uri, format!("http://127.0.0.1:{port}"));
}

/// The five minutes of a sign-in do not pass on the hurried clock while the browser still waits
/// for the page, however long that takes, and pass at once when it is done.
#[test]
fn no_wait_is_cut_short_while_the_browser_follows_an_address() {
    covers!("QA-057");
    let page = firecraft_testkit::loopback_listener().unwrap();
    let browser = TestBrowser::new(
        Some(page.local_addr().unwrap()),
        Script::parse("nothing").unwrap(),
    );
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap()
        .block_on(async {
            let clock = HurriedClock::new(Duration::from_millis(10));
            browser.open_url(&address(4321, "")).await.unwrap();
            let mut five_minutes = clock.sleep(Duration::from_secs(300));
            let early = tokio::time::timeout(Duration::from_millis(400), &mut five_minutes).await;
            assert!(
                early.is_err(),
                "the wait ended before the page had answered"
            );
            assert!(first_request(&page).starts_with("POST /o/oauth2/v2/auth "));
            tokio::time::timeout(Duration::from_secs(30), five_minutes)
                .await
                .unwrap();
        });
}

/// A refusal sends Google's error redirect, without a code.
#[test]
fn a_refusal_sends_access_denied() {
    covers!("QA-057");
    let oauth = OAuth::start().unwrap();
    let page = oauth.routing().unwrap().address_for(HOST);
    let listener = firecraft_testkit::loopback_listener().unwrap();
    let port = listener.local_addr().unwrap().port();
    let browser = TestBrowser::new(page, Script::parse("decline").unwrap());
    block_on(browser.open_url(&address(port, ""))).unwrap();
    let answer = first_request(&listener);
    assert!(
        answer.starts_with("GET /?state=st4te&error=access_denied "),
        "{answer}"
    );
}

/// A client the page does not know gets Google's own error page, and nothing reaches the
/// listener; a browser that cannot be opened, or a page that is not Google's, opens nothing.
#[test]
fn what_the_page_refuses_and_what_is_never_opened() {
    covers!("QA-057", "CON-080");
    let oauth = OAuth::start().unwrap();
    let page = oauth.routing().unwrap().address_for(HOST);
    let listener = firecraft_testkit::loopback_listener().unwrap();
    let port = listener.local_addr().unwrap().port();
    let unknown = Url::parse(
        &address(port, "")
            .as_str()
            .replace(CLIENT_ID, "999-other.apps.googleusercontent.com"),
    )
    .unwrap();
    let browser = TestBrowser::new(page, Script::default());
    block_on(browser.open_url(&unknown)).unwrap();
    let started = std::time::Instant::now();
    while oauth.sign_in().pages().is_empty() && started.elapsed() < Duration::from_secs(15) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(oauth.sign_in().pages(), [Err(PageRefusal::UnknownClient)]);
    listener.set_nonblocking(true).unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(listener.accept().is_err(), "nothing reached the listener");

    let unopenable = TestBrowser::new(page, Script::parse("unopenable").unwrap());
    let error = block_on(unopenable.open_url(&address(port, ""))).unwrap_err();
    assert_eq!(error.code().as_str(), "opener.not_opened");
    let no_page = TestBrowser::new(None, Script::default());
    assert!(block_on(no_page.open_url(&address(port, ""))).is_err());
    let elsewhere = Url::parse("https://example.com/").unwrap();
    assert!(block_on(browser.open_url(&elsewhere)).is_err());
}
