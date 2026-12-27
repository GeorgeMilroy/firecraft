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
use crate::commands::connections::{CheckCredential, OldKey};
use crate::connections::view::Tag;
use crate::settings::SettingChange;
use crate::{CONFIRMATION_REQUIRED, Caller, Given, Going, LeadsTo, StatedChange, StoreNeed};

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
        let places = [first, second].map(|(id, params, _)| self.place_of_marks(id, params));
        let [first_place, second_place] = places;
        let held = block_on(self.engine.local_shared().hold(StoreNeed::Open))
            .unwrap()
            .unwrap();
        let start = |(id, params, confirm): &Call<'_>, place: Option<LeadsTo>| {
            let given: Vec<String> = confirm.iter().map(|text| (*text).to_owned()).collect();
            let given = match place {
                Some(place) => Given::from(given).prepared_for(place),
                None => Given::from(given),
            };
            let invocation = self
                .engine
                .by(Caller::Interface)
                .invoke_confirming(id, params, given);
            self.spawner.run_until_stalled();
            invocation
        };
        let (mut first, mut second) = (start(first, first_place), start(second, second_place));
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

/// Every command that changes what a connection is, what protects it or what is kept for it, with
/// the confirmation it asks for: `id` leads to `demo-project`, with the database `orders` added by
/// hand and marked.
fn on_connection(id: &str) -> Vec<(&'static str, Value, Option<&'static str>)> {
    let orders = json!({ "connection": id, "kind": "firestore_database", "name": "orders" });
    let mut unmark = orders.clone();
    super::merge(&mut unmark, &json!({ "read_only": false }));
    let invoices = json!({ "connection": id, "kind": "firestore_database", "name": "invoices" });
    let query = json!({
        "firecraft": "query", "formatVersion": 1, "parent": "",
        "structuredQuery": { "from": [{ "collectionId": "users" }] },
    });
    let view = json!({
        "service": "firestore", "pattern": "users", "name": "Paid",
        "view": {
            "view_kind": "table", "columns": "[]", "sort": "[]", "filter": "[\"total\"]",
            "preview": "{}",
        },
        "filter_values": { "connection": id, "database": "orders", "values": "[7]" },
    });
    let scoped = |scope: Value| json!({ "name": "All", "query": query, "scope": scope });
    let key = key_file(OTHER_ACCOUNT, 12);
    vec![
        ("connections.read_only_marks.set", unmark, Some("orders")),
        ("connections.resources.remove", orders, Some("orders")),
        ("connections.resources.add", invoices, None),
        (
            "connections.update",
            json!({ "connection": id, "environment": "development" }),
            Some("Shop"),
        ),
        (
            "connections.set_credential",
            json!({ "connection": id, "key": key }),
            Some("Shop"),
        ),
        (
            "connections.check_credential",
            json!({ "connection": id, "key": key }),
            None,
        ),
        ("connections.duplicate", json!({ "connection": id }), None),
        (
            "connections.add_project",
            json!({ "from": id, "project_id": "demo-other", "environment": "staging" }),
            None,
        ),
        (
            "connections.credential_users",
            json!({ "connection": id }),
            None,
        ),
        (
            "firestore.queries.save",
            scoped(json!({ "databases": [{ "connection": id, "database": "orders" }] })),
            None,
        ),
        (
            "firestore.queries.save",
            scoped(json!({ "connection": id })),
            None,
        ),
        ("data_views.save", view, None),
        (
            "connections.remove_credential",
            json!({ "connection": id }),
            Some("Shop"),
        ),
        (
            "connections.remove",
            json!({ "connection": id }),
            Some("Shop"),
        ),
    ]
}

