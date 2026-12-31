//! A Google sign-in as one sequence (CON-080, CON-131, CON-132, CON-135, SEC-012, SEC-127,
//! ARC-037).
//!
//! [`sign_in`] binds the loopback listener, opens Google's page in the system browser, waits for
//! the request that ends the wait, or five minutes, or cancellation, answers the browser, closes
//! the listener in every outcome, exchanges the code, and returns the credential material or one
//! typed failure. Each outcome carries the number of unexpected requests that reached the
//! listener (SEC-127), so that the screen can say how many arrived and that another program or a
//! web page may have sent them.
//!
//! Connections are served side by side, so that one that sends nothing cannot hold up the others
//! (the adapter closes it after ten seconds, and keeps at most sixteen open). The five-minute
//! wait is measured on the `Clock` port and woken by its [`Clock::sleep`], so that a test drives
//! it with its own clock. The sign-in measures time on [`Clock::monotonic`] alone: a wake-up only
//! makes it look again, so a sleep that ends early or late changes nothing but when. It also looks
//! after everything else that happens, so that connections without end do not keep the listener open,
//! and an answer that comes after the five minutes, as when this program was not run for a while, is
//! not taken; whether time asleep counts is up to the system's monotonic clock.
//!
//! Nothing here is logged. The code and the verifier live in memory that erases itself (SEC-012);
//! the address, with `state` in it, is ordinary memory that is freed once the browser was asked to
//! open it. The `Debug` form of none of them shows it.
//!
//! **One sign-in at a time.** The engine keeps one [`SignInGate`]. [`SignInGate::begin`] gives
//! the ticket a sign-in waits with, and ends the wait of the ticket before it; dropping the
//! sign-in's future, or [`SignInGate::cancel`], ends it too. The listener belongs to the future,
//! so whichever way it ends, the listener is closed (CON-080).

use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use firecraft_model::{Category, Error, MonotonicTime, OutsideText, SecretBytes, error_code, text};
use firecraft_ports::{
    BoxFuture, Clock, HttpClient, LocalListener, LoopbackListener, LoopbackStream, Opener, Random,
    http::limits,
};

use super::account::{AccountStanding, HeldGrant, standing_of};
use super::client::OAuthClient;
use super::exchange::{
    AccountIdentity, ExchangeFailure, Exchanged, RefreshToken, Subject, exchange_request,
    read_exchange_answer,
};
use super::redirect::{MAX_REQUEST_HEAD, RedirectAnswer, RequestVerdict, head_end, judge_request};
use super::renewal::PendingToken;
use super::request::{
    PkceVerifier, RedirectAddress, SignInState, authorization_address, new_sign_in_secrets,
};
use super::scopes::{GrantedScopes, RequestedScopes};
use super::unsettled::refresh_token_rule;

/// How long a sign-in waits for Google's answer (SEC-127): some refusals never come back to the
/// listener (KC-367).
pub const SIGN_IN_WAIT: Duration = Duration::from_secs(5 * 60);

/// Which of two futures finished first.
pub(super) enum Raced<A, B> {
    /// The first.
    First(A),
    /// The second.
    Second(B),
}

/// Waits for whichever of `first` and `second` finishes first, and drops the other.
pub(super) async fn race<A, B>(
    mut first: BoxFuture<'_, A>,
    mut second: BoxFuture<'_, B>,
) -> Raced<A, B> {
    std::future::poll_fn(|context| {
        if let Poll::Ready(value) = first.as_mut().poll(context) {
            return Poll::Ready(Raced::First(value));
        }
        if let Poll::Ready(value) = second.as_mut().poll(context) {
            return Poll::Ready(Raced::Second(value));
        }
        Poll::Pending
    })
    .await
}

#[derive(Default)]
struct GateState {
    generation: u64,
    wakers: Vec<Waker>,
}

/// Lets one sign-in wait at a time (CON-080). Clones share the gate.
#[derive(Clone, Default)]
pub struct SignInGate(Arc<Mutex<GateState>>);

impl SignInGate {
    /// A gate no sign-in has passed.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn advance(&self) -> u64 {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.generation = state.generation.wrapping_add(1);
        for waker in state.wakers.drain(..) {
            waker.wake();
        }
        state.generation
    }

    /// The ticket of a new sign-in. The sign-in that was waiting, if any, stops waiting and
    /// closes its listener.
    #[must_use]
    pub fn begin(&self) -> SignInTicket {
        SignInTicket {
            gate: self.clone(),
            generation: self.advance(),
        }
    }

    /// Cancels the sign-in that is waiting, if any (ARC-037).
    pub fn cancel(&self) {
        self.advance();
    }
}

