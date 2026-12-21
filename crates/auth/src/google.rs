//! Google sign-in on desktop, below the engine (CON-080, CON-105, CON-106, CON-129 to CON-135,
//! SEC-011, SEC-012, SEC-127, SEC-128).
//!
//! The user supplies an OAuth client of the "Desktop app" type; FireCraft opens Google's page in
//! the system browser with the authorization-code flow and PKCE, receives Google's answer on a
//! loopback listener, exchanges the code at the token endpoint, and learns who signed in from the
//! ID token of that answer. Everything here is a value or a function over values, except
//! [`signin::sign_in`], which ties them together over the ports. Nothing here stores anything:
//! the engine keeps the client, the refresh token and the account (CON-135), and asks the user
//! whether to keep an account first (CON-132).
//!
//! - [`client`]: the OAuth client the user supplies, from Google's file or typed by hand.
//! - [`request`]: PKCE, `state` and the address of Google's page.
//! - [`scopes`]: the services the user chooses, the scopes asked for and those granted.
//! - [`redirect`]: what the loopback listener reads and answers.
//! - [`exchange`]: the exchange of the code, and who signed in.
//! - [`account`]: a sign-in for an account FireCraft already holds.
//! - [`kept`]: the proof of a write that an access token waits for.
//! - [`renewal`]: renewing an access token, and Google's refusals.
//! - [`revocation`]: signing out, and when revoking is attempted at all.
//! - [`signin`]: the whole sign-in as one sequence.
//! - [`unsettled`]: the only module whose behaviour rests on register entries that are Open or
//!   that disagree with themselves (KC-362, KC-363, KC-365, KC-366), with a test per assumption.

pub mod account;
pub mod client;
pub mod exchange;
mod form;
pub mod kept;
pub mod redirect;
pub mod renewal;
pub mod request;
pub mod revocation;
pub mod scopes;
pub mod signin;
#[cfg(test)]
mod tests_debug;
pub mod unsettled;

pub use account::{AccountStanding, HeldGrant, HeldGrantDecision, decide_for_held};
pub use client::{ClientFileRefusal, ClientId, ClientSecret, OAuthClient, read_client_file};
pub use exchange::{
    AccountIdentity, AuthorizationCode, ExchangeFailure, Exchanged, RefreshToken, Subject,
    exchange_request, read_exchange_answer,
};
pub use kept::Kept;
pub use redirect::{MAX_REQUEST_HEAD, Page, RedirectAnswer, RequestVerdict, judge_request};
pub use renewal::{
    ClientRefusal, GrantEndCause, PendingToken, Renewal, RenewalFailure, RenewalStep, Rotated,
    read_renewal_answer, refresh_request,
};
pub use request::{
    AUTHORIZATION_ENDPOINT, AuthorizationAddress, PkceVerifier, RedirectAddress, SignInState,
    authorization_address,
};
pub use revocation::{
    CredentialDrop, REVOCATION_ENDPOINT, REVOCATION_TIME_LIMIT, RevocationDecision,
    RevocationOutcome, read_revocation_answer, revocation_decision, revocation_request, revoke,
};
pub use scopes::{GrantedScopes, ServiceSelection, SignInService};
pub use signin::{
    HeldAccount, RefreshOutcome, SIGN_IN_WAIT, SignInFailure, SignInFailureKind, SignInGate,
    SignInMode, SignInPorts, SignInRequest, SignInTicket, SignedIn, sign_in,
};
