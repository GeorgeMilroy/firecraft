//! The stand-in for `oauth2.googleapis.com`: the token endpoint (`POST /token`, KC-001) and token
//! information (`POST /tokeninfo`, KC-352), which share the host and so one server.
//!
//! The token endpoint reads the JWT bearer assertion of a well-formed request and keeps its header
//! and claims for the test to inspect ([`Assertion`]); it never keeps the signature or the body.
//! Given a public key ([`OAuth::verify_with`]), it also verifies the RS256 signature, and answers
//! a bad one as Google does (KC-263). Every answer cites the register entry it was taken from.
//!
//! The same host serves the Google sign-in of a Desktop client: the code exchange and the
//! refresh on `/token`, and `/revoke` ([`super::signin`], reached through [`OAuth::sign_in`]).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use firecraft_ports::routing::RoutingTable;
use serde_json::Value;

use super::server::{Answer, ReceivedRequest, Server};
use super::signin::{self, Desk, SignInDesk};

/// The host this stand-in answers for.
pub const HOST: &str = "oauth2.googleapis.com";
/// The audience every assertion must name: the token URL itself (KC-001).
pub const AUDIENCE: &str = "https://oauth2.googleapis.com/token";
/// The grant type of the JWT bearer grant (KC-001).
pub const GRANT_TYPE: &str = "urn:ietf:params:oauth:grant-type:jwt-bearer";
/// The longest an assertion may live: `exp` at most one hour after `iat` (KC-001).
pub const MAX_LIFETIME_SECONDS: i64 = 3600;

/// The `invalid_grant` variants of the register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidGrant {
    /// Wrong `iat` or `exp`, or a wrong clock (KC-262).
    Time,
    /// A key that is not the account's, deleted, disabled or expired, or a badly encoded
    /// assertion (KC-263).
    Signature,
    /// An account that does not exist (KC-265).
    Account,
}

/// What the token endpoint answers to a well-formed request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenAnswer {
    /// A token that lives `expires_in` seconds.
    Token {
        /// The seconds the token lives.
        expires_in: u64,
    },
    /// `invalid_grant`, with the variant's description.
    InvalidGrant(InvalidGrant),
    /// `disabled_client` (KC-263).
    DisabledClient,
    /// `invalid_scope` (KC-264).
    InvalidScope,
    /// A 503 without a documented body.
    ServerError,
    /// A token after `delay`.
    Slow(Duration),
    /// A token answer of one byte more than SEC-061's 64 KiB.
    Oversized,
}

/// What token information answers to a request with a bearer token in its header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokenInfoAnswer {
    /// The token's account and the seconds it has left (KC-352, KC-287).
    Account {
        /// The account's e-mail address.
        email: String,
        /// The seconds left.
        expires_in: u64,
    },
    /// The seconds left and no `email`, as for a token without the e-mail scope (KC-352).
    NoEmail {
        /// The seconds left.
        expires_in: u64,
    },
    /// The token was refused (KC-353).
    InvalidToken,
}

/// The header and claims of an assertion the token endpoint received. The signature is not kept.
#[derive(Clone, Debug, PartialEq)]
pub struct Assertion {
    /// The JWT header.
    pub header: Value,
    /// The JWT claims.
    pub claims: Value,
}

impl Assertion {
    /// The claim `name` as text.
    #[must_use]
    pub fn claim(&self, name: &str) -> Option<&str> {
        self.claims.get(name).and_then(Value::as_str)
    }

    /// The claim `name` as a number.
    #[must_use]
    pub fn number(&self, name: &str) -> Option<i64> {
        self.claims.get(name).and_then(Value::as_i64)
    }
}

#[derive(Debug)]
struct State {
    token: TokenAnswer,
    token_info: TokenInfoAnswer,
    date: Option<String>,
    public_key: Option<Vec<u8>>,
    assertions: Vec<Assertion>,
}

/// The running stand-in.
#[derive(Debug)]
pub struct OAuth {
    server: Server,
    state: Arc<Mutex<State>>,
    desk: Arc<Mutex<Desk>>,
}