/// What was chosen while the connection led to another project is not done to this one, whatever
/// text confirms it; what was chosen here is (LOC-041).
#[test]
fn what_was_chosen_for_another_project_changes_nothing_of_this_one() {
    covers!("LOC-041", "SEC-110", "SEC-131", "CON-054", "CON-101");
    let marked = || {
        let rig = rig();
        let id = id_of(&rig.add_key(&json!({ "name": "Shop", "environment": "production" })));
        let database = json!({ "connection": id, "kind": "firestore_database", "name": "orders" });
        rig.run("connections.resources.add", &database).unwrap();
        let mut marks = database;
        super::merge(&mut marks, &json!({ "read_only": true }));
        rig.run("connections.read_only_marks.set", &marks).unwrap();
        (rig, id)
    };
    let given = |text: Option<&str>, project: &str| {
        let texts: Vec<String> = text.iter().map(|text| (*text).to_owned()).collect();
        Given::from(texts).prepared_for(LeadsTo::real(project))
    };
    let (rig, id) = marked();
    let before = (rig.list(), rig.stored("credentials"));
    for (command, params, text) in on_connection(&id) {
        let refused = rig.given(command, &params, given(text, "demo-other"));
        assert_eq!(
            super::code(refused),
            "connections.changed_meanwhile",
            "{command}"
        );
        assert_eq!((rig.list(), rig.stored("credentials")), before, "{command}");
    }
    for family in ["saved_queries", "saved_views"] {
        assert_eq!(rig.stored(family), 0, "{family}");
    }
    for (at, (command, ..)) in on_connection(&id).iter().enumerate() {
        let (rig, id) = marked();
        let (_, params, text) = on_connection(&id).swap_remove(at);
        let done = rig.given(command, &params, given(text, "demo-project"));
        assert!(done.is_ok(), "{command}: {done:?}");
    }
}

/// An answer to a question that showed the connection with another tag than it has does nothing;
/// one that showed the tag it has counts (SEC-051).
#[test]
fn an_answer_counts_only_for_the_tag_that_was_shown() {
    covers!("SEC-110", "SEC-131", "CON-054", "CON-109");
    let marked = || {
        let rig = rig();
        let id = id_of(&rig.add_key(&json!({ "name": "Shop", "environment": "production" })));
        let database = json!({ "connection": id, "kind": "firestore_database", "name": "orders" });
        rig.run("connections.resources.add", &database).unwrap();
        let mut marks = database;
        super::merge(&mut marks, &json!({ "read_only": true }));
        rig.run("connections.read_only_marks.set", &marks).unwrap();
        (rig, id)
    };
    let asked = [
        "connections.read_only_marks.set",
        "connections.resources.remove",
        "connections.remove_credential",
        "connections.remove",
    ];
    let given = |text: Option<&str>, tag: Tag| {
        let texts: Vec<String> = text.iter().map(|text| (*text).to_owned()).collect();
        let place = LeadsTo::real("demo-project");
        Given::from(texts).prepared_for(place).tagged(tag)
    };
    let mut tried = 0;
    for at in 0..on_connection("").len() {
        let (rig, id) = marked();
        let (command, params, text) = on_connection(&id).swap_remove(at);
        if !asked.contains(&command) {
            continue;
        }
        tried += 1;
        let before = (rig.list(), rig.stored("credentials"));
        let refused = rig.given(command, &params, given(text, Tag::Development));
        assert!(is_outdated(&unconfirmed(refused)), "{command}");
        assert_eq!((rig.list(), rig.stored("credentials")), before, "{command}");
        let done = rig.given(command, &params, given(text, Tag::Production));
        assert!(done.is_ok(), "{command}: {done:?}");
    }
    assert_eq!(tried, asked.len());
}

/// A question about a mark says whether the connection stays read-only without it. The answer counts
/// only while that is so.
#[test]
fn a_mark_goes_only_while_the_connection_is_read_only_or_not_as_was_said() {
    covers!("SEC-110", "SEC-131");
    for (command, params) in [
        (
            "connections.read_only_marks.set",
            json!({ "read_only": false }),
        ),
        ("connections.resources.remove", json!({})),
    ] {
        let rig = rig();
        let id = id_of(&rig.add_key(&json!({ "name": "Shop", "read_only": true })));
        let database = json!({ "connection": id, "kind": "firestore_database", "name": "orders" });
        rig.run("connections.resources.add", &database).unwrap();
        let mut marks = database.clone();
        super::merge(&mut marks, &json!({ "read_only": true }));
        rig.run("connections.read_only_marks.set", &marks).unwrap();
        let mut params = params;
        super::merge(&mut params, &database);
        let answer = |read_only| {
            let given = Given::from(vec!["orders".to_owned()]).read_only(read_only);
            rig.given(
                command,
                &params,
                given.prepared_for(LeadsTo::real("demo-project")),
            )
        };
        let writable = json!({ "connection": id, "read_only": false });
        rig.confirmed("connections.update", &writable, "Shop")
            .unwrap();
        let before = rig.list();
        assert!(is_outdated(&unconfirmed(answer(true))), "{command}");
        assert_eq!(rig.list(), before, "{command}");
        answer(false).unwrap();
        assert_ne!(rig.list(), before, "{command}");
    }
}

