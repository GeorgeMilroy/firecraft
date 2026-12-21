//! Where a connection's access tokens come from (CON-011, CON-021, CON-026, CON-135).
//!
//! A [`TokenSource`] obtains one token for a scope set and nothing else: it does not cache, wait,
//! retry or renew. The [`crate::driver::TokenDriver`] around the cache does all of that, the
//! same way for every source, and does not know which kind of source it drives:
//!
//! - [`ServiceAccountSource`]: a signed assertion to the token endpoint (CON-011, KC-001);
//! - [`GcloudSource`]: `gcloud` run through the `Process` port, then the token-information call
//!   (CON-021);
//! - [`PastedSource`]: a token the user pasted, which is never renewed and never sent anywhere
//!   to be inspected (CON-027, CON-028);
//! - a Google sign-in (CON-080, CON-130, CON-135), built by its own package: it renews with the
//!   refresh token, and when an answer carries a new refresh token it hands that back as
//!   [`Obtained::keep_first`], which the driver stores before it hands the access token out.
//!
//! What a source must supply, whatever its kind: the [`Renewal`] of its cache slot, the
//! [`CredentialKind`] of its tokens, whether it asks for scopes, the account its tokens belong
//! to where it learned one, and for each call of [`TokenSource::obtain`] either a token with the
//! instant it stops being used, or one classified failure: [`RenewalFailure::NeedsAttention`]
//! when the credential stopped working (CON-053), [`RenewalFailure::Other`] for anything that may
//! be tried again (CON-051).

use std::sync::{Arc, Mutex, PoisonError};

use firecraft_model::{Category, Error, error_code};
use firecraft_ports::http::limits;
use firecraft_ports::{BoxFuture, Clock, HttpClient, MaybeSend, MaybeSync, Process, Signer};

use crate::assertion::sign_assertion;
use crate::cache::{Renewal, RenewalFailure, Renewed};
use crate::gcloud::run::{ConfirmedLocation, print_token};
use crate::key_file::ServiceAccountKey;
use crate::scopes::ScopeSet;
use crate::token_answer::read_token_answer;
use crate::token_info::{Account, CredentialKind, Principal, TokenCheck, check_token};

pub mod unsettled;

/// A token that waits for something to be stored first, such as the new refresh token of a
/// Google sign-in's renewal (CON-135): a future that stores it and only then gives the token. The
/// token is inside the step, so the driver cannot reach it before the step has run; a Google
/// sign-in's step gives it only for the store's proof of the write
/// ([`crate::google::kept`]).
///
/// The rule every step keeps: it writes only on the condition that the record it replaces is
/// still the one its source read, as one atomic write of the store
/// (`firecraft_store::keeping::Keeper::replace_credential`, the batch precondition of the
/// `KvStore` port). A step that finds another record, or none, writes nothing, drops the token
/// and fails. The driver does not run a step whose connection was removed or given another
/// source, but it cannot hold its lock while the step awaits the store, so a removal or sign-out
/// may still land in between: only the step's condition keeps the credential from being written
/// back (CON-054, SEC-007).
pub struct KeepFirst(BoxFuture<'static, Result<Renewed, Error>>);

impl KeepFirst {
    /// The step that stores what came with the token, then gives the token.
    #[must_use]
    pub fn new(store: BoxFuture<'static, Result<Renewed, Error>>) -> Self {
        Self(store)
    }

    /// Runs the step.
    ///
    /// # Errors
    ///
    /// The store's error: the token is then dropped unused.
    pub async fn run(self) -> Result<Renewed, Error> {
        self.0.await
    }
}

impl std::fmt::Debug for KeepFirst {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KeepFirst(<step>)")
    }
}

/// What a source obtained.
#[derive(Debug)]
pub enum Obtained {
    /// A token, with the instant it stops being used, and nothing to store first.
    Token(Renewed),
    /// A token that comes out of the step that stores what came with it (CON-135).
    KeepFirst(KeepFirst),
}

impl Obtained {
    /// A token with nothing to store first.
    #[must_use]
    pub const fn token(renewed: Renewed) -> Self {
        Self::Token(renewed)
    }
}

/// Where the tokens of one connection come from.
pub trait TokenSource: MaybeSend + MaybeSync {
    /// How the cache slot of these tokens renews them.
    fn renewal(&self) -> Renewal;

    /// The kind of credential, for what a request carries with its token (CON-023, CON-029).
    fn kind(&self) -> CredentialKind;

    /// The account the tokens belong to, as far as the source has learned it (CON-021). Only a
    /// `gcloud` source learns one; the others answer [`Account::Unknown`], which is not read for
    /// them.
    fn account(&self) -> Account {
        Account::Unknown
    }

