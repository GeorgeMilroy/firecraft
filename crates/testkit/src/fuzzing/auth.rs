//! The harnesses of sign-in's parsers (`firecraft-auth`): the key file and the signer's key
//! parser behind it, the answers of the token and token-information endpoints, a Google
//! sign-in's client file, code exchange, renewal and redirect request, what `gcloud` prints and
//! where it is looked for, and a pasted token.

use std::time::Duration;

use firecraft_auth::gcloud::MAX_OUTPUT_BYTES;
use firecraft_auth::gcloud::location::{candidates, working_directory};
use firecraft_auth::gcloud::outcome::{is_google_cloud_cli, read_print_token};
use firecraft_auth::google::redirect::head_end;
use firecraft_auth::google::request::new_sign_in_secrets;
use firecraft_auth::google::{
    ClientFileRefusal, ExchangeFailure, MAX_REQUEST_HEAD, Page, RedirectAddress, RedirectAnswer,
    RenewalStep, RequestVerdict, judge_request, read_client_file, read_exchange_answer,
    read_renewal_answer,
};
use firecraft_auth::pasted::{PastedTokenRefusal, read_pasted_token};
use firecraft_auth::token_answer::{TokenFailure, read_token_answer};
use firecraft_auth::token_info::{Account, Expiry, MAX_TOKEN_INFO_BYTES, read_token_info};
use firecraft_auth::{
    AccessToken, KeyFileProblem, MAX_KEY_FILE_BYTES, MAX_KEY_FILE_DEPTH, MAX_TOKEN_BYTES,
    import_key_file, read_key_file,
};
use firecraft_model::{Error, SecretBytes, UtcTime};
use firecraft_ports::{HostSystem, ProcessOutput, ProgramLocation, Random, Signer};

use super::{
    Outcome, Parts, check_code, check_located_if_placed, check_place, check_within, finish, pick,
    unreachable_in_harness,
};

/// The limits of every answer of the token endpoint, and of a key file and a client file
/// (SEC-061).
const ANSWER_BYTES: usize = 64 * 1024;
const ANSWER_DEPTH: usize = 16;

/// The longest lifetime a token is kept for, whatever an answer names (CON-050).
const LONGEST_LIFETIME: Duration = Duration::from_secs(12 * 60 * 60);

/// The device clock the token answer is read at: a fixed instant, so that a reproducer replays.
const DEVICE_NOW: UtcTime = UtcTime::from_millis_since_epoch(1_798_675_200_000);

/// Checks a token sign-in took from an answer: the shape of RFC 6750 within the token limit.
fn check_token(token: &AccessToken) {
    let bytes = token.expose();
    assert!(
        !bytes.is_empty() && bytes.len() <= MAX_TOKEN_BYTES,
        "a token outside its size limit was taken"
    );
    assert!(
        bytes.iter().all(|byte| byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'+' | b'/' | b'=')),
        "a token with a character a bearer token cannot hold was taken"
    );
}

/// Checks a lifetime taken from an answer: positive, and never longer than CON-050 allows.
fn check_lifetime(lifetime: Duration) {
    assert!(
        !lifetime.is_zero() && lifetime <= LONGEST_LIFETIME,
        "a token lifetime outside (0, 12 h] was taken"
    );
}

