//! The overview of a connection: its test, its parts and what it says when something is wrong.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;

use crate::home::varied;
use crate::pictures::furnished;
use crate::rig::network::Answer;
use crate::rig::{PROJECT, Rig, window};

fn open(rig: &Rig, name: &str) -> Stage<AppView> {
    let mut stage = rig.mount(window(1_280.0, 1_000.0));
    rig.open_project(&mut stage, name);
    stage
}

fn says(stage: &mut Stage<AppView>, text: &str) -> bool {
    stage
        .tree()
        .nodes
        .iter()
        .any(|node| node.name.contains(text))
}

#[test]
fn a_test_runs_can_be_cancelled_and_says_how_each_service_answered() {
    covers!(UI: "CON-002", "UX-361");
    let rig = furnished();
    let mut stage = open(&rig, "Shop, live");
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Test again");
    assert!(says(&mut stage, "Testing the connection"));
    rig.click(&mut stage, "Button", "Cancel the test");
    assert!(!says(&mut stage, "Testing the connection"));
    rig.network.gate.release();

    rig.network.answer(Answer::Refused);
    rig.click(&mut stage, "Button", "Test again");
    assert!(
        stage
            .tree()
            .find("Group", "Cloud Firestore: Refused")
            .is_some()
    );
    rig.network.answer(Answer::Reachable);
    rig.click(&mut stage, "Button", "Test again");
    assert!(
        stage
            .tree()
            .find("Group", "Cloud Firestore: Reachable")
            .is_some()
    );
}

#[test]
fn a_banner_says_when_nothing_answers_and_when_the_credential_failed() {
    covers!(UI: "UX-006", "CON-053");
    let rig = furnished();
    let mut stage = open(&rig, "Shop, live");
    rig.network.answer(Answer::Unreachable);
    rig.click(&mut stage, "Button", "Test again");
    assert!(says(&mut stage, "Nothing answered"));
    rig.network.answer(Answer::RefuseTokens);
    rig.click(&mut stage, "Button", "Test again");
    assert!(says(&mut stage, "Needs attention"));
    assert!(stage.tree().find("Button", "Replace credential").is_some());
}

/// A connection that is not ready says why and what to do in place of what was found before, which
/// may be the opposite; once it is ready again there are results.
#[test]
fn a_connection_that_is_not_ready_has_its_reason_in_place_of_the_results() {
    covers!(UI: "UX-361", "UX-006");
    let rig = furnished();
    let mut stage = open(&rig, "Shop, live");
    rig.click(&mut stage, "Button", "Test again");
    assert!(says(&mut stage, "Cloud Firestore: Reachable"));
    rig.network.answer(Answer::RefuseTokens);
    rig.click(&mut stage, "Button", "Test again");
    assert!(says(&mut stage, "Needs attention. "));
    let results = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let services = tree.all("Group");
        services
            .filter(|it| it.name.starts_with("Cloud Firestore: "))
            .count()
    };
    let beside = |stage: &mut Stage<AppView>| {
        let item = stage.tree().starting("TreeItem", "Authentication");
        format!("{} {}", item.name, item.description)
    };
    assert_eq!(results(&mut stage), 0);
    // The service is still listed in the sidebar, and nothing is said there of how it answered.
    assert_eq!(beside(&mut stage).trim(), "Authentication");
    // Nor in the status bar of when.
    assert!(!says(&mut stage, "Last tested "));
    assert!(!says(&mut stage, "Not tested in this session."));
    // Nor beside the test in the menu that the status bar has in a narrow window.
    let status = |stage: &mut Stage<AppView>| {
        rig.adapt(stage, window(360.0, 760.0));
        rig.click(stage, "Button", "Status");
        let test = stage.tree().starting("MenuItem", "Test connection");
        let beside = format!("{} {}", test.name, test.description);
        let said = beside.contains("Last tested ") || beside.contains("Not tested in this");
        assert!(!test.disabled);
        rig.press(stage, "escape");
        rig.adapt(stage, window(1_280.0, 1_000.0));
        said
    };
    assert!(!status(&mut stage));
    // It can be tested again, which is how it becomes ready.
    rig.network.answer(Answer::Reachable);
    rig.click(&mut stage, "Button", "Test again");
    assert!(!says(&mut stage, "Needs attention. "));
    assert_eq!(results(&mut stage), 1);
    assert!(beside(&mut stage).contains("Reachable"));
    assert!(says(&mut stage, "Last tested "));
    assert!(status(&mut stage));
}

