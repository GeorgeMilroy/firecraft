//! A confirmation covers the change that is written, not the one there was when it was judged
//! (SEC-131): two invocations at once, held in the one order that lets the first write between the
//! second's confirmation and its body, and an interface that says which changes the user was shown.
//!
//! The order is forced, not left to threads: the test holds the store while both invocations
//! begin, and the store goes to whoever has waited longest, so with the store let go they take
//! turns in the order they were started.

use firecraft_model::Error;
use firecraft_ports::fakes::block_on;
use firecraft_testkit::covers;
use serde_json::{Value, json};

use super::{ACCOUNT, OTHER_ACCOUNT, Rig, id_of, key_file, rig};
use crate::commands::connections::CheckCredential;
use crate::connections::view::Tag;
use crate::settings::SettingChange;
use crate::{CONFIRMATION_REQUIRED, Caller, Given, StatedChange, StoreNeed};

/// One invocation: the command, its parameters and the confirmation given.
type Call<'a> = (&'a str, Value, Option<&'a str>);

const DAYS: &str = "retention.activity_days";

impl Rig {
    /// Runs both at once, taking the store in turns from `first` on.
    fn in_turns(
        &self,
        first: &Call<'_>,
        second: &Call<'_>,
    ) -> (Result<Value, Error>, Result<Value, Error>) {
        let held = block_on(self.engine.local_shared().hold(StoreNeed::Open))
            .unwrap()
            .unwrap();
        let start = |(id, params, confirm): &Call<'_>| {
            let given: Vec<String> = confirm.iter().map(|text| (*text).to_owned()).collect();
            let invocation = self
                .engine
                .by(Caller::Interface)
                .invoke_confirming(id, params, given);
            self.spawner.run_until_stalled();
            invocation
        };
        let (mut first, mut second) = (start(first), start(second));
        drop(held);
        self.spawner.run_until_stalled();
        (
            block_on(first.outcome()).unwrap(),
            block_on(second.outcome()).unwrap(),
        )
    }

    fn given(&self, id: &str, params: &Value, given: Given) -> Result<Value, Error> {
        let mut invocation = self
            .engine
            .by(Caller::Interface)
            .invoke_confirming(id, params, given);
        self.spawner.run_until_stalled();
        block_on(invocation.outcome()).unwrap()
    }

    fn setting(&self, key: &str) -> Value {
        self.run("settings.get", &json!({ "key": key })).unwrap()["settings"][0]["value"].clone()
    }

    fn days(&self, days: u32) {
        let params = json!({ "key": DAYS, "value": days });
        self.confirmed("settings.set", &params, DAYS).unwrap();
    }
}

fn unconfirmed(result: Result<Value, Error>) -> Error {
    let error = result.unwrap_err();
    assert_eq!(error.code(), CONFIRMATION_REQUIRED);
    error
}

fn is_outdated(error: &Error) -> bool {
    error.fact("outdated") == Some(true.into())
}

#[test]
fn a_connection_that_became_protected_meanwhile_is_not_weakened_unconfirmed() {
    covers!("SEC-131");
    let rig = rig();
    let id = id_of(&rig.add_token(&json!({ "name": "Shop", "environment": "development" })));
    let update = |extra: Value| {
        let mut params = json!({ "connection": id });
        super::merge(&mut params, &extra);
        params
    };
    // The second asks for what the connection already is, which needs no confirmation, until the
    // first has written.
    for (protects, weakens, member, kept) in [
        (
            json!({ "environment": "production" }),
            json!({ "environment": "development" }),
            "environment",
            json!("production"),
        ),
        (
            json!({ "read_only": true }),
            json!({ "read_only": false }),
            "read_only",
            json!(true),
        ),
    ] {
        let (first, second) = rig.in_turns(
            &("connections.update", update(protects), Some("Shop")),
            &("connections.update", update(weakens), None),
        );
        first.unwrap();
        let refused = unconfirmed(second);
        assert_eq!(
            refused.fact("change").and_then(|change| change.as_text()),
            Some(member)
        );
        assert_eq!(rig.list()[0][member], kept);
    }
}

#[test]
fn a_setting_changed_meanwhile_is_not_weakened_unconfirmed() {
    covers!("SEC-131", "LOC-044");
    for (id, params) in [
        ("settings.set", json!({ "key": DAYS, "value": 30 })),
        ("settings.reset", json!({})),
    ] {
        let rig = rig();
        let longer = json!({ "key": DAYS, "value": 60 });
        let (first, second) = rig.in_turns(
            &("settings.set", longer, Some(DAYS)),
            &(id, params.clone(), None),
        );
        first.unwrap();
        unconfirmed(second);
        assert_eq!(rig.setting(DAYS), 60, "{id}");
        rig.confirmed(id, &params, DAYS).unwrap();
        assert_eq!(rig.setting(DAYS), 30, "{id}");
    }
}

