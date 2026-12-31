//! The screens in the pseudo-language `en-XA`, which accents each letter that went through the
//! translation layer: plain letters are text that did not, whether it is told to assistive
//! technology or only drawn. Left out are the states that take a failure, a second writer or
//! several databases: a conflict, a refused read, an outcome not known, the results of several
//! targets, files that are brought in, and the usage history. The scan of the sources
//! (`tests/source_rules.rs`) holds those.

use std::collections::BTreeSet;

use firecraft_gui::app::AppView;
use firecraft_i18n::{tr, with_language};
use firecraft_ports::PlatformKind;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Stage};
use gpui::{Modifiers, MouseButton};

use crate::firestore::stocked;
use crate::home::varied;
use crate::rig::{Rig, Saved, window};
use crate::settings::{RECORDS, SECTIONS};

const LETTERS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";

/// The English of `text`, without the brackets and the dots around it.
fn english(text: &str) -> String {
    let accented = tr!("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ");
    let accented: Vec<char> = accented.chars().filter(|it| it.is_alphabetic()).collect();
    let plain = |letter: char| {
        let at = accented.iter().position(|it| *it == letter);
        at.and_then(|at| LETTERS.chars().nth(at)).unwrap_or(letter)
    };
    let kept = text.chars().filter(|it| !matches!(it, '[' | ']' | '·'));
    let plain: String = kept.map(plain).collect();
    plain.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Presses the control whose English name is `name`, or else the first one that starts with it.
fn click(rig: &Rig, stage: &mut Stage<AppView>, role: &str, name: &str) {
    let tree = stage.tree();
    let node = (tree.all(role).find(|node| english(&node.name) == name))
        .or_else(|| {
            tree.all(role)
                .find(|node| english(&node.name).starts_with(name))
        })
        .unwrap_or_else(|| {
            let all: Vec<String> = tree.all(role).map(|it| english(&it.name)).collect();
            panic!("no {role} {name:?} in {all:?}")
        });
    stage.click(node);
    rig.settle(stage);
}

/// What is the same in every language: the names, addresses and fields that the rig holds, and what
/// is typed elsewhere as it stands, such as a command. One that holds another comes before it.
const DATA: [&str; 61] = [
    "https://console.cloud.google.com/iam-admin/serviceaccounts?project=demo-project",
    "https://console.cloud.google.com/iam-admin/serviceaccounts",
    "fc-test@demo-project.iam.gserviceaccount.com",
    "someone@example.com",
    "My client",
    "Analytics",
    "On this machine",
    "Shop, live",
    "Shop, staging",
    "Shop",
    "Alpha",
    "Beta",
    "Gamma",
    "Team",
    "demo-project",
    "demo-other",
    "(default)",
    "reports",
    "old-books",
    "orders",
    "teams",
    "users",
    "ada",
    "berto",
    "chidi",
    "dana",
    "active",
    "address",
    "joined",
    "name",
    "note",
    "score",
    "tags",
    "team",
    "age",
    "city",
    "$geopoint",
    "geo",
    "latitude",
    "longitude",
    "blue",
    "Lisbon",
    "Porto",
    "early",
    "newsletter",
    "Ada Example",
    "nam5",
    "null",
    "true",
    "false",
    "navigation.path_invalid",
    "retention.settings_unreadable",
    "unreadable_pointer",
    "DATASTORE_MODE",
    "auth.token.clock_or_key",
    "gcloud auth application-default login",
    "0123456789abcdef0123456789abcdef01234567",
    "THIRD-PARTY-LICENSES.txt",
    "yyyy-MM-dd HH:mm:ss.SSSSSS",
    "XXX",
    // The property of a database, as Google's API names it.
    " type ",
];

/// `text` without `entry`, where that stands for itself and is no part of a longer word.
fn without(text: &str, entry: &str) -> String {
    let mut left = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(entry) {
        let (before, found) = rest.split_at(at);
        let (_, after) = found.split_at(entry.len());
        left.push_str(before);
        let is_part = left.ends_with(char::is_alphabetic) && entry.starts_with(char::is_alphabetic)
            || after.starts_with(char::is_alphabetic) && entry.ends_with(char::is_alphabetic);
        if is_part {
            let first = entry.chars().next().map_or(0, char::len_utf8);
            let (first, longer) = found.split_at(first);
            left.push_str(first);
            rest = longer;
        } else {
            left.push(' ');
            rest = after;
        }
    }
    left + rest
}

/// What is left of `said` without [`DATA`], when three plain letters in a row are in it.
fn untranslated(said: &str) -> Option<String> {
    let left = (DATA.iter()).fold(said.to_owned(), |left, it| without(&left, it));
    let letters: Vec<char> = left.chars().collect();
    let plain = |run: &[char]| run.iter().all(char::is_ascii_alphabetic);
    letters.windows(3).any(plain).then_some(left)
}

/// Notes what the screen says and what it draws in plain letters, three in a row, without
/// [`DATA`].
fn look(stage: &mut Stage<AppView>, screen: &str, found: &mut BTreeSet<String>) {
    let tree = stage.tree();
    let accented = tree.nodes.iter().filter(|node| !node.name.is_ascii());
    assert!(
        accented.count() > 5,
        "{screen} is not in the pseudo-language"
    );
    found.extend(plain(stage, screen));
}

/// What [`look`] notes, in any language.
fn plain(stage: &mut Stage<AppView>, screen: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let tree = stage.tree();
    // The values of a document, its text, and the names and the licenses of the libraries.
    let is_data = |grid: &&Node| {
        let name = english(&grid.name);
        ["Documents of", "Fields", "Items of", "Rust libraries"]
            .iter()
            .any(|it| name.starts_with(it))
    };
    let of_data: Vec<&Node> = (tree.all("Grid").chain(tree.all("TreeGrid")))
        .filter(is_data)
        .collect();
    // What is drawn of the values, and of what is typed in a field.
    let (mut data, mut typed) = (Vec::new(), Vec::new());
    for node in &tree.nodes {
        if node.role.ends_with("Input") {
            data.push(&node.value);
            typed.push(&node.value);
        }
        let is_cell = ["Row", "GridCell"].contains(&&*node.role);
        if is_cell && of_data.iter().any(|grid| tree.is_inside(node, grid)) {
            data.push(&node.name);
            continue;
        }
        for said in [&node.name, &node.description, &node.placeholder] {
            if let Some(left) = untranslated(said) {
                found.insert(format!("{screen}: {} {left}", node.role));
            }
        }
    }
    for line in stage.drawn_text() {
        let whole = line.trim_end_matches('…').trim();
        let is_cut = whole.len() < line.trim().len();
        // Some of the names are cut short, and some are drawn in capitals.
        if whole.is_empty() {
            continue;
        }
        let is_data = DATA
            .iter()
            .any(|it| it.to_uppercase() == whole || is_cut && it.starts_with(whole))
            // What a field held while it was typed in.
            || typed.iter().any(|it| it.starts_with(whole))
            || data
                .iter()
                .any(|it| is_cut && it.contains(whole) || without(it, whole) != **it);
        if !is_data && let Some(left) = untranslated(&line) {
            found.insert(format!("{screen}: drawn {left}"));
        }
    }
    found
}

#[test]
fn every_screen_is_in_the_language_that_is_chosen() {
    covers!(UI: "ARC-070");
    let pseudo = firecraft_i18n::language("en-XA").expect("the feature `pseudo` is on");
    with_language(pseudo, || {
        let mut found = BTreeSet::new();
        walk_home(&mut found);
        walk_firestore(&mut found);
        walk_documents(&mut found);
        walk_queries(&mut found);
        walk_settings(&mut found);
        walk_the_web(&mut found);
        for line in &found {
            println!("{line}");
        }
        assert!(found.is_empty(), "{} texts", found.len());
    });
}

/// The check itself finds, in English, what is told and what is drawn, and a word that holds
/// an entry of [`DATA`].
#[test]
fn the_walk_finds_what_is_not_translated() {
    covers!(UI: "ARC-070");
    let rig = stocked();
    let mut stage = users(&rig);
    for view in ["JSON", "Table"] {
        click(&rig, &mut stage, "RadioButton", view);
    }
    let found = plain(&mut stage, "Table");
    for one in ["Table: RadioButton Table", "Table: drawn Columns"] {
        assert!(found.contains(one), "{one} in {found:#?}");
    }
    for word in ["Rename", "Page", "Teams and tags", "Shop, livery", "Åage"] {
        assert!(untranslated(word).is_some(), "{word}");
    }
    for data in ["Shop, live", "name: age", "[Ñéţŵöŕķ name]", "ada, dana"] {
        assert_eq!(untranslated(data), None);
    }
}

fn walk_home(found: &mut BTreeSet<String>) {
    let rig = Rig::new();
    let mut stage = rig.mount(window(1_280.0, 2_000.0));
    look(&mut stage, "First start", found);
    let rig = Rig::open();
    let mut stage = rig.mount(window(1_280.0, 2_000.0));
    look(&mut stage, "Home, empty", found);
    click(&rig, &mut stage, "Button", "Add project");
    look(&mut stage, "Add project", found);
    for way in [
        "Use a service account key",
        "Use a pasted access token",
        "Sign in with Google",
        "Use the Google Cloud CLI sign-in",
        "Connect to the emulators",
    ] {
        let mut stage = rig.mount(window(1_280.0, 4_000.0));
        click(&rig, &mut stage, "Button", "Add project");
        click(&rig, &mut stage, "Button", way);
        look(&mut stage, way, found);
    }
    let rig = varied();
    let mut stage = rig.mount(window(1_280.0, 2_000.0));
    look(&mut stage, "Home", found);
    click(&rig, &mut stage, "Button", "Menu");
    look(&mut stage, "Menu", found);
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "secondary-k");
    look(&mut stage, "Palette", found);
    rig.press(&mut stage, "escape");
    for offer in ["Move to group", "Settings", "Replace credential", "Remove"] {
        let mut stage = rig.mount(window(1_280.0, 2_000.0));
        click(&rig, &mut stage, "Button", "Actions for Beta");
        look(&mut stage, "Menu of a connection", found);
        click(&rig, &mut stage, "MenuItem", offer);
        look(&mut stage, offer, found);
    }
    click(&rig, &mut stage, "Button", "Beta, project");
    look(&mut stage, "Overview", found);
}