impl OAuth {
    /// Starts the stand-in, answering tokens of an hour and token information for
    /// `user@example.com`.
    ///
    /// # Errors
    ///
    /// When no loopback port can be bound.
    pub fn start() -> std::io::Result<Self> {
        let state = Arc::new(Mutex::new(State {
            token: TokenAnswer::Token { expires_in: 3599 },
            token_info: TokenInfoAnswer::Account {
                email: String::from("user@example.com"),
                expires_in: 3599,
            },
            date: None,
            public_key: None,
            assertions: Vec::new(),
        }));
        let issued = Arc::new(AtomicU64::new(0));
        let desk = Arc::new(Mutex::new(Desk::new()));
        let handler_state = Arc::clone(&state);
        let handler_desk = Arc::clone(&desk);
        let server = Server::start(Arc::new(move |request, body| {
            answer(&handler_state, &handler_desk, &issued, request, body)
        }))?;
        Ok(Self {
            server,
            state,
            desk,
        })
    }

    /// The route of this stand-in's host to its address.
    ///
    /// # Errors
    ///
    /// None in practice: the host is on the allow list and the address on loopback.
    pub fn routing(&self) -> Result<RoutingTable, firecraft_model::Error> {
        RoutingTable::new().with_route(HOST, self.server.address())
    }

    /// The Google sign-in this stand-in serves: Google's page for the stand-in browser, and the
    /// answers of the code exchange, the refresh and the revocation.
    #[must_use]
    pub fn sign_in(&self) -> SignInDesk {
        SignInDesk(Arc::clone(&self.desk))
    }

    /// What the token endpoint answers from now on.
    pub fn answer_tokens_with(&self, answer: TokenAnswer) {
        self.lock().token = answer;
    }

    /// What token information answers from now on.
    pub fn answer_token_info_with(&self, answer: TokenInfoAnswer) {
        self.lock().token_info = answer;
    }

    /// Sends `date` as the `Date` header of every answer from now on (CON-015, KC-270).
    pub fn send_date(&self, date: &str) {
        self.lock().date = Some(date.to_owned());
    }

    /// Verifies every assertion's RS256 signature from now on with `public_key`: the RSA public
    /// key in its PKCS #1 DER form (`RSAPublicKey`).
    pub fn verify_with(&self, public_key: &[u8]) {
        self.lock().public_key = Some(public_key.to_vec());
    }

    /// The header and claims of every well-formed assertion received, in order.
    #[must_use]
    pub fn assertions(&self) -> Vec<Assertion> {
        self.lock().assertions.clone()
    }

