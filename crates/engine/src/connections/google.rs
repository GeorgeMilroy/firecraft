//! Google sign-in in the engine (CON-080, CON-105, CON-106, CON-129 to CON-135, SEC-005): the
//! ports a sign-in needs, the token source of a signed-in account, the accounts and clients as
//! the interface shows them, and the one decision that waits for the user.
//!
//! - **Ports.** A sign-in needs the loopback listener and the system browser
//!   ([`GooglePorts`], part of [`NetworkPorts`](super::NetworkPorts)); randomness and the clock
//!   come from the store's and the engine's own ports. A program given no [`GooglePorts`] (the
//!   web app) refuses every Google command with [`ARRIVES_LATER`], and its listings are empty.
//! - **Renewal** ([`GoogleSource`]). For each renewal the refresh token and the client secret are
//!   opened from the vault, sent, and dropped, which erases them (CON-135, SEC-005). A renewal
//!   that rotated the refresh token gives its access token only out of the step that stores the
//!   new one, on the condition that the credential is still the one the renewal read, and only
//!   for the store's proof of that write ([`firecraft_auth::google::kept`]). The scopes a request
//!   needs are read from the credential, never assumed: a request whose scopes were not granted
//!   fails with [`SCOPE_NOT_GRANTED`] and sends nothing (CON-105).
//! - **Accounts.** A signed-in account has an entry of its own in the token driver, keyed by its
//!   credential's ID, through which its projects are listed before any of them is a connection
//!   (CON-024, UX-363). The entry is made when first needed and forgotten with the store.
//! - **The waiting decision** ([`Pending`]). A sign-in that ends with an account FireCraft does
//!   not hold, or with a grant that would take scopes away from one it holds, saves nothing: what
//!   it brought is held in memory, in this one place, until the user answers
//!   (`connections.answer_sign_in`), another sign-in begins, the account it asks about is signed
//!   out, the store is closed, or [`DECISION_LIFETIME`] passes, whichever is first. Every way but
//!   keeping drops the refresh token without revoking it (KC-388), and the access token with it.
//!   What the user keeps is written only if it still fits the credentials ([`still_fits`]).

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use firecraft_auth::cache::{Renewal, RenewalFailure, Renewed, Ticket};
use firecraft_auth::google::{
    AccountIdentity, ClientId, ClientSecret, GrantedScopes, OAuthClient, PendingToken,
    RefreshToken, RenewalFailure as GoogleFailure, RenewalStep, SignInGate, SignInService,
    read_renewal_answer, refresh_request,
};
use firecraft_auth::source::{KeepFirst, Obtained, TokenSource};
use firecraft_auth::token_info::CredentialKind;
use firecraft_auth::{Access, ScopeSet};
use firecraft_model::{
    Category, Error, ErrorCode, MonotonicTime, SecretBytes, StaticText, error_code, text,
};
use firecraft_ports::http::limits;
use firecraft_ports::{BoxFuture, Clock, HttpClient, LocalListener, MaybeSend, Opener, shared};
use firecraft_store::records::{
    CredentialRecord, GoogleSignInRecord, OAuthClientRecord, RecordId, Secret,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Net;
use super::view::Shown;
use crate::local::{AsyncLock, Slot};

/// The program has no sign-in ports: Google sign-in arrives on this platform in a later release
/// (CON-001, CON-081).
pub const ARRIVES_LATER: ErrorCode = error_code!("connections.google.arrives_later");
/// No saved OAuth client has the ID given.
pub const NO_SUCH_CLIENT: ErrorCode = error_code!("connections.google.no_such_client");
/// No signed-in account has the ID given.
pub const NO_SUCH_ACCOUNT: ErrorCode = error_code!("connections.google.no_such_account");
/// A client is used by a signed-in account, which must be signed out first (CON-133). The fact
/// `accounts` counts them; `connections.google_client.list` names them.
pub const CLIENT_IN_USE: ErrorCode = error_code!("connections.google_client.in_use");
/// The credential's client is not kept any more, or another client is kept in its place: it must be
/// supplied again (CON-133).
pub const CLIENT_MISSING: ErrorCode = error_code!("connections.google.client_missing");
/// A request needs a scope the account was not granted (CON-105): nothing was sent.
pub const SCOPE_NOT_GRANTED: ErrorCode = error_code!("connections.google.scope_not_granted");
/// The account was signed out while a request or a sign-in needed it.
pub const SIGNED_OUT: ErrorCode = error_code!("connections.google.signed_out");
/// The account is being signed out: Google is asked to end its access, so nothing new can begin to
/// use it (CON-106).
pub const SIGNING_OUT: ErrorCode = error_code!("connections.google.signing_out");
/// The stored refresh token is not of a refresh token's shape: the account signs in again.
pub const REFRESH_TOKEN_UNUSABLE: ErrorCode =
    error_code!("connections.google.refresh_token_unusable");
/// No decision waits under the ID given: it was answered, replaced by another sign-in, ended
/// with the store, or never made.
pub const NO_DECISION: ErrorCode = error_code!("connections.google.no_decision");
/// The decision waited longer than [`DECISION_LIFETIME`]: what the sign-in brought was dropped,
/// and the user signs in again.
pub const DECISION_EXPIRED: ErrorCode = error_code!("connections.google.decision_expired");
/// The answer does not fit the decision: `keep` or `decline` for a new account, `replace` or
/// `keep_held` for a grant that would take scopes away.
pub const ANSWER_INVALID: ErrorCode = error_code!("connections.google.answer_invalid");

/// How long a decision waits for the user's answer: long enough to read what it asks, short
/// enough that a refresh token the user walked away from does not stay in memory for the
/// session. The five minutes of the sign-in itself are not counted.
pub const DECISION_LIFETIME: Duration = Duration::from_secs(10 * 60);

/// The page of the Google Account where the user removes FireCraft's access by hand (KC-387).
pub const MANUAL_REVOCATION_PAGE: &str = MANUAL_PAGE.as_str();

/// [`MANUAL_REVOCATION_PAGE`] as a fact of an error.
pub(crate) const MANUAL_PAGE: StaticText = text!("https://myaccount.google.com/permissions");

/// The next step the interface offers for a Google sign-in that needs attention (CON-130), as
/// the fact `next` of the error.
pub(crate) const NEXT_SIGN_IN_AGAIN: StaticText = text!("sign_in_again");
/// The same, when Google refused the client (CON-133).
pub(crate) const NEXT_SUPPLY_CLIENT: StaticText = text!("supply_client");

/// What a Google sign-in needs of the host besides the network: the loopback listener its
/// answer arrives on (SEC-127) and the system browser (SEC-011). The desktop app and the CLI
/// give the native adapters; the web app gives none.
#[derive(Clone)]
pub struct GooglePorts {
    /// The loopback listener.
    pub listener: Arc<dyn LocalListener>,
    /// The system browser.
    pub opener: Arc<dyn Opener>,
}

impl std::fmt::Debug for GooglePorts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GooglePorts")
    }
}