fn walk_firestore(found: &mut BTreeSet<String>) {
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 2_000.0));
    click(&rig, &mut stage, "Button", "Shop, live, project");
    click(&rig, &mut stage, "Button", "Test again");
    look(&mut stage, "Overview, tested", found);
    click(&rig, &mut stage, "Button", "Open Firestore");
    look(&mut stage, "Databases", found);
    click(&rig, &mut stage, "TreeItem", "(default)");
    click(&rig, &mut stage, "TreeItem", "users");
    for view in ["Tree", "JSON", "Panels", "Table"] {
        click(&rig, &mut stage, "RadioButton", view);
        look(&mut stage, view, found);
    }
    click(&rig, &mut stage, "Button", "Details");
    click(&rig, &mut stage, "GridCell", "ada");
    look(&mut stage, "Details", found);
    for key in ["secondary-f", "secondary-w"] {
        rig.press(&mut stage, key);
        look(&mut stage, key, found);
    }
    let mut stage = rig.mount(window(1_280.0, 2_000.0));
    click(&rig, &mut stage, "Button", "Shop, live, project");
    click(&rig, &mut stage, "Button", "Open Firestore");
    click(&rig, &mut stage, "TreeItem", "(default)");
    click(&rig, &mut stage, "TreeItem", "users");
    for button in ["Columns", "Query"] {
        click(&rig, &mut stage, "Button", button);
        look(&mut stage, button, found);
        if button == "Columns" {
            rig.press(&mut stage, "escape");
        }
    }
    for (button, screen) in [("Activity", "Activity"), ("Home", "Home, used")] {
        click(&rig, &mut stage, "Button", button);
        look(&mut stage, screen, found);
    }
}

