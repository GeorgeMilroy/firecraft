//! The Google sign-in of a Desktop client (CON-080), as the stand-in for `oauth2.googleapis.com`
//! and the stand-in browser see it: Google's page, the code exchange, the refresh and the
//! revocation.
//!
//! Google's page is not a server: the browser never reaches `accounts.google.com` through
//! FireCraft, so the stand-in browser hands the address FireCraft opened to [`SignInDesk::authorize`],
//! which checks it as Google does and gives a code bound to the client, the redirect address, the
//! challenge and the scopes. The token endpoint, on the host of [`super::oauth::OAuth`], then
//! exchanges the code once, against its verifier (KC-364, KC-365), refreshes and revokes. Every
//! answer cites the register entry it was taken from, and the variants a test may ask for are
//! [`CodeAnswer`], [`RefreshAnswer`] and [`RevokeAnswer`].
//!
//! Every value is synthetic: the client, the account, `example.com`, and tokens that say they
//! are stand-ins.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use firecraft_ports::Url;
use sha2::{Digest as _, Sha256};

use super::server::Answer;

/// The address of Google's page (KC-004).
pub const AUTHORIZATION_ENDPOINT: &str = "https://accounts.google.com/o/oauth2/v2/auth";
/// The client the stand-in knows.
pub const CLIENT_ID: &str = "123-standin.apps.googleusercontent.com";
/// Its secret: Google calls a Desktop client's secret "not treated as a secret" (KC-004).
pub const CLIENT_SECRET: &str = "standin-secret";
/// The account that signs in, unless a test names another.
pub const SUBJECT: &str = "100000000000000000001";
/// Its address.
pub const EMAIL: &str = "user@example.com";

/// What the token endpoint answers to a code exchange that passes its checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodeAnswer {
    /// The whole answer of KC-366: access token, refresh token, scopes and ID token.
    Tokens,
    /// The same without `refresh_token`.
    NoRefreshToken,
    /// The same without `id_token`.
    NoIdToken,
    /// An ID token whose payload has no `sub`.
    NoSubject,
    /// An answer that names `access_token` twice.
    RepeatedMember,
    /// A 503 without a documented body.
    ServerError,
}

/// What the token endpoint answers to a refresh that passes its checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefreshAnswer {
    /// A new access token (KC-366, without `refresh_token`).
    Token,
    /// A new access token and a new refresh token.
    TokenAndRefreshToken,
    /// `invalid_grant`: the grant ended (KC-368, KC-369).
    InvalidGrant,
    /// `invalid_grant` with `error_subtype` `invalid_rapt`: the organization asks for a new
    /// sign-in (KC-368, KC-372).
    InvalidRapt,
    /// `invalid_client` (KC-268).
    InvalidClient,
    /// `unauthorized_client` (KC-268).
    UnauthorizedClient,
    /// A 503 without a documented body.
    ServerError,
}

/// What the revocation endpoint answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevokeAnswer {
    /// As Google does: 200 for a token it holds, 400 `invalid_token` for another (KC-175,
    /// KC-389).
    AsGoogle,
    /// 400 `invalid_token` whatever the token (KC-389).
    InvalidToken,
    /// No answer within a minute.
    NoAnswer,
}

/// What Google's page received, read from the address FireCraft opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Authorization {
    /// `redirect_uri`.
    pub redirect_uri: String,
    /// `scope`, split at spaces.
    pub scopes: Vec<String>,
    /// `state`, which the browser sends back.
    pub state: String,
    /// `login_hint`, when there was one.
    pub login_hint: Option<String>,
    /// The names of every parameter, in order.
    pub names: Vec<String>,
}

/// Why Google's page shows its own error and never redirects (KC-367).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageRefusal {
    /// Not the address of the page, or not over HTTPS (KC-360).
    NotThePage,
    /// A parameter named twice.
    Repeated(String),
    /// A required parameter missing or wrong (KC-360, KC-364).
    Invalid(&'static str),
    /// A client the stand-in does not know (`deleted_client`, KC-367).
    UnknownClient,
    /// A redirect address that is not `http://127.0.0.1:PORT` (KC-004, KC-362).
    RedirectAddress,
}