    /// Every request received.
    #[must_use]
    pub fn received(&self) -> Vec<ReceivedRequest> {
        self.server.received()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The recorded answers, each with the register entry it was taken from.
pub mod recorded {
    use super::super::server::Answer;
    use super::InvalidGrant;

    /// `invalid_grant` with the description of the variant (KC-262, KC-263, KC-265), in the
    /// error shape of RFC 6749 section 5.2 (KC-268).
    #[must_use]
    pub fn invalid_grant(variant: InvalidGrant) -> Answer {
        let (description, source) = match variant {
            InvalidGrant::Time => (
                "Invalid JWT: Token must be a short-lived token (60 minutes) and in a reasonable \
                 timeframe. Check your 'iat' and 'exp' values and use a clock with skew to \
                 account for clock differences between systems.",
                "KC-262",
            ),
            InvalidGrant::Signature => ("Invalid JWT Signature.", "KC-263"),
            InvalidGrant::Account => ("Not a valid email or Invalid email or User ID.", "KC-265"),
        };
        Answer::json(
            400,
            &format!(r#"{{"error":"invalid_grant","error_description":"{description}"}}"#),
            source,
        )
    }

    /// `disabled_client` (KC-263).
    #[must_use]
    pub fn disabled_client() -> Answer {
        Answer::json(
            400,
            r#"{"error":"disabled_client","error_description":"The OAuth client was disabled."}"#,
            "KC-263",
        )
    }

    /// `invalid_scope` (KC-264).
    #[must_use]
    pub fn invalid_scope() -> Answer {
        Answer::json(
            400,
            r#"{"error":"invalid_scope","error_description":"Invalid OAuth scope or ID token audience provided."}"#,
            "KC-264",
        )
    }

    /// A grant type other than the JWT bearer grant: an error of RFC 6749 section 5.2 (KC-268).
    #[must_use]
    pub fn unsupported_grant_type() -> Answer {
        Answer::json(400, r#"{"error":"unsupported_grant_type"}"#, "KC-268")
    }

    /// A token answer: the access token and its lifetime (KC-001, KC-284).
    #[must_use]
    pub fn token(access_token: &str, expires_in: u64) -> Answer {
        Answer::json(
            200,
            &format!(
                r#"{{"access_token":"{access_token}","expires_in":{expires_in},"token_type":"Bearer"}}"#
            ),
            "KC-001",
        )
    }

    /// A 503 with a body that has no documented shape.
    #[must_use]
    pub fn server_error() -> Answer {
        Answer::json(503, "{}", "KC-268")
    }

    /// Token information for a token of `email` (KC-352, KC-287).
    #[must_use]
    pub fn token_info(email: Option<&str>, expires_in: u64) -> Answer {
        let email = email
            .map(|email| format!(r#","email":"{email}""#))
            .unwrap_or_default();
        Answer::json(
            200,
            &format!(
                r#"{{"aud":"standin","azp":"standin","scope":"https://www.googleapis.com/auth/cloud-platform","expires_in":{expires_in}{email}}}"#
            ),
            "KC-352",
        )
    }

    /// Token information refusing a token (KC-353).
    #[must_use]
    pub fn invalid_token() -> Answer {
        Answer::json(
            400,
            r#"{"error":"invalid_token","error_description":"Invalid Value"}"#,
            "KC-353",
        )
    }

    /// Token information asked with neither a header nor a body (KC-353).
    #[must_use]
    pub fn no_token() -> Answer {
        Answer::json(
            400,
            r#"{"error":"invalid_request","error_description":"Either access_token, id_token, or token_handle required"}"#,
            "KC-353",
        )
    }

    /// Every recorded answer of this stand-in, for the test that each cites the register.
    #[must_use]
    pub fn all() -> Vec<Answer> {
        vec![
            invalid_grant(InvalidGrant::Time),
            invalid_grant(InvalidGrant::Signature),
            invalid_grant(InvalidGrant::Account),
            disabled_client(),
            invalid_scope(),
            unsupported_grant_type(),
            token("x", 1),
            server_error(),
            token_info(Some("user@example.com"), 1),
            token_info(None, 1),
            invalid_token(),
            no_token(),
        ]
    }
}

fn answer(
    state: &Mutex<State>,
    desk: &Mutex<Desk>,
    issued: &AtomicU64,
    request: &ReceivedRequest,
    body: &[u8],
) -> Answer {
    let state = &mut *state.lock().unwrap_or_else(PoisonError::into_inner);
    let answer = match (request.method.as_str(), request.path()) {
        ("POST", "/token") => signin::token_answer(desk, &form_fields(body))
            .unwrap_or_else(|| token_answer(state, issued, body)),
        ("POST", "/revoke") => signin::revoke_answer(desk, &form_fields(body)),
        ("POST", "/tokeninfo") => token_info_answer(state, request),
        _ => Answer::json(404, "{}", "KC-268"),
    };
    match &state.date {
        Some(date) => answer.with_header("date", date),
        None => answer,
    }
}

fn token_answer(state: &mut State, issued: &AtomicU64, body: &[u8]) -> Answer {
    let form = form_fields(body);
    let field = |name: &str| {
        form.iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    if field("grant_type") != Some(GRANT_TYPE) {
        return recorded::unsupported_grant_type();
    }
    // KC-263: a badly encoded assertion is answered as a bad signature.
    let Some(assertion) = field("assertion").and_then(|jwt| read_jwt(jwt, state)) else {
        return recorded::invalid_grant(InvalidGrant::Signature);
    };
    let (header, claims, signature_ok) = assertion;
    let assertion = Assertion { header, claims };
    let well_formed_header = assertion.header.get("alg").and_then(Value::as_str) == Some("RS256")
        && assertion.header.get("typ").and_then(Value::as_str) == Some("JWT");
    let times_ok = match (assertion.number("iat"), assertion.number("exp")) {
        (Some(iat), Some(exp)) => exp > iat && exp.saturating_sub(iat) <= MAX_LIFETIME_SECONDS,
        _ => false,
    };
    let answer = if !well_formed_header || !signature_ok {
        recorded::invalid_grant(InvalidGrant::Signature)
    } else if assertion.claim("aud") != Some(AUDIENCE) || !times_ok {
        recorded::invalid_grant(InvalidGrant::Time)
    } else if assertion.claim("iss").is_none_or(str::is_empty) {
        recorded::invalid_grant(InvalidGrant::Account)
    } else if assertion.claim("scope").is_none_or(str::is_empty) {
        recorded::invalid_scope()
    } else {
        match &state.token {
            TokenAnswer::Token { expires_in } => recorded::token(&next_token(issued), *expires_in),
            TokenAnswer::InvalidGrant(variant) => recorded::invalid_grant(*variant),
            TokenAnswer::DisabledClient => recorded::disabled_client(),
            TokenAnswer::InvalidScope => recorded::invalid_scope(),
            TokenAnswer::ServerError => recorded::server_error(),
            TokenAnswer::Slow(delay) => recorded::token(&next_token(issued), 3599).after(*delay),
            TokenAnswer::Oversized => oversized(&next_token(issued)),
        }
    };
    state.assertions.push(assertion);
    answer
}

/// A token answer padded to one byte past 64 KiB (SEC-061).
fn oversized(access_token: &str) -> Answer {
    let mut answer = recorded::token(access_token, 3599);
    let wanted = firecraft_ports::http::limits::TOKEN_ANSWER.saturating_add(1);
    // `,"padding":"` and the closing quote around the filler.
    let frame = r#","padding":"""#.len();
    let filler = wanted
        .saturating_sub(answer.body.len())
        .saturating_sub(frame);
    if let Some(at) = answer.body.iter().rposition(|byte| *byte == b'}') {
        let pad = format!(r#","padding":"{}""#, "a".repeat(filler));
        answer.body.splice(at..at, pad.into_bytes());
    }
    answer
}

/// A synthetic token, different each time and recognisably not a real one.
fn next_token(issued: &AtomicU64) -> String {
    format!("standin-access-{}", issued.fetch_add(1, Ordering::SeqCst))
}

fn token_info_answer(state: &State, request: &ReceivedRequest) -> Answer {
    // KC-352: the token comes in the header only; KC-353: without one, the endpoint asks for it.
    let bearer = request
        .header("authorization")
        .is_some_and(|value| value.starts_with("Bearer "));
    if !bearer {
        return recorded::no_token();
    }
    match &state.token_info {
        TokenInfoAnswer::Account { email, expires_in } => {
            recorded::token_info(Some(email), *expires_in)
        }
        TokenInfoAnswer::NoEmail { expires_in } => recorded::token_info(None, *expires_in),
        TokenInfoAnswer::InvalidToken => recorded::invalid_token(),
    }
}

/// The fields of an `application/x-www-form-urlencoded` body.
fn form_fields(body: &[u8]) -> Vec<(String, String)> {
    let Ok(text) = std::str::from_utf8(body) else {
        return Vec::new();
    };
    text.split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(key, value)| (percent_decode(key), percent_decode(value)))
        .collect()
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0_usize;
    while let Some(byte) = bytes.get(at) {
        let hex = bytes
            .get(at.saturating_add(1)..at.saturating_add(3))
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (byte, hex) {
            (b'%', Some(decoded)) => {
                out.push(decoded);
                at = at.saturating_add(3);
            }
            (b'+', _) => {
                out.push(b' ');
                at = at.saturating_add(1);
            }
            _ => {
                out.push(*byte);
                at = at.saturating_add(1);
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The header, the claims and whether the signature holds (true when no key was given).
fn read_jwt(jwt: &str, state: &State) -> Option<(Value, Value, bool)> {
    let mut parts = jwt.split('.');
    let (header, claims, signature) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let decode = |part: &str| URL_SAFE_NO_PAD.decode(part).ok();
    let header_json: Value = serde_json::from_slice(&decode(header)?).ok()?;
    let claims_json: Value = serde_json::from_slice(&decode(claims)?).ok()?;
    let signature = decode(signature)?;
    let signature_ok = state.public_key.as_ref().is_none_or(|key| {
        let signed = format!("{header}.{claims}");
        verify_rs256(key, signed.as_bytes(), &signature)
    });
    Some((header_json, claims_json, signature_ok))
}

/// RS256 (RSASSA-PKCS1-v1_5 with SHA-256) with the crypto provider of the TLS stack the workspace
/// already uses, so that the kit needs no RSA library of its own.
fn verify_rs256(public_key: &[u8], message: &[u8], signature: &[u8]) -> bool {
    let provider = rustls::crypto::aws_lc_rs::default_provider();
    provider
        .signature_verification_algorithms
        .all
        .iter()
        .find(|algorithm| {
            algorithm.signature_alg_id() == rustls::pki_types::alg_id::RSA_PKCS1_SHA256
        })
        .is_some_and(|algorithm| {
            algorithm
                .verify_signature(public_key, message, signature)
                .is_ok()
        })
}
