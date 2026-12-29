//! A question about a connection, a database, a key or an account that is open while the connection
//! turns into another project's under the same ID: the answer does nothing to what took its place
//! (LOC-041, SEC-110, SEC-131). Databases of two projects have the same names.

use firecraft_engine::commands::connections::{
    AddResource, AddResourceParams, Duplicate, DuplicateParams, SetCredential, SetReadOnlyMark,
    SetReadOnlyMarkParams,
};
use firecraft_engine::connections::view::{ResourceKindName, Tag};
use firecraft_gui::app::AppView;
use firecraft_ports::fakes::FakeFileSource;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use serde_json::{Value, json};

use crate::elsewhere::{changed, imported, turned, turned_to};
use crate::firestore::{browse, stocked};
use crate::pictures::pictures;
use crate::querying::last;
use crate::rig::key::key_file;
use crate::rig::{ACCOUNT, ADDRESS, OTHER_PROJECT, Rig, window};
use crate::say::{assert_says, fill, has, says};

const SHOP: &str = "Shop, live";
const OTHER_ACCOUNT: &str = "another@demo-project.iam.gserviceaccount.com";

/// Opens a question, up to the press that answers it.
type Asks = fn(&Rig, &mut Stage<AppView>);

fn offer(rig: &Rig, stage: &mut Stage<AppView>, offer: &str) {
    rig.click(stage, "Button", &format!("Actions for {SHOP}"));
    rig.click(stage, "MenuItem", offer);
}

/// What can be done to the database `id`, from the list of databases.
fn on_database(rig: &Rig, stage: &mut Stage<AppView>, id: &str, offer: &str) {
    browse(rig, stage, SHOP);
    rig.press(stage, "secondary-shift-p");
    fill(rig, stage, "Database ID", id);
    rig.click(stage, "Button", &format!("More for {id}"));
    rig.click(stage, "MenuItem", offer);
}

/// The questions, each with the button that answers it.
const QUESTIONS: [(&str, &str, Asks); 8] = [
    ("take a mark away", "Remove the mark", |rig, stage| {
        on_database(rig, stage, "archive", "Remove the read-only mark…");
    }),
    ("take a database off", "Take off the list", |rig, stage| {
        on_database(rig, stage, "archive", "Take off the list");
    }),
    ("remove", "Remove connection", |rig, stage| {
        offer(rig, stage, "Remove");
    }),
    (
        "remove its key",
        "Remove key and its connections",
        |rig, stage| offer(rig, stage, "Remove key and its connections"),
    ),
    ("settings that weaken", "Save settings", |rig, stage| {
        offer(rig, stage, "Settings");
        rig.click(stage, "RadioButton", "Development");
        rig.click(stage, "Button", "Save");
        assert_says(stage, "Production to Development");
    }),
    ("settings", "Save", |rig, stage| {
        offer(rig, stage, "Settings");
        fill(rig, stage, "Name", "Renamed");
    }),
    (
        "another credential",
        "Replace the credential",
        |rig, stage| {
            offer(rig, stage, "Replace credential");
            let chosen = FakeFileSource::new("next.json", key_file(OTHER_ACCOUNT, 2).into_bytes());
            rig.picker.choose_files(vec![chosen]);
            rig.click(stage, "Button", "Choose a key file");
        },
    ),
    ("another project", "Add and test", |rig, stage| {
        offer(rig, stage, "Add another project");
        stage.enter(OTHER_PROJECT);
        rig.settle(stage);
        rig.click(stage, "RadioButton", "Development");
    }),
];

/// The shop, with a database that was added by hand and is marked read-only.
fn marked() -> Rig {
    let rig = stocked();
    let shop = rig.connections().into_iter().find(|it| it.name == SHOP);
    let connection = shop.unwrap().id;
    let kind = ResourceKindName::FirestoreDatabase;
    rig.call::<AddResource>(AddResourceParams {
        connection: connection.clone(),
        kind,
        name: "archive".to_owned(),
    })
    .unwrap();
    let mark = SetReadOnlyMarkParams {
        connection,
        kind,
        name: "archive".to_owned(),
        read_only: true,
    };
    rig.call_elsewhere::<SetReadOnlyMark>(mark, "").unwrap();
    rig
}

