//! Counts, sums and averages of a query on several targets, each calculated on its own.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::documents::Mood;
use firecraft_testkit::gui::Stage;
use serde_json::json;

use crate::firestore::DEFAULT;
use crate::library::older;
use crate::pictures::pictures;
use crate::querying::{building, choose, last, types};
use crate::rig::{Rig, window};
use crate::say::{assert_says, has, says};
use crate::several::{LIVE, LOCAL, asks_where, confirm, peopled, result};

/// What is said of the totals of `target`.
fn totals_of(stage: &mut Stage<AppView>, target: &str) -> String {
    let tree = stage.tree();
    let name = format!("Totals of {target} / users");
    let group = tree.get("Group", &name).clone();
    let told = tree.all("Status").chain(tree.all("Label"));
    let inside = told.filter(|it| tree.is_inside(it, &group));
    let said: Vec<String> = inside.map(|it| it.name.clone()).collect();
    said.join(" ")
}

fn asks(rig: &Rig, stage: &mut Stage<AppView>, offer: &str) {
    rig.click(stage, "Button", "Actions for the result");
    rig.click(stage, "MenuItem", offer);
}

#[test]
fn the_documents_of_each_target_are_counted_on_demand() {
    covers!(UI: "FS-010", "FS-211", "SEC-061");
    let rig = peopled();
    let odd = json!({"x": {"laterValue": 1}});
    rig.network
        .firestore(|firestore| firestore.put(DEFAULT, "users/odd", odd));
    let mut stage = building(&rig);
    asks_where(&rig, &mut stage);
    rig.click(&mut stage, "CheckBox", LOCAL);
    confirm(&rig, &mut stage);
    rig.network.forget_sent();
    // The lines of the targets, where the counts stand, are unfolded for them.
    rig.click(&mut stage, "Button", "Targets");
    rig.click(&mut stage, "Button", "Actions for the result");
    assert!(!has(
        &mut stage,
        "MenuItem",
        "Calculate the totals of each target"
    ));
    rig.click(&mut stage, "MenuItem", "Count the documents of each target");
    assert_eq!(rig.network.sent().len(), 2);
    let live = totals_of(&mut stage, LIVE);
    assert!(live.starts_with("Count 8"), "{live}");
    assert!(live.contains("With the documents that cannot be read here"));
    let local = totals_of(&mut stage, LOCAL);
    assert!(local.starts_with("Count 2"), "{local}");
    assert!(!local.contains("cannot be read"), "{local}");
    asks(&rig, &mut stage, "Hide the totals");
    assert!(!says(&mut stage, "Count"));
}

#[test]
fn the_totals_of_the_query_are_calculated_for_each_target() {
    covers!(UI: "FS-047", "FS-211");
    let rig = peopled();
    let mut stage = building(&rig);
    older(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Add total");
    rig.click(&mut stage, "Button", "Add total");
    choose(&rig, &mut stage, "Calculate", "Sum of");
    let field = last(&mut stage, "TextInput", "Field to calculate");
    stage.click(&field);
    types(&rig, &mut stage, "age");
    asks_where(&rig, &mut stage);
    rig.click(&mut stage, "CheckBox", LOCAL);
    confirm(&rig, &mut stage);
    asks(&rig, &mut stage, "Calculate the totals of each target");
    let live = totals_of(&mut stage, LIVE);
    assert!(live.starts_with("Count 3, Sum of age 140"), "{live}");
    let local = totals_of(&mut stage, LOCAL);
    assert!(local.starts_with("Count 2, Sum of age 134"), "{local}");
    pictures(&rig, &mut stage, "targets-totals", false);
    // They are of what is shown, and go when it is read anew.
    rig.click(&mut stage, "Button", "Refresh");
    assert!(!says(&mut stage, "Sum of age"));
}

#[test]
fn a_target_whose_totals_are_refused_says_so_and_is_asked_again_alone() {
    covers!(UI: "FS-047", "FS-211", "UX-161");
    let rig = peopled();
    let mut stage = result(&rig);
    rig.network
        .emulated(|firestore| firestore.mood = Mood::Refuses);
    asks(&rig, &mut stage, "Count the documents of each target");
    assert!(totals_of(&mut stage, LIVE).starts_with("Count 3"));
    assert_says(&mut stage, "The totals were not calculated.");
    rig.network
        .emulated(|firestore| firestore.mood = Mood::Answers);
    rig.network.forget_sent();
    // The lines of the targets scroll in a lower window.
    rig.adapt(&mut stage, window(1280.0, 1400.0));
    rig.click(&mut stage, "Button", "Try again");
    assert_eq!(rig.network.sent().len(), 1);
    assert!(totals_of(&mut stage, LOCAL).starts_with("Count 2"));
}
