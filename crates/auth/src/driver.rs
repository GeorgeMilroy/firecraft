//! The driver around the token cache (CON-050 to CON-054, CON-135, ARC-037): the only place that
//! waits for a renewal, starts one, or retries a rejected request.
//!
//! The cache ([`crate::cache`]) decides; the driver does what it decides:
//!
//! - It holds one [`TokenSource`] per connection and does not know its kind. A source that asks
//!   for scopes gets one cache slot per scope set; a `gcloud` or pasted token one slot for the
//!   connection ([`crate::source::asks_for_scopes`]).
//! - Every renewal runs as a task of its own on the `Spawner` port. However many requests wait
//!   for it, there is one renewal per connection and scope set (CON-051, CON-052). A request
//!   that waits and is dropped, which is how a command is cancelled (ARC-037), stops waiting and
//!   nothing else: the renewal goes on for the requests that still wait.
//! - What a source hands back to be stored first ([`crate::source::KeepFirst`]) is stored before
//!   the cache takes the token, so no request uses an access token whose refresh token was not
//!   kept (CON-135). A store that fails is a failed renewal. The step is not run when the
//!   connection was removed or given another source while the renewal ran (CON-054, SEC-007).
//! - A request rejected as unauthenticated is retried once with a renewed token; a second
//!   rejection is the cache's `Auth` error (CON-052). How often a rejection may renew, and the
//!   pause after a failed renewal, are the cache's rules (CON-051), not the driver's.
//! - Redirects are followed only as the egress policy and `HttpRequest::follow` allow
//!   ([`send_following`]): a redirect to another origin keeps none of the request's credentials
//!   (SEC-023).
//!
//! When the cache says `gcloud` may run again only later ([`crate::cache::Decision::WaitUntil`],
//! within `gcloud`'s minute, CON-050), a request waits on the `Clock` port if the time left is
//! at most [`MAX_RENEWAL_WAIT`], then asks the cache again; beyond it, the request fails at once
//! with [`RENEW_LATER`] and the time left, so that no command hangs for most of a minute on its
//! own without saying why. The wait holds no lock; dropping the request ends it (ARC-037); and a
//! request whose connection was removed or given another source meanwhile does not go on with
//! what replaced it (CON-054, CON-101).

use std::collections::HashMap;
use std::future::Future;
use std::hash::Hash;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use firecraft_model::{Category, Error, MonotonicTime, SecretBytes, error_code, text};
use firecraft_ports::{
    BoxFuture, Clock, EgressPolicy, HttpClient, HttpRequest, HttpResponse, MaybeSend, MaybeSync,
    Spawner,
};

use crate::attach::{Credential, QuotaProject, attach, attachment};
use crate::cache::{
    Decision, FAILED_RENEWAL_PAUSE, Generation, Renewal, RenewalFailure, Ticket, TokenCache,
};
use crate::pasted::read_pasted_token;
use crate::scopes::ScopeSet;
use crate::source::{Obtained, TokenSource, asks_for_scopes};
use crate::token::AccessToken;

/// The status of a response that rejects a request as unauthenticated (CON-052).
const UNAUTHENTICATED: u16 = 401;

/// How many times one request asks the cache again before it gives up. A request asks at most
/// three times in the ordinary course: once, once more after the renewal it waited for, and
/// once more if that renewal's token was replaced meanwhile.
const MAX_ROUNDS: usize = 8;

/// The connection has no token source: it was never added, or it was removed (CON-054).
pub const UNKNOWN_CONNECTION: firecraft_model::ErrorCode =
    error_code!("auth.driver.unknown_connection");

/// `gcloud` ran less than a minute ago (CON-050), and more than [`MAX_RENEWAL_WAIT`] of the
/// minute is left: ask again after the time given, in milliseconds, as the fact `wait_ms`.
pub const RENEW_LATER: firecraft_model::ErrorCode = error_code!("auth.driver.renew_later");