/// Everything saved of the connections.
fn saved(rig: &Rig) -> Value {
    serde_json::to_value(rig.connections()).unwrap()
}

#[test]
fn an_answer_does_nothing_to_the_project_that_took_the_place_of_the_one_asked_about() {
    covers!(UI: "LOC-041", "SEC-110", "SEC-131", "CON-054", "CON-101", "CON-109");
    for (what, answer, asks) in QUESTIONS {
        for before_it_is_seen in [false, true] {
            let rig = marked();
            let mut stage = rig.mount(window(1_280.0, 1_600.0));
            asks(&rig, &mut stage);
            let button = last(&mut stage, "Button", answer);
            assert!(!button.disabled, "{what} cannot be answered");
            rig.read(&mut stage);
            turned(&rig, SHOP);
            let before = saved(&rig);
            assert!(before.to_string().contains(OTHER_PROJECT));
            if before_it_is_seen {
                // The press comes before the window has taken in anything.
                stage.click(&button);
                rig.settle(&mut stage);
            } else {
                rig.settle(&mut stage);
                assert_eq!(
                    has(&mut stage, "Button", answer),
                    ["settings", "another project"].contains(&what),
                    "{what}"
                );
                if has(&mut stage, "Button", answer) {
                    rig.click(&mut stage, "Button", answer);
                }
            }
            assert_eq!(saved(&rig), before, "{what}, seen: {}", !before_it_is_seen);
            assert_says(&mut stage, "leads elsewhere now");
        }
    }
}

/// The same questions do what they say while nothing changed.
#[test]
fn the_same_answers_count_while_the_connection_leads_where_it_led() {
    covers!(UI: "SEC-110", "CON-054", "CON-101", "CON-109");
    for (what, answer, asks) in QUESTIONS {
        let rig = marked();
        let mut stage = rig.mount(window(1_280.0, 1_600.0));
        asks(&rig, &mut stage);
        let before = saved(&rig);
        rig.read(&mut stage);
        let button = last(&mut stage, "Button", answer);
        stage.click(&button);
        rig.settle(&mut stage);
        assert_ne!(saved(&rig), before, "{what}");
    }
}

#[test]
fn signing_out_removes_only_the_connections_that_were_named_where_they_led() {
    covers!(UI: "CON-106", "LOC-041");
    let rig = Rig::open();
    let account = rig.sign_in();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    rig.click(&mut stage, "Button", "Show projects");
    let project = stage.tree().starting("Button", "Demo project");
    stage.click(&project);
    rig.settle(&mut stage);
    rig.click(&mut stage, "RadioButton", "Development");
    rig.confirm(&mut stage);
    let name = rig.connections().remove(0).name;
    rig.click(&mut stage, "Button", "Home");
    rig.click(&mut stage, "Button", "Sign out");
    assert_says(&mut stage, &format!("Sign out {ADDRESS}?"));
    let button = last(&mut stage, "Button", "Sign out");
    rig.read(&mut stage);
    turned(&rig, &name);
    let before = saved(&rig);
    stage.click(&button);
    rig.settle(&mut stage);
    assert_eq!(saved(&rig), before);
    assert_eq!(rig.accounts().len(), 1, "{:?}", account.id);
    assert_says(&mut stage, "is not what you were shown any more");
    // Asked again, it says what it does now, and does it.
    rig.click(&mut stage, "Button", "Sign out");
    rig.confirm(&mut stage);
    assert!(rig.accounts().is_empty());
    assert_eq!(saved(&rig), before, "it uses no account any more");
}

