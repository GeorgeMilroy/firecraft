use std::time::Duration;

use firecraft_model::{Category, Error, MonotonicTime, UtcTime};
use firecraft_ports::fakes::{FakeClock, FakeProcess, block_on};
use firecraft_ports::system::process::{
    EntryFacts, Fingerprint, LocationFacts, Owner, SearchInputs, codes,
};
use firecraft_ports::{Clock, HostSystem, ProgramLocation};
use firecraft_testkit::covers;

use super::{
    ConfirmedLocation, LOCATION_CHANGED, NOT_CONFIRMED, NOT_GOOGLE_CLOUD_CLI, PrintFailure,
    UNEXAMINED, confirm, examine, find, print_token,
};
use crate::cache::{Decision, Renewal, RenewalFailure, TokenSlot};
use crate::gcloud::outcome::GcloudFailure;
use crate::gcloud::{MAX_OUTPUT_BYTES, PRINT_TOKEN_ARGS, TIME_LIMIT, VERSION_ARGS};
use crate::token_info::Expiry;

/// A change made to the facts of a location.
type Change = Box<dyn Fn(&mut LocationFacts)>;

const LINUX_GCLOUD: &str = "/home/someone/google-cloud-sdk/bin/gcloud";
const VERSION: &[u8] = br#"{"Google Cloud SDK": "500.0.0"}"#;

fn location(system: HostSystem, path: &str) -> ProgramLocation {
    ProgramLocation::new(system, path).unwrap()
}

fn entry(owner: Owner, everyone: bool, group: bool) -> EntryFacts {
    EntryFacts {
        owner,
        writable_by_everyone: everyone,
        writable_by_group: group,
    }
}

fn fingerprint(size: u64) -> Fingerprint {
    Fingerprint {
        owner: Some(1000),
        mode: 0o755,
        size,
        modified: Some(1_766_102_400_000_000_000),
    }
}

/// Facts of a Linux location owned by the user, in folders owned by the user and root.
fn unix_facts(at: &ProgramLocation, file: EntryFacts) -> LocationFacts {
    let mine = entry(Owner::User, false, false);
    let roots = entry(Owner::Root, false, false);
    LocationFacts {
        real_path: at.clone(),
        ownership: Some((file, vec![mine, mine, mine, roots, roots])),
        fingerprint: fingerprint(4096),
    }
}

/// A Linux system with `gcloud` installed in the user's home folder.
fn linux() -> (FakeProcess, ProgramLocation) {
    let process = FakeProcess::new();
    let at = location(HostSystem::Linux, LINUX_GCLOUD);
    process.put_file(
        at.as_str(),
        unix_facts(&at, entry(Owner::User, false, false)),
    );
    (process, at)
}

fn confirmed(process: &FakeProcess, at: &ProgramLocation) -> ConfirmedLocation {
    let examined = block_on(examine(process, at.clone())).unwrap().unwrap();
    process.script(VERSION_ARGS, Some(0), VERSION, b"");
    block_on(confirm(process, &examined, at.as_str()))
        .unwrap()
        .unwrap()
}

fn clock() -> FakeClock {
    FakeClock::new(UtcTime::from_millis_since_epoch(1_766_102_400_000))
}

#[test]
fn the_search_looks_only_at_candidates_the_rules_accept_and_starts_nothing() {
    covers!("CON-020", "CON-125", "CON-126");
    let process = FakeProcess::new();
    process.set_inputs(SearchInputs {
        system: HostSystem::Windows,
        path: Some(
            r"\\attacker.example\share;C:\a%b;relative;C:\Empty;C:\Program Files\Cloud SDK\bin;C:\Later"
                .to_owned(),
        ),
        home: None,
    });
    let found = r"C:\Program Files\Cloud SDK\bin\gcloud.cmd";
    let facts = LocationFacts {
        real_path: location(HostSystem::Windows, found),
        ownership: None,
        fingerprint: fingerprint(10),
    };
    process.put_file(found, facts.clone());
    process.put_file(r"C:\Later\gcloud.cmd", facts);
    assert_eq!(
        block_on(find(&process)).unwrap().unwrap(),
        Some(location(HostSystem::Windows, found))
    );
    // Asked in order, stopping at the first file, and never about a refused entry.
    assert_eq!(
        process.looked_at(),
        [r"C:\Empty\gcloud.cmd", found],
        "the UNC entry and the one with `%` must never reach the adapter"
    );
    assert!(process.runs().is_empty());
    // Nothing installed: nothing found, still nothing run.
    process.remove_file(found);
    process.remove_file(r"C:\Later\gcloud.cmd");
    assert_eq!(block_on(find(&process)).unwrap().unwrap(), None);
    assert!(process.runs().is_empty());
}

