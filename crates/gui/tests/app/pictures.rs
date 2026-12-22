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

/// Takes a picture of what `stage` shows in every window, or in the two of [`is_brief`].
pub fn pictures(rig: &Rig, stage: &mut Stage<AppView>, name: &str, brief: bool) {
    for setup in everywhere() {
        if !brief || is_brief(setup) {
            rig.adapt(stage, setup);
            stage.matches(&format!("{name}-{}", ending(setup)));
        }
    }
}

/// The window the pictures are led up to in.
pub fn first() -> Setup {
    Setup::new(1_280.0, 800.0)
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
    covers!(UI: "UX-046");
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
    covers!(UI: "UX-046");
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
    covers!(UI: "UX-046");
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
