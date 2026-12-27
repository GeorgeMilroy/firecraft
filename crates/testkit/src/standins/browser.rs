//! The stand-in browser of a Google sign-in (QA-057): an `Opener` that plays the browser and the
//! user. Given the address FireCraft opened, it shows it to Google's page of the stand-in
//! ([`SignInDesk::authorize`]) and, on a thread of its own, sends Google's answer to the loopback
//! address the page names, as a browser follows a redirect. Before that it can send the hostile
//! requests of SEC-127 ([`Hostile`]), and after it the same request again.
//!
//! Nothing is opened: the browser is this value, and it reaches nothing but the loopback address
//! FireCraft's listener gave. What happened is kept as a [`Visit`] per address opened.

use std::io::{Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::{BoxFuture, Opener, Url};

use super::signin::{Authorization, PageRefusal, SignInDesk};

/// How long the browser waits for one answer of the listener.
const ANSWER_WAIT: Duration = Duration::from_secs(15);
/// How long the listener may take to close once the answer's page has been read. The sign-in
/// closes it right after it sent the page, but on a thread of its own: a connection made the
/// instant the page ends can still land in the system's queue of a listener that is about to go.
const CLOSE_WAIT: Duration = Duration::from_secs(5);
/// The connections a crowd holds: the listener's limit (SEC-127).
pub const CROWD: usize = 16;

/// A request a hostile page or program sends to the listener before Google's answer (SEC-127).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hostile {
    /// A code with a `state` of another sign-in.
    OtherState,
    /// A code without `state`.
    CodeWithoutState,
    /// The right `state` twice, with a code.
    StateTwice,
    /// A code and an error, with a `state` of another sign-in.
    CodeAndErrorOtherState,
    /// The right `state` and a code, with another `Host` header.
    WrongHost,
    /// The right `state` and a code, with `POST`.
    WrongMethod,
    /// The right `state` and a code, on another path.
    WrongPath,
    /// A request to `/` that names none of `state`, `code` and `error`.
    NamingNothing,
    /// A connection that sends nothing and stays open while Google's answer is sent.
    Silent,
    /// [`CROWD`] silent connections and one more: the one more must be closed at once, and the
    /// browser waits until the listener has closed the others before it goes on.
    Crowd,
}

/// What the user does on Google's page, and so what comes back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reply {
    /// Consents: `state` and `code`.
    Consent,
    /// Declines: `error=access_denied` (KC-367).
    Decline,
    /// Another error in the redirect (RFC 6749 section 4.1.2.1, KC-367).
    Error(&'static str),
    /// `state`, a code and an error together.
    CodeAndError,
    /// Nothing ever comes back, as for an error Google shows on its own page (KC-367).
    Nothing,
}

/// What one address FireCraft opened led to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Visit {
    /// What Google's page read from the address, when it accepted it.
    pub authorization: Option<Authorization>,
    /// Why Google's page refused the address, when it did; nothing was sent back then.
    pub refusal: Option<PageRefusal>,
    /// The status of the listener's answer to each hostile request, in order; `None` when the
    /// connection gave no answer.
    pub hostile_statuses: Vec<(Hostile, Option<u16>)>,
    /// Whether the connection beyond the crowd was closed without an answer.
    pub crowd_turned_away: Option<bool>,
    /// The status of the listener's answer to Google's answer.
    pub answer_status: Option<u16>,
    /// The page the listener answered it with.
    pub answer_page: Option<String>,
    /// Whether the same request sent again found the listener closed.
    pub closed_after: Option<bool>,
}

#[derive(Debug)]
struct Script {
    hostile: Vec<Hostile>,
    reply: Reply,
    again_after: bool,
    fails: bool,
}

#[derive(Debug, Default)]
struct Visits {
    finished: Vec<Visit>,
    started: usize,
}

/// The stand-in browser.
#[derive(Debug)]
pub struct StandInBrowser {
    desk: SignInDesk,
    script: Mutex<Script>,
    visits: Arc<(Mutex<Visits>, Condvar)>,
}