#[test]
fn a_read_only_mark_set_meanwhile_is_not_removed_unconfirmed() {
    covers!("SEC-110", "SEC-131");
    for (id, extra) in [
        (
            "connections.read_only_marks.set",
            json!({ "read_only": false }),
        ),
        ("connections.resources.remove", json!({})),
    ] {
        let rig = rig();
        let connection = id_of(&rig.add_token(&json!({})));
        let database = json!({
            "connection": connection, "kind": "firestore_database", "name": "orders",
        });
        rig.run("connections.resources.add", &database).unwrap();
        let mut marks = database.clone();
        super::merge(&mut marks, &json!({ "read_only": true }));
        let mut removes = database.clone();
        super::merge(&mut removes, &extra);
        // Setting a mark takes the store once, so the command that is judged first starts first.
        let (removed, marked) = rig.in_turns(
            &(id, removes.clone(), None),
            &("connections.read_only_marks.set", marks, None),
        );
        marked.unwrap();
        unconfirmed(removed);
        rig.confirmed(id, &removes, "orders").unwrap();
    }
}

/// A command that writes a connection's whole record writes the record as it is then: a read-only
/// state another command set after this one had read the connection stays.
#[test]
fn a_change_of_something_else_does_not_undo_a_protection_set_meanwhile() {
    covers!("SEC-131", "SEC-050", "CON-101");
    for resource in [true, false] {
        let rig = rig();
        let connection = id_of(&rig.add_key(&json!({ "name": "Shop" })));
        let other = if resource {
            let params = json!({
                "connection": connection, "kind": "firestore_database", "name": "orders",
            });
            ("connections.resources.add", params, None)
        } else {
            let params = json!({ "connection": connection, "key": key_file(ACCOUNT, 12) });
            ("connections.set_credential", params, None)
        };
        let protects = json!({ "connection": connection, "read_only": true });
        let (first, second) = rig.in_turns(&other, &("connections.update", protects, Some("Shop")));
        first.unwrap();
        second.unwrap();
        assert_eq!(rig.list()[0]["read_only"], true, "resource: {resource}");
    }
}

#[test]
fn a_credential_replaced_meanwhile_by_another_accounts_is_not_replaced_unconfirmed() {
    covers!("CON-101", "SEC-131");
    // A text given along confirms nothing either: it was given for the account there was.
    for text in [None, Some("Shop")] {
        let rig = rig();
        let connection = id_of(&rig.add_key(&json!({ "name": "Shop" })));
        let replace = |address: &str, number: u8| json!({ "connection": connection, "key": key_file(address, number) });
        // The first replaces the account, confirmed; the second is of the account there was, which
        // needed no confirmation when it was judged.
        let (first, second) = rig.in_turns(
            &(
                "connections.set_credential",
                replace(OTHER_ACCOUNT, 12),
                Some("Shop"),
            ),
            &("connections.set_credential", replace(ACCOUNT, 13), text),
        );
        // Both read the connection before either wrote; the first writes, the second is refused.
        first.unwrap();
        assert!(is_outdated(&unconfirmed(second)));
        assert_eq!(rig.list()[0]["principal"]["details"], OTHER_ACCOUNT);
        assert_eq!(rig.stored("credentials"), 1);
    }
}

/// Every fact of the question is judged again, not only the account: the label the user typed for
/// a pasted token, and how the connection signs in.
#[test]
fn a_credential_whose_label_changed_meanwhile_is_not_replaced_unconfirmed() {
    covers!("CON-101", "SEC-131");
    let rig = rig();
    let connection = id_of(&rig.add_token(&json!({ "name": "Shop", "label": "first" })));
    let replace = json!({ "connection": connection, "key": key_file(ACCOUNT, 13) });
    let (first, second) = rig.in_turns(
        &(
            "connections.update",
            json!({ "connection": connection, "principal_label": "second" }),
            None,
        ),
        &("connections.set_credential", replace.clone(), Some("Shop")),
    );
    first.unwrap();
    assert!(is_outdated(&unconfirmed(second)));
    assert_eq!(rig.list()[0]["method"], "pasted_token");
    assert_eq!(rig.stored("credentials"), 0);
    // Asked again, with nothing changed since, the same text confirms.
    rig.confirmed("connections.set_credential", &replace, "Shop")
        .unwrap();
    assert_eq!(rig.list()[0]["principal"]["details"], ACCOUNT);
}

#[test]
fn a_confirmation_of_the_credential_shown_confirms_no_other() {
    covers!("CON-101", "SEC-131");
    let rig = rig();
    let connection = id_of(&rig.add_token(&json!({ "name": "Shop", "label": "first" })));
    let replace = json!({ "connection": connection, "key": key_file(ACCOUNT, 13) });
    let shown = || {
        let checked = rig
            .engine
            .by(Caller::Interface)
            .call::<CheckCredential>(serde_json::from_value(replace.clone()).unwrap());
        let mut checked = checked;
        rig.spawner.run_until_stalled();
        let checked = block_on(checked.outcome()).unwrap().unwrap();
        assert!(checked.asks_confirmation);
        let change = StatedChange::credential(&checked);
        assert!(!format!("{change:?}").contains("first"));
        Given::of(vec!["Shop".to_owned()], vec![change])
    };
    let seen = shown();
    rig.run(
        "connections.update",
        &json!({ "connection": connection, "principal_label": "second" }),
    )
    .unwrap();
    // The label was changed while the user read the question: nothing is replaced.
    let refused = rig.given("connections.set_credential", &replace, seen);
    assert!(is_outdated(&unconfirmed(refused)));
    assert_eq!(rig.list()[0]["method"], "pasted_token");
    rig.given("connections.set_credential", &replace, shown())
        .unwrap();
    assert_eq!(rig.list()[0]["principal"]["details"], ACCOUNT);
}

