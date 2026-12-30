//! The details beside a table: their sections, how wide they are, and what they say of a document
//! close to its size limit. Nothing of it is read again.

use firecraft_gui::app::AppView;
use firecraft_ports::PlatformKind;
use firecraft_ports::fakes::FakeFileSink;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use firecraft_testkit::gui::tree::Node;
use firecraft_ui_core::data_views::list::touched;
use serde_json::json;

use crate::changing::act;
use crate::editing::{beside, held, part, select, types};
use crate::firestore::{DEFAULT, collection, menu_of, shop, stocked, tabs};
use crate::pictures::{everywhere, pictures_with_room};
use crate::querying::{building, run};
use crate::rig::{Rig, window};
use crate::say::{assert_says, fill, has, says};

const EDGE: &str = "Width of the details";

/// The segment `name` of the details, which stand at the right of what else has one of that name.
fn segment(stage: &mut Stage<AppView>, name: &str) -> Node {
    let tree = stage.tree();
    let left = |node: &Node| node.bounds.map_or(0.0, |[left, ..]| left);
    tree.all("RadioButton")
        .filter(|node| node.name == name)
        .max_by(|a, b| left(a).total_cmp(&left(b)))
        .cloned()
        .unwrap_or_else(|| panic!("no segment is called {name}"))
}

fn show(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    let segment = segment(stage, name);
    stage.click(&segment);
    rig.settle(stage);
}

/// The pictures of a window that has room for the details.
pub fn drawn(rig: &Rig, stage: &mut Stage<AppView>, name: &str) {
    let mut setups = everywhere();
    setups.retain(|setup| [800.0, 1_280.0].contains(&setup.width));
    pictures_with_room(rig, stage, name, &setups);
}

#[test]
fn a_document_without_fields_is_not_said_to_be_filtered() {
    covers!(UI: "FS-027", "FS-045");
    const NONE: &str = "The document exists and holds no field.";
    const NO_MATCH: &str = "No field matches.";
    const NOT_ASKED: &str = "The document has none of the fields that were asked for.";
    let rig = stocked();
    rig.network
        .firestore(|firestore| firestore.put(DEFAULT, "users/bare", json!({})));
    let mut stage = beside(&rig, "bare");
    assert_says(&mut stage, NONE);
    assert!(!says(&mut stage, NO_MATCH));
    // What is typed into the filter changes nothing of that.
    fill(&rig, &mut stage, "Filter fields and values", "zzz");
    assert_says(&mut stage, NONE);
    // Another one has fields, which the filter holds back.
    select(&rig, &mut stage, "ada");
    assert_says(&mut stage, NO_MATCH);
    assert!(!says(&mut stage, NONE));

    // Of one that was read in part it is not known whether it has others.
    let mut stage = building(&rig);
    rig.click(&mut stage, "Button", "Add field");
    stage.enter("name");
    rig.settle(&mut stage);
    run(&rig, &mut stage);
    // The details are open, as they were left. Of what was read the filter holds back.
    select(&rig, &mut stage, "ada");
    fill(&rig, &mut stage, "Filter fields and values", "zzz");
    assert_says(&mut stage, NO_MATCH);
    assert!(!says(&mut stage, NOT_ASKED));
    // The same details go on to the other one, and back to one that was read whole.
    select(&rig, &mut stage, "bare");
    assert_says(&mut stage, NOT_ASKED);
    assert!(!says(&mut stage, NONE));
    rig.click(&mut stage, "Button", "Return this field no more");
    run(&rig, &mut stage);
    select(&rig, &mut stage, "bare");
    assert_says(&mut stage, NONE);
    assert!(!says(&mut stage, NOT_ASKED));
}

#[test]
fn a_document_that_went_is_said_to_be_gone_beside_the_table() {
    covers!(UI: "FS-027");
    let rig = stocked();
    let mut stage = beside(&rig, "berto");
    act(&rig, &mut stage, "berto", "Delete the document…");
    rig.confirm(&mut stage);
    assert!(held(&rig, "users/berto").is_none());
    assert_says(
        &mut stage,
        "The document users/berto is gone. It was deleted since it was read.",
    );
    assert!(!says(&mut stage, "Select a document"));
    // Another one is shown as before.
    select(&rig, &mut stage, "ada");
    assert!(!says(&mut stage, "is gone"));
    assert_says(&mut stage, "Ada Example");
    // So it is said when the user comes back to its row.
    select(&rig, &mut stage, "berto");
    assert_says(&mut stage, "The document users/berto is gone.");
    // And of each of two that lie one below the other.
    act(&rig, &mut stage, "chidi", "Delete the document…");
    rig.confirm(&mut stage);
    assert_says(&mut stage, "The document users/chidi is gone.");
    rig.press(&mut stage, "up");
    assert_says(&mut stage, "The document users/berto is gone.");
}