/// One code, as Google's page issued it.
#[derive(Debug)]
struct Issued {
    code: String,
    redirect_uri: String,
    challenge: String,
    scopes: Vec<String>,
    used: bool,
}

/// The sign-in state the token endpoint and Google's page share.
#[derive(Debug)]
pub(crate) struct Desk {
    subject: Option<String>,
    email: String,
    granted: Option<Vec<String>>,
    codes: Vec<Issued>,
    refresh_tokens: Vec<String>,
    access_tokens: Vec<String>,
    revoked: usize,
    code_answer: CodeAnswer,
    refresh_answer: RefreshAnswer,
    revoke_answer: RevokeAnswer,
    /// The revocations left without an answer ([`RevokeAnswer::NoAnswer`]).
    withheld: usize,
    issued: u64,
    /// What Google's page served over HTTP read from each address it was shown, in order.
    pages: Vec<Result<Authorization, PageRefusal>>,
}

impl Desk {
    pub(crate) const fn new() -> Self {
        Self {
            subject: None,
            email: String::new(),
            granted: None,
            codes: Vec::new(),
            refresh_tokens: Vec::new(),
            access_tokens: Vec::new(),
            revoked: 0,
            code_answer: CodeAnswer::Tokens,
            refresh_answer: RefreshAnswer::Token,
            revoke_answer: RevokeAnswer::AsGoogle,
            withheld: 0,
            issued: 0,
            pages: Vec::new(),
        }
    }

    fn next(&mut self, kind: &str) -> String {
        self.issued = self.issued.saturating_add(1);
        format!("standin-{kind}-{}", self.issued)
    }

    fn subject(&self) -> &str {
        self.subject.as_deref().unwrap_or(SUBJECT)
    }

    fn email(&self) -> &str {
        if self.email.is_empty() {
            EMAIL
        } else {
            &self.email
        }
    }
}

/// A handle on the sign-in state of a running [`super::oauth::OAuth`]: Google's page for the
/// stand-in browser, and the answers and records of the token endpoint for the test.
#[derive(Clone, Debug)]
pub struct SignInDesk(pub(crate) Arc<Mutex<Desk>>);

impl SignInDesk {
    fn lock(&self) -> MutexGuard<'_, Desk> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Google's page: checks the address FireCraft opened, as the user consents, and gives the
    /// code it would send back.
    ///
    /// # Errors
    ///
    /// Why Google would show its own error page and never redirect (KC-367).
    pub fn authorize(&self, address: &Url) -> Result<(Authorization, String), PageRefusal> {
        let authorization = read_address(address)?;
        let challenge = single(address, "code_challenge")?;
        let mut desk = self.lock();
        let code = desk.next("code");
        let scopes = desk
            .granted
            .clone()
            .unwrap_or_else(|| authorization.scopes.clone());
        desk.codes.push(Issued {
            code: code.clone(),
            redirect_uri: authorization.redirect_uri.clone(),
            challenge,
            scopes,
            used: false,
        });
        Ok((authorization, code))
    }

    /// The account that consents from now on.
    pub fn sign_in_as(&self, subject: &str, email: &str) {
        let mut desk = self.lock();
        desk.subject = Some(subject.to_owned());
        email.clone_into(&mut desk.email);
    }

    /// The user grants only `scopes`, whatever was asked (KC-390).
    pub fn grant_only(&self, scopes: &[&str]) {
        self.lock().granted = Some(scopes.iter().map(|scope| (*scope).to_owned()).collect());
    }

    /// What a code exchange that passes its checks answers from now on.
    pub fn answer_codes_with(&self, answer: CodeAnswer) {
        self.lock().code_answer = answer;
    }

    /// What a refresh that passes its checks answers from now on.
    pub fn answer_refreshes_with(&self, answer: RefreshAnswer) {
        self.lock().refresh_answer = answer;
    }

    /// What revocation answers from now on.
    pub fn answer_revocations_with(&self, answer: RevokeAnswer) {
        self.lock().revoke_answer = answer;
    }

