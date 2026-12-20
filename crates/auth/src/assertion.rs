//! The signed assertion of the JWT bearer grant (KC-001, KC-261, CON-011).
//!
//! The header is `{"alg":"RS256","typ":"JWT"}`, with the key's id as `kid` when the key file
//! named one (KC-261 lets it be there). The claims are `iss`, the service account; `scope`, the
//! scopes separated by spaces; `aud`, always the constant token endpoint, whatever the key file's
//! `token_uri` says (CON-011); and `iat` and `exp`, in whole seconds from the `Clock` port, one
//! hour apart (KC-001). Header and claims are encoded in base64url without padding, joined by a
//! dot, and those bytes are what the `Signer` port signs.

use std::time::Duration;

use firecraft_model::secret::erase;
use firecraft_model::{Category, Error, SecretBytes, UtcTime, error_code};
use firecraft_ports::{Clock, DestinationClass, HttpRequest, Method, Signer, Url};

use crate::base64::encode_url_safe;
use crate::json::write_string;
use crate::key_file::ServiceAccountKey;
use crate::scopes::ScopeSet;

/// Google's token endpoint, the only place a service account's tokens are requested from
/// (CON-011, KC-001). A constant of the application: never read from a key file.
pub const TOKEN_ENDPOINT: &str = "https://oauth2.googleapis.com/token";

/// The `grant_type` of the JWT bearer grant (KC-001).
pub const JWT_BEARER_GRANT_TYPE: &str = "urn:ietf:params:oauth:grant-type:jwt-bearer";

/// The content type of the token request.
pub const FORM_CONTENT_TYPE: &str = "application/x-www-form-urlencoded";

/// How long an assertion is valid: `exp` is this long after `iat`, the most Google allows
/// (KC-001, KC-262).
pub const ASSERTION_LIFETIME: Duration = Duration::from_secs(3600);

/// A signed assertion. It lets its holder obtain tokens for an hour, so it is a secret like the
/// tokens themselves (SEC-040): it cannot be printed, and leaves only in the form body.
pub struct SignedAssertion(SecretBytes);

impl SignedAssertion {
    /// The assertion: header, claims and signature, encoded and joined by dots.
    #[must_use]
    pub fn expose(&self) -> &[u8] {
        self.0.expose()
    }

    /// The body of the token request: `grant_type=â€¦&assertion=â€¦`. An assertion is base64url
    /// and dots, which a form body carries without escaping.
    #[must_use]
    pub fn form_body(&self) -> SecretBytes {
        const GRANT: &str = "grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer";
        const ASSERTION: &str = "&assertion=";
        let length = GRANT
            .len()
            .saturating_add(ASSERTION.len())
            .saturating_add(self.0.len());
        let mut body = Vec::with_capacity(length);
        body.extend_from_slice(GRANT.as_bytes());
        body.extend_from_slice(ASSERTION.as_bytes());
        body.extend_from_slice(self.0.expose());
        SecretBytes::new(body)
    }

    /// The token request (CON-011, KC-001): a `POST` to the constant [`TOKEN_ENDPOINT`] with the
    /// form content type and [`SignedAssertion::form_body`] as its body, handed to the request as
    /// a secret, so that it is held in memory that erases itself and never in a plain buffer
    /// (SEC-005).
    ///
    /// # Errors
    ///
    /// None in practice: the endpoint and the header are constants. An `Internal` error should
    /// the endpoint ever not parse, and the request's own error should it refuse the header.
    pub fn token_request(&self) -> Result<HttpRequest, Error> {
        let url = Url::parse(TOKEN_ENDPOINT)
            .map_err(|_| Error::new(Category::Internal, error_code!("auth.assertion.endpoint")))?;
        Ok(
            HttpRequest::new(DestinationClass::RealProject, Method::Post, url)?
                .with_header("content-type", FORM_CONTENT_TYPE)?
                .with_secret_body(self.form_body()),
        )
    }
}

impl std::fmt::Debug for SignedAssertion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SignedAssertion(<redacted>)")
    }
}