// ----- the token source ------------------------------------------------------------------------

/// The token source of a Google sign-in, for one connection or for the account's own entry
/// (CON-130, CON-135). It holds no secret: each renewal opens them from the vault.
pub(crate) struct GoogleSource {
    credential: RecordId,
    slot: Arc<AsyncLock<Slot>>,
    http: Arc<dyn HttpClient>,
    clock: Arc<dyn Clock>,
}

impl std::fmt::Debug for GoogleSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GoogleSource")
            .field("credential", &self.credential)
            .finish_non_exhaustive()
    }
}

/// What one renewal opened from the vault.
struct Opened {
    read: firecraft_store::keeping::ReadCredential,
    client: OAuthClient,
    refresh: RefreshToken,
}

fn other(code: ErrorCode) -> RenewalFailure {
    RenewalFailure::Other(Error::new(Category::Auth, code))
}

/// A copy of `bytes` in memory that erases itself.
pub(crate) fn secret_copy(bytes: &[u8]) -> SecretBytes {
    let mut copy = SecretBytes::with_capacity(bytes.len());
    // The capacity is exactly the length, so the copy always fits.
    let _ = copy.extend_within_capacity(bytes);
    copy
}

/// Whether `granted` holds every scope of `scopes` (CON-105).
fn grants(granted: &GrantedScopes, scopes: ScopeSet) -> bool {
    scopes.scopes().iter().all(|scope| granted.has(scope))
}

/// The client of a stored sign-in, as the renewal and the revocation use it (CON-133).
///
/// # Errors
///
/// [`CLIENT_MISSING`] when the client is not kept or cannot be read.
pub(crate) fn client_of(record: &OAuthClientRecord) -> Result<OAuthClient, Error> {
    let missing = || Error::new(Category::Auth, CLIENT_MISSING);
    let id = ClientId::new(&record.client_id).ok_or_else(missing)?;
    let secret =
        ClientSecret::new(secret_copy(record.client_secret.expose())).ok_or_else(missing)?;
    Ok(OAuthClient::new(record.name.clone(), id, secret))
}

/// What a renewal's refusal means for the connections (CON-130): the grant or the client needs
/// the user, with the next step as the fact `next`; anything else may be tried again (CON-051).
/// `error_description` is never read (ARC-051).
pub(crate) fn renewal_failure(failure: &GoogleFailure) -> RenewalFailure {
    let error = failure.to_error();
    match failure {
        GoogleFailure::GrantEnded(_) | GoogleFailure::Refused { .. } => {
            RenewalFailure::NeedsAttention(error.with_fact(text!("next"), NEXT_SIGN_IN_AGAIN))
        }
        GoogleFailure::ClientRefused(_) => {
            RenewalFailure::NeedsAttention(error.with_fact(text!("next"), NEXT_SUPPLY_CLIENT))
        }
        GoogleFailure::Transient { .. } => RenewalFailure::Other(error),
    }
}