impl std::fmt::Debug for SignInGate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SignInGate")
    }
}

/// What a sign-in waits with: it ends when another sign-in begins or the gate cancels.
#[derive(Debug)]
pub struct SignInTicket {
    gate: SignInGate,
    generation: u64,
}

impl SignInTicket {
    /// Whether the sign-in of this ticket was cancelled or replaced.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        let state = self.gate.0.lock().unwrap_or_else(PoisonError::into_inner);
        state.generation != self.generation
    }

    /// A future that completes when the ticket is cancelled or replaced.
    fn cancelled(&self) -> BoxFuture<'_, ()> {
        Box::pin(std::future::poll_fn(move |context| {
            let mut state = self.gate.0.lock().unwrap_or_else(PoisonError::into_inner);
            if state.generation != self.generation {
                return Poll::Ready(());
            }
            if !state
                .wakers
                .iter()
                .any(|waker| waker.will_wake(context.waker()))
            {
                state.wakers.push(context.waker().clone());
            }
            Poll::Pending
        }))
    }
}

/// The ports a sign-in uses.
#[derive(Clone, Copy)]
pub struct SignInPorts<'a> {
    /// Where Google's answer arrives (SEC-127).
    pub listener: &'a dyn LocalListener,
    /// The system browser (SEC-011).
    pub opener: &'a dyn Opener,
    /// The token endpoint.
    pub http: &'a dyn HttpClient,
    /// The five-minute wait: measured on its monotonic reading, and woken by its `sleep`.
    pub clock: &'a dyn Clock,
    /// The verifier and `state` (SEC-012).
    pub random: &'a dyn Random,
}

/// An account FireCraft holds, as a sign-in again or a grant of one more scope names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldAccount {
    /// Its `sub`: the account that must answer (CON-130).
    pub sub: Subject,
    /// Its address as it was stored, for the message when another account answers (CON-101).
    pub address: Option<OutsideText>,
}

/// What kind of sign-in this is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignInMode {
    /// **Add connection**: any account.
    First,
    /// **Sign in again** after Google ended the grant (CON-130): the same account, which
    /// `login_hint` names.
    Again {
        /// The account.
        held: HeldAccount,
    },
    /// **Grant access** to one more service (CON-105): the same account, asked for every scope
    /// already granted and the new one ([`GrantedScopes::grant_one_more`]).
    GrantMore {
        /// The account.
        held: HeldAccount,
        /// What the credential holds now.
        granted: GrantedScopes,
    },
}

impl SignInMode {
    fn held(&self) -> Option<&HeldAccount> {
        match self {
            Self::First => None,
            Self::Again { held } | Self::GrantMore { held, .. } => Some(held),
        }
    }
}

/// What a sign-in is asked to do.
pub struct SignInRequest<'a> {
    /// The client, which the credential will record (CON-133).
    pub client: &'a OAuthClient,
    /// The scopes to ask for: from a [`super::scopes::ServiceSelection`], or for one more scope
    /// from [`GrantedScopes::grant_one_more`].
    pub scopes: RequestedScopes,
    /// The kind of sign-in.
    pub mode: SignInMode,
    /// The credentials FireCraft holds for this client, to tell a new account from one it holds
    /// (CON-132, CON-135).
    pub held: &'a [HeldGrant],
}

/// The refresh token a sign-in leaves, or why there is none.
#[derive(Debug)]
pub enum RefreshOutcome {
    /// A new refresh token.
    New(RefreshToken),
    /// One more scope was asked for and the answer carried no refresh token: the stored one is
    /// kept and the scope is reported as not granted (CON-105).
    KeepStored,
}

/// A sign-in that worked. Nothing is saved yet: an account that is [`AccountStanding::New`] is
/// kept only if the user says so (CON-132).
#[derive(Debug)]
pub struct SignedIn {
    /// Who signed in.
    pub account: AccountIdentity,
    /// The refresh token, to keep in the vault with the client, the `sub`, the address and the
    /// scopes (CON-135).
    pub refresh: RefreshOutcome,
    /// The access token of the exchange, at most twelve hours (CON-050). It waits for the
    /// account to be kept, or its credential replaced, and only the proof of that write gives
    /// it (CON-132, [`super::kept`]).
    pub access: PendingToken,
    /// The scopes granted (CON-105).
    pub granted: GrantedScopes,
    /// Whether FireCraft holds this account with this client already.
    pub standing: AccountStanding,
    /// How many unexpected requests reached the listener (SEC-127).
    pub unexpected_requests: u32,
}