/// The longest a request waits inside the driver for `gcloud`'s minute to end (CON-050) before
/// it is told to ask again later instead ([`RENEW_LATER`]). It is the pause after a failed
/// renewal (CON-051), the longest the rows hold a request back on their own account: a wait
/// that long is part of an ordinary request, and a longer one is for the engine to show and to
/// let the user cancel (ARC-052).
pub const MAX_RENEWAL_WAIT: Duration = FAILED_RENEWAL_PAUSE;

/// The cache kept answering with something other than a token or an error.
pub const NO_PROGRESS: firecraft_model::ErrorCode = error_code!("auth.driver.no_progress");

/// A pasted token was given for a connection that is not a pasted-token connection.
pub const NOT_PASTED: firecraft_model::ErrorCode = error_code!("auth.driver.not_pasted");

/// The end of one renewal, which every request that waits for it learns.
#[derive(Default)]
struct Done {
    state: Mutex<DoneState>,
}

#[derive(Default)]
struct DoneState {
    /// `Ok` when the requests are to ask the cache again; the renewal's error otherwise.
    outcome: Option<Result<(), Error>>,
    wakers: Vec<Waker>,
}

impl Done {
    fn lock(&self) -> MutexGuard<'_, DoneState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn finish(&self, outcome: Result<(), Error>) {
        let wakers = {
            let mut state = self.lock();
            state.outcome = Some(outcome);
            std::mem::take(&mut state.wakers)
        };
        for waker in wakers {
            waker.wake();
        }
    }
}

/// Waits for a [`Done`]. Dropping it stops this request's wait and nothing else.
struct Waiting(Arc<Done>);

impl Future for Waiting {
    type Output = Result<(), Error>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut state = self.0.lock();
        if let Some(outcome) = &state.outcome {
            return Poll::Ready(outcome.clone());
        }
        if !state
            .wakers
            .iter()
            .any(|waker| waker.will_wake(context.waker()))
        {
            state.wakers.push(context.waker().clone());
        }
        Poll::Pending
    }
}

/// What the cache's slot told a request, after the driver did its part.
enum Next<R> {
    Done(Result<R, Error>),
    Wait(Arc<Done>),
    /// Sleep this long, then ask again, if the connection still has this source.
    Sleep(Duration, Arc<dyn TokenSource>),
    Again,
}

struct State<C> {
    cache: TokenCache<C>,
    sources: HashMap<C, Arc<dyn TokenSource>>,
    /// The renewals running, by ticket.
    waits: HashMap<Ticket, Arc<Done>>,
}

struct Inner<C> {
    clock: Arc<dyn Clock>,
    spawner: Arc<dyn Spawner>,
    policy: EgressPolicy,
    state: Mutex<State<C>>,
}

/// Gives each request of a connection its token, renewing it through the connection's
/// [`TokenSource`] as the cache decides.
pub struct TokenDriver<C> {
    inner: Arc<Inner<C>>,
}

impl<C> Clone for TokenDriver<C> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<C> std::fmt::Debug for TokenDriver<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenDriver").finish_non_exhaustive()
    }
}

/// The scope set a source's tokens are cached under.
fn slot_scopes(source: &dyn TokenSource, scopes: ScopeSet) -> ScopeSet {
    if asks_for_scopes(source.kind()) {
        scopes
    } else {
        ScopeSet::NONE
    }
}

fn unknown_connection() -> Error {
    Error::new(Category::NotFound, UNKNOWN_CONNECTION)
}

/// What the requests that waited for a renewal learn from the cache's answer to its result.
fn outcome_of(decision: Option<Decision>) -> Result<(), Error> {
    match decision {
        Some(Decision::Fail(error)) => Err(error),
        Some(_) => Ok(()),
        None => Err(discarded()),
    }
}

/// The renewal ended unused: its connection was removed or given another source meanwhile.
fn discarded() -> Error {
    Error::new(Category::Auth, error_code!("auth.token.renewal_discarded"))
}

