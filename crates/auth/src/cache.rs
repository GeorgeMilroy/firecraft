//! The token cache as a state machine without I/O (CON-050 to CON-054, CON-027, CON-028).
//!
//! One [`TokenSlot`] holds the token of one connection and scope set. It is told what happens (a
//! request needs a token, a request was rejected as unauthenticated, a renewal ended) together
//! with the time, and answers with what to do next ([`Decision`]). Whoever drives it sends the
//! token request or runs `gcloud` when it says [`Decision::Renew`], and tells it the result.
//!
//! The rules, each with its row:
//!
//! - A token is used only before its deadline, never after (CON-050).
//! - It is renewed five minutes before its deadline ([`RENEW_MARGIN`]), in the background while
//!   it is still used. A renewal that returns a token with less than the margin left is used
//!   until it expires or is refused, without renewing it at once again (CON-050).
//! - While a renewal runs, every request that has no usable token waits for it: one renewal is
//!   performed and shared (CON-051).
//! - A request rejected as unauthenticated renews the token and retries once; a second rejection
//!   is an `Auth` error (CON-052). A rejection of a token that has already been replaced only
//!   retries with the new one. Against a loop, a renewal forced by a rejection happens at most
//!   once a minute ([`FORCED_RENEWAL_INTERVAL`]): a fresh token that is rejected again within that
//!   minute is the second rejection, whichever request meets it.
//! - `gcloud` runs at most once a minute for a connection, except after a rejection (CON-050,
//!   [`GCLOUD_INTERVAL`]). A failed run is not repeated within that minute: requests get its
//!   error.
//! - A failure that puts the connection in "needs attention" (CON-053) stops every renewal until
//!   the credential is replaced or the user asks to try again.
//! - A pasted token is never renewed: it is used until a request is rejected, and then the
//!   connection needs attention and asks for a new token (CON-027, CON-028).
//! - Removing a connection discards its tokens at once (CON-054): [`TokenCache::remove_connection`].

use std::collections::HashMap;
use std::hash::Hash;
use std::time::Duration;

use firecraft_model::{Category, Error, MonotonicTime, error_code};

use crate::scopes::ScopeSet;
use crate::token::AccessToken;

/// How long before its deadline a token is renewed (CON-050).
pub const RENEW_MARGIN: Duration = Duration::from_secs(5 * 60);

/// The shortest time between two runs of `gcloud` for a connection, except after a rejection
/// (CON-050).
pub const GCLOUD_INTERVAL: Duration = Duration::from_secs(60);

/// The shortest time between two renewals forced by a rejection: the guard against a renewal
/// loop (CON-052).
pub const FORCED_RENEWAL_INTERVAL: Duration = Duration::from_secs(60);

/// How a slot's token is renewed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Renewal {
    /// A service account: a new assertion to the token endpoint.
    TokenEndpoint,
    /// A `gcloud` sign-in: running `gcloud` again, then asking for the token's information.
    Gcloud,
    /// A pasted token: never; the user supplies the next one (CON-028).
    Never,
}

/// Which token a request used: tokens are numbered in the order the slot received them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Generation(u64);

/// One renewal the slot asked for. Its result is reported with it, so that the result of a
/// renewal the slot has since forgotten (after [`TokenSlot::reset`]) is never taken for the
/// result of a later one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ticket(u64);

/// What the caller does next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// Use the token of this generation ([`TokenSlot::token`]).
    Use(Generation),
    /// Use the token of this generation, and start the renewal of this ticket in the
    /// background: it is due.
    UseAndRenew(Generation, Ticket),
    /// Start the renewal of this ticket, wait for it, then ask again.
    Renew(Ticket),
    /// A renewal is running: wait for it to end, then ask again.
    Wait,
    /// `gcloud` may not run again before this time: ask again then.
    WaitUntil(MonotonicTime),
    /// Give the request this error.
    Fail(Error),
}

/// A token a renewal obtained, with the instant it stops being used: for a service account the
/// time the answer arrived plus its lifetime; for `gcloud` the deadline of
/// [`crate::token_info::Expiry::deadline`].
#[derive(Debug)]
pub struct Renewed {
    /// The token.
    pub token: AccessToken,
    /// When it stops being used.
    pub deadline: MonotonicTime,
}

/// Why a renewal obtained no token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenewalFailure {
    /// The credential stopped working, or `gcloud`'s account could not be confirmed: the
    /// connection needs attention (CON-021, CON-053).
    NeedsAttention(Error),
    /// Anything else, such as a wrong clock, a network failure or `gcloud` printing nothing.
    Other(Error),
}

struct Held {
    token: AccessToken,
    generation: Generation,
    /// `None` for a pasted token, whose expiry is learned only from a rejection.
    deadline: Option<MonotonicTime>,
    /// It arrived with less than the margin left, so it is not renewed before it expires.
    short: bool,
}

impl Held {
    fn usable(&self, now: MonotonicTime) -> bool {
        self.deadline.is_none_or(|deadline| now < deadline)
    }