    /// Obtains one token for `scopes`. A source that asks for no scope ([`asks_for_scopes`]) is
    /// called with [`ScopeSet::NONE`].
    fn obtain(&self, scopes: ScopeSet) -> BoxFuture<'_, Result<Obtained, RenewalFailure>>;
}

/// Whether tokens of `kind` are requested per scope set (CON-013, CON-105). A `gcloud` or pasted
/// token carries the scopes of the user's own sign-in, and is cached under [`ScopeSet::NONE`]
/// whatever scopes a request names (spec 005 section 4).
#[must_use]
pub const fn asks_for_scopes(kind: CredentialKind) -> bool {
    matches!(
        kind,
        CredentialKind::ServiceAccountKey | CredentialKind::GoogleSignIn
    )
}

/// The tokens of a service account key: a signed assertion, `POST`ed to the constant token
/// endpoint, and its answer read under the limit of SEC-061 and classified (CON-011, CON-015,
/// CON-053, KC-001).
pub struct ServiceAccountSource {
    key: ServiceAccountKey,
    signer: Arc<dyn Signer>,
    clock: Arc<dyn Clock>,
    http: Arc<dyn HttpClient>,
}

impl std::fmt::Debug for ServiceAccountSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServiceAccountSource")
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

impl ServiceAccountSource {
    /// The source of `key`, signing with `signer` and asking through `http`.
    #[must_use]
    pub fn new(
        key: ServiceAccountKey,
        signer: Arc<dyn Signer>,
        clock: Arc<dyn Clock>,
        http: Arc<dyn HttpClient>,
    ) -> Self {
        Self {
            key,
            signer,
            clock,
            http,
        }
    }

    async fn request(&self, scopes: ScopeSet) -> Result<Obtained, RenewalFailure> {
        let assertion = sign_assertion(&*self.signer, &*self.clock, &self.key, scopes)
            .await
            .map_err(signing_failure)?;
        let request = assertion.token_request().map_err(RenewalFailure::Other)?;
        // The request holds its own copy of the assertion; this one is erased now.
        drop(assertion);
        let response = self
            .http
            .send(request)
            .await
            .map_err(RenewalFailure::Other)?;
        let status = response.status;
        let date = unsettled::server_date(&response);
        let body = response
            .read_secret(limits::TOKEN_ANSWER)
            .await
            .map_err(RenewalFailure::Other)?;
        let device_now = self.clock.now_utc();
        let answered = self.clock.monotonic();
        match read_token_answer(status, body.expose(), date.as_deref(), device_now) {
            Ok(issued) => Ok(Obtained::token(Renewed {
                token: issued.token,
                deadline: answered.saturating_add(issued.lifetime),
            })),
            Err(failure) if failure.needs_attention() => {
                Err(RenewalFailure::NeedsAttention(failure.to_error()))
            }
            Err(failure) => Err(RenewalFailure::Other(failure.to_error())),
        }
    }
}

/// How a failure to sign the assertion is classified. A key the signer no longer holds (the web
/// app was loaded again, or the key was released) will not sign however often it is tried: the
/// connection needs its credential again (SEC-076, CON-127). Anything else may be tried again.
fn signing_failure(error: Error) -> RenewalFailure {
    if error.code() == firecraft_ports::KEY_NOT_HELD {
        RenewalFailure::NeedsAttention(error)
    } else {
        RenewalFailure::Other(error)
    }
}

impl TokenSource for ServiceAccountSource {
    fn renewal(&self) -> Renewal {
        Renewal::TokenEndpoint
    }

    fn kind(&self) -> CredentialKind {
        CredentialKind::ServiceAccountKey
    }

    fn obtain(&self, scopes: ScopeSet) -> BoxFuture<'_, Result<Obtained, RenewalFailure>> {
        Box::pin(self.request(scopes))
    }
}

/// A pasted token's source (CON-026 to CON-028): it never obtains one. The token reaches the
/// cache only from the user, through [`crate::driver::TokenDriver::supply_pasted`], and is never
/// sent anywhere to be inspected, token information included.
#[derive(Clone, Copy, Debug, Default)]
pub struct PastedSource;

/// A pasted token cannot be renewed: the user supplies the next one (CON-028).
pub const PASTE_NEEDED: firecraft_model::ErrorCode = error_code!("auth.token.paste_needed");

impl TokenSource for PastedSource {
    fn renewal(&self) -> Renewal {
        Renewal::Never
    }

    fn kind(&self) -> CredentialKind {
        CredentialKind::PastedToken
    }

    fn obtain(&self, _scopes: ScopeSet) -> BoxFuture<'_, Result<Obtained, RenewalFailure>> {
        // The cache never asks a slot that is not renewed for a renewal; should it, the answer
        // is the one the user acts on.
        Box::pin(async {
            Err(RenewalFailure::NeedsAttention(Error::new(
                Category::Auth,
                PASTE_NEEDED,
            )))
        })
    }
}

