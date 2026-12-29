//! A saved `gcloud` connection that has no location on this device, as an imported one: it is
//! given one only once the user confirmed the program by its full path and then the account
//! (LOC-041, CON-101, CON-125, SEC-126, SEC-065).

use super::*;
use crate::StatedChange;
use crate::connections::view::{UNKNOWN, WRONG_KIND};
use crate::given::LeadsTo;

mod meanwhile;

const ID: &str = "5a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
const SECOND: &str = "6a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
const CONFIRM: &str = "connections.confirm_gcloud_location";
const ANSWER: &str = "connections.answer_gcloud";

/// A connection as a settings file holds it, with `change`.
fn member(id: &str, name: &str, change: &Value) -> Value {
    let mut member = json!({
        "id": id, "name": name, "projectId": "demo-project", "method": "gcloud",
        "environment": "development", "quotaProject": { "kind": "connectionProject" },
        "defaultDatabase": "(default)", "requestConcurrency": 8,
    });
    let members = member.as_object_mut().unwrap();
    members.extend(change.as_object().unwrap().clone());
    member
}

impl Rig {
    /// Imports `members` with `choice` for each, every change confirmed.
    fn import(&self, choice: &str, members: &[Value]) {
        let ids: Vec<&str> = members
            .iter()
            .map(|it| it["id"].as_str().unwrap())
            .collect();
        let confirmed: Vec<String> = ids
            .iter()
            .flat_map(|id| {
                ["environment", "credential", "hosts", "read_only"]
                    .map(|what| format!("connection:{id}:{what}"))
            })
            .collect();
        let choices: Vec<Value> = ids
            .iter()
            .map(|id| json!({ "id": id, "choice": choice }))
            .collect();
        let contents =
            json!({ "firecraft": "settings", "formatVersion": 1, "connections": members });
        self.run(
            "settings.import",
            &json!({
                "contents": contents.to_string(), "sections": ["connections"], "apply": true,
                "confirmed": confirmed, "connections": choices,
            }),
        )
        .unwrap();
    }

    /// Examines the program for the connection `id`, and gives the decision.
    fn examines(&self, id: &str) -> Value {
        self.run("connections.add_gcloud", &json!({ "connection": id }))
            .unwrap()["decision"]
            .clone()
    }

    /// Confirms the location of `decision`, whose program is signed in, and gives the answer.
    fn runs_it(&self, decision: &Value) -> Result<Value, Error> {
        self.process.script(VERSION_ARGS, Some(0), VERSION, b"");
        prints(&self.process, "synthetic-giving-token");
        self.confirmed(CONFIRM, &json!({ "decision": decision["id"] }), GCLOUD)
    }

    /// The decision about the account for the connection `id`.
    fn asked(&self, id: &str) -> Value {
        let shown = self.runs_it(&self.examines(id)).unwrap();
        assert_eq!(shown["outcome"], "account_shown", "{shown}");
        assert_eq!(shown["decision"]["asks"], "give_account", "{shown}");
        shown["decision"].clone()
    }

    fn keeps(&self, decision: &Value, name: &str) -> Result<Value, Error> {
        self.confirmed(ANSWER, &keep(decision), name)
    }

    fn one(&self, id: &str) -> Value {
        let mut all = self.list().into_iter();
        all.find(|it| it["id"] == id).expect("it is saved")
    }

    /// Whether the connection `id` has no location, and no location is saved at all.
    fn has_none(&self, id: &str) -> bool {
        self.one(id)["state"]["state"] == "credential_needed" && self.stored("credentials") == 0
    }

    fn waits(&self) -> bool {
        self.engine.local().net().gcloud.lock().pending.is_some()
    }
}

fn keep(decision: &Value) -> Value {
    json!({ "decision": decision["id"], "answer": "keep" })
}

/// A device where a file brought one connection, which claims to be of `claimed`.
fn imported(claimed: Option<&str>) -> Rig {
    let rig = rig();
    let change = claimed.map_or_else(|| json!({}), |address| json!({ "principal": address }));
    rig.import("add", &[member(ID, "Imported", &change)]);
    assert!(rig.has_none(ID));
    rig
}