/// The row is counted in the order that is shown, and not in the one that was read.
#[test]
fn a_document_that_went_is_said_to_be_gone_in_a_table_that_is_sorted() {
    covers!(UI: "FS-027");
    let rig = stocked();
    let mut stage = beside(&rig, "berto");
    let age = stage.tree().starting("ColumnHeader", "age");
    stage.click(&age);
    rig.settle(&mut stage);
    act(&rig, &mut stage, "berto", "Delete the document…");
    rig.confirm(&mut stage);
    assert_says(&mut stage, "The document users/berto is gone.");
    select(&rig, &mut stage, "ada");
    assert!(!says(&mut stage, "is gone"));
    let shown = crate::firestore::ids(&mut stage);
    let place = |ids: &[String]| ids.iter().position(|id| id.starts_with("berto"));
    let mut read = shown.clone();
    read.sort();
    assert_ne!(place(&shown), place(&read), "{shown:?}");
    select(&rig, &mut stage, "berto");
    assert_says(&mut stage, "The document users/berto is gone.");
}

fn width(stage: &mut Stage<AppView>) -> f64 {
    let node = stage.node("Splitter", EDGE);
    node.number.expect("the edge has a value")
}

fn users(rig: &Rig, wide: f32) -> Stage<AppView> {
    let mut stage = rig.mount(window(wide, 900.0));
    collection(rig, &mut stage, "users");
    stage
}

#[test]
fn the_details_have_the_fields_the_json_and_what_is_known_of_the_document() {
    covers!(UI: "FS-027");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    let sent = rig.network.ever_sent().len();
    assert_eq!(
        segment(&mut stage, "Fields").toggled.as_deref(),
        Some("True")
    );
    show(&rig, &mut stage, "JSON");
    assert_says(
        &mut stage,
        "\"$timestamp\": \"2024-02-11T09:30:00.000000Z\"",
    );
    show(&rig, &mut stage, "Plain");
    assert_says(&mut stage, "Plain JSON loses the types of values.");
    assert!(!says(&mut stage, "$timestamp"));
    show(&rig, &mut stage, "Typed");
    drawn(&rig, &mut stage, "details-json");
    rig.adapt(&mut stage, window(1_280.0, 1_600.0));

    // They follow what is selected, in the section that is shown.
    select(&rig, &mut stage, "berto");
    assert_says(
        &mut stage,
        "\"$timestamp\": \"2024-03-02T14:05:12.250000Z\"",
    );
    show(&rig, &mut stage, "Metadata");
    assert_says(&mut stage, "users/berto");
    for fact in ["Size, estimated", "Created", "Last changed"] {
        assert_says(&mut stage, fact);
    }
    drawn(&rig, &mut stage, "details-metadata");
    assert_eq!(rig.network.ever_sent().len(), sent, "nothing is read again");
}

#[test]
fn the_json_beside_a_table_is_copied_whole_and_edited_as_typed_json() {
    covers!(UI: "UX-111", "FS-027");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    show(&rig, &mut stage, "JSON");
    rig.click(&mut stage, "Button", "Copy all");
    let copied = stage.clipboard().expect("something was copied");
    assert!(
        copied.starts_with("{\n") && copied.contains("\"$timestamp\""),
        "{copied}"
    );
    rig.click(&mut stage, "Button", "Edit as Typed JSON");
    let text = stage.node("MultilineTextInput", "Fields as Typed JSON");
    assert!(text.value.contains("$timestamp"), "{}", text.value);
    let focused = stage.tree().focused().map(|node| node.name.clone());
    assert_eq!(focused.as_deref(), Some("Fields as Typed JSON"));
}

#[test]
fn the_text_of_a_collection_and_of_a_document_leads_to_typed_json() {
    covers!(UI: "UX-111");
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(&rig, &mut stage, "users");
    rig.click(&mut stage, "RadioButton", "JSON");
    let tree = stage.tree();
    let line = tree
        .all("GridCell")
        .find(|cell| cell.name.contains("Berto Example"))
        .expect("the text holds the name")
        .clone();
    stage.click(&line);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Edit as Typed JSON");
    let text = stage.node("MultilineTextInput", "Fields as Typed JSON");
    assert!(text.value.contains("Berto Example"), "{}", text.value);
}