    /// The refresh tokens that still work.
    #[must_use]
    pub fn live_refresh_tokens(&self) -> Vec<String> {
        self.lock().refresh_tokens.clone()
    }

    /// Every grant ends, as when the user removes the access in the Google Account or the token
    /// goes unused for six months (KC-368, KC-369): no refresh token held so far works any more,
    /// and a renewal with one is answered `invalid_grant`. Revocations are not counted.
    pub fn end_grants(&self) {
        let mut desk = self.lock();
        desk.refresh_tokens.clear();
        desk.access_tokens.clear();
    }

    /// How many revocations took effect.
    #[must_use]
    pub fn revocations(&self) -> usize {
        self.lock().revoked
    }

    /// How many revocations arrived and get no answer ([`RevokeAnswer::NoAnswer`]). A request
    /// counts once that is settled for it: what [`SignInDesk::answer_revocations_with`] says
    /// afterwards does not change it.
    #[must_use]
    pub fn withheld_revocations(&self) -> usize {
        self.lock().withheld
    }

    /// What Google's page, served over HTTP to a program's stand-in browser ([`page_answer`]),
    /// read from each address it was shown, or why it refused it, in order.
    #[must_use]
    pub fn pages(&self) -> Vec<Result<Authorization, PageRefusal>> {
        self.lock().pages.clone()
    }
}

/// The path of Google's page (KC-004), on which the stand-in of the token endpoint's host serves
/// it to a program's stand-in browser.
pub const PAGE_PATH: &str = "/o/oauth2/v2/auth";

/// Google's page served over HTTP, for the stand-in browser of a program built with the test kit
/// (`firecraft_platform_native::test_browser`), which runs in another process than the test and
/// so cannot be handed the desk. The browser sends the parameters of the address it was asked to
/// open as the body of a `POST` to [`PAGE_PATH`], because a stand-in keeps no query value. The
/// page checks them as [`SignInDesk::authorize`] does and, as the user consents, redirects to the
/// address's `redirect_uri` with `state`, the code and the scopes granted (KC-360); otherwise it
/// answers with its own error page, from which nothing comes back (KC-367). Either way the
/// outcome is kept for [`SignInDesk::pages`].
pub(crate) fn page_answer(desk: &SignInDesk, body: &[u8]) -> Answer {
    let address = std::str::from_utf8(body)
        .ok()
        .and_then(|query| Url::parse(&format!("{AUTHORIZATION_ENDPOINT}?{query}")).ok());
    let Some(address) = address else {
        desk.lock().pages.push(Err(PageRefusal::NotThePage));
        return recorded::page_error();
    };
    let outcome = desk.authorize(&address);
    let answer = match &outcome {
        Ok((authorization, code)) => {
            let scopes = desk
                .lock()
                .codes
                .iter()
                .find(|issued| issued.code == *code)
                .map(|issued| issued.scopes.join(" "))
                .unwrap_or_default();
            match Url::parse(&authorization.redirect_uri) {
                Ok(mut redirect) => {
                    redirect
                        .query_pairs_mut()
                        .append_pair("state", &authorization.state)
                        .append_pair("code", code)
                        .append_pair("scope", &scopes);
                    recorded::page_redirect(redirect.as_str())
                }
                Err(_) => recorded::page_error(),
            }
        }
        Err(_) => recorded::page_error(),
    };
    desk.lock()
        .pages
        .push(outcome.map(|(authorization, _)| authorization));
    answer
}

fn values<'a>(address: &'a Url, name: &str) -> Vec<std::borrow::Cow<'a, str>> {
    address
        .query_pairs()
        .filter(|(key, _)| key == name)
        .map(|(_, value)| value)
        .collect()
}

fn single(address: &Url, name: &'static str) -> Result<String, PageRefusal> {
    match values(address, name).as_slice() {
        [only] if !only.is_empty() => Ok(only.clone().into_owned()),
        [] | [_] => Err(PageRefusal::Invalid(name)),
        _ => Err(PageRefusal::Repeated(name.to_owned())),
    }
}

