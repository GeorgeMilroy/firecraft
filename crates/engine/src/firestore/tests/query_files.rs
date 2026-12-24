//! The saved queries as a settings file: what is written, what is refused before anything is
//! changed, and which connection an entry of a scope is here (FS-058, LOC-045, SEC-061, SEC-065).

use std::collections::BTreeSet;

use super::queries::users_query;
use super::*;
use crate::settings;

const EXPORT: &str = "firestore.query_files.export";
const IMPORT: &str = "firestore.query_files.import";
const FIRST: &str = "11111111-1111-4111-8111-111111111111";
const SECOND: &str = "22222222-2222-4222-8222-222222222222";
const ELSEWHERE: &str = "99999999-9999-4999-8999-999999999999";
const SECRET: &str = "s3cret-value";

fn query() -> Value {
    users_query(&json!({"limit": 5}))
}

/// One saved query as a file has it.
fn entry(id: &str, name: &str, scope: &Value) -> Value {
    json!({"id": id, "name": name, "scope": scope, "query": query().to_string()})
}

fn file(queries: &[Value]) -> String {
    json!({"firecraft": "settings", "formatVersion": 2, "savedQueries": queries}).to_string()
}

/// A connection that is not saved here.
fn elsewhere(destination: &str) -> Value {
    json!({"id": ELSEWHERE, "projectId": "demo-project", "destination": destination})
}

fn databases(connection: &Value) -> Value {
    json!({"databases": [{"connection": connection, "database": "(default)"}]})
}

impl Rig {
    fn import(&self, contents: &str, more: &Value) -> Result<Value, Error> {
        let mut params = json!({"contents": contents, "apply": true});
        for (name, value) in more.as_object().unwrap() {
            params[name] = value.clone();
        }
        self.run(IMPORT, &params)
    }

    fn all(&self) -> Vec<Value> {
        let listed = self.ok("firestore.queries.list", &json!({}));
        listed["queries"].as_array().unwrap().clone()
    }

    fn names_here(&self) -> Vec<String> {
        let names = self.all().into_iter();
        names
            .map(|it| it["name"].as_str().unwrap().to_owned())
            .collect()
    }
}

/// What is saved goes to a file with its folders and scopes and nothing else, and comes back on a
/// device that has the connections; nothing is sent (FS-058).
#[test]
fn the_saved_queries_go_to_a_file_and_come_back() {
    covers!("FS-058", "LOC-045");
    let rig = rig();
    let (real, local) = (rig.real(), rig.emulator());
    let both = json!({"databases": [
        {"connection": real, "database": "(default)"},
        {"connection": local, "database": "other"},
    ]});
    rig.save("On one", "a/b", &json!({"connection": real}), &query());
    rig.save("On two", "", &both, &query());
    rig.save("On all", "a", &json!("all"), &query());
    let before = rig.all();
    let written = rig.ok(EXPORT, &json!({}));
    assert_eq!(
        (&written["queries"], &written["left_out"]),
        (&json!(3), &json!(0))
    );
    let contents = written["contents"].as_str().unwrap();
    let read: Value = serde_json::from_str(contents).unwrap();
    let members: Vec<&String> = read.as_object().unwrap().keys().collect();
    assert_eq!(members, ["firecraft", "formatVersion", "savedQueries"]);
    assert!(!contents.contains("synthetic-pasted-token"));

    let folder = rig.ok(EXPORT, &json!({"folder": "a"}));
    assert_eq!(folder["queries"], 2);

    for query in &before {
        let params = json!({"id": query["id"]});
        let invoker = rig.invoker();
        let confirm = crate::Options::default().confirmed(query["name"].as_str().unwrap());
        let mut deleting = invoker.invoke_with("firestore.queries.delete", &params, confirm);
        rig.spawner.run_until_stalled();
        block_on(deleting.outcome()).unwrap().unwrap();
    }
    assert!(rig.all().is_empty());
    // What it would do is said first, and changes nothing.
    let said = rig.import(contents, &json!({"apply": false})).unwrap();
    assert_eq!(
        (&said["added"], &said["applied"]),
        (&json!(3), &json!(false))
    );
    assert!(rig.all().is_empty());
    let done = rig.import(contents, &json!({})).unwrap();
    assert_eq!(
        (&done["added"], &done["unresolved"]),
        (&json!(3), &json!(0))
    );
    assert_eq!(rig.all(), before);
    assert!(rig.firestore.data_sent().is_empty());
}