/// The JSON of the header.
fn header(key: &ServiceAccountKey) -> Vec<u8> {
    let mut out = br#"{"alg":"RS256","typ":"JWT""#.to_vec();
    if let Some(id) = key.key_id() {
        out.extend_from_slice(br#","kid":"#);
        write_string(&mut out, id);
    }
    out.push(b'}');
    out
}

/// The JSON of the claims for a token requested at `now`.
fn claims(key: &ServiceAccountKey, scopes: ScopeSet, now: UtcTime) -> Result<Vec<u8>, Error> {
    let issued = now.millis_since_epoch().div_euclid(1000);
    let lifetime = i64::try_from(ASSERTION_LIFETIME.as_secs()).unwrap_or(i64::MAX);
    let expires = issued.checked_add(lifetime).ok_or_else(|| {
        Error::new(
            Category::Internal,
            error_code!("auth.assertion.clock_out_of_range"),
        )
    })?;
    let mut out = br#"{"iss":"#.to_vec();
    write_string(&mut out, key.client_email());
    out.extend_from_slice(br#","scope":"#);
    write_string(&mut out, &scopes.scopes().join(" "));
    out.extend_from_slice(br#","aud":"#);
    write_string(&mut out, TOKEN_ENDPOINT);
    out.extend_from_slice(format!(r#","iat":{issued},"exp":{expires}}}"#).as_bytes());
    Ok(out)
}

/// The bytes the signer signs for a token requested at `now`: the encoded header and claims,
/// joined by a dot.
///
/// # Errors
///
/// `InvalidInput` for an empty scope set, which the endpoint refuses (KC-264); `Internal` for a
/// clock so far from the present that the expiry cannot be written.
pub fn signing_input(
    key: &ServiceAccountKey,
    scopes: ScopeSet,
    now: UtcTime,
) -> Result<Vec<u8>, Error> {
    if scopes.is_empty() {
        return Err(Error::new(
            Category::InvalidInput,
            error_code!("auth.assertion.no_scope"),
        ));
    }
    let header = header(key);
    let claims = claims(key, scopes, now)?;
    let mut out = Vec::new();
    encode_url_safe(&header, &mut out);
    out.push(b'.');
    encode_url_safe(&claims, &mut out);
    Ok(out)
}

/// Builds the assertion for `key` and `scopes`, with `iat` and `exp` from `clock`, and has
/// `signer` sign it.
///
/// # Errors
///
/// As [`signing_input`], and whatever the signer returns.
pub async fn sign_assertion(
    signer: &dyn Signer,
    clock: &dyn Clock,
    key: &ServiceAccountKey,
    scopes: ScopeSet,
) -> Result<SignedAssertion, Error> {
    let input = signing_input(key, scopes, clock.now_utc())?;
    let mut signature = signer.sign(key.sealed(), &input).await?;
    let mut assertion = input;
    assertion.push(b'.');
    // `encode_url_safe` reserves the signature's room before writing it, so the buffer does not
    // move once it holds the whole assertion.
    encode_url_safe(&signature, &mut assertion);
    // The signature lets its holder obtain tokens as the assertion does: the signer's buffer is
    // erased as soon as it is encoded (SEC-005).
    erase(&mut signature);
    Ok(SignedAssertion(SecretBytes::new(assertion)))
}

#[cfg(test)]
#[allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the sizes and offsets here are small and fixed by the test"
)]
mod tests {
    use firecraft_model::{Category, Error, UtcTime, error_code};
    use firecraft_ports::Clock;
    use firecraft_ports::fakes::FakeClock;
    use firecraft_testkit::covers;
    use firecraft_testkit::signer::RecordingSigner;

    use super::{TOKEN_ENDPOINT, sign_assertion, signing_input};
    use crate::key_file::ServiceAccountKey;
    use crate::scopes::{Access, ScopeNeed, ScopeSet, scopes_for};
    use crate::test_support::{CLIENT_EMAIL, PROJECT_ID, run, shows_part_of};

    /// 2026-12-25T12:00:00.750Z.
    const NOW_MS: i64 = 1_798_200_000_750;

    fn key(key_id: Option<&str>) -> ServiceAccountKey {
        ServiceAccountKey::from_parts(
            CLIENT_EMAIL.to_owned(),
            PROJECT_ID.to_owned(),
            key_id.map(str::to_owned),
            firecraft_ports::SealedSigningKey::from_bytes(b"test-sealed-key/1".to_vec()),
        )
    }

    #[test]
    fn the_assertion_does_not_depend_on_the_key_files_project() {
        // The token a key brings is not tied to the project its file names, which is what lets
        // a connection reach further projects with the same service account.
        covers!("CON-014");
        let scopes = scopes_for(ScopeNeed::Firestore, Access::ReadWrite);
        let now = UtcTime::from_millis_since_epoch(NOW_MS);
        let other = ServiceAccountKey::from_parts(
            CLIENT_EMAIL.to_owned(),
            "demo-other-project".to_owned(),
            Some("0123abcd".to_owned()),
            firecraft_ports::SealedSigningKey::from_bytes(b"test-sealed-key/1".to_vec()),
        );
        let own = signing_input(&key(Some("0123abcd")), scopes, now).unwrap();
        assert_eq!(own, signing_input(&other, scopes, now).unwrap());
        let text: String = own.split(|byte| *byte == b'.').map(decode).collect();
        // The project appears only as part of the account's address, never as a claim of its own.
        assert!(
            !text.contains("demo-other-project") && !text.contains("project_id"),
            "{text}"
        );
    }

    /// Decodes one base64url part of a JWT, as a verifier would.
    fn decode(part: &[u8]) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
        let mut bits = 0_u32;
        let mut count = 0;
        let mut out = Vec::new();
        for byte in part {
            let value = ALPHABET.iter().position(|a| a == byte).unwrap();
            bits = bits << 6 | u32::try_from(value).unwrap();
            count += 6;
            if count >= 8 {
                count -= 8;
                out.push(u8::try_from((bits >> count) & 0xff).unwrap());
            }
        }
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn header_and_claims_are_those_of_the_register() {
        covers!("CON-011", "CON-013");
        let scopes = scopes_for(ScopeNeed::RealtimeDatabaseData, Access::ReadWrite);
        let now = UtcTime::from_millis_since_epoch(NOW_MS);
        let input = signing_input(&key(Some("0123abcd")), scopes, now).unwrap();
        let parts: Vec<&[u8]> = input.split(|byte| *byte == b'.').collect();
        assert_eq!(parts.len(), 2);
        assert!(!input.contains(&b'='), "no padding");
        assert_eq!(
            decode(parts[0]),
            r#"{"alg":"RS256","typ":"JWT","kid":"0123abcd"}"#
        );
        assert_eq!(
            decode(parts[1]),
            format!(
                r#"{{"iss":"{CLIENT_EMAIL}","scope":"https://www.googleapis.com/auth/userinfo.email https://www.googleapis.com/auth/firebase.database","aud":"https://oauth2.googleapis.com/token","iat":1798200000,"exp":1798203600}}"#
            )
        );
        // Without a key id the header is exactly the one of KC-261.
        let input = signing_input(&key(None), scopes, now).unwrap();
        let header = input.split(|byte| *byte == b'.').next().unwrap();
        assert_eq!(decode(header), r#"{"alg":"RS256","typ":"JWT"}"#);
        assert_eq!(TOKEN_ENDPOINT, "https://oauth2.googleapis.com/token");
    }

    #[test]
    fn times_come_from_the_clock_and_the_signer_signs_exactly_header_and_claims() {
        covers!("CON-011", "CON-012");
        let signer = RecordingSigner::new();
        let clock = FakeClock::new(UtcTime::from_millis_since_epoch(NOW_MS));
        let scopes = scopes_for(ScopeNeed::Firestore, Access::ReadOnly);
        let key = key(None);
        let assertion = run(sign_assertion(&signer, &clock, &key, scopes)).unwrap();
        let calls = signer.sign_calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].key, key.sealed().as_bytes());
        let expected = signing_input(&key, scopes, clock.now_utc()).unwrap();
        assert_eq!(calls[0].message, expected);
        // The assertion is header.claims.signature, the signature the signer returned.
        let signature = RecordingSigner::signature_for(key.sealed(), &expected);
        let mut encoded = Vec::new();
        crate::base64::encode_url_safe(&signature, &mut encoded);
        let mut whole = expected.clone();
        whole.push(b'.');
        whole.extend_from_slice(&encoded);
        assert_eq!(assertion.expose(), whole);
        assert_eq!(decode(&encoded), String::from_utf8(signature).unwrap());

        // An hour later the claims move with the clock.
        clock.advance(std::time::Duration::from_secs(3600));
        run(sign_assertion(&signer, &clock, &key, scopes)).unwrap();
        let later = signer.sign_calls()[1].message.clone();
        let claims = decode(later.split(|byte| *byte == b'.').nth(1).unwrap());
        assert!(
            claims.contains(r#""iat":1798203600,"exp":1798207200"#),
            "{claims}"
        );
    }

    #[test]
    fn the_form_body_carries_the_grant_and_the_assertion_and_nothing_shows_it() {
        covers!("CON-011", "SEC-040");
        let signer = RecordingSigner::new();
        let clock = FakeClock::new(UtcTime::from_millis_since_epoch(NOW_MS));
        let scopes = scopes_for(ScopeNeed::Firestore, Access::ReadWrite);
        let assertion = run(sign_assertion(&signer, &clock, &key(None), scopes)).unwrap();
        let body = assertion.form_body();
        let text = std::str::from_utf8(body.expose()).unwrap();
        let jwt = std::str::from_utf8(assertion.expose()).unwrap();
        assert_eq!(
            text,
            format!(
                "grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer&assertion={jwt}"
            )
        );
        let shown = format!("{assertion:?} {body:?}");
        assert!(!shows_part_of(&shown, jwt, 8), "{shown}");
    }

    /// The token request: a `POST` to the constant endpoint with the form content type, and the
    /// form body handed over as a secret (CON-011, SEC-005).
    #[test]
    fn the_token_request_carries_the_form_body_to_the_constant_endpoint() {
        covers!("CON-011", "SEC-005", "SEC-040");
        let signer = RecordingSigner::new();
        let clock = FakeClock::new(UtcTime::from_millis_since_epoch(NOW_MS));
        let scopes = scopes_for(ScopeNeed::Firestore, Access::ReadWrite);
        let assertion = run(sign_assertion(&signer, &clock, &key(None), scopes)).unwrap();
        let request = assertion.token_request().unwrap();
        assert_eq!(request.method(), firecraft_ports::Method::Post);
        assert_eq!(request.url().as_str(), TOKEN_ENDPOINT);
        assert_eq!(
            request.class(),
            firecraft_ports::DestinationClass::RealProject
        );
        assert_eq!(request.body(), assertion.form_body().expose());
        assert_eq!(request.headers().len(), 1);
        assert_eq!(request.headers()[0].name(), "content-type");
        assert_eq!(
            request.headers()[0].value(),
            super::FORM_CONTENT_TYPE.as_bytes()
        );
        let jwt = std::str::from_utf8(assertion.expose()).unwrap();
        assert!(!shows_part_of(&format!("{request:?}"), jwt, 8));
    }

    #[test]
    fn an_empty_scope_set_and_a_signer_failure_are_errors() {
        covers!("CON-013");
        let signer = RecordingSigner::new();
        let clock = FakeClock::new(UtcTime::from_millis_since_epoch(NOW_MS));
        let error = run(sign_assertion(&signer, &clock, &key(None), ScopeSet::NONE)).unwrap_err();
        assert_eq!(error.code(), error_code!("auth.assertion.no_scope"));
        assert!(signer.sign_calls().is_empty());
        let refused = Error::new(Category::Internal, error_code!("test.signer_down"));
        signer.fail_next_sign(refused.clone());
        let scopes = scopes_for(ScopeNeed::Firestore, Access::ReadWrite);
        assert_eq!(
            run(sign_assertion(&signer, &clock, &key(None), scopes)).unwrap_err(),
            refused
        );
    }
}
