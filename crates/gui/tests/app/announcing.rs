//! What is told to somebody who cannot see it: what arrived, and how much there is.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use firecraft_testkit::gui::tree::Node;

use crate::firestore::{collection, menu_of, stocked};
use crate::pictures::first;
use crate::querying::{building, condition, run};
use crate::rig::window;
use crate::several::{LOCAL, asks_where, confirm, peopled};

/// What is announced, in the order it stands on the screen.
fn announced(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    let politely = |node: &&Node| node.live.as_deref() == Some("Polite");
    let all = tree.nodes.iter().filter(politely);
    all.map(|node| node.name.clone()).collect()
}

fn described(stage: &mut Stage<AppView>, role: &str) -> String {
    let tree = stage.tree();
    let mut all = tree.all(role);
    all.next().expect("a table").description.clone()
}

#[test]
fn what_was_loaded_is_announced_and_again_after_a_refresh() {
    covers!(UI: "UX-127", "UX-128");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    let first = "50 documents loaded, more may exist";
    assert_eq!(announced(&mut stage), [first]);
    assert_eq!(described(&mut stage, "Grid"), first);

    // While it is read nothing says that it was: the same number is news once more after that.
    rig.network.gate.hold();
    let refresh = stage.node("Button", "Refresh");
    stage.click(&refresh);
    stage.settle();
    assert!(!announced(&mut stage).iter().any(|it| it.contains("loaded")));
    rig.network.gate.release();
    rig.settle(&mut stage);
    assert_eq!(announced(&mut stage), [first]);

    rig.click(&mut stage, "Button", "Load more");
    let second = "100 documents loaded, more may exist";
    assert_eq!(announced(&mut stage), [second]);
    assert_eq!(described(&mut stage, "Grid"), second);
    rig.click(&mut stage, "Button", "Load more");
    assert_eq!(announced(&mut stage), ["130 documents, all loaded"]);
}

#[test]
fn a_count_is_announced_and_describes_the_table_and_the_tree() {
    covers!(UI: "UX-127", "UX-128", "FS-010");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    rig.click(&mut stage, "Button", "Actions for orders");
    rig.click(&mut stage, "MenuItem", "Count the documents");
    let loaded = "50 documents loaded, more may exist";
    assert_eq!(announced(&mut stage), ["Count 130", loaded]);
    let whole = format!("{loaded}. Counted by the server: 130");
    assert_eq!(described(&mut stage, "Grid"), whole);
    rig.click(&mut stage, "RadioButton", "Tree");
    assert_eq!(described(&mut stage, "TreeGrid"), whole);
    rig.click(&mut stage, "Button", "Hide the totals");
    assert_eq!(described(&mut stage, "TreeGrid"), loaded);
}

#[test]
fn a_count_from_the_navigator_describes_the_collection_and_no_query() {
    covers!(UI: "UX-128", "FS-010");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    menu_of(&rig, &mut stage, "TreeItem", "users");
    rig.click(&mut stage, "MenuItem", "Count the documents");
    let counted = "Counted by the server: ";
    assert!(described(&mut stage, "Grid").contains(counted));
    // The query brings some of them, of which nobody counted how many there are.
    let mut stage = building(&rig);
    menu_of(&rig, &mut stage, "TreeItem", "users");
    rig.click(&mut stage, "MenuItem", "Count the documents");
    condition(&rig, &mut stage, "name", "==", "Ada Example");
    run(&rig, &mut stage);
    assert!(!described(&mut stage, "Grid").contains(counted));
}

#[test]
fn cards_describe_themselves_as_the_table_does() {
    covers!(UI: "UX-128");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    rig.adapt(&mut stage, window(360.0, 640.0));
    let tree = stage.tree();
    let name = "Documents of orders";
    let cards = tree.get("List", name);
    assert_eq!(cards.description, "50 documents loaded, more may exist");
}

#[test]
fn a_result_of_several_targets_is_announced_once_and_not_for_each_target() {
    covers!(UI: "UX-127", "UX-128", "FS-211");
    let rig = peopled();
    let mut stage = building(&rig);
    asks_where(&rig, &mut stage);
    rig.click(&mut stage, "CheckBox", LOCAL);
    confirm(&rig, &mut stage);
    let said = announced(&mut stage);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains("documents loaded, all there are"),
        "{said:?}"
    );
    rig.click(&mut stage, "Button", "Targets");
    rig.click(&mut stage, "Button", "Actions for the result");
    rig.click(&mut stage, "MenuItem", "Count the documents of each target");
    let said = announced(&mut stage);
    assert_eq!(said.len(), 2, "{said:?}");
    assert_eq!(said[1], "Totals of 2 targets calculated");
    assert!(described(&mut stage, "Grid").contains("Counted by the server: "));
}