/// Whether the open dialog says `text`, in its title too.
pub fn in_dialog(stage: &mut Stage<AppView>, text: &str) -> bool {
    let tree = stage.tree();
    let mut nodes = tree.nodes.iter();
    let dialog = nodes.rfind(|node| node.role == "Dialog" || node.role == "AlertDialog");
    let Some(dialog) = dialog else {
        return false;
    };
    let mut inside = tree.nodes.iter().filter(|it| tree.is_inside(it, dialog));
    dialog.name.contains(text) || inside.any(|it| it.name.contains(text))
}

/// The first four questions show the connection by its name and its tag. When one of them changes
/// they are asked anew, and the press that was on its way answers nothing.
#[test]
fn a_question_is_asked_anew_when_its_connection_is_renamed_or_becomes_production() {
    covers!(UI: "SEC-051", "SEC-110", "CON-054", "CON-109");
    for (what, answer, asks) in QUESTIONS.into_iter().take(4) {
        for (change, new) in [
            (json!({"environment": "production"}), "Production"),
            (json!({"name": "Shop, renamed"}), "Shop, renamed"),
        ] {
            for before_it_is_seen in [false, true] {
                let is_mark = !what.starts_with("remove");
                if before_it_is_seen && is_mark && change.get("name").is_some() {
                    // The same database of the same project is meant, under whatever name.
                    continue;
                }
                let rig = marked();
                changed(&rig, SHOP, &json!({"environment": "development"}));
                let mut stage = rig.mount(window(1_280.0, 1_600.0));
                asks(&rig, &mut stage);
                assert!(!in_dialog(&mut stage, new), "{what}");
                rig.read(&mut stage);
                let button = last(&mut stage, "Button", answer);
                changed(&rig, SHOP, &change);
                let before = saved(&rig);
                if !before_it_is_seen {
                    rig.settle(&mut stage);
                    assert!(in_dialog(&mut stage, new), "{what}: {new}");
                    // Neither a key nor a press answers it in the first moment.
                    walk_to(&mut stage, answer);
                    rig.press_at_once(&mut stage, "enter");
                    assert_eq!(saved(&rig), before, "{what}: {new}, by key");
                    assert!(in_dialog(&mut stage, new), "{what}: {new}, by key");
                }
                stage.click(&button);
                rig.settle(&mut stage);
                let when = format!("{what}: {new}, seen: {}", !before_it_is_seen);
                assert_eq!(saved(&rig), before, "{when}");
                if before_it_is_seen && !is_mark {
                    assert_says(&mut stage, "is not what you were shown any more");
                } else {
                    assert!(in_dialog(&mut stage, new), "{when}");
                    // Once there was time to read it, the same answer counts.
                    rig.click(&mut stage, "Button", answer);
                    assert_ne!(saved(&rig), before, "{when}");
                }
            }
        }
    }
}

/// The question whether to take a mark away says that the connection refuses changes itself. When it
/// does not any more, or does since, the question is asked anew and the earlier answer does nothing.
#[test]
fn a_mark_stays_when_its_connection_became_writable_while_it_was_asked_about() {
    covers!(UI: "SEC-110", "SEC-131");
    let says = "The connection stays read-only";
    for (what, answer, asks) in QUESTIONS.into_iter().take(2) {
        for read_only in [true, false] {
            for before_it_is_seen in [false, true] {
                let rig = marked();
                changed(&rig, SHOP, &json!({"read_only": read_only}));
                let mut stage = rig.mount(window(1_280.0, 1_600.0));
                asks(&rig, &mut stage);
                assert_eq!(in_dialog(&mut stage, says), read_only, "{what}");
                rig.read(&mut stage);
                let button = last(&mut stage, "Button", answer);
                changed(&rig, SHOP, &json!({"read_only": !read_only}));
                let before = saved(&rig);
                let when = format!("{what}, {read_only}, seen: {}", !before_it_is_seen);
                if !before_it_is_seen {
                    rig.settle(&mut stage);
                    // Neither a key nor a press answers it in the first moment.
                    walk_to(&mut stage, answer);
                    rig.press_at_once(&mut stage, "enter");
                    assert_eq!(saved(&rig), before, "{when}, by key");
                }
                stage.click(&button);
                rig.settle(&mut stage);
                assert_eq!(saved(&rig), before, "{when}");
                assert_eq!(in_dialog(&mut stage, says), !read_only, "{when}");
                rig.click(&mut stage, "Button", answer);
                assert_ne!(saved(&rig), before, "{when}");
            }
        }
    }
}

