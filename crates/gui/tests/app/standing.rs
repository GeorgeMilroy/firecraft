//! How the connection in front stands, wherever that is said: the banner over its tabs, the status
//! bar, its overview; and what is done to a database in its list, and to its key in the browser.

use std::time::Duration;

use firecraft_engine::commands::connections::{
    AddResource, AddResourceParams, SetReadOnlyMark, SetReadOnlyMarkParams,
};
use firecraft_engine::connections::view::{ConnectionView, ResourceKindName};
use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;

use crate::firestore::{browse, stocked};
use crate::pictures::{first, furnished, pictures};
use crate::rig::{PROJECT, Rig};
use crate::say::{assert_says, fill, has, says};

fn shop(rig: &Rig) -> ConnectionView {
    let mut listed = rig.connections().into_iter();
    listed.find(|view| view.name == "Shop, live").unwrap()
}

/// Whether the database `id` of the shop is marked and whether it was added, as saved.
fn kept(rig: &Rig, id: &str) -> (bool, bool) {
    let shop = shop(rig);
    let one = shop.resources.iter().find(|one| one.name == id);
    one.map_or((false, false), |one| (one.read_only, one.added_by_hand))
}

fn mark(rig: &Rig, id: &str) {
    let params = SetReadOnlyMarkParams {
        connection: shop(rig).id,
        kind: ResourceKindName::FirestoreDatabase,
        name: id.to_owned(),
        read_only: true,
    };
    rig.call::<SetReadOnlyMark>(params).unwrap();
}

/// Opens what can be done to the database `id` from the list of databases.
fn more(rig: &Rig, stage: &mut Stage<AppView>, id: &str) {
    rig.press(stage, "secondary-shift-p");
    fill(rig, stage, "Database ID", id);
    rig.click(stage, "Button", &format!("More for {id}"));
}

#[test]
fn a_database_is_marked_read_only_at_once_and_unmarked_only_when_confirmed() {
    covers!(UI: "SEC-110", "SEC-131");
    let rig = stocked();
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    rig.network.forget_sent();

    more(&rig, &mut stage, "reports");
    rig.click(&mut stage, "MenuItem", "Mark as read-only");
    assert_eq!(kept(&rig, "reports"), (true, false));
    assert_says(&mut stage, "reports is read-only now");

    more(&rig, &mut stage, "reports");
    rig.click(&mut stage, "MenuItem", "Remove the read-only mark…");
    assert!(has(
        &mut stage,
        "Dialog",
        "Remove the read-only mark of reports?"
    ));
    assert_says(&mut stage, "Read-only mark: On to Off");
    pictures(&rig, &mut stage, "database-unmark", true);
    rig.adapt(&mut stage, first());
    // The safe answer has the focus, and leaving changes nothing.
    assert_eq!(stage.tree().focused().unwrap().name, "Cancel");
    rig.press(&mut stage, "escape");
    assert_eq!(kept(&rig, "reports"), (true, false));

    // The same from the tab of the database.
    rig.press(&mut stage, "secondary-shift-p");
    let row = stage.tree().starting("Button", "reports, ");
    stage.click(&row);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Remove the read-only mark…");
    rig.click(&mut stage, "Button", "Remove the mark");
    assert_eq!(kept(&rig, "reports"), (false, false));
    assert_says(&mut stage, "reports has no read-only mark any more.");
    assert!(has(&mut stage, "Button", "Mark as read-only"));
}

