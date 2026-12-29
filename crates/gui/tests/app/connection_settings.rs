//! The settings of a connection: what is asked before a protection changes, where the user goes on
//! after the answer, and what says which setting was refused.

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
use crate::say::{assert_says, fill, has};

const PROTECTED: &str = "Change how Alpha is protected?";
const SETTINGS: &str = "Settings of Alpha";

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

/// The connection changes while the question is open: the form is there again as it was typed. So it
/// is when the window is asked to close over the question and stays.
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

    let rig = stocked();
    let mut stage = editing(&rig, "ada");
    types(&rig, &mut stage, "name", "Value", "Mine");
    rig.click(&mut stage, "Button", "Home");
    offer(&rig, &mut stage, "Shop, live", "Settings");
    fill(&rig, &mut stage, "Name", "Beta");
    rig.click(&mut stage, "RadioButton", "Staging");
    rig.click(&mut stage, "Button", "Save");
    assert!(in_dialog(&mut stage, "Production to Staging"));
    assert!(!stage.change(|view, window, cx| view.may_close(window, cx)));
    rig.settle(&mut stage);
    assert_says(&mut stage, "Close FireCraft with changes");
    rig.press(&mut stage, "escape");
    assert!(in_dialog(&mut stage, "Production to Staging"));
    assert_eq!(focused(&mut stage), "Cancel");
    rig.press(&mut stage, "escape");
    assert_eq!(stage.node("TextInput", "Name").value, "Beta");
    assert_eq!(focused(&mut stage), "Save");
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