impl StandInBrowser {
    /// A browser whose user consents, with no hostile request.
    #[must_use]
    pub fn new(desk: SignInDesk) -> Self {
        Self {
            desk,
            script: Mutex::new(Script {
                hostile: Vec::new(),
                reply: Reply::Consent,
                again_after: false,
                fails: false,
            }),
            visits: Arc::new((Mutex::new(Visits::default()), Condvar::new())),
        }
    }

    fn script(&self) -> MutexGuard<'_, Script> {
        self.script.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Sends `hostile`, in order, before Google's answer.
    pub fn send_first(&self, hostile: &[Hostile]) {
        self.script().hostile = hostile.to_vec();
    }

    /// What the user does from now on.
    pub fn reply_with(&self, reply: Reply) {
        self.script().reply = reply;
    }

    /// Sends Google's answer a second time once the first was answered.
    pub fn send_again_after(&self) {
        self.script().again_after = true;
    }

    /// The system cannot open a browser from now on: opening fails, and nothing is sent.
    pub fn fail_to_open(&self) {
        self.script().fails = true;
    }

    /// How many of the addresses opened have been followed to their end: every request the script
    /// has for them was sent, and the listener's answer to each was read. It does not wait.
    #[must_use]
    pub fn finished(&self) -> usize {
        let visits = self.visits.0.lock();
        visits
            .unwrap_or_else(PoisonError::into_inner)
            .finished
            .len()
    }

    /// Waits until every address opened so far has been followed to its end, and gives what
    /// each led to, in order.
    #[must_use]
    pub fn visits(&self) -> Vec<Visit> {
        let (lock, finished) = &*self.visits;
        let mut visits = lock.lock().unwrap_or_else(PoisonError::into_inner);
        let deadline = Instant::now().checked_add(Duration::from_secs(60));
        while visits.finished.len() < visits.started {
            let left = deadline
                .map(|deadline| deadline.saturating_duration_since(Instant::now()))
                .unwrap_or_default();
            if left.is_zero() {
                break;
            }
            visits = finished
                .wait_timeout(visits, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        visits.finished.clone()
    }
}

impl Opener for StandInBrowser {
    fn open_url(&self, url: &Url) -> BoxFuture<'_, Result<(), Error>> {
        let script = self.script();
        if script.fails {
            return Box::pin(async {
                Err(Error::new(
                    Category::Unsupported,
                    error_code!("opener.not_opened"),
                ))
            });
        }
        let hostile = script.hostile.clone();
        let reply = script.reply;
        let again_after = script.again_after;
        drop(script);
        let page = self.desk.authorize(url);
        let code = page.as_ref().ok().map(|(_, code)| code.clone());
        let mut visit = Visit::default();
        match page {
            Ok((authorization, _)) => visit.authorization = Some(authorization),
            Err(refusal) => visit.refusal = Some(refusal),
        }
        let visits = Arc::clone(&self.visits);
        {
            let mut counts = visits.0.lock().unwrap_or_else(PoisonError::into_inner);
            counts.started = counts.started.saturating_add(1);
        }
        std::thread::spawn(move || {
            if let (Some(authorization), Some(code)) = (visit.authorization.clone(), code) {
                follow(
                    &mut visit,
                    &authorization,
                    &code,
                    &hostile,
                    reply,
                    again_after,
                );
            }
            let (lock, finished) = &*visits;
            lock.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .finished
                .push(visit);
            finished.notify_all();
        });
        Box::pin(async { Ok(()) })
    }
}

/// Sends what the script says to the redirect address of `authorization`.
fn follow(
    visit: &mut Visit,
    authorization: &Authorization,
    code: &str,
    hostile: &[Hostile],
    reply: Reply,
    again_after: bool,
) {
    let Some(port) = authorization
        .redirect_uri
        .strip_prefix("http://127.0.0.1:")
        .and_then(|port| port.parse::<u16>().ok())
    else {
        return;
    };
    let host = format!("127.0.0.1:{port}");
    let state = authorization.state.as_str();
    let mut held = Vec::new();
    for request in hostile {
        match request {
            Hostile::Silent => {
                if let Some(stream) = connect(port) {
                    held.push(stream);
                }
                visit.hostile_statuses.push((*request, None));
            }
            Hostile::Crowd => {
                visit.crowd_turned_away = Some(crowd(port));
                visit.hostile_statuses.push((*request, None));
            }
            other => {
                let text = hostile_request(*other, &host, state, code);
                let status = send(port, &text).map(|(status, _)| status);
                visit.hostile_statuses.push((*request, status));
            }
        }
    }
    let target = match reply {
        Reply::Consent => format!("/?state={state}&code={code}&scope=openid"),
        Reply::Decline => format!("/?error=access_denied&state={state}"),
        Reply::Error(error) => format!("/?state={state}&error={error}"),
        Reply::CodeAndError => format!("/?state={state}&code={code}&error=access_denied"),
        Reply::Nothing => return,
    };
    let text = get(&target, &host);
    if let Some((status, page)) = send(port, &text) {
        visit.answer_status = Some(status);
        visit.answer_page = Some(page);
    }
    drop(held);
    if again_after {
        visit.closed_after = Some(closes_within(port, CLOSE_WAIT));
    }
}

fn get(target: &str, host: &str) -> String {
    format!(
        "GET {target} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: standin-browser\r\nAccept: text/html\r\n\r\n"
    )
}

fn hostile_request(request: Hostile, host: &str, state: &str, code: &str) -> String {
    match request {
        Hostile::OtherState => get("/?state=another-sign-in&code=x", host),
        Hostile::CodeWithoutState => get(&format!("/?code={code}"), host),
        Hostile::StateTwice => get(&format!("/?state={state}&state={state}&code={code}"), host),
        Hostile::CodeAndErrorOtherState => get("/?state=another&code=x&error=access_denied", host),
        Hostile::WrongHost => get(&format!("/?state={state}&code={code}"), "attacker.invalid"),
        Hostile::WrongMethod => format!(
            "POST /?state={state}&code={code} HTTP/1.1\r\nHost: {host}\r\nContent-Length: 0\r\n\r\n"
        ),
        Hostile::WrongPath => get(&format!("/callback?state={state}&code={code}"), host),
        Hostile::NamingNothing => get("/?q=1", host),
        Hostile::Silent | Hostile::Crowd => String::new(),
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "the stand-in browser connects to the loopback listener it was told about, as a browser does"
)]
fn connect(port: u16) -> Option<TcpStream> {
    let stream = TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        Duration::from_secs(5),
    )
    .ok()?;
    stream.set_read_timeout(Some(ANSWER_WAIT)).ok()?;
    Some(stream)
}