/// Moves the focus to the button `name` of the open dialog.
fn walk_to(stage: &mut Stage<AppView>, name: &str) {
    for _ in 0..12 {
        if stage.tree().focused().is_some_and(|it| it.name == name) {
            return;
        }
        stage.press("tab");
    }
    panic!("the keyboard does not reach {name}");
}

/// Adds a connection `copy` with the credential of `name`, as another window does.
pub fn copied(rig: &Rig, name: &str, copy: &str, tag: Tag) {
    let of = rig.connections().into_iter().find(|it| it.name == name);
    rig.call_elsewhere::<Duplicate>(
        DuplicateParams {
            connection: of.unwrap().id,
            name: Some(copy.to_owned()),
            read_only: None,
            environment: Some(tag),
        },
        "",
    )
    .unwrap();
}

/// What changed before the question about it was opened, and was not seen yet, is in the question
/// from its first look on.
#[test]
fn a_question_opened_on_what_changed_unseen_shows_it_as_it_is() {
    covers!(UI: "SEC-051", "CON-054", "CON-109");
    for what in ["Remove", "Remove key and its connections"] {
        let rig = marked();
        changed(&rig, SHOP, &json!({"environment": "development"}));
        let mut stage = rig.mount(window(1_280.0, 1_600.0));
        rig.click(&mut stage, "Button", &format!("Actions for {SHOP}"));
        changed(&rig, SHOP, &json!({"environment": "production"}));
        rig.click(&mut stage, "MenuItem", what);
        assert!(in_dialog(&mut stage, "Production"), "{what}");
        assert!(!in_dialog(&mut stage, "Development"), "{what}");
    }
}

/// The question about a key names every connection that goes with it. When another one than that it
/// was opened from became Production, the answer to it removes nothing.
#[test]
fn a_key_is_not_removed_when_another_of_its_connections_became_production() {
    covers!(UI: "SEC-051", "CON-109");
    let answer = "Remove key and its connections";
    for before_it_is_seen in [false, true] {
        let rig = marked();
        changed(&rig, SHOP, &json!({"environment": "development"}));
        copied(&rig, SHOP, "Second", Tag::Development);
        let mut stage = rig.mount(window(1_280.0, 1_600.0));
        offer(&rig, &mut stage, answer);
        assert!(in_dialog(&mut stage, "Second"));
        assert!(!in_dialog(&mut stage, "Production"));
        rig.read(&mut stage);
        let button = last(&mut stage, "Button", answer);
        changed(&rig, "Second", &json!({"environment": "production"}));
        let before = saved(&rig);
        if !before_it_is_seen {
            rig.settle(&mut stage);
            assert!(in_dialog(&mut stage, "Production"));
        }
        stage.click(&button);
        rig.settle(&mut stage);
        assert_eq!(saved(&rig), before, "seen: {}", !before_it_is_seen);
        if before_it_is_seen {
            assert_says(&mut stage, "is not what you were shown any more");
        } else {
            rig.click(&mut stage, "Button", answer);
            assert_ne!(saved(&rig), before);
        }
    }
}