/// The checks of Google's page (KC-360, KC-364, KC-004).
fn read_address(address: &Url) -> Result<Authorization, PageRefusal> {
    let page = address.as_str().split('?').next().unwrap_or_default();
    if page != AUTHORIZATION_ENDPOINT {
        return Err(PageRefusal::NotThePage);
    }
    let names: Vec<String> = address
        .query_pairs()
        .map(|(name, _)| name.into_owned())
        .collect();
    for (index, name) in names.iter().enumerate() {
        if names
            .get(..index)
            .is_some_and(|before| before.contains(name))
        {
            return Err(PageRefusal::Repeated(name.clone()));
        }
    }
    if single(address, "client_id")? != CLIENT_ID {
        return Err(PageRefusal::UnknownClient);
    }
    if single(address, "response_type")? != "code" {
        return Err(PageRefusal::Invalid("response_type"));
    }
    // KC-364: FireCraft must use S256 (SEC-012), so the stand-in refuses `plain` and a missing
    // method, which Google would take as `plain`.
    if single(address, "code_challenge_method")? != "S256" {
        return Err(PageRefusal::Invalid("code_challenge_method"));
    }
    let challenge = single(address, "code_challenge")?;
    if challenge.len() != 43 {
        return Err(PageRefusal::Invalid("code_challenge"));
    }
    let redirect_uri = single(address, "redirect_uri")?;
    if !is_loopback_redirect(&redirect_uri) {
        return Err(PageRefusal::RedirectAddress);
    }
    let scopes: Vec<String> = single(address, "scope")?
        .split(' ')
        .map(str::to_owned)
        .collect();
    if scopes.iter().any(String::is_empty) {
        return Err(PageRefusal::Invalid("scope"));
    }
    Ok(Authorization {
        redirect_uri,
        scopes,
        state: single(address, "state")?,
        login_hint: values(address, "login_hint")
            .first()
            .map(|hint| hint.clone().into_owned()),
        names,
    })
}

/// `http://127.0.0.1:PORT` with no path: the form FireCraft uses until KC-362 is settled.
fn is_loopback_redirect(text: &str) -> bool {
    text.strip_prefix("http://127.0.0.1:")
        .and_then(|port| port.parse::<u16>().ok())
        .is_some_and(|port| port != 0)
}

/// The recorded answers, each with the register entry it was taken from.
pub mod recorded {
    use super::super::server::Answer;

    /// Google's page after the user consented: a redirect to `address` (KC-360).
    #[must_use]
    pub fn page_redirect(address: &str) -> Answer {
        Answer::json(302, "{}", "KC-360").with_header("location", address)
    }

    /// Google's own error page, from which nothing comes back to the program (KC-367).
    #[must_use]
    pub fn page_error() -> Answer {
        Answer::json(400, "{}", "KC-367")
    }