/// Each step needs the one before it, and the location is saved at the very end. What the file
/// says of the account proves nothing: also the very address it names is asked about.
#[test]
fn an_imported_connection_is_given_its_location_after_the_path_and_the_account() {
    covers!(
        "LOC-041", "CON-101", "CON-125", "SEC-126", "SEC-124", "SEC-065"
    );
    for claimed in [Some(OTHER_USER), Some(USER), None] {
        let rig = imported(claimed);
        let before = rig.one(ID);
        let decision = rig.examines(ID);
        assert_eq!(decision["asks"], "confirm_location");
        assert_eq!(decision["location"]["shown"], GCLOUD);
        assert_eq!(decision["again"], false, "it was never confirmed here");
        let path = json!({ "decision": decision["id"] });
        for text in [None, Some("Imported"), Some("gcloud")] {
            let refused = rig.run_as(Caller::Interface, CONFIRM, &path, text);
            assert_eq!(code(refused), CONFIRMATION_REQUIRED.as_str());
        }
        assert!(rig.process.runs().is_empty(), "examined, not started");
        assert!(rig.google.received().is_empty());

        let shown = rig.runs_it(&decision).unwrap()["decision"].clone();
        assert_eq!(rig.runs(), [VERSION_ARGS, PRINT_TOKEN_ARGS]);
        assert_eq!(rig.google.received().len(), 1, "only whose token it is");
        assert_eq!(shown["asks"], "give_account");
        assert_eq!(shown["account"]["address"]["shown"], USER);
        assert_eq!(shown["gives"]["connection"], before, "as it is");
        let compared = &shown["gives"]["compared"];
        assert_eq!(compared["claimed"]["shown"], json!(claimed), "{compared}");
        assert!(compared["old"]["address"].is_null(), "{compared}");
        assert_eq!(compared["principals"], "old_unknown");
        assert_eq!(compared["asks_confirmation"], true);
        assert_eq!(rig.one(ID), before);
        assert!(rig.has_none(ID));

        // Its project stays, so none is listed or taken, nor any other setting.
        let listing = rig.run("projects.list", &json!({ "decision": shown["id"] }));
        assert_eq!(code(listing), super::super::ANSWER_INVALID.as_str());
        for setting in [
            json!({ "project_id": "demo-other" }),
            json!({ "name": "Other" }),
            json!({ "environment": "staging" }),
            json!({ "read_only": true }),
        ] {
            let mut params = keep(&shown);
            let all = params.as_object_mut().unwrap();
            all.extend(setting.as_object().unwrap().clone());
            assert_eq!(
                code(rig.confirmed(ANSWER, &params, "Imported")),
                crate::connections::view::SETTING_INVALID.as_str()
            );
        }
        let refused = rig.run(ANSWER, &keep(&shown)).unwrap_err();
        assert_eq!(refused.code(), CONFIRMATION_REQUIRED);
        assert_eq!(asked(&refused, "confirm_with"), "[connection_name]");
        assert_eq!(fact(&refused, "principals"), Some("old_unknown"));
        for text in [GCLOUD, USER, "imported"] {
            assert_eq!(
                code(rig.keeps(&shown, text)),
                CONFIRMATION_REQUIRED.as_str()
            );
        }
        assert_eq!(rig.one(ID), before);
        assert!(rig.has_none(ID));

        let given = rig.keeps(&shown, "Imported").unwrap();
        assert_eq!(given["outcome"], "given", "{given}");
        assert_eq!(rig.runs().len(), 2, "giving it runs nothing");
        let now = rig.one(ID);
        assert_eq!(given["connection"], now);
        assert_eq!(now["state"]["state"], "ready");
        assert_eq!(now["principal"]["shown"], USER);
        assert_eq!(now["gcloud"]["location"]["shown"], GCLOUD);
        for same in ["name", "project_id", "environment", "read_only", "position"] {
            assert_eq!(now[same], before[same], "{same}");
        }
        assert_eq!(rig.stored("credentials"), 1);
        assert!(!rig.store_holds("synthetic-giving-token"));
        assert!(!rig.waits());
        assert_eq!(
            code(rig.keeps(&shown, "Imported")),
            super::super::NO_DECISION.as_str()
        );

        // It is remembered, and used for this account alone.
        let rig = rig.restarted();
        prints(&rig.process, "synthetic-later-token");
        let test = json!({ "connection": ID });
        let tested = rig.run("connections.test", &test).unwrap();
        assert_eq!(tested["connection"]["state"]["state"], "ready", "{tested}");
        rig.clock.advance(Duration::from_secs(2 * 3600));
        rig.google.answer_info(Info::Of(OTHER_USER));
        prints(&rig.process, "synthetic-other-token");
        let tested = rig.run("connections.test", &test).unwrap();
        assert_eq!(
            tested["connection"]["state"]["code"],
            "auth.gcloud.account_mismatch"
        );
    }
}