/// The same when another of its connections was renamed: the answer removes only what it was shown
/// under the name it was shown.
#[test]
fn a_key_is_not_removed_with_a_connection_that_was_renamed_unseen() {
    covers!(UI: "CON-109", "SEC-131");
    let answer = "Remove key and its connections";
    let rig = marked();
    copied(&rig, SHOP, "Second", Tag::Development);
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    offer(&rig, &mut stage, answer);
    assert!(in_dialog(&mut stage, "Second"));
    rig.read(&mut stage);
    let button = last(&mut stage, "Button", answer);
    changed(&rig, "Second", &json!({"name": "The one to keep"}));
    let before = saved(&rig);
    stage.click(&button);
    rig.settle(&mut stage);
    assert_eq!(saved(&rig), before);
    assert_says(&mut stage, "is not what you were shown any more");
    offer(&rig, &mut stage, answer);
    assert!(in_dialog(&mut stage, "The one to keep"));
    rig.click(&mut stage, "Button", answer);
    assert_ne!(saved(&rig), before);
}

/// One of the connections cannot be read here. The answer says all the same which they are, so that
/// one that came to use the key meanwhile is not removed unasked.
#[test]
fn a_key_with_a_connection_that_cannot_be_read_goes_only_with_those_named() {
    covers!(UI: "CON-109");
    let answer = "Remove key and its connections";
    for another in [false, true] {
        let rig = marked();
        copied(&rig, SHOP, "Second", Tag::Staging);
        let mut stage = rig.mount(window(1_280.0, 1_600.0));
        stage.change(|view, _, cx| view.lose_connection("Second", cx));
        rig.looks(&mut stage);
        rig.settle(&mut stage);
        offer(&rig, &mut stage, answer);
        assert!(in_dialog(&mut stage, "2 connections"));
        assert!(in_dialog(&mut stage, "Staging"), "its tag is told");
        rig.read(&mut stage);
        let button = last(&mut stage, "Button", answer);
        if another {
            copied(&rig, SHOP, "Third", Tag::Production);
        }
        let before = saved(&rig);
        stage.click(&button);
        rig.settle(&mut stage);
        assert_eq!(saved(&rig) == before, another);
        if another {
            assert_says(&mut stage, "is not what you were shown any more");
        }
    }
}

/// A question about a removal stays as it is, with the focus where it was, when a connection changes
/// that it neither shows nor counts.
#[test]
fn a_question_is_left_alone_when_another_connection_changes() {
    covers!(UI: "SEC-051", "CON-054", "CON-109", "CON-106");
    for (what, answer) in [
        ("Remove", "Remove connection"),
        (
            "Remove key and its connections",
            "Remove key and its connections",
        ),
        ("Sign out", "Sign out"),
    ] {
        let rig = marked();
        let mut stage = rig.mount(window(1_280.0, 1_600.0));
        if what == "Sign out" {
            rig.click(&mut stage, "Button", what);
        } else {
            offer(&rig, &mut stage, what);
        }
        rig.read(&mut stage);
        walk_to(&mut stage, answer);
        let other = json!({"name": "Renamed", "environment": "development"});
        changed(&rig, "Shop, staging", &other);
        rig.settle(&mut stage);
        let tree = stage.tree();
        assert_eq!(tree.focused().unwrap().name, answer, "{what}");
        let before = (rig.connections().len(), rig.accounts().len());
        rig.press(&mut stage, "enter");
        let after = (rig.connections().len(), rig.accounts().len());
        assert_ne!(after, before, "{what} is answered at once");
    }
}

/// The question about a key goes by the key that its connection uses now, which is what decides
/// afterwards whether another change concerns it.
#[test]
fn a_question_about_a_key_that_took_the_place_of_another_is_then_left_alone_too() {
    covers!(UI: "SEC-051", "CON-109");
    let answer = "Remove key and its connections";
    let rig = marked();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    offer(&rig, &mut stage, answer);
    let of = rig.connections().into_iter().find(|it| it.name == SHOP);
    let key = json!({"connection": of.unwrap().id, "key": key_file(OTHER_ACCOUNT, 2)});
    let key = serde_json::from_value(key).unwrap();
    rig.call_confirming::<SetCredential>(key, SHOP).unwrap();
    copied(&rig, SHOP, "Second", Tag::Development);
    rig.settle(&mut stage);
    assert!(in_dialog(&mut stage, "Second"), "it is asked anew");
    rig.read(&mut stage);
    walk_to(&mut stage, answer);
    let other = json!({"name": "Renamed", "environment": "development"});
    changed(&rig, "Shop, staging", &other);
    rig.settle(&mut stage);
    assert_eq!(stage.tree().focused().unwrap().name, answer);
}

