//! The settings of a connection: what is asked before a protection changes, where the user goes on
//! after the answer, and what says which setting was refused.

use firecraft_engine::SecretText;
use firecraft_engine::commands::connections::{
    AddAccessToken, AddAccessTokenParams, AddProject, AddProjectParams, Remove, RemoveParams,
};
use firecraft_engine::connections::view::{QuotaProject, Tag};
use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use serde_json::json;

use crate::editing::{editing, types};
use crate::elsewhere::changed;
use crate::firestore::stocked;
use crate::questions::in_dialog;
use crate::rig::{OTHER_PROJECT, PROJECT, Rig, window};
use crate::say::{assert_says, enabled, fill, has, says};

const PROTECTED: &str = "Change how Alpha is protected?";
const SETTINGS: &str = "Settings of Alpha";
const READ_ONLY: &str = "Read-only: refuse every change to this project's data";

fn offer(rig: &Rig, stage: &mut Stage<AppView>, name: &str, offer: &str) {
    rig.click(stage, "Button", &format!("Actions for {name}"));
    rig.click(stage, "MenuItem", offer);
}

/// Alpha, of Production, whose settings are open.
fn alpha(read_only: bool) -> (Rig, Stage<AppView>) {
    let rig = Rig::open();
    rig.add_key("Alpha", Tag::Production, PROJECT);
    if read_only {
        changed(&rig, "Alpha", &json!({ "read_only": true }));
    }
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    offer(&rig, &mut stage, "Alpha", "Settings");
    (rig, stage)
}

fn read_only(rig: &Rig, stage: &mut Stage<AppView>) {
    let mark = stage.tree().starting("CheckBox", "Read-only");
    stage.click(&mark);
    rig.settle(stage);
}

fn focused(stage: &mut Stage<AppView>) -> String {
    let tree = stage.tree();
    let node = tree.focused().or_else(|| tree.focus_owner());
    node.map(|node| node.name.clone()).unwrap_or_default()
}

