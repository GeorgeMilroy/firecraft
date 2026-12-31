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
//! - The retry after a rejection of a request that changes remote data starts no later than the
//!   cut-off the request carries (ARC-052); when it cannot, the rejection is the answer. The
//!   deadline by which such a request must first start is not the driver's: the caller drops a
//!   request still waiting for its token then, which is a cancellation (ARC-037).
//! - The token goes with the connection's [`ResourceScope`] (SEC-027): the request the token is
//!   attached to is limited to it in the same step, so the HTTP port refuses it, and every
//!   redirect hop of it, outside the connection's project and resource set.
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

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::hash::Hash;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use firecraft_model::{Category, Error, MonotonicTime, SecretBytes, error_code, text};
use firecraft_ports::http::limits;
use firecraft_ports::{
    BodyStream, BoxFuture, Clock, EgressPolicy, Header, HttpClient, HttpRequest, HttpResponse,
    MaybeSend, MaybeSync, ResourceScope, Spawner,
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

/// The longest that [`TokenDriver::renewals_ended`] waits. Not every HTTP adapter ends a request
/// that gets no answer: the browser's has no time limit of its own.
pub const RENEWAL_ANSWER_WAIT: Duration = Duration::from_secs(30);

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

/// What was last found out about a connection's credential as a whole, by a renewal that gave it a
/// token or by one for another entry ([`TokenDriver::told`]).
struct Heard {
    /// When what found it out began.
    began: Ticket,
    /// Why the credential was refused; `None` when it was good.
    refused: Option<Error>,
}

struct State<C> {
    cache: TokenCache<C>,
    sources: HashMap<C, Arc<dyn TokenSource>>,
    heard: HashMap<C, Heard>,
    /// The renewals running, by ticket.
    waits: HashMap<Ticket, Arc<Done>>,
}

/// Told when a connection of a [`TokenDriver`] comes to need attention, needs it for another reason,
/// or needs it no longer (CON-053), whatever found it out. The driver holds none of its locks while
/// calling it. It must return quickly and must not block.
pub trait Watcher: MaybeSend + MaybeSync {
    /// What [`TokenDriver::needs_attention`] says of some connection changed.
    fn attention_changed(&self);
}

struct Inner<C> {
    clock: Arc<dyn Clock>,
    spawner: Arc<dyn Spawner>,
    policy: EgressPolicy,
    state: Mutex<State<C>>,
    watcher: OnceLock<Arc<dyn Watcher>>,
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

impl<C: Clone + Eq + Hash> State<C> {
    /// Everything for which `connection` needs attention.
    fn attention(&self, connection: &C) -> (BTreeMap<ScopeSet, Error>, Option<Error>) {
        let heard = self.heard.get(connection);
        let told = heard.and_then(|heard| heard.refused.clone());
        (self.cache.attention(connection), told)
    }

    /// Whether what last spoke of `connection`'s credential found it good and is later than
    /// `began`: it began after that ticket was given, whichever of the two ended first.
    fn good_since(&self, connection: &C, began: Ticket) -> bool {
        let heard = self.heard.get(connection);
        heard.is_some_and(|heard| heard.began > began && heard.refused.is_none())
    }

    /// Keeps what began at `began` found out about `connection`, unless what began later has
    /// spoken. Whether it was kept.
    fn hear(&mut self, connection: &C, began: Ticket, refused: Option<Error>) -> bool {
        let last = self.heard.get(connection);
        if last.is_some_and(|last| last.began > began) {
            return false;
        }
        self.heard
            .insert(connection.clone(), Heard { began, refused });
        true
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

    /// Does `change` under the lock, and reports it once the lock is released if `connection` needs
    /// attention otherwise than before. Whatever can change that goes through here.
    fn watched<T>(&self, connection: &C, change: impl FnOnce(&mut State<C>) -> T) -> T {
        let (done, changed) = {
            let mut state = self.lock();
            let before = state.attention(connection);
            let done = change(&mut state);
            let changed = state.attention(connection) != before;
            (done, changed)
        };
        if changed && let Some(watcher) = self.watcher.get() {
            watcher.attention_changed();
        }
        done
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
            Ok(Obtained::Token(renewed)) => Ok(renewed),
            // A connection removed or given another source while this renewal ran must not have
            // its credential written back (CON-054, SEC-007): the step is not run, and its token
            // is dropped with it, which erases it. This narrows the window without closing it,
            // since the lock is not held while the step awaits the store; the step's own
            // condition closes it (`KeepFirst`).
            Ok(Obtained::KeepFirst(step))
                if !self.still_current(&connection, scopes, ticket, &source) =>
            {
                drop(step);
                Err(RenewalFailure::Other(discarded()))
            }
            // CON-135: the token comes out of the step only once what came with it is stored.
            // If the store fails, the token is dropped (and erased) unused.
            Ok(Obtained::KeepFirst(step)) => step.run().await.map_err(RenewalFailure::Other),
            Err(failure) => Err(failure),
        };
        let now = self.clock.monotonic();
        let outcome = self.watched(&connection, |state| {
            // What began later found the credential good: this refusal is not of what it is now. The
            // requests that waited get it, and the next one asks again (CON-130).
            let result = match result {
                Err(RenewalFailure::NeedsAttention(error))
                    if state.good_since(&connection, ticket) =>
                {
                    Err(RenewalFailure::Other(error))
                }
                result => result,
            };
            let decision = state
                .cache
                .get_mut(&connection, scopes)
                .map(|slot| slot.renewal_finished(now, ticket, result));
            state.waits.remove(&ticket);
            if matches!(decision, Some(Decision::Use(_))) {
                state.hear(&connection, ticket, None);
            }
            outcome_of(decision)
        });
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
                    heard: HashMap::new(),
                    waits: HashMap::new(),
                }),
                watcher: OnceLock::new(),
            }),
        }
    }

    /// Has `watcher` told of each change of what needs attention. The first one given stays.
    pub fn watch(&self, watcher: Arc<dyn Watcher>) {
        let _ = self.inner.watcher.set(watcher);
    }

    /// Gives `connection` its token source. A connection that had one gets the new one with an
    /// empty cache: its earlier tokens are discarded, and a renewal still running for the old
    /// source is never taken (CON-101).
    pub fn add(&self, connection: C, source: Arc<dyn TokenSource>) {
        self.inner.watched(&connection, |state| {
            state.cache.remove_connection(&connection);
            state.heard.remove(&connection);
            state.sources.insert(connection.clone(), source);
        });
    }

    /// Discards `connection`'s tokens at once and forgets its source (CON-054). A renewal still
    /// running ends unused, and the requests that wait for it fail.
    pub fn remove(&self, connection: &C) {
        self.inner.watched(connection, |state| {
            state.cache.remove_connection(connection);
            state.heard.remove(connection);
            state.sources.remove(connection);
        });
    }

    /// The error that put `connection`'s tokens for `scopes` into "needs attention" (CON-053),
    /// if they are there: a renewal of its own was refused, or it was [`told`](TokenDriver::told).
    #[must_use]
    pub fn needs_attention(&self, connection: &C, scopes: ScopeSet) -> Option<Error> {
        let state = self.inner.lock();
        let source = state.sources.get(connection)?;
        let key = slot_scopes(&**source, scopes);
        state
            .cache
            .get(connection, key)
            .and_then(|slot| slot.needs_attention())
            .or_else(|| state.heard.get(connection)?.refused.as_ref())
            .cloned()
    }

    /// The source that `connection` has now, for [`TokenDriver::told`].
    #[must_use]
    pub fn source(&self, connection: &C) -> Option<Arc<dyn TokenSource>> {
        self.inner.lock().sources.get(connection).cloned()
    }

    /// The number of this moment, for [`TokenDriver::told`] and [`TokenDriver::renewed_since`].
    #[must_use]
    pub fn moment(&self) -> Ticket {
        self.inner.lock().cache.moment()
    }

    /// Whether `connection` got a token by a renewal that began after `began`, and nothing that
    /// began later was told of it.
    #[must_use]
    pub fn renewed_since(&self, connection: &C, began: Ticket) -> bool {
        self.inner.lock().good_since(connection, began)
    }

    /// What began at `began` found out about the credential of `connection` through another entry:
    /// that it is refused, or that it is good. `connection` needs attention from now on, or no
    /// longer, accordingly (CON-053). What began last decides, whichever ends first.
    ///
    /// To be told of a refusal holds no request back, unlike a refusal of the connection's own: its
    /// tokens are dropped, so that its next request asks for one, and learns whether the refusal
    /// still stands.
    ///
    /// Nothing changes when `connection` has no longer the `source` it had at `began`: what was told
    /// is not of the credential it has now (CON-101).
    pub fn told(
        &self,
        connection: &C,
        source: &Arc<dyn TokenSource>,
        began: Ticket,
        told: Result<(), &Error>,
    ) {
        self.inner.watched(connection, |state| {
            let same = |held: &Arc<dyn TokenSource>| Arc::ptr_eq(held, source);
            if !state.sources.get(connection).is_some_and(same) {
                return;
            }
            let kept = state.hear(connection, began, told.err().cloned());
            if told.is_ok() {
                state.cache.found_good(connection, began);
            } else if kept {
                state.cache.drop_tokens(connection);
            }
        });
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
        self.inner.watched(connection, |state| {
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
        })
    }

    /// The user asked for a renewal, with a retry action or the connection test (CON-051): the
    /// pause ends, "needs attention" holds no request back, and a renewal starts unless one is
    /// running.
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

    /// Waits for the renewals of `connection`'s tokens for each of `scopes` that are running, also
    /// where a token is held: what they find out of the credential is then known. No longer than
    /// [`RENEWAL_ANSWER_WAIT`] for all of them together. The tokens held are kept, and used on when
    /// a renewal gets no answer, or none in that time.
    pub async fn renewals_ended(&self, connection: &C, scopes: impl IntoIterator<Item = ScopeSet>) {
        let running: Vec<Arc<Done>> = {
            let state = self.inner.lock();
            let Some(source) = state.sources.get(connection) else {
                return;
            };
            scopes
                .into_iter()
                .filter_map(|scopes| {
                    let key = slot_scopes(&**source, scopes);
                    let ticket = state.cache.get(connection, key)?.renewing()?;
                    state.waits.get(&ticket).cloned()
                })
                .collect()
        };
        if running.is_empty() {
            return;
        }
        let limit = self.inner.clock.monotonic();
        let limit = limit.saturating_add(RENEWAL_ANSWER_WAIT);
        let all = async {
            for done in running {
                // How it ended is for the request that needs the token to say.
                let _ = Waiting(done).await;
            }
        };
        let _ = before(&*self.inner.clock, limit, all).await;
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
    /// The request is limited to `scope`, the connection's project and resource set (SEC-027),
    /// in the step that attaches the token: whatever scope it carried before is replaced, and the
    /// HTTP port refuses it, and every redirect hop of it, outside the scope.
    ///
    /// A request that carries a [`RetryCutoff`](firecraft_ports::RetryCutoff), one that changes
    /// remote data (ARC-052), is retried after its rejection only when the retry can start before
    /// the cut-off, counted from this method's first send of it. The body of its first rejection
    /// is read within the cut-off (one that does not end by then is kept by its status alone);
    /// the renewal is raced against the cut-off, and the clock is read again after it; when the
    /// cut-off has come, the rejection itself is returned, so that the caller reads the rejected
    /// attempt's `Auth` error, which wrote nothing. A rejection marks the request's
    /// [`Departures`](firecraft_ports::Departures) answered once its body has been read or let go,
    /// not before, so that the read is the send's time and the renewal's is no send's.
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
        scope: &ResourceScope,
        request: HttpRequest,
    ) -> Result<HttpResponse, Error> {
        let scope = Arc::new(scope.clone());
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
        // A request that changes remote data carries the latest moment its retry after a renewal
        // may start (ARC-052); its first rejection is kept whole, since it is the answer when the
        // retry cannot start in time.
        let cutoff = request.retry_cutoff();
        let mut first_send: Option<MonotonicTime> = None;
        let mut kept: Option<HttpResponse> = None;
        let mut rejected = None;
        for retried in [false, true] {
            let limit = cutoff
                .zip(first_send)
                .filter(|_| retried)
                .map(|(cutoff, first)| cutoff.instant(first));
            // The retry starts before the cut-off or not at all.
            if let Some(limit) = limit
                && self.inner.clock.monotonic() >= limit
            {
                return kept.ok_or_else(|| Error::new(Category::Internal, NO_PROGRESS));
            }
            let tokened = self.rounds(connection, scopes, rejected, |token, generation, source| {
                let account = source.account();
                let attached = attachment(
                    Credential::Token {
                        kind: source.kind(),
                        account: &account,
                    },
                    quota,
                    request.class(),
                )?;
                // The credential goes only with the connection's scope (SEC-027).
                let scoped = request.duplicate().with_scope(Arc::clone(&scope));
                attach(scoped, &attached, Some(token)).map(|request| (request, generation))
            });
            let (authorized, generation) = match limit {
                // The renewal, raced against the cut-off: when the cut-off comes first, the
                // retry is not sent and the rejection is the answer, which wrote nothing.
                Some(limit) => match before(&*self.inner.clock, limit, tokened).await {
                    // A renewal that ended in time, read by a request polled again only after the
                    // cut-off (a busy executor, a device that slept), is too late all the same.
                    Some(_) if self.inner.clock.monotonic() >= limit => {
                        return kept.ok_or_else(|| Error::new(Category::Internal, NO_PROGRESS));
                    }
                    Some(tokened) => tokened??,
                    None => return kept.ok_or_else(|| Error::new(Category::Internal, NO_PROGRESS)),
                },
                None => tokened.await??,
            };
            let sent_at = *first_send.get_or_insert_with(|| self.inner.clock.monotonic());
            let response = send_following(http, &self.inner.policy, authorized).await?;
            if response.status != UNAUTHENTICATED {
                return Ok(response);
            }
            match cutoff {
                // The first rejection of a change is its answer if the retry cannot start in
                // time: its body is read, but never past the cut-off, so that the attempt ends by
                // then whatever the body does (ARC-052).
                Some(cutoff) if !retried => {
                    let limit = cutoff.instant(sent_at);
                    kept = Some(keep(&*self.inner.clock, limit, response).await);
                }
                _ => drop(response),
            }
            // This send was answered and its answer used up; what follows until the retry leaves
            // is the renewal's time, not the send's (ARC-052).
            if let Some(departures) = request.departures() {
                departures.mark_answered();
            }
            rejected = Some((generation, retried));
        }
        // The retry was rejected too: the cache's answer is the error (CON-052).
        let Some((generation, _)) = rejected else {
            return Err(Error::new(Category::Internal, NO_PROGRESS));
        };
        let decision = self.inner.watched(connection, |state| {
            let source = state
                .sources
                .get(connection)
                .cloned()
                .ok_or_else(unknown_connection)?;
            let key = slot_scopes(&*source, scopes);
            let now = self.inner.clock.monotonic();
            Ok::<_, Error>(
                state
                    .cache
                    .slot(connection, key, source.renewal())
                    .rejected(now, generation, true),
            )
        })?;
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
            let rejection = rejected.take();
            let mut ask = |state: &mut State<C>| {
                let source = state
                    .sources
                    .get(connection)
                    .cloned()
                    .ok_or_else(unknown_connection)?;
                let key = slot_scopes(&*source, scopes);
                let now = self.inner.clock.monotonic();
                let slot = state.cache.slot(connection, key, source.renewal());
                let decision = match rejection {
                    Some((generation, retried)) => slot.rejected(now, generation, retried),
                    None => slot.need_token(now),
                };
                Ok::<_, Error>(self.act(
                    state,
                    connection,
                    key,
                    now,
                    decision,
                    source,
                    &mut use_token,
                ))
            };
            // Only a rejection can change what needs attention; to ask for a token cannot.
            let next = if rejection.is_some() {
                self.inner.watched(connection, ask)?
            } else {
                ask(&mut self.inner.lock())?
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

/// The output of `work`, or `None` when `limit` passes first by `clock`.
async fn before<T>(
    clock: &dyn Clock,
    limit: MonotonicTime,
    work: impl Future<Output = T>,
) -> Option<T> {
    let mut work = std::pin::pin!(work);
    let mut sleep = clock.sleep(limit.saturating_duration_since(clock.monotonic()));
    std::future::poll_fn(|context| {
        if let Poll::Ready(output) = work.as_mut().poll(context) {
            return Poll::Ready(Some(output));
        }
        if sleep.as_mut().poll(context).is_ready() {
            return Poll::Ready(None);
        }
        Poll::Pending
    })
    .await
}

/// A rejection kept whole, its body read within the limit of an error answer and before `limit`
/// by `clock`: when it cannot be read, or has not ended by then, the status alone says what it
/// is.
async fn keep(clock: &dyn Clock, limit: MonotonicTime, response: HttpResponse) -> HttpResponse {
    let status = response.status;
    let headers = response.headers.iter().map(Header::duplicate).collect();
    let body = before(clock, limit, response.read_to_end(limits::PROBE_ANSWER))
        .await
        .and_then(Result::ok)
        .unwrap_or_default();
    HttpResponse {
        status,
        headers,
        body: Box::new(Kept(Some(body))),
    }
}

/// The body of a kept rejection.
struct Kept(Option<Vec<u8>>);

impl BodyStream for Kept {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, Error>> {
        let chunk = self.0.take().filter(|chunk| !chunk.is_empty());
        Box::pin(async move { Ok(chunk) })
    }
}

/// Sends `request` and follows the redirects that `policy` and [`HttpRequest::follow`] allow
/// (SEC-023): within the allow list and the request's class, never from HTTPS to HTTP, at most
/// five, and to another origin only a `GET` or `HEAD` without a body, which keeps only the
/// headers SEC-023 lists, so neither a token nor a quota project goes with it. Any other
/// redirect is returned unfollowed, one that would make a change of remote data a `GET` included.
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