/// The same for what lies over the screen, which has to be there.
fn look_over(stage: &mut Stage<AppView>, screen: &str, found: &mut BTreeSet<String>) {
    let tree = stage.tree();
    let mut over = tree.nodes.iter().filter(|it| it.role.ends_with("Dialog"));
    assert!(over.next().is_some(), "{screen} is not open");
    look(stage, screen, found);
}

/// The collection `users`, by what its English names say.
fn users(rig: &Rig) -> Stage<AppView> {
    let mut stage = rig.mount(window(2_400.0, 2_000.0));
    click(rig, &mut stage, "Button", "Shop, live, project");
    click(rig, &mut stage, "Button", "Open Firestore");
    click(rig, &mut stage, "TreeItem", "(default)");
    click(rig, &mut stage, "TreeItem", "users");
    // The screens up to here are looked at elsewhere.
    stage.drawn_text();
    stage
}

/// Presses the cell that starts with `id`, with the button and the keys given.
fn cell(rig: &Rig, stage: &mut Stage<AppView>, id: &str, button: MouseButton, held: Modifiers) {
    let node = stage.tree().starting("GridCell", id);
    stage.click_with(node.middle(), button, held);
    rig.settle(stage);
}

/// Types `text` in place of what the first field named `name` holds.
fn fill(rig: &Rig, stage: &mut Stage<AppView>, name: &str, text: &str) {
    click(rig, stage, "TextInput", name);
    rig.press(stage, "secondary-a");
    stage.enter(text);
    rig.settle(stage);
}