/// Why a sign-in ended without an account.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SignInFailureKind {
    /// The random source failed (SEC-012).
    RandomUnavailable(Error),
    /// The listener could not be bound, or stopped accepting.
    ListenerUnavailable(Error),
    /// The browser could not be opened. The address is not in the failure (CON-080).
    BrowserNotOpened,
    /// The user refused on Google's page (`access_denied`).
    RefusedByUser,
    /// Nothing that ends the wait arrived within five minutes (KC-367).
    TimedOut,
    /// Cancelled, or replaced by another sign-in (ARC-037).
    Cancelled,
    /// The request that ended the wait named neither or both of `code` and `error`, or one twice
    /// (SEC-127). Nothing was exchanged.
    UnusableAnswer,
    /// Google's redirect named another error code, cleaned for showing (CON-080, SEC-128).
    GoogleError(OutsideText),
    /// The exchange failed, with its classification (CON-131, CON-130).
    Exchange(ExchangeFailure),
}

/// A sign-in that ended without an account, and the number of unexpected requests (SEC-127).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SignInFailure {
    /// Why.
    pub kind: SignInFailureKind,
    /// How many unexpected requests reached the listener.
    pub unexpected_requests: u32,
}

impl SignInFailure {
    /// The failure as the application's error, with the count as a fact.
    #[must_use]
    pub fn to_error(&self) -> Error {
        let error = match &self.kind {
            SignInFailureKind::RandomUnavailable(error)
            | SignInFailureKind::ListenerUnavailable(error) => error.clone(),
            SignInFailureKind::BrowserNotOpened => Error::new(
                Category::Unsupported,
                error_code!("auth.google.sign_in.browser_not_opened"),
            ),
            SignInFailureKind::RefusedByUser => Error::new(
                Category::Cancelled,
                error_code!("auth.google.sign_in.refused"),
            ),
            SignInFailureKind::TimedOut => Error::new(
                Category::Network,
                error_code!("auth.google.sign_in.timed_out"),
            ),
            SignInFailureKind::Cancelled => Error::new(
                Category::Cancelled,
                error_code!("auth.google.sign_in.cancelled"),
            ),
            SignInFailureKind::UnusableAnswer => Error::new(
                Category::InvalidInput,
                error_code!("auth.google.sign_in.unusable_answer"),
            ),
            SignInFailureKind::GoogleError(_) => Error::new(
                Category::Auth,
                error_code!("auth.google.sign_in.google_error"),
            ),
            SignInFailureKind::Exchange(failure) => failure.to_error(),
        };
        error.with_fact(text!("unexpected_requests"), self.unexpected_requests)
    }
}

/// What a connection came to.
enum Served {
    /// Closed, refused or answered 404: nothing to count.
    Ignored,
    /// Answered with the failure page and counted.
    Counted,
    /// Ended the wait.
    Ends(RedirectAnswer),
}

/// Reads one request's head from `stream` into memory that erases itself, judges it, and
/// answers it. One that is read at `deadline` or later gets no page: it ends nothing any more, and
/// the page would say otherwise.
async fn serve(
    mut stream: Box<dyn LoopbackStream>,
    redirect: RedirectAddress,
    state: &SignInState,
    clock: &dyn Clock,
    deadline: MonotonicTime,
) -> Served {
    let mut head = SecretBytes::with_capacity(MAX_REQUEST_HEAD);
    let end = loop {
        if let Some(end) = head_end(head.expose()) {
            break end;
        }
        let room = MAX_REQUEST_HEAD.saturating_sub(head.len());
        if room == 0 {
            return Served::Ignored;
        }
        let Ok(Some(mut chunk)) = stream.read(room).await else {
            return Served::Ignored;
        };
        let fits = head.extend_within_capacity(&chunk);
        firecraft_model::secret::erase(&mut chunk);
        if !fits {
            return Served::Ignored;
        }
    };
    if clock.monotonic() >= deadline {
        return Served::Ignored;
    }
    let verdict = judge_request(
        head.expose().get(..end).unwrap_or_default(),
        redirect,
        state,
    );
    drop(head);
    // The browser gets its page whatever comes after; a page that cannot be written changes
    // nothing for the sign-in.
    let _ = stream.write(verdict.page().response()).await;
    match verdict {
        RequestVerdict::NotFound => Served::Ignored,
        RequestVerdict::Unexpected => Served::Counted,
        RequestVerdict::Ends(answer) => Served::Ends(answer),
    }
}