#[test]
fn a_location_owned_or_writable_by_others_is_refused_before_it_is_confirmed() {
    covers!("SEC-126");
    let (process, at) = linux();
    let examined = block_on(examine(&process, at.clone())).unwrap().unwrap();
    assert!(!examined.group_can_write());
    assert_eq!(examined.real_path(), &at);
    // A group that can write the file is shown in the confirmation.
    process.put_file(
        at.as_str(),
        unix_facts(&at, entry(Owner::User, false, true)),
    );
    let examined = block_on(examine(&process, at.clone())).unwrap().unwrap();
    assert!(examined.group_can_write());
    for (file, code) in [
        (
            entry(Owner::Other, false, false),
            "auth.gcloud.location_owner",
        ),
        (
            entry(Owner::User, true, false),
            "auth.gcloud.location_writable",
        ),
    ] {
        process.put_file(at.as_str(), unix_facts(&at, file));
        let error = block_on(examine(&process, at.clone()))
            .unwrap()
            .unwrap_err();
        assert_eq!(error.code().as_str(), code);
    }
    // On macOS and Linux the facts are required; on Windows they are not examined (SEC-126).
    let mut facts = unix_facts(&at, entry(Owner::User, false, false));
    facts.ownership = None;
    process.put_file(at.as_str(), facts);
    let error = block_on(examine(&process, at)).unwrap().unwrap_err();
    assert_eq!(error.code(), UNEXAMINED);
    assert!(process.runs().is_empty());
}

#[test]
fn only_the_full_path_confirms_and_the_version_check_runs_after_it() {
    covers!("SEC-118", "SEC-126", "SEC-011", "SEC-061", "SEC-119");
    let (process, at) = linux();
    let examined = block_on(examine(&process, at.clone())).unwrap().unwrap();
    // Not the full path: refused, and nothing has run.
    for text in ["", "yes", "/home/someone/google-cloud-sdk/bin", "gcloud"] {
        let error = block_on(confirm(&process, &examined, text))
            .unwrap()
            .unwrap_err();
        assert_eq!(error.code(), NOT_CONFIRMED, "{text:?}");
    }
    assert!(process.runs().is_empty());
    // The version check is the first run, with the fixed arguments and the limits.
    process.script(VERSION_ARGS, Some(0), VERSION, b"");
    let confirmed = block_on(confirm(&process, &examined, at.as_str()))
        .unwrap()
        .unwrap();
    assert_eq!(confirmed.location, at);
    assert_eq!(confirmed.fingerprint, fingerprint(4096));
    let runs = process.runs();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].args, VERSION_ARGS);
    assert_eq!(runs[0].location, at);
    assert_eq!(runs[0].output_limit, MAX_OUTPUT_BYTES);
    assert_eq!(runs[0].output_limit, 64 * 1024);
    assert_eq!(runs[0].time_limit, TIME_LIMIT);
    assert_eq!(TIME_LIMIT, Duration::from_secs(30));
    // A program that does not answer as the Google Cloud CLI is refused.
    for (code, stdout) in [
        (Some(0), &b"{}"[..]),
        (Some(1), VERSION),
        (Some(0), b"Google Cloud SDK 500.0.0"),
    ] {
        process.script(VERSION_ARGS, code, stdout, b"");
        let error = block_on(confirm(&process, &examined, at.as_str()))
            .unwrap()
            .unwrap_err();
        assert_eq!(error.code(), NOT_GOOGLE_CLOUD_CLI);
    }
    // So is one whose answer passes the limit or the time, which the port reports as errors.
    for code in [codes::OUTPUT_LIMIT, codes::TIME_LIMIT] {
        process.script_error(VERSION_ARGS, Error::new(Category::Internal, code));
        let error = block_on(confirm(&process, &examined, at.as_str()))
            .unwrap()
            .unwrap_err();
        assert_eq!(error.code(), NOT_GOOGLE_CLOUD_CLI);
    }
}