/// An entry is matched by the ID, else by the project and the destination: never an emulator for
/// a project (FS-058, SEC-054); one without a match is kept and counted (FS-212).
#[test]
fn a_connection_is_found_by_its_project_and_destination_or_stays_unresolved() {
    covers!("FS-058", "FS-212", "SEC-054");
    let rig = rig();
    let local = rig.emulator();
    let contents = file(&[
        entry(FIRST, "for a project", &databases(&elsewhere("project"))),
        entry(
            SECOND,
            "for an emulator",
            &databases(&elsewhere("emulator")),
        ),
    ]);
    let done = rig.import(&contents, &json!({})).unwrap();
    assert_eq!(
        (&done["added"], &done["unresolved"]),
        (&json!(2), &json!(1))
    );
    let all = rig.all();
    let entry_of = |name: &str| {
        let query = all.iter().find(|it| it["name"] == name).unwrap();
        query["scope"]["databases"][0].clone()
    };
    let emulator = entry_of("for an emulator");
    assert_eq!(emulator["connection"], local.as_str());
    assert_eq!(emulator["unresolved"], Value::Null);
    let project = entry_of("for a project");
    assert_eq!(project["connection"], ELSEWHERE);
    assert_eq!(project["project"], "demo-project");
    assert_eq!(project["unresolved"], "connection_unknown");
}