/// An account with one connection, whose name is given.
fn with_account(rig: &Rig) -> (Stage<AppView>, String) {
    rig.sign_in();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    rig.click(&mut stage, "Button", "Show projects");
    let project = stage.tree().starting("Button", "Demo project");
    stage.click(&project);
    rig.settle(&mut stage);
    rig.click(&mut stage, "RadioButton", "Development");
    rig.confirm(&mut stage);
    let name = rig.connections().remove(0).name;
    rig.click(&mut stage, "Button", "Home");
    (stage, name)
}

/// The engine may still hold a connection that the list cannot show: it goes with the account too.
#[test]
fn signing_out_names_a_connection_that_cannot_be_read_and_stays_possible() {
    covers!(UI: "CON-106");
    for asked_before in [false, true] {
        let rig = Rig::open();
        let (mut stage, name) = with_account(&rig);
        let lose = |stage: &mut Stage<AppView>| {
            stage.change(|view, _, cx| view.lose_connection(&name, cx));
            rig.looks(stage);
            rig.settle(stage);
        };
        if !asked_before {
            lose(&mut stage);
        }
        rig.click(&mut stage, "Button", "Sign out");
        if asked_before {
            assert_says(&mut stage, "1 connection is removed with it:");
            assert!(in_dialog(&mut stage, &name));
            assert!(!in_dialog(&mut stage, "cannot be read"));
            lose(&mut stage);
        }
        assert_says(&mut stage, "1 connection is removed with it:");
        assert!(in_dialog(
            &mut stage,
            &format!("{name} (cannot be read now)")
        ));
        assert!(in_dialog(&mut stage, "Development"), "its tag is told");
        assert_says(
            &mut stage,
            "Some of the saved connections cannot be read now.",
        );
        rig.confirm(&mut stage);
        assert!(rig.accounts().is_empty(), "{asked_before}");
        assert!(rig.connections().is_empty(), "{asked_before}");
    }
}

/// The question about signing out shows the tag of each connection that goes, and its answer removes
/// none that has another one by then.
#[test]
fn signing_out_shows_the_tags_and_removes_nothing_that_became_production() {
    covers!(UI: "SEC-051", "CON-106");
    for before_it_is_seen in [false, true] {
        let rig = Rig::open();
        let (mut stage, name) = with_account(&rig);
        rig.click(&mut stage, "Button", "Sign out");
        assert!(in_dialog(&mut stage, "Development"));
        rig.read(&mut stage);
        let button = last(&mut stage, "Button", "Sign out");
        changed(&rig, &name, &json!({"environment": "production"}));
        if !before_it_is_seen {
            rig.settle(&mut stage);
            assert!(in_dialog(&mut stage, "Production"));
            assert!(!in_dialog(&mut stage, "Development"));
        }
        stage.click(&button);
        rig.settle(&mut stage);
        let kept = (rig.accounts().len(), rig.connections().len());
        assert_eq!(kept, (1, 1), "seen: {}", !before_it_is_seen);
        if before_it_is_seen {
            assert_says(&mut stage, "is not what you were shown any more");
            rig.click(&mut stage, "Button", "Sign out");
        }
        rig.confirm(&mut stage);
        assert!(rig.accounts().is_empty());
        assert!(rig.connections().is_empty());
    }
}

