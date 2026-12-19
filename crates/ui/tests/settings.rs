//! Interface tests of Settings (UX-164) and About (UX-166, PRD-041), of the states every view
//! has (UX-160), and of what the interface says about a capability the platform lacks
//! (ARC-022, PRD-003).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    reason = "a failed unwrap or assertion is how a test reports"
)]

mod common;

use common::{Rig, Shell, activate, activate_label, click, has, shows};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use firecraft_model::error_code;
use firecraft_ports::capability::reasons;
use firecraft_ports::{CapabilityReport, PlatformKind, PortKind, Support};
use firecraft_testkit::covers;
use firecraft_ui::app::capability::{reason_text, why_not};
use firecraft_ui::app::{
    Libraries, MotionChoice, Preferences, Section, System, build_name, trademark_notice,
};
use firecraft_ui::appearance::{Density, Look, Motion, ThemeChoice};

fn settings(rig: &Rig, width: f32) -> Shell {
    let mut harness = rig.mount(width);
    click(&mut harness, "Settings");
    harness
}

fn search(harness: &mut Shell, text: &str) {
    let field = harness.get_by_role_and_label(Role::TextInput, "Search settings");
    field.focus();
    field.type_text(text);
    harness.run_ok();
}

fn section_shown(harness: &Shell, section: Section) -> bool {
    has(harness, Role::Group, &section.title())
}

#[test]
fn settings_is_one_screen_with_the_six_sections_and_a_default_and_reset_for_each_setting() {
    covers!(UI: "UX-164");
    let harness = settings(&Rig::new(), 1280.0);
    for section in Section::ALL {
        assert!(section_shown(&harness, section), "no section {section:?}");
    }
    for (setting, default, reset) in [
        ("Theme", "Default: System", "Reset theme"),
        ("Density", "Default: Comfortable", "Reset density"),
        ("Interface scale", "Default: 100%", "Reset interface scale"),
        ("Motion", "Default: Follow the system", "Reset motion"),
    ] {
        assert!(shows(&harness, setting), "no {setting}");
        assert!(shows(&harness, default), "{setting}: no default");
        assert!(has(&harness, Role::Button, reset), "{setting}: no reset");
    }
    // A section without settings says so, with no control in it.
    assert!(shows(
        &harness,
        "There are no behavior settings in this version yet."
    ));
}

#[test]
fn each_setting_changes_at_once_and_its_reset_restores_the_default() {
    covers!(UI: "UX-164", "UX-061");
    let mut harness = settings(&Rig::new(), 1280.0);
    for choice in ["Dark", "Compact", "Reduced"] {
        activate(&mut harness, Role::RadioButton, choice);
    }
    activate(&mut harness, Role::Button, "Larger interface");
    let chosen = harness.state().0.preferences();
    assert_eq!(chosen.theme, ThemeChoice::Dark);
    assert_eq!(chosen.density, Density::Compact);
    assert_eq!(chosen.motion, MotionChoice::Reduced);
    assert!((chosen.scale - 1.1).abs() < 1e-3, "{}", chosen.scale);
    assert!(harness.ctx.global_style().visuals.dark_mode);
    assert_eq!(Look::of(&harness.ctx).density, Density::Compact);

    for reset in [
        "Reset theme",
        "Reset density",
        "Reset motion",
        "Reset interface scale",
    ] {
        activate(&mut harness, Role::Button, reset);
    }
    assert_eq!(harness.state().0.preferences(), Preferences::default());
    assert_eq!(Look::of(&harness.ctx).density, Density::Comfortable);
}

#[test]
fn the_search_shows_only_what_matches_and_says_when_nothing_does() {
    covers!(UI: "UX-164", "UX-160");
    let mut harness = settings(&Rig::new(), 1280.0);
    search(&mut harness, "density");
    assert!(shows(&harness, "Density"));
    assert!(!shows(&harness, "Theme"), "Theme does not match");
    assert!(section_shown(&harness, Section::Appearance));
    assert!(!section_shown(&harness, Section::Behavior));
    assert!(!section_shown(&harness, Section::About));

    // A section's title shows the whole section.
    let mut harness = settings(&Rig::new(), 1280.0);
    search(&mut harness, "privacy");
    assert!(section_shown(&harness, Section::Privacy));
    assert!(!section_shown(&harness, Section::Appearance));

    // Nothing found: the empty state, and the action that begins again.
    let mut harness = settings(&Rig::new(), 1280.0);
    search(&mut harness, "qqqq");
    assert!(shows(&harness, "No setting matches “qqqq”"));
    click(&mut harness, "Show every setting");
    for section in Section::ALL {
        assert!(section_shown(&harness, section), "{section:?}");
    }
}