/// The location can be chosen by hand, under the same rules (CON-125, SEC-126).
#[test]
fn a_location_chosen_by_hand_is_examined_for_an_imported_connection() {
    covers!("CON-125", "SEC-126", "LOC-041");
    const ELSEWHERE: &str = "/opt/google-cloud-sdk/bin/gcloud";
    let rig = imported(Some(USER));
    let of = |location: &str| json!({ "connection": ID, "location": location });
    let refused = rig.run("connections.add_gcloud", &of("//server/share/gcloud"));
    assert_eq!(refused.unwrap_err().category(), Category::InvalidInput);
    assert!(rig.process.looked_at().is_empty());

    let mut chosen = facts(4096);
    chosen.real_path = ProgramLocation::new(HostSystem::Linux, ELSEWHERE).unwrap();
    rig.process.put_file(ELSEWHERE, chosen);
    let decision = rig.run("connections.add_gcloud", &of(ELSEWHERE)).unwrap()["decision"].clone();
    assert_eq!(decision["location"]["shown"], ELSEWHERE);
    assert_eq!(code(rig.runs_it(&decision)), CONFIRMATION_REQUIRED.as_str());
    assert!(rig.process.runs().is_empty(), "another path was confirmed");
    let shown = rig
        .confirmed(CONFIRM, &json!({ "decision": decision["id"] }), ELSEWHERE)
        .unwrap();
    rig.keeps(&shown["decision"], "Imported").unwrap();
    assert_eq!(rig.one(ID)["gcloud"]["location"]["shown"], ELSEWHERE);
    let ran = rig.process.runs();
    assert!(ran.iter().all(|run| run.location.as_str() == ELSEWHERE));
}

/// A connection that signs in another way is refused before anything is looked at.
#[test]
fn a_connection_of_another_method_is_given_no_location() {
    covers!("LOC-041", "CON-125");
    for method in ["serviceAccountKey", "pastedToken", "googleSignIn"] {
        let rig = rig();
        rig.import(
            "add",
            &[member(ID, "Imported", &json!({ "method": method }))],
        );
        let before = rig.one(ID);
        for params in [
            json!({ "connection": ID }),
            json!({ "connection": ID, "location": GCLOUD }),
        ] {
            assert_eq!(
                code(rig.run("connections.add_gcloud", &params)),
                WRONG_KIND.as_str(),
                "{method}"
            );
        }
        assert!(rig.process.looked_at().is_empty(), "{method}");
        assert!(!rig.waits());
        assert_eq!(rig.one(ID), before);
    }
}