impl<C: Clone + Eq + Hash + MaybeSend + MaybeSync + 'static> Inner<C> {
    fn lock(&self) -> MutexGuard<'_, State<C>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether `connection` still has this very `source`, and its slot for `scopes` still waits
    /// for the renewal of `ticket`: a removal or a new source ends both (CON-054, CON-101).
    fn still_current(
        &self,
        connection: &C,
        scopes: ScopeSet,
        ticket: Ticket,
        source: &Arc<dyn TokenSource>,
    ) -> bool {
        let state = self.lock();
        state
            .sources
            .get(connection)
            .is_some_and(|held| Arc::ptr_eq(held, source))
            && state
                .cache
                .get(connection, scopes)
                .and_then(|slot| slot.renewing())
                == Some(ticket)
    }

    /// One renewal, as a task of its own: obtain, store what must be stored first, then tell
    /// the cache and every request that waits.
    async fn renew(
        self: Arc<Self>,
        connection: C,
        scopes: ScopeSet,
        ticket: Ticket,
        source: Arc<dyn TokenSource>,
        done: Arc<Done>,
    ) {
        let result = match source.obtain(scopes).await {
            Ok(Obtained {
                renewed,
                keep_first,
            }) => match keep_first {
                // A connection removed or given another source while this renewal ran must not
                // have its credential written back (CON-054, SEC-007): the step is not run, and
                // the token is dropped, which erases it. This narrows the window without closing
                // it, since the lock is not held while the step awaits the store; the step's own
                // condition closes it (`KeepFirst`).
                Some(_) if !self.still_current(&connection, scopes, ticket, &source) => {
                    drop(renewed);
                    Err(RenewalFailure::Other(discarded()))
                }
                // CON-135: the token is handed out only once what came with it is stored. If the
                // store fails, the token is dropped (and erased) unused.
                Some(step) => match step.run().await {
                    Ok(()) => Ok(renewed),
                    Err(error) => Err(RenewalFailure::Other(error)),
                },
                None => Ok(renewed),
            },
            Err(failure) => Err(failure),
        };
        let now = self.clock.monotonic();
        let outcome = {
            let mut state = self.lock();
            let decision = state
                .cache
                .get_mut(&connection, scopes)
                .map(|slot| slot.renewal_finished(now, ticket, result));
            state.waits.remove(&ticket);
            outcome_of(decision)
        };
        done.finish(outcome);
    }
}