impl GoogleSource {
    pub(crate) fn new(
        credential: RecordId,
        slot: Arc<AsyncLock<Slot>>,
        http: Arc<dyn HttpClient>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            credential,
            slot,
            http,
            clock,
        }
    }

    /// Opens the refresh token and the client from the vault, for one renewal of `scopes`.
    async fn open(&self, scopes: ScopeSet) -> Result<Opened, RenewalFailure> {
        let mut slot = self.slot.lock().await;
        let (store, keeper) = slot.keeper().map_err(RenewalFailure::Other)?;
        let Some(read) = keeper
            .credential_as_read(store, &self.credential)
            .await
            .map_err(RenewalFailure::Other)?
        else {
            return Err(other(SIGNED_OUT));
        };
        let CredentialRecord::GoogleSignIn(sign_in) = &read.record else {
            return Err(other(SIGNED_OUT));
        };
        if !grants(&granted_of(sign_in), scopes) {
            return Err(other(SCOPE_NOT_GRANTED));
        }
        let client = match keeper
            .credential(store, &sign_in.client)
            .await
            .map_err(RenewalFailure::Other)?
        {
            // Only the client the refresh token was issued to may renew it (CON-133).
            Some(CredentialRecord::OAuthClient(client))
                if issued_to(sign_in, &client.client_id) =>
            {
                client_of(&client)
            }
            _ => Err(Error::new(Category::Auth, CLIENT_MISSING)),
        }
        .map_err(|error| {
            RenewalFailure::NeedsAttention(error.with_fact(text!("next"), NEXT_SUPPLY_CLIENT))
        })?;
        let refresh = RefreshToken::from_secret(secret_copy(sign_in.refresh_token.expose()))
            .ok_or_else(|| {
                RenewalFailure::NeedsAttention(
                    Error::new(Category::Auth, REFRESH_TOKEN_UNUSABLE)
                        .with_fact(text!("next"), NEXT_SIGN_IN_AGAIN),
                )
            })?;
        Ok(Opened {
            read,
            client,
            refresh,
        })
    }

    async fn request(&self, scopes: ScopeSet) -> Result<Obtained, RenewalFailure> {
        let Opened {
            read,
            client,
            refresh,
        } = self.open(scopes).await?;
        let request = refresh_request(&client, &refresh).map_err(RenewalFailure::Other)?;
        // The request holds its own copy in its body; these are dropped, and erased, now
        // (SEC-005).
        drop(refresh);
        drop(client);
        let response = self
            .http
            .send(request)
            .await
            .map_err(RenewalFailure::Other)?;
        let status = response.status;
        let body = response
            .read_secret(limits::TOKEN_ANSWER)
            .await
            .map_err(RenewalFailure::Other)?;
        let answered = self.clock.monotonic();
        let renewal = read_renewal_answer(status, body.expose())
            .map_err(|failure| renewal_failure(&failure))?;
        drop(body);
        // The scopes an answer lists are what Google granted now (CON-105).
        if renewal
            .granted()
            .is_some_and(|granted| !grants(granted, scopes))
        {
            return Err(other(SCOPE_NOT_GRANTED));
        }
        match renewal.into_step() {
            RenewalStep::Ready(issued) => Ok(Obtained::token(Renewed {
                token: issued.token,
                deadline: answered.saturating_add(issued.lifetime),
            })),
            RenewalStep::StoreFirst(rotated) => {
                let (rotated, pending) = rotated.hand_over();
                Ok(Obtained::KeepFirst(KeepFirst::new(store_first(
                    Arc::clone(&self.slot),
                    self.credential.clone(),
                    read,
                    rotated,
                    pending,
                    answered,
                ))))
            }
        }
    }
}

/// The step of a renewal that rotated the refresh token (CON-135): the new one replaces the
/// stored one on condition that the credential is still the one the renewal read, and only the
/// proof of that write releases the access token. A credential removed or replaced meanwhile is
/// not written back, and the token is dropped.
fn store_first(
    slot: Arc<AsyncLock<Slot>>,
    credential: RecordId,
    read: firecraft_store::keeping::ReadCredential,
    rotated: RefreshToken,
    pending: PendingToken,
    answered: MonotonicTime,
) -> BoxFuture<'static, Result<Renewed, Error>> {
    Box::pin(async move {
        let CredentialRecord::GoogleSignIn(stored) = read.record.duplicate() else {
            return Err(Error::new(Category::Auth, SIGNED_OUT));
        };
        let record = CredentialRecord::GoogleSignIn(GoogleSignInRecord {
            refresh_token: Secret::new(secret_copy(rotated.expose())),
            ..stored
        });
        drop(rotated);
        let mut slot = slot.lock().await;
        let (store, keeper) = slot.keeper()?;
        let written = keeper
            .replace_credential(store, &credential, &read, record)
            .await?;
        drop(slot);
        let issued = pending.stored(written);
        Ok(Renewed {
            token: issued.token,
            deadline: answered.saturating_add(issued.lifetime),
        })
    })
}

impl TokenSource for GoogleSource {
    fn renewal(&self) -> Renewal {
        Renewal::TokenEndpoint
    }

    fn kind(&self) -> CredentialKind {
        CredentialKind::GoogleSignIn
    }

    fn obtain(&self, scopes: ScopeSet) -> BoxFuture<'_, Result<Obtained, RenewalFailure>> {
        Box::pin(self.request(scopes))
    }
}

