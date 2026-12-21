//! How many requests of one connection are in flight at once (ARC-044): a gate per connection,
//! set from the connection's `request_concurrency`.
//!
//! - **At most the limit.** A request takes a place before it is sent and gives it back when its
//!   response body has been read to the end or dropped, or when it failed: a body still being
//!   read still holds a connection to the service.
//! - **In order.** Requests that wait are let through in the order they began to wait; none
//!   overtakes another, so a long run of requests cannot starve the one that asked first.
//! - **A cancelled waiter gives its place up.** A command is cancelled by dropping its future
//!   (ARC-037): a request dropped while it waits leaves the queue at once, and the one behind it
//!   moves up. A place taken and not yet used is given back the same way.
//! - **A deadline is the caller's.** A request that must start by an instant (ARC-052: the first
//!   attempt of a change, or a retry) is raced against it by the retry runner
//!   (`firecraft_clients::retry`), which drops it when the instant comes first: it then leaves
//!   the queue as a cancelled waiter does, and nothing of it is sent. The gate itself knows no
//!   clock.
//! - **A change applies to requests not yet started.** [`Gate::set_limit`] changes the limit for
//!   the requests that wait and those to come; requests already sent keep their places, and when
//!   the limit was lowered, no new one starts until fewer than the new limit are in flight.
//!
//! It uses only a mutex and the wakers of the futures that wait, so it runs the same on desktop
//! and in the browser under the ports' `MaybeSend` rules, with no runtime of its own.

use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

use firecraft_model::Error;
use firecraft_ports::{BodyStream, BoxFuture, HttpResponse};
use firecraft_store::records::{DEFAULT_REQUEST_CONCURRENCY, RecordId};

#[derive(Debug)]
struct State {
    /// The most requests in flight at once; at least 1.
    limit: usize,
    /// How many places are taken.
    in_flight: usize,
    /// The requests that wait, by ticket, in the order they began to wait.
    queue: VecDeque<u64>,
    /// The waker of each request that waits, by ticket.
    wakers: BTreeMap<u64, Waker>,
    /// The next ticket.
    next: u64,
}

impl State {
    /// Wakes the first request that waits, when a place is free for it.
    fn wake_first(&mut self) {
        if self.in_flight < self.limit
            && let Some(first) = self.queue.front()
            && let Some(waker) = self.wakers.remove(first)
        {
            waker.wake();
        }
    }
}

/// The gate of one connection's requests. Clones share it.
#[derive(Clone, Debug)]
pub(crate) struct Gate {
    state: Arc<Mutex<State>>,
}