/// A service account key file (CON-010, CON-012, SEC-061): read with the limits of a key file,
/// then, as the application imports it, its `private_key` handed to `signer`, whose own key
/// parser reads it (the fuzz target and the test give the desktop adapter's signer). The input is
/// the file.
///
/// Holds: a file above 64 KiB or deeper than 16 is refused as such; a refusal of a file that is
/// not JSON or too deep names a place in it; an accepted file is within the limits and names a
/// service account and a project; the import agrees with the reading, and a key the signer
/// refuses is refused as a key, not as anything else.
pub fn key_file(data: &[u8], signer: &dyn Signer) -> Outcome {
    let file = SecretBytes::new(data.to_vec());
    let read = read_key_file(&file);
    drop(file);
    let contents = match read {
        Ok(contents) => contents,
        Err(refusal) => {
            assert_eq!(
                refusal.problem == KeyFileProblem::TooLarge,
                data.len() > MAX_KEY_FILE_BYTES,
                "a key file was refused as too large exactly when it is above 64 KiB"
            );
            if matches!(
                refusal.problem,
                KeyFileProblem::NotJson | KeyFileProblem::TooDeeplyNested
            ) {
                match refusal.location {
                    Some(at) => check_place(data, at.line, at.column),
                    None => unreachable_in_harness("a key file that is not JSON is not located"),
                }
            }
            let error = refusal.to_error();
            check_code(&error);
            check_located_if_placed(data, &error);
            return Outcome::Refused;
        }
    };
    check_within(data, MAX_KEY_FILE_BYTES, MAX_KEY_FILE_DEPTH);
    assert!(
        !contents.client_email.is_empty() && !contents.project_id.is_empty(),
        "a key file without its service account or project was accepted"
    );
    // The application's import: the same file, read again, the key handed to the signer.
    match finish(import_key_file(SecretBytes::new(data.to_vec()), signer)) {
        Ok(key) => {
            assert_eq!(
                key.client_email(),
                contents.client_email,
                "the import names another service account than the reading"
            );
            assert_eq!(key.project_id(), contents.project_id);
            assert!(
                !key.sealed().as_bytes().is_empty(),
                "the signer sealed nothing"
            );
            Outcome::Accepted
        }
        Err(error) => {
            check_code(&error);
            assert_eq!(
                error.code().as_str(),
                "auth.key_file.key_not_accepted",
                "a key the signer refused is refused as a key"
            );
            Outcome::Refused
        }
    }
}

/// The token endpoint's answer to the JWT bearer grant (CON-015, CON-053, SEC-061), with the
/// `Date` header that a refusal is judged by. The input is one byte for the status, the `Date`
/// value up to a line feed, and the body.
///
/// Holds: a token is taken only from a 200 answer within 64 KiB and depth 16, with the shape of a
/// bearer token and a lifetime in (0, 12 h]; every failure is an error with a stable code; a
/// clock judged wrong is more than the tolerance away from the device clock.
pub fn token_answer(data: &[u8]) -> Outcome {
    let mut parts = Parts::new(data);
    let status = parts.status();
    let date = parts.line();
    let body = parts.rest();
    let date = std::str::from_utf8(date).ok();
    match read_token_answer(status, body, date, DEVICE_NOW) {
        Ok(issued) => {
            assert_eq!(status, 200, "a token was taken from a refusal");
            check_within(body, ANSWER_BYTES, ANSWER_DEPTH);
            check_token(&issued.token);
            check_lifetime(issued.lifetime);
            Outcome::Accepted
        }
        Err(failure) => {
            if let TokenFailure::ClockWrong { device, server } = failure {
                let apart = device
                    .millis_since_epoch()
                    .abs_diff(server.millis_since_epoch());
                assert!(
                    u128::from(apart) > firecraft_auth::token_answer::CLOCK_TOLERANCE.as_millis(),
                    "a clock within the tolerance was judged wrong"
                );
            }
            check_code(&failure.to_error());
            Outcome::Refused
        }
    }
}

/// The token-information answer for a token `gcloud` printed (CON-020, CON-021, SEC-061). The
/// input is one byte for the status (with one value standing for a call that failed) and the
/// body.
///
/// Holds: nothing is learned from a failed call, another status, an answer above 64 KiB or one
/// that is not JSON within its limits; a learned lifetime is at most 12 hours.
pub fn token_info(data: &[u8]) -> Outcome {
    let mut parts = Parts::new(data);
    let choice = parts.byte();
    let status = Parts::new(&[choice]).status();
    let body = parts.rest();
    let answer = (choice != u8::MAX).then_some((status, body));
    let info = read_token_info(answer);
    let learned = info.expiry != Expiry::Assumed || info.account != Account::Unknown;
    if learned {
        assert!(answer.is_some(), "something was learned from a failed call");
        assert_eq!(status, 200, "something was learned from a refusal");
        check_within(body, MAX_TOKEN_INFO_BYTES, ANSWER_DEPTH);
    }
    if let Expiry::Learned(lifetime) = info.expiry {
        assert!(
            lifetime <= LONGEST_LIFETIME,
            "a lifetime above 12 hours was learned"
        );
    }
    if let Account::Known(address) = &info.account {
        assert!(!address.is_empty(), "an empty address was learned");
    }
    Outcome::of(learned)
}