/// The scopes a stored sign-in was granted.
pub(crate) fn granted_of(record: &GoogleSignInRecord) -> GrantedScopes {
    GrantedScopes::from_stored(record.scopes.iter().map(String::as_str))
}

// ----- the waiting decision and the account entries -------------------------------------------

/// What a decision asks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Asks {
    /// Keep a new account, or decline it (CON-132).
    KeepNew,
    /// Replace the grant of an account held, which would lose these services, or keep the one
    /// held (CON-135).
    ReplaceOrKeep {
        /// The account's credential.
        credential: RecordId,
        /// The services that would lose their scope.
        losing: Vec<SignInService>,
    },
}

/// What a sign-in brought, waiting for the user's answer. Nothing of it is stored; dropping it
/// erases the refresh token and the access token.
pub(crate) struct Pending {
    pub(crate) id: RecordId,
    pub(crate) asks: Asks,
    pub(crate) client: RecordId,
    pub(crate) client_name: String,
    /// The client's client ID, kept with the account (CON-133).
    pub(crate) client_id: String,
    pub(crate) account: AccountIdentity,
    pub(crate) granted: GrantedScopes,
    pub(crate) refresh: RefreshToken,
    pub(crate) access: PendingToken,
    pub(crate) until: MonotonicTime,
}

impl std::fmt::Debug for Pending {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pending")
            .field("id", &self.id)
            .field("asks", &self.asks)
            .finish_non_exhaustive()
    }
}

impl Pending {
    /// Whether the question still fits `credentials`, those kept now.
    pub(crate) fn still_asks(&self, credentials: &[CredentialRecord]) -> bool {
        let replaces = match &self.asks {
            Asks::KeepNew => None,
            Asks::ReplaceOrKeep { credential, .. } => Some(credential),
        };
        let account = Signed {
            client: &self.client,
            client_id: &self.client_id,
            sub: self.account.sub().stored_form(),
        };
        still_fits(credentials, replaces, account).is_ok()
    }
}

/// Who signed in, and with which client.
#[derive(Clone, Copy)]
pub(crate) struct Signed<'a> {
    /// The client's record.
    pub(crate) client: &'a RecordId,
    /// Its client ID.
    pub(crate) client_id: &'a str,
    /// The account's `sub`.
    pub(crate) sub: &'a str,
}

/// Refuses what a sign-in brought when it no longer fits `credentials`, those kept now: the client
/// it used must still be there, and the account it replaces the grant of (`replaces`) must still be
/// held with that client, or a new account still not held (CON-106, CON-132, CON-133, CON-135). A
/// caller that writes afterwards holds the store from the reading of `credentials` to the write.
///
/// # Errors
///
/// [`SIGNED_OUT`], [`CLIENT_MISSING`], or [`NO_DECISION`] for a new account that is held by now.
pub(crate) fn still_fits(
    credentials: &[CredentialRecord],
    replaces: Option<&RecordId>,
    account: Signed<'_>,
) -> Result<(), Error> {
    let is_it = |sign_in: &&GoogleSignInRecord| {
        sign_in.client == *account.client && sign_in.sub == account.sub
    };
    let held = match replaces {
        Some(id) => Some(
            sign_in_of(credentials, id)
                .filter(is_it)
                .ok_or_else(|| Error::new(Category::Auth, SIGNED_OUT))?,
        ),
        None => None,
    };
    let client_stands = client_record_of(credentials, account.client)
        .is_some_and(|client| client.client_id == account.client_id)
        && held.is_none_or(|held| issued_to(held, account.client_id));
    if !client_stands {
        return Err(Error::new(Category::Auth, CLIENT_MISSING));
    }
    let known = credentials
        .iter()
        .any(|kept| matches!(kept, CredentialRecord::GoogleSignIn(sign_in) if is_it(&sign_in)));
    if replaces.is_none() && known {
        return Err(Error::new(Category::NotFound, NO_DECISION));
    }
    Ok(())
}

#[derive(Default)]
struct State {
    /// The accounts that have an entry of their own in the driver.
    attached: BTreeSet<RecordId>,
    /// The one decision that waits, if any.
    pending: Option<Pending>,
    /// The last decision whose time passed, so that a late answer is told why it is gone.
    expired: Option<RecordId>,
    /// The last decision whose account was signed out, so that an answer is told so.
    signed_out: Option<RecordId>,
    /// Every account that was signed out since the program started, by credential, whose ID is never
    /// used again: a question about one, made just before its sign-out, does not begin to wait.
    gone: BTreeSet<RecordId>,
    /// The accounts whose sign-out runs, by credential.
    signing_out: BTreeSet<RecordId>,
}

impl State {
    /// Whether `pending` asks about an account that was signed out. It is then remembered as ended
    /// by that.
    fn is_over(&mut self, pending: &Pending) -> bool {
        let over = matches!(&pending.asks, Asks::ReplaceOrKeep { credential, .. } if self.gone.contains(credential));
        if over {
            self.signed_out = Some(pending.id.clone());
        }
        over
    }
}

/// While it is held, the account's sign-out runs, and nothing new can begin to use its credential.
/// It ends however the sign-out does, also when that is cancelled.
pub(crate) struct SigningOut {
    google: Arc<Google>,
    credential: RecordId,
}