/// Peek, Go to path, the shortcuts, the document editor, and what is asked before a change.
fn walk_documents(found: &mut BTreeSet<String>) {
    let rig = stocked();
    let mut stage = users(&rig);
    look(&mut stage, "Collection", found);
    rig.press(&mut stage, "secondary-p");
    look_over(&mut stage, "Go to path", found);
    for (typed, screen) in [("re", "names"), ("users/__ada__", "refused")] {
        rig.press(&mut stage, "secondary-a");
        stage.enter(typed);
        rig.settle(&mut stage);
        if screen == "refused" {
            rig.press(&mut stage, "enter");
        }
        look_over(&mut stage, &format!("Go to path, {screen}"), found);
    }
    rig.press(&mut stage, "escape");
    for id in ["ada", "teams/blue"] {
        cell(&rig, &mut stage, id, MouseButton::Left, Modifiers::alt());
        look_over(&mut stage, &format!("Peek at {id}"), found);
        rig.press(&mut stage, "escape");
    }
    let menu = |stage: &mut Stage<AppView>, id: &str| {
        cell(&rig, stage, id, MouseButton::Right, Modifiers::none());
    };
    menu(&mut stage, "ada");
    look(&mut stage, "Menu of a document", found);
    click(&rig, &mut stage, "MenuItem", "Duplicate the document");
    look_over(&mut stage, "Duplicate a document", found);
    let mut stage = users(&rig);
    menu(&mut stage, "ada");
    click(&rig, &mut stage, "MenuItem", "Delete the document");
    look_over(&mut stage, "Delete a document", found);
    rig.press(&mut stage, "escape");
    cell(
        &rig,
        &mut stage,
        "berto",
        MouseButton::Left,
        Modifiers::none(),
    );
    cell(
        &rig,
        &mut stage,
        "dana",
        MouseButton::Left,
        Modifiers::shift(),
    );
    menu(&mut stage, "chidi");
    look(&mut stage, "Menu of documents", found);
    click(&rig, &mut stage, "MenuItem", "Delete 3 documents");
    look_over(&mut stage, "Delete documents", found);
    rig.confirm(&mut stage);
    look(&mut stage, "Deleted", found);

    let mut stage = users(&rig);
    click(&rig, &mut stage, "Button", "Create a document");
    look_over(&mut stage, "Create a document", found);
    click(&rig, &mut stage, "ComboBox", "Add a field of this type");
    look(&mut stage, "Types of a field", found);
    click(&rig, &mut stage, "ListBoxOption", "String");
    look(&mut stage, "Create a document, a field", found);
    rig.press(&mut stage, "escape");
    look_over(&mut stage, "Leave a new document", found);

    let mut stage = users(&rig);
    cell(
        &rig,
        &mut stage,
        "ada",
        MouseButton::Left,
        Modifiers::none(),
    );
    rig.press(&mut stage, "enter");
    look(&mut stage, "Document", found);
    click(&rig, &mut stage, "Button", "Edit");
    look(&mut stage, "Document editor", found);
    fill(&rig, &mut stage, "Value", "Porto");
    look(&mut stage, "Document editor, changed", found);
    rig.press(&mut stage, "secondary-s");
    look_over(&mut stage, "Save a document", found);
    rig.press(&mut stage, "escape");
    rig.press(&mut stage, "secondary-w");
    look_over(&mut stage, "Leave a document", found);
    rig.press(&mut stage, "escape");
    click(&rig, &mut stage, "RadioButton", "JSON");
    look(&mut stage, "Document editor, JSON", found);

    let mut stage = users(&rig);
    rig.press(&mut stage, "f1");
    assert!(
        stage
            .tree()
            .nodes
            .iter()
            .any(|it| english(&it.name) == "Keyboard shortcuts")
    );
    look(&mut stage, "Keyboard shortcuts", found);
}