#[test]
fn what_succeeded_is_said_where_and_as_long_as_the_settings_say() {
    covers!(UI: "UX-353");
    let rig = stocked();
    rig.set("interface.toast_position", "top_left");
    rig.set("interface.toast_seconds", 30);
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    let said = "reports is read-only now";
    more(&rig, &mut stage, "reports");
    rig.click(&mut stage, "MenuItem", "Mark as read-only");
    stage.advance(Duration::from_secs(20));
    let tree = stage.tree();
    let toast = tree.nodes.iter().find(|node| node.name.contains(said));
    let bounds = toast.and_then(|node| node.bounds).expect("it stays");
    assert!(bounds[0] < 640.0 && bounds[1] < 400.0, "{bounds:?}");
    stage.advance(Duration::from_secs(12));
    assert!(!says(&mut stage, said));

    // Turned off, only what failed is said.
    rig.set("interface.success_toasts", false);
    more(&rig, &mut stage, "(default)");
    rig.click(&mut stage, "MenuItem", "Mark as read-only");
    assert_eq!(kept(&rig, "(default)"), (true, false));
    assert!(!says(&mut stage, "(default) is read-only now"));
}

#[test]
fn a_database_added_by_hand_is_taken_off_the_list_and_asks_when_it_is_marked() {
    covers!(UI: "CON-042", "CON-104");
    let rig = stocked();
    for id in ["archive-x", "archive-y"] {
        let params = AddResourceParams {
            connection: shop(&rig).id,
            kind: ResourceKindName::FirestoreDatabase,
            name: id.to_owned(),
        };
        rig.call::<AddResource>(params).unwrap();
    }
    mark(&rig, "archive-y");
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    // Only what was added by hand can be taken off.
    more(&rig, &mut stage, "reports");
    assert!(!has(&mut stage, "MenuItem", "Take off the list"));
    rig.press(&mut stage, "escape");

    more(&rig, &mut stage, "archive-x");
    rig.click(&mut stage, "MenuItem", "Take off the list");
    assert_eq!(kept(&rig, "archive-x"), (false, false));
    assert!(!has(&mut stage, "Dialog", "Take archive-x off the list?"));

    more(&rig, &mut stage, "archive-y");
    rig.click(&mut stage, "MenuItem", "Take off the list");
    assert_eq!(kept(&rig, "archive-y"), (true, true), "it asks first");
    assert_says(&mut stage, "Its read-only mark goes with it");
    rig.click(&mut stage, "Button", "Take off the list");
    assert_eq!(kept(&rig, "archive-y"), (false, false));
    rig.press(&mut stage, "secondary-shift-p");
    let tree = stage.tree();
    let listed: Vec<&str> = tree.all("Button").map(|node| node.name.as_str()).collect();
    assert!(listed.iter().any(|name| name.starts_with("reports, ")));
    assert!(
        !listed.iter().any(|name| name.contains("archive-")),
        "{listed:?}"
    );
}

#[test]
fn a_project_without_a_database_says_so_and_offers_the_page_and_another_listing() {
    covers!(UI: "CON-115", "CON-111");
    // The project answers with an empty list.
    let rig = furnished();
    let opened = rig.browser.opened().len();
    let mut stage = rig.mount(first());
    browse(&rig, &mut stage, "Shop, live");
    rig.press(&mut stage, "secondary-shift-p");
    assert_says(&mut stage, "The project has no Firestore database yet.");
    let page = format!("https://console.firebase.google.com/project/{PROJECT}/firestore");
    assert_says(&mut stage, &page);
    pictures(&rig, &mut stage, "databases-none", true);
    rig.adapt(&mut stage, first());
    // A tab of it says the same, with what to do.
    rig.press(&mut stage, "enter");
    if has(&mut stage, "Dialog", "Databases") {
        rig.click(&mut stage, "Button", "Open");
    }
    assert!(has(&mut stage, "Heading", "No Firestore database"));
    pictures(&rig, &mut stage, "database-none", false);
    rig.adapt(&mut stage, first());
    rig.click(&mut stage, "Button", "Copy the address");
    assert!(stage.clipboard().unwrap().starts_with(&page));
    assert_eq!(rig.browser.opened().len(), opened, "nothing is opened");

    // Once there is one, listing again shows it.
    rig.network.firestore(crate::firestore::shop);
    rig.click(&mut stage, "Button", "List the databases again");
    assert!(!has(&mut stage, "Heading", "No Firestore database"));
}