impl Drop for SigningOut {
    fn drop(&mut self) {
        self.google.lock().signing_out.remove(&self.credential);
    }
}

/// The engine's Google sign-in state outside the store: the gate that lets one sign-in wait at
/// a time (CON-080), the decision that waits, and which accounts have a driver entry.
#[derive(Default)]
pub(crate) struct Google {
    pub(crate) gate: SignInGate,
    state: Mutex<State>,
}

impl Google {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Holds `pending` until it is answered; a decision that waited before is dropped
    /// (declined, without revoking).
    ///
    /// # Errors
    ///
    /// [`SIGNED_OUT`], and `pending` is dropped, when it asks about an account that was signed out
    /// since the sign-in read which accounts are held (CON-106).
    pub(crate) fn hold(&self, pending: Pending) -> Result<(), Error> {
        let mut state = self.lock();
        if state.is_over(&pending) {
            return Err(Error::new(Category::Auth, SIGNED_OUT));
        }
        let earlier = state.pending.replace(pending);
        drop(state);
        drop(earlier);
        Ok(())
    }

    /// Drops the decision `id`, whose time has passed, if it still waits. One that is being
    /// answered now is not put back afterwards.
    pub(crate) fn expire(&self, id: &RecordId) {
        let mut state = self.lock();
        let gone = state.pending.take_if(|pending| pending.id == *id);
        state.expired = Some(id.clone());
        drop(state);
        drop(gone);
    }

    /// Whether a decision waits.
    #[cfg(test)]
    pub(crate) fn waits(&self) -> bool {
        self.lock().pending.is_some()
    }

    /// Marks the account `credential` as being signed out. Called with the store held, as the
    /// writes that [`Google::may_use`] judges are.
    ///
    /// # Errors
    ///
    /// [`SIGNING_OUT`] when it is being signed out already.
    pub(crate) fn begin_sign_out(
        self: &Arc<Self>,
        credential: &RecordId,
    ) -> Result<SigningOut, Error> {
        if !self.lock().signing_out.insert(credential.clone()) {
            return Err(Error::new(Category::Conflict, SIGNING_OUT));
        }
        Ok(SigningOut {
            google: Arc::clone(self),
            credential: credential.clone(),
        })
    }

    /// Refuses a connection or a sign-in that would begin to use `credential` while its account is
    /// being signed out (CON-106).
    ///
    /// # Errors
    ///
    /// [`SIGNING_OUT`].
    pub(crate) fn may_use(&self, credential: Option<&RecordId>) -> Result<(), Error> {
        if credential.is_some_and(|id| self.lock().signing_out.contains(id)) {
            return Err(Error::new(Category::Conflict, SIGNING_OUT));
        }
        Ok(())
    }

    /// Drops the decision that waits, if any.
    pub(crate) fn end_decision(&self) {
        drop(self.withdraw());
    }

    /// Drops the decision that asks about the account `credential`, which was signed out, if one
    /// waits: its tokens are erased, and an answer is refused with [`SIGNED_OUT`] (CON-106). One that
    /// would begin to wait, or go on, after this is dropped as well.
    pub(crate) fn end_decision_about(&self, credential: &RecordId) {
        let mut state = self.lock();
        state.gone.insert(credential.clone());
        let gone = state.pending.take_if(|pending| {
            matches!(&pending.asks, Asks::ReplaceOrKeep { credential: asked, .. } if asked == credential)
        });
        if let Some(gone) = &gone {
            state.signed_out = Some(gone.id.clone());
        }
        drop(state);
        drop(gone);
    }

    /// Takes the decision that waits, if any, without an answer.
    pub(crate) fn withdraw(&self) -> Option<Pending> {
        self.lock().pending.take()
    }

    /// Takes the decision `id` for its answer.
    ///
    /// # Errors
    ///
    /// [`NO_DECISION`] when none waits under `id`; [`SIGNED_OUT`] when the account it asks about
    /// was signed out; [`DECISION_EXPIRED`] when it waited past `until`, and it is dropped.
    pub(crate) fn take(&self, id: &RecordId, now: MonotonicTime) -> Result<Pending, Error> {
        let mut state = self.lock();
        if state.signed_out.as_ref() == Some(id) {
            return Err(Error::new(Category::Auth, SIGNED_OUT));
        }
        if state.expired.as_ref() == Some(id) {
            return Err(Error::new(Category::InvalidInput, DECISION_EXPIRED));
        }
        if state
            .pending
            .as_ref()
            .is_none_or(|pending| pending.id != *id)
        {
            return Err(Error::new(Category::NotFound, NO_DECISION));
        }
        let Some(pending) = state.pending.take() else {
            return Err(Error::new(Category::NotFound, NO_DECISION));
        };
        drop(state);
        if now > pending.until {
            return Err(Error::new(Category::InvalidInput, DECISION_EXPIRED));
        }
        Ok(pending)
    }