#[test]
fn an_emulator_says_whether_it_runs() {
    covers!(UI: "CON-034");
    let rig = furnished();
    let mut stage = open(&rig, "On this machine");
    assert!(says(&mut stage, "Stopped"));
    rig.network.emulator_runs("127.0.0.1:8080", false);
    rig.click(&mut stage, "Button", "Test again");
    assert!(says(&mut stage, "Running"));
}

#[test]
fn a_page_is_copied_or_opened_and_the_credential_is_never_shown() {
    covers!(UI: "SEC-009");
    let rig = furnished();
    let mut stage = open(&rig, "Shop, live");
    // What it is, whose, since when, and when it was last used.
    let tree = stage.tree();
    let fact = |name: &str| tree.starting("Label", name).name;
    assert_eq!(
        fact("Kind: "),
        "Kind: Service account key, kept by FireCraft"
    );
    assert!(fact("Account: ").contains('@'));
    assert!(fact("Added: ").contains("UTC"));
    assert!(fact("Last used: ").contains("UTC"));
    rig.click(&mut stage, "Button", "Copy the address");
    let page =
        format!("https://console.cloud.google.com/iam-admin/serviceaccounts?project={PROJECT}");
    assert_eq!(stage.clipboard().as_deref(), Some(page.as_str()));
    rig.click(&mut stage, "Button", "Open in your browser");
    assert_eq!(rig.opener.opened()[0].as_str(), page);
    assert!(!says(&mut stage, "PRIVATE"));

    let mut stage = open(&rig, "Shop, staging");
    assert!(!says(&mut stage, "synthetic-pasted-token"));
}

#[test]
fn removing_the_connection_closes_its_tab() {
    covers!(UI: "UX-121");
    let rig = furnished();
    let mut stage = open(&rig, "Shop, live");
    rig.click(&mut stage, "Button", "Actions for Shop, live");
    rig.click(&mut stage, "MenuItem", "Remove");
    rig.click(&mut stage, "Button", "Remove connection");
    assert!(stage.tree().all("Tab").next().is_none());
    assert!(stage.tree().find("Heading", "Projects").is_some());
    // The keyboard still works: the focus is somewhere.
    stage.press("tab");
    assert!(stage.tree().focused().is_some());
}

/// What is known of a connection that cannot be read stays in view, and what would do something with
/// it says why it does not.
#[test]
fn a_connection_that_cannot_be_read_offers_nothing_and_says_why() {
    covers!(UI: "UX-361", "UX-366", "UX-083");
    let rig = furnished();
    let mut stage = open(&rig, "Shop, live");
    let names = [
        "Open Firestore",
        "Connection settings",
        "Actions for Shop, live",
        "Test again",
    ];
    for name in names {
        assert!(!stage.node("Button", name).disabled, "{name}");
    }
    for (whole, why) in [
        (false, "The connection cannot be read, or it is not saved"),
        (true, "Your saved connections could not be read."),
    ] {
        stage.change(|view, _, cx| view.lose_connections(whole, cx));
        rig.settle(&mut stage);
        for name in names {
            let button = stage.node("Button", name);
            assert!(button.disabled, "{name}");
            assert!(button.description.contains(why), "{name}: {button}");
        }
    }
}

/// Nothing is asked of a project whose connection cannot be used, and what would mend it is
/// offered where the results would stand.
#[test]
fn a_connection_that_cannot_be_used_opens_with_the_reason_and_what_mends_it() {
    covers!(UI: "UX-361", "UX-006", "CON-027");
    let rig = varied();
    let mut stage = open(&rig, "Gamma");
    let why = "Credential needed. A pasted token is kept only while FireCraft runs.";
    assert!(says(&mut stage, why));
    let test = stage.node("Button", "Test again");
    assert!(test.disabled, "{test}");
    let until = "It cannot be tested until it has a credential it can use.";
    assert!(test.description.contains(until), "{test}");
    rig.click(&mut stage, "Button", "Paste token");
    assert!(
        stage
            .tree()
            .find("Dialog", "New credential for Gamma")
            .is_some()
    );
    assert!(stage.tree().find("Button", "Use this token").is_some());

    let offline = Rig::without_network(&rig.saved.after_restart());
    // It opens where the last run was left.
    let mut stage = offline.mount(window(1_280.0, 1_000.0));
    offline.click(&mut stage, "Button", "Home");
    offline.open_project(&mut stage, "Beta");
    let why = "Unavailable. This copy of FireCraft cannot reach the network";
    assert!(says(&mut stage, why));
    assert!(stage.node("Button", "Test again").disabled);
    assert!(stage.tree().find("Button", "Replace credential").is_none());
    for rig in [&rig, &offline] {
        assert_eq!(rig.network.sent(), Vec::<String>::new());
    }
}