/// A mark is named by its database alone, so the interface has to say of which project it is.
#[test]
fn the_interface_changes_no_mark_without_saying_whose_it_is() {
    covers!("SEC-110", "LOC-041");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({ "name": "Shop" })));
    let database = json!({ "connection": id, "kind": "firestore_database", "name": "orders" });
    rig.run("connections.resources.add", &database).unwrap();
    let mut marks = database.clone();
    super::merge(&mut marks, &json!({ "read_only": true }));
    for (command, params) in [
        ("connections.read_only_marks.set", marks),
        ("connections.resources.remove", database),
    ] {
        let before = rig.list();
        let refused = rig.given(command, &params, Given::default());
        assert_eq!(super::code(refused), "safety.place_unstated", "{command}");
        assert_eq!(rig.list(), before, "{command}");
        // The command line names the connection itself, and says nothing more.
        rig.run_as(Caller::Cli, command, &params, Some("orders"))
            .unwrap();
        assert_ne!(rig.list(), before, "{command}");
    }
}

/// The connections that go with a credential are those the question named, by the names and with the
/// tags they had and where they led.
#[test]
fn a_credential_is_removed_only_with_the_connections_that_were_named() {
    covers!("CON-109", "SEC-131", "LOC-041");
    let rig = rig();
    let shop = json!({ "name": "Shop", "environment": "production" });
    let id = id_of(&rig.add_key(&shop));
    let params = json!({ "connection": id });
    let named = |id: &str, name: &str, project: &str, environment| Going {
        connection: id.to_owned(),
        name: name.to_owned(),
        leads: LeadsTo::real(project),
        environment,
    };
    let at_copy = |id: &str, project: &str, environment| named(id, "Copy", project, environment);
    let as_it_is = |id: &str| named(id, "Shop", "demo-project", Tag::Production);
    let shown = |going: Vec<Going>| {
        let change = StatedChange::removed_with_credential(&going);
        Given::of(vec!["Shop".to_owned()], vec![change])
    };
    let copy = rig
        .run(
            "connections.duplicate",
            &json!({ "connection": id, "name": "Copy", "environment": "production" }),
        )
        .unwrap();
    let copy = copy["id"].as_str().unwrap().to_owned();
    let command = "connections.remove_credential";
    for going in [
        vec![as_it_is(&id)],
        vec![as_it_is(&id), at_copy(&copy, "demo-other", Tag::Production)],
        // The other one had another tag, or another name, when it was named.
        vec![
            as_it_is(&id),
            at_copy(&copy, "demo-project", Tag::Development),
        ],
        vec![
            as_it_is(&id),
            named(&copy, "Second", "demo-project", Tag::Production),
        ],
    ] {
        let refused = rig.given(command, &params, shown(going));
        assert!(is_outdated(&unconfirmed(refused)));
        assert_eq!(rig.list().len(), 2);
    }
    // In whatever order they are named.
    let both = vec![
        at_copy(&copy, "demo-project", Tag::Production),
        as_it_is(&id),
    ];
    rig.given(command, &params, shown(both)).unwrap();
    assert!(rig.list().is_empty());
}

