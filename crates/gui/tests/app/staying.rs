//! The focus stays where the user is when the control he pressed gives way to the one that ends
//! what it began, and when what is around it changes (UX-121).

use std::time::Duration;

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use serde_json::json;

use crate::firestore::{DEFAULT, browse, collection, stocked};
use crate::pictures::{first, furnished};
use crate::querying::{building, queries};
use crate::rig::Rig;
use crate::say::{has, says};

fn focused(stage: &mut Stage<AppView>) -> String {
    let tree = stage.tree();
    let now = tree.focused().expect("something has the focus");
    now.name.clone()
}

/// Goes on with Tab to the button `name`, and presses it.
fn presses(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    for _ in 0..200 {
        if focused(stage) == name {
            rig.press(stage, "enter");
            return;
        }
        stage.press("tab");
    }
    panic!("Tab does not reach {name}");
}

#[test]
fn the_focus_goes_from_run_to_stop_and_back() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = building(&rig);
    rig.network.gate.hold();
    presses(&rig, &mut stage, "Run");
    assert_eq!(focused(&mut stage), "Stop");
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert_eq!(focused(&mut stage), "Run");
}

#[test]
fn the_focus_goes_from_a_test_to_its_end_and_back() {
    covers!(UI: "UX-121");
    let rig = furnished();
    let mut stage = rig.mount(first());
    rig.open_project(&mut stage, "Shop, live");
    rig.network.gate.hold();
    presses(&rig, &mut stage, "Test again");
    assert_eq!(focused(&mut stage), "Cancel the test");
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert_eq!(focused(&mut stage), "Test again");
}

#[test]
fn the_focus_stays_on_the_ways_of_a_query() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = building(&rig);
    while focused(&mut stage) != "Builder" {
        stage.press("tab");
    }
    for way in ["JSON", "History"] {
        rig.press(&mut stage, "right");
        assert_eq!(focused(&mut stage), way);
    }
    for way in ["JSON", "Builder"] {
        rig.press(&mut stage, "left");
        assert_eq!(focused(&mut stage), way);
    }
}

#[test]
fn the_focus_stays_on_the_sections_of_the_settings() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    rig.press(&mut stage, "secondary-,");
    for section in ["Behavior", "Data"] {
        presses(&rig, &mut stage, section);
        assert_eq!(focused(&mut stage), section);
    }
}

#[test]
fn the_focus_goes_from_finding_emulators_to_its_end_and_back() {
    covers!(UI: "UX-121");
    let rig = Rig::open();
    let mut stage = rig.mount(first());
    // Home offers to look again once it was asked for.
    rig.press(&mut stage, "secondary-k");
    stage.enter(">Find emulators");
    rig.settle(&mut stage);
    rig.press(&mut stage, "enter");
    rig.network.gate.hold();
    presses(&rig, &mut stage, "Find emulators again");
    assert_eq!(focused(&mut stage), "Stop looking");
    Rig::comes(&mut stage, "Stop looking");
    rig.press(&mut stage, "enter");
    assert_eq!(focused(&mut stage), "Find emulators again");
}

#[test]
fn the_focus_goes_from_more_collections_to_their_end() {
    covers!(UI: "UX-121");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        for at in 0..400 {
            firestore.put(DEFAULT, &format!("more{at:04}/one"), json!({}));
        }
    });
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    rig.click(&mut stage, "TreeItem", DEFAULT);
    rig.network.gate.hold();
    // It is the last of what the tab shows, below hundreds of collections.
    while focused(&mut stage) != "Load more" {
        stage.press("shift-tab");
    }
    rig.press(&mut stage, "enter");
    assert_eq!(focused(&mut stage), "Stop");
}

/// The second of two quick presses of Enter, or of a double click, is not one of the button that
/// stops what the first began.
#[test]
fn two_quick_presses_do_not_stop_what_the_first_began() {
    covers!(UI: "UX-121");
    let begin = |name: &str| {
        let rig = furnished();
        let stage = match name {
            "Run" => {
                let rig = stocked();
                let stage = building(&rig);
                return (rig, stage);
            }
            "Find emulators again" => {
                let mut stage = rig.mount(first());
                rig.press(&mut stage, "secondary-k");
                stage.enter(">Find emulators");
                rig.settle(&mut stage);
                rig.press(&mut stage, "enter");
                stage
            }
            _ => {
                let mut stage = rig.mount(first());
                rig.open_project(&mut stage, "Shop, live");
                stage
            }
        };
        (rig, stage)
    };
    let both = [
        ("Run", "Stop"),
        ("Test again", "Cancel the test"),
        ("Find emulators again", "Stop looking"),
    ];
    for (starts, stops) in both {
        for by_key in [true, false] {
            let (rig, mut stage) = begin(starts);
            rig.network.gate.hold();
            if by_key {
                presses(&rig, &mut stage, starts);
                rig.press(&mut stage, "enter");
            } else {
                let at = stage.node("Button", starts);
                stage.click(&at);
                stage.click(&at);
                rig.settle(&mut stage);
            }
            assert!(
                has(&mut stage, "Button", stops),
                "{starts} by key: {by_key}"
            );
            // On purpose, the first press does it.
            stage.advance(Duration::from_millis(600));
            if by_key {
                rig.press(&mut stage, "enter");
            } else {
                // Run has a Stop in the foot as well.
                let tree = stage.tree();
                let stop = tree.all("Button").find(|it| it.name == stops);
                stage.click(&stop.unwrap().clone());
                rig.settle(&mut stage);
            }
            assert!(
                !has(&mut stage, "Button", stops),
                "{stops} by key: {by_key}"
            );
        }
    }
}

/// The same where the one that stops comes beside the other.
#[test]
fn a_double_click_on_load_more_loads_more() {
    covers!(UI: "UX-121");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    let before = queries(&rig);
    rig.network.gate.hold();
    let at = stage.node("Button", "Load more");
    stage.click(&at);
    let stop = stage.node("Button", "Stop");
    stage.click(&stop);
    rig.settle(&mut stage);
    assert!(has(&mut stage, "Button", "Stop"));
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert_eq!(queries(&rig).checked_sub(before), Some(1));
    assert!(!says(&mut stage, "Stopped"));
}