    fn due(&self, now: MonotonicTime) -> bool {
        !self.short
            && self
                .deadline
                .is_some_and(|deadline| now.saturating_add(RENEW_MARGIN) >= deadline)
    }
}

/// The token of one connection and scope set, and what the slot knows about renewing it.
pub struct TokenSlot {
    renewal: Renewal,
    held: Option<Held>,
    next_generation: u64,
    /// The renewal running, if one is.
    renewing: Option<Ticket>,
    next_ticket: u64,
    attention: Option<Error>,
    last_failure: Option<Error>,
    last_gcloud_run: Option<MonotonicTime>,
    last_forced: Option<MonotonicTime>,
}

impl std::fmt::Debug for TokenSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenSlot")
            .field("renewal", &self.renewal)
            .field(
                "held",
                &self
                    .held
                    .as_ref()
                    .map(|held| (held.generation, held.deadline)),
            )
            .field("renewing", &self.renewing)
            .field("attention", &self.attention)
            .finish_non_exhaustive()
    }
}

fn paste_needed() -> Error {
    Error::new(Category::Auth, error_code!("auth.token.paste_needed"))
}

fn rejected_twice() -> Error {
    Error::new(Category::Auth, error_code!("auth.token.rejected_twice"))
}

fn expired_on_arrival() -> Error {
    Error::new(Category::Auth, error_code!("auth.token.expired_on_arrival"))
}

fn within(since: Option<MonotonicTime>, interval: Duration, now: MonotonicTime) -> bool {
    since.is_some_and(|at| now < at.saturating_add(interval))
}

impl TokenSlot {
    /// An empty slot whose tokens are renewed by `renewal`.
    #[must_use]
    pub const fn new(renewal: Renewal) -> Self {
        Self {
            renewal,
            held: None,
            next_generation: 1,
            renewing: None,
            next_ticket: 1,
            attention: None,
            last_failure: None,
            last_gcloud_run: None,
            last_forced: None,
        }
    }

    /// How the slot renews.
    #[must_use]
    pub const fn renewal(&self) -> Renewal {
        self.renewal
    }

    /// The token of `generation`, while it is the one held.
    #[must_use]
    pub fn token(&self, generation: Generation) -> Option<&AccessToken> {
        self.held
            .as_ref()
            .filter(|held| held.generation == generation)
            .map(|held| &held.token)
    }

    /// The error that put the connection in "needs attention", if it is there.
    #[must_use]
    pub const fn needs_attention(&self) -> Option<&Error> {
        self.attention.as_ref()
    }

    /// Whether a renewal is running.
    #[must_use]
    pub const fn is_renewing(&self) -> bool {
        self.renewing.is_some()
    }

    fn may_start(&self, now: MonotonicTime, forced: bool) -> bool {
        match self.renewal {
            Renewal::TokenEndpoint => true,
            Renewal::Gcloud => forced || !within(self.last_gcloud_run, GCLOUD_INTERVAL, now),
            Renewal::Never => false,
        }
    }

    fn start(&mut self, now: MonotonicTime, forced: bool) -> Ticket {
        let ticket = Ticket(self.next_ticket);
        self.next_ticket = self.next_ticket.saturating_add(1);
        self.renewing = Some(ticket);
        if self.renewal == Renewal::Gcloud {
            self.last_gcloud_run = Some(now);
        }
        if forced {
            self.last_forced = Some(now);
        }
        ticket
    }

    fn usable_generation(&self, now: MonotonicTime) -> Option<Generation> {
        self.held
            .as_ref()
            .filter(|held| held.usable(now))
            .map(|held| held.generation)
    }

    /// A request needs a token at `now`.
    pub fn need_token(&mut self, now: MonotonicTime) -> Decision {
        if let Some(error) = &self.attention {
            return Decision::Fail(error.clone());
        }
        if self.renewing.is_some() {
            return self
                .usable_generation(now)
                .map_or(Decision::Wait, Decision::Use);
        }
        if let Some(held) = self.held.as_ref().filter(|held| held.usable(now)) {
            let generation = held.generation;
            if held.due(now) && self.may_start(now, false) {
                let ticket = self.start(now, false);
                return Decision::UseAndRenew(generation, ticket);
            }
            return Decision::Use(generation);
        }
        // No token, or an expired one, which is dropped.
        self.held = None;
        if self.renewal == Renewal::Never {
            return Decision::Fail(paste_needed());
        }
        if !self.may_start(now, false) {
            // `gcloud` ran less than a minute ago: its failure stands until the minute is over.
            if let Some(error) = &self.last_failure {
                return Decision::Fail(error.clone());
            }
            let after = self
                .last_gcloud_run
                .map_or(now, |at| at.saturating_add(GCLOUD_INTERVAL));
            return Decision::WaitUntil(after);
        }
        Decision::Renew(self.start(now, false))
    }