/// Before a key goes the engine says whether the same key is still saved here afterwards, and for
/// how many connections; after it went, the same.
#[test]
fn what_becomes_of_a_key_is_said_before_and_after_it_goes() {
    covers!("SEC-076", "CON-054", "CON-101", "CON-109", "SEC-007");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({ "name": "Shop" })));
    let of = json!({ "connection": id });
    let users = || rig.run("connections.credential_users", &of).unwrap()["key"].clone();
    let key = |destroyed: bool, others: u64, copies: u64| {
        json!({
            "on_device": true, "destroyed": destroyed, "other_connections": others,
            "other_copies": copies, "perhaps_copies": 0, "kept_for_unreadable": false,
        })
    };
    assert_eq!(users(), key(true, 0, 0));
    let copy = json!({ "connection": id, "name": "Copy" });
    let copy = rig.run("connections.duplicate", &copy).unwrap()["id"].clone();
    // The same file, given once more; and the key of another account, which is another one.
    let twin = id_of(&rig.add_key(&json!({ "name": "Twin" })));
    rig.add_key(&json!({ "name": "Next", "key": key_file(OTHER_ACCOUNT, 12) }));
    assert_eq!(users(), key(false, 1, 1));

    let replace = json!({ "connection": id, "key": key_file(OTHER_ACCOUNT, 13) });
    let checked = rig.run("connections.check_credential", &replace).unwrap();
    assert_eq!(checked["old_key"], key(false, 1, 1));
    let replaced = rig
        .confirmed("connections.set_credential", &replace, "Shop")
        .unwrap();
    assert_eq!(replaced["old_key"], key(false, 1, 1));
    assert_eq!(rig.stored("credentials"), 4);

    let copy = json!({ "connection": copy });
    let asked = unconfirmed(rig.run("connections.remove", &copy));
    assert_eq!(asked.fact("other_copies"), Some(1_u64.into()));
    assert_eq!(asked.fact("credential_destroyed"), Some(true.into()));
    let asked = unconfirmed(rig.run("connections.remove_credential", &copy));
    assert_eq!(asked.fact("other_copies"), Some(1_u64.into()));
    let removed = rig
        .confirmed("connections.remove_credential", &copy, "Copy")
        .unwrap();
    assert_eq!(removed["others"], 1);
    let twin = json!({ "connection": twin });
    let removed = rig.confirmed("connections.remove", &twin, "Twin").unwrap();
    assert_eq!(removed["key"], key(true, 0, 0));
}

/// What becomes of the key was said in the question; when that changed meanwhile, nothing goes.
#[test]
fn a_connection_is_removed_only_while_its_key_goes_or_stays_as_was_said() {
    covers!("SEC-076", "CON-054", "SEC-131");
    let rig = rig();
    let id = id_of(&rig.add_key(&json!({ "name": "Shop" })));
    let params = json!({ "connection": id });
    let asked = || unconfirmed(rig.run("connections.remove", &params));
    let shown = |asked: &Error| {
        let key = StatedChange::key_given_up(OldKey::asked(asked).as_ref());
        Given::of(vec!["Shop".to_owned()], vec![key])
    };
    let alone = asked();
    // The same file for another connection: the key was said to go, and would stay on the device.
    let twin = id_of(&rig.add_key(&json!({ "name": "Twin" })));
    let refused = rig.given("connections.remove", &params, shown(&alone));
    assert!(is_outdated(&unconfirmed(refused)));
    assert_eq!(rig.list().len(), 2);
    let twice = asked();
    let gone = json!({ "connection": twin });
    rig.confirmed("connections.remove", &gone, "Twin").unwrap();
    let refused = rig.given("connections.remove", &params, shown(&twice));
    assert!(is_outdated(&unconfirmed(refused)));
    rig.given("connections.remove", &params, shown(&asked()))
        .unwrap();
    assert!(rig.list().is_empty());
}

/// Automatic counts cost reads (FS-202): off for a new connection and for a copy of one that has
/// them on, and turned on in Production only by who confirms it.
#[test]
fn automatic_counts_are_off_until_turned_on_and_confirmed_in_production() {
    covers!("FS-202");
    let rig = rig();
    let id = id_of(&rig.add_token(&json!({ "name": "Shop", "environment": "development" })));
    let on = json!({ "connection": id, "automatic_counts": true });
    let off = json!({ "connection": id, "automatic_counts": false });
    let update = "connections.update";
    assert_eq!(rig.list()[0]["automatic_counts"], false);

    rig.run(update, &on).unwrap();
    assert_eq!(rig.list()[0]["automatic_counts"], true);
    let copy = json!({ "connection": id });
    let copy = rig.run("connections.duplicate", &copy).unwrap();
    assert_eq!(copy["automatic_counts"], false);
    rig.run(update, &off).unwrap();

    let production = json!({ "connection": id, "environment": "production" });
    rig.confirmed(update, &production, "Shop").unwrap();
    let refused = rig.run(update, &on).unwrap_err();
    assert_eq!(refused.code(), crate::CONFIRMATION_REQUIRED);
    let asked = refused.fact("change").and_then(|change| change.as_text());
    assert_eq!(asked, Some("automatic_counts"));
    assert_eq!(rig.list()[0]["automatic_counts"], false);
    rig.confirmed(update, &on, "Shop").unwrap();
    assert_eq!(rig.list()[0]["automatic_counts"], true);
    // Turning them off takes nothing away.
    rig.run(update, &off).unwrap();
    assert_eq!(rig.list()[0]["automatic_counts"], false);
}
