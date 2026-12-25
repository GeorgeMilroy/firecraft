//! The columns of what is known about a document besides its fields: hidden until the user asks
//! for them, in the table of a collection and in that of several targets.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use gpui::Modifiers;
use serde_json::Value;

use crate::columns::{of_header, wide};
use crate::firestore::{collection, ids, menu_of, select, stocked};
use crate::menus::palette_offers;
use crate::pictures::pictures;
use crate::rig::Rig;
use crate::say::{assert_says, fill, has, says};
use crate::several::{peopled, result};

const ALL: [&str; 5] = [
    "Created",
    "Last changed",
    "Full path",
    "Read",
    "Size in bytes (estimate)",
];

/// Shows the columns `names` in the list of all columns.
fn shows(rig: &Rig, stage: &mut Stage<AppView>, names: &[&str]) {
    rig.click(stage, "Button", "Columns");
    for name in names {
        // The list scrolls: a name typed brings its column into view.
        if has(stage, "SearchInput", "Find a column") {
            fill(rig, stage, "Find a column", name);
        }
        rig.click(stage, "CheckBox", name);
    }
    rig.press(stage, "escape");
}

/// Hides the wide columns of the fields, so that there is room.
fn makes_room(rig: &Rig, stage: &mut Stage<AppView>) {
    for name in [
        "active", "address", "joined", "name", "note", "score", "tags", "team",
    ] {
        if has(stage, "ColumnHeader", name) {
            of_header(rig, stage, name, "Hide the column");
        }
    }
}

#[test]
fn metadata_is_offered_hidden_and_shown_when_it_is_asked_for() {
    covers!(UI: "UX-203", "FS-203", "UX-101", "FS-011");
    let rig = stocked();
    let mut stage = rig.mount(wide());
    collection(&rig, &mut stage, "users");
    for name in ALL {
        assert!(!has(&mut stage, "ColumnHeader", name), "{name}");
    }
    assert!(!says(&mut stage, "hidden"), "nobody hid them");
    rig.network.forget_sent();
    makes_room(&rig, &mut stage);
    shows(&rig, &mut stage, &ALL);
    for name in ALL {
        assert!(has(&mut stage, "ColumnHeader", name), "{name}");
    }
    assert!(has(&mut stage, "GridCell", "users/berto"));
    assert_says(&mut stage, "8 columns hidden");
    assert_eq!(rig.network.sent(), Vec::<String>::new());
    // It is no field, and no field path is offered.
    menu_of(&rig, &mut stage, "ColumnHeader", ALL[2]);
    assert!(!has(&mut stage, "MenuItem", "Copy the field path"));
    rig.press(&mut stage, "escape");
    // Sorted by one, and copied under a name that no field has.
    of_header(&rig, &mut stage, ALL[4], "Sort, falling");
    assert_eq!(ids(&mut stage).last().map(String::as_str), Some("ghost"));
    let server = |stage: &mut Stage<AppView>| {
        menu_of(&rig, stage, "ColumnHeader", ALL[4]);
        let server = stage.node("MenuItem", "Sort on the server");
        assert!(server.disabled && server.description.contains("cannot order"));
        rig.press(stage, "escape");
    };
    server(&mut stage);
    select(&rig, &mut stage, "berto", Modifiers::none());
    menu_of(&rig, &mut stage, "GridCell", "berto");
    rig.click(&mut stage, "MenuItem", "Copy 1 row as");
    rig.click(&mut stage, "MenuItem", "Typed JSON");
    let copied: Value = serde_json::from_str(&stage.clipboard().unwrap()).unwrap();
    assert_eq!(copied[0]["__path__"], "users/berto", "{copied}");
    assert!(copied[0]["__size__"].as_i64().unwrap() > 100, "{copied}");
    // Find looks at what is shown.
    rig.press(&mut stage, "secondary-f");
    stage.enter("users/be");
    rig.settle(&mut stage);
    assert_says(&mut stage, "1 of 1");
}