/// A connection that needs its key or a sign-in has no credential to remove: only removing the
/// connection itself is offered.
#[test]
fn a_credential_is_not_removed_where_there_is_none() {
    covers!(UI: "CON-109", "LOC-041");
    for (google, action) in [
        (false, "Remove key and its connections"),
        (true, "Sign out"),
    ] {
        let rig = if google { Rig::open() } else { stocked() };
        let (mut stage, name) = if google {
            with_account(&rig)
        } else {
            (rig.mount(window(1_280.0, 1_600.0)), SHOP.to_owned())
        };
        let mut offered = || {
            rig.settle(&mut stage);
            rig.click(&mut stage, "Button", &format!("Actions for {name}"));
            assert!(has(&mut stage, "MenuItem", "Remove"));
            let offered = has(&mut stage, "MenuItem", action);
            rig.press(&mut stage, "escape");
            offered
        };
        assert!(offered(), "{action}");
        turned(&rig, &name);
        assert!(!offered(), "{action}");
    }
}

/// What was changed while Google was asked is told by its name with the reason, and only what lost its
/// credential is told to need a sign-in.
#[test]
fn a_sign_out_names_the_connections_it_left_and_why() {
    covers!(UI: "CON-106", "SEC-051");
    let rig = Rig::open();
    let (mut stage, name) = with_account(&rig);
    changed(&rig, &name, &json!({"name": "First"}));
    copied(&rig, "First", "Second", Tag::Staging);
    copied(&rig, "First", "Third", Tag::Staging);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Sign out");
    rig.network.gate.hold();
    rig.confirm(&mut stage);
    changed(&rig, "First", &json!({"environment": "production"}));
    let third = rig.connections().into_iter().find(|it| it.name == "Third");
    let params = json!({ "connection": third.unwrap().id, "key": key_file(OTHER_ACCOUNT, 2) });
    let params = serde_json::from_value(params).unwrap();
    rig.call_elsewhere::<SetCredential>(params, "Third")
        .unwrap();
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert!(rig.accounts().is_empty());
    let mut left: Vec<String> = rig.connections().into_iter().map(|it| it.name).collect();
    left.sort();
    assert_eq!(left, ["First", "Third"]);
    assert_says(
        &mut stage,
        "First was not removed, because it has another environment tag than the question said. It \
         needs a sign-in.",
    );
    assert_says(
        &mut stage,
        "Third was not removed, because it no longer uses the account.",
    );
    assert!(!says(&mut stage, "the account. It needs a sign-in"));
}

/// A connection that this window never listed is told as such, by its name and with its tag, and the
/// answer still says what the others were.
#[test]
fn signing_out_with_a_connection_never_listed_holds_what_was_said_of_each() {
    covers!(UI: "SEC-051", "CON-106");
    let production = json!({"environment": "production"});
    let renamed = json!({"name": "Another"});
    for changes in [
        None,
        Some(("Unseen", &production)),
        Some(("First", &production)),
        Some(("Unseen", &renamed)),
    ] {
        let rig = Rig::open();
        let (mut stage, name) = with_account(&rig);
        changed(&rig, &name, &json!({"name": "First"}));
        rig.settle(&mut stage);
        copied(&rig, "First", "Unseen", Tag::Staging);
        let _ = rig.engine.take_changes();
        rig.click(&mut stage, "Button", "Sign out");
        assert!(in_dialog(&mut stage, "2 connections are removed"));
        assert!(in_dialog(&mut stage, "Unseen (cannot be read now)"));
        assert!(in_dialog(&mut stage, "Staging"));
        if changes.is_none() {
            pictures(&rig, &mut stage, "sign-out-connections", true);
        }
        rig.read(&mut stage);
        let button = last(&mut stage, "Button", "Sign out");
        if let Some((name, change)) = changes {
            changed(&rig, name, change);
        }
        stage.click(&button);
        rig.settle(&mut stage);
        let left = if changes.is_some() { (1, 2) } else { (0, 0) };
        assert_eq!((rig.accounts().len(), rig.connections().len()), left);
    }
}