/// The OAuth client file a user supplies for Google sign-in (CON-129, SEC-061). The input is the
/// file.
///
/// Holds: the limits of a key file; refusals that point into the file name a place in it; an
/// accepted client has an ID of 1 to 256 bytes of the allowed characters and a secret of 1 to
/// 256 bytes of printable ASCII without a space.
pub fn oauth_client_file(data: &[u8]) -> Outcome {
    match read_client_file(&SecretBytes::new(data.to_vec())) {
        Ok((id, secret)) => {
            check_within(data, MAX_KEY_FILE_BYTES, MAX_KEY_FILE_DEPTH);
            let id = id.as_str();
            assert!(
                !id.is_empty() && id.len() <= 256,
                "a client ID outside 1 to 256 bytes was accepted"
            );
            assert!(
                id.bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')),
                "a client ID with a character outside its alphabet was accepted"
            );
            let secret = secret.expose();
            assert!(
                !secret.is_empty() && secret.len() <= 256,
                "a client secret outside 1 to 256 bytes was accepted"
            );
            assert!(
                secret.iter().all(|byte| byte.is_ascii_graphic()),
                "a client secret with a space or a character outside printable ASCII was accepted"
            );
            Outcome::Accepted
        }
        Err(refusal) => {
            assert_eq!(
                refusal == ClientFileRefusal::TooLarge,
                data.len() > MAX_KEY_FILE_BYTES,
                "a client file was refused as too large exactly when it is above 64 KiB"
            );
            match refusal {
                ClientFileRefusal::TooDeeplyNested(at)
                | ClientFileRefusal::NotJson(at)
                | ClientFileRefusal::RepeatedMember(at) => check_place(data, at.line, at.column),
                _ => {}
            }
            let error = refusal.to_error();
            check_code(&error);
            check_located_if_placed(data, &error);
            Outcome::Refused
        }
    }
}

/// The token endpoint's answer to the exchange of a sign-in's code, the ID token's payload
/// included (CON-131, KC-375, SEC-061). The input is one byte for the status, and the body.
///
/// Holds: what is taken comes from a 200 answer within 64 KiB and depth 16, with a bearer token,
/// a lifetime in (0, 12 h] and a subject; every failure has a stable code.
pub fn exchange_answer(data: &[u8]) -> Outcome {
    let mut parts = Parts::new(data);
    let status = parts.status();
    let body = parts.rest();
    match read_exchange_answer(status, body) {
        Ok(exchanged) => {
            assert_eq!(status, 200, "an exchange was taken from a refusal");
            check_within(body, ANSWER_BYTES, ANSWER_DEPTH);
            check_token(&exchanged.access.token);
            check_lifetime(exchanged.access.lifetime);
            Outcome::Accepted
        }
        Err(failure) => {
            if matches!(
                failure,
                ExchangeFailure::NotBearer
                    | ExchangeFailure::MissingIdToken
                    | ExchangeFailure::InvalidSubject
                    | ExchangeFailure::RepeatedMember
                    | ExchangeFailure::Malformed
            ) {
                assert_eq!(status, 200, "a refusal was read as a malformed success");
            }
            check_code(&failure.to_error());
            Outcome::Refused
        }
    }
}

/// Stands in for the store's proof that a rotated refresh token was written
/// (`firecraft_store::keeping::Written`): the harness stores nothing and takes the access token
/// only to check it.
struct NothingToKeep;

impl firecraft_auth::google::Kept for NothingToKeep {}

/// The token endpoint's answer to a renewal with a refresh token (CON-135, SEC-061). The input
/// is one byte for the status, and the body.
///
/// Holds: a token is taken only from a 200 answer within 64 KiB and depth 16, with a bearer token
/// and a lifetime in (0, 12 h]; every failure has a stable code.
pub fn renewal_answer(data: &[u8]) -> Outcome {
    let mut parts = Parts::new(data);
    let status = parts.status();
    let body = parts.rest();
    match read_renewal_answer(status, body) {
        Ok(renewal) => {
            assert_eq!(status, 200, "a renewal was taken from a refusal");
            check_within(body, ANSWER_BYTES, ANSWER_DEPTH);
            let issued = match renewal.into_step() {
                RenewalStep::Ready(issued) => issued,
                RenewalStep::StoreFirst(rotated) => {
                    let (_refresh, pending) = rotated.hand_over();
                    pending.stored(NothingToKeep)
                }
            };
            check_token(&issued.token);
            check_lifetime(issued.lifetime);
            Outcome::Accepted
        }
        Err(failure) => {
            check_code(&failure.to_error());
            Outcome::Refused
        }
    }
}