impl Gate {
    /// A gate that lets `limit` requests through at once; 0 is read as 1, so that a request is
    /// never held back for ever.
    pub(crate) fn new(limit: u8) -> Self {
        Self {
            state: Arc::new(Mutex::new(State {
                limit: usize::from(limit.max(1)),
                in_flight: 0,
                queue: VecDeque::new(),
                wakers: BTreeMap::new(),
                next: 0,
            })),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the limit for the requests that have not started yet.
    pub(crate) fn set_limit(&self, limit: u8) {
        let mut state = self.lock();
        state.limit = usize::from(limit.max(1));
        state.wake_first();
    }

    /// The limit now.
    #[cfg(test)]
    pub(crate) fn limit(&self) -> usize {
        self.lock().limit
    }

    /// How many places are taken now.
    #[cfg(test)]
    pub(crate) fn in_flight(&self) -> usize {
        self.lock().in_flight
    }

    /// How many requests wait now.
    #[cfg(test)]
    pub(crate) fn waiting(&self) -> usize {
        self.lock().queue.len()
    }

    /// Waits for a place, in order.
    pub(crate) fn enter(&self) -> Enter {
        let mut state = self.lock();
        let ticket = state.next;
        state.next = state.next.wrapping_add(1);
        state.queue.push_back(ticket);
        drop(state);
        Enter {
            gate: self.clone(),
            ticket: Some(ticket),
        }
    }

    /// Sends with `send` once a place is free, and keeps the place until the response's body has
    /// been read or dropped; gives it back at once when `send` fails or is dropped.
    ///
    /// # Errors
    ///
    /// What `send` gives.
    pub(crate) async fn send<F>(&self, send: F) -> Result<HttpResponse, Error>
    where
        F: Future<Output = Result<HttpResponse, Error>>,
    {
        let place = self.enter().await;
        let response = send.await?;
        Ok(place.hold(response))
    }
}

/// A request waiting for a place: a future that gives the [`Place`]. Dropped before it does, it
/// leaves the queue.
#[derive(Debug)]
pub(crate) struct Enter {
    gate: Gate,
    /// The ticket while it waits; `None` once it has its place.
    ticket: Option<u64>,
}

impl Future for Enter {
    type Output = Place;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Place> {
        let Some(ticket) = self.ticket else {
            // Polled again after it gave its place: a new one is taken.
            let mut state = self.gate.lock();
            state.in_flight = state.in_flight.saturating_add(1);
            drop(state);
            return Poll::Ready(Place {
                gate: Some(self.gate.clone()),
            });
        };
        let mut state = self.gate.lock();
        if state.in_flight < state.limit && state.queue.front() == Some(&ticket) {
            state.queue.pop_front();
            state.wakers.remove(&ticket);
            state.in_flight = state.in_flight.saturating_add(1);
            // When the limit leaves room for more, the next in line goes too.
            state.wake_first();
            drop(state);
            self.ticket = None;
            return Poll::Ready(Place {
                gate: Some(self.gate.clone()),
            });
        }
        state.wakers.insert(ticket, cx.waker().clone());
        Poll::Pending
    }
}

impl Drop for Enter {
    fn drop(&mut self) {
        let Some(ticket) = self.ticket.take() else {
            return;
        };
        let mut state = self.gate.lock();
        state.queue.retain(|waiting| *waiting != ticket);
        state.wakers.remove(&ticket);
        // The one behind it may now be first.
        state.wake_first();
    }
}

/// A place taken: given back when dropped.
#[derive(Debug)]
pub(crate) struct Place {
    gate: Option<Gate>,
}

impl Place {
    /// `response` with this place, given back when its body has been read to the end or is
    /// dropped.
    fn hold(self, response: HttpResponse) -> HttpResponse {
        HttpResponse {
            status: response.status,
            headers: response.headers,
            body: Box::new(Held {
                body: response.body,
                place: Some(self),
            }),
        }
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        if let Some(gate) = self.gate.take() {
            let mut state = gate.lock();
            state.in_flight = state.in_flight.saturating_sub(1);
            state.wake_first();
        }
    }
}

/// A response body that holds its request's place until it ends or is dropped.
struct Held {
    body: Box<dyn BodyStream>,
    place: Option<Place>,
}

impl BodyStream for Held {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        Box::pin(async move {
            let chunk = self.body.next_chunk().await;
            if !matches!(chunk, Ok(Some(_))) {
                // The end, or a failure: the connection to the service is done with.
                self.place = None;
            }
            chunk
        })
    }
}

/// The gates of the connections, by connection ID.
#[derive(Debug, Default)]
pub(crate) struct Gates {
    gates: Mutex<BTreeMap<RecordId, Gate>>,
}

impl Gates {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<RecordId, Gate>> {
        self.gates.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The gate of the connection `id`, whose limit is now `limit`: every request of one
    /// connection shares it, however many clients are built for it.
    pub(crate) fn of(&self, id: &RecordId, limit: u8) -> Gate {
        let mut gates = self.lock();
        let gate = gates
            .entry(id.clone())
            .or_insert_with(|| Gate::new(limit))
            .clone();
        drop(gates);
        gate.set_limit(limit);
        gate
    }

    /// The gate of an entry of the driver that is no saved connection (an account, a
    /// decision): the default limit.
    pub(crate) fn of_entry(&self, id: &RecordId) -> Gate {
        let mut gates = self.lock();
        gates
            .entry(id.clone())
            .or_insert_with(|| Gate::new(DEFAULT_REQUEST_CONCURRENCY))
            .clone()
    }

    /// Sets the limit of the connection `id` for its requests not yet started (ARC-044).
    pub(crate) fn set_limit(&self, id: &RecordId, limit: u8) {
        if let Some(gate) = self.lock().get(id) {
            gate.set_limit(limit);
        }
    }

    /// Forgets the gate of `id`; requests in flight keep their places until they end.
    pub(crate) fn forget(&self, id: &RecordId) {
        self.lock().remove(id);
    }
}

#[cfg(test)]
mod tests;