#[test]
fn a_location_that_changed_since_it_was_examined_or_confirmed_is_not_started() {
    covers!("SEC-126");
    let (process, at) = linux();
    let examined = block_on(examine(&process, at.clone())).unwrap().unwrap();
    // Changed between the examination and the confirmation: not confirmed, not run.
    let mut facts = unix_facts(&at, entry(Owner::User, false, false));
    facts.fingerprint = fingerprint(4097);
    process.put_file(at.as_str(), facts);
    let error = block_on(confirm(&process, &examined, at.as_str()))
        .unwrap()
        .unwrap_err();
    assert_eq!(error.code(), LOCATION_CHANGED);
    assert!(process.runs().is_empty());

    let (process, at) = linux();
    let confirmed = confirmed(&process, &at);
    let clock = clock();
    let changes: [Change; 4] = [
        Box::new(|facts| facts.fingerprint.size = 1),
        Box::new(|facts| facts.fingerprint.mode = 0o775),
        Box::new(|facts| facts.fingerprint.modified = Some(0)),
        Box::new(|facts| {
            facts.real_path = location(HostSystem::Linux, "/tmp/elsewhere/gcloud");
        }),
    ];
    for change in changes {
        let mut facts = unix_facts(&at, entry(Owner::User, false, false));
        change(&mut facts);
        process.put_file(at.as_str(), facts);
        let failure = block_on(print_token(&process, &clock, &confirmed))
            .unwrap()
            .unwrap_err();
        assert_eq!(failure, PrintFailure::LocationChanged);
        assert!(failure.needs_attention());
    }
    // A folder above it that everyone can now write is a change too.
    let mut facts = unix_facts(&at, entry(Owner::User, false, false));
    if let Some((_, folders)) = facts.ownership.as_mut() {
        folders[2] = entry(Owner::User, true, false);
    }
    process.put_file(at.as_str(), facts);
    let failure = block_on(print_token(&process, &clock, &confirmed))
        .unwrap()
        .unwrap_err();
    assert_eq!(failure, PrintFailure::LocationChanged);
    // Only the version check of the confirmation ever ran.
    assert_eq!(process.runs().len(), 1);
    // Gone: `gcloud` is not found.
    process.remove_file(at.as_str());
    assert_eq!(
        block_on(print_token(&process, &clock, &confirmed))
            .unwrap()
            .unwrap_err(),
        PrintFailure::Gcloud(GcloudFailure::NotFound)
    );
    assert_eq!(process.runs().len(), 1);
}

#[test]
fn a_run_gives_the_token_it_printed_or_the_case_con_022_names() {
    covers!("CON-021", "CON-022", "SEC-121");
    let (process, at) = linux();
    let confirmed = confirmed(&process, &at);
    let clock = clock();
    clock.advance(Duration::from_secs(7));
    process.script(PRINT_TOKEN_ARGS, Some(0), b"test-token-1\n", b"");
    let printed = block_on(print_token(&process, &clock, &confirmed))
        .unwrap()
        .unwrap();
    assert_eq!(printed.token.expose(), b"test-token-1");
    assert_eq!(printed.printed, clock.monotonic());
    let run = process.runs().pop().unwrap();
    assert_eq!(run.args, PRINT_TOKEN_ARGS);
    assert_eq!(run.location, at);
    let cases = [
        (
            Ok((Some(1), &b"ERROR: test-secret-material-0123456789"[..])),
            PrintFailure::Gcloud(GcloudFailure::NotSignedIn),
        ),
        (
            Ok((Some(0), &b""[..])),
            PrintFailure::Gcloud(GcloudFailure::NoToken),
        ),
        (
            Err(codes::OUTPUT_LIMIT),
            PrintFailure::Gcloud(GcloudFailure::NoToken),
        ),
        (
            Err(codes::TIME_LIMIT),
            PrintFailure::Gcloud(GcloudFailure::NoToken),
        ),
        (
            Err(codes::START_FAILED),
            PrintFailure::Gcloud(GcloudFailure::NoToken),
        ),
        (Err(codes::CANCELLED), PrintFailure::Cancelled),
    ];
    for (outcome, expected) in cases {
        match outcome {
            Ok((code, stderr)) => process.script(PRINT_TOKEN_ARGS, code, b"", stderr),
            Err(code) => {
                process.script_error(PRINT_TOKEN_ARGS, Error::new(Category::Internal, code))
            }
        }
        let failure = block_on(print_token(&process, &clock, &confirmed))
            .unwrap()
            .unwrap_err();
        assert_eq!(failure, expected);
        let shown = format!("{failure:?} {}", failure.to_error());
        assert!(!shown.contains("secret"), "{shown}");
    }
    assert_eq!(
        PrintFailure::Cancelled.to_error().category(),
        Category::Cancelled
    );
    assert!(!PrintFailure::Cancelled.needs_attention());
    assert_eq!(
        PrintFailure::LocationChanged.to_error().code(),
        LOCATION_CHANGED
    );
}