#[test]
fn a_motion_choice_wins_over_the_system_and_following_the_system_follows_it() {
    covers!(UI: "UX-164", "UX-125");
    let mut rig = Rig::new();
    rig.system = System {
        motion: Motion::Reduced,
        ..System::default()
    };
    rig.preferences.motion = MotionChoice::Full;
    let mut harness = rig.mount(1280.0);
    assert_eq!(
        Look::of(&harness.ctx).motion,
        Motion::Full,
        "the choice wins"
    );
    // The system changing does not overwrite the choice.
    harness.state_mut().1.motion = Motion::Full;
    harness.run_ok();
    harness.state_mut().1.motion = Motion::Reduced;
    harness.run_ok();
    assert_eq!(Look::of(&harness.ctx).motion, Motion::Full);
    assert_eq!(harness.state().0.preferences().motion, MotionChoice::Full);

    let mut preferences = harness.state().0.preferences();
    preferences.motion = MotionChoice::System;
    harness.state_mut().0.set_preferences(preferences);
    harness.run_ok();
    assert_eq!(
        Look::of(&harness.ctx).motion,
        Motion::Reduced,
        "follows again"
    );
}

#[test]
fn about_shows_version_build_licenses_and_the_trademark_notice() {
    covers!(UI: "UX-166", "PRD-041");
    let mut harness = settings(&Rig::new(), 1280.0);
    click(&mut harness, "Menu");
    harness
        .get_by_role_and_label(Role::MenuItem, "About FireCraft")
        .click();
    harness.run_ok();
    for text in [
        common::VERSION,
        "0123456789ab",
        "MIT license",
        "Apache License, Version 2.0",
        "Inter 4.001, under the SIL Open Font License 1.1",
        "JetBrains Mono 2.211, under the SIL Open Font License 1.1",
        "Lucide icons 1.94.0, under the ISC license",
        "Inter license",
        "JetBrains Mono license",
        "Lucide license",
        "Show the libraries",
    ] {
        assert!(shows(&harness, text), "About lacks {text}");
    }
    assert!(shows(&harness, &trademark_notice()));
    let libraries = Libraries::embedded();
    assert!(
        shows(
            &harness,
            &format!(
                "{} Rust libraries are compiled into FireCraft, each under the license shown \
                 with it.",
                libraries.entries.len()
            )
        ),
        "no count of libraries"
    );
    // A license text opens on demand.
    activate_label(&mut harness, "MIT license");
    assert!(
        harness
            .query_all_by_label_contains("Permission is hereby granted")
            .next()
            .is_some()
    );
    activate_label(&mut harness, "Show the libraries");
    let egui = libraries
        .entries
        .iter()
        .find(|library| library.name == "egui")
        .expect("egui is listed");
    assert!(shows(&harness, &format!("egui {}", egui.version)));
}

#[test]
fn a_build_without_a_commit_is_a_development_build() {
    covers!(UI: "UX-166");
    assert_eq!(build_name("unknown"), "Development build");
    assert_eq!(build_name(""), "Development build");
    assert_eq!(build_name(common::COMMIT), "0123456789ab");
    assert_eq!(build_name("abc"), "abc");
    let mut rig = Rig::new();
    rig.commit = "unknown";
    let harness = settings(&rig, 1280.0);
    assert!(shows(&harness, "Development build"));
}

#[test]
fn the_list_of_libraries_is_read_without_panicking_on_a_bad_line() {
    covers!("UX-166");
    let libraries = Libraries::parse(
        "# a comment\n\nserde\t1.0.0\tMIT OR Apache-2.0\nno tabs here\n\t1.0\tMIT\na\tb\tc\td\n\
         x\t\tMIT\nlast\t2.0.0\tISC\r\n",
    );
    let names: Vec<&str> = libraries.entries.iter().map(|entry| entry.name).collect();
    assert_eq!(names, ["serde", "last"]);
    assert_eq!(libraries.entries[1].license, "ISC");
    assert_eq!(libraries.unreadable, 4);
    assert!(Libraries::parse("").entries.is_empty());
    // The generated list reads whole.
    let embedded = Libraries::embedded();
    assert_eq!(embedded.unreadable, 0);
    assert!(embedded.entries.len() > 100, "{}", embedded.entries.len());
}