/// What the wait ended with.
enum WaitEnd {
    Answer(RedirectAnswer),
    TimedOut,
    Cancelled,
    ListenerFailed(Error),
}

type Accepting = BoxFuture<
    'static,
    (
        Box<dyn LoopbackListener>,
        Result<Box<dyn LoopbackStream>, Error>,
    ),
>;

fn accept(mut listener: Box<dyn LoopbackListener>) -> Accepting {
    Box::pin(async move {
        let accepted = listener.accept().await;
        (listener, accepted)
    })
}

enum Event {
    Cancelled,
    Tick,
    Accepted(
        Box<dyn LoopbackListener>,
        Result<Box<dyn LoopbackStream>, Error>,
    ),
    Served(usize, Served),
}

/// Waits on `listener` until a request ends the wait, five minutes pass, or `ticket` is
/// cancelled. The listener, and every connection still open, are dropped when this returns.
async fn wait_for_answer(
    listener: Box<dyn LoopbackListener>,
    redirect: RedirectAddress,
    state: &SignInState,
    ports: SignInPorts<'_>,
    ticket: &SignInTicket,
    unexpected: &mut u32,
) -> WaitEnd {
    let deadline = ports.clock.monotonic().saturating_add(SIGN_IN_WAIT);
    let mut accepting: Option<Accepting> = Some(accept(listener));
    let mut serving: Vec<BoxFuture<'_, Served>> = Vec::new();
    let mut cancelled = ticket.cancelled();
    let mut tick = ports.clock.sleep(SIGN_IN_WAIT);
    loop {
        let event = std::future::poll_fn(|context: &mut Context<'_>| {
            if cancelled.as_mut().poll(context).is_ready() {
                return Poll::Ready(Event::Cancelled);
            }
            for (index, connection) in serving.iter_mut().enumerate() {
                if let Poll::Ready(served) = connection.as_mut().poll(context) {
                    return Poll::Ready(Event::Served(index, served));
                }
            }
            if let Some(next) = accepting.as_mut()
                && let Poll::Ready((listener, accepted)) = next.as_mut().poll(context)
            {
                return Poll::Ready(Event::Accepted(listener, accepted));
            }
            if tick.as_mut().poll(context).is_ready() {
                return Poll::Ready(Event::Tick);
            }
            Poll::Pending
        })
        .await;
        // Whatever happened is followed by a look at the clock, so that connections that are always
        // ready do not keep the timer from being asked. Only an answer comes before it: `serve`
        // judged it in time, and the browser was told so.
        let now = ports.clock.monotonic();
        match event {
            Event::Cancelled => return WaitEnd::Cancelled,
            Event::Served(_, Served::Ends(answer)) => return WaitEnd::Answer(answer),
            _ if now >= deadline => return WaitEnd::TimedOut,
            // A wake-up before the deadline sleeps again for the rest.
            Event::Tick => {
                tick = ports.clock.sleep(deadline.saturating_duration_since(now));
            }
            Event::Accepted(listener, Ok(stream)) => {
                accepting = Some(accept(listener));
                serving.push(Box::pin(serve(
                    stream,
                    redirect,
                    state,
                    ports.clock,
                    deadline,
                )));
            }
            Event::Accepted(_, Err(error)) => return WaitEnd::ListenerFailed(error),
            Event::Served(index, Served::Ignored) => drop(serving.swap_remove(index)),
            Event::Served(index, Served::Counted) => {
                drop(serving.swap_remove(index));
                *unexpected = unexpected.saturating_add(1);
            }
        }
    }
}