#[test]
fn a_page_of_a_query_says_when_it_was_read_and_a_listing_does_not_know() {
    covers!(UI: "FS-203", "FS-011", "UX-203");
    let rig = stocked();
    let mut stage = rig.mount(wide());
    collection(&rig, &mut stage, "users");
    makes_room(&rig, &mut stage);
    shows(&rig, &mut stage, &["Read"]);
    let count = |stage: &mut Stage<AppView>, begins: &str| {
        let tree = stage.tree();
        let cells = tree.all("GridCell");
        cells.filter(|it| it.name.starts_with(begins)).count()
    };
    assert_eq!(count(&mut stage, "2026-12-19"), 7);
    assert_eq!(count(&mut stage, "not known"), 0);
    rig.click(&mut stage, "Button", "Actions for users");
    rig.click(&mut stage, "MenuItem", "Show paths without documents");
    assert_eq!(count(&mut stage, "2026-12-19"), 0);
    assert_eq!(count(&mut stage, "not known"), 7);
}

/// What the open menu says of its entry `name`: whether it can be chosen, and what is said to it.
fn entry(stage: &mut Stage<AppView>, name: &str) -> (bool, String) {
    let entry = stage.node("MenuItem", name);
    (!entry.disabled, entry.description.clone())
}

#[test]
fn a_cell_of_them_is_called_by_its_column_and_lacks_no_field() {
    covers!(UI: "UX-203", "UX-107", "UX-028", "FS-211");
    let not_known = "This is not known of the document.";
    for several in [false, true] {
        let rig = peopled();
        let mut stage = if several {
            result(&rig)
        } else {
            let mut stage = rig.mount(wide());
            collection(&rig, &mut stage, "users");
            stage
        };
        rig.adapt(&mut stage, wide());
        makes_room(&rig, &mut stage);
        shows(&rig, &mut stage, &["Full path", "Read"]);
        menu_of(&rig, &mut stage, "GridCell", "users/berto");
        rig.click(&mut stage, "MenuItem", "Expand value");
        assert!(has(&mut stage, "Dialog", "Full path of berto"), "{several}");
        rig.press(&mut stage, "escape");
        // Away from the menu the entry says of which cell it is.
        let of = if several { "users/berto" } else { "berto" };
        let entries = [
            "Expand value",
            "Copy the value",
            "Copy the value as Typed JSON",
        ];
        let entries = entries.map(|entry| format!("Full path of {of}: {entry}"));
        palette_offers(&rig, &mut stage, &entries.into());
        if several {
            continue;
        }
        rig.click(&mut stage, "Button", "Actions for users");
        rig.click(&mut stage, "MenuItem", "Show paths without documents");
        menu_of(&rig, &mut stage, "GridCell", "not known");
        for name in ["Expand value", "Copy the value"] {
            let (usable, said) = entry(&mut stage, name);
            assert!(!usable && said.contains(not_known), "{name}: {said}");
        }
    }
}

#[test]
fn a_result_of_several_targets_has_them_too() {
    covers!(UI: "UX-203", "FS-203", "FS-211");
    let rig = peopled();
    let mut stage = result(&rig);
    makes_room(&rig, &mut stage);
    shows(
        &rig,
        &mut stage,
        &["Full path", "Read", "Size in bytes (estimate)"],
    );
    assert!(has(&mut stage, "GridCell", "users/zoe"));
    assert!(!has(&mut stage, "GridCell", "not known"));
    pictures(&rig, &mut stage, "targets-metadata", false);
}

#[test]
fn pictures_of_metadata() {
    covers!(UI: "UX-046");
    let rig = stocked();
    let mut stage = rig.mount(wide());
    collection(&rig, &mut stage, "users");
    // What is beside the window is not there to be pointed at.
    makes_room(&rig, &mut stage);
    makes_room(&rig, &mut stage);
    shows(&rig, &mut stage, &ALL);
    pictures(&rig, &mut stage, "metadata", false);
}