impl<C: Clone + Eq + Hash + MaybeSend + MaybeSync + 'static> TokenDriver<C> {
    /// A driver with no connection. Renewals run on `spawner`; redirects are judged by
    /// `policy`, the one the HTTP adapter enforces.
    #[must_use]
    pub fn new(clock: Arc<dyn Clock>, spawner: Arc<dyn Spawner>, policy: EgressPolicy) -> Self {
        Self {
            inner: Arc::new(Inner {
                clock,
                spawner,
                policy,
                state: Mutex::new(State {
                    cache: TokenCache::new(),
                    sources: HashMap::new(),
                    waits: HashMap::new(),
                }),
            }),
        }
    }

    /// Gives `connection` its token source. A connection that had one gets the new one with an
    /// empty cache: its earlier tokens are discarded, and a renewal still running for the old
    /// source is never taken (CON-101).
    pub fn add(&self, connection: C, source: Arc<dyn TokenSource>) {
        let mut state = self.inner.lock();
        state.cache.remove_connection(&connection);
        state.sources.insert(connection, source);
    }

    /// Discards `connection`'s tokens at once and forgets its source (CON-054). A renewal still
    /// running ends unused, and the requests that wait for it fail.
    pub fn remove(&self, connection: &C) {
        let mut state = self.inner.lock();
        state.cache.remove_connection(connection);
        state.sources.remove(connection);
    }

    /// The error that put `connection`'s tokens for `scopes` into "needs attention" (CON-053),
    /// if they are there.
    #[must_use]
    pub fn needs_attention(&self, connection: &C, scopes: ScopeSet) -> Option<Error> {
        let state = self.inner.lock();
        let source = state.sources.get(connection)?;
        let key = slot_scopes(&**source, scopes);
        state
            .cache
            .get(connection, key)
            .and_then(|slot| slot.needs_attention().cloned())
    }

    /// Takes the text the user pasted as `connection`'s token (CON-026, CON-028). It is held in
    /// memory only, and never sent anywhere to be inspected.
    ///
    /// # Errors
    ///
    /// The paste's refusal (`auth.pasted_token.refused`); [`UNKNOWN_CONNECTION`]; [`NOT_PASTED`]
    /// for a connection whose source is not a pasted token.
    pub fn supply_pasted(&self, connection: &C, pasted: SecretBytes) -> Result<(), Error> {
        let token = read_pasted_token(pasted).map_err(|refusal| refusal.to_error())?;
        let mut state = self.inner.lock();
        let source = state
            .sources
            .get(connection)
            .cloned()
            .ok_or_else(unknown_connection)?;
        if source.renewal() != Renewal::Never {
            return Err(Error::new(Category::InvalidInput, NOT_PASTED));
        }
        state
            .cache
            .slot(connection, ScopeSet::NONE, Renewal::Never)
            .supply(token)
            .map(|_| ())
            .ok_or_else(|| Error::new(Category::InvalidInput, NOT_PASTED))
    }

    /// The user asked for a renewal, with a retry action or the connection test (CON-051): the
    /// pause and "needs attention" end, and a renewal starts unless one is running.
    ///
    /// # Errors
    ///
    /// [`UNKNOWN_CONNECTION`]; the cache's error, such as `auth.token.paste_needed` for a pasted
    /// token; [`RENEW_LATER`] within `gcloud`'s minute.
    pub fn renewal_requested(&self, connection: &C, scopes: ScopeSet) -> Result<(), Error> {
        let mut state = self.inner.lock();
        let source = state
            .sources
            .get(connection)
            .cloned()
            .ok_or_else(unknown_connection)?;
        let key = slot_scopes(&*source, scopes);
        let now = self.inner.clock.monotonic();
        let decision = state
            .cache
            .slot(connection, key, source.renewal())
            .renewal_requested(now);
        match decision {
            Decision::Renew(ticket) | Decision::UseAndRenew(_, ticket) => {
                self.start(&mut state, connection, key, ticket, source);
                Ok(())
            }
            Decision::Fail(error) => Err(error),
            Decision::WaitUntil(at) => Err(renew_later(now, at)),
            Decision::Use(_) | Decision::Wait => Ok(()),
        }
    }

    /// Calls `use_token` with `connection`'s token for `scopes`, its generation and its source,
    /// once a usable token is held: at once, or after the one renewal every request shares.
    ///
    /// # Errors
    ///
    /// [`UNKNOWN_CONNECTION`]; the cache's error (a failed renewal, "needs attention", a pasted
    /// token that is needed); [`RENEW_LATER`] when more than [`MAX_RENEWAL_WAIT`] of `gcloud`'s
    /// minute is left, after waiting when less is; `auth.token.renewal_discarded` when the
    /// connection was given another source during that wait.
    pub async fn with_token<R>(
        &self,
        connection: &C,
        scopes: ScopeSet,
        use_token: impl FnOnce(&AccessToken, Generation, &dyn TokenSource) -> R,
    ) -> Result<R, Error> {
        self.rounds(connection, scopes, None, use_token).await
    }

    /// Sends `request` for `connection` with its token for `scopes` and, for a user credential,
    /// its quota project (CON-023), following redirects as SEC-023 allows. A request rejected as
    /// unauthenticated is retried once with a renewed token; a second rejection is an `Auth`
    /// error (CON-052).
    ///
    /// # Errors
    ///
    /// As [`TokenDriver::with_token`]; `auth.attach.wrong_class` for a request that is not of the
    /// real-project class; `auth.token.rejected_twice`, or `auth.token.paste_needed` for a pasted
    /// token the service no longer accepts (CON-028); the HTTP port's error.
    pub async fn send(
        &self,
        http: &dyn HttpClient,
        connection: &C,
        scopes: ScopeSet,
        quota: QuotaProject<'_>,
        request: HttpRequest,
    ) -> Result<HttpResponse, Error> {
        // Refused before any token is obtained: a token never goes with a request of another
        // class (SEC-054, CON-032).
        {
            let state = self.inner.lock();
            let source = state
                .sources
                .get(connection)
                .ok_or_else(unknown_connection)?;
            let account = source.account();
            attachment(
                Credential::Token {
                    kind: source.kind(),
                    account: &account,
                },
                quota,
                request.class(),
            )?;
        }
        let mut rejected = None;
        for retried in [false, true] {
            let (authorized, generation) = self
                .rounds(connection, scopes, rejected, |token, generation, source| {
                    let account = source.account();
                    let attached = attachment(
                        Credential::Token {
                            kind: source.kind(),
                            account: &account,
                        },
                        quota,
                        request.class(),
                    )?;
                    attach(request.duplicate(), &attached, Some(token))
                        .map(|request| (request, generation))
                })
                .await??;
            let response = send_following(http, &self.inner.policy, authorized).await?;
            if response.status != UNAUTHENTICATED {
                return Ok(response);
            }
            drop(response);
            rejected = Some((generation, retried));
        }
        // The retry was rejected too: the cache's answer is the error (CON-052).
        let Some((generation, _)) = rejected else {
            return Err(Error::new(Category::Internal, NO_PROGRESS));
        };
        let decision = {
            let mut state = self.inner.lock();
            let source = state
                .sources
                .get(connection)
                .cloned()
                .ok_or_else(unknown_connection)?;
            let key = slot_scopes(&*source, scopes);
            let now = self.inner.clock.monotonic();
            state
                .cache
                .slot(connection, key, source.renewal())
                .rejected(now, generation, true)
        };
        Err(match decision {
            Decision::Fail(error) => error,
            _ => Error::new(Category::Auth, error_code!("auth.token.rejected_twice")),
        })
    }

    /// Asks the cache until it gives a token or an error. The first question is a rejection when
    /// `rejected` names the generation a rejected request used.
    async fn rounds<R>(
        &self,
        connection: &C,
        scopes: ScopeSet,
        rejected: Option<(Generation, bool)>,
        use_token: impl FnOnce(&AccessToken, Generation, &dyn TokenSource) -> R,
    ) -> Result<R, Error> {
        let mut use_token = Some(use_token);
        let mut rejected = rejected;
        for _ in 0..MAX_ROUNDS {
            let next = {
                let mut state = self.inner.lock();
                let source = state
                    .sources
                    .get(connection)
                    .cloned()
                    .ok_or_else(unknown_connection)?;
                let key = slot_scopes(&*source, scopes);
                let now = self.inner.clock.monotonic();
                let slot = state.cache.slot(connection, key, source.renewal());
                let decision = match rejected.take() {
                    Some((generation, retried)) => slot.rejected(now, generation, retried),
                    None => slot.need_token(now),
                };
                self.act(
                    &mut state,
                    connection,
                    key,
                    now,
                    decision,
                    source,
                    &mut use_token,
                )
            };
            match next {
                Next::Done(result) => return result,
                Next::Wait(done) => Waiting(done).await?,
                Next::Sleep(duration, source) => {
                    // Outside the lock: other requests, `add` and `remove` go on meanwhile.
                    self.inner.clock.sleep(duration).await;
                    // A connection removed meanwhile is unknown at the next question; one given
                    // another source does not go on with it (CON-101), as a renewal of the old
                    // source is never taken.
                    let replaced = self
                        .inner
                        .lock()
                        .sources
                        .get(connection)
                        .is_some_and(|held| !Arc::ptr_eq(held, &source));
                    if replaced {
                        return Err(discarded());
                    }
                }
                Next::Again => {}
            }
        }
        Err(Error::new(Category::Internal, NO_PROGRESS))
    }

    /// Does what `decision` says, under the lock.
    #[allow(
        clippy::too_many_arguments,
        reason = "the parts of one question to the cache, all needed to act on its answer"
    )]
    fn act<R>(
        &self,
        state: &mut State<C>,
        connection: &C,
        key: ScopeSet,
        now: MonotonicTime,
        decision: Decision,
        source: Arc<dyn TokenSource>,
        use_token: &mut Option<impl FnOnce(&AccessToken, Generation, &dyn TokenSource) -> R>,
    ) -> Next<R> {
        let generation = match decision {
            Decision::Use(generation) => generation,
            Decision::UseAndRenew(generation, ticket) => {
                self.start(state, connection, key, ticket, Arc::clone(&source));
                generation
            }
            Decision::Renew(ticket) => {
                return Next::Wait(self.start(state, connection, key, ticket, source));
            }
            Decision::Wait => {
                return state
                    .cache
                    .get(connection, key)
                    .and_then(|slot| slot.renewing())
                    .and_then(|ticket| state.waits.get(&ticket))
                    .map_or(Next::Again, |done| Next::Wait(Arc::clone(done)));
            }
            Decision::WaitUntil(at) => {
                let left = at.saturating_duration_since(now);
                return if left <= MAX_RENEWAL_WAIT {
                    Next::Sleep(left, source)
                } else {
                    Next::Done(Err(renew_later(now, at)))
                };
            }
            Decision::Fail(error) => return Next::Done(Err(error)),
        };
        let token = state
            .cache
            .get(connection, key)
            .and_then(|slot| slot.token(generation));
        match (token, use_token.take()) {
            (Some(token), Some(use_token)) => {
                Next::Done(Ok(use_token(token, generation, &*source)))
            }
            (_, taken) => {
                *use_token = taken;
                Next::Again
            }
        }
    }

    /// Starts the renewal of `ticket` as a task of its own, and returns what its waiters wait
    /// for.
    fn start(
        &self,
        state: &mut State<C>,
        connection: &C,
        key: ScopeSet,
        ticket: Ticket,
        source: Arc<dyn TokenSource>,
    ) -> Arc<Done> {
        let done = Arc::new(Done::default());
        state.waits.insert(ticket, Arc::clone(&done));
        let task: BoxFuture<'static, ()> = Box::pin(Arc::clone(&self.inner).renew(
            connection.clone(),
            key,
            ticket,
            source,
            Arc::clone(&done),
        ));
        if let Err(error) = self.inner.spawner.spawn(task) {
            // The renewal could not start: it failed, as any other renewal can.
            let now = self.inner.clock.monotonic();
            let decision = state
                .cache
                .get_mut(connection, key)
                .map(|slot| slot.renewal_finished(now, ticket, Err(RenewalFailure::Other(error))));
            state.waits.remove(&ticket);
            done.finish(outcome_of(decision));
        }
        done
    }
}

