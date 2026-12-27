//! The stand-in browser of a test build (QA-057): the `Opener` a program built with the test-only
//! `testkit` feature uses in place of the system browser, so that an end-to-end test can sign a
//! Google account in through the program as a process, and nothing is opened. This module exists
//! only in such a build, which no release build is (ARC-091, proven by `cargo xtask layers`).
//!
//! It does what a browser and its user would. Given the address a sign-in asks it to open, it:
//!
//! 1. checks that it is Google's authorization page with only the parameters CON-080 lists, each
//!    once and the required ones present ([`check_address`]); another address is not opened;
//! 2. on a thread of its own, shows the address to the test kit's stand-in of Google's page,
//!    which the stand-in of the token endpoint's host serves (`oauth2.googleapis.com` in the
//!    test routing of [`ROUTING_VARIABLE`]). The page is asked with the address's parameters as
//!    the body of a `POST` to the page's path, because the stand-ins keep no query value;
//! 3. answers as the test's script says ([`SIGN_IN_VARIABLE`], [`Script`]): consent follows the
//!    page's redirect to the loopback listener the address names; a refusal or an error sends
//!    Google's error redirect there instead; "nothing" sends nothing, as for an error Google shows
//!    on its own page (KC-367). Before it, the script may send a request with another `state`
//!    (SEC-127).
//!
//! It reaches only loopback: the page's address comes from a routing table, which admits loopback
//! addresses only, and the listener's from the address the sign-in made, which must be
//! `http://127.0.0.1:<port>`.

use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::routing::{ROUTING_VARIABLE, TestRouting};
use firecraft_ports::{BoxFuture, Opener, Url};

/// The variable from which a test build's stand-in browser reads its [`Script`]. Only a build
/// with the `testkit` feature reads it.
pub const SIGN_IN_VARIABLE: &str = "FIRECRAFT_TEST_SIGN_IN";

/// Google's authorization page (KC-004), as the sign-in builds its address.
pub const AUTHORIZATION_ENDPOINT: &str = "https://accounts.google.com/o/oauth2/v2/auth";

/// The host whose stand-in serves Google's page in the test kit.
pub const PAGE_HOST: &str = "oauth2.googleapis.com";

/// The parameters every address must carry (KC-360, CON-080).
const REQUIRED: [&str; 7] = [
    "client_id",
    "redirect_uri",
    "response_type",
    "scope",
    "code_challenge",
    "code_challenge_method",
    "state",
];

/// The parameter an address may carry besides (CON-080): signing an account in again, or one
/// more scope.
const OPTIONAL: [&str; 1] = ["login_hint"];

/// How long the browser waits for an answer.
const ANSWER_WAIT: Duration = Duration::from_secs(15);

/// The largest answer read.
const MAX_ANSWER: u64 = 1024 * 1024;

/// What the user does on Google's page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UserAnswer {
    /// Consents: the page's redirect, with `state` and a code, is followed.
    Consent,
    /// Refuses: `error=access_denied` (KC-367).
    Decline,
    /// Google answers with this error code in the redirect (KC-367).
    Error(String),
    /// Nothing comes back.
    Nothing,
}

/// What the stand-in browser does, read from [`SIGN_IN_VARIABLE`]: words separated by `,`.
///
/// - `consent` (also when the variable is not set), `decline`, `error=<code>` (a code of
///   letters, digits, `_`, `-` and `.`, up to 64 bytes) or `nothing`: the answer; one of them;
/// - `other-state`: before the answer, a request with a code and another `state`;
/// - `unopenable`: the system cannot open a browser; nothing else may be given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Script {
    /// The system cannot open a browser.
    pub unopenable: bool,
    /// A request with another `state` goes first.
    pub other_state_first: bool,
    /// The user's answer.
    pub answer: UserAnswer,
}

impl Default for Script {
    fn default() -> Self {
        Self {
            unopenable: false,
            other_state_first: false,
            answer: UserAnswer::Consent,
        }
    }
}

fn script_invalid() -> Error {
    Error::new(
        Category::InvalidInput,
        error_code!("testkit.sign_in_script_invalid"),
    )
}

