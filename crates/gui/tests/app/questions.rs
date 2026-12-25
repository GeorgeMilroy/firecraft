//! A question about a connection, a database, a key or an account that is open while the connection
//! turns into another project's under the same ID: the answer does nothing to what took its place
//! (LOC-041, SEC-110, SEC-131). Databases of two projects have the same names.

use firecraft_engine::commands::connections::{
    AddResource, AddResourceParams, SetReadOnlyMark, SetReadOnlyMarkParams,
};
use firecraft_engine::connections::view::ResourceKindName;
use firecraft_gui::app::AppView;
use firecraft_ports::fakes::FakeFileSource;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use serde_json::Value;

use crate::elsewhere::{turned, turned_to};
use crate::firestore::{browse, stocked};
use crate::querying::last;
use crate::rig::key::key_file;
use crate::rig::{ADDRESS, OTHER_PROJECT, Rig, window};
use crate::say::{assert_says, fill, has};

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
