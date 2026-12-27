//! Home: the connections, their groups and their credentials.

use std::time::Duration;

use super::*;

/// Opens the menu of what is named `of` and chooses `entry` in it.
fn menu(of: &'static str, entry: &'static str) -> impl Fn(&mut Walk) {
    move |w| {
        w.tab_to("Button", &format!("Actions for {of}"));
        w.menu("enter", entry);
    }
}

/// How many connections named `name` are listed.
fn listed(w: &mut Walk, name: &str) -> usize {
    let menu = format!("Actions for {name}");
    let tree = w.stage.tree();
    tree.all("Button").filter(|it| it.name == menu).count()
}

/// Whether the connection `one` is listed before `other`.
fn is_before(w: &mut Walk, one: &str, other: &str) -> bool {
    let tree = w.stage.tree();
    let at = |name: &str| {
        let menu = format!("Actions for {name}");
        tree.nodes.iter().position(|it| it.name == menu)
    };
    at(one) < at(other)
}

#[test]
fn the_connections_of_home() {
    covers!(UI: "PRD-010", "UX-121", "UX-364", "CON-060", "CON-061", "CON-062");
    let rig = stocked();
    let mut walk = Walk::begin(&rig, "home");
    let w = &mut walk;
    let has = |role: &'static str, name: &'static str| move |w: &mut Walk| w.has(role, name);
    // One of an emulator, which is asked whether it runs; a project is asked nothing.
    w.does(
        "Action::OpenConnection",
        |w| {
            w.tab_to("Button", "On this machine, ");
            w.press("enter");
        },
        |w| w.stage.tree().all("Tab").count() == 1,
    );
    w.does(
        "Action::GroupSwitcher",
        |w| {
            w.button("On this machine");
            w.tab_to("RadioButton", "Your groups");
            w.press("right");
        },
        |w| {
            let tree = w.stage.tree();
            let by = tree.find("RadioButton", "Credential");
            by.is_some_and(|it| it.toggled.as_deref() == Some("True"))
        },
    );
    w.press("escape");
    w.does(
        "Action::GoHome",
        |w| w.palette("Home"),
        has("Heading", "Projects"),
    );
    // From the tab stop before it, so that Escape gives the focus back to the same button.
    let settings = |w: &mut Walk| w.tab_to("Button", "Actions for Shop, live");
    settings(w);
    w.asks(
        "Action::ConnectionSettings",
        menu("Shop, live", "Settings"),
        |w| {
            w.types("Store");
            w.button("Save");
        },
        has("Button", "Actions for Store"),
    );
    w.does(
        "Action::DuplicateConnection",
        menu("Analytics", "Duplicate"),
        |w| listed(w, "Analytics") == 2,
    );
    // With keys alone on the row, as its menu does it too.
    w.does(
        "Action::Move",
        |w| {
            w.tab_to("Button", "Store, project ");
            w.press("alt-down");
        },
        |w| is_before(w, "Shop, staging", "Store"),
    );
    w.tab_to("Button", "Actions for Store");
    w.asks(
        "Action::MoveToGroup",
        menu("Store", "Move to group…"),
        |w| {
            w.types("Mine");
            w.press("enter");
        },
        has("Heading", "Mine"),
    );
    w.tab_to("Button", "Actions for the group Mine");
    w.asks(
        "Action::RenameGroup",
        menu("the group Mine", "Rename group"),
        |w| {
            w.types("Ours");
            w.press("enter");
        },
        has("Heading", "Ours"),
    );
    w.does(
        "Action::RemoveGroup",
        menu("the group Ours", "Remove group"),
        |w| !w.has("Heading", "Ours"),
    );
    w.tab_to("Button", "Actions for On this machine");
    w.asks(
        "Action::RemoveConnection",
        menu("On this machine", "Remove"),
        |w| w.button("Remove connection"),
        |w| listed(w, "On this machine") == 0,
    );
    let key = "Remove key and its connections";
    w.tab_to("Button", "Actions for Analytics");
    w.asks(
        "Action::RemoveCredential",
        menu("Analytics", key),
        |w| w.button("Remove key and its connections"),
        |w| listed(w, "Analytics") == 0,
    );
    // Only a test that is made now can say this time.
    w.rig.clock.advance(Duration::from_secs(120));
    let now = told_of("Last tested 2025-12-19 00:02 UTC");
    w.does(
        "Action::TestConnection",
        menu("Store", "Test connection"),
        now,
    );
    walk.end();
}