#[test]
fn the_details_are_opened_and_closed_with_the_keyboard() {
    covers!(UI: "UX-002");
    let rig = stocked();
    let mut stage = users(&rig, 1_280.0);
    select(&rig, &mut stage, "berto");
    rig.press(&mut stage, "secondary-i");
    assert!(has(&mut stage, "Splitter", EDGE));
    assert_says(&mut stage, "Berto Example");
    rig.press(&mut stage, "secondary-i");
    assert!(!has(&mut stage, "Splitter", EDGE));

    // Where one region is shown at a time they are a page: the document in its tab.
    rig.adapt(&mut stage, window(360.0, 800.0));
    let open = tabs(&mut stage).len();
    rig.press(&mut stage, "secondary-i");
    assert!(!has(&mut stage, "Splitter", EDGE));
    assert_eq!(tabs(&mut stage).len(), open, "none is pointed at");
    for _ in 0..30 {
        rig.press(&mut stage, "tab");
        let tree = stage.tree();
        if tree.focused().is_some_and(|node| node.role == "ListItem") {
            break;
        }
    }
    rig.press(&mut stage, "down");
    rig.press(&mut stage, "secondary-i");
    assert!(has(&mut stage, "Button", "Edit"), "{:?}", tabs(&mut stage));
    assert_says(&mut stage, "Berto Example");
}

#[test]
fn the_details_are_as_wide_as_the_user_made_them_also_after_a_restart() {
    covers!(UI: "UX-002");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    let usual = width(&mut stage);
    let at = stage.node("Splitter", EDGE).middle();
    stage.drag(at, (at.0 - 100.0, at.1));
    rig.settle(&mut stage);
    let dragged = width(&mut stage);
    assert!((dragged - usual - 100.0).abs() < 6.0, "{usual} {dragged}");
    // The table stays usable beside them.
    let at = stage.node("Splitter", EDGE).middle();
    stage.drag(at, (10.0, at.1));
    rig.settle(&mut stage);
    let (_, most) = stage.node("Splitter", EDGE).range.expect("a range");
    assert!((width(&mut stage) - most).abs() < 1.0 && most < 1_000.0);
    // With the keys too, and back to the usual width by two presses.
    let edge = stage.node("Splitter", EDGE);
    stage.click(&edge);
    let focused = stage.tree().focused().map(|node| node.name.clone());
    assert_eq!(focused.as_deref(), Some(EDGE));
    let from = width(&mut stage);
    rig.press(&mut stage, "right");
    let kept = width(&mut stage);
    assert!(kept < from, "{from} {kept}");

    // Another class has a width of its own.
    rig.adapt(&mut stage, window(1_600.0, 900.0));
    assert!((width(&mut stage) - usual).abs() < 1.0);
    rig.settle(&mut stage);
    drop(stage);

    let again = Rig::over(PlatformKind::Desktop, Some(&rig.saved.after_restart()));
    again.network.firestore(shop);
    let mut stage = again.mount(window(1_280.0, 1_600.0));
    again.settle(&mut stage);
    again.click(&mut stage, "Button", "Load");
    assert!((width(&mut stage) - kept).abs() < 1.0, "{kept}");
}

/// A page that comes again is read as the collection was before the user's change. Nothing that is
/// made of a row shows the document as it was then: the details, a file, and the editor.
#[test]
fn a_page_that_comes_again_shows_a_document_everywhere_as_the_user_changed_it() {
    covers!(UI: "FS-027", "FS-205", "FS-221");
    let rig = stocked();
    rig.set("behavior.firestore_page_size", 10);
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    collection(&rig, &mut stage, "orders");
    rig.click(&mut stage, "Button", "Details");
    rig.click(&mut stage, "Button", "Load more");
    select(&rig, &mut stage, "0012");
    show(&rig, &mut stage, "Metadata");
    // As the test server writes the time of a document that nobody changed.
    let unchanged = "2026-12-20T09:15:42.120934Z";
    assert_says(&mut stage, unchanged);
    show(&rig, &mut stage, "JSON");
    let line = |number: &str| format!("\"number\": {number}");
    assert_says(&mut stage, &line("12"));

    // Changed in a tab of its own, while the details of the other keep the place of its row.
    menu_of(&rig, &mut stage, "GridCell", "0012");
    rig.click(&mut stage, "MenuItem", "Open in a new tab");
    rig.click(&mut stage, "Tab", "0012");
    rig.click(&mut stage, "Button", "Edit");
    types(&rig, &mut stage, "number", "Value", "777");
    rig.press(&mut stage, "ctrl-s");
    rig.click(&mut stage, "Button", "Save");
    rig.click(&mut stage, "Tab", "orders");
    assert_says(&mut stage, &line("777"));

    let sent = rig.network.sent().len();
    rig.click(&mut stage, "Button", "Previous");
    assert!(!says(&mut stage, &line("777")));
    rig.click(&mut stage, "Button", "Load more");
    assert_eq!(
        rig.network.sent().len(),
        sent.saturating_add(1),
        "one page is read"
    );
    select(&rig, &mut stage, "0012");
    assert_says(&mut stage, &line("777"));
    assert!(!says(&mut stage, &line("12")));
    show(&rig, &mut stage, "Metadata");
    assert!(!says(&mut stage, unchanged));
    show(&rig, &mut stage, "Fields");
    let (sink, contents) = FakeFileSink::new();
    rig.picker.choose_save(Some(sink));
    menu_of(&rig, &mut stage, "GridCell", "0012");
    rig.click(&mut stage, "MenuItem", "Save the document to a file…");
    let saved = String::from_utf8(contents.get().expect("a file was written")).unwrap();
    assert!(saved.contains(&line("777")), "{saved}");
    rig.click(&mut stage, "Button", "Edit");
    let value = part(&mut stage, "number", "TextInput", "Value").value;
    assert_eq!(value, "777");
}

