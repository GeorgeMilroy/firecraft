use firecraft_model::SecretBytes;
use firecraft_ports::ProcessOutput;
use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

use super::{
    GcloudFailure, LOGIN_COMMAND, PRINT_TOKEN_COMMAND, is_google_cloud_cli, read_print_token,
};
use crate::gcloud::{MAX_OUTPUT_BYTES, PRINT_TOKEN_ARGS, VERSION_ARGS};
use crate::test_support::shows_part_of;

fn output(exit_code: Option<i32>, stdout: &[u8], stderr: &[u8]) -> ProcessOutput {
    ProcessOutput {
        exit_code,
        stdout: SecretBytes::new(stdout.to_vec()),
        stderr: SecretBytes::new(stderr.to_vec()),
    }
}

#[test]
fn the_arguments_are_constant() {
    covers!("CON-021", "SEC-011", "SEC-118");
    assert_eq!(
        PRINT_TOKEN_ARGS,
        ["auth", "application-default", "print-access-token"]
    );
    assert_eq!(VERSION_ARGS, ["version", "--format=json"]);
    assert_eq!(LOGIN_COMMAND, "gcloud auth application-default login");
    assert_eq!(
        PRINT_TOKEN_COMMAND,
        format!("gcloud {}", PRINT_TOKEN_ARGS.join(" "))
    );
}

#[test]
fn a_successful_run_gives_the_token_it_printed() {
    covers!("CON-021");
    let token = read_print_token(&output(Some(0), b"test-token-9.x_y\n", b"")).unwrap();
    assert_eq!(token.expose(), b"test-token-9.x_y");
    // Warnings on standard error do not matter when the run succeeded.
    assert!(read_print_token(&output(Some(0), b"test-token\n", b"WARNING: something\n")).is_ok());
}

#[test]
fn no_token_shows_a_command_to_run_never_what_gcloud_wrote() {
    covers!("CON-022", "SEC-121");
    let secret_line = "ERROR: test-secret-material-0123456789 was refused";
    let cases = [
        // Not signed in: a non-zero exit (KC-282 is open; see `unsettled`).
        (
            output(Some(1), b"", secret_line.as_bytes()),
            GcloudFailure::NotSignedIn,
        ),
        // Exit 0 without a token, or with something that is not one.
        (output(Some(0), b"", b""), GcloudFailure::NoToken),
        (output(Some(0), b"two words\n", b""), GcloudFailure::NoToken),
        (output(Some(0), b"a\nb\n", b""), GcloudFailure::NoToken),
        // Stopped before it exited.
        (output(None, b"test-token\n", b""), GcloudFailure::NoToken),
        // A stream larger than the limit is not read.
        (
            output(Some(0), &vec![b'a'; MAX_OUTPUT_BYTES + 1], b""),
            GcloudFailure::NoToken,
        ),
        (
            output(Some(1), b"", &vec![b'e'; MAX_OUTPUT_BYTES + 1]),
            GcloudFailure::NoToken,
        ),
    ];
    for (run, expected) in cases {
        let failure = read_print_token(&run).unwrap_err();
        assert_eq!(failure, expected);
        let error = failure.to_error();
        let shown = format!("{failure:?} {error} {error:?} {}", failure.command());
        assert!(!shows_part_of(&shown, secret_line, 6), "{shown}");
    }
    assert_eq!(GcloudFailure::NotFound.command(), LOGIN_COMMAND);
    assert_eq!(GcloudFailure::NotSignedIn.command(), LOGIN_COMMAND);
    assert_eq!(GcloudFailure::NoToken.command(), PRINT_TOKEN_COMMAND);
}

#[test]
fn a_missing_or_signed_out_gcloud_needs_attention() {
    covers!("CON-053", "CON-022");
    assert!(GcloudFailure::NotFound.needs_attention());
    assert!(GcloudFailure::NotSignedIn.needs_attention());
    assert!(!GcloudFailure::NoToken.needs_attention());
    assert_eq!(
        GcloudFailure::NotSignedIn.to_error().code().as_str(),
        "auth.gcloud.not_signed_in"
    );
    assert_eq!(
        GcloudFailure::NotFound.to_error().code().as_str(),
        "auth.gcloud.not_found"
    );
}

#[test]
fn only_a_version_answer_that_names_the_sdk_confirms_the_cli() {
    covers!("SEC-118");
    let named = br#"{"Google Cloud SDK": "500.0.0", "core": "2026.01.01"}"#;
    assert!(is_google_cloud_cli(&output(Some(0), named, b"")));
    assert!(!is_google_cloud_cli(&output(Some(1), named, b"")));
    assert!(!is_google_cloud_cli(&output(None, named, b"")));
    assert!(!is_google_cloud_cli(&output(Some(0), b"{}", b"")));
    assert!(!is_google_cloud_cli(&output(
        Some(0),
        b"Google Cloud SDK 500.0.0\n",
        b""
    )));
    let mut padded = named.to_vec();
    padded.extend(vec![b' '; MAX_OUTPUT_BYTES]);
    assert!(!is_google_cloud_cli(&output(Some(0), &padded, b"")));
}

proptest! {
    #![proptest_config(config(512))]

    #[test]
    fn any_run_has_one_meaning_and_shows_nothing_it_wrote(
        exit_code in prop::option::of(any::<i32>()),
        stdout in prop::collection::vec(any::<u8>(), 0..64),
        stderr in prop::collection::vec(any::<u8>(), 0..64),
    ) {
        covers!(P: "CON-022", "SEC-121");
        let run = output(exit_code, &stdout, &stderr);
        match read_print_token(&run) {
            Ok(token) => {
                prop_assert_eq!(exit_code, Some(0));
                prop_assert!(!token.expose().is_empty());
            }
            Err(failure) => {
                let shown = format!("{:?} {}", failure, failure.to_error());
                let text = String::from_utf8_lossy(&stderr).into_owned();
                prop_assert!(text.chars().count() < 12 || !shows_part_of(&shown, &text, 12));
            }
        }
    }
}