/// No, too late, and every failure of the program leave the connection as it was, and nothing
/// saved (CON-020, CON-022, SEC-118, ARC-037).
#[test]
fn declining_waiting_too_long_and_every_failure_leave_the_connection_as_it_was() {
    covers!("LOC-041", "CON-020", "CON-022", "SEC-118", "ARC-037");
    let rig = imported(Some(USER));
    let before = rig.one(ID);
    let unchanged = |rig: &Rig, what: &str| {
        assert_eq!(rig.one(ID), before, "{what}");
        assert!(rig.has_none(ID), "{what}");
        assert!(!rig.waits(), "{what}");
    };

    let shown = rig.asked(ID);
    let decline = json!({ "decision": shown["id"], "answer": "decline" });
    assert_eq!(rig.run(ANSWER, &decline).unwrap()["outcome"], "declined");
    assert_eq!(
        code(rig.keeps(&shown, "Imported")),
        super::super::NO_DECISION.as_str()
    );
    unchanged(&rig, "declined");

    let late = super::super::DECISION_LIFETIME + Duration::from_secs(1);
    let decision = rig.examines(ID);
    rig.clock.advance(late);
    let runs = rig.runs().len();
    assert_eq!(
        code(rig.confirmed(CONFIRM, &json!({ "decision": decision["id"] }), GCLOUD)),
        super::super::DECISION_EXPIRED.as_str()
    );
    assert_eq!(rig.runs().len(), runs, "nothing ran");
    let shown = rig.asked(ID);
    rig.clock.advance(late);
    assert_eq!(
        code(rig.keeps(&shown, "Imported")),
        super::super::DECISION_EXPIRED.as_str()
    );
    unchanged(&rig, "expired");

    let run = |rig: &Rig| {
        let decision = rig.examines(ID);
        rig.confirmed(CONFIRM, &json!({ "decision": decision["id"] }), GCLOUD)
    };
    rig.process.script(VERSION_ARGS, Some(0), b"{}", b"");
    assert_eq!(code(run(&rig)), "auth.gcloud.not_google_cloud_cli");
    unchanged(&rig, "another program");
    rig.process.script(VERSION_ARGS, Some(0), VERSION, b"");
    rig.process
        .script(PRINT_TOKEN_ARGS, Some(1), b"", SECRET_ERROR.as_bytes());
    let error = run(&rig).unwrap_err();
    assert_eq!(error.code().as_str(), "auth.gcloud.not_signed_in");
    assert!(!format!("{error:?}").contains(SECRET_ERROR));
    unchanged(&rig, "not signed in");
    rig.process.script(VERSION_ARGS, Some(0), VERSION, b"");
    rig.process.script_error(
        PRINT_TOKEN_ARGS,
        Error::new(Category::Cancelled, codes::CANCELLED),
    );
    assert_eq!(run(&rig).unwrap_err().category(), Category::Cancelled);
    unchanged(&rig, "cancelled");

    let decision = rig.examines(ID);
    rig.process.put_file(GCLOUD, facts(5000));
    let runs = rig.runs().len();
    let params = json!({ "decision": decision["id"] });
    assert_eq!(
        code(rig.confirmed(CONFIRM, &params, GCLOUD)),
        "auth.gcloud.location_changed"
    );
    assert_eq!(rig.runs().len(), runs, "a changed program was run");
    unchanged(&rig, "changed program");
    rig.process.remove_file(GCLOUD);
    let missing = rig.run("connections.add_gcloud", &json!({ "connection": ID }));
    assert_eq!(code(missing), "auth.gcloud.not_found");
    unchanged(&rig, "no program");
}

/// The change `what` of the imported connection, as another window makes it.
fn changes(rig: &Rig, what: &str) {
    let member = |change: Value| {
        let mut all = json!({ "principal": USER });
        let members = all.as_object_mut().unwrap();
        members.extend(change.as_object().unwrap().clone());
        member(ID, "Imported", &all)
    };
    let update = |change: Value| {
        let mut params = json!({ "connection": ID });
        let members = params.as_object_mut().unwrap();
        members.extend(change.as_object().unwrap().clone());
        rig.confirmed("connections.update", &params, "Imported")
            .unwrap();
    };
    match what {
        "removed" => {
            let params = json!({ "connection": ID });
            rig.confirmed("connections.remove", &params, "Imported")
                .unwrap();
        }
        "project" => rig.import("replace", &[member(json!({ "projectId": "demo-other" }))]),
        "account" => rig.import("replace", &[member(json!({ "principal": OTHER_USER }))]),
        "method" => rig.import("replace", &[member(json!({ "method": "googleSignIn" }))]),
        "name" => update(json!({ "name": "Renamed" })),
        "tag" => update(json!({ "environment": "production" })),
        "read-only" => update(json!({ "read_only": true })),
        "quota" => update(json!({
            "quota_project": { "kind": "project", "project_id": "demo-billing" }
        })),
        other => panic!("{other}"),
    }
}