    /// Puts back a decision taken with an answer that does not fit it.
    pub(crate) fn put_back(&self, pending: Pending) {
        let mut state = self.lock();
        if state.is_over(&pending) {
            return;
        }
        let ended = |id: &Option<RecordId>| id.as_ref() == Some(&pending.id);
        if state.pending.is_none() && !ended(&state.expired) && !ended(&state.signed_out) {
            state.pending = Some(pending);
        }
    }

    /// Whether the account `id` has its driver entry.
    pub(crate) fn is_attached(&self, id: &RecordId) -> bool {
        self.lock().attached.contains(id)
    }

    fn mark_attached(&self, id: RecordId) {
        self.lock().attached.insert(id);
    }

    fn unmark(&self, id: &RecordId) -> bool {
        self.lock().attached.remove(id)
    }

    /// The accounts that have an entry of their own.
    pub(super) fn attached(&self) -> BTreeSet<RecordId> {
        self.lock().attached.clone()
    }

    fn take_attached(&self) -> BTreeSet<RecordId> {
        std::mem::take(&mut self.lock().attached)
    }
}

/// The sources that an account and its connections had at a moment ([`Net::account_sources`]).
pub(crate) struct AccountSources {
    /// The moment.
    began: Ticket,
    sources: Vec<(RecordId, Arc<dyn TokenSource>)>,
}

impl Net {
    /// Holds `pending` until it is answered, and no longer than [`DECISION_LIFETIME`]: then its
    /// tokens are erased, answered or not (CON-132).
    ///
    /// # Errors
    ///
    /// That of [`Google::hold`].
    pub(crate) fn hold_google(&self, pending: Pending) -> Result<(), Error> {
        let id = pending.id.clone();
        self.google.hold(pending)?;
        let google = Arc::downgrade(&self.google);
        self.after_decision_time(move || {
            if let Some(google) = google.upgrade() {
                google.expire(&id);
            }
        });
        Ok(())
    }

    /// Runs `end` once a decision that begins to wait now has waited its time. `end` must not keep
    /// the engine's state alive until then.
    pub(super) fn after_decision_time(&self, end: impl FnOnce() + MaybeSend + 'static) {
        let sleep = self.clock.sleep(DECISION_LIFETIME);
        let task: BoxFuture<'static, ()> = Box::pin(async move {
            sleep.await;
            end();
        });
        // Without the task, the time is still judged when the decision is answered.
        let _ = self.spawner.spawn(task);
    }

    /// The source of the Google sign-in `credential`, when the program can reach Google.
    pub(crate) fn google_source(&self, credential: &RecordId) -> Option<GoogleSource> {
        let network = self.network.as_ref()?;
        let slot = self.slot.as_ref()?;
        Some(GoogleSource::new(
            credential.clone(),
            Arc::clone(slot),
            Arc::clone(&network.http),
            Arc::clone(&self.clock),
        ))
    }

    /// Gives the account `credential` its entry in the driver, if it has none (UX-363).
    pub(crate) fn attach_account(&self, credential: &RecordId) -> bool {
        if self.google.is_attached(credential) {
            return true;
        }
        let Some(source) = self.google_source(credential) else {
            return false;
        };
        self.driver.add(credential.clone(), shared(source));
        self.google.mark_attached(credential.clone());
        true
    }

    /// The sources that the account `credential` and its `connections` have now, for
    /// [`Net::account_told`]. The account gets its own entry, if it has none.
    pub(crate) fn account_sources(
        &self,
        credential: &RecordId,
        connections: Vec<RecordId>,
    ) -> AccountSources {
        self.attach_account(credential);
        let sources = std::iter::once(credential.clone())
            .chain(connections)
            .filter_map(|id| {
                let source = self.driver.source(&id)?;
                Some((id, source))
            })
            .collect();
        AccountSources {
            began: self.driver.moment(),
            sources,
        }
    }

    /// Whether Google gave a token to the entry `id` since `sources` were taken: the grant and the
    /// client of its account are good.
    pub(crate) fn renewed_since(&self, id: &RecordId, sources: &AccountSources) -> bool {
        self.driver.renewed_since(id, sources.began)
    }

    /// What began when `sources` were taken found out that the account is refused, or that it is
    /// good: its own entry and those of its connections say so from now on, unless what began later
    /// has spoken (CON-130). One that has another source than in `sources` is left as it is: the
    /// account signed in again or its client was supplied meanwhile.
    pub(crate) fn account_told(&self, sources: &AccountSources, told: Result<(), &Error>) {
        for (id, source) in &sources.sources {
            self.driver.told(id, source, sources.began, told);
        }
    }

    /// Gives the account `credential` a new entry, with an empty cache, if it has one: after a
    /// sign-in again or a new grant, its earlier state ends (CON-130).
    pub(crate) fn renew_account(&self, credential: &RecordId) {
        if self.google.unmark(credential) {
            self.driver.remove(credential);
            self.attach_account(credential);
        }
    }

    /// Forgets the account `credential`'s entry: its tokens are discarded at once (CON-054).
    pub(crate) fn detach_account(&self, credential: &RecordId) {
        if self.google.unmark(credential) {
            self.driver.remove(credential);
        }
    }

    /// Forgets every account entry and the decision that waits, as the store closes.
    pub(crate) fn forget_google(&self) {
        for credential in self.google.take_attached() {
            self.driver.remove(&credential);
        }
        self.google.end_decision();
    }
}

