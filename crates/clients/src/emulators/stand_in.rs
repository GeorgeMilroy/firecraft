//! An `HttpClient` for the unit tests of this module: emulators on loopback, each answer chosen
//! by host, port and path, every request recorded after the egress check the adapters run.

use std::collections::HashMap;
use std::future::poll_fn;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::Poll;

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::fakes::ScriptedResponse;
use firecraft_ports::http::admit;
use firecraft_ports::{
    BodyStream, BoxFuture, EgressPolicy, Header, HttpClient, HttpRequest, HttpResponse,
};

use super::TimeLimit;

/// What a place answers.
#[derive(Clone, Debug)]
pub(crate) enum Reply {
    /// This answer.
    Answer(ScriptedResponse),
    /// A connection that is refused (`network.connect`, as the desktop adapter says).
    Refused,
    /// Nothing, ever.
    Silent,
}

/// One request as sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Sent {
    pub method: &'static str,
    /// `http` or `https`.
    pub scheme: String,
    /// `host:port path`, the host as the URL writes it.
    pub place: String,
    pub headers: Vec<String>,
}

/// Emulators on loopback, by `host:port path`. A place without a reply refuses the connection.
#[derive(Clone, Default)]
pub(crate) struct StandIn {
    replies: Arc<Mutex<HashMap<String, Reply>>>,
    sent: Arc<Mutex<Vec<Sent>>>,
    /// The policy it admits requests under, as the adapters do: the fixed one unless given.
    policy: EgressPolicy,
}

impl StandIn {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// A stand-in that admits requests under `policy`, which may hold hosts the user added.
    pub(crate) fn under(policy: EgressPolicy) -> Self {
        Self {
            policy,
            ..Self::default()
        }
    }

    /// `place` is `host:port path`, as `127.0.0.1:4400 /emulators`.
    pub(crate) fn reply(&self, place: &str, reply: Reply) -> &Self {
        self.replies
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(place.to_owned(), reply);
        self
    }

    pub(crate) fn answer(&self, place: &str, status: u16, body: &str) -> &Self {
        self.reply(
            place,
            Reply::Answer(ScriptedResponse::new(status).with_chunk(body.as_bytes().to_vec())),
        )
    }

    pub(crate) fn sent(&self) -> Vec<Sent> {
        self.sent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn places(&self) -> Vec<String> {
        let mut places: Vec<String> = self.sent().into_iter().map(|sent| sent.place).collect();
        places.sort();
        places
    }
}

struct Body(Vec<Vec<u8>>);

impl BodyStream for Body {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let chunk = if self.0.is_empty() {
            None
        } else {
            Some(self.0.remove(0))
        };
        Box::pin(async move { Ok(chunk) })
    }
}

impl HttpClient for StandIn {
    fn send(&self, request: HttpRequest) -> BoxFuture<'_, Result<HttpResponse, Error>> {
        if let Err(error) = admit(&self.policy, &request) {
            return Box::pin(async move { Err(error) });
        }
        let url = request.url();
        let place = format!(
            "{}:{} {}",
            url.host_str().unwrap_or_default(),
            url.port_or_known_default().unwrap_or_default(),
            url.path()
        );
        self.sent
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Sent {
                method: request.method().as_str(),
                scheme: url.scheme().to_owned(),
                place: place.clone(),
                headers: request
                    .headers()
                    .iter()
                    .map(|header| header.name().to_owned())
                    .collect(),
            });
        let reply = self
            .replies
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&place)
            .cloned()
            .unwrap_or(Reply::Refused);
        match reply {
            Reply::Answer(scripted) => Box::pin(async move {
                Ok(HttpResponse {
                    status: scripted.status,
                    headers: scripted.headers.iter().map(Header::duplicate).collect(),
                    body: Box::new(Body(scripted.chunks)),
                })
            }),
            Reply::Refused => Box::pin(async move {
                Err(Error::new(
                    Category::Network,
                    error_code!("network.connect"),
                ))
            }),
            Reply::Silent => Box::pin(std::future::pending()),
        }
    }
}

/// A time limit that is reached after the task has been woken `turns` times.
pub(crate) fn turns(turns: u32) -> impl TimeLimit {
    move || -> BoxFuture<'static, ()> {
        let mut left = turns;
        Box::pin(poll_fn(move |context| {
            if left == 0 {
                Poll::Ready(())
            } else {
                left = left.saturating_sub(1);
                context.waker().wake_by_ref();
                Poll::Pending
            }
        }))
    }
}