#[test]
fn leaving_production_and_read_only_are_confirmed_before_anything_is_saved() {
    covers!(UI: "SEC-131", "UX-162", "CON-060", "SEC-050", "SEC-051");
    let (rig, mut stage) = alpha(true);
    rig.click(&mut stage, "RadioButton", "Staging");
    read_only(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Save");
    assert!(has(&mut stage, "Dialog", PROTECTED));
    for said in [
        "Environment: Production to Staging",
        "Read-only: On to Off",
        "You can change this back in the connection's settings.",
    ] {
        assert!(in_dialog(&mut stage, said), "{said}");
    }
    let now = rig.connections().remove(0);
    assert_eq!((now.environment, now.read_only), (Tag::Production, true));
    assert_eq!(focused(&mut stage), "Cancel");
    stage.press("tab");
    assert_eq!(focused(&mut stage), "Save settings");
    rig.press(&mut stage, "enter");
    assert_says(&mut stage, "The settings of Alpha were saved.");
    let now = rig.connections().remove(0);
    assert_eq!((now.environment, now.read_only), (Tag::Staging, false));
}

/// After No the form is as it was left, with the focus where it was, so that the next Enter asks
/// again and does not throw the edits away. What is typed and chosen from then on counts too.
#[test]
fn a_change_that_is_declined_goes_back_to_the_form_as_it_was_left() {
    covers!(UI: "SEC-131", "UX-121", "UX-162");
    let (rig, mut stage) = alpha(true);
    fill(&rig, &mut stage, "Name", "Beta");
    read_only(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Save");
    // Enter on Cancel, then Escape: each goes back.
    for no in ["enter", "escape"] {
        assert!(has(&mut stage, "Dialog", PROTECTED), "{no}");
        rig.press(&mut stage, no);
        assert!(has(&mut stage, "Dialog", SETTINGS), "{no}");
        assert_eq!(focused(&mut stage), "Save", "{no}");
        rig.press(&mut stage, "enter");
    }
    rig.press(&mut stage, "escape");
    // The other settings that ask.
    rig.click(&mut stage, "RadioButton", "Development");
    let name = stage.node("TextInput", "Name");
    stage.click(&name);
    rig.press(&mut stage, "enter");
    assert!(in_dialog(&mut stage, "Production to Development"));
    rig.press(&mut stage, "escape");
    assert_eq!(focused(&mut stage), "Name");
    assert_eq!(stage.node("TextInput", "Name").value, "Beta");
    // The list of colours and Enter in a field still do what they did.
    rig.click(&mut stage, "ComboBox", "Colour");
    rig.click(&mut stage, "ListBoxOption", "Violet");
    let name = stage.node("TextInput", "Name");
    stage.click(&name);
    rig.press(&mut stage, "enter");
    assert!(has(&mut stage, "Dialog", PROTECTED));
    let now = rig.connections().remove(0);
    assert_eq!((&*now.name, now.read_only), ("Alpha", true));
    rig.click(&mut stage, "Button", "Save settings");
    let now = rig.connections().remove(0);
    assert_eq!((&*now.name, now.read_only), ("Beta", false));
    assert_eq!((now.environment, now.colour), (Tag::Development, Some(2)));
}

/// The colour chosen here is said with the connection on Home and in the switcher, and is drawn
/// beside the tag of its environment, which stays.
#[test]
fn a_colour_is_chosen_and_stands_beside_the_tag() {
    covers!(UI: "CON-112", "SEC-051", "UX-120");
    let (rig, mut stage) = alpha(false);
    rig.click(&mut stage, "ComboBox", "Colour");
    rig.click(&mut stage, "ListBoxOption", "Violet");
    rig.click(&mut stage, "Button", "Save");
    assert_eq!(rig.connections()[0].colour, Some(2));
    let entry = stage.tree().starting("Button", "Alpha, project ");
    assert!(entry.name.contains("Production"), "{entry}");
    assert!(entry.name.ends_with(", colour Violet"), "{entry}");
    rig.adapt(&mut stage, window(1_280.0, 800.0));
    stage.matches("home-with-colour-light-1280");
    rig.open_project(&mut stage, "Alpha");
    let button = stage.tree().starting("Button", "Alpha · ");
    stage.click(&button);
    rig.settle(&mut stage);
    let tree = stage.tree();
    let mut said = tree.nodes.iter().map(|it| it.name.as_str());
    assert!(said.any(|it| it == "Alpha · Production, colour Violet"));
    stage.matches("switcher-with-colour-light-1280");
}

/// Escape that is held on closes the list of colours, and not the form with what was typed in it.
#[test]
fn an_escape_that_is_held_on_a_list_leaves_the_form() {
    covers!(UI: "UX-121", "UX-372");
    let (rig, mut stage) = alpha(false);
    fill(&rig, &mut stage, "Name", "Beta");
    rig.click(&mut stage, "ComboBox", "Colour");
    assert!(has(&mut stage, "ListBoxOption", "Violet"));
    stage.hold("escape");
    stage.repeat("escape");
    stage.let_go("escape");
    rig.settle(&mut stage);
    assert!(!has(&mut stage, "ListBoxOption", "Violet"));
    assert_eq!(stage.node("TextInput", "Name").value, "Beta");
    rig.press(&mut stage, "escape");
    assert!(!has(&mut stage, "Dialog", SETTINGS));
}

/// The connection changes while the question is open: the form is there again as it was typed. So it
/// is when the window is asked to close over the question, or over the form before the question has
/// come, and stays.
#[test]
fn the_form_outlives_whatever_closes_the_question_over_it() {
    covers!(UI: "SEC-131", "UX-121");
    let (rig, mut stage) = alpha(false);
    fill(&rig, &mut stage, "Name", "Beta");
    read_only(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Save");
    changed(&rig, "Alpha", &json!({ "environment": "staging" }));
    rig.settle(&mut stage);
    assert!(!has(&mut stage, "Dialog", PROTECTED));
    assert!(has(&mut stage, "Dialog", SETTINGS));
    assert_eq!(stage.node("TextInput", "Name").value, "Beta");

    for (asked_first, changes) in [(true, false), (true, true), (false, false)] {
        let rig = stocked();
        let mut stage = editing(&rig, "ada");
        types(&rig, &mut stage, "name", "Value", "Mine");
        rig.click(&mut stage, "Button", "Home");
        offer(&rig, &mut stage, "Shop, live", "Settings");
        fill(&rig, &mut stage, "Name", "Beta");
        rig.click(&mut stage, "RadioButton", "Staging");
        if asked_first {
            rig.click(&mut stage, "Button", "Save");
            assert!(in_dialog(&mut stage, "Production to Staging"));
        } else {
            let save = stage.node("Button", "Save");
            stage.click(&save);
        }
        assert!(!stage.change(|view, window, cx| view.may_close(window, cx)));
        rig.settle(&mut stage);
        assert_says(&mut stage, "Close FireCraft with changes");
        if changes {
            changed(&rig, "Shop, live", &json!({ "environment": "development" }));
            rig.settle(&mut stage);
        }
        rig.press(&mut stage, "escape");
        if !changes {
            assert!(in_dialog(&mut stage, "Production to Staging"));
            assert_eq!(focused(&mut stage), "Cancel");
            rig.press(&mut stage, "escape");
        }
        let case = format!("asked first: {asked_first}, changes: {changes}");
        assert!(
            has(&mut stage, "Dialog", "Settings of Shop, live"),
            "{case}"
        );
        assert_eq!(stage.node("TextInput", "Name").value, "Beta", "{case}");
        assert_eq!(focused(&mut stage), "Save", "{case}");
        // It is the only dialog there is.
        rig.press(&mut stage, "escape");
        assert!(stage.tree().all("Dialog").next().is_none(), "{case}");
    }
}

/// The connection is removed elsewhere while the question is open: nothing can be saved any more,
/// so the focus is on Cancel, and one Escape closes the form.
#[test]
fn a_form_that_cannot_be_saved_any_more_is_left_with_one_key() {
    covers!(UI: "SEC-131", "UX-121");
    let (rig, mut stage) = alpha(false);
    let id = rig.connections().remove(0).id;
    read_only(&rig, &mut stage);
    let save = stage.node("Button", "Save");
    stage.click(&save);
    rig.settle(&mut stage);
    assert!(has(&mut stage, "Dialog", PROTECTED));
    rig.call_confirming::<Remove>(RemoveParams { connection: id }, "Alpha")
        .unwrap();
    rig.settle(&mut stage);
    if has(&mut stage, "Dialog", PROTECTED) {
        rig.press(&mut stage, "escape");
    }
    assert!(has(&mut stage, "Dialog", SETTINGS));
    assert!(!enabled(&mut stage, "Save"));
    assert_eq!(focused(&mut stage), "Cancel");
    rig.press(&mut stage, "escape");
    assert!(stage.tree().all("Dialog").next().is_none());
}

/// The connection changes while the question is open: nothing is saved, the form says so, and to
/// save again asks about the change from the connection as it is now.
#[test]
fn a_question_that_a_change_closed_is_asked_again_from_what_holds_now() {
    covers!(UI: "SEC-131", "UX-162");
    for (elsewhere, name, tag, line) in [
        (
            json!({ "environment": "staging" }),
            "Alpha",
            Tag::Staging,
            "Environment: Staging to Development",
        ),
        (
            json!({ "name": "Beta" }),
            "Beta",
            Tag::Production,
            "Environment: Production to Development",
        ),
    ] {
        let (rig, mut stage) = alpha(false);
        rig.click(&mut stage, "RadioButton", "Development");
        rig.click(&mut stage, "Button", "Save");
        assert!(in_dialog(&mut stage, "Production to Development"));
        changed(&rig, "Alpha", &elsewhere);
        rig.settle(&mut stage);
        assert!(!in_dialog(&mut stage, "to Development"), "{line}");
        assert_says(
            &mut stage,
            "The connection changed while you were asked, so nothing was saved. Save again to see \
             what your change does now.",
        );
        assert_eq!(rig.connections()[0].environment, tag);
        rig.click(&mut stage, "Button", "Save");
        assert!(in_dialog(&mut stage, line), "{line}");
        let now = rig.connections().remove(0);
        assert_eq!((&*now.name, now.environment), (name, tag));
        rig.click(&mut stage, "Button", "Save settings");
        assert_eq!(rig.connections()[0].environment, Tag::Development);
    }
}

/// The same with the form alone and the focus on Save.
#[test]
fn a_form_whose_connection_is_removed_leaves_the_focus_on_cancel() {
    covers!(UI: "SEC-131", "UX-121");
    let (rig, mut stage) = alpha(false);
    let id = rig.connections().remove(0).id;
    while focused(&mut stage) != "Save" {
        rig.press(&mut stage, "tab");
    }
    rig.call_confirming::<Remove>(RemoveParams { connection: id }, "Alpha")
        .unwrap();
    rig.settle(&mut stage);
    assert!(!enabled(&mut stage, "Save"));
    assert_eq!(focused(&mut stage), "Cancel");
    rig.press(&mut stage, "escape");
    assert!(stage.tree().all("Dialog").next().is_none());
}

#[test]
fn turning_read_only_on_is_asked_too_and_a_name_alone_is_not() {
    covers!(UI: "SEC-131");
    let (rig, mut stage) = alpha(false);
    fill(&rig, &mut stage, "Name", "Beta");
    rig.click(&mut stage, "Button", "Save");
    assert!(stage.tree().all("Dialog").next().is_none());
    assert_eq!(rig.connections()[0].name, "Beta");
    offer(&rig, &mut stage, "Beta", "Settings");
    read_only(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Save");
    assert!(in_dialog(&mut stage, "Read-only: Off to On"));
    assert!(!rig.connections()[0].read_only);
    rig.confirm(&mut stage);
    assert!(rig.connections()[0].read_only);
}

/// A name that turns the direction of what follows it and breaks the line adds no change to those
/// the question names, and is confirmed as it is.
#[test]
fn a_hostile_name_adds_nothing_to_the_question() {
    covers!(UI: "SEC-131", "SEC-128");
    const NAME: &str = "Shop \u{202e}dorp\nRead-only: Off to On";
    let rig = Rig::open();
    rig.add_key("Shop", Tag::Production, PROJECT);
    let kept = rig.rename_by_file(NAME);
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    let menu = stage.tree().starting("Button", "Actions for Shop");
    stage.click(&menu);
    rig.settle(&mut stage);
    rig.click(&mut stage, "MenuItem", "Settings");
    rig.click(&mut stage, "RadioButton", "Development");
    rig.click(&mut stage, "Button", "Save");
    assert!(in_dialog(
        &mut stage,
        "Environment: Production to Development"
    ));
    let tree = stage.tree();
    let dialog = tree.all("Dialog").last().unwrap();
    let inside = tree.nodes.iter().filter(|it| tree.is_inside(it, dialog));
    for node in inside.chain([dialog]) {
        for said in [&node.name, &node.value, &node.description] {
            assert!(!said.contains(['\u{202e}', '\n']), "{node}");
            assert!(!said.starts_with("Read-only"), "{node}");
        }
    }
    rig.confirm(&mut stage);
    let now = rig.connections().remove(0);
    assert_eq!((now.name, now.environment), (kept, Tag::Development));
}

/// The form is closed before the engine has asked: that is no yes.
#[test]
fn settings_closed_while_they_are_sent_are_not_confirmed_by_that() {
    covers!(UI: "SEC-131", "UX-160");
    let (rig, mut stage) = alpha(false);
    rig.click(&mut stage, "RadioButton", "Staging");
    let save = stage.node("Button", "Save");
    stage.click(&save);
    stage.press("escape");
    rig.settle(&mut stage);
    assert!(stage.tree().all("Dialog").next().is_none());
    assert_eq!(rig.connections()[0].environment, Tag::Production);
    assert_says(&mut stage, "The settings of Alpha were not saved.");
}

/// Whoever judges it, the interface or the engine, the setting that is refused takes the focus, is
/// marked and says why.
#[test]
fn a_refused_setting_takes_the_focus_and_says_why() {
    covers!(UI: "CON-060", "UX-160");
    let rig = Rig::open();
    rig.add_token("Gamma");
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    offer(&rig, &mut stage, "Gamma", "Settings");
    rig.click(&mut stage, "RadioButton", "Another project");
    let before = serde_json::to_value(rig.connections()).unwrap();
    for (field, refused, taken, reason) in [
        ("Name", "  ", "Gamma", "Give the connection a name."),
        ("Default database", "", "(default)", "Name the database"),
        (
            "Default database",
            "Not A DB",
            "(default)",
            "a database ID holds only lower-case letters, digits and hyphens, or is (default), so nothing was saved.",
        ),
        (
            "Default database",
            "abc",
            "(default)",
            "a database ID has 4 to 63 characters, so nothing was saved.",
        ),
        (
            "Request concurrency",
            "65",
            "8",
            "FireCraft does not take this value, so nothing was saved.",
        ),
        (
            "Quota project ID",
            "Not A Project!",
            "",
            "it is not a Google Cloud project ID, so nothing was saved.",
        ),
    ] {
        fill(&rig, &mut stage, "Quota project ID", OTHER_PROJECT);
        fill(&rig, &mut stage, field, refused);
        // The second press leads there again.
        for press in ["first", "second"] {
            rig.click(&mut stage, "Button", "Save");
            assert_eq!(focused(&mut stage), field, "{press}");
            let node = stage.node("TextInput", field);
            assert!(node.invalid, "{node}");
            assert!(node.description.contains(reason), "{node}");
        }
        assert!(has(&mut stage, "Dialog", "Settings of Gamma"));
        assert_eq!(serde_json::to_value(rig.connections()).unwrap(), before);
        fill(&rig, &mut stage, field, taken);
    }
    assert_eq!(
        rig.connections()[0].quota_project,
        QuotaProject::ConnectionProject
    );
}

/// A token that two connections hold goes with both, after a question that names them.
#[test]
fn a_token_of_two_connections_is_removed_with_both() {
    covers!(UI: "CON-109", "UX-162");
    const REMOVE: &str = "Remove token and its connections";
    let rig = Rig::open();
    let gamma = rig.add_token("Gamma");
    rig.call::<AddProject>(AddProjectParams {
        from: Some(gamma),
        account: None,
        project_id: OTHER_PROJECT.to_owned(),
        name: Some("Delta".to_owned()),
        environment: Some(Tag::Development),
        read_only: false,
    })
    .unwrap();
    let mut stage = rig.mount(window(1_280.0, 900.0));
    offer(&rig, &mut stage, "Gamma", REMOVE);
    assert!(in_dialog(&mut stage, "Remove the token of Gamma?"));
    for said in [
        "Gamma",
        "Staging",
        "Delta",
        "Development",
        "2 connections are removed, and the credential is destroyed. This cannot be undone.",
    ] {
        assert!(in_dialog(&mut stage, said), "{said}");
    }
    assert_eq!(rig.connections().len(), 2);
    rig.confirm(&mut stage);
    assert!(rig.connections().is_empty());
    assert!(!says(&mut stage, "Delta, project"));
}

/// Whether the control of `role` named `name` is on.
fn is_on(stage: &mut Stage<AppView>, role: &str, name: &str) -> bool {
    stage.node(role, name).toggled.as_deref() == Some("True")
}

/// Those that ask are named with what they were, and the others are named as saved with them.
#[test]
fn every_setting_is_saved_at_once_and_shown_again() {
    covers!(UI: "CON-060", "CON-112", "SEC-131");
    let rig = Rig::open();
    rig.call::<AddAccessToken>(AddAccessTokenParams {
        token: SecretText::new(String::from("synthetic-pasted-token")),
        project_id: PROJECT.to_owned(),
        name: Some(String::from("Gamma")),
        label: None,
        environment: Some(Tag::Staging),
        read_only: false,
    })
    .unwrap();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    offer(&rig, &mut stage, "Gamma", "Settings");
    fill(&rig, &mut stage, "Name", "Orders");
    rig.click(&mut stage, "RadioButton", "Development");
    rig.click(&mut stage, "CheckBox", READ_ONLY);
    rig.click(&mut stage, "ComboBox", "Colour");
    rig.click(&mut stage, "ListBoxOption", "Teal");
    rig.click(&mut stage, "RadioButton", "Another project");
    let typed = [
        ("Default database", "orders-db"),
        ("Quota project ID", "demo-quota"),
        ("Request concurrency", "4"),
        ("Notes", "Nightly exports"),
    ];
    for (field, text) in typed {
        fill(&rig, &mut stage, field, text);
    }
    rig.click(&mut stage, "Button", "Save");
    for said in [
        "Environment: Staging to Development",
        "Read-only: Off to On",
        "Saved with it: Name, Colour, Default database, Quota project, Request concurrency, Notes.",
    ] {
        assert!(in_dialog(&mut stage, said), "{said}");
    }
    assert_eq!(rig.connections()[0].name, "Gamma");
    rig.click(&mut stage, "Button", "Save settings");
    assert_says(&mut stage, "The settings of Orders were saved.");

    let saved = rig.connections().remove(0);
    assert_eq!((&*saved.name, &*saved.notes), ("Orders", "Nightly exports"));
    assert_eq!(
        (saved.environment, saved.read_only),
        (Tag::Development, true)
    );
    assert_eq!((saved.colour, saved.request_concurrency), (Some(6), 4));
    assert_eq!(saved.default_database, "orders-db");
    let project_id = String::from("demo-quota");
    assert_eq!(saved.quota_project, QuotaProject::Project { project_id });

    offer(&rig, &mut stage, "Orders", "Settings");
    let tree = stage.tree();
    for (field, text) in typed.into_iter().chain([("Name", "Orders")]) {
        let mut nodes = tree.nodes.iter();
        let shown = nodes.find(|node| node.name == field && node.role.ends_with("Input"));
        assert_eq!(shown.unwrap().value, text, "{field}");
    }
    assert_eq!(stage.node("ComboBox", "Colour").value, "Teal");
    assert!(is_on(&mut stage, "RadioButton", "Development"));
    assert!(is_on(&mut stage, "RadioButton", "Another project"));
    assert!(is_on(&mut stage, "CheckBox", READ_ONLY));
}

/// A key names no quota project, so its connection has no setting for one.
#[test]
fn the_settings_open_from_the_overview_and_save_nothing_when_left() {
    covers!(UI: "CON-060");
    let rig = Rig::open();
    rig.add_key("Alpha", Tag::Production, PROJECT);
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    rig.open_project(&mut stage, "Alpha");
    for left_by in ["Escape", "Cancel"] {
        rig.click(&mut stage, "Button", "Connection settings");
        assert!(has(&mut stage, "Dialog", SETTINGS), "{left_by}");
        assert!(!says(&mut stage, "Quota project"), "{left_by}");
        fill(&rig, &mut stage, "Name", "Changed");
        if left_by == "Escape" {
            rig.press(&mut stage, "escape");
        } else {
            rig.click(&mut stage, "Button", "Cancel");
        }
        assert!(!has(&mut stage, "Dialog", SETTINGS), "{left_by}");
        assert_eq!(rig.connections()[0].name, "Alpha", "{left_by}");
    }
}

#[test]
fn the_project_and_the_hosts_are_shown_and_are_no_fields() {
    covers!(UI: "CON-060");
    let (_rig, mut stage) = alpha(false);
    for said in [
        "Project: demo-project",
        "Hosts: Google's service hosts (googleapis.com)",
        "The project and the hosts are fixed when a connection is created",
    ] {
        assert!(in_dialog(&mut stage, said), "{said}");
    }
    let tree = stage.tree();
    let fields = tree.nodes.iter().filter(|it| it.role.ends_with("Input"));
    let named: Vec<&str> = fields.map(|it| it.name.as_str()).collect();
    assert!(named.contains(&"Name"), "{named:?}");
    for fixed in ["Project", "Hosts"] {
        assert!(!named.iter().any(|it| it.contains(fixed)), "{named:?}");
    }
}

#[test]
fn the_fields_wait_while_the_settings_are_saved_and_say_so() {
    covers!(UI: "UX-160");
    let (rig, mut stage) = alpha(false);
    fill(&rig, &mut stage, "Name", "Alpha prime");
    let save = stage.node("Button", "Save");
    stage.click(&save);
    // The engine has not run yet.
    for field in ["Name", "Default database", "Request concurrency"] {
        let shown = stage.node("TextInput", field);
        assert!(shown.disabled, "{shown}");
        let why = "Wait until the settings are saved.";
        assert!(shown.description.contains(why), "{shown}");
    }
    rig.settle(&mut stage);
    assert_says(&mut stage, "The settings of Alpha prime were saved.");
}

/// A name, a database or a group that hides something or is too long is refused with the reason,
/// and never saved as something else than was typed (SEC-128).
#[test]
fn a_typed_name_that_hides_something_or_is_too_long_says_why_it_is_refused() {
    covers!(UI: "SEC-128");
    let rig = Rig::open();
    rig.add_token("Gamma");
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    let before = serde_json::to_value(rig.connections()).unwrap();
    let long = "n".repeat(201);
    let marks = format!("a{}", "\u{301}".repeat(9));
    let cases = [
        (
            marks.as_str(),
            "holds a letter with more than 8 accents or other marks on it",
        ),
        (
            "a\u{200b}b",
            "holds a line break or another character that cannot be seen",
        ),
        (
            "a  b",
            "holds several spaces in a row, or a space that is not an ordinary one",
        ),
        (long.as_str(), "is longer than 200 characters"),
    ];
    offer(&rig, &mut stage, "Gamma", "Settings");
    for (field, what, taken) in [
        ("Name", "the name", "Gamma"),
        ("Default database", "the database", "(default)"),
    ] {
        for (typed, why) in cases {
            fill(&rig, &mut stage, field, typed);
            rig.click(&mut stage, "Button", "Save");
            assert_eq!(focused(&mut stage), field);
            let node = stage.node("TextInput", field);
            assert!(node.invalid, "{node}");
            let reason = format!("{what} {why}, so nothing was saved.");
            assert!(node.description.contains(&reason), "{node}");
        }
        fill(&rig, &mut stage, field, taken);
    }
    rig.press(&mut stage, "escape");
    for (typed, why) in cases {
        offer(&rig, &mut stage, "Gamma", "Move to group…");
        stage.enter(typed);
        rig.press(&mut stage, "enter");
        let said = format!("Nothing was changed: the name of the group {why}.");
        assert_says(&mut stage, &said);
    }
    assert_eq!(serde_json::to_value(rig.connections()).unwrap(), before);
}

/// The settings that are open are of the connection as it is called now (SEC-051).
#[test]
fn the_title_of_open_settings_follows_the_name_of_the_connection() {
    covers!(UI: "SEC-051");
    let (rig, mut stage) = alpha(false);
    assert!(has(&mut stage, "Dialog", SETTINGS));
    changed(&rig, "Alpha", &json!({ "name": "Beta" }));
    rig.settle(&mut stage);
    assert!(has(&mut stage, "Dialog", "Settings of Beta"));
    crate::elsewhere::turned(&rig, "Beta");
    changed(&rig, "Beta", &json!({ "name": "Other" }));
    rig.settle(&mut stage);
    assert!(has(&mut stage, "Dialog", "Settings of Beta"), "no other's");
}