    /// A request that used the token of `generation` was rejected as unauthenticated at `now`;
    /// `retried` says whether that request was already the retry of an earlier rejection.
    pub fn rejected(
        &mut self,
        now: MonotonicTime,
        generation: Generation,
        retried: bool,
    ) -> Decision {
        if let Some(error) = &self.attention {
            return Decision::Fail(error.clone());
        }
        let current = self.held.as_ref().map(|held| held.generation);
        let is_current = current == Some(generation);
        if self.renewal == Renewal::Never {
            if is_current || current.is_none() {
                // The service no longer accepts the pasted token: ask for a new one (CON-028).
                self.held = None;
                self.attention = Some(paste_needed());
                return Decision::Fail(paste_needed());
            }
            // The user pasted a newer token meanwhile.
            return self.need_token(now);
        }
        if retried {
            if is_current {
                self.held = None;
            }
            return Decision::Fail(rejected_twice());
        }
        if !is_current && current.is_some_and(|held| held > generation) {
            // Already replaced: retry with the newer token, or wait for its renewal.
            return self.need_token(now);
        }
        if self.renewing.is_some() {
            self.held = None;
            return Decision::Wait;
        }
        self.held = None;
        if within(self.last_forced, FORCED_RENEWAL_INTERVAL, now) {
            // The token a rejection just brought was rejected too.
            return Decision::Fail(rejected_twice());
        }
        Decision::Renew(self.start(now, true))
    }

    /// The renewal of `ticket` ended at `now` with `result`. The answer is for the requests
    /// that waited: use the new token, or fail with the renewal's error. The result of a renewal
    /// that is no longer the running one is dropped unread, and the requests that waited for it
    /// are told to ask again (an `Auth` error, which is retried once).
    pub fn renewal_finished(
        &mut self,
        now: MonotonicTime,
        ticket: Ticket,
        result: Result<Renewed, RenewalFailure>,
    ) -> Decision {
        if self.renewing != Some(ticket) {
            return Decision::Fail(Error::new(
                Category::Auth,
                error_code!("auth.token.renewal_discarded"),
            ));
        }
        self.renewing = None;
        match result {
            Ok(renewed) if renewed.deadline <= now => {
                // A token already expired would have the waiting requests renew again at once.
                let error = expired_on_arrival();
                self.last_failure = Some(error.clone());
                Decision::Fail(error)
            }
            Ok(renewed) => {
                let generation = Generation(self.next_generation);
                self.next_generation = self.next_generation.saturating_add(1);
                let short = now.saturating_add(RENEW_MARGIN) >= renewed.deadline;
                self.held = Some(Held {
                    token: renewed.token,
                    generation,
                    deadline: Some(renewed.deadline),
                    short,
                });
                self.last_failure = None;
                Decision::Use(generation)
            }
            Err(RenewalFailure::NeedsAttention(error)) => {
                self.held = None;
                self.attention = Some(error.clone());
                Decision::Fail(error)
            }
            Err(RenewalFailure::Other(error)) => {
                self.last_failure = Some(error.clone());
                Decision::Fail(error)
            }
        }
    }

    /// The user pasted a token (CON-026, CON-028). Only a slot that is never renewed takes one;
    /// for any other slot this does nothing and returns `None`.
    pub fn supply(&mut self, token: AccessToken) -> Option<Generation> {
        if self.renewal != Renewal::Never {
            return None;
        }
        let generation = Generation(self.next_generation);
        self.next_generation = self.next_generation.saturating_add(1);
        self.held = Some(Held {
            token,
            generation,
            deadline: None,
            short: false,
        });
        self.attention = None;
        Some(generation)
    }

    /// The user asked to try again, or replaced the credential (CON-101): the token held, the
    /// "needs attention" state and the last failure are dropped. A renewal still running is
    /// forgotten: its result is ignored. The once-a-minute limit of `gcloud` still holds.
    pub fn reset(&mut self) {
        self.held = None;
        self.attention = None;
        self.last_failure = None;
        self.renewing = None;
        self.last_forced = None;
    }
}

/// Every slot, per connection and scope set (CON-050).
pub struct TokenCache<C> {
    slots: HashMap<(C, ScopeSet), TokenSlot>,
}

impl<C> std::fmt::Debug for TokenCache<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenCache")
            .field("slots", &self.slots.len())
            .finish()
    }
}

impl<C> Default for TokenCache<C> {
    fn default() -> Self {
        Self {
            slots: HashMap::new(),
        }
    }
}

impl<C: Clone + Eq + Hash> TokenCache<C> {
    /// An empty cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The slot of `connection` and `scopes`, created empty with `renewal` if there is none.
    pub fn slot(&mut self, connection: &C, scopes: ScopeSet, renewal: Renewal) -> &mut TokenSlot {
        self.slots
            .entry((connection.clone(), scopes))
            .or_insert_with(|| TokenSlot::new(renewal))
    }

    /// The slot of `connection` and `scopes`, if there is one.
    #[must_use]
    pub fn get(&self, connection: &C, scopes: ScopeSet) -> Option<&TokenSlot> {
        self.slots.get(&(connection.clone(), scopes))
    }

    /// Discards every token of `connection` at once (CON-054). They are erased as they drop.
    pub fn remove_connection(&mut self, connection: &C) {
        self.slots.retain(|(owner, _), _| owner != connection);
    }

    /// How many slots the cache holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// Whether the cache holds no slot.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }
}

#[cfg(test)]
mod tests;