/// A random source that gives the same bytes every time, so that a sign-in's `state` is known to
/// the corpus and a reproducer replays.
struct FixedRandom;

/// The byte [`FixedRandom`] fills with. The `state` it gives is 43 characters of base64url:
/// `Wlpa` ten times, then `Wlo`.
pub const REDIRECT_STATE_BYTE: u8 = 0x5a;

impl Random for FixedRandom {
    fn fill(&self, buffer: &mut [u8]) -> Result<(), Error> {
        buffer.fill(REDIRECT_STATE_BYTE);
        Ok(())
    }
}

/// The port the redirect listener of the harness listens on.
pub const REDIRECT_PORT: u16 = 53_682;

/// What the redirect listener of a Google sign-in reads from one connection (SEC-127, SEC-061):
/// the request line and headers, read up to 8 KiB, as the sign-in's `serve` reads them, judged
/// for a sign-in whose `state` is [`FixedRandom`]'s. The input is the bytes the connection
/// carries.
///
/// Holds: nothing beyond 8 KiB is read, and a head longer than that is never judged; the answer
/// is one of the three fixed pages, so nothing of the request is echoed; a code is taken only
/// with the sign-in's `state`.
pub fn redirect_request(data: &[u8]) -> Outcome {
    let (_verifier, state) = match new_sign_in_secrets(&FixedRandom) {
        Ok(secrets) => secrets,
        Err(_) => unreachable_in_harness("the fixed random source failed"),
    };
    let redirect = RedirectAddress::new(REDIRECT_PORT);
    // A head as the listener reads it: never more than its limit.
    let window = data.get(..MAX_REQUEST_HEAD).unwrap_or(data);
    let verdict = head_end(window)
        .and_then(|end| window.get(..end))
        .map(|head| judge_request(head, redirect, &state));
    // Judged whole, a head above the limit is ignored.
    if data.len() > MAX_REQUEST_HEAD {
        assert!(
            matches!(
                judge_request(data, redirect, &state),
                RequestVerdict::NotFound
            ),
            "a head above 8 KiB was judged"
        );
    }
    let Some(verdict) = verdict else {
        return Outcome::Refused;
    };
    let page = verdict.page();
    let response = page.response();
    let fixed = [Page::NotFound, Page::Success, Page::Failure]
        .into_iter()
        .any(|known| known.response() == response);
    assert!(
        fixed,
        "the listener answered with something but its fixed pages"
    );
    match verdict {
        RequestVerdict::Ends(RedirectAnswer::Code(code)) => {
            assert!(!code.expose().is_empty(), "an empty code was taken");
            assert_eq!(page, Page::Success);
            Outcome::Accepted
        }
        RequestVerdict::Ends(_) | RequestVerdict::Unexpected => {
            assert_eq!(page, Page::Failure);
            Outcome::Refused
        }
        RequestVerdict::NotFound => {
            assert_eq!(page, Page::NotFound);
            Outcome::Refused
        }
    }
}

/// The exit codes a harness gives a run of `gcloud`, chosen by one byte; `None` stands for a
/// program that was stopped.
const EXIT_CODES: [Option<i32>; 6] = [Some(0), Some(0), Some(1), Some(2), None, Some(-1)];