fn renew_later(now: MonotonicTime, at: MonotonicTime) -> Error {
    let wait = at.saturating_duration_since(now);
    Error::new(Category::Auth, RENEW_LATER).with_fact(
        text!("wait_ms"),
        u64::try_from(wait.as_millis()).unwrap_or(u64::MAX),
    )
}

/// Sends `request` and follows the redirects that `policy` and [`HttpRequest::follow`] allow
/// (SEC-023): within the allow list and the request's class, never from HTTPS to HTTP, at most
/// five, and to another origin only a `GET` or `HEAD` without a body, which keeps only the
/// headers SEC-023 lists, so neither a token nor a quota project goes with it. Any other
/// redirect is returned unfollowed.
///
/// # Errors
///
/// The HTTP port's error.
pub async fn send_following(
    http: &dyn HttpClient,
    policy: &EgressPolicy,
    request: HttpRequest,
) -> Result<HttpResponse, Error> {
    let mut request = request;
    loop {
        let kept = request.duplicate();
        let response = http.send(request).await?;
        if !response.is_redirect() {
            return Ok(response);
        }
        let redirect = response
            .location()
            .and_then(|location| policy.redirect(kept.url(), response.status, location).ok());
        let Some(redirect) = redirect else {
            return Ok(response);
        };
        match kept.follow(&redirect) {
            Ok(next) => {
                drop(response);
                request = next;
            }
            Err(_) => return Ok(response),
        }
    }
}

#[cfg(test)]
mod tests;