// ----- what the interface shows ----------------------------------------------------------------

/// A service a Google sign-in can be granted (CON-105).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ServiceName {
    /// The listing of the account's projects: always asked for.
    Projects,
    /// Cloud Firestore.
    Firestore,
    /// Authentication.
    Authentication,
    /// Realtime Database: the instance listing.
    RealtimeDatabaseInstances,
    /// Cloud Storage: the buckets linked to Firebase.
    StorageBuckets,
}

impl ServiceName {
    /// Every service M1 offers, in the order the services step lists them.
    pub const ALL: [Self; 5] = [
        Self::Projects,
        Self::Firestore,
        Self::Authentication,
        Self::RealtimeDatabaseInstances,
        Self::StorageBuckets,
    ];

    /// The scopes a sign-in asks for this service, as Google names them, from the engine's scope
    /// table (CON-105, spec 005 section 4): what the services step shows before the browser
    /// opens.
    #[must_use]
    pub fn scopes(self) -> &'static [&'static str] {
        SignInService::from(self).scopes()
    }
}

impl From<SignInService> for ServiceName {
    fn from(service: SignInService) -> Self {
        match service {
            SignInService::Projects => Self::Projects,
            SignInService::Firestore => Self::Firestore,
            SignInService::Authentication => Self::Authentication,
            SignInService::RealtimeDatabaseInstances => Self::RealtimeDatabaseInstances,
            SignInService::StorageBuckets => Self::StorageBuckets,
        }
    }
}

impl From<ServiceName> for SignInService {
    fn from(service: ServiceName) -> Self {
        match service {
            ServiceName::Projects => Self::Projects,
            ServiceName::Firestore => Self::Firestore,
            ServiceName::Authentication => Self::Authentication,
            ServiceName::RealtimeDatabaseInstances => Self::RealtimeDatabaseInstances,
            ServiceName::StorageBuckets => Self::StorageBuckets,
        }
    }
}

/// Whether a service's scope was granted (CON-105).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ServiceGrant {
    /// The service.
    pub service: ServiceName,
    /// Whether every scope it needs was granted.
    pub granted: bool,
    /// The scopes it needs, as Google names them ([`ServiceName::scopes`]).
    pub scopes: &'static [&'static str],
}

/// Each service M1 offers, with whether `granted` covers it.
pub(crate) fn services_of(granted: &GrantedScopes) -> Vec<ServiceGrant> {
    granted
        .by_service()
        .into_iter()
        .map(|(service, granted)| ServiceGrant {
            service: service.into(),
            granted,
            scopes: service.scopes(),
        })
        .collect()
}

/// An account, as a client's listing names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AccountRef {
    /// The account's credential ID.
    pub id: String,
    /// Its address, cleaned (SEC-128); `None` when Google named none.
    pub address: Option<Shown>,
}

/// A saved OAuth client (CON-129, CON-133). The secret is never part of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ClientView {
    /// Its ID in the store.
    pub id: String,
    /// The name the user gave it.
    pub name: String,
    /// The client ID in full, as the screen shows it before a client is saved (CON-129).
    pub client_id: String,
    /// The start of the client ID up to the first `.`, which the chooser shows beside the name
    /// (CON-133).
    pub chooser_label: String,
    /// The signed-in accounts that use it: a client is not replaced or removed while there is
    /// one (CON-133).
    pub accounts: Vec<AccountRef>,
}

/// The address of a stored sign-in, cleaned; `None` when it is empty.
pub(crate) fn address_of(record: &GoogleSignInRecord) -> Option<Shown> {
    (!record.email.is_empty()).then(|| Shown::of(&record.email))
}

/// The view of `client`, with the accounts among `credentials` that use it.
pub(crate) fn client_view(
    client: &OAuthClientRecord,
    credentials: &[CredentialRecord],
) -> ClientView {
    let chooser_label = ClientId::new(&client.client_id).map_or_else(
        || client.client_id.clone(),
        |id| id.chooser_label().to_owned(),
    );
    ClientView {
        id: client.id.as_str().to_owned(),
        name: client.name.clone(),
        client_id: client.client_id.clone(),
        chooser_label,
        accounts: credentials
            .iter()
            .filter_map(|credential| match credential {
                CredentialRecord::GoogleSignIn(sign_in) if sign_in.client == client.id => {
                    Some(AccountRef {
                        id: sign_in.id.as_str().to_owned(),
                        address: address_of(sign_in),
                    })
                }
                _ => None,
            })
            .collect(),
    }
}

/// An account's state (CON-130, CON-105, UX-363).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AccountState {
    /// Nothing is known against it.
    Ready,
    /// Google refused its renewal, or its client is gone (CON-130, CON-133).
    NeedsAttention {
        /// The error's category.
        category: &'static str,
        /// The error's code, such as `auth.google.renewal.grant_ended`.
        code: &'static str,
        /// The action to offer: `sign_in_again` or `supply_client`.
        next: Option<&'static str>,
    },
}