/// A connection that is gone, leads elsewhere or is not what the user was shown by the time of an
/// answer is given nothing, whichever step it was changed in, and before the program ran none is
/// run for it (LOC-041, SEC-051).
#[test]
fn a_connection_removed_or_changed_meanwhile_is_given_nothing() {
    covers!("LOC-041", "CON-101", "SEC-126");
    let elsewhere = "connections.changed_meanwhile";
    for (what, wanted) in [
        ("removed", UNKNOWN.as_str()),
        ("project", elsewhere),
        ("account", elsewhere),
        ("method", elsewhere),
        ("name", CONFIRMATION_REQUIRED.as_str()),
        ("tag", CONFIRMATION_REQUIRED.as_str()),
        ("read-only", CONFIRMATION_REQUIRED.as_str()),
        ("quota", CONFIRMATION_REQUIRED.as_str()),
    ] {
        for step in ["examined", "running", "shown", "answering"] {
            let rig = imported(Some(USER));
            let result = match step {
                "examined" => {
                    let decision = rig.examines(ID);
                    changes(&rig, what);
                    let result = rig.runs_it(&decision);
                    assert!(rig.process.runs().is_empty(), "{what}: it ran");
                    result
                }
                "running" => {
                    let decision = rig.examines(ID);
                    rig.google.holds(true);
                    rig.process.script(VERSION_ARGS, Some(0), VERSION, b"");
                    prints(&rig.process, "synthetic-giving-token");
                    let options = Options::default().confirmed(GCLOUD);
                    let params = json!({ "decision": decision["id"] });
                    let engine = rig.engine.by(Caller::Interface);
                    let mut running = engine.invoke_with(CONFIRM, &params, options);
                    rig.spawner.run_until_stalled();
                    assert!(!running.is_ended(), "it waits for the account");
                    changes(&rig, what);
                    rig.google.holds(false);
                    rig.spawner.run_until_stalled();
                    block_on(running.outcome()).unwrap()
                }
                "shown" => {
                    let shown = rig.asked(ID);
                    changes(&rig, what);
                    rig.keeps(&shown, "Imported")
                }
                _ => {
                    // Also with the name it has by then.
                    let shown = rig.asked(ID);
                    changes(&rig, what);
                    rig.keeps(&shown, "Renamed")
                }
            };
            let refused = result.unwrap_err();
            assert_eq!(refused.code().as_str(), wanted, "{what}, {step}");
            if wanted == CONFIRMATION_REQUIRED.as_str() {
                assert_eq!(refused.fact("outdated"), Some(true.into()), "{what}");
            }
            assert_eq!(rig.stored("credentials"), 0, "{what}, {step}");
            if what != "removed" {
                assert!(rig.has_none(ID), "{what}, {step}");
            }
        }
    }
}

/// The name confirms the account that was shown and no other change, and what the interface says
/// the question was about is compared too (CON-101, LOC-041).
#[test]
fn an_answer_confirms_only_what_was_shown() {
    covers!("CON-101", "LOC-041");
    let rig = imported(Some(OTHER_USER));
    let shown = rig.asked(ID);
    let names = || vec!["Imported".to_owned()];
    let answer = |given: Given| {
        let engine = rig.engine.by(Caller::Interface);
        let mut answering = engine.invoke_confirming(ANSWER, &keep(&shown), given);
        rig.spawner.run_until_stalled();
        block_on(answering.outcome()).unwrap()
    };
    // The connection's name is what confirms it, not the account or the program.
    for text in [None, Some(GCLOUD), Some(USER), Some("imported")] {
        let refused = rig.run_as(Caller::Interface, ANSWER, &keep(&shown), text);
        assert_eq!(code(refused), CONFIRMATION_REQUIRED.as_str(), "{text:?}");
    }
    let refused = answer(Given::of(names(), Vec::new())).unwrap_err();
    assert_eq!(refused.code(), CONFIRMATION_REQUIRED);
    assert_eq!(refused.fact("outdated"), Some(true.into()));
    let refused = answer(Given::from(names()).prepared_for(LeadsTo::real("demo-other")));
    assert_eq!(code(refused), "connections.changed_meanwhile");
    for given in [
        Given::from(names()).tagged(Tag::Production),
        Given::from(names()).read_only(true),
        Given::from(names()).named("Other".to_owned()),
    ] {
        assert_eq!(code(answer(given)), CONFIRMATION_REQUIRED.as_str());
    }
    assert!(rig.has_none(ID));
    assert!(rig.waits(), "the question can still be answered");

    let slot = &rig.engine.local().net().gcloud;
    let pending = slot.lock().pending.clone().unwrap();
    let super::super::Purpose::Give(record) = &pending.purpose else {
        panic!("it is for the connection");
    };
    let new = firecraft_auth::pasted::CredentialPrincipal::Gcloud(
        firecraft_auth::token_info::Principal::Known(USER.to_owned()),
    );
    let compared = crate::commands::connections::edit::compared(record, &new, None);
    let given = Given::of(names(), vec![StatedChange::credential(&compared)])
        .prepared_for(LeadsTo::real("demo-project"))
        .named("Imported".to_owned())
        .tagged(Tag::Development)
        .read_only(false);
    assert_eq!(answer(given).unwrap()["outcome"], "given");
}

