//! The sign-in with a Google account: what is said of a client that cannot be used, what is asked
//! for, how the sign-in ends, and the account on Home with its projects until it signs out.

use std::time::Duration;

use firecraft_engine::SecretText;
use firecraft_engine::commands::connections::{AddProject, AddProjectParams};
use firecraft_engine::commands::google::{
    ListClients, ListClientsParams, SetClient, SetClientParams,
};
use firecraft_engine::connections::view::Tag;
use firecraft_gui::app::AppView;
use firecraft_ports::fakes::FakeFileSource;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;

use crate::adding::{choose, open, paste, pick, press, tall, to_decision, to_services};
use crate::questions::in_dialog;
use crate::rig::browser::Browsing;
use crate::rig::key::key_file;
use crate::rig::network::{Answer, FIRESTORE_SCOPE, PROJECTS_SCOPE};
use crate::rig::{ACCOUNT, ADDRESS, CLIENT_ID, CLIENT_SECRET, PROJECT, Rig, client_file, window};
use crate::say::{assert_says, enabled, everything, fill, has, says};

const METHOD: &str = "Sign in with a Google account";
const OTHER: &str = "next-longer@example.com";
/// The scope of Authentication and of Cloud Storage.
const FIREBASE_SCOPE: &str = "https://www.googleapis.com/auth/firebase";
/// Where the access of an app is ended by hand.
const PAGE: &str = "https://myaccount.google.com/permissions";
const LISTED: &str = "Demo project, project demo-project, not added";
const NOT_YET: &str = "Other demo, project demo-other, not added";

fn asks(stage: &mut Stage<AppView>) -> bool {
    let tree = stage.tree();
    tree.nodes.iter().any(|node| node.role.ends_with("Dialog"))
}

fn row() -> String {
    format!("{ADDRESS}, Google account, client My client")
}

fn clients(rig: &Rig) -> usize {
    let all = rig.call::<ListClients>(ListClientsParams {}).unwrap();
    all.clients.len()
}

/// How many requests to `path` were sent.
fn sent_to(rig: &Rig, path: &str) -> usize {
    let sent = rig.network.ever_sent();
    sent.iter().filter(|sent| sent.ends_with(path)).count()
}

/// The account signed in, with a connection of its to [`PROJECT`], and no window yet.
fn connected(rig: &Rig) {
    let account = rig.sign_in();
    rig.call::<AddProject>(AddProjectParams {
        from: None,
        account: Some(account.id),
        project_id: PROJECT.to_owned(),
        name: Some(String::from("Shop")),
        environment: Some(Tag::Development),
        read_only: false,
    })
    .unwrap();
    rig.network.forget_sent();
}

/// The same once Google ended the sign-in, which the listing of its projects found.
fn ended(rig: &Rig) -> Stage<AppView> {
    connected(rig);
    rig.network.answer(Answer::RefuseTokens);
    rig.clock.advance(Duration::from_secs(7_200));
    let mut stage = rig.mount(tall());
    press(rig, &mut stage, "Show projects");
    stage
}

