//! The parts of reading `gcloud` that rest on register entries not yet settled. Each function
//! here states the assumption it makes, and its tests state it again; when an entry is settled,
//! this module and its tests change and nothing else.
//!
//! - KC-281 (Inferred): `print-access-token` writes the token alone on standard output, followed
//!   by a line break. [`token_from_stdout`] takes the output as the token once one trailing line
//!   break is removed.
//! - KC-282 (Open): the exit status and the message of `print-access-token` when there are no
//!   Application Default Credentials, or their session expired, are not recorded.
//!   [`RECORDED_PATTERNS`] is therefore empty, and [`classify_failure`] assumes that a run that
//!   exits with a non-zero status is not signed in: the command shown is then the sign-in of
//!   CON-022, which is also what an expired session needs (KC-290).
//! - KC-350 (Open): which member of `gcloud version --format=json` names the Google Cloud SDK.
//!   [`names_google_cloud_sdk`] assumes a member named [`SDK_MEMBER`] whose value is the version,
//!   a non-empty string.
//! - KC-356 (Inferred): a Mac app started from Finder, the Dock or `open` does not get the `PATH`
//!   of the user's shell. [`macos_fixed_folders`] therefore adds the Homebrew and installer
//!   folders to the search on macOS, after `PATH`. Should the entry prove wrong, searching them
//!   still finds nothing `PATH` would not, in a later place.

use firecraft_model::SecretBytes;

use super::location::{HostSystem, MACOS_FOLDERS, MACOS_HOME_FOLDER, is_local_absolute};
use super::outcome::GcloudFailure;
use crate::json::{self, Limits};

/// The member of `gcloud version --format=json` assumed to name the Google Cloud SDK (KC-350,
/// Open).
pub const SDK_MEMBER: &str = "Google Cloud SDK";

/// What standard error must contain for a failure to be classified as other than
/// [`ASSUMED_FAILURE`]. Empty until KC-282 records what `gcloud` writes.
pub const RECORDED_PATTERNS: &[(&[u8], GcloudFailure)] = &[];

/// What a non-zero exit means when no recorded pattern matches (KC-282, Open).
pub const ASSUMED_FAILURE: GcloudFailure = GcloudFailure::NotSignedIn;

/// The token on standard output (KC-281): the output with one trailing line break removed (`\n`
/// or `\r\n`), copied into a buffer of its exact size. Whether it has the shape of a token is
/// checked by [`crate::AccessToken::from_secret`].
#[must_use]
pub fn token_from_stdout(stdout: &[u8]) -> Option<SecretBytes> {
    let line = stdout
        .strip_suffix(b"\r\n")
        .or_else(|| stdout.strip_suffix(b"\n"))
        .unwrap_or(stdout);
    if line.is_empty() {
        return None;
    }
    let mut token = Vec::with_capacity(line.len());
    token.extend_from_slice(line);
    Some(SecretBytes::new(token))
}

/// The failure a run that exited with `exit_code` (not 0) and wrote `stderr` stands for: the
/// first of `patterns` that `stderr` contains, else [`ASSUMED_FAILURE`]. Standard error is only
/// searched, never kept or shown (SEC-121).
#[must_use]
pub fn classify_failure_with(
    patterns: &[(&[u8], GcloudFailure)],
    exit_code: i32,
    stderr: &[u8],
) -> GcloudFailure {
    // The exit status is not recorded either (KC-282): every non-zero status is read alike.
    let _ = exit_code;
    patterns
        .iter()
        .find(|(pattern, _)| {
            !pattern.is_empty()
                && stderr
                    .windows(pattern.len())
                    .any(|window| window == *pattern)
        })
        .map_or(ASSUMED_FAILURE, |(_, failure)| *failure)
}

/// [`classify_failure_with`] the [`RECORDED_PATTERNS`].
#[must_use]
pub fn classify_failure(exit_code: i32, stderr: &[u8]) -> GcloudFailure {
    classify_failure_with(RECORDED_PATTERNS, exit_code, stderr)
}

/// Whether `stdout` of `gcloud version --format=json` is a JSON object whose [`SDK_MEMBER`] is a
/// non-empty string (SEC-118, KC-350).
#[must_use]
pub fn names_google_cloud_sdk(stdout: &[u8]) -> bool {
    let limits = Limits {
        max_bytes: super::MAX_OUTPUT_BYTES,
        max_depth: 16,
    };
    json::read(stdout, limits).is_ok_and(|document| {
        document
            .member(SDK_MEMBER)
            .and_then(json::Node::as_text)
            .is_some_and(|version| !version.bytes().is_empty())
    })
}