/// A file that names the very account of the key that is given is only told as what the file says.
#[test]
fn a_key_for_an_imported_connection_is_asked_about_with_what_the_file_claims() {
    covers!(UI: "CON-101", "LOC-041");
    let rig = stocked();
    for principal in [OTHER_ACCOUNT, ACCOUNT] {
        imported(&rig, SHOP, &json!({ "principal": principal }));
    }
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    offer(&rig, &mut stage, "Replace credential");
    let chosen = FakeFileSource::new("next.json", key_file(ACCOUNT, 2).into_bytes());
    rig.picker.choose_files(vec![chosen]);
    rig.click(&mut stage, "Button", "Choose a key file");
    let claim = format!("It names {ACCOUNT}, which for an imported connection is only what");
    assert!(in_dialog(&mut stage, &claim));
    assert!(in_dialog(&mut stage, "Not known"));
    assert!(
        rig.connections()
            .iter()
            .all(|it| it.name != SHOP || it.credential.is_none())
    );
    rig.confirm(&mut stage);
    assert_says(&mut stage, "uses the new credential.");
}

/// What is said after the removal of a key names the connection that this window never listed.
#[test]
fn removing_a_key_names_a_connection_never_listed_that_went_with_it() {
    covers!(UI: "CON-109");
    let rig = marked();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    copied(&rig, SHOP, "Unseen", Tag::Staging);
    let _ = rig.engine.take_changes();
    offer(&rig, &mut stage, "Remove key and its connections");
    assert!(in_dialog(&mut stage, "Unseen (cannot be read now)"));
    rig.confirm(&mut stage);
    assert_says(&mut stage, &format!("with 2 connections: {SHOP}, Unseen."));
}

/// Nothing but the place tells the two projects apart: the connection has no credential in either.
#[test]
fn a_first_key_is_not_given_to_another_project_than_it_was_chosen_for() {
    covers!(UI: "CON-101", "LOC-041");
    for elsewhere in [true, false] {
        let rig = stocked();
        turned(&rig, SHOP);
        let mut stage = rig.mount(window(1_280.0, 1_600.0));
        offer(&rig, &mut stage, "Replace credential");
        let chosen = FakeFileSource::new("next.json", key_file(OTHER_ACCOUNT, 2).into_bytes());
        rig.picker.choose_files(vec![chosen]);
        rig.click(&mut stage, "Button", "Choose a key file");
        let button = last(&mut stage, "Button", "Replace the credential");
        assert!(!button.disabled);
        rig.read(&mut stage);
        if elsewhere {
            turned_to(&rig, SHOP, "demo-third");
        }
        let before = saved(&rig);
        // The press comes before the window has taken in anything.
        stage.click(&button);
        rig.settle(&mut stage);
        assert_eq!(saved(&rig) == before, elsewhere);
        if elsewhere {
            assert_says(&mut stage, "leads elsewhere now");
        }
    }
}

/// What removes a connection, a key or an account has the focus on Cancel first: Enter there leaves
/// everything as it was and sends nothing.
#[test]
fn what_removes_has_the_focus_on_cancel_first() {
    covers!(UI: "UX-162", "CON-109", "CON-106");
    for what in ["Remove", "Remove key and its connections", "Sign out"] {
        let rig = marked();
        let mut stage = rig.mount(window(1_280.0, 1_600.0));
        if what == "Sign out" {
            rig.click(&mut stage, "Button", what);
            assert!(in_dialog(
                &mut stage,
                "FireCraft asks Google to end its access"
            ));
            assert!(in_dialog(
                &mut stage,
                "ends every sign-in of this account with any client of the same Google Cloud \
                 project"
            ));
        } else {
            offer(&rig, &mut stage, what);
        }
        assert!(in_dialog(&mut stage, "This cannot be undone."), "{what}");
        let before = (saved(&rig), rig.accounts().len());
        rig.network.forget_sent();
        assert_eq!(stage.tree().focused().unwrap().name, "Cancel", "{what}");
        rig.press(&mut stage, "enter");
        assert!(stage.tree().all("Dialog").next().is_none(), "{what}");
        assert_eq!((saved(&rig), rig.accounts().len()), before, "{what}");
        assert_eq!(rig.network.sent(), Vec::<String>::new(), "{what}");
    }
}
