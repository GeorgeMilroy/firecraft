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

use crate::below::{expand, on};
use crate::firestore::{DEFAULT, collection, menu_of, select, stocked};
use crate::library::older;
use crate::pictures::{first, pictures};
use crate::querying::{building, condition, run};
use crate::rig::{Rig, window};
use crate::say::{assert_says, has, says};
use crate::several::{LOCAL, asks_where, confirm, peopled, result};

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
    // Where it leads is read first, however long the address is.
    let top = |stage: &mut Stage<AppView>, text: &str| {
        let tree = stage.tree();
        let node = tree.starting("Label", text);
        node.bounds.expect("it is drawn")[1]
    };
    let host = top(&mut stage, "It leads to");
    assert!(host < top(&mut stage, "https://example.com@example.net/a/long"));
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

/// In the tree a value of a document asks the same, and so does one of a document below it.
#[test]
fn an_address_in_the_tree_is_opened_after_the_same_question() {
    covers!(UI: "SEC-032", "UX-211");
    let rig = linked();
    let long = format!("https://example.com/{}", "long".repeat(2_000));
    rig.network.firestore(|firestore| {
        let fields = json!({
            "deep": {"mapValue": {"fields": {"link": {"stringValue": "http://example.org/below"}}}},
            "long": {"stringValue": long},
        });
        firestore.put(DEFAULT, "pages/a-page/more/x", fields);
    });
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(&rig, &mut stage, "pages");
    rig.click(&mut stage, "RadioButton", "Tree");
    expand(&rig, &mut stage, "a-page");
    for (shown, whole) in [
        ("https://example.com@", PAGE),
        ("http://example.org/below", "http://example.org/below"),
    ] {
        menu_of(&rig, &mut stage, "GridCell", shown);
        rig.click(&mut stage, "MenuItem", "Open the web address…");
        assert!(has(&mut stage, "Dialog", ASKS));
        assert_says(&mut stage, whole);
        rig.click(&mut stage, "Button", "Cancel");
    }
    assert_eq!(opened(&rig), Vec::<String>::new(), "nothing by itself");
    menu_of(&rig, &mut stage, "GridCell", "http://example.org/below");
    rig.click(&mut stage, "MenuItem", "Open the web address…");
    rig.click(&mut stage, "Button", "Open in the browser");
    assert_eq!(opened(&rig), ["http://example.org/below"]);
    menu_of(&rig, &mut stage, "GridCell", "https://example.com/long");
    let offer = stage.node("MenuItem", "Open the web address…");
    let why = "longer than 4,096 characters";
    assert!(
        offer.disabled && offer.description.contains(why),
        "{offer:?}"
    );
    rig.press(&mut stage, "escape");
    // One of another scheme or with a hidden character is not offered.
    for (id, shown) in [
        ("c-script", "javascript:"),
        ("b-hidden", "https://example.com/"),
    ] {
        on(&rig, &mut stage, "a-page", "left");
        on(&rig, &mut stage, id, "right");
        menu_of(&rig, &mut stage, "GridCell", shown);
        assert!(has(&mut stage, "MenuItem", "Copy the value"), "{shown}");
        assert!(!has(&mut stage, "MenuItem", "Open the web address…"));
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
    assert!(is_whole(&opened(&rig)));
}

/// An address that nobody reads to its end is named, and why it is not opened.
#[test]
fn a_link_of_the_server_that_is_too_long_says_why_it_is_not_opened() {
    covers!(UI: "SEC-032", "FS-051");
    let rig = stocked();
    let mut stage = building(&rig);
    condition(&rig, &mut stage, "name", "==", "Ada Example");
    rig.network
        .firestore(|firestore| firestore.mood = Mood::UnindexedAtLength);
    run(&rig, &mut stage);
    let button = stage.node("Button", "Open the address in the answer…");
    let why = "longer than 4,096 characters";
    assert!(
        button.disabled && button.description.contains(why),
        "{button:?}"
    );
}

/// Whether the page of the index was opened, to the last sign of its long address.
fn is_whole(opened: &[String]) -> bool {
    let begins = "https://console.firebase.google.com/v1/r/";
    let is_whole =
        |page: &String| page.starts_with(begins) && page.ends_with("-the-end") && page.len() > 350;
    matches!(opened, [one] if is_whole(one))
}

#[test]
fn a_target_of_several_offers_the_link_of_its_refusal_too() {
    covers!(UI: "FS-051", "FS-211", "SEC-032");
    let rig = peopled();
    let mut stage = building(&rig);
    older(&rig, &mut stage);
    asks_where(&rig, &mut stage);
    rig.click(&mut stage, "CheckBox", LOCAL);
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Unindexed);
    confirm(&rig, &mut stage);
    if !has(&mut stage, "Button", "Open the address in the answer…") {
        rig.click(&mut stage, "Button", "Targets");
    }
    rig.click(&mut stage, "Button", "Open the address in the answer…");
    rig.click(&mut stage, "Button", "Open in the browser");
    assert!(is_whole(&opened(&rig)), "{:?}", opened(&rig));
}

/// So does one that was read before and keeps its rows when it is refused.
#[test]
fn a_target_that_keeps_its_rows_offers_the_link_of_its_refusal() {
    covers!(UI: "FS-051", "FS-211", "SEC-032");
    let rig = peopled();
    let mut stage = result(&rig);
    rig.network
        .firestore(|firestore| firestore.mood = Mood::Unindexed);
    rig.click(&mut stage, "Button", "Refresh");
    assert_says(&mut stage, "This target was not read again");
    assert_says(&mut stage, "documents loaded, not read again");
    rig.click(&mut stage, "Button", "Open the address in the answer…");
    rig.click(&mut stage, "Button", "Open in the browser");
    assert!(is_whole(&opened(&rig)), "{:?}", opened(&rig));
}

#[test]
fn an_address_that_is_too_long_to_be_read_is_not_offered_and_says_why() {
    covers!(UI: "SEC-032");
    let rig = linked();
    let long = format!("https://example.com/{}", "long".repeat(200_000));
    rig.network.firestore(|firestore| {
        firestore.put(
            DEFAULT,
            "pages/d-long",
            json!({"at": {"stringValue": long}}),
        );
    });
    let mut stage = pages(&rig);
    let why = "longer than 4,096 characters";
    menu_of(&rig, &mut stage, "GridCell", "https://example.com/long");
    let offer = stage.node("MenuItem", "Open the web address…");
    assert!(
        offer.disabled && offer.description.contains(why),
        "{offer:?}"
    );
    rig.press(&mut stage, "escape");
    select(&rig, &mut stage, "d-long", Modifiers::none());
    if !has(&mut stage, "Button", "Close details") {
        rig.click(&mut stage, "Button", "Details");
    }
    let button = stage.node("Button", "Open the web address in at…");
    assert!(
        button.disabled && button.description.contains(why),
        "{button:?}"
    );
}