/// Whether nothing accepts a connection at `port` any more, at once or within `limit`.
fn closes_within(port: u16, limit: Duration) -> bool {
    let start = Instant::now();
    loop {
        if connect(port).is_none() {
            return true;
        }
        if start.elapsed() >= limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Sends `text` and reads the answer to its end: its status and its body.
fn send(port: u16, text: &str) -> Option<(u16, String)> {
    let mut stream = connect(port)?;
    stream.write_all(text.as_bytes()).ok()?;
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer);
    let answer = String::from_utf8_lossy(&answer).into_owned();
    let status = answer.split(' ').nth(1)?.parse().ok()?;
    let body = answer
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_owned())
        .unwrap_or_default();
    Some((status, body))
}

/// Holds [`CROWD`] connections, checks that one more is closed at once, and waits until the
/// listener has closed the ones held. True when the one more was turned away.
fn crowd(port: u16) -> bool {
    let held: Vec<TcpStream> = (0..CROWD).filter_map(|_| connect(port)).collect();
    // Give the listener time to accept them all.
    std::thread::sleep(Duration::from_millis(300));
    let turned_away = connect(port).is_some_and(|mut extra| {
        let _ = extra.set_read_timeout(Some(Duration::from_secs(2)));
        let mut byte = [0_u8; 1];
        match extra.read(&mut byte) {
            Ok(0) => true,
            Ok(_) => false,
            Err(error) => matches!(
                error.kind(),
                std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted
            ),
        }
    });
    for mut stream in held {
        let mut rest = Vec::new();
        let _ = stream.read_to_end(&mut rest);
    }
    turned_away
}