impl Script {
    /// Reads a script.
    ///
    /// # Errors
    ///
    /// `InvalidInput` with code `testkit.sign_in_script_invalid` for a word it does not know, for
    /// no answer or two, and for `unopenable` with anything else.
    pub fn parse(text: &str) -> Result<Self, Error> {
        let mut script = Self::default();
        let mut answers = 0_u8;
        let mut words = 0_u8;
        for word in text.split(',').map(str::trim) {
            words = words.saturating_add(1);
            match word {
                "unopenable" => script.unopenable = true,
                "other-state" => script.other_state_first = true,
                "consent" => script.answer = UserAnswer::Consent,
                "decline" => script.answer = UserAnswer::Decline,
                "nothing" => script.answer = UserAnswer::Nothing,
                other => {
                    let code = other.strip_prefix("error=").ok_or_else(script_invalid)?;
                    let fits = !code.is_empty()
                        && code.len() <= 64
                        && code
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || b"_-.".contains(&byte));
                    if !fits {
                        return Err(script_invalid());
                    }
                    script.answer = UserAnswer::Error(code.to_owned());
                }
            }
            if !matches!(word, "unopenable" | "other-state") {
                answers = answers.saturating_add(1);
            }
        }
        let valid = if script.unopenable {
            words == 1
        } else {
            answers == 1
        };
        if valid {
            Ok(script)
        } else {
            Err(script_invalid())
        }
    }
}

/// What the stand-in browser read from an address it was asked to open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Visit {
    /// The loopback port of the redirect address.
    pub port: u16,
    /// `state`.
    pub state: String,
    /// The parameters, as the address carries them, for the page.
    pub query: String,
}

fn not_google() -> Error {
    Error::new(
        Category::InvalidInput,
        error_code!("testkit.sign_in_address_refused"),
    )
}

/// Checks that `url` is Google's authorization page with only the parameters CON-080 lists, each
/// once, the required ones present, and a redirect address `http://127.0.0.1:<port>`.
///
/// # Errors
///
/// `InvalidInput` with code `testkit.sign_in_address_refused` otherwise: the test then sees a
/// browser that could not be opened, and no request is made.
pub fn check_address(url: &Url) -> Result<Visit, Error> {
    let page = url.as_str().split('?').next().unwrap_or_default();
    if page != AUTHORIZATION_ENDPOINT || url.fragment().is_some() {
        return Err(not_google());
    }
    let pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect();
    for (index, (name, value)) in pairs.iter().enumerate() {
        let listed = REQUIRED.contains(&name.as_str()) || OPTIONAL.contains(&name.as_str());
        let repeated = pairs
            .get(..index)
            .is_some_and(|before| before.iter().any(|(known, _)| known == name));
        if !listed || repeated || value.is_empty() {
            return Err(not_google());
        }
    }
    let value = |name: &str| {
        pairs
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, value)| value.clone())
    };
    if REQUIRED.iter().any(|name| value(name).is_none()) {
        return Err(not_google());
    }
    let port = value("redirect_uri")
        .as_deref()
        .and_then(|redirect| redirect.strip_prefix("http://127.0.0.1:"))
        .and_then(|port| port.parse::<u16>().ok())
        .filter(|port| *port != 0)
        .ok_or_else(not_google)?;
    Ok(Visit {
        port,
        state: value("state").unwrap_or_default(),
        query: url.query().unwrap_or_default().to_owned(),
    })
}

/// The stand-in browser (see the module documentation).
#[derive(Clone, Debug)]
pub struct TestBrowser {
    page: Option<SocketAddr>,
    script: Result<Script, Error>,
}

impl TestBrowser {
    /// A browser that asks the page at `page`, when there is one, and follows `script`.
    #[must_use]
    pub const fn new(page: Option<SocketAddr>, script: Script) -> Self {
        Self {
            page,
            script: Ok(script),
        }
    }

    /// The browser of this process: the page from the route of [`PAGE_HOST`] in
    /// [`ROUTING_VARIABLE`], the script from [`SIGN_IN_VARIABLE`]. A variable that cannot be
    /// read makes every opening fail, so that a test never goes on with a browser it did not
    /// mean.
    #[must_use]
    pub fn from_environment() -> Self {
        let page = std::env::var(ROUTING_VARIABLE)
            .ok()
            .and_then(|text| TestRouting::from_json(&text).ok())
            .and_then(|routing| routing.routes.address_for(PAGE_HOST));
        let script = match std::env::var_os(SIGN_IN_VARIABLE) {
            None => Ok(Script::default()),
            Some(value) => value
                .to_str()
                .ok_or_else(script_invalid)
                .and_then(Script::parse),
        };
        Self { page, script }
    }
}

fn not_opened() -> Error {
    Error::new(Category::Unsupported, error_code!("opener.not_opened"))
}

impl Opener for TestBrowser {
    fn open_url(&self, url: &Url) -> BoxFuture<'_, Result<(), Error>> {
        let opened = self.script.clone().and_then(|script| {
            if script.unopenable {
                return Err(not_opened());
            }
            let page = self.page.ok_or_else(not_opened)?;
            let visit = check_address(url)?;
            // Counted before this returns, so that no wait that begins after it can miss it.
            let under_way = UnderWay::begin();
            std::thread::Builder::new()
                .name(String::from("test-browser"))
                .spawn(move || {
                    browse(page, &visit, &script);
                    drop(under_way);
                })
                .map(|_| ())
                .map_err(|_| not_opened())
        });
        Box::pin(async move { opened })
    }
}