/// Signs a Google account in (CON-080): see the module's documentation.
///
/// # Errors
///
/// The one [`SignInFailure`] that applies, with the count of unexpected requests.
pub async fn sign_in(
    ports: SignInPorts<'_>,
    request: SignInRequest<'_>,
    ticket: SignInTicket,
) -> Result<SignedIn, SignInFailure> {
    let mut unexpected = 0_u32;
    let fail = |kind: SignInFailureKind, unexpected: u32| SignInFailure {
        kind,
        unexpected_requests: unexpected,
    };
    if ticket.is_cancelled() {
        return Err(fail(SignInFailureKind::Cancelled, 0));
    }
    let (verifier, state) = new_sign_in_secrets(ports.random)
        .map_err(|error| fail(SignInFailureKind::RandomUnavailable(error), 0))?;
    let listener = ports
        .listener
        .bind()
        .await
        .map_err(|error| fail(SignInFailureKind::ListenerUnavailable(error), 0))?;
    let redirect = RedirectAddress::new(listener.port());
    let hint = request.mode.held().map(|held| &held.sub);
    let address = authorization_address(
        request.client.id(),
        redirect,
        &request.scopes,
        &verifier,
        &state,
        hint,
    )
    .map_err(|error| fail(SignInFailureKind::ListenerUnavailable(error), 0))?;
    // Raced against the ticket: the system's opener can hold the call (on Windows, while it asks
    // the user which program opens the address), and a sign-in begun meanwhile must close this
    // one's listener at once, not when the opener answers (CON-080).
    match race(ports.opener.open_url(address.url()), ticket.cancelled()).await {
        Raced::First(Ok(())) => {}
        Raced::First(Err(_)) => {
            // The listener is dropped, and so closed, here; the address goes nowhere (CON-080).
            return Err(fail(SignInFailureKind::BrowserNotOpened, 0));
        }
        Raced::Second(()) => return Err(fail(SignInFailureKind::Cancelled, 0)),
    }
    drop(address);
    let end = wait_for_answer(listener, redirect, &state, ports, &ticket, &mut unexpected).await;
    drop(state);
    let code = match end {
        WaitEnd::Answer(RedirectAnswer::Code(code)) => code,
        WaitEnd::Answer(RedirectAnswer::Refused) => {
            return Err(fail(SignInFailureKind::RefusedByUser, unexpected));
        }
        WaitEnd::Answer(RedirectAnswer::GoogleError(code)) => {
            return Err(fail(SignInFailureKind::GoogleError(code), unexpected));
        }
        WaitEnd::Answer(RedirectAnswer::Unusable) => {
            return Err(fail(SignInFailureKind::UnusableAnswer, unexpected));
        }
        WaitEnd::TimedOut => return Err(fail(SignInFailureKind::TimedOut, unexpected)),
        WaitEnd::Cancelled => return Err(fail(SignInFailureKind::Cancelled, unexpected)),
        WaitEnd::ListenerFailed(error) => {
            return Err(fail(
                SignInFailureKind::ListenerUnavailable(error),
                unexpected,
            ));
        }
    };
    let exchanged = match race(
        Box::pin(exchange(
            ports.http,
            request.client,
            code,
            &verifier,
            redirect,
        )),
        ticket.cancelled(),
    )
    .await
    {
        Raced::First(result) => {
            result.map_err(|failure| fail(SignInFailureKind::Exchange(failure), unexpected))?
        }
        Raced::Second(()) => return Err(fail(SignInFailureKind::Cancelled, unexpected)),
    };
    drop(verifier);
    let Exchanged {
        access,
        refresh,
        granted,
        account,
    } = exchanged;
    if let Some(held) = request.mode.held()
        && !held.sub.same_account(account.sub())
    {
        return Err(fail(
            SignInFailureKind::Exchange(ExchangeFailure::DifferentAccount {
                held: held.address.clone(),
                signed_in: account.address().cloned(),
            }),
            unexpected,
        ));
    }
    let refresh = refresh_token_rule(&request.mode, refresh)
        .map_err(|failure| fail(SignInFailureKind::Exchange(failure), unexpected))?;
    let standing = standing_of(account.sub(), request.held, &granted);
    Ok(SignedIn {
        account,
        refresh,
        access: PendingToken::new(access),
        granted,
        standing,
        unexpected_requests: unexpected,
    })
}

/// Sends the exchange and reads its answer within the token endpoint's limit (SEC-061).
async fn exchange(
    http: &dyn HttpClient,
    client: &OAuthClient,
    code: super::exchange::AuthorizationCode,
    verifier: &PkceVerifier,
    redirect: RedirectAddress,
) -> Result<Exchanged, ExchangeFailure> {
    let request =
        exchange_request(client, code, verifier, redirect).map_err(ExchangeFailure::NotSent)?;
    let response = http.send(request).await.map_err(ExchangeFailure::NotSent)?;
    let status = response.status;
    let body = response
        .read_secret(limits::TOKEN_ANSWER)
        .await
        .map_err(|error| {
            if error.code() == error_code!("http.body_too_large") {
                ExchangeFailure::Malformed
            } else {
                ExchangeFailure::NotSent(error)
            }
        })?;
    read_exchange_answer(status, body.expose())
}

impl std::fmt::Debug for SignInRequest<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignInRequest")
            .field("client", &self.client)
            .field("scopes", &self.scopes)
            .field("mode", &self.mode)
            .field("held", &self.held.len())
            .finish()
    }
}

#[cfg(test)]
mod tests;
