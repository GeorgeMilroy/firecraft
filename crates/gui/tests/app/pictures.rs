//! Pictures of every screen of the application, at every width class and in both themes.

use firecraft_engine::connections::view::Tag;
use firecraft_gui::theme::{Mode, Pointer};
use firecraft_model::{Category, Error, error_code};
use firecraft_ports::PlatformKind;
use firecraft_testkit::gui::Setup;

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

/// Runs `each` for every window and theme, with the ending of the picture's name.
pub fn everywhere(mut each: impl FnMut(Setup, &str)) {
    for (mode, theme) in MODES {
        for (width, height) in SIZES {
            each(
                Setup::new(width, height).mode(mode),
                &format!("{theme}-{width}"),
            );
        }
    }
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
    let rig = furnished();
    everywhere(|setup, at| {
        rig.mount(setup).matches(&format!("home-{at}"));
    });
}

#[test]
fn home_with_nothing_saved() {
    everywhere(|setup, at| {
        Rig::open()
            .mount(setup)
            .matches(&format!("home-empty-{at}"));
    });
}

#[test]
fn home_with_the_projects_of_an_account() {
    let rig = Rig::open();
    rig.sign_in();
    everywhere(|setup, at| {
        let mut stage = rig.mount(setup);
        let row = stage.tree().starting("Button", "someone@example.com");
        stage.click(&row);
        rig.settle(&mut stage);
        stage.matches(&format!("home-projects-{at}"));
    });
}

#[test]
fn overview() {
    let rig = furnished();
    everywhere(|setup, at| {
        let mut stage = rig.mount(setup);
        rig.open_project(&mut stage, "Shop, live");
        rig.click(&mut stage, "Button", "Test again");
        stage.matches(&format!("overview-{at}"));
    });
}

#[test]
fn switcher() {
    let rig = furnished();
    everywhere(|setup, at| {
        let mut stage = rig.mount(setup);
        rig.open_project(&mut stage, "Shop, staging");
        let button = stage.tree().starting("Button", "Shop, staging · ");
        stage.click(&button);
        stage.matches(&format!("switcher-{at}"));
    });
}

#[test]
fn menus() {
    let rig = furnished();
    everywhere(|setup, at| {
        let mut stage = rig.mount(setup);
        rig.click(&mut stage, "Button", "Actions for Shop, live");
        stage.matches(&format!("home-menu-{at}"));
    });
}

#[test]
fn dialogs() {
    let rig = furnished();
    everywhere(|setup, at| {
        for (offer, name) in [
            ("Settings", "dialog-settings"),
            ("Move to group…", "dialog-group"),
            ("Remove key and its connections", "dialog-credential"),
            ("Remove", "dialog-remove"),
        ] {
            let mut stage = rig.mount(setup);
            rig.click(&mut stage, "Button", "Actions for Shop, live");
            rig.click(&mut stage, "MenuItem", offer);
            stage.matches(&format!("{name}-{at}"));
        }
    });
}

#[test]
fn navigator_and_tabs() {
    let rig = furnished();
    everywhere(|setup, at| {
        let mut stage = rig.mount(setup);
        for name in [
            "Shop, live",
            "Shop, staging",
            "Analytics",
            "On this machine",
        ] {
            rig.click(&mut stage, "Button", "Home");
            rig.open_project(&mut stage, name);
        }
        stage.press("secondary-b");
        stage.matches(&format!("navigator-{at}"));
    });
}

#[test]
fn what_went_wrong() {
    everywhere(|setup, at| {
        let rig = furnished();
        rig.network.answer(Answer::Unreachable);
        let mut stage = rig.mount(setup);
        rig.open_project(&mut stage, "Shop, live");
        rig.click(&mut stage, "Button", "Test again");
        stage.matches(&format!("overview-offline-{at}"));

        rig.network.answer(Answer::RefuseTokens);
        rig.click(&mut stage, "Button", "Test again");
        stage.matches(&format!("overview-refused-{at}"));

        let saved = Saved::new();
        let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
        *saved.open_fails.lock().unwrap() = Some(Error::new(
            Category::Internal,
            error_code!("store.unreadable"),
        ));
        rig.mount(setup).matches(&format!("store-failed-{at}"));
    });
}

#[test]
fn home_large_and_for_a_finger() {
    let rig = furnished();
    rig.mount(Setup::new(800.0, 900.0).pointer(Pointer::Coarse))
        .matches("home-dark-800-coarse");
    rig.set("appearance.scale_percent", 200);
    rig.mount(Setup::new(1_280.0, 900.0))
        .matches("home-dark-1280-zoomed");
}
