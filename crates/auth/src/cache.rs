//! The token cache as a state machine without I/O (CON-050 to CON-054, CON-027, CON-028).
//!
//! One [`TokenSlot`] holds the token of one connection and scope set. It is told what happens (a
//! request needs a token, a request was rejected as unauthenticated, a renewal ended) together
//! with the time, and answers with what to do next ([`Decision`]). Whoever drives it sends the
//! token request or runs `gcloud` when it says [`Decision::Renew`], and tells it the result.
//!
//! The rules, each with its row:
//!
//! - A token is used only before its deadline, never after, and never longer than
//!   [`MAX_TOKEN_LIFETIME`] after it arrived, whatever lifetime the answer named (CON-050).
//! - It is renewed five minutes before its deadline ([`RENEW_MARGIN`]), in the background while
//!   it is still used. A renewal that returns a token with less than the margin left is used
//!   until it expires or is refused, without renewing it at once again (CON-050).
//! - While a renewal runs, every request that has no usable token waits for it: one renewal is
//!   performed and shared (CON-051).
//! - After a renewal fails for a reason other than the credential being refused, no renewal
//!   starts for [`FAILED_RENEWAL_PAUSE`]: a request that needs the token in that time gets the
//!   same error (CON-051). The user ends the pause by asking for a renewal with a retry action
//!   or the connection test ([`TokenSlot::renewal_requested`]), or by [`TokenSlot::reset`].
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
//!   Tickets and generations are numbered by one counter that the cache owns and every slot of
//!   it shares, so a slot made again for the same connection never repeats an earlier ticket, and
//!   the result of a renewal started before the removal is never taken.

use std::collections::{BTreeMap, HashMap};
use std::hash::Hash;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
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

/// How long after a failed renewal no other starts, unless the user asks for one (CON-051).
pub const FAILED_RENEWAL_PAUSE: Duration = Duration::from_secs(10);

/// The longest a token is treated as usable after it arrived, whatever lifetime an answer names
/// (CON-050). Every lifetime read from an answer is cut to it, and the cache cuts every deadline
/// it is given to it again.
pub const MAX_TOKEN_LIFETIME: Duration = Duration::from_secs(12 * 60 * 60);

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

/// Which token a request used: tokens are numbered in the order they were received, by the
/// counter of the cache the slot belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Generation(u64);

/// One renewal the slot asked for. Its result is reported with it, so that the result of a
/// renewal the slot has since forgotten (after [`TokenSlot::reset`]) is never taken for the
/// result of a later one. Tickets are numbered in the order they were given, so that of two the one
/// that began later is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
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

/// The numbers of tickets and generations: one counter, shared by every slot of a cache, so that
/// no number is ever given twice in it, not even to a slot that was removed and made again.
#[derive(Clone, Default)]
struct Counter(Arc<AtomicU64>);

impl Counter {
    fn next(&self) -> u64 {
        self.0.fetch_add(1, Ordering::SeqCst).saturating_add(1)
    }
}

/// The token of one connection and scope set, and what the slot knows about renewing it.
pub struct TokenSlot {
    renewal: Renewal,
    held: Option<Held>,
    /// The renewal running, if one is.
    renewing: Option<Ticket>,
    counter: Counter,
    attention: Option<Error>,
    /// The renewal whose refusal is `attention`; `None` for a pasted token's rejection.
    refused: Option<Ticket>,
    /// The user asked again since `attention`: it holds no request back until a renewal has ended.
    asked: bool,
    last_failure: Option<Error>,
    /// When `last_failure` happened: no renewal starts within [`FAILED_RENEWAL_PAUSE`] of it.
    last_failed_at: Option<MonotonicTime>,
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
    /// An empty slot whose tokens are renewed by `renewal`, numbering its tickets and generations
    /// by a counter of its own. A slot of a [`TokenCache`] shares the cache's counter instead.
    #[must_use]
    pub fn new(renewal: Renewal) -> Self {
        Self::counted(renewal, Counter::default())
    }