/// The location is saved for this connection alone: another without one stays without it. A copy
/// of the connection shares it, and gets the one confirmed again with it (SEC-126, CON-062).
#[test]
fn no_other_connection_is_given_the_location() {
    covers!("LOC-041", "CON-125", "SEC-126");
    let rig = rig();
    let claims = json!({ "principal": USER });
    let both = [
        member(ID, "Imported", &claims),
        member(SECOND, "Second", &claims),
    ];
    rig.import("add", &both);
    let second = rig.one(SECOND);
    rig.keeps(&rig.asked(ID), "Imported").unwrap();
    assert_eq!(rig.one(SECOND), second);
    assert_eq!(second["state"]["state"], "credential_needed");
    assert_eq!(rig.stored("credentials"), 1);

    let copy = rig
        .run("connections.duplicate", &json!({ "connection": ID }))
        .unwrap()["id"]
        .clone();
    rig.process.put_file(GCLOUD, facts(5000));
    let confirmed = rig.runs_it(&rig.examines(ID)).unwrap();
    assert_eq!(confirmed["outcome"], "location_confirmed", "{confirmed}");
    let mut wanted = [ID.to_owned(), copy.as_str().unwrap().to_owned()];
    wanted.sort();
    assert_eq!(confirmed["connections"], json!(wanted));
    assert_eq!(rig.one(SECOND), second);
}

/// While whose token it is cannot be learned, the user can give it all the same, and the
/// connection is of an unknown account then, whatever the file claims (CON-021, SEC-065).
#[test]
fn an_account_that_is_not_known_is_said_and_kept_as_unknown() {
    covers!("CON-021", "CON-101", "SEC-065");
    let rig = imported(Some(USER));
    rig.google.answer_info(Info::Fails);
    let shown = rig.asked(ID);
    assert!(shown["account"]["address"].is_null());
    let compared = &shown["gives"]["compared"];
    assert_eq!(compared["principals"], "neither_known");
    assert_eq!(compared["claimed"]["shown"], USER);
    let given = rig.keeps(&shown, "Imported").unwrap();
    assert!(given["connection"]["principal"].is_null(), "{given}");
    assert_eq!(given["connection"]["state"]["state"], "ready");
}

/// A connection whose location was cleared with the credentials was used here, so its account is
/// known: the same one is not asked about, another one is with both named, and one that cannot be
/// learned is never taken for it. A copy that shared the location is given none (CON-021, CON-101).
#[test]
fn a_connection_whose_location_was_cleared_keeps_its_account() {
    covers!("CON-021", "CON-101", "LOC-042");
    let rig = rig();
    let id = connection_of(&rig.add("synthetic-token"))["id"].clone();
    let id = id.as_str().unwrap();
    let copy = json!({ "connection": id, "name": "Copy" });
    let copy = rig.run("connections.duplicate", &copy).unwrap()["id"].clone();
    let copy = copy.as_str().unwrap();
    let clear = json!({ "family": "credentials" });
    rig.confirmed("data.clear", &clear, "credentials").unwrap();
    let before = rig.one(id);

    rig.google.answer_info(Info::NoAddress);
    let refused = rig.runs_it(&rig.examines(id));
    assert_eq!(code(refused), "auth.gcloud.account_not_confirmed");
    assert_eq!(rig.one(id), before);
    assert!(rig.has_none(id));
    assert!(!rig.waits());

    rig.google.answer_info(Info::Of(OTHER_USER));
    let shown = rig.asked(id);
    let compared = &shown["gives"]["compared"];
    assert_eq!(compared["principals"], "both_known_differ");
    assert_eq!(compared["old"]["address"]["shown"], USER);
    assert!(compared["claimed"].is_null());
    assert_eq!(rig.one(id), before);

    rig.google.answer_info(Info::Of(USER));
    let confirmed = rig.runs_it(&rig.examines(id)).unwrap();
    assert_eq!(confirmed["outcome"], "location_confirmed", "{confirmed}");
    assert_eq!(confirmed["connections"], json!([id]));
    let now = rig.one(id);
    assert_eq!(now["state"]["state"], "ready");
    assert_eq!(now["principal"]["shown"], USER);
    // Neither at once nor once it is read from the store again.
    assert_eq!(rig.one(copy)["state"]["state"], "credential_needed");
    let rig = rig.restarted();
    assert_eq!(rig.one(id)["state"]["state"], "ready");
    assert_eq!(rig.one(copy)["state"]["state"], "credential_needed");
}
