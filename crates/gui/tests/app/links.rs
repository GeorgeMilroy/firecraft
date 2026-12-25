//! Web addresses in the user's data and in the answers of a server: opened only after a question
//! that shows the whole address, and the one that it shows.

use firecraft_gui::app::AppView;
use firecraft_model::{Category, Error, error_code};
use firecraft_ports::fakes::FakeOpener;
use firecraft_testkit::covers;
use firecraft_testkit::documents::Mood;
use firecraft_testkit::gui::Stage;
use gpui::Modifiers;
use serde_json::json;

use crate::firestore::{DEFAULT, collection, menu_of, select, stocked};
use crate::pictures::{first, pictures};
use crate::querying::{building, condition, run};
use crate::rig::Rig;
use crate::say::{assert_says, has, says};

const ASKS: &str = "Open this address in your browser?";

const PAGE: &str = "https://example.com@example.net/a/long/path?of=a-page&that=is-longer-than-the\
                    -window-is-wide&and=goes-on-and-on-and-on-to-its-very-end#here";

/// A document with a web address, one with a hidden character, and one of another scheme.
fn linked() -> Rig {
    let rig = stocked();
    rig.network.firestore(|firestore| {
        for (id, text) in [
            ("a-page", PAGE),
            ("b-hidden", "https://example.com/\u{202e}gpj.exe"),
            ("c-script", "javascript:alert(1)"),
        ] {
            firestore.put(
                DEFAULT,
                &format!("pages/{id}"),
                json!({"at": {"stringValue": text}}),
            );
        }
    });
    rig
}

fn opened(rig: &Rig) -> Vec<String> {
    let opened = rig.opener.opened();
    opened.iter().map(ToString::to_string).collect()
}

fn focused(stage: &mut Stage<AppView>) -> String {
    let tree = stage.tree();
    let node = tree.focused().map(|node| node.name.clone());
    node.unwrap_or_default()
}

fn pages(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(first());
    collection(rig, &mut stage, "pages");
    stage
}

#[test]
fn an_address_is_opened_after_a_question_that_shows_all_of_it() {
    covers!(UI: "SEC-032");
    let rig = linked();
    let mut stage = pages(&rig);
    menu_of(&rig, &mut stage, "GridCell", "https://example.com@");
    rig.click(&mut stage, "MenuItem", "Open the web address…");
    assert!(has(&mut stage, "Dialog", ASKS));
    assert_says(&mut stage, PAGE);
    assert_says(&mut stage, "It leads to example.net");
    assert_eq!(focused(&mut stage), "Cancel");
    pictures(&rig, &mut stage, "open-address", false);
    rig.adapt(&mut stage, first());
    rig.press(&mut stage, "escape");
    assert!(!has(&mut stage, "Dialog", ASKS));
    assert_eq!(opened(&rig), Vec::<String>::new(), "nothing by itself");

    menu_of(&rig, &mut stage, "GridCell", "https://example.com@");
    rig.click(&mut stage, "MenuItem", "Open the web address…");
    rig.click(&mut stage, "Button", "Open in the browser");
    assert_eq!(opened(&rig), [PAGE]);
    assert!(!has(&mut stage, "Dialog", ASKS));
}

#[test]
fn what_is_no_plain_address_is_never_offered() {
    covers!(UI: "SEC-032");
    let rig = linked();
    let mut stage = pages(&rig);
    for text in ["https://example.com/", "javascript:"] {
        menu_of(&rig, &mut stage, "GridCell", text);
        assert!(has(&mut stage, "MenuItem", "Copy the value"), "{text}");
        assert!(
            !has(&mut stage, "MenuItem", "Open the web address…"),
            "{text}"
        );
        rig.press(&mut stage, "escape");
    }
}

#[test]
fn the_details_and_the_tree_lead_to_an_address_too() {
    covers!(UI: "SEC-032");
    let rig = linked();
    let mut stage = pages(&rig);
    select(&rig, &mut stage, "a-page", Modifiers::none());
    if !has(&mut stage, "Button", "Close details") {
        rig.click(&mut stage, "Button", "Details");
    }
    rig.click(&mut stage, "Button", "Open the web address in at…");
    assert_says(&mut stage, PAGE);
    rig.click(&mut stage, "Button", "Cancel");
    assert_eq!(opened(&rig), Vec::<String>::new());
}

#[test]
fn a_browser_that_does_not_open_is_said_without_the_address() {
    covers!(UI: "SEC-032");
    let rig = linked();
    let mut stage = pages(&rig);
    menu_of(&rig, &mut stage, "GridCell", "https://example.com@");
    rig.click(&mut stage, "MenuItem", "Open the web address…");
    let refused = Error::new(Category::Internal, error_code!("system.open_failed"));
    rig.opener.faults().fail_next(FakeOpener::OPEN_URL, refused);
    rig.click(&mut stage, "Button", "Open in the browser");
    assert_says(&mut stage, "system.open_failed");
    assert!(!says(&mut stage, "a-long"));
    assert_eq!(opened(&rig), Vec::<String>::new());
}

#[test]
fn a_link_in_the_answer_of_the_server_is_asked_about_as_any_other() {
    covers!(UI: "FS-051", "SEC-032");
    let rig = stocked();
    let mut stage = building(&rig);
    condition(&rig, &mut stage, "name", "==", "Ada Example");
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Unindexed);
    run(&rig, &mut stage);
    assert!(says(&mut stage, "requires an index"));
    rig.click(&mut stage, "Button", "Open the address in the answer…");
    assert_says(&mut stage, "It leads to console.firebase.google.com");
    assert_eq!(opened(&rig), Vec::<String>::new());
    rig.click(&mut stage, "Button", "Open in the browser");
    let page = opened(&rig);
    assert!(page.len() == 1 && page[0].starts_with("https://console.firebase.google.com/v1/r/"));
}