    fn counted(renewal: Renewal, counter: Counter) -> Self {
        Self {
            renewal,
            held: None,
            renewing: None,
            counter,
            attention: None,
            refused: None,
            asked: false,
            last_failure: None,
            last_failed_at: None,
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

    /// The ticket of the renewal running, if one is: what a request told to wait waits for.
    #[must_use]
    pub const fn renewing(&self) -> Option<Ticket> {
        self.renewing
    }

    fn may_start(&self, now: MonotonicTime, forced: bool) -> bool {
        match self.renewal {
            Renewal::TokenEndpoint => true,
            Renewal::Gcloud => forced || !within(self.last_gcloud_run, GCLOUD_INTERVAL, now),
            Renewal::Never => false,
        }
    }

    /// The error of the last failed renewal, while it still stands: within
    /// [`FAILED_RENEWAL_PAUSE`] of it (CON-051).
    fn paused(&self, now: MonotonicTime) -> Option<&Error> {
        self.last_failure
            .as_ref()
            .filter(|_| within(self.last_failed_at, FAILED_RENEWAL_PAUSE, now))
    }

    /// The refusal that holds a request back at `now`, unless the user asked again since. When the
    /// renewal asked for has just failed for another reason, that reason is told instead.
    fn stands(&self, now: MonotonicTime) -> Option<&Error> {
        let refusal = self.attention.as_ref().filter(|_| !self.asked)?;
        Some(self.paused(now).unwrap_or(refusal))
    }

    fn fail_renewal(&mut self, now: MonotonicTime, error: Error) -> Decision {
        self.last_failure = Some(error.clone());
        self.last_failed_at = Some(now);
        Decision::Fail(error)
    }

    fn start(&mut self, now: MonotonicTime, forced: bool) -> Ticket {
        let ticket = Ticket(self.counter.next());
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
        if let Some(error) = self.stands(now) {
            return Decision::Fail(error.clone());
        }
        if self.renewing.is_some() {
            return self
                .usable_generation(now)
                .map_or(Decision::Wait, Decision::Use);
        }
        if let Some(held) = self.held.as_ref().filter(|held| held.usable(now)) {
            let generation = held.generation;
            if held.due(now) && self.paused(now).is_none() && self.may_start(now, false) {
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
        if let Some(error) = self.paused(now) {
            // A renewal failed less than ten seconds ago: its error stands (CON-051).
            return Decision::Fail(error.clone());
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
        if let Some(error) = self.stands(now) {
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
        if let Some(error) = self.paused(now) {
            // A renewal failed less than ten seconds ago: a rejection does not start another
            // (CON-051).
            return Decision::Fail(error.clone());
        }
        Decision::Renew(self.start(now, true))
    }

    /// The user asked for a renewal at `now`, with a retry action or the connection test
    /// (CON-051). It enters the state machine as a rejection does: the pause after a failed
    /// renewal ends, "needs attention" holds no request back, and a renewal starts unless one is
    /// running. The connection still needs attention until a renewal succeeds: only that shows that
    /// the refusal has ended, and a renewal that got no answer says nothing of it (CON-053). The
    /// token held is kept and used meanwhile. `gcloud` still runs at most once a minute (CON-050):
    /// within that minute the answer is to ask again at the time given.
    pub fn renewal_requested(&mut self, now: MonotonicTime) -> Decision {
        self.last_failure = None;
        self.last_failed_at = None;
        if self.renewal == Renewal::Never {
            // A pasted token is never renewed: the user supplies the next one (CON-028).
            return Decision::Fail(paste_needed());
        }
        self.asked = true;
        if self.renewing.is_some() {
            return Decision::Wait;
        }
        if !self.may_start(now, false) {
            let after = self
                .last_gcloud_run
                .map_or(now, |at| at.saturating_add(GCLOUD_INTERVAL));
            return Decision::WaitUntil(after);
        }
        Decision::Renew(self.start(now, false))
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
        self.asked = false;
        match result {
            Ok(renewed) if renewed.deadline <= now => {
                // A token already expired would have the waiting requests renew again at once.
                self.fail_renewal(now, expired_on_arrival())
            }
            Ok(renewed) => {
                let generation = Generation(self.counter.next());
                // CON-050: never longer than twelve hours after it arrived, whatever the answer
                // said.
                let deadline = renewed.deadline.min(now.saturating_add(MAX_TOKEN_LIFETIME));
                let short = now.saturating_add(RENEW_MARGIN) >= deadline;
                self.held = Some(Held {
                    token: renewed.token,
                    generation,
                    deadline: Some(deadline),
                    short,
                });
                self.last_failure = None;
                self.last_failed_at = None;
                self.attention = None;
                self.refused = None;
                Decision::Use(generation)
            }
            Err(RenewalFailure::NeedsAttention(error)) => {
                self.held = None;
                self.attention = Some(error.clone());
                self.refused = Some(ticket);
                self.last_failure = None;
                self.last_failed_at = None;
                Decision::Fail(error)
            }
            Err(RenewalFailure::Other(error)) => self.fail_renewal(now, error),
        }
    }

    /// The user pasted a token (CON-026, CON-028). Only a slot that is never renewed takes one;
    /// for any other slot this does nothing and returns `None`.
    pub fn supply(&mut self, token: AccessToken) -> Option<Generation> {
        if self.renewal != Renewal::Never {
            return None;
        }
        let generation = Generation(self.counter.next());
        self.held = Some(Held {
            token,
            generation,
            deadline: None,
            short: false,
        });
        self.attention = None;
        Some(generation)
    }

    /// The credential was good at `since` or later: a refusal of before no longer stands (CON-053).
    /// Whether one ended.
    fn found_good(&mut self, since: Ticket) -> bool {
        let ends = self.refused.is_some_and(|refused| refused < since);
        if ends {
            self.refused = None;
        }
        ends && self.attention.take().is_some()
    }

    /// The user asked to try again, or replaced the credential (CON-101): the token held, the
    /// "needs attention" state and the last failure are dropped. A renewal still running is
    /// forgotten: its result is ignored. The once-a-minute limit of `gcloud` still holds.
    pub fn reset(&mut self) {
        self.held = None;
        self.attention = None;
        self.last_failure = None;
        self.last_failed_at = None;
        self.renewing = None;
        self.asked = false;
        self.last_forced = None;
    }
}

/// Every slot, per connection and scope set (CON-050), and the one counter that numbers the
/// tickets and generations of all of them (CON-054).
pub struct TokenCache<C> {
    slots: HashMap<(C, ScopeSet), TokenSlot>,
    counter: Counter,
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
            counter: Counter::default(),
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
        let counter = &self.counter;
        self.slots
            .entry((connection.clone(), scopes))
            .or_insert_with(|| TokenSlot::counted(renewal, counter.clone()))
    }

    /// The slot of `connection` and `scopes`, if there is one.
    #[must_use]
    pub fn get(&self, connection: &C, scopes: ScopeSet) -> Option<&TokenSlot> {
        self.slots.get(&(connection.clone(), scopes))
    }

    /// The slot of `connection` and `scopes`, if there is one, to be told what happened.
    pub fn get_mut(&mut self, connection: &C, scopes: ScopeSet) -> Option<&mut TokenSlot> {
        self.slots.get_mut(&(connection.clone(), scopes))
    }

    /// Why slots of `connection` need attention, by their scopes.
    pub(crate) fn attention(&self, connection: &C) -> BTreeMap<ScopeSet, Error> {
        self.slots
            .iter()
            .filter(|((owner, _), _)| owner == connection)
            .filter_map(|((_, scopes), slot)| Some((*scopes, slot.attention.clone()?)))
            .collect()
    }

    /// The number of this moment: every renewal that begins from now on has a later one.
    #[must_use]
    pub fn moment(&self) -> Ticket {
        Ticket(self.counter.next())
    }

    /// The credential of `connection` was good at `since` or later: ends the "needs attention" of
    /// every slot whose renewal was refused before. Whether any ended.
    pub fn found_good(&mut self, connection: &C, since: Ticket) -> bool {
        let mut changed = false;
        for ((owner, _), slot) in &mut self.slots {
            if owner == connection {
                changed |= slot.found_good(since);
            }
        }
        changed
    }

    /// Drops the tokens held for `connection`, so that its next request renews.
    pub fn drop_tokens(&mut self, connection: &C) {
        for ((owner, _), slot) in &mut self.slots {
            if owner == connection {
                slot.held = None;
            }
        }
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