#[test]
fn a_confirmation_of_the_changes_shown_confirms_no_others() {
    covers!("SEC-131");
    let rig = rig();
    let id = id_of(&rig.add_token(&json!({ "name": "Shop", "environment": "staging" })));
    let params = json!({ "connection": id, "environment": "development", "notes": "x" });
    let shown = |before| {
        let change = StatedChange::environment(before, Tag::Development);
        Given::of(vec!["Shop".to_owned()], vec![change])
    };
    // The user was shown Staging to Development; the connection became Production.
    rig.confirmed(
        "connections.update",
        &json!({ "connection": id, "environment": "production" }),
        "Shop",
    )
    .unwrap();
    let refused = unconfirmed(rig.given("connections.update", &params, shown(Tag::Staging)));
    assert!(is_outdated(&refused));
    assert_eq!(rig.list()[0]["environment"], "production");
    assert_eq!(rig.list()[0]["notes"], "");
    rig.given("connections.update", &params, shown(Tag::Production))
        .unwrap();
    assert_eq!(rig.list()[0]["environment"], "development");
    // Nothing is weakened any more: what the user was asked about is not what would be saved.
    let refused = rig.given("connections.update", &params, shown(Tag::Production));
    assert!(is_outdated(&unconfirmed(refused)));
    // A text alone, as the CLI gives it, is judged by itself.
    rig.confirmed("connections.update", &params, "Shop")
        .unwrap();
    assert!(!format!("{:?}", shown(Tag::Staging)).contains("Shop"));
}

#[test]
fn a_confirmation_of_the_settings_shown_confirms_no_others() {
    covers!("SEC-131", "LOC-044");
    let rig = rig();
    let shown = |from: u32, to: u32| {
        let change = StatedChange::setting(&SettingChange {
            key: DAYS,
            from: from.into(),
            to: to.into(),
            weakens: true,
        });
        Given::of(vec![DAYS.to_owned()], vec![change])
    };
    for (id, params, to) in [
        ("settings.set", json!({ "key": DAYS, "value": 7 }), 7),
        ("settings.reset", json!({}), 30),
    ] {
        rig.days(90);
        let refused = unconfirmed(rig.given(id, &params, shown(60, to)));
        assert!(is_outdated(&refused), "{id}");
        assert_eq!(rig.setting(DAYS), 90, "{id}");
        rig.given(id, &params, shown(90, to)).unwrap();
        assert_eq!(rig.setting(DAYS), to, "{id}");
    }
}

#[test]
fn an_import_confirmed_for_other_values_than_those_kept_now_changes_nothing() {
    covers!("SEC-131", "SEC-065", "LOC-045");
    let rig = rig();
    let id = id_of(&rig.add_token(&json!({ "name": "Shop", "environment": "development" })));
    let contents = rig.run("settings.export", &json!({})).unwrap()["contents"].clone();
    let tag = |environment: &str| {
        let params = json!({ "connection": id, "environment": environment });
        rig.confirmed("connections.update", &params, "Shop")
            .unwrap();
    };
    tag("staging");
    rig.days(60);
    let key = format!("connection:{id}:environment");
    let confirmed = vec![DAYS.to_owned(), key.clone()];
    let params = json!({
        "contents": contents, "sections": ["settings", "connections"], "apply": true,
        "confirmed": confirmed, "connections": [{ "id": id, "choice": "replace" }],
    });
    let shown = |tag: &str, days: u32| {
        let days = StatedChange::setting(&SettingChange {
            key: DAYS,
            from: days.into(),
            to: 30.into(),
            weakens: true,
        });
        let tag = StatedChange::imported(&key, &json!(tag), &json!("development"));
        // Nothing saved is old enough to go.
        let deleted = StatedChange::deleted(&crate::RetentionReport::default());
        Given::of(Vec::new(), vec![days, deleted, tag])
    };
    let seen = shown("staging", 60);
    tag("production");
    let refused = rig
        .given("settings.import", &params, seen.clone())
        .unwrap_err();
    assert_eq!(
        refused.code(),
        crate::commands::settings::IMPORT_UNCONFIRMED
    );
    assert!(is_outdated(&refused));
    assert_eq!(rig.list()[0]["environment"], "production");
    assert_eq!(rig.setting(DAYS), 60);
    tag("staging");
    rig.days(90);
    assert!(rig.given("settings.import", &params, seen).is_err());
    assert_eq!(rig.setting(DAYS), 90);
    rig.given("settings.import", &params, shown("staging", 90))
        .unwrap();
    assert_eq!(rig.list()[0]["environment"], "development");
    assert_eq!(rig.setting(DAYS), 30);
}