/// What `gcloud` prints, for `print-access-token` and for `version --format=json` (CON-021,
/// SEC-118, SEC-121, SEC-061). The input is one byte for the exit code, three for the length of
/// standard output (little-endian), standard output, and standard error.
///
/// Holds: a stream above 64 KiB gives no token and does not pass as the Google Cloud CLI; a token
/// comes only from a run that exited with 0 and has a bearer token's shape.
pub fn gcloud_output(data: &[u8]) -> Outcome {
    let mut parts = Parts::new(data);
    let choice = pick(parts.byte(), EXIT_CODES.len());
    let exit_code = EXIT_CODES.get(choice).copied().flatten();
    let stdout_len = parts.length();
    let stdout = parts.take(stdout_len).to_vec();
    let stderr = parts.rest().to_vec();
    let over = stdout.len() > MAX_OUTPUT_BYTES || stderr.len() > MAX_OUTPUT_BYTES;
    let output = ProcessOutput {
        exit_code,
        stdout: SecretBytes::new(stdout),
        stderr: SecretBytes::new(stderr),
    };
    let token = read_print_token(&output);
    let cli = is_google_cloud_cli(&output);
    if over {
        assert!(
            token.is_err() && !cli,
            "a stream above 64 KiB was read as a token or as the Google Cloud CLI"
        );
    }
    match &token {
        Ok(token) => {
            assert_eq!(exit_code, Some(0), "a token was taken from a failed run");
            check_token(token);
        }
        Err(failure) => check_code(&failure.to_error()),
    }
    if cli {
        assert_eq!(
            exit_code,
            Some(0),
            "a failed run passed as the Google Cloud CLI"
        );
        check_within(output.stdout.expose(), MAX_OUTPUT_BYTES, 16);
    }
    Outcome::of(token.is_ok() || cli)
}

/// The systems whose rules a location is read by, chosen by one byte.
const SYSTEMS: [HostSystem; 3] = [HostSystem::Windows, HostSystem::MacOs, HostSystem::Linux];

/// Where `gcloud` is looked for and a location the user types (CON-125, SEC-117, SEC-126): the
/// `PATH` and home folder the environment gives, and a typed location. The input is one byte for
/// the system, `PATH` up to a line feed, the home folder up to a line feed (none when empty), and
/// the typed location.
///
/// Holds: every candidate is a location the rules accept, read again the same, once each; a
/// typed location has a working directory exactly when the rules accept it, and that directory
/// is the start of the location.
pub fn gcloud_search(data: &[u8]) -> Outcome {
    let mut parts = Parts::new(data);
    let choice = pick(parts.byte(), SYSTEMS.len());
    let system = SYSTEMS.get(choice).copied().unwrap_or(HostSystem::Linux);
    let path = String::from_utf8_lossy(parts.line()).into_owned();
    let home = String::from_utf8_lossy(parts.line()).into_owned();
    let typed = String::from_utf8_lossy(parts.rest()).into_owned();
    let home = (!home.is_empty()).then_some(home.as_str());
    let found = candidates(system, Some(&path), home);
    for (index, candidate) in found.iter().enumerate() {
        assert_eq!(candidate.system(), system);
        let again = ProgramLocation::new(system, candidate.as_str());
        assert!(
            again.is_ok_and(|again| again.as_str() == candidate.as_str()),
            "a candidate the rules refuse when read again"
        );
        let repeated = found
            .iter()
            .take(index)
            .any(|earlier| earlier.as_str() == candidate.as_str());
        assert!(!repeated, "a candidate was offered twice");
    }
    let accepted = ProgramLocation::new(system, &typed).is_ok();
    match working_directory(system, &typed) {
        Some(folder) => {
            assert!(accepted, "a refused location was given a working directory");
            assert!(
                typed.starts_with(&folder),
                "the working directory is not the start of the location"
            );
        }
        None => assert!(!accepted, "an accepted location has no working directory"),
    }
    Outcome::of(accepted || !found.is_empty())
}

/// A token the user pastes (CON-026, SEC-061). The input is the pasted text.
///
/// Holds: white space around the text is all that is removed; a text of more than 8 KiB once
/// trimmed is refused as too long, an empty one as empty; a token taken has a bearer token's
/// shape.
pub fn pasted_token(data: &[u8]) -> Outcome {
    let trimmed = data.trim_ascii();
    match read_pasted_token(SecretBytes::new(data.to_vec())) {
        Ok(token) => {
            check_token(&token);
            assert_eq!(token.expose(), trimmed, "more than white space was removed");
            Outcome::Accepted
        }
        Err(refusal) => {
            assert_eq!(refusal == PastedTokenRefusal::Empty, trimmed.is_empty());
            assert_eq!(
                refusal == PastedTokenRefusal::TooLong,
                trimmed.len() > MAX_TOKEN_BYTES,
                "a paste was refused as too long exactly when it is above 8 KiB"
            );
            check_code(&refusal.to_error());
            Outcome::Refused
        }
    }
}