/// The builder, a result, the history, saving a query, and the usage history.
fn walk_queries(found: &mut BTreeSet<String>) {
    let rig = stocked();
    let mut stage = users(&rig);
    click(&rig, &mut stage, "Button", "Query");
    click(&rig, &mut stage, "Button", "Add condition");
    stage.enter("age");
    rig.settle(&mut stage);
    look(&mut stage, "Condition", found);
    click(&rig, &mut stage, "Button", "Add order");
    stage.enter("age");
    rig.settle(&mut stage);
    rig.press(&mut stage, "escape");
    look(&mut stage, "Order", found);
    let mut stage = users(&rig);
    click(&rig, &mut stage, "Button", "Query");
    click(&rig, &mut stage, "Button", "Run");
    look(&mut stage, "Result", found);
    click(&rig, &mut stage, "Button", "Actions for the query");
    look(&mut stage, "Menu of a query", found);
    rig.press(&mut stage, "escape");
    click(&rig, &mut stage, "Button", "Save");
    look_over(&mut stage, "Save a query", found);
    rig.press(&mut stage, "escape");
    click(&rig, &mut stage, "RadioButton", "History");
    look(&mut stage, "Query history", found);
    click(&rig, &mut stage, "Button", "Clear the history");
    look(&mut stage, "Menu of the history", found);
    click(&rig, &mut stage, "MenuItem", "Clear the history of");
    look_over(&mut stage, "Clear the history", found);
}

fn walk_settings(found: &mut BTreeSet<String>) {
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 6_000.0));
    rig.press(&mut stage, "secondary-,");
    for section in SECTIONS {
        click(&rig, &mut stage, "Button", section);
        look(&mut stage, &format!("Settings, {section}"), found);
    }
    // A kind of data that is refused, in the narrowest window: its texts are longer here.
    let saved = Saved::new();
    Rig::over(PlatformKind::Desktop, Some(&saved)).set("appearance.theme", "dark");
    let pointer = b"_meta/g1/current/settings".to_vec();
    saved.kv.tamper(RECORDS, pointer, vec![1, 2, 3]);
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved.after_restart()));
    let narrow = window(360.0, 9_000.0);
    let mut stage = rig.mount(narrow);
    rig.press(&mut stage, "secondary-,");
    click(&rig, &mut stage, "Button", "Data");
    let tree = stage.tree();
    let said = |it: &Node| english(&it.name).contains("Erase all data removes it only together");
    assert!(tree.nodes.iter().any(said));
    assert_eq!(
        tree.misplaced(narrow.width, narrow.height),
        Vec::<String>::new()
    );
    look(&mut stage, "Settings, Data, refused", found);
}

fn walk_the_web(found: &mut BTreeSet<String>) {
    let rig = Rig::over(PlatformKind::Web, Some(&Saved::new()));
    let mut stage = rig.mount(window(1_280.0, 6_000.0));
    look(&mut stage, "First start, web", found);
    click(&rig, &mut stage, "Button", "Skip");
    look(&mut stage, "Home, web", found);
    rig.press(&mut stage, "secondary-,");
    for section in SECTIONS {
        click(&rig, &mut stage, "Button", section);
        look(&mut stage, &format!("Settings, {section}, web"), found);
    }
}