/// With two connections that it could be, it is none of them until the user chooses one of the
/// two; another one is refused (FS-058).
#[test]
fn an_entry_that_could_be_two_connections_is_neither_until_one_is_chosen() {
    covers!("FS-058");
    let rig = rig();
    let (one, two) = (rig.real(), rig.real());
    let local = rig.emulator();
    let contents = file(&[entry(FIRST, "which", &databases(&elsewhere("project")))]);
    let said = rig.import(&contents, &json!({"apply": false})).unwrap();
    assert_eq!(said["unresolved"], 1);
    let asked = &said["ambiguous"][0];
    let candidates = asked["candidates"].as_array().unwrap();
    let ids: BTreeSet<&str> = candidates
        .iter()
        .map(|it| it["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, BTreeSet::from([one.as_str(), two.as_str()]));
    assert!(
        candidates
            .iter()
            .all(|it| !it["name"].as_str().unwrap().is_empty())
    );

    let chosen = |from: &str, to: &str| json!({"connections": [{"from": from, "to": to}]});
    for wrong in [chosen(ELSEWHERE, &local), chosen(FIRST, &one)] {
        let refused = rig.import(&contents, &wrong).unwrap_err();
        assert_eq!(refused.code().as_str(), "queries.import_connection_refused");
    }
    assert!(rig.all().is_empty());
    let done = rig.import(&contents, &chosen(ELSEWHERE, &two)).unwrap();
    assert_eq!(done["unresolved"], 0);
    assert_eq!(
        rig.all()[0]["scope"]["databases"][0]["connection"],
        two.as_str()
    );
    // Without a choice it is kept, for neither.
    let again = file(&[entry(SECOND, "neither", &databases(&elsewhere("project")))]);
    assert_eq!(rig.import(&again, &json!({})).unwrap()["unresolved"], 1);
}

/// One that is saved already waits for the user's choice, without a default (LOC-045); a name
/// that its scope has gets a number.
#[test]
fn one_that_is_saved_already_is_skipped_replaced_or_copied_as_the_user_says() {
    covers!("FS-058", "LOC-045");
    let rig = rig();
    let all = json!("all");
    let id = rig.save("mine", "", &all, &query());
    rig.save("theirs", "", &all, &query());
    let contents = file(&[entry(&id, "theirs", &all), entry(FIRST, "mine", &all)]);
    let refused = rig.import(&contents, &json!({})).unwrap_err();
    assert_eq!(refused.code().as_str(), "queries.import_choice_missing");
    assert_eq!(rig.names_here(), ["mine", "theirs"]);
    let said = rig.import(&contents, &json!({"apply": false})).unwrap();
    assert_eq!(
        (&said["existing"], &said["queries"][0]["saved_as"]),
        (&json!(1), &json!("mine"))
    );

    let done = rig.import(&contents, &json!({"existing": "skip"})).unwrap();
    assert_eq!(
        (&done["skipped"], &done["added"], &done["renamed"]),
        (&json!(1), &json!(1), &json!(1))
    );
    assert_eq!(rig.names_here(), ["mine", "mine (2)", "theirs"]);

    let only = file(&[entry(&id, "theirs", &all)]);
    let done = rig.import(&only, &json!({"existing": "copy"})).unwrap();
    assert_eq!((&done["copied"], &done["renamed"]), (&json!(1), &json!(1)));
    assert_eq!(
        rig.names_here(),
        ["mine", "mine (2)", "theirs", "theirs (2)"]
    );

    // The name that the replaced one had is free again.
    let both = file(&[entry(&id, "new", &all), entry(SECOND, "mine", &all)]);
    let done = rig.import(&both, &json!({"existing": "replace"})).unwrap();
    assert_eq!(
        (&done["replaced"], &done["added"], &done["renamed"]),
        (&json!(1), &json!(1), &json!(0))
    );
    assert_eq!(
        rig.names_here(),
        ["mine", "mine (2)", "new", "theirs", "theirs (2)"]
    );
}

/// The whole file is checked before anything is changed, the place of what is wrong is said, and
/// nothing of the file is quoted (FS-058, SEC-061, SEC-065, SEC-091).
#[test]
fn a_file_with_one_thing_wrong_changes_nothing_and_is_not_quoted() {
    covers!("FS-058", "SEC-061", "SEC-065", "SEC-091");
    let rig = rig();
    let all = json!("all");
    let good = entry(FIRST, "good", &all);
    let with = |member: &str, value: Value| {
        let mut entry = entry(SECOND, "bad", &all);
        entry[member] = value;
        entry
    };
    let many: Vec<Value> = (0..21)
        .map(|_| databases(&elsewhere("project"))["databases"][0].clone())
        .collect();
    let deep = format!("{{\"firecraft\": {}{}}}", "[".repeat(100), "]".repeat(100));
    let bad = [
        (with("id", json!("not an id")), "member", "id"),
        (with("id", json!(FIRST)), "problem", "duplicate"),
        (with("name", json!(" ")), "member", "name"),
        (with("name", json!("a\u{202e}b")), "member", "name"),
        (with("name", json!("n".repeat(121))), "member", "name"),
        (with("folder", json!("a//b")), "member", "folder"),
        (with("scope", json!({"databases": []})), "member", "scope"),
        (with("scope", json!({"databases": many})), "member", "scope"),
        (
            with("scope", json!({"connection": {"id": "x"}})),
            "member",
            "scope",
        ),
        (
            with(
                "scope",
                json!({"connection": {"id": FIRST, "projectId": "../x"}}),
            ),
            "member",
            "scope",
        ),
        (with("query", json!(SECRET)), "member", "query"),
        (with("query", json!(deep)), "member", "query"),
        (
            with("query", json!(" ".repeat((1 << 20) + 1))),
            "member",
            "query",
        ),
        (with("query", query()), "problem", "shape"),
        (with("token", json!(SECRET)), "problem", "shape"),
        (json!([]), "problem", "shape"),
    ];
    for (at, (wrong, fact, says)) in bad.into_iter().enumerate() {
        let refused = rig
            .import(&file(&[good.clone(), wrong]), &json!({}))
            .unwrap_err();
        assert_eq!(
            refused.code().as_str(),
            "settings.file.invalid_section",
            "{at}"
        );
        let said = refused
            .fact(fact)
            .and_then(|it| it.as_text().map(str::to_owned));
        assert_eq!(said.as_deref(), Some(says), "{at}");
        assert_eq!(refused.fact("item"), Some(2_usize.into()), "{at}");
        assert!(!format!("{refused:?}").contains(SECRET));
    }
    let whole = [
        (String::new(), "settings.file.not_json"),
        (
            json!({"firecraft": "query", "formatVersion": 1}).to_string(),
            "settings.file.other_kind",
        ),
        (file(&[]).replace("2", "3"), "settings.file.newer"),
        (
            " ".repeat(settings::MAX_FILE_BYTES + 1),
            "settings.file.too_large",
        ),
        (deep, "settings.file.too_deep"),
        (
            json!({"firecraft": "settings", "formatVersion": 2}).to_string(),
            "queries.file_without_queries",
        ),
        (
            json!({"firecraft": "settings", "formatVersion": 2, "savedQueries": {}}).to_string(),
            "settings.file.invalid_section",
        ),
        (file(&vec![good; 1_001]), "settings.file.invalid_section"),
    ];
    for (contents, code) in whole {
        let refused = rig.import(&contents, &json!({})).unwrap_err();
        assert_eq!(refused.code().as_str(), code);
    }
    assert!(rig.all().is_empty());
    assert!(!rig.logged().contains(SECRET));
}

/// Beyond the most saved queries nothing of the file is kept, and many of one name get their
/// numbers without comparing each with each (FS-058, SEC-061).
#[test]
fn a_file_that_would_pass_the_bound_is_refused_whole_and_equal_names_are_numbered() {
    covers!("FS-058", "SEC-061");
    let rig = rig();
    let all = json!("all");
    let id = |at: usize| format!("33333333-3333-4333-8333-{at:012}");
    let many: Vec<Value> = (0..1_000)
        .map(|at| entry(&id(at), &"n".repeat(120), &all))
        .collect();
    rig.save("mine", "", &all, &query());
    let refused = rig.import(&file(&many), &json!({})).unwrap_err();
    assert_eq!(refused.code().as_str(), "queries.too_many");
    assert_eq!(rig.names_here(), ["mine"]);
    let done = rig.import(&file(&many[1..]), &json!({})).unwrap();
    assert_eq!(
        (&done["added"], &done["renamed"]),
        (&json!(999), &json!(998))
    );
    assert_eq!(done["queries"].as_array().unwrap().len(), 200);
}

/// The other sections of a settings file are named and not brought in, and its first version is
/// read too (LOC-045).
#[test]
fn only_the_saved_queries_of_a_settings_file_are_brought_in() {
    covers!("FS-058", "LOC-045");
    let rig = rig();
    let contents = json!({
        "firecraft": "settings", "formatVersion": 1, "settings": {"appearance.theme": "dark"},
        "later": 1, "savedQueries": [entry(FIRST, "one", &json!("all"))],
    });
    let done = rig.import(&contents.to_string(), &json!({})).unwrap();
    assert_eq!(done["skipped_sections"], json!(["settings"]));
    assert_eq!(
        (&done["unknown_sections"], &done["added"]),
        (&json!(1), &json!(1))
    );
    let theme = rig.ok("settings.get", &json!({"key": "appearance.theme"}));
    assert_ne!(theme["value"], "dark");
}

/// What a Debug form or a log says of a file is counts (SEC-091).
#[test]
fn nothing_of_a_file_is_in_a_debug_form() {
    covers!("FS-058", "SEC-091");
    use crate::commands::query_files as files;
    let params = files::ImportParams {
        contents: SECRET.to_owned(),
        ..Default::default()
    };
    let output = files::ImportOutput {
        queries: vec![files::ImportedQuery {
            name: SECRET.to_owned(),
            folder: SECRET.to_owned(),
            saved_as: Some(SECRET.to_owned()),
            unresolved: 0,
        }],
        ..Default::default()
    };
    let written = files::ExportOutput {
        contents: SECRET.to_owned(),
        queries: 1,
        left_out: 0,
    };
    for form in [
        format!("{params:?}"),
        format!("{output:?}"),
        format!("{written:?}"),
    ] {
        assert!(!form.contains(SECRET), "{form}");
    }
}