#[test]
fn while_the_engine_works_about_shows_its_loading_state() {
    covers!(UI: "UX-160");
    let rig = Rig::new();
    // The engine's tasks have not run: `app.info` has not answered.
    let mut harness = rig.mount_sized(1280.0, 720.0);
    click(&mut harness, "Settings");
    assert!(has(
        &harness,
        Role::ProgressIndicator,
        "Reading the version and build"
    ));
    assert!(has(&harness, Role::Status, "Loading"));
    assert!(!shows(&harness, "0123456789ab"));
    rig.spawner.run_until_stalled();
    harness.run_ok();
    assert!(!has(
        &harness,
        Role::ProgressIndicator,
        "Reading the version and build"
    ));
    assert!(shows(&harness, "0123456789ab"));
}

#[test]
fn when_the_engine_fails_about_shows_the_error_and_says_it_is_partial() {
    covers!(UI: "UX-160");
    let mut rig = Rig::new();
    rig.with_commands = false;
    let harness = settings(&rig, 1280.0);
    assert!(has(
        &harness,
        Role::Alert,
        "The version and build of FireCraft could not be read."
    ));
    assert!(shows(
        &harness,
        "Part of About could not be read: the version and the build are missing."
    ));
    // The rest of About is there.
    assert!(shows(&harness, "MIT license"));
    assert!(shows(&harness, &trademark_notice()));
}

#[test]
fn the_start_screen_is_an_empty_state_that_leads_to_adding_a_connection() {
    covers!(UI: "UX-160");
    let mut harness = Rig::new().mount(1280.0);
    assert!(shows(&harness, "No connections yet"));
    assert!(shows(&harness, "Nothing to browse yet"));
    assert!(!shows(
        &harness,
        "Adding a connection is not available in this preview yet."
    ));
    click(&mut harness, "Add connection");
    assert!(shows(
        &harness,
        "Adding a connection is not available in this preview yet."
    ));
}

#[test]
fn settings_say_why_they_last_only_for_the_session() {
    covers!(UI: "ARC-022", "PRD-003");
    let notice = "Keeping your settings after FireCraft closes is not available: this version of \
                  FireCraft does not have it yet.";
    let harness = settings(&Rig::new(), 1280.0);
    assert!(has(&harness, Role::Status, notice));
    // Where the store works, nothing is said.
    let mut rig = Rig::new();
    rig.capabilities = rig
        .capabilities
        .clone()
        .with(PortKind::KvStore, None, Support::Supported);
    let harness = settings(&rig, 1280.0);
    assert!(!shows(&harness, notice));
}

#[test]
fn about_lists_what_this_platform_cannot_do_and_why() {
    covers!(UI: "ARC-022", "PRD-003");
    let mut rig = Rig::new();
    rig.platform = PlatformKind::Web;
    rig.capabilities = rig.capabilities.clone().with(
        PortKind::Process,
        None,
        Support::Unsupported(reasons::BROWSER_CANNOT_RUN_PROGRAMS),
    );
    let harness = settings(&rig, 1280.0);
    assert!(shows(&harness, "Running programs"));
    assert!(shows(
        &harness,
        "Not available: a web page cannot start programs on your computer."
    ));
    assert!(!shows(&harness, "Network requests"), "it works");
}

#[test]
fn every_reason_an_adapter_gives_is_put_into_words() {
    covers!("ARC-022", "PRD-003");
    for (code, words) in [
        (
            reasons::NOT_BUILT_YET,
            "this version of FireCraft does not have it yet",
        ),
        (
            reasons::BROWSER_CANNOT_RUN_PROGRAMS,
            "a web page cannot start programs on your computer",
        ),
        (
            reasons::BROWSER_CANNOT_LISTEN,
            "a web page cannot accept connections from other programs",
        ),
        (
            reasons::REDIRECT_HIDDEN_BY_BROWSER,
            "the browser hides where a redirect leads, so FireCraft cannot check it first",
        ),
    ] {
        assert_eq!(reason_text(code), words);
    }
    // A reason the interface does not know yet is still shown, with its code.
    let unknown = reason_text(error_code!("platform.something_new"));
    assert!(unknown.contains("platform.something_new"), "{unknown}");
    // Nothing is assumed to work without the adapter saying so.
    let empty = CapabilityReport::new();
    assert!(why_not(&empty, PortKind::KvStore, None).is_some());
    let works = empty.with(PortKind::KvStore, None, Support::Supported);
    assert!(why_not(&works, PortKind::KvStore, None).is_none());
}

#[test]
fn settings_and_about_have_no_node_without_a_role_or_a_name() {
    covers!(UI: "UX-120", "UX-164", "UX-166");
    for width in [360.0, 1920.0] {
        let mut harness = settings(&Rig::new(), width);
        activate_label(&mut harness, "Show the libraries");
        activate_label(&mut harness, "MIT license");
        let problems = firecraft_testkit::ui::tree::problems(&harness);
        assert!(problems.is_empty(), "{width}: {problems:#?}");
    }
}