/// The addresses this process's browsers are still following.
static UNDER_WAY: AtomicUsize = AtomicUsize::new(0);

/// Whether a browser of this process is still following an address: it has not sent all that its
/// script says, or has not read the answer to it. A clock that cuts waits short lets none end
/// before that ([`crate::test_clock`]).
pub(crate) fn is_browsing() -> bool {
    UNDER_WAY.load(Ordering::SeqCst) > 0
}

/// Counts an address as being followed for as long as it lives.
struct UnderWay;

impl UnderWay {
    fn begin() -> Self {
        UNDER_WAY.fetch_add(1, Ordering::SeqCst);
        Self
    }
}

impl Drop for UnderWay {
    fn drop(&mut self) {
        UNDER_WAY.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Shows the address to the page and answers as `script` says.
fn browse(page: SocketAddr, visit: &Visit, script: &Script) {
    let head = format!(
        "POST /o/oauth2/v2/auth HTTP/1.1\r\nHost: accounts.google.com\r\nContent-Type: \
         application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        visit.query.len()
    );
    let answer = exchange(page, &format!("{head}{}", visit.query));
    let Some((status, location)) = answer else {
        return;
    };
    // Google's own error page (KC-367): nothing comes back to the listener.
    if status != 302 {
        return;
    }
    let listener = SocketAddr::from((Ipv4Addr::LOCALHOST, visit.port));
    if script.other_state_first {
        let _ = exchange(listener, &get("/?state=another-sign-in&code=x", visit.port));
    }
    let target = match &script.answer {
        UserAnswer::Consent => location.and_then(|location| path_on(&location, visit.port)),
        UserAnswer::Decline => redirect_target(visit, &[("error", "access_denied")]),
        UserAnswer::Error(code) => redirect_target(visit, &[("error", code)]),
        UserAnswer::Nothing => None,
    };
    if let Some(target) = target {
        let _ = exchange(listener, &get(&target, visit.port));
    }
}

/// The path and query of `location` when it is the listener's own address.
fn path_on(location: &str, port: u16) -> Option<String> {
    let url = Url::parse(location).ok()?;
    let ours =
        url.scheme() == "http" && url.host_str() == Some("127.0.0.1") && url.port() == Some(port);
    ours.then(|| {
        let mut target = url.path().to_owned();
        if let Some(query) = url.query() {
            target.push('?');
            target.push_str(query);
        }
        target
    })
}

/// Google's error redirect to the listener: `state` and `extra`, encoded.
fn redirect_target(visit: &Visit, extra: &[(&str, &str)]) -> Option<String> {
    let mut url = Url::parse(&format!("http://127.0.0.1:{}/", visit.port)).ok()?;
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("state", &visit.state);
        for (name, value) in extra {
            pairs.append_pair(name, value);
        }
    }
    path_on(url.as_str(), visit.port)
}

fn get(target: &str, port: u16) -> String {
    format!(
        "GET {target} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUser-Agent: test-browser\r\n\
         Accept: text/html\r\nConnection: close\r\n\r\n"
    )
}

/// Sends `request` to `address` and reads the answer to its end: its status and its
/// `Location` header.
#[expect(
    clippy::disallowed_methods,
    reason = "the test build's stand-in browser connects, as a browser does, only to loopback \
              addresses: the stand-in page of the test routing and the sign-in's own listener"
)]
fn exchange(address: SocketAddr, request: &str) -> Option<(u16, Option<String>)> {
    if !address.ip().is_loopback() {
        return None;
    }
    let mut stream = TcpStream::connect_timeout(&address, ANSWER_WAIT).ok()?;
    stream.set_read_timeout(Some(ANSWER_WAIT)).ok()?;
    stream.set_write_timeout(Some(ANSWER_WAIT)).ok()?;
    stream.write_all(request.as_bytes()).ok()?;
    let mut answer = Vec::new();
    let _ = stream.take(MAX_ANSWER).read_to_end(&mut answer);
    let text = String::from_utf8_lossy(&answer);
    let head = text.split("\r\n\r\n").next().unwrap_or_default();
    let mut lines = head.split("\r\n");
    let status = lines.next()?.split(' ').nth(1)?.parse().ok()?;
    let location = lines.find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case("location")
            .then(|| value.trim().to_owned())
    });
    Some((status, location))
}

#[cfg(test)]
mod tests;
