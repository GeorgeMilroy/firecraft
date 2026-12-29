//! What changes between two steps of `gcloud`: another program found by the second search
//! (SEC-126).

use super::*;

const FIRST_FOLDER: &str = "/opt/elsewhere/bin";
const FIRST: &str = "/opt/elsewhere/bin/gcloud";

/// Without a decision and without a location the `PATH` is searched for the confirmation and
/// again for the run. A program that appears earlier on it in between was not confirmed, so
/// nothing is run and nothing even examined; the one that was confirmed runs once it is found
/// again (SEC-126, SEC-124).
#[test]
fn a_program_that_the_second_search_finds_first_is_not_run_unconfirmed() {
    covers!("SEC-126", "SEC-124");
    let rig = rig();
    let found = |path: &str| SearchInputs {
        system: HostSystem::Linux,
        path: Some(path.to_owned()),
        home: None,
    };
    let mut planted = facts(5000);
    planted.real_path = ProgramLocation::new(HostSystem::Linux, FIRST).unwrap();
    rig.process.put_file(FIRST, planted);
    rig.process
        .change_inputs_after_the_next_search(found(&format!("{FIRST_FOLDER}:{FOLDER}")));
    rig.process.script(VERSION_ARGS, Some(0), VERSION, b"");
    prints(&rig.process, "synthetic-token");
    let refused = rig.confirmed(CONFIRM, &json!({}), GCLOUD).unwrap_err();
    assert_eq!(refused.code(), CONFIRMATION_REQUIRED);
    assert!(rig.process.runs().is_empty(), "nothing ran");
    assert!(!rig.waits());

    rig.process.set_inputs(found(FOLDER));
    let shown = rig.confirmed(CONFIRM, &json!({}), GCLOUD).unwrap();
    assert_eq!(shown["outcome"], "account_shown", "{shown}");
    let ran = rig.process.runs();
    assert!(ran.iter().all(|run| run.location.as_str() == GCLOUD));
}