#[test]
fn each_client_that_cannot_be_used_says_why_and_is_quoted_nowhere() {
    covers!(UI: "CON-129", "SEC-128");
    let secret = ["client", "secret"].join("_");
    let web = format!(r#"{{"web":{{"client_id":"{CLIENT_ID}","{secret}":"{CLIENT_SECRET}"}}}}"#);
    let spaces = String::from(r#"{"installed":{"client_id":"has spaces in it"}}"#);
    let key = "it is a service account key, not an OAuth client";
    let without = format!(r#"{{"installed":{{"client_id":"{CLIENT_ID}"}}}}"#);
    let quoted = |stage: &mut Stage<AppView>| {
        let shown = everything(stage);
        let of_it = [CLIENT_ID, CLIENT_SECRET, "shopping", "has spaces", ACCOUNT];
        of_it.into_iter().find(|it| shown.contains(it))
    };
    for (text, why) in [
        (web, "it is a client of the type Web application"),
        (key_file(ACCOUNT, 3), key),
        (String::from("shopping: milk, eggs"), "it is not JSON"),
        (spaces, "the client ID must be 1 to 256"),
    ] {
        let rig = Rig::open();
        let mut stage = open(&rig, tall(), METHOD);
        paste(&rig, &mut stage, "Client file text", &text);
        press(&rig, &mut stage, "Use the pasted client file");
        assert_says(&mut stage, "The pasted text was not used");
        assert_says(&mut stage, why);
        assert_eq!(quoted(&mut stage), None, "{why}");
        assert!(!has(&mut stage, "Button", "Save the client"));
        assert_eq!(clients(&rig), 0);
    }

    let rig = Rig::open();
    let mut stage = open(&rig, tall(), METHOD);
    let choose = "Choose the client file";
    pick(&rig, &mut stage, choose, "client.json", &without);
    let why = "client.json was not used: its client has no secret";
    assert_says(&mut stage, why);
    assert_eq!(quoted(&mut stage), None);
    assert!(!has(&mut stage, "Button", "Save the client"));
    assert_eq!(clients(&rig), 0);

    let rig = Rig::open();
    let mut stage = open(&rig, tall(), METHOD);
    paste(&rig, &mut stage, "Client ID", "not an id");
    paste(&rig, &mut stage, "Client secret", CLIENT_SECRET);
    press(&rig, &mut stage, "Use this ID and secret");
    let why = "The typed client was not used: the client ID must be 1 to 256";
    assert_says(&mut stage, why);
    assert!(!everything(&mut stage).contains(CLIENT_SECRET));
    assert_eq!(clients(&rig), 0);
}

#[test]
fn a_client_file_dropped_on_home_begins_at_the_client() {
    covers!(UI: "UX-362", "CON-129");
    let rig = Rig::open();
    let mut stage = rig.mount(tall());
    let path = "/home/someone/client.json";
    let file = FakeFileSource::new("client.json", client_file().into_bytes());
    rig.picker.place_dropped(path, file);
    stage.drag_files(&[path], (640.0, 500.0), true);
    rig.settle(&mut stage);
    assert!(in_dialog(&mut stage, CLIENT_ID));
    assert_says(&mut stage, "From the file client.json.");
    assert!(!everything(&mut stage).contains(CLIENT_SECRET));
    paste(&rig, &mut stage, "Name of the client", "My client");
    press(&rig, &mut stage, "Save the client");
    assert_eq!(clients(&rig), 1);
}

#[test]
fn each_service_is_named_with_its_scope_and_only_the_chosen_ones_are_asked_for() {
    covers!(UI: "CON-105");
    let rig = Rig::open();
    let mut stage = to_services(&rig, tall());
    let projects = "Your Firebase projects (firebase.readonly)";
    for service in [
        projects,
        "Cloud Firestore (datastore)",
        "Authentication (firebase)",
        "Realtime Database instances (firebase.readonly)",
        "Cloud Storage buckets (firebase)",
    ] {
        assert!(has(&mut stage, "CheckBox", service), "{service}");
    }
    assert!(
        stage.node("CheckBox", projects).disabled,
        "always asked for"
    );
    for said in [
        "What you grant belongs to the Google account, not to one connection",
        "A read-only connection is kept from writing by FireCraft, not by Google",
    ] {
        assert_says(&mut stage, said);
    }
    rig.click(&mut stage, "CheckBox", "Cloud Firestore (datastore)");
    rig.browser.browse(Browsing::Silent);
    press(&rig, &mut stage, "Continue in your browser");
    let mut asked = rig.browser.scopes();
    asked.retain(|scope| scope.starts_with("https://"));
    asked.sort();
    assert_eq!(asked, [FIRESTORE_SCOPE, PROJECTS_SCOPE]);
}

/// The two that are left out, a refusal and a browser that does not open, are held by the tests of
/// adding.
#[test]
fn each_other_end_of_the_browser_step_has_its_words_and_saves_nothing() {
    covers!(UI: "CON-080", "CON-131", "UX-160");
    let five = "No answer came from the browser within five minutes";
    for (browsing, words) in [
        (
            Browsing::GoogleError,
            "Google's page answered with the error",
        ),
        (
            Browsing::Unusable,
            "could not be used, so nothing was saved",
        ),
        (Browsing::Answers, "Google's answer has no refresh token"),
        (Browsing::Silent, five),
    ] {
        let rig = Rig::open();
        rig.browser.browse(browsing);
        if browsing == Browsing::Answers {
            rig.network.gives_no_refresh_token();
        }
        let mut stage = to_decision(&rig, tall());
        if browsing == Browsing::Silent {
            assert!(!says(&mut stage, five));
            rig.clock.advance(Duration::from_secs(300));
            rig.settle(&mut stage);
        }
        assert_says(&mut stage, words);
        let is_named = says(&mut stage, PAGE);
        assert_eq!(is_named, browsing == Browsing::Answers, "{browsing:?}");
        assert!(enabled(&mut stage, "Sign in again"), "{browsing:?}");
        assert!(rig.accounts().is_empty(), "{browsing:?}");
        assert_eq!(rig.browser.listeners_open(), 0, "{browsing:?}");
    }
}

#[test]
fn the_decision_says_how_long_it_waits_and_is_then_dropped() {
    covers!(UI: "CON-080", "CON-132");
    let rig = Rig::open();
    let mut stage = to_decision(&rig, tall());
    // The engine's own time.
    let waits = "The choice waits up to 10 minutes; then it is dropped";
    assert_says(&mut stage, waits);
    press(&rig, &mut stage, "Keep this account");
    assert!(!has(&mut stage, "Button", "Cancel"), "nothing is left");
    assert_eq!(stage.tree().focused().unwrap().name, "Done");
    assert_eq!(rig.accounts().len(), 1);

    let rig = Rig::open();
    let mut stage = to_decision(&rig, tall());
    rig.clock.advance(Duration::from_secs(660));
    rig.settle(&mut stage);
    press(&rig, &mut stage, "Keep this account");
    assert_says(&mut stage, "This choice waited too long");
    assert!(enabled(&mut stage, "Sign in again"));
    assert!(rig.accounts().is_empty());
}

#[test]
fn granting_the_listing_from_home_asks_for_it_and_takes_no_other_account() {
    covers!(UI: "CON-024", "CON-105", "CON-130", "CON-132");
    for other in [true, false] {
        let rig = Rig::open();
        rig.network.signs_in(ADDRESS, &[]);
        rig.sign_in();
        let mut stage = rig.mount(tall());
        press(&rig, &mut stage, "Show projects");
        let why = "The account did not grant the listing of its Firebase projects";
        assert_says(&mut stage, why);
        assert!(enabled(&mut stage, "Type a project ID"));
        assert_eq!(sent_to(&rig, "/v1beta1/projects"), 0);
        let signs_in = if other { OTHER } else { ADDRESS };
        rig.network.signs_in(signs_in, &[PROJECTS_SCOPE]);
        // It stands beside the account and beside the sentence, and does the same in both places.
        let tree = stage.tree();
        let mut grants = (tree.all("Button")).filter(|it| it.name.starts_with("Grant access"));
        let grant = if other { grants.next() } else { grants.nth(1) };
        stage.click(grant.unwrap());
        rig.settle(&mut stage);
        let mut asked = rig.browser.scopes();
        asked.retain(|scope| scope.starts_with("https://"));
        assert_eq!(asked, [PROJECTS_SCOPE]);
        let accounts = rig.accounts();
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].lists_projects, !other);
        if other {
            let both = format!("You signed in as {OTHER}, but this sign-in is for {ADDRESS}");
            assert_says(&mut stage, &both);
        }
    }
}

#[test]
fn an_account_comes_after_the_connections_and_showing_it_sends_nothing() {
    covers!(UI: "UX-360", "UX-363");
    let none = "No projects yet";
    let rig = Rig::open();
    assert!(says(&mut rig.mount(tall()), none));
    rig.sign_in();
    assert!(!says(&mut rig.mount(tall()), none), "it has an account");

    let rig = Rig::open();
    connected(&rig);
    let mut stage = rig.mount(tall());
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    let connection = stage.tree().starting("Button", "Shop, project ");
    let account = stage.node("Button", &row());
    assert!(connection.middle().1 < account.middle().1);
    let before = rig.saved.kv.committed();
    press(&rig, &mut stage, "Show projects");
    assert_eq!(sent_to(&rig, "/v1beta1/projects"), 1);
    assert_eq!(rig.saved.kv.committed(), before, "the listing was saved");
    assert!(!has(&mut stage, "Button", LISTED), "it is added already");
    assert!(has(&mut stage, "Button", NOT_YET));
}

#[test]
fn a_listing_without_an_end_says_so_and_a_project_id_can_be_typed() {
    covers!(UI: "UX-363", "CON-024", "CON-102");
    let rig = Rig::open();
    // Only when every service was asked is a project unknown.
    let all = [PROJECTS_SCOPE, FIRESTORE_SCOPE, FIREBASE_SCOPE];
    rig.network.signs_in(ADDRESS, &all);
    rig.sign_in();
    rig.network.lists_without_end();
    let mut stage = rig.mount(tall());
    press(&rig, &mut stage, "Show projects");
    assert_says(&mut stage, "The listing stopped after 100 pages");
    assert!(has(&mut stage, "Button", LISTED));
    press(&rig, &mut stage, "Type a project ID");
    paste(&rig, &mut stage, "Project ID", "nobody-knows");
    choose(&rig, &mut stage, "Staging");
    press(&rig, &mut stage, "Add and open");
    assert!(rig.connections().is_empty(), "it is tested first");
    paste(&rig, &mut stage, "Project ID", "demo-other");
    press(&rig, &mut stage, "Add and open");
    let connections = rig.connections();
    assert_eq!(connections.len(), 1);
    assert_eq!(connections[0].project_id, "demo-other");
    assert_eq!(connections[0].environment, Tag::Staging);
    assert!(!asks(&mut stage));
    assert!(has(&mut stage, "Heading", "demo-other"));
}

#[test]
fn the_search_finds_listed_projects_and_addresses() {
    covers!(UI: "UX-364");
    let rig = Rig::open();
    rig.sign_in();
    rig.network.has_projects(9);
    let mut stage = rig.mount(tall());
    press(&rig, &mut stage, "Show projects");
    fill(&rig, &mut stage, "Search projects", "project-3");
    assert_says(&mut stage, "project-3, not added");
    assert!(!says(&mut stage, "project-4, not added"));
    fill(&rig, &mut stage, "Search projects", "someone@");
    assert!(has(&mut stage, "Button", &row()));
    assert_says(&mut stage, "project-4, not added");
    fill(&rig, &mut stage, "Search projects", "nothing-like-it");
    assert!(!has(&mut stage, "Button", &row()));
}

#[test]
fn the_arrows_go_through_an_account_and_its_projects_and_enter_acts() {
    covers!(UI: "UX-364");
    let rig = Rig::open();
    rig.sign_in();
    let mut stage = rig.mount(tall());
    press(&rig, &mut stage, "Show projects");
    let focused = |stage: &mut Stage<AppView>| stage.tree().focused().unwrap().name.clone();
    let before = sent_to(&rig, "/v1beta1/projects");
    let account = stage.node("Button", &row());
    stage.click(&account);
    rig.settle(&mut stage);
    assert_eq!(focused(&mut stage), row());
    for (key, name) in [
        ("down", LISTED.to_owned()),
        ("down", NOT_YET.to_owned()),
        ("up", LISTED.to_owned()),
        ("up", row()),
    ] {
        rig.press(&mut stage, key);
        assert_eq!(focused(&mut stage), name, "{key}");
    }
    let clicked = sent_to(&rig, "/v1beta1/projects");
    assert!(clicked > before);
    rig.press(&mut stage, "enter");
    assert_eq!(
        sent_to(&rig, "/v1beta1/projects"),
        clicked.saturating_add(1)
    );
    rig.press(&mut stage, "down");
    rig.press(&mut stage, "enter");
    assert!(in_dialog(&mut stage, "Add demo-project"));
}

#[test]
fn a_narrow_window_has_the_actions_of_an_account_in_its_menu() {
    covers!(UI: "UX-364");
    let rig = Rig::open();
    rig.sign_in();
    let mut stage = rig.mount(window(360.0, 1_600.0));
    assert!(!has(&mut stage, "Button", "Sign out"));
    press(&rig, &mut stage, &format!("Actions for {ADDRESS}"));
    let tree = stage.tree();
    let entries: Vec<&str> = (tree.all("MenuItem")).map(|it| it.name.as_str()).collect();
    assert_eq!(entries, ["Show projects", "Sign out"]);
    rig.click(&mut stage, "MenuItem", "Sign out");
    assert!(in_dialog(&mut stage, &format!("Sign out {ADDRESS}?")));
}

#[test]
fn signing_out_names_the_connection_that_goes_with_it_and_says_how_it_ended() {
    covers!(UI: "CON-106", "CON-109");
    for google in ["confirms", "refuses", "is silent"] {
        let answers = google == "confirms";
        let rig = Rig::open();
        connected(&rig);
        match google {
            "refuses" => rig.network.refuses_to_revoke(),
            "is silent" => rig.network.never_answers_to_revoke(),
            _ => {}
        }
        let mut stage = rig.mount(tall());
        press(&rig, &mut stage, "Sign out");
        for shown in ["1 connection is removed with it:", "Shop", "Development"] {
            assert!(in_dialog(&mut stage, shown), "{shown}");
        }
        assert_eq!(stage.tree().focused().unwrap().name, "Cancel");
        rig.confirm(&mut stage);
        assert_eq!(sent_to(&rig, "/revoke"), 1);
        if google == "is silent" {
            rig.clock.advance(Duration::from_secs(10));
            rig.settle(&mut stage);
        }
        let words = if answers {
            "Google confirmed that its access ended"
        } else {
            "Google did not confirm that its access ended"
        };
        assert_says(&mut stage, words);
        assert_eq!(says(&mut stage, PAGE), !answers, "{google}");
        assert!(rig.accounts().is_empty());
        assert!(rig.connections().is_empty());
    }

    // Where Google ended the access before, there is nothing to ask it for.
    let rig = Rig::open();
    let mut stage = ended(&rig);
    press(&rig, &mut stage, "Sign out");
    let already = "Google has already ended the access";
    assert!(in_dialog(&mut stage, already));
    rig.confirm(&mut stage);
    let nothing = "Google had already ended its access, so nothing was sent";
    assert_says(&mut stage, nothing);
    assert_eq!(sent_to(&rig, "/revoke"), 0);
    assert!(rig.accounts().is_empty());
}

#[test]
fn an_account_that_ended_signs_in_again_from_the_overview_of_its_connection() {
    covers!(UI: "CON-130", "UX-361");
    let rig = Rig::open();
    let mut stage = ended(&rig);
    rig.open_project(&mut stage, "Shop");
    press(&rig, &mut stage, "Test again");
    rig.network.answer(Answer::Reachable);
    let opened = rig.browser.opened().len();
    press(&rig, &mut stage, "Sign in again");
    assert_eq!(rig.browser.opened().len(), opened.saturating_add(1));
    assert_says(&mut stage, &format!("{ADDRESS} is signed in again"));
    press(&rig, &mut stage, "Done");
    assert!(!asks(&mut stage));
    assert_eq!(rig.accounts().len(), 1);
}

#[test]
fn a_service_that_was_not_granted_is_granted_from_the_result_of_the_test() {
    covers!(UI: "CON-105", "UX-361");
    let rig = Rig::open();
    rig.network.signs_in(ADDRESS, &[PROJECTS_SCOPE]);
    connected(&rig);
    let mut stage = rig.mount(tall());
    rig.open_project(&mut stage, "Shop");
    press(&rig, &mut stage, "Test again");
    rig.network
        .signs_in(ADDRESS, &[PROJECTS_SCOPE, FIRESTORE_SCOPE]);
    press(&rig, &mut stage, "Grant access to Cloud Firestore");
    let asked = rig.browser.scopes();
    assert!(asked.iter().any(|it| it == FIRESTORE_SCOPE), "{asked:?}");
    assert!(!asked.iter().any(|it| it == FIREBASE_SCOPE), "{asked:?}");
    assert!(asks(&mut stage));
}

/// A client that was replaced while the question waited is told of, and the question is over.
#[test]
fn an_account_whose_client_went_meanwhile_is_not_kept_and_the_reason_is_said() {
    covers!(UI: "CON-132", "CON-133");
    let rig = Rig::open();
    let mut stage = to_decision(&rig, tall());
    let saved = rig.call::<ListClients>(ListClientsParams {}).unwrap();
    let client = saved.clients[0].id.clone();
    rig.call::<SetClient>(SetClientParams {
        name: String::from("Another"),
        file: None,
        client_id: Some(String::from("789-other.apps.googleusercontent.com")),
        secret: Some(SecretText::new(String::from("made-up"))),
        client: Some(client),
    })
    .unwrap();
    press(&rig, &mut stage, "Keep this account");
    assert_says(
        &mut stage,
        "another one took its place, so nothing was saved",
    );
    assert!(!has(&mut stage, "Button", "Keep this account"));
    assert!(enabled(&mut stage, "Sign in again"));
    assert!(rig.accounts().is_empty());
}
