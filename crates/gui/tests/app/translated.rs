//! Every screen in the pseudo-language `en-XA`, which accents each letter that went through the
//! translation layer: plain letters are text that did not.

use std::collections::BTreeSet;

use firecraft_gui::app::AppView;
use firecraft_i18n::{tr, with_language};
use firecraft_ports::PlatformKind;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Stage};

use crate::firestore::stocked;
use crate::home::varied;
use crate::rig::{Rig, Saved, window};
use crate::settings::SECTIONS;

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

/// Presses the control whose English name starts with `name`.
fn click(rig: &Rig, stage: &mut Stage<AppView>, role: &str, name: &str) {
    let tree = stage.tree();
    let node = tree
        .all(role)
        .find(|node| english(&node.name).starts_with(name))
        .unwrap_or_else(|| {
            let all: Vec<String> = tree.all(role).map(|it| english(&it.name)).collect();
            panic!("no {role} {name:?} in {all:?}")
        });
    stage.click(node);
    rig.settle(stage);
}

/// What is the same in every language: the names, addresses and fields that the rig holds, and what
/// is typed elsewhere as it stands, such as a command. One that holds another comes before it.
const DATA: [&str; 50] = [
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
    "teams/blue",
    "teams",
    "users",
    "ada",
    "berto",
    "chidi",
    "dana",
    "emil",
    "fumiko",
    "ghost",
    "active",
    "address",
    "joined",
    "name",
    "note",
    "score",
    "tags",
    "team",
    "age",
    "DATASTORE_MODE",
    "auth.token.clock_or_key",
    "gcloud auth application-default login",
    "firebase emulators:start",
    "gcloud",
    "0123456789abcdef0123456789abcdef01234567",
    "THIRD-PARTY-LICENSES.txt",
    "yyyy-MM-dd HH:mm:ss.SSSSSS",
    "XXX",
    "GOOGLE_APPLICATION_CREDENTIALS",
    // The property of a database, as Google's API names it.
    " type ",
];

/// Notes what the screen says in plain letters, three in a row, without [`DATA`].
fn look(stage: &mut Stage<AppView>, screen: &str, found: &mut BTreeSet<String>) {
    let tree = stage.tree();
    // The values of a document, its text, and the names and the licenses of the libraries.
    let is_data = |grid: &&Node| {
        let name = english(&grid.name);
        ["Documents of", "Items of", "Rust libraries"]
            .iter()
            .any(|it| name.starts_with(it))
    };
    let of_data: Vec<&Node> = (tree.all("Grid").chain(tree.all("TreeGrid")))
        .filter(is_data)
        .collect();
    for node in &tree.nodes {
        let is_cell = ["Row", "GridCell"].contains(&&*node.role);
        if is_cell && of_data.iter().any(|grid| tree.is_inside(node, grid)) {
            continue;
        }
        for said in [&node.name, &node.description, &node.placeholder] {
            let left = DATA
                .iter()
                .fold(said.clone(), |left, it| left.replace(it, " "));
            let letters: Vec<char> = left.chars().collect();
            let plain = |run: &[char]| run.iter().all(char::is_ascii_alphabetic);
            if letters.windows(3).any(plain) {
                found.insert(format!("{screen}: {} {left}", node.role));
            }
        }
    }
    let accented = tree.nodes.iter().filter(|node| !node.name.is_ascii());
    assert!(
        accented.count() > 5,
        "{screen} is not in the pseudo-language"
    );
}

#[test]
fn every_screen_is_in_the_language_that_is_chosen() {
    covers!(UI: "ARC-070");
    let pseudo = firecraft_i18n::language("en-XA").expect("the feature `pseudo` is on");
    with_language(pseudo, || {
        let mut found = BTreeSet::new();
        walk_home(&mut found);
        walk_firestore(&mut found);
        walk_settings(&mut found);
        walk_the_web(&mut found);
        for line in &found {
            println!("{line}");
        }
        assert!(found.is_empty(), "{} texts", found.len());
    });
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

fn walk_settings(found: &mut BTreeSet<String>) {
    let rig = stocked();
    let mut stage = rig.mount(window(1_280.0, 6_000.0));
    rig.press(&mut stage, "secondary-,");
    for section in SECTIONS {
        click(&rig, &mut stage, "Button", section);
        look(&mut stage, &format!("Settings, {section}"), found);
    }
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