/// The client of an account, as Home shows it (CON-132).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ClientOfAccount {
    /// Its ID in the store.
    pub id: String,
    /// Its name; `None` when the client is not kept any more (CON-133).
    pub name: Option<String>,
}

/// A signed-in Google account, as Home shows it (CON-132, UX-363).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AccountView {
    /// The ID of its credential: how the Google commands name the account.
    pub id: String,
    /// Its address, cleaned (SEC-128).
    pub address: Option<Shown>,
    /// Its OAuth client.
    pub client: ClientOfAccount,
    /// Each service M1 offers, with whether its scope was granted (CON-105).
    pub services: Vec<ServiceGrant>,
    /// Whether its projects can be listed: `firebase.readonly` was granted (CON-105).
    pub lists_projects: bool,
    /// Its state.
    pub state: AccountState,
    /// The connections that use it.
    pub connections: Vec<String>,
    /// The other credentials FireCraft holds for the same account, with other clients: signing
    /// this one out ends them too when their client belongs to the same Google Cloud project
    /// (CON-106, KC-388).
    pub other_credentials: Vec<String>,
}

/// The value of the fact `next` of `error`, if it names one of the two steps.
pub(crate) fn next_of(error: &Error) -> Option<&'static str> {
    error.fact("next").and_then(|value| value.as_text())
}

/// The error that puts the account `credential` into "needs attention", from its own entry or
/// any of its `connections`, each asked for the scopes that its own requests use: those of a
/// read-only connection can be others (CON-013).
pub(crate) fn attention_of(
    net: &Net,
    credential: &RecordId,
    connections: &[RecordId],
) -> Option<Error> {
    let of_connection = |id: &RecordId| {
        let marks = net.marks.get(id.as_str());
        let access = if marks.is_some_and(|marks| marks.read_only) {
            Access::ReadOnly
        } else {
            Access::ReadWrite
        };
        net.needs_attention(id, access)
    };
    net.needs_attention(credential, Access::ReadWrite)
        .or_else(|| connections.iter().find_map(of_connection))
}

/// The view of the account `sign_in`, among `credentials`, with `connections` and `net`'s state.
pub(crate) fn account_view(
    sign_in: &GoogleSignInRecord,
    credentials: &[CredentialRecord],
    connections: Vec<RecordId>,
    net: &Net,
) -> AccountView {
    let granted = granted_of(sign_in);
    let client = client_of_account(credentials, sign_in).map(|client| client.name.clone());
    let state = match attention_of(net, &sign_in.id, &connections) {
        Some(error) => AccountState::NeedsAttention {
            category: error.category().as_str(),
            code: error.code().as_str(),
            next: next_of(&error),
        },
        None if client.is_none() => AccountState::NeedsAttention {
            category: Category::Auth.as_str(),
            code: CLIENT_MISSING.as_str(),
            next: Some(NEXT_SUPPLY_CLIENT.as_str()),
        },
        None => AccountState::Ready,
    };
    let other_credentials = credentials
        .iter()
        .filter_map(|credential| match credential {
            CredentialRecord::GoogleSignIn(other)
                if other.id != sign_in.id && other.sub == sign_in.sub =>
            {
                Some(other.id.as_str().to_owned())
            }
            _ => None,
        })
        .collect();
    AccountView {
        id: sign_in.id.as_str().to_owned(),
        address: address_of(sign_in),
        client: ClientOfAccount {
            id: sign_in.client.as_str().to_owned(),
            name: client,
        },
        services: services_of(&granted),
        lists_projects: granted.lists_projects(),
        state,
        connections: connections
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect(),
        other_credentials,
    }
}

/// The Google sign-in `id` among `credentials`.
pub(crate) fn sign_in_of<'a>(
    credentials: &'a [CredentialRecord],
    id: &RecordId,
) -> Option<&'a GoogleSignInRecord> {
    credentials.iter().find_map(|credential| match credential {
        CredentialRecord::GoogleSignIn(sign_in) if sign_in.id == *id => Some(sign_in),
        _ => None,
    })
}

/// The OAuth client `id` among `credentials`.
pub(crate) fn client_record_of<'a>(
    credentials: &'a [CredentialRecord],
    id: &RecordId,
) -> Option<&'a OAuthClientRecord> {
    credentials.iter().find_map(|credential| match credential {
        CredentialRecord::OAuthClient(client) if client.id == *id => Some(client),
        _ => None,
    })
}

/// Whether `sign_in` was issued to the client with `client_id`. A record written before the client
/// ID was kept does not say, and is taken to be.
fn issued_to(sign_in: &GoogleSignInRecord, client_id: &str) -> bool {
    sign_in.client_id.is_empty() || sign_in.client_id == client_id
}

/// The client that `sign_in` was issued to, if it is still kept (CON-133).
pub(crate) fn client_of_account<'a>(
    credentials: &'a [CredentialRecord],
    sign_in: &GoogleSignInRecord,
) -> Option<&'a OAuthClientRecord> {
    client_record_of(credentials, &sign_in.client)
        .filter(|client| issued_to(sign_in, &client.client_id))
}

#[cfg(test)]
mod tests;