    /// The answer to a code exchange or a refresh (KC-366): only the members given.
    #[must_use]
    pub fn tokens(members: &[(&str, String)]) -> Answer {
        let body: Vec<String> = members
            .iter()
            .map(|(name, value)| format!(r#""{name}":{value}"#))
            .collect();
        Answer::json(200, &format!("{{{}}}", body.join(",")), "KC-366")
    }

    /// An error of the token endpoint in the shape of RFC 6749 section 5.2 (KC-268): `invalid_grant`
    /// for a code or refresh token that is not good (KC-368).
    #[must_use]
    pub fn invalid_grant() -> Answer {
        Answer::json(400, r#"{"error":"invalid_grant"}"#, "KC-368")
    }

    /// `invalid_grant` with the subtype of an expired session (KC-368, KC-372).
    #[must_use]
    pub fn invalid_rapt() -> Answer {
        Answer::json(
            400,
            r#"{"error":"invalid_grant","error_subtype":"invalid_rapt"}"#,
            "KC-368",
        )
    }

    /// `invalid_client`, with status 401 (KC-268, RFC 6749 section 5.2).
    #[must_use]
    pub fn invalid_client() -> Answer {
        Answer::json(401, r#"{"error":"invalid_client"}"#, "KC-268")
    }

    /// `unauthorized_client` (KC-268).
    #[must_use]
    pub fn unauthorized_client() -> Answer {
        Answer::json(400, r#"{"error":"unauthorized_client"}"#, "KC-268")
    }

    /// A grant type the endpoint does not know (KC-268).
    #[must_use]
    pub fn unsupported_grant_type() -> Answer {
        Answer::json(400, r#"{"error":"unsupported_grant_type"}"#, "KC-268")
    }

    /// A 503 with a body that has no documented shape.
    #[must_use]
    pub fn server_error() -> Answer {
        Answer::json(503, "{}", "KC-268")
    }

    /// A revocation that took effect: 200 (KC-175).
    #[must_use]
    pub fn revoked() -> Answer {
        Answer::json(200, "{}", "KC-175")
    }

    /// A token the revocation endpoint does not know (KC-389).
    #[must_use]
    pub fn invalid_token() -> Answer {
        Answer::json(400, r#"{"error":"invalid_token"}"#, "KC-389")
    }

    /// A revocation without a token (KC-389).
    #[must_use]
    pub fn no_token() -> Answer {
        Answer::json(
            400,
            r#"{"error":"invalid_request","error_description":"Bad Request"}"#,
            "KC-389",
        )
    }

    /// Every recorded answer of the sign-in, for the test that each cites the register.
    #[must_use]
    pub fn all() -> Vec<Answer> {
        vec![
            page_redirect("http://127.0.0.1:41001/"),
            page_error(),
            tokens(&[]),
            invalid_grant(),
            invalid_rapt(),
            invalid_client(),
            unauthorized_client(),
            unsupported_grant_type(),
            server_error(),
            revoked(),
            invalid_token(),
            no_token(),
        ]
    }
}

/// A JSON text value.
fn quoted(text: &str) -> String {
    format!("\"{text}\"")
}

/// An ID token as the token endpoint gives it: a JWT whose signature FireCraft need not check,
/// since it came straight from Google over HTTPS (KC-375).
fn id_token(desk: &Desk, with_subject: bool) -> String {
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","kid":"standin","typ":"JWT"}"#);
    let subject = if with_subject {
        format!(r#""sub":"{}","#, desk.subject())
    } else {
        String::new()
    };
    let payload = format!(
        r#"{{"iss":"https://accounts.google.com","aud":"{CLIENT_ID}",{subject}"email":"{}","email_verified":true,"iat":1767225600,"exp":1767229200}}"#,
        desk.email()
    );
    let payload = URL_SAFE_NO_PAD.encode(payload.as_bytes());
    format!("{header}.{payload}.c3RhbmRpbg")
}

/// The token endpoint's part of the sign-in: `grant_type` `authorization_code` or
/// `refresh_token` (KC-365). `None` for another grant type, which the caller answers.
pub(crate) fn token_answer(desk: &Mutex<Desk>, form: &[(String, String)]) -> Option<Answer> {
    let field = |name: &str| {
        let mut found = form.iter().filter(|(key, _)| key == name);
        match (found.next(), found.next()) {
            (Some((_, value)), None) => Some(value.as_str()),
            _ => None,
        }
    };
    let grant = field("grant_type")?;
    if !matches!(grant, "authorization_code" | "refresh_token") {
        return None;
    }
    let desk = &mut *desk.lock().unwrap_or_else(PoisonError::into_inner);
    // KC-365: FireCraft sends the secret whenever the client has one, and the stand-in's has.
    if field("client_id") != Some(CLIENT_ID) || field("client_secret") != Some(CLIENT_SECRET) {
        return Some(recorded::invalid_client());
    }
    Some(if grant == "authorization_code" {
        exchange(desk, &field)
    } else {
        refresh(desk, field("refresh_token"))
    })
}

fn exchange<'a>(desk: &mut Desk, field: &dyn Fn(&str) -> Option<&'a str>) -> Answer {
    let (Some(code), Some(verifier), Some(redirect_uri)) =
        (field("code"), field("code_verifier"), field("redirect_uri"))
    else {
        return recorded::invalid_grant();
    };
    let Some(issued) = desk.codes.iter_mut().find(|issued| issued.code == code) else {
        return recorded::invalid_grant();
    };
    // A code is good once (RFC 6749 section 4.1.2), for the redirect address it was issued to
    // (RFC 6749 section 4.1.3), and only with the verifier of its challenge (KC-364, KC-368).
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let verifier_ok = (43..=128).contains(&verifier.len()) && challenge == issued.challenge;
    if issued.used || issued.redirect_uri != redirect_uri || !verifier_ok {
        issued.used = true;
        return recorded::invalid_grant();
    }
    issued.used = true;
    let scopes = issued.scopes.join(" ");
    let answer = desk.code_answer;
    if answer == CodeAnswer::ServerError {
        return recorded::server_error();
    }
    let access = desk.next("access");
    desk.access_tokens.push(access.clone());
    let mut members = vec![
        ("access_token", quoted(&access)),
        ("expires_in", String::from("3599")),
    ];
    if answer != CodeAnswer::NoRefreshToken {
        let refresh = desk.next("refresh");
        desk.refresh_tokens.push(refresh.clone());
        members.push(("refresh_token", quoted(&refresh)));
    }
    members.push(("scope", quoted(&scopes)));
    members.push(("token_type", quoted("Bearer")));
    if answer != CodeAnswer::NoIdToken {
        members.push((
            "id_token",
            quoted(&id_token(desk, answer != CodeAnswer::NoSubject)),
        ));
    }
    if answer == CodeAnswer::RepeatedMember {
        members.push(("access_token", quoted("standin-access-again")));
    }
    recorded::tokens(&members)
}

fn refresh(desk: &mut Desk, token: Option<&str>) -> Answer {
    let live = token.is_some_and(|token| desk.refresh_tokens.iter().any(|known| known == token));
    if !live {
        return recorded::invalid_grant();
    }
    match desk.refresh_answer {
        RefreshAnswer::Token | RefreshAnswer::TokenAndRefreshToken => {
            let access = desk.next("access");
            desk.access_tokens.push(access.clone());
            let mut members = vec![
                ("access_token", quoted(&access)),
                ("expires_in", String::from("3599")),
            ];
            if desk.refresh_answer == RefreshAnswer::TokenAndRefreshToken {
                let rotated = desk.next("refresh");
                desk.refresh_tokens.push(rotated.clone());
                members.push(("refresh_token", quoted(&rotated)));
            }
            members.push(("token_type", quoted("Bearer")));
            recorded::tokens(&members)
        }
        RefreshAnswer::InvalidGrant => recorded::invalid_grant(),
        RefreshAnswer::InvalidRapt => recorded::invalid_rapt(),
        RefreshAnswer::InvalidClient => recorded::invalid_client(),
        RefreshAnswer::UnauthorizedClient => recorded::unauthorized_client(),
        RefreshAnswer::ServerError => recorded::server_error(),
    }
}

/// `POST /revoke` with the token in a form body (KC-175). Revoking any token of the account
/// ends every token of the account for the project (KC-388).
pub(crate) fn revoke_answer(desk: &Mutex<Desk>, form: &[(String, String)]) -> Answer {
    let desk = &mut *desk.lock().unwrap_or_else(PoisonError::into_inner);
    let token = form
        .iter()
        .find(|(name, _)| name == "token")
        .map(|(_, value)| value.as_str())
        .filter(|token| !token.is_empty());
    match desk.revoke_answer {
        RevokeAnswer::NoAnswer => {
            desk.withheld = desk.withheld.saturating_add(1);
            return recorded::revoked().after(Duration::from_secs(60));
        }
        RevokeAnswer::InvalidToken => return recorded::invalid_token(),
        RevokeAnswer::AsGoogle => {}
    }
    let Some(token) = token else {
        return recorded::no_token();
    };
    let known = desk.refresh_tokens.iter().any(|known| known == token)
        || desk.access_tokens.iter().any(|known| known == token);
    if !known {
        return recorded::invalid_token();
    }
    desk.refresh_tokens.clear();
    desk.access_tokens.clear();
    desk.revoked = desk.revoked.saturating_add(1);
    recorded::revoked()
}
