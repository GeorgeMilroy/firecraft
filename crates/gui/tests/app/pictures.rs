//! Pictures of every screen of the application, at every width class and in both themes.

use firecraft_engine::connections::view::Tag;
use firecraft_gui::app::AppView;
use firecraft_gui::theme::{Mode, Pointer};
use firecraft_model::{Category, Error, error_code};
use firecraft_ports::PlatformKind;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};

use crate::rig::network::Answer;
use crate::rig::{OTHER_PROJECT, PROJECT, Rig, Saved};

/// The windows of the four width classes (UX-040).
const SIZES: [(f32, f32); 4] = [
    (360.0, 760.0),
    (800.0, 900.0),
    (1_280.0, 800.0),
    (1_920.0, 1_080.0),
];
const MODES: [(Mode, &str); 2] = [(Mode::Dark, "dark"), (Mode::Light, "light")];

/// The screens that have a picture in every window of [`everywhere`]; the others have the two of
/// [`is_brief`] (UX-046). Every picture costs room in the repository each time it is drawn again.
/// [`pictures`] still shows every screen in every window, and draws it there.
const IN_EVERY_WINDOW: [&str; 23] = [
    // The main screens: Home, each view of the workspace, Settings, and a dialog with a form.
    // Every section of Settings has the same frame. So have all dialogs: a page of its own in the
    // narrowest window and the same box in all others.
    "home",
    "overview",
    "firestore-database",
    "firestore-table",
    "firestore-tree",
    "firestore-json",
    "firestore-document",
    "targets-result",
    "activity",
    "usage",
    "settings-appearance",
    "dialog-settings",
    // What stands beside the rows in a wide window is elsewhere in a narrow one: the details, the
    // editor in them, and the entry of a change.
    "firestore-details",
    "edit-details",
    "activity-entry",
    // Panes are one behind the other, beside each other with cards, or with tables.
    "panes",
    "panes-four",
    // The parts of a line go below each other step by step, not at one width alone.
    "edit-document",
    "query-builder",
    "query-between",
    "query-start-after",
    // The width decides how much is shown and how much is behind "More" or "...".
    "query-chips",
    "path-deep",
];

/// Every window in both themes.
pub fn everywhere() -> Vec<Setup> {
    MODES
        .iter()
        .flat_map(|(mode, _)| SIZES.map(|(width, height)| Setup::new(width, height).mode(*mode)))
        .collect()
}

/// The two windows that stand for all where a screen differs from another in its content alone:
/// the narrowest in the dark theme and a common one in the light theme.
pub fn is_brief(setup: Setup) -> bool {
    [(Mode::Dark, SIZES[0].0), (Mode::Light, SIZES[2].0)].contains(&(setup.mode, setup.width))
}

/// The ending of a picture's name.
pub fn ending(setup: Setup) -> String {
    let theme = MODES
        .iter()
        .find(|(mode, _)| *mode == setup.mode)
        .map_or("", |(_, name)| name);
    format!("{theme}-{}", setup.width)
}

/// Shows what `stage` shows in every window, or in the two of [`is_brief`], and takes a picture of
/// it in those that `name` has one in. Each is in both themes, and [`Stage::picture`] fails where
/// something on it is weaker than UX-064 says, in the windows without a picture as well.
pub fn pictures(rig: &Rig, stage: &mut Stage<AppView>, name: &str, brief: bool) {
    let whole = IN_EVERY_WINDOW.contains(&name);
    assert!(!(brief && whole), "{name} is not shown in every window");
    for setup in everywhere() {
        if !brief || is_brief(setup) {
            rig.adapt(stage, setup);
            picture(stage, name, setup, whole || is_brief(setup));
        }
    }
}

/// The same where a window has to be at least 800 points wide to show it: the narrower of the two
/// windows with a picture is the one of that width.
pub fn pictures_with_room(rig: &Rig, stage: &mut Stage<AppView>, name: &str, setups: &[Setup]) {
    for setup in setups {
        rig.adapt(stage, *setup);
        let narrow = setup.mode == Mode::Dark && (setup.width - SIZES[1].0).abs() < 1.0;
        let common = setup.mode == Mode::Light && is_brief(*setup);
        picture(stage, name, *setup, narrow || common);
    }
}

/// Compares what `stage` shows with its picture where it `is_kept`. Elsewhere it is only drawn,
/// which fails for what the renderer cannot draw.
pub fn picture(stage: &mut Stage<AppView>, name: &str, setup: Setup, is_kept: bool) {
    if is_kept {
        stage.matches(&format!("{name}-{}", ending(setup)));
    } else {
        stage.picture();
    }
}

/// The window the pictures are led up to in.
pub fn first() -> Setup {
    Setup::new(1_280.0, 800.0)
}

/// A full set of pictures that is left over shows here, and a name in the list without one.
#[test]
fn the_screens_with_a_picture_in_every_window_are_those_listed() {
    covers!(UI: "UX-046");
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/snapshots");
    let files: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    let has = |name: &str, setup: Setup| files.contains(&format!("{name}-{}.png", ending(setup)));
    let widest = Setup::new(SIZES[3].0, SIZES[3].1).mode(Mode::Dark);
    let last = format!("-{}.png", ending(widest));
    let mut whole: Vec<&str> = (files.iter())
        .filter_map(|file| file.strip_suffix(&last))
        .filter(|name| everywhere().into_iter().all(|setup| has(name, setup)))
        .collect();
    whole.sort_unstable();
    let mut listed = IN_EVERY_WINDOW;
    listed.sort_unstable();
    assert_eq!(whole, listed);
}