/// The account of a printed token could not be confirmed for a connection whose principal is
/// known (CON-021).
pub const ACCOUNT_NOT_CONFIRMED: firecraft_model::ErrorCode =
    error_code!("auth.gcloud.account_not_confirmed");

/// A printed token belongs to another account than the connection's principal (CON-021). The
/// two addresses are given by [`GcloudSource::mismatch`], since an error holds no run-time text.
pub const ACCOUNT_MISMATCH: firecraft_model::ErrorCode =
    error_code!("auth.gcloud.account_mismatch");

#[derive(Default)]
struct Learned {
    account: Option<Account>,
    offered: Option<String>,
    mismatch: Option<(String, String)>,
}

/// The tokens of a `gcloud` sign-in (CON-021): `gcloud` run from a location the user confirmed,
/// through the `Process` port, then one token-information call to learn the token's expiry and
/// account. CON-050's once-a-minute limit is the cache slot's ([`Renewal::Gcloud`]); this source
/// runs `gcloud` exactly once per call.
pub struct GcloudSource {
    process: Arc<dyn Process>,
    clock: Arc<dyn Clock>,
    http: Arc<dyn HttpClient>,
    location: ConfirmedLocation,
    principal: Mutex<Principal>,
    learned: Mutex<Learned>,
}

impl std::fmt::Debug for GcloudSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GcloudSource").finish_non_exhaustive()
    }
}

impl GcloudSource {
    /// The source of the `gcloud` at `location`, for a connection whose principal is
    /// `principal`.
    #[must_use]
    pub fn new(
        process: Arc<dyn Process>,
        clock: Arc<dyn Clock>,
        http: Arc<dyn HttpClient>,
        location: ConfirmedLocation,
        principal: Principal,
    ) -> Self {
        Self {
            process,
            clock,
            http,
            location,
            principal: Mutex::new(principal),
            learned: Mutex::new(Learned::default()),
        }
    }

    fn learned(&self) -> std::sync::MutexGuard<'_, Learned> {
        self.learned.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The first address a token-information answer named for a connection whose principal is
    /// unknown, for the user to confirm as its principal (CON-021).
    #[must_use]
    pub fn offered_principal(&self) -> Option<String> {
        self.learned().offered.clone()
    }

    /// The user confirmed `address` as the connection's principal (CON-021).
    pub fn confirm_principal(&self, address: String) {
        *self
            .principal
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Principal::Known(address);
        self.learned().offered = None;
    }

    /// The connection's principal and the account of the last token, when they differed
    /// (CON-021, CON-101): both are named to the user.
    #[must_use]
    pub fn mismatch(&self) -> Option<(String, String)> {
        self.learned().mismatch.clone()
    }

    async fn request(&self) -> Result<Obtained, RenewalFailure> {
        let printed = print_token(&*self.process, &*self.clock, &self.location)
            .await
            .map_err(|failure| failure.to_renewal_failure())?;
        let info = unsettled::ask_token_info(&*self.http, &printed.token).await;
        let answered = self.clock.monotonic();
        let principal = self
            .principal
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let check = check_token(&principal, &info.account);
        let mut learned = self.learned();
        learned.account = Some(info.account.clone());
        match check {
            TokenCheck::Use => {}
            TokenCheck::UseAndOfferPrincipal(address) => {
                if learned.offered.is_none() {
                    learned.offered = Some(address);
                }
            }
            TokenCheck::AccountNotConfirmed => {
                return Err(RenewalFailure::NeedsAttention(Error::new(
                    Category::Auth,
                    ACCOUNT_NOT_CONFIRMED,
                )));
            }
            TokenCheck::AccountMismatch { principal, account } => {
                learned.mismatch = Some((principal, account));
                return Err(RenewalFailure::NeedsAttention(Error::new(
                    Category::Auth,
                    ACCOUNT_MISMATCH,
                )));
            }
        }
        learned.mismatch = None;
        drop(learned);
        Ok(Obtained::token(printed.renewed(info.expiry, answered)))
    }
}

impl TokenSource for GcloudSource {
    fn renewal(&self) -> Renewal {
        Renewal::Gcloud
    }

    fn kind(&self) -> CredentialKind {
        CredentialKind::Gcloud
    }

    fn account(&self) -> Account {
        self.learned().account.clone().unwrap_or(Account::Unknown)
    }

    fn obtain(&self, _scopes: ScopeSet) -> BoxFuture<'_, Result<Obtained, RenewalFailure>> {
        Box::pin(self.request())
    }
}

#[cfg(test)]
mod tests;
