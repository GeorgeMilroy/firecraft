//! What the headers of the table do: sorting on the server, and the layout of the columns.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;

use crate::firestore::{collection, ids, menu_of, stocked};
use crate::pictures::{first, pictures};
use crate::querying::as_json;
use crate::rig::Rig;
use crate::say::{assert_says, has};

fn sent(rig: &Rig) -> usize {
    rig.network.sent().len()
}

fn items(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    tree.all("MenuItem").map(|one| one.name.clone()).collect()
}

#[test]
fn a_header_offers_the_order_of_the_server_and_says_what_it_does() {
    covers!(UI: "UX-103");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    let before = sent(&rig);
    // More may exist, so that a click sorts nothing without saying so.
    let header = stage.tree().starting("ColumnHeader", "number");
    stage.click(&header);
    rig.settle(&mut stage);
    let offered = items(&mut stage);
    assert_eq!(offered[0], "Sort loaded rows only, rising");
    let server = stage.node("MenuItem", "Sort on the server");
    for part in ["runs it", "first page is read again", "index"] {
        assert!(server.description.contains(part), "{}", server.description);
    }
    pictures(&rig, &mut stage, "sort-menu", true);
    assert_eq!(sent(&rig), before);
    rig.click(&mut stage, "MenuItem", "Sort on the server");
    rig.click(&mut stage, "MenuItem", "Falling");
    assert_eq!(sent(&rig), before.saturating_add(1));
    assert_eq!(ids(&mut stage)[0], "0129");
    assert_says(&mut stage, "Sorted by the server");
    // The order is in the query that is in view.
    assert!(has(&mut stage, "Button", "Run"));
    assert_says(
        &mut stage,
        "Documents without the field number are not returned.",
    );
    pictures(&rig, &mut stage, "sort-on-the-server", false);
}

#[test]
fn an_order_the_query_cannot_take_says_why() {
    covers!(UI: "UX-103", "FS-050");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "orders");
    rig.click(&mut stage, "Button", "Query");
    as_json(&rig, &mut stage);
    let text = stage.node("MultilineTextInput", "Query as JSON");
    stage.click(&text);
    stage.press("secondary-a");
    stage.enter("{ \"from\": ");
    rig.settle(&mut stage);
    menu_of(&rig, &mut stage, "ColumnHeader", "number");
    let server = stage.node("MenuItem", "Sort on the server");
    assert!(server.description.contains("Finish it or clear it"));
    assert!(server.disabled);
    rig.press(&mut stage, "escape");
    let text = stage.node("MultilineTextInput", "Query as JSON");
    assert_eq!(text.value, "{ \"from\": ");
}