/// A device with a few projects of every kind.
pub fn furnished() -> Rig {
    let rig = Rig::open();
    let shop = rig.add_key("Shop, live", Tag::Production, PROJECT);
    let staging = rig.add_token("Shop, staging");
    let other = rig.add_key("Analytics", Tag::Development, OTHER_PROJECT);
    let local = rig.add_emulator("On this machine");
    rig.arrange(&[
        (&shop, Some("Shop")),
        (&staging, Some("Shop")),
        (&other, None),
        (&local, None),
    ]);
    rig.sign_in();
    rig
}

#[test]
fn home() {
    covers!(UI: "UX-046", "UX-064", "UX-122");
    let rig = furnished();
    pictures(&rig, &mut rig.mount(first()), "home", false);
}

#[test]
fn home_with_nothing_saved() {
    covers!(UI: "UX-046");
    let rig = Rig::open();
    pictures(&rig, &mut rig.mount(first()), "home-empty", false);
}

#[test]
fn home_with_the_projects_of_an_account() {
    covers!(UI: "UX-046");
    let rig = Rig::open();
    rig.sign_in();
    let mut stage = rig.mount(first());
    let row = stage.tree().starting("Button", "someone@example.com");
    stage.click(&row);
    rig.settle(&mut stage);
    pictures(&rig, &mut stage, "home-projects", false);
}

#[test]
fn overview() {
    covers!(UI: "UX-046", "UX-064", "UX-122");
    let rig = furnished();
    let mut stage = rig.mount(first());
    rig.open_project(&mut stage, "Shop, live");
    rig.click(&mut stage, "Button", "Test again");
    pictures(&rig, &mut stage, "overview", false);
}

#[test]
fn what_opens_over_a_screen() {
    covers!(UI: "UX-046");
    let rig = furnished();
    let mut stage = rig.mount(first());
    rig.open_project(&mut stage, "Shop, staging");
    let button = stage.tree().starting("Button", "Shop, staging · ");
    stage.click(&button);
    pictures(&rig, &mut stage, "switcher", true);

    // A menu opens where its button is, so each window opens it itself.
    for setup in everywhere().into_iter().filter(|setup| is_brief(*setup)) {
        let mut stage = rig.mount(setup);
        rig.click(&mut stage, "Button", "Actions for Shop, live");
        stage.matches(&format!("home-menu-{}", ending(setup)));
    }
}

#[test]
fn dialogs() {
    covers!(UI: "UX-046", "UX-064", "UX-122");
    let rig = furnished();
    for (offer, name, brief) in [
        ("Settings", "dialog-settings", false),
        ("Move to group…", "dialog-group", true),
        ("Remove key and its connections", "dialog-credential", true),
        ("Remove", "dialog-remove", true),
    ] {
        let mut stage = rig.mount(first());
        rig.click(&mut stage, "Button", "Actions for Shop, live");
        rig.click(&mut stage, "MenuItem", offer);
        pictures(&rig, &mut stage, name, brief);
    }
}

/// The sidebar as a page and as a drawer, and more tabs than a narrow window has room for. In a
/// wide window the pictures of the overview show the sidebar.
#[test]
fn sidebar_and_tabs() {
    covers!(UI: "UX-046");
    let rig = furnished();
    let mut stage = rig.mount(first());
    for name in [
        "Shop, live",
        "Shop, staging",
        "Analytics",
        "On this machine",
    ] {
        rig.click(&mut stage, "Button", "Home");
        rig.open_project(&mut stage, name);
    }
    for setup in everywhere() {
        rig.adapt(&mut stage, setup);
        let shut = stage.tree().find("Navigation", "Navigator").is_none();
        if shut {
            stage.press("secondary-b");
        }
        if shut || is_brief(setup) {
            stage.matches(&format!("sidebar-{}", ending(setup)));
        }
        if shut {
            stage.press("secondary-b");
        }
    }
}

#[test]
fn what_went_wrong() {
    covers!(UI: "UX-046");
    let rig = furnished();
    rig.network.answer(Answer::Unreachable);
    let mut stage = rig.mount(first());
    rig.open_project(&mut stage, "Shop, live");
    rig.click(&mut stage, "Button", "Test again");
    pictures(&rig, &mut stage, "overview-offline", true);

    rig.network.answer(Answer::RefuseTokens);
    rig.click(&mut stage, "Button", "Test again");
    pictures(&rig, &mut stage, "overview-refused", true);

    let saved = Saved::new();
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
    *saved.open_fails.lock().unwrap() = Some(Error::new(
        Category::Internal,
        error_code!("store.unreadable"),
    ));
    pictures(&rig, &mut rig.mount(first()), "store-failed", true);
}

#[test]
fn home_large_and_for_a_finger() {
    covers!(UI: "UX-068");
    let rig = furnished();
    rig.mount(Setup::new(800.0, 900.0).pointer(Pointer::Coarse))
        .matches("home-dark-800-coarse");
    rig.set("appearance.scale_percent", 200);
    rig.mount(Setup::new(1_280.0, 900.0))
        .matches("home-dark-1280-zoomed");
}
