//! The system browser and the loopback listener the engine signs in through, played by a fake.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::{BoxFuture, LocalListener, LoopbackListener, LoopbackStream, Opener, Url};

/// What the browser does once the engine opens Google's page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Browsing {
    /// The redirect with a code.
    Answers,
    /// The redirect saying that the user refused.
    Refuses,
    /// The redirect with an error of Google's.
    GoogleError,
    /// A redirect with neither a code nor an error.
    Unusable,
    /// Nothing at all: the user never finishes.
    Silent,
    /// The browser cannot be opened.
    NotOpened,
}

struct Connection(Vec<u8>);

impl LoopbackStream for Connection {
    fn read(&mut self, max: usize) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let rest = self.0.split_off(max.min(self.0.len()));
        let chunk = std::mem::replace(&mut self.0, rest);
        Box::pin(async move { Ok((!chunk.is_empty()).then_some(chunk)) })
    }

    fn write(&mut self, _bytes: Vec<u8>) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }
}

#[derive(Default)]
struct BrowserState {
    pending: VecDeque<Vec<u8>>,
    bound: u32,
    dropped: u32,
    opened: Vec<Url>,
}

/// The system browser and the loopback listener the engine signs in through.
#[derive(Clone)]
pub struct Browser {
    state: Arc<Mutex<BrowserState>>,
    browsing: Arc<Mutex<Browsing>>,
}

struct Bound(Browser);

impl LoopbackListener for Bound {
    fn port(&self) -> u16 {
        52_000
    }

    fn accept(&mut self) -> BoxFuture<'_, Result<Box<dyn LoopbackStream>, Error>> {
        let next = self.0.state.lock().unwrap().pending.pop_front();
        match next {
            Some(bytes) => Box::pin(async move { Ok(Box::new(Connection(bytes)) as Box<_>) }),
            None => Box::pin(std::future::pending()),
        }
    }
}

impl Drop for Bound {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().dropped += 1;
    }
}

impl LocalListener for Browser {
    fn bind(&self) -> BoxFuture<'_, Result<Box<dyn LoopbackListener>, Error>> {
        self.state.lock().unwrap().bound += 1;
        let bound = Bound(self.clone());
        Box::pin(async move { Ok(Box::new(bound) as Box<dyn LoopbackListener>) })
    }
}

fn get(query: &str) -> Vec<u8> {
    format!("GET /?{query} HTTP/1.1\r\nHost: 127.0.0.1:52000\r\nAccept: */*\r\n\r\n").into_bytes()
}

impl Opener for Browser {
    fn open_url(&self, url: &Url) -> BoxFuture<'_, Result<(), Error>> {
        let browsing = *self.browsing.lock().unwrap();
        if browsing == Browsing::NotOpened {
            return Box::pin(async {
                Err(Error::new(
                    Category::Unsupported,
                    error_code!("browser.not_opened"),
                ))
            });
        }
        let state = url
            .query_pairs()
            .find(|(name, _)| name == "state")
            .map(|(_, value)| value.into_owned())
            .unwrap();
        let mut browser = self.state.lock().unwrap();
        browser.opened.push(url.clone());
        let answer = match browsing {
            Browsing::Answers => Some(format!("state={state}&code=4%2Fsynthetic&scope=x")),
            Browsing::Refuses => Some(format!("state={state}&error=access_denied")),
            Browsing::GoogleError => Some(format!("state={state}&error=invalid_scope")),
            Browsing::Unusable => Some(format!("state={state}")),
            Browsing::Silent | Browsing::NotOpened => None,
        };
        if let Some(answer) = answer {
            browser.pending.push_back(get(&answer));
        }
        Box::pin(async { Ok(()) })
    }
}

impl Browser {
    pub fn new() -> Self {
        Self {
            state: Arc::default(),
            browsing: Arc::new(Mutex::new(Browsing::Answers)),
        }
    }

    /// From now on, the browser does `browsing`.
    pub fn browse(&self, browsing: Browsing) {
        *self.browsing.lock().unwrap() = browsing;
    }

    /// How many listeners are open.
    pub fn listeners_open(&self) -> u32 {
        let state = self.state.lock().unwrap();
        state.bound - state.dropped
    }

    /// The pages the engine opened, in order.
    pub fn opened(&self) -> Vec<Url> {
        self.state.lock().unwrap().opened.clone()
    }

    /// The scopes that the last page asked for.
    pub fn scopes(&self) -> Vec<String> {
        let opened = self.opened();
        let mut parts = opened.last().unwrap().query_pairs();
        let (_, scopes) = parts.find(|(name, _)| name == "scope").unwrap();
        scopes.split(' ').map(str::to_owned).collect()
    }
}