/// The folders searched on macOS after the entries of `PATH` (CON-125), because an app started
/// from Finder does not get the shell's `PATH` (KC-356, Inferred): [`MACOS_FOLDERS`], then
/// [`MACOS_HOME_FOLDER`] under `home` when it is an absolute path on a local drive.
#[must_use]
pub fn macos_fixed_folders(home: Option<&str>) -> Vec<String> {
    let mut folders: Vec<String> = MACOS_FOLDERS.iter().map(|f| (*f).to_owned()).collect();
    if let Some(home) = home.filter(|home| is_local_absolute(HostSystem::MacOs, home)) {
        folders.push(format!(
            "{}/{MACOS_HOME_FOLDER}",
            home.trim_end_matches('/')
        ));
    }
    folders
}

#[cfg(test)]
mod tests {
    use super::{
        ASSUMED_FAILURE, RECORDED_PATTERNS, SDK_MEMBER, classify_failure, classify_failure_with,
        macos_fixed_folders, names_google_cloud_sdk, token_from_stdout,
    };
    use crate::gcloud::outcome::GcloudFailure;
    use firecraft_testkit::covers;

    /// KC-281, Inferred: the token alone, then one line break.
    #[test]
    fn assumes_the_token_is_alone_on_standard_output() {
        covers!("CON-021");
        for output in [&b"test-token-1\n"[..], b"test-token-1\r\n", b"test-token-1"] {
            assert_eq!(token_from_stdout(output).unwrap().expose(), b"test-token-1");
        }
        assert!(token_from_stdout(b"").is_none());
        assert!(token_from_stdout(b"\n").is_none());
        // Two lines are not one token; the shape check of `AccessToken` refuses them.
        assert_eq!(token_from_stdout(b"a\nb\n").unwrap().expose(), b"a\nb");
    }

    /// KC-282, Open: nothing recorded, so every non-zero exit is taken for "not signed in".
    #[test]
    fn assumes_every_failure_is_not_signed_in_until_its_patterns_are_recorded() {
        covers!("CON-022", "SEC-121");
        assert!(RECORDED_PATTERNS.is_empty());
        assert_eq!(ASSUMED_FAILURE, GcloudFailure::NotSignedIn);
        for (code, stderr) in [(1, &b"anything at all"[..]), (2, b""), (-1, b"\xff\xfe")] {
            assert_eq!(classify_failure(code, stderr), GcloudFailure::NotSignedIn);
        }
        // How recorded patterns will be used: the first one standard error contains decides.
        let patterns: &[(&[u8], GcloudFailure)] = &[
            (b"pattern-one", GcloudFailure::NoToken),
            (b"", GcloudFailure::NotFound),
        ];
        assert_eq!(
            classify_failure_with(patterns, 1, b"... pattern-one ..."),
            GcloudFailure::NoToken
        );
        assert_eq!(
            classify_failure_with(patterns, 1, b"something else"),
            GcloudFailure::NotSignedIn
        );
    }

    /// KC-356, Inferred: an app started from Finder lacks the shell's `PATH`, so the places
    /// Homebrew and the installer use are searched on macOS whatever `PATH` holds.
    #[test]
    fn assumes_an_app_started_from_finder_lacks_the_shells_path() {
        covers!("CON-125");
        assert_eq!(
            macos_fixed_folders(Some("/Users/someone/")),
            [
                "/opt/homebrew/bin",
                "/opt/homebrew/share/google-cloud-sdk/bin",
                "/usr/local/bin",
                "/usr/local/share/google-cloud-sdk/bin",
                "/Users/someone/google-cloud-sdk/bin",
            ]
        );
        // A home that is not an absolute local path adds nothing.
        for home in [None, Some("someone"), Some("//server/home")] {
            assert_eq!(macos_fixed_folders(home).len(), 4, "{home:?}");
        }
    }

    /// KC-350, Open: the SDK is named by the member `Google Cloud SDK`.
    #[test]
    fn assumes_the_version_output_names_the_sdk_in_one_member() {
        covers!("SEC-118");
        assert_eq!(SDK_MEMBER, "Google Cloud SDK");
        assert!(names_google_cloud_sdk(
            br#"{"Google Cloud SDK": "500.0.0", "bq": "2.1.0", "core": "2026.01.01"}"#
        ));
        for output in [
            &br#"{"Google Cloud SDK": ""}"#[..],
            br#"{"Google Cloud SDK": 500}"#,
            br#"{"google cloud sdk": "500.0.0"}"#,
            br#"["Google Cloud SDK", "500.0.0"]"#,
            br#"{"name": "Google Cloud SDK"}"#,
            b"Google Cloud SDK 500.0.0",
            b"",
        ] {
            assert!(
                !names_google_cloud_sdk(output),
                "{}",
                String::from_utf8_lossy(output)
            );
        }
    }
}
