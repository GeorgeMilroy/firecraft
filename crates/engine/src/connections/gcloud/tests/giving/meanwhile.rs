//! What changes between two steps of `gcloud`: another program found by the second search, and a
//! connection that was given a location, used or changed since the user was asked about it
//! (SEC-126, LOC-041, CON-101).

use super::*;
use crate::StoreNeed;

const FIRST_FOLDER: &str = "/opt/elsewhere/bin";
const FIRST: &str = "/opt/elsewhere/bin/gcloud";
const CHANGED: &str = "connections.changed_meanwhile";

/// A connection used here before, whose location went with the credentials: its account is known.
fn used_before() -> (Rig, String) {
    let rig = rig();
    let id = connection_of(&rig.add("synthetic-token"))["id"].clone();
    let id = id.as_str().unwrap().to_owned();
    let clear = json!({ "family": "credentials" });
    rig.confirmed("data.clear", &clear, "credentials").unwrap();
    assert!(!rig.one(&id)["last_used"].is_null(), "it was used here");
    (rig, id)
}

/// The decision that waits, as the engine holds it.
fn waiting(rig: &Rig) -> super::super::super::Pending {
    let slot = &rig.engine.local().net().gcloud;
    slot.lock().pending.clone().unwrap()
}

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

/// Two runs at once for one connection: the first gives it the location, and the second, which
/// learned the same account meanwhile, is refused instead of taking the place of the first's
/// (LOC-041, CON-101).
#[test]
fn of_two_runs_at_once_for_one_connection_the_second_gives_nothing() {
    covers!("LOC-041", "CON-101");
    let (rig, id) = used_before();
    rig.google.holds(true);
    let start = || {
        let decision = rig.examines(&id);
        rig.process.script(VERSION_ARGS, Some(0), VERSION, b"");
        prints(&rig.process, "synthetic-giving-token");
        let params = json!({ "decision": decision["id"] });
        let options = Options::default().confirmed(GCLOUD);
        let engine = rig.engine.by(Caller::Interface);
        let running = engine.invoke_with(CONFIRM, &params, options);
        rig.spawner.run_until_stalled();
        assert!(!running.is_ended(), "it waits for the account");
        running
    };
    let (mut first, mut second) = (start(), start());
    rig.google.holds(false);
    rig.spawner.run_until_stalled();
    let ends = [
        block_on(first.outcome()).unwrap(),
        block_on(second.outcome()).unwrap(),
    ];
    let given = ends.iter().filter(|end| end.is_ok()).count();
    assert_eq!(given, 1, "{ends:?}");
    let refused = ends.into_iter().find_map(Result::err).unwrap();
    assert_eq!(refused.code().as_str(), CHANGED);
    assert_eq!(rig.stored("credentials"), 1);
    assert_eq!(rig.one(&id)["state"]["state"], "ready");
}

/// A connection that was given a location since the question was shown, of the same account and
/// not used yet, keeps that one: its credential alone tells that it changed (LOC-041, CON-101).
#[test]
fn a_connection_that_has_a_location_by_now_is_given_no_other() {
    covers!("LOC-041", "CON-101");
    let rig = imported(Some(USER));
    let shown = rig.asked(ID);
    let earlier = waiting(&rig);
    rig.keeps(&rig.asked(ID), "Imported").unwrap();
    let now = rig.one(ID);
    assert_eq!(now["principal"]["shown"], USER, "as it claimed");
    assert!(now["last_used"].is_null(), "not used yet");

    rig.engine.local().net().gcloud.lock().pending = Some(earlier);
    assert_eq!(code(rig.keeps(&shown, "Imported")), CHANGED);
    assert_eq!(rig.one(ID), now);
    assert_eq!(rig.stored("credentials"), 1);
}

/// A connection used since the question was shown is not the one the user was asked about: what
/// was only claimed then is known now (LOC-041, CON-101).
#[test]
fn a_connection_used_since_it_was_shown_is_given_nothing() {
    covers!("LOC-041", "CON-101");
    let (rig, id) = used_before();
    rig.google.answer_info(Info::Of(OTHER_USER));
    let shown = rig.asked(&id);
    let mut earlier = waiting(&rig);
    let super::super::super::Purpose::Give(record) = &mut earlier.purpose else {
        panic!("it is for the connection");
    };
    record.last_used = None;
    rig.engine.local().net().gcloud.lock().pending = Some(earlier);
    let name = rig.one(&id)["name"].as_str().unwrap().to_owned();
    assert_eq!(code(rig.keeps(&shown, &name)), CHANGED);
    assert!(rig.has_none(&id));
}

/// A location just given has not been used: the date of the credential before it goes, now and
/// after a restart (SEC-009, LOC-041).
#[test]
fn a_location_just_given_has_not_been_used_yet() {
    covers!("LOC-041");
    let (rig, id) = used_before();
    rig.google.answer_info(Info::Of(OTHER_USER));
    let name = rig.one(&id)["name"].as_str().unwrap().to_owned();
    let given = rig.keeps(&rig.asked(&id), &name).unwrap();
    assert!(given["connection"]["last_used"].is_null(), "{given}");
    assert!(rig.one(&id)["last_used"].is_null());
    let rig = rig.restarted();
    assert!(rig.one(&id)["last_used"].is_null(), "saved so");
}

/// A connection that becomes read-only between the confirmation of an answer and the write is
/// given nothing: it is compared once more under the hold of the store that writes. The order is
/// forced: both wait for the store, and take turns once it is let go (LOC-041, SEC-126).
#[test]
fn an_answer_is_compared_again_under_the_hold_that_writes() {
    covers!("LOC-041", "CON-101");
    let rig = imported(Some(USER));
    let shown = rig.asked(ID);
    let held = block_on(rig.engine.local_shared().hold(StoreNeed::Open))
        .unwrap()
        .unwrap();
    let start = |id: &str, params: &Value| {
        let options = Options::default().confirmed("Imported");
        let engine = rig.engine.by(Caller::Interface);
        let invocation = engine.invoke_with(id, params, options);
        rig.spawner.run_until_stalled();
        invocation
    };
    let change = json!({ "connection": ID, "read_only": true });
    let mut changing = start("connections.update", &change);
    let mut answering = start(ANSWER, &keep(&shown));
    drop(held);
    rig.spawner.run_until_stalled();
    block_on(changing.outcome()).unwrap().unwrap();
    let refused = block_on(answering.outcome()).unwrap().unwrap_err();
    assert_eq!(refused.code(), CONFIRMATION_REQUIRED);
    assert_eq!(refused.fact("outdated"), Some(true.into()));
    assert_eq!(rig.one(ID)["read_only"], true);
    assert!(rig.has_none(ID));
}
