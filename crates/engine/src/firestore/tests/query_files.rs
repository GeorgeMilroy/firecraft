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

/// What a call sends for `contents`, with the choices `queries`.
fn chosen(contents: &str, apply: bool, queries: &Value) -> Value {
    json!({"contents": contents, "apply": apply, "queries": queries})
}

impl Rig {
    /// What bringing in `contents` with the choices `queries` would do.
    fn would(&self, contents: &str, queries: &Value) -> Value {
        self.ok(IMPORT, &chosen(contents, false, queries))["queries"].clone()
    }

    fn import(&self, contents: &str, more: &Value) -> Result<Value, Error> {
        let done = self.run(IMPORT, &chosen(contents, true, more))?;
        assert_eq!(done["applied"], true);
        Ok(done["queries"].clone())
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
    // One alone, by its ID.
    let named = |name: &str| before.iter().find(|it| it["name"] == name).unwrap();
    let one = rig.ok(EXPORT, &json!({"query": named("On two")["id"]}));
    assert_eq!((&one["queries"], &one["left_out"]), (&json!(1), &json!(0)));
    let read: Value = serde_json::from_str(one["contents"].as_str().unwrap()).unwrap();
    assert_eq!(read["savedQueries"][0]["name"], "On two");
    for (params, code) in [
        (json!({"query": "no such"}), "queries.not_found"),
        (
            json!({"query": named("On two")["id"], "folder": "a"}),
            "queries.export_refused",
        ),
    ] {
        assert_eq!(rig.run(EXPORT, &params).unwrap_err().code().as_str(), code);
    }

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
    let said = rig.would(contents, &json!({}));
    assert_eq!(said["added"], 3);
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
    let said = rig.would(&contents, &json!({}));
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

/// One ID of a file can stand for a project and for an emulator: each is asked about, chosen and
/// brought in on its own (FS-058).
#[test]
fn a_choice_is_for_the_project_and_the_destination_and_not_for_the_id_alone() {
    covers!("FS-058");
    let rig = rig();
    let (real, _) = (rig.real(), rig.real());
    let (_, local) = (rig.emulator(), rig.emulator());
    let contents = file(&[
        entry(FIRST, "real", &databases(&elsewhere("project"))),
        entry(SECOND, "local", &databases(&elsewhere("emulator"))),
    ]);
    let said = rig.would(&contents, &json!({}));
    assert_eq!(said["ambiguous"].as_array().unwrap().len(), 2);
    let choice = |to: &str, emulator: bool| json!({"from": ELSEWHERE, "to": to, "project": "demo-project", "emulator": emulator});
    // Given to the other one, it is refused.
    let wrong = json!({"connections": [choice(&local, false)]});
    let refused = rig.import(&contents, &wrong).unwrap_err();
    assert_eq!(refused.code().as_str(), "queries.import_connection_refused");
    let one = json!({"connections": [choice(&local, true)]});
    assert_eq!(rig.would(&contents, &one)["unresolved"], 1);
    let both = json!({"connections": [choice(&local, true), choice(&real, false)]});
    let done = rig.import(&contents, &both).unwrap();
    assert_eq!(done["unresolved"], 0);
    for query in rig.all() {
        let to = if query["name"] == "real" {
            &real
        } else {
            &local
        };
        assert_eq!(query["scope"]["databases"][0]["connection"], to.as_str());
    }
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
    let said = rig.would(&contents, &json!({}));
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
    // Each one is listed, with the name it got.
    let listed = done["queries"].as_array().unwrap();
    assert_eq!(listed.len(), 999);
    assert_eq!(listed[0]["new_name"], Value::Null);
    let numbered = listed.iter().filter(|it| it["new_name"].is_string());
    assert_eq!(numbered.count(), 998);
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
    let done = rig.ok(IMPORT, &chosen(&contents.to_string(), true, &json!({})));
    assert_eq!(done["skipped_sections"], json!(["settings"]));
    assert_eq!(
        (&done["unknown_sections"], &done["queries"]["added"]),
        (&json!(1), &json!(1))
    );
    let theme = rig.ok("settings.get", &json!({"key": "appearance.theme"}));
    assert_ne!(theme["settings"][0]["value"], "dark");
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
        queries: files::QueriesImport {
            queries: vec![files::ImportedQuery {
                project_changed: 0,
                id: SECRET.to_owned(),
                name: SECRET.to_owned(),
                folder: SECRET.to_owned(),
                saved_as: Some(SECRET.to_owned()),
                chosen: None,
                new_name: Some(SECRET.to_owned()),
                unresolved: 0,
                other_project: false,
                databases: None,
            }],
            ..Default::default()
        },
        ..Default::default()
    };
    let whole = crate::commands::settings::ImportParams {
        contents: SECRET.to_owned(),
        sections: Vec::new(),
        apply: false,
        confirmed: vec![SECRET.to_owned()],
        connections: Vec::new(),
        queries: files::QueryChoices::default(),
    };
    let written = files::ExportOutput {
        contents: SECRET.to_owned(),
        queries: 1,
        left_out: 0,
    };
    for form in [
        format!("{params:?}"),
        format!("{output:?}"),
        format!("{whole:?}"),
        format!("{written:?}"),
    ] {
        assert!(!form.contains(SECRET), "{form}");
    }
}

/// Each query that is saved here already has a choice of its own; what each becomes, and the
/// names that get a number, are said before anything is changed (FS-058, LOC-045).
#[test]
fn each_query_that_is_saved_already_has_a_choice_of_its_own() {
    covers!("FS-058", "LOC-045");
    let rig = rig();
    let all = json!("all");
    let mut ids = Vec::new();
    for name in ["one", "two", "three"] {
        ids.push(rig.save(name, "", &all, &query()));
    }
    let contents = file(&[
        entry(&ids[0], "new one", &all),
        entry(&ids[1], "two", &all),
        entry(&ids[2], "new three", &all),
        entry(FIRST, "one", &all),
    ]);
    let of = |id: &str, choice: &str| json!({"id": id, "choice": choice});
    let two = json!({"choices": [of(&ids[0], "replace"), of(&ids[1], "copy")]});
    let said = rig.would(&contents, &two);
    assert_eq!(
        (&said["existing"], &said["unchosen"]),
        (&json!(3), &json!(1))
    );
    let listed = said["queries"].as_array().unwrap();
    let new: Vec<&Value> = listed.iter().map(|it| &it["new_name"]).collect();
    // The name of the replaced one is free, and that of the one that stays is not.
    assert_eq!(
        new,
        [&Value::Null, &json!("two (2)"), &Value::Null, &Value::Null]
    );
    assert_eq!(
        (&listed[1]["chosen"], &listed[2]["chosen"]),
        (&json!("copy"), &Value::Null)
    );

    // One without a choice, two choices for one, and a choice for one that is not asked for.
    for (choices, code) in [
        (two.clone(), "queries.import_choice_missing"),
        (
            json!({"existing": "skip", "choices": [of(&ids[0], "copy"), of(&ids[0], "skip")]}),
            "queries.import_choice_refused",
        ),
        (
            json!({"existing": "skip", "choices": [of(FIRST, "copy")]}),
            "queries.import_choice_refused",
        ),
    ] {
        let refused = rig.import(&contents, &choices).unwrap_err();
        assert_eq!(refused.code().as_str(), code);
        assert_eq!(rig.names_here(), ["one", "three", "two"]);
    }
    // What has no choice of its own takes the one for all.
    let mut rest = two;
    rest["existing"] = json!("skip");
    let done = rig.import(&contents, &rest).unwrap();
    assert_eq!(
        [
            &done["replaced"],
            &done["copied"],
            &done["skipped"],
            &done["added"]
        ],
        [1, 1, 1, 1]
    );
    assert_eq!(
        rig.names_here(),
        ["new one", "one", "three", "two", "two (2)"]
    );
}

/// A query that is saved for one database while its text names another waits for the user to say
/// which of the two it is (FS-212), and a connection that is another project's by now is said.
#[test]
fn a_query_with_two_databases_waits_and_a_connection_of_another_project_is_said() {
    covers!("FS-058", "FS-212");
    let rig = rig();
    let real = rig.real();
    let here = json!({"id": real, "projectId": "demo-project", "destination": "project"});
    let mut named = query();
    named["database"] = json!("orders");
    let mut two = entry(FIRST, "two databases", &databases(&here));
    two["query"] = json!(named.to_string());
    let contents = file(&[two]);
    let said = rig.would(&contents, &json!({}));
    assert_eq!(said["differing"], 1);
    let both = json!({"scope": "(default)", "query": "orders"});
    assert_eq!(said["queries"][0]["databases"], both);
    let refused = rig.import(&contents, &json!({})).unwrap_err();
    assert_eq!(refused.code().as_str(), "queries.database_differs");
    assert!(rig.all().is_empty());
    rig.import(&contents, &json!({"keep_database": "query"}))
        .unwrap();
    let kept = rig.all();
    assert_eq!(kept[0]["scope"]["databases"][0]["database"], "orders");

    let mut elsewhere = here;
    elsewhere["projectId"] = json!("demo-earlier");
    let on_one =
        |connection: &Value| file(&[entry(SECOND, "on one", &json!({"connection": connection}))]);
    let said = rig.would(&on_one(&elsewhere), &json!({}));
    assert_eq!(said["queries"][0]["other_project"], true);
    // One that is saved for databases does not run there, which is counted.
    let on_databases = file(&[entry(SECOND, "on a database", &databases(&elsewhere))]);
    let said = rig.would(&on_databases, &json!({}));
    let counts = |of: &Value| (of["unresolved"].clone(), of["project_changed"].clone());
    assert_eq!(counts(&said), (json!(0), json!(1)));
    assert_eq!(counts(&said["queries"][0]), (json!(0), json!(1)));
    let done = rig.import(&on_databases, &json!({})).unwrap();
    assert_eq!(done["project_changed"], 1);
    let kept = rig.all();
    let kept = kept
        .iter()
        .find(|it| it["name"] == "on a database")
        .unwrap();
    let entry = &kept["scope"]["databases"][0];
    assert_eq!(entry["unresolved"], "project_changed");
    elsewhere["projectId"] = json!("demo-project");
    let said = rig.would(&on_one(&elsewhere), &json!({}));
    assert_eq!(said["queries"][0]["other_project"], false);
}

// ----- the saved queries in a whole settings file ------------------------------------------------

/// The saved queries are in a settings file only when they are asked for, since they may hold
/// values from the data, and the export names what it left out (LOC-040).
#[test]
fn a_settings_file_holds_the_sections_that_are_chosen() {
    covers!("LOC-045");
    let rig = rig();
    rig.real();
    rig.save("mine", "a", &json!("all"), &query());
    let members = |params: &Value| {
        let written = rig.ok("settings.export", params);
        let read: Value = serde_json::from_str(written["contents"].as_str().unwrap()).unwrap();
        let mut all: Vec<String> = read.as_object().unwrap().keys().cloned().collect();
        all.retain(|name| !["firecraft", "formatVersion"].contains(&name.as_str()));
        all.sort();
        (all, written)
    };
    let (sections, written) = members(&json!({}));
    assert_eq!(sections, ["connections", "settings"]);
    assert_eq!(written["not_chosen"], json!(["savedQueries"]));
    let every = json!({"sections": ["settings", "connections", "savedQueries"]});
    let (sections, written) = members(&every);
    assert_eq!(sections, ["connections", "savedQueries", "settings"]);
    assert_eq!(
        (&written["queries"], &written["connections"]),
        (&json!(1), &json!(1))
    );
    let (sections, _) = members(&json!({"sections": ["savedQueries"]}));
    assert_eq!(sections, ["savedQueries"]);
    let form = format!(
        "{:?}",
        crate::commands::settings::ExportOutput {
            contents: SECRET.to_owned(),
            connections: 0,
            marks_left_out: 0,
            queries: 0,
            queries_left_out: 0,
            not_chosen: Vec::new(),
            settings_left_out: false,
        }
    );
    assert!(!form.contains(SECRET));
}

/// The three sections come to another device in one change of the store: the queries find the
/// connections that come with them, and nothing is kept when they cannot be saved (LOC-045).
#[test]
fn a_settings_file_brings_its_queries_with_the_connections_they_are_for() {
    covers!("LOC-045", "FS-058");
    let first = rig();
    let (real, local) = (first.real(), first.emulator());
    first.save("on one", "", &json!({"connection": real}), &query());
    let both = json!({"databases": [
        {"connection": real, "database": "(default)"},
        {"connection": local, "database": "(default)"},
    ]});
    first.save("on two", "", &both, &query());
    let every = json!(["settings", "connections", "savedQueries"]);
    let file = first.ok("settings.export", &json!({"sections": every}))["contents"].clone();

    let source = new_source();
    let second = rig_with(&source);
    let ask = |apply: bool, connections: &Value, sections: &Value| {
        json!({
            "contents": file, "sections": sections, "apply": apply, "connections": connections,
        })
    };
    let add = json!([{"id": real, "choice": "add"}, {"id": local, "choice": "add"}]);
    // Without a connection its queries are left without one, and that is said beforehand.
    let said = second.ok("settings.import", &ask(false, &json!([]), &every));
    assert_eq!(said["queries"]["unresolved"], 3);
    let said = second.ok("settings.import", &ask(false, &add, &every));
    assert_eq!(
        (&said["queries"]["unresolved"], &said["queries"]["added"]),
        (&json!(0), &json!(2))
    );
    // A section that is not chosen is named.
    let some = json!(["connections"]);
    let said = second.ok("settings.import", &ask(false, &add, &some));
    assert_eq!(
        said["skipped_sections"],
        json!(["settings", "savedQueries"])
    );
    assert_eq!(said["queries"], Value::Null);
    assert!(second.all().is_empty());

    source.kv.faults().fail_next(
        firecraft_ports::fakes::FakeKvStore::WRITE,
        Error::new(Category::Internal, error_code!("fake.kv.full")),
    );
    assert!(
        second
            .run("settings.import", &ask(true, &add, &every))
            .is_err()
    );
    let connections = || second.ok("connections.list", &json!({}))["connections"].clone();
    assert_eq!((second.all().len(), connections()), (0, json!([])));

    second.ok("settings.import", &ask(true, &add, &every));
    assert_eq!(connections().as_array().unwrap().len(), 2);
    assert_eq!(second.names_here(), ["on one", "on two"]);
    let all = second.all();
    assert!(
        all.iter()
            .all(|query| !query.to_string().contains("connection_unknown"))
    );
    // On a device that has them already, they wait for a choice as the connections do.
    let again = ask(true, &json!([]), &json!(["savedQueries"]));
    let refused = second.run("settings.import", &again).unwrap_err();
    assert_eq!(refused.code().as_str(), "queries.import_choice_missing");
    let mut skip = again;
    skip["queries"] = json!({"existing": "skip"});
    let done = second.ok("settings.import", &skip);
    assert_eq!(done["queries"]["skipped"], 2);
}

/// A connection that comes with the same file is one that a query can be for: with it there are
/// two of the project, and the user is asked which is meant (FS-058).
#[test]
fn a_query_that_could_be_for_two_connections_counts_those_of_the_same_file() {
    covers!("FS-058");
    let rig = rig();
    rig.real();
    let mut whole: Value = serde_json::from_str(
        rig.ok("settings.export", &json!({}))["contents"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    whole["connections"][0]["id"] = json!(FIRST);
    whole["savedQueries"] = json!([entry(SECOND, "which", &databases(&elsewhere("project")))]);
    let ask = |connections: Value| {
        let params = json!({
            "contents": whole.to_string(), "sections": ["connections", "savedQueries"],
            "connections": connections,
        });
        rig.ok("settings.import", &params)["queries"].clone()
    };
    let alone = ask(json!([{"id": FIRST, "choice": "skip"}]));
    assert_eq!(
        (&alone["unresolved"], &alone["ambiguous"]),
        (&json!(0), &json!([]))
    );
    let two = ask(json!([{"id": FIRST, "choice": "add"}]));
    assert_eq!(two["unresolved"], 1);
    let candidates = two["ambiguous"][0]["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 2);
}

/// Below the root of an origin the queries of a settings file are the session's: the store gets
/// the rest, and none of them (SEC-079).
#[test]
fn below_the_root_the_queries_of_a_settings_file_are_not_stored() {
    covers!("FS-056");
    let source = new_source();
    let rig = rig_with(&source);
    rig.engine
        .set_place(firecraft_store::retention::Place::BelowRoot);
    let mut whole: Value =
        serde_json::from_str(&file(&[entry(FIRST, "mine", &json!("all"))])).unwrap();
    whole["settings"] = json!({"appearance.theme": "dark"});
    let done = rig.ok(
        "settings.import",
        &json!({
            "contents": whole.to_string(), "sections": ["settings", "savedQueries"],
            "apply": true,
        }),
    );
    assert_eq!(done["queries"]["session_only"], true);
    assert_eq!(rig.names_here(), ["mine"]);
    drop(rig);
    let next = rig_with(&source);
    assert!(next.all().is_empty());
    let theme = next.ok("settings.get", &json!({"key": "appearance.theme"}));
    assert_eq!(theme["settings"][0]["value"], "dark");
}