/// The token goes to the cache's slot, which lets `gcloud` run at most once a minute (CON-050):
/// the runner runs only when the slot says so.
#[test]
fn the_token_goes_to_the_cache_and_gcloud_runs_at_most_once_a_minute() {
    covers!("CON-050", "CON-021", "CON-053");
    let (process, at) = linux();
    let confirmed = confirmed(&process, &at);
    let clock = clock();
    let mut slot = TokenSlot::new(Renewal::Gcloud);
    let now = || clock.monotonic();
    let drive = |slot: &mut TokenSlot| -> Option<Decision> {
        match slot.need_token(clock.monotonic()) {
            Decision::Renew(ticket) | Decision::UseAndRenew(_, ticket) => {
                let result = block_on(print_token(&process, &clock, &confirmed))
                    .unwrap()
                    .map(|printed| printed.renewed(Expiry::Assumed, clock.monotonic()))
                    .map_err(PrintFailure::to_renewal_failure);
                Some(slot.renewal_finished(clock.monotonic(), ticket, result))
            }
            other => Some(other),
        }
    };
    process.script(PRINT_TOKEN_ARGS, Some(0), b"test-token-1\n", b"");
    assert!(matches!(drive(&mut slot), Some(Decision::Use(_))));
    let started: MonotonicTime = now();
    // Within the hour, the token is used and `gcloud` does not run.
    clock.advance(Duration::from_secs(60 * 30));
    assert!(matches!(drive(&mut slot), Some(Decision::Use(_))));
    assert_eq!(process.runs().len(), 2);
    // Its assumed lifetime of 45 minutes is over: a renewal runs, and fails.
    clock.advance(Duration::from_secs(60 * 16));
    process.script(PRINT_TOKEN_ARGS, Some(0), b"", b"");
    let _ = drive(&mut slot);
    assert_eq!(process.runs().len(), 3);
    // The failure stands for the minute: requests fail without a run.
    clock.advance(Duration::from_secs(30));
    let decision = drive(&mut slot);
    assert!(
        matches!(decision, Some(Decision::Fail(_) | Decision::WaitUntil(_))),
        "{decision:?}"
    );
    assert_eq!(process.runs().len(), 3);
    assert!(now() > started);
    // After the minute it runs again.
    clock.advance(Duration::from_secs(31));
    process.script(PRINT_TOKEN_ARGS, Some(0), b"test-token-2\n", b"");
    assert!(matches!(drive(&mut slot), Some(Decision::Use(_))));
    assert_eq!(process.runs().len(), 4);
    // A signed-out `gcloud` needs attention, and nothing runs again.
    assert!(matches!(
        PrintFailure::Gcloud(GcloudFailure::NotSignedIn).to_renewal_failure(),
        RenewalFailure::NeedsAttention(_)
    ));
    assert!(matches!(
        PrintFailure::Gcloud(GcloudFailure::NoToken).to_renewal_failure(),
        RenewalFailure::Other(_)
    ));
}