#[test]
fn a_document_close_to_its_limit_says_so_beside_the_table_and_where_it_is_edited() {
    covers!(UI: "FS-029");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        let text = "x".repeat(950_000);
        firestore.put(DEFAULT, "big/one", json!({"text": {"stringValue": text}}));
    });
    let mut stage = rig.mount(window(1_280.0, 900.0));
    collection(&rig, &mut stage, "big");
    rig.click(&mut stage, "Button", "Details");
    select(&rig, &mut stage, "one");
    let close = "close to the 1,048,576 that a document of this database may have";
    assert_says(&mut stage, close);
    drawn(&rig, &mut stage, "details-near-limit");
    rig.adapt(&mut stage, window(1_280.0, 900.0));
    rig.click(&mut stage, "Button", "Edit");
    assert_says(&mut stage, close);
}

/// The size of a document takes a look at every value. It is worked out once for each version, and
/// neither the fields nor the metadata do so with every frame.
#[test]
fn the_size_of_a_document_is_worked_out_once_for_each_version() {
    covers!(UI: "FS-028", "FS-029");
    let put = |rig: &Rig, size: usize| {
        rig.network.firestore(|firestore| {
            let text = "x".repeat(size);
            firestore.put(DEFAULT, "users/ada", json!({"text": {"stringValue": text}}));
        });
    };
    let close = "close to the 1,048,576 that a document of this database may have";
    let reads = |size: usize| {
        let rig = stocked();
        put(&rig, size);
        let mut stage = rig.mount(window(1_280.0, 900.0));
        collection(&rig, &mut stage, "users");
        select(&rig, &mut stage, "ada");
        rig.press(&mut stage, "enter");
        let in_a_frame = |stage: &mut Stage<AppView>| {
            stage.settle();
            let before = touched();
            stage.settle();
            touched().saturating_sub(before)
        };
        let fields = in_a_frame(&mut stage);
        rig.click(&mut stage, "RadioButton", "Metadata");
        let metadata = in_a_frame(&mut stage);
        assert!(!says(&mut stage, close));
        // Another version has another size.
        put(&rig, 950_000);
        rig.click(&mut stage, "Button", "Refresh");
        assert_says(&mut stage, close);
        [fields, metadata]
    };
    assert_eq!(reads(40_000), reads(1_000));
}

#[test]
fn json_above_a_mebibyte_says_in_the_details_too_that_it_is_drawn_plainly() {
    covers!(UI: "UX-111", "FS-027");
    let rig = stocked();
    let flags = vec![json!({"booleanValue": true}); 150_000];
    let fields = json!({"flags": {"arrayValue": {"values": flags}}});
    rig.network
        .firestore(|firestore| firestore.put(DEFAULT, "users/flags", fields));
    let mut stage = beside(&rig, "ada");
    show(&rig, &mut stage, "JSON");
    let said = "The text is above 1 MiB, so it is drawn without colors and folding.";
    assert!(!says(&mut stage, said));
    select(&rig, &mut stage, "flags");
    assert_says(&mut stage, said);
    assert!(has(&mut stage, "Button", "Copy all"));
}

#[test]
fn a_press_anywhere_draws_nothing_again_when_no_edge_was_dragged() {
    covers!(UI: "UX-120");
    let rig = stocked();
    let mut stage = beside(&rig, "ada");
    let drawn = std::rc::Rc::new(std::cell::Cell::new(0));
    let counts = drawn.clone();
    let _seen = stage.change(|_, _, cx| cx.observe_self(move |_, _| counts.set(1)));
    let at = stage.node("Splitter", EDGE).middle();
    let button = gpui::MouseButton::Left;
    drawn.set(0);
    stage.release((at.0 - 40.0, at.1), button, gpui::Modifiers::default());
    assert_eq!(drawn.get(), 0);
    stage.drag(at, (at.0 - 40.0, at.1));
    assert!(drawn.get() > 0);
}
