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

use common::{Rig, Saved, Shell, activate, activate_label, click, has, settle, shows};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_model::error_code;
use firecraft_ports::capability::reasons;
use firecraft_ports::{CapabilityReport, PlatformKind, PortKind, Support};
use firecraft_testkit::covers;
use firecraft_testkit::ui::keyboard::{focused, press, press_with};
use firecraft_ui::app::capability::{reason_text, why_not};
use firecraft_ui::app::{
    Libraries, MotionChoice, Preferences, Section, System, build_name, trademark_notice,
};
use firecraft_ui::appearance::{Density, Look, LookOf as _, Motion, ThemeChoice};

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
        (
            "Time zone",
            "Default: Your system's time zone",
            "Reset time zone",
        ),
        ("Clock", "Default: As your system shows it", "Reset clock"),
        (
            "Find emulators at start",
            "Default: On",
            "Reset finding emulators at start",
        ),
        (
            "Emulator Hub port",
            "Default: 4400",
            "Reset Emulator Hub port",
        ),
        (
            "Emulator UI port",
            "Default: 4000",
            "Reset Emulator UI port",
        ),
    ] {
        assert!(shows(&harness, setting), "no {setting}");
        assert!(shows(&harness, default), "{setting}: no default");
        assert!(has(&harness, Role::Button, reset), "{setting}: no reset");
    }
    // A section without settings says so, with no control in it.
    assert!(shows(
        &harness,
        "There are no safety settings in this version yet."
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
        motion: Some(Motion::Reduced),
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
    harness.state_mut().1.motion = Some(Motion::Full);
    harness.run_ok();
    harness.state_mut().1.motion = Some(Motion::Reduced);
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
fn the_trademark_notice_in_about_is_the_one_the_readme_carries() {
    covers!("PRD-041");
    // The macOS bundle's credits take the notice from the README, so the three cannot differ.
    let readme = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../README.md"))
        .expect("the repository's README");
    let flat = readme.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains(&trademark_notice()),
        "the README does not carry the trademark notice that About shows"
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
        "Space Grotesk 2.000, under the SIL Open Font License 1.1",
        "Inter 4.001, under the SIL Open Font License 1.1",
        "DM Mono 1.000, under the SIL Open Font License 1.1",
        "Lucide icons 1.94.0, under the ISC license",
        "Space Grotesk license",
        "Inter license",
        "DM Mono license",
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
                "{} Rust libraries are compiled into FireCraft's apps across all platforms, each \
                 under the license shown with it.",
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
    assert!(
        libraries
            .entries
            .iter()
            .any(|library| library.name == "egui")
    );
    // The rows in view are listed by name and version, with the license, out of the whole list.
    harness.get_by_label("Show the libraries").scroll_to_me();
    harness.run_ok();
    let first = &libraries.entries[0];
    // The row's name says the license as the row shows it, so a screen reader that follows the
    // current row says it too; the words drawn in the row are hidden from it, so that nothing
    // is read twice.
    let name = format!("{} {}, {}", first.name, first.version, first.license);
    let row = harness.get_by_role_and_label(Role::ListItem, &name);
    assert_eq!(
        row.accesskit_node().data().size_of_set(),
        Some(libraries.entries.len())
    );
    assert!(shows(&harness, &first.license));
    // A label's text is its node's value, not its name: both are what a screen reader says.
    let under = row
        .children_recursive()
        .map(|node| node.accesskit_node())
        .filter(|node| !node.is_hidden())
        .filter_map(|node| node.label().or_else(|| node.value()))
        .collect::<Vec<String>>();
    assert!(under.is_empty(), "read again under the row: {under:?}");
    assert!(shows(
        &harness,
        "The full texts of the licenses of everything this app contains are in the file \
         THIRD-PARTY-LICENSES.txt, installed with the app."
    ));
}

#[test]
fn on_the_web_about_says_the_license_file_comes_with_each_release() {
    // The web app is a page and installs nothing: the file is among a release's downloads.
    covers!(UI: "UX-166");
    let mut rig = Rig::new();
    rig.platform = PlatformKind::Web;
    let harness = settings(&rig, 1280.0);
    assert!(shows(
        &harness,
        "The full texts of the licenses of everything this app contains are in the file \
         THIRD-PARTY-LICENSES.txt, which comes with it among the downloads of each FireCraft \
         release."
    ));
    assert!(
        harness
            .query_all_by_label_contains("installed with the app")
            .next()
            .is_none(),
        "the web app says a file is installed with it"
    );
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
    // Borrowed text, not only text compiled in; a line with a column more than the three it
    // needs is read, its extra column left aside.
    let text = String::from(
        "# a comment\n\nserde\t1.0.0\tMIT OR Apache-2.0\nno tabs here\n\t1.0\tMIT\na\tb\tc\td\n\
         x\t\tMIT\nlast\t2.0.0\tISC\textra\tcolumns\r\n",
    );
    let libraries = Libraries::parse(&text);
    drop(text);
    let names: Vec<&str> = libraries
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(names, ["serde", "a", "last"]);
    assert_eq!(libraries.entries[1].license, "c");
    assert_eq!(libraries.entries[2].license, "ISC");
    assert_eq!(libraries.unreadable, 3);
    assert!(Libraries::parse("").entries.is_empty());
    // The generated list reads whole.
    let embedded = Libraries::embedded();
    assert_eq!(embedded.unreadable, 0);
    assert!(embedded.entries.len() > 100, "{}", embedded.entries.len());
}

/// A list of `count` synthetic libraries, every tenth with a license long enough to wrap.
fn synthetic_libraries(count: usize) -> Libraries {
    let mut text = String::new();
    for index in 0..count {
        let license = if index % 10 == 0 {
            "(Apache-2.0 OR MIT) AND BSD-3-Clause AND ISC AND Unicode-3.0 AND Zlib AND MPL-2.0"
        } else {
            "MIT OR Apache-2.0"
        };
        text.push_str(&format!(
            "synthetic-library-{index}\t1.{index}.0\t{license}\n"
        ));
    }
    Libraries::parse(&text)
}

/// The rows of the library list in the accessibility tree.
fn library_rows(harness: &Shell) -> Vec<String> {
    harness
        .query_all_by_role(Role::ListItem)
        .filter_map(|node| node.accesskit_node().label())
        .filter(|label| label.starts_with("synthetic-library-"))
        .collect()
}

#[test]
fn a_long_list_of_libraries_lays_out_only_the_rows_in_view() {
    covers!(UI: "UX-166", "ARC-040", "UX-120");
    let rig = Rig::new();
    let mut harness = rig.mount_with(1280.0, 720.0, |app| {
        app.with_libraries(synthetic_libraries(10_000))
    });
    click(&mut harness, "Settings");
    activate_label(&mut harness, "Show the libraries");
    // Scrolled to the list: a window's worth of rows is laid out, not ten thousand.
    harness.get_by_label("Show the libraries").scroll_to_me();
    harness.run_ok();
    let rows = library_rows(&harness);
    assert!(!rows.is_empty(), "no row of the list is shown");
    assert!(rows.len() < 60, "{} rows laid out", rows.len());
    // Each row says where it is in the whole list, so a screen reader announces "1 of 10000".
    let first = harness
        .query_all_by_role(Role::ListItem)
        .find(|node| node.accesskit_node().label().as_deref() == Some(rows[0].as_str()))
        .unwrap();
    let data = first.accesskit_node();
    assert_eq!(data.data().size_of_set(), Some(10_000));
    assert!(data.data().position_in_set().is_some());
    // Scrolled to the end of the list, as assistive technology scrolls to what follows it,
    // the last rows are there to be read, and still only a window of them.
    harness
        .get_by_label_contains("The full texts of the licenses of everything this app contains")
        .scroll_to_me();
    harness.run_ok();
    let rows = library_rows(&harness);
    assert!(
        rows.iter()
            .any(|row| row.starts_with("synthetic-library-9999 ")),
        "the last row is not reachable: {rows:?}"
    );
    assert!(rows.len() < 60, "{} rows laid out", rows.len());
    let problems = firecraft_testkit::ui::tree::problems(&harness);
    assert!(problems.is_empty(), "{problems:#?}");
}

/// Settings at `width` by 720 with About's list of `libraries` open and scrolled to.
fn open_list(rig: &Rig, width: f32, libraries: Libraries) -> Shell {
    let mut harness = rig.mount_with(width, 720.0, |app| app.with_libraries(libraries));
    click(&mut harness, "Settings");
    activate_label(&mut harness, "Show the libraries");
    harness.get_by_label("Show the libraries").scroll_to_me();
    harness.run_ok();
    harness
}

/// The node of the library list.
fn list_node(harness: &Shell) -> egui_kittest::Node<'_> {
    harness.get_by_role_and_label(Role::List, "Rust libraries")
}

/// The row the accessibility tree reports as focused: its name, position and the size of the
/// set.
fn focused_row(harness: &Shell) -> Option<(String, usize, usize)> {
    harness
        .query_all_by_role(Role::ListItem)
        .map(|node| node.accesskit_node())
        .find(|node| node.is_focused())
        .map(|node| {
            (
                node.label().unwrap_or_default(),
                node.data().position_in_set().unwrap_or(0),
                node.data().size_of_set().unwrap_or(0),
            )
        })
}

/// The position of the focused row.
fn focused_position(harness: &Shell) -> usize {
    focused_row(harness).expect("a row has the focus").1
}

/// Asserts that the list and everything in it has bounds, and that fewer than 80 rows are laid
/// out.
fn assert_list_laid_out(harness: &Shell, when: &str) {
    let list = list_node(harness);
    assert!(
        list.accesskit_node().bounding_box().is_some(),
        "{when}: list"
    );
    for node in list.children_recursive() {
        let node = node.accesskit_node();
        assert!(
            node.bounding_box().is_some(),
            "{when}: {:?} {:?} has no bounds",
            node.role(),
            node.label()
        );
    }
    let rows = library_rows(harness).len();
    assert!(rows < 80, "{when}: {rows} rows laid out");
}

#[test]
fn the_keyboard_and_a_screen_reader_reach_every_row_of_a_long_list() {
    covers!(UI: "UX-121", "UX-166", "UX-120", "ARC-040");
    let rig = Rig::new();
    let mut harness = open_list(&rig, 1280.0, synthetic_libraries(2000));
    // One stop in the Tab order: from the header into the list, on its first row.
    harness.get_by_label("Show the libraries").focus();
    harness.run_ok();
    press(&mut harness, Key::Tab);
    assert_eq!(
        focused_row(&harness),
        Some((
            "synthetic-library-0 1.0.0, (Apache-2.0 OR MIT) AND BSD-3-Clause AND ISC AND \
             Unicode-3.0 AND Zlib AND MPL-2.0"
                .to_owned(),
            1,
            2000
        ))
    );
    assert_list_laid_out(&harness, "first row");
    let window = harness.ctx.content_rect();
    let in_window = |harness: &Shell| {
        let row = harness
            .query_all_by_role(Role::ListItem)
            .find(|node| node.accesskit_node().is_focused())
            .unwrap();
        window.contains_rect(row.rect())
    };

    // End and Home.
    press(&mut harness, Key::End);
    assert_eq!(
        focused_row(&harness),
        Some((
            "synthetic-library-1999 1.1999.0, MIT OR Apache-2.0".to_owned(),
            2000,
            2000
        ))
    );
    harness.step();
    assert!(
        in_window(&harness),
        "the last row is not scrolled into view"
    );
    assert_list_laid_out(&harness, "End");
    press(&mut harness, Key::Home);
    assert_eq!(focused_position(&harness), 1);
    harness.step();
    assert!(
        in_window(&harness),
        "the first row is not scrolled into view"
    );

    // A page: about as many rows as the view holds.
    let workspace = harness
        .state()
        .0
        .region_rect(firecraft_ui::app::Region::Workspace)
        .unwrap();
    let in_view = harness
        .query_all_by_role(Role::ListItem)
        .filter(|node| workspace.intersects(node.rect()))
        .count();
    press(&mut harness, Key::PageDown);
    let paged = focused_position(&harness) - 1;
    assert!(
        (in_view / 2..=in_view + 2).contains(&paged),
        "PageDown moved {paged} rows; the view holds {in_view}"
    );
    harness.step();
    assert!(
        in_window(&harness),
        "the row a page on is not scrolled into view"
    );
    press(&mut harness, Key::PageUp);
    assert_eq!(focused_position(&harness), 1, "PageUp did not come back");

    // Down from the first row visits every row in order, scrolling as it goes.
    for press_count in 1..2000_usize {
        harness.key_press(Key::ArrowDown);
        harness.step();
        if press_count <= 50 || press_count % 250 == 0 || press_count == 1999 {
            assert_eq!(
                focused_position(&harness),
                press_count + 1,
                "Down {press_count}"
            );
            assert_list_laid_out(&harness, &format!("Down {press_count}"));
        }
    }
    let (name, position, size) = focused_row(&harness).unwrap();
    assert_eq!((position, size), (2000, 2000));
    assert!(name.starts_with("synthetic-library-1999 "), "{name}");
    harness.run_ok();
    assert!(
        in_window(&harness),
        "the last row is not scrolled into view"
    );
    // The page scrolled away from the current row, as a pointer scrolls it: the row stays laid
    // out, focused and in the tree.
    harness.get_by_label("Show the libraries").scroll_to_me();
    harness.run_ok();
    harness.step();
    assert!(!in_window(&harness), "the page did not scroll away");
    assert_eq!(
        focused_position(&harness),
        2000,
        "the current row left the tree"
    );
    assert_list_laid_out(&harness, "scrolled away");
    press(&mut harness, Key::ArrowDown);
    assert_eq!(focused_position(&harness), 2000, "Down went past the end");
    press(&mut harness, Key::ArrowUp);
    assert_eq!(focused_position(&harness), 1999);

    // Tab leaves the list, and Shift+Tab comes back to the same row; Shift+Tab from the list
    // goes back to the header.
    press(&mut harness, Key::Tab);
    assert!(focused_row(&harness).is_none(), "Tab stayed in the list");
    assert!(focused(&harness).is_some(), "Tab left the focus on nothing");
    press_with(&mut harness, Modifiers::SHIFT, Key::Tab);
    assert_eq!(
        focused_position(&harness),
        1999,
        "Shift+Tab did not come back"
    );
    press_with(&mut harness, Modifiers::SHIFT, Key::Tab);
    assert!(focused_row(&harness).is_none());
    assert!(
        harness.get_by_label("Show the libraries").is_focused(),
        "Shift+Tab did not go back to the header"
    );
    let problems = firecraft_testkit::ui::tree::problems(&harness);
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn a_click_on_a_row_makes_it_current_without_a_focus_ring() {
    covers!(UI: "UX-121", "UX-166");
    let rig = Rig::new();
    let mut harness = open_list(&rig, 1280.0, synthetic_libraries(2000));
    let row = harness.get_by_role_and_label(
        Role::ListItem,
        "synthetic-library-3 1.3.0, MIT OR Apache-2.0",
    );
    let target = row.accesskit_node().locate().0;
    row.click();
    harness.run_ok();
    assert_eq!(focused(&harness), None, "a click left a focus ring");
    assert_eq!(
        list_node(&harness)
            .accesskit_node()
            .data()
            .active_descendant(),
        Some(target),
        "the clicked row is not current"
    );
    // The keyboard goes on from there.
    harness.get_by_label("Show the libraries").focus();
    harness.run_ok();
    press(&mut harness, Key::Tab);
    assert_eq!(focused_position(&harness), 4);
}

/// The top of each library row in view, from the top of the first row of `harness`'s list in
/// view that `other` also shows, by row name.
fn row_offsets(harness: &Shell, other: &Shell) -> Vec<(String, f32)> {
    let tops = |harness: &Shell| -> Vec<(String, f32)> {
        harness
            .query_all_by_role(Role::ListItem)
            .map(|node| (node.accesskit_node().label().unwrap(), node.rect().top()))
            .collect()
    };
    let (mine, theirs) = (tops(harness), tops(other));
    let common: Vec<&(String, f32)> = mine
        .iter()
        .filter(|(name, _)| theirs.iter().any(|(other, _)| other == name))
        .collect();
    let base = common.first().expect("the two lists share a row").1;
    common
        .into_iter()
        .map(|(name, top)| (name.clone(), top - base))
        .collect()
}

/// Asserts that the rows of `changed` lie as those of `fresh`, a list mounted in the state
/// `changed` was brought to.
fn assert_same_pitch(changed: &Shell, fresh: &Shell, how: &str) {
    let (a, b) = (row_offsets(changed, fresh), row_offsets(fresh, changed));
    assert!(a.len() > 3, "{how}: {} rows in common", a.len());
    for ((name, top), (_, fresh_top)) in a.iter().zip(&b) {
        assert!(
            (top - fresh_top).abs() < 0.5,
            "{how}: {name} lies at {top}, and at {fresh_top} in a fresh list"
        );
    }
}

#[test]
fn the_list_measures_its_rows_again_when_the_density_or_the_width_changes() {
    covers!(UI: "UX-166", "UX-040");
    // A change of density with the list open.
    let rig = Rig::new();
    let mut changed = open_list(&rig, 1280.0, synthetic_libraries(200));
    activate(&mut changed, Role::RadioButton, "Compact");
    changed.get_by_label("Show the libraries").scroll_to_me();
    changed.run_ok();
    let mut compact = Rig::new();
    compact.preferences.density = Density::Compact;
    let fresh = open_list(&compact, 1280.0, synthetic_libraries(200));
    assert_same_pitch(&changed, &fresh, "Compact");

    // A resize to a width where the long licenses wrap.
    let rig = Rig::new();
    let mut changed = open_list(&rig, 1280.0, synthetic_libraries(200));
    common::resize(&mut changed, 400.0, 720.0);
    changed.get_by_label("Show the libraries").scroll_to_me();
    changed.run_ok();
    let fresh = open_list(&Rig::new(), 400.0, synthetic_libraries(200));
    assert_same_pitch(&changed, &fresh, "400 wide");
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
    // Opening About again asks again, and the panel says so.
    assert!(shows(
        &harness,
        "Open About again to retry. If this happens again, report it with the details below."
    ));
    assert!(
        harness
            .query_all_by_label_contains("Restart FireCraft")
            .next()
            .is_none()
    );
    // The rest of About is there.
    assert!(shows(&harness, "MIT license"));
    assert!(shows(&harness, &trademark_notice()));
}

#[test]
fn the_start_screen_is_an_empty_state_that_leads_to_adding_a_connection() {
    covers!(UI: "UX-160");
    let rig = Rig::with_saved(&Saved::new());
    let mut harness = rig.mount(1280.0);
    settle(&rig, &mut harness);
    assert!(shows(&harness, "No projects yet"));
    assert!(shows(&harness, "Nothing to browse yet"));
    assert!(!has(&harness, Role::Dialog, "Add connection"));
    click(&mut harness, "Add project");
    harness.run_ok();
    assert!(has(&harness, Role::Dialog, "Add connection"));
}

#[test]
fn settings_say_why_they_last_only_for_the_session() {
    covers!(UI: "ARC-022", "PRD-003");
    // A program without a store says so once, with the reason.
    let notice = "Changes to settings last until FireCraft closes, because this copy of FireCraft \
                  keeps no saved data. The settings that FireCraft reads from your saved data \
                  cannot be changed meanwhile.";
    let harness = settings(&Rig::new(), 1280.0);
    assert!(has(&harness, Role::Status, notice));
    assert!(shows(
        &harness,
        "This copy of FireCraft keeps nothing on this device: your settings last until it closes."
    ));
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

/// The web app has no "Find emulators at start": in its place Settings says so and why, in the
/// words of the other sentences that say a feature is missing here; the command palette still
/// leaves the setting out, and the desktop app shows the setting itself (CON-117, CON-030).
#[test]
fn on_the_web_settings_say_why_emulators_are_not_found_at_start() {
    covers!(UI: "PRD-003");
    let why = "Find emulators at start is not available: a browser may ask you for permission \
               before a web page reaches this computer, so the web app looks for emulators only \
               when you ask.";
    let web = || {
        let mut rig = Rig::new();
        rig.platform = PlatformKind::Web;
        rig
    };
    let mut harness = settings(&web(), 1280.0);
    assert!(has(&harness, Role::Status, why));
    assert!(!shows(&harness, "Find emulators at start"));
    assert!(!has(
        &harness,
        Role::Button,
        "Reset finding emulators at start"
    ));
    // The search finds the sentence where it finds the setting.
    search(&mut harness, "emulators at start");
    assert!(has(&harness, Role::Status, why));
    // The palette lists no such setting.
    let mut harness = web().mount(1280.0);
    press_with(&mut harness, Modifiers::COMMAND, Key::K);
    harness.run_ok();
    harness.event(egui::Event::Text("emulator".to_owned()));
    harness.run_ok();
    let listed: Vec<String> = harness
        .query_all_by_role(Role::ListBoxOption)
        .filter_map(|node| node.accesskit_node().label())
        .collect();
    assert!(
        listed
            .iter()
            .any(|entry| entry == "Emulator Hub port, Setting"),
        "{listed:?}"
    );
    assert!(
        !listed
            .iter()
            .any(|entry| entry.starts_with("Find emulators at start")),
        "{listed:?}"
    );

    let desktop = settings(&Rig::new(), 1280.0);
    assert!(shows(&desktop, "Find emulators at start"));
    assert!(!has(&desktop, Role::Status, why));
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
            "the browser follows a redirect before a web page can see its target",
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

/// The text in `text` that did not go through the translation layer, under the pseudo-language
/// `en-XA`, which accents every letter it can: a code (it has an underscore) or a run of three
/// plain letters, which no translated word has.
fn untranslated(text: &str) -> Option<String> {
    if text.contains('_') {
        return Some(text.to_owned());
    }
    let mut run = 0;
    for c in text.chars() {
        run = if c.is_ascii_alphabetic() { run + 1 } else { 0 };
        if run >= 3 {
            return Some(text.to_owned());
        }
    }
    None
}

#[test]
fn every_line_an_adapter_can_report_is_in_words_in_any_language() {
    covers!(UI: "ARC-022", "PRD-003", "ARC-070");
    use firecraft_ports::capability::operations;
    use firecraft_ui::app::capability::operation_name;
    // Each reason and operation the adapters may give has words of its own, never its code.
    for code in reasons::ALL {
        let words = reason_text(code);
        assert!(!words.contains(code.as_str()), "{words}");
    }
    for (port, operation) in operations::ALL {
        let name = operation_name(port, operation);
        assert!(!name.contains(operation), "{name}");
        assert_ne!(name, operation_name(port, "something_new"), "{operation}");
    }
    // Every report the adapters can make (spec 002, section 8): each port, and each operation,
    // absent for each reason. Shown under `en-XA`, no line keeps untranslated text. The
    // adapters' own tests hold their reports to these two lists.
    let pseudo = firecraft_i18n::language("en-XA").expect("the `pseudo` feature is on");
    for code in reasons::ALL {
        let mut report = CapabilityReport::new();
        for port in PortKind::ALL {
            report = report.with(port, None, Support::Unsupported(code));
        }
        for (port, operation) in operations::ALL {
            report = report.with(port, Some(operation), Support::Unsupported(code));
        }
        let mut rig = Rig::new();
        rig.platform = PlatformKind::Web;
        rig.capabilities = report;
        let mut harness = settings(&rig, 1280.0);
        firecraft_i18n::with_language(pseudo, || {
            harness.run_ok();
            // Twice: the second frame is laid out with the first's widths.
            harness.step();
            let list = firecraft_ui::app::capability::list_name();
            let list = harness.get_by_role_and_label(Role::List, &list);
            let lines: Vec<String> = list
                .children_recursive()
                .filter_map(|node| {
                    let node = node.accesskit_node();
                    node.label().or_else(|| node.value())
                })
                .collect();
            let expected = (PortKind::ALL.len() + operations::ALL.len()) * 2;
            assert_eq!(lines.len(), expected, "{code}: {lines:#?}");
            let left: Vec<String> = lines.iter().filter_map(|line| untranslated(line)).collect();
            assert!(left.is_empty(), "{code}: untranslated {left:#?}");
        });
    }
    // The check itself finds what the old list showed.
    assert!(untranslated("Ñéţŵöŕķ ŕéqûéšţš (redirect_target)").is_some());
    assert!(untranslated("[Ñéţŵöŕķ ŕéqûéšţš]").is_none());
}

/// What Settings says where the system's reduced-motion setting could not be read.
const MOTION_UNKNOWN: &str = "FireCraft could not read your system's reduced-motion setting, so \
                              “Follow the system” means full motion.";

/// Settings on a host whose system reports `system`, with the motion choice `choice`: the motion
/// the interface uses, and whether Settings says the system's setting could not be read.
fn motion_with(system: Option<Motion>, choice: MotionChoice) -> (Motion, bool) {
    let mut rig = Rig::new();
    rig.system = System {
        motion: system,
        ..System::default()
    };
    rig.preferences.motion = choice;
    let harness = settings(&rig, 1280.0);
    assert_eq!(harness.state().0.preferences().motion, choice);
    (
        Look::of(&harness.ctx).motion,
        has(&harness, Role::Status, MOTION_UNKNOWN),
    )
}

#[test]
fn where_the_system_asks_for_reduced_motion_following_it_reduces_motion_and_says_nothing() {
    covers!(UI: "UX-125");
    let reduced = Some(Motion::Reduced);
    assert_eq!(
        motion_with(reduced, MotionChoice::System),
        (Motion::Reduced, false)
    );
    // The user's own choice wins.
    assert_eq!(
        motion_with(reduced, MotionChoice::Full),
        (Motion::Full, false)
    );
    assert_eq!(
        motion_with(reduced, MotionChoice::Reduced),
        (Motion::Reduced, false)
    );
}

#[test]
fn where_the_system_asks_for_full_motion_following_it_is_full_motion_and_says_nothing() {
    covers!(UI: "UX-125");
    let full = Some(Motion::Full);
    assert_eq!(
        motion_with(full, MotionChoice::System),
        (Motion::Full, false)
    );
    // The user's own choice wins.
    assert_eq!(
        motion_with(full, MotionChoice::Reduced),
        (Motion::Reduced, false)
    );
    assert_eq!(motion_with(full, MotionChoice::Full), (Motion::Full, false));
}

#[test]
fn where_the_system_setting_could_not_be_read_following_it_is_full_motion_and_settings_say_so() {
    covers!(UI: "UX-125", "UX-164", "PRD-003");
    assert_eq!(
        motion_with(None, MotionChoice::System),
        (Motion::Full, true)
    );
    // The user's own choice wins; the sentence still says what following the system would mean.
    assert_eq!(
        motion_with(None, MotionChoice::Reduced),
        (Motion::Reduced, true)
    );
    assert_eq!(motion_with(None, MotionChoice::Full), (Motion::Full, true));
    // The search finds it with the Motion setting.
    let mut rig = Rig::new();
    rig.system = System {
        motion: None,
        ..System::default()
    };
    let mut harness = settings(&rig, 1280.0);
    search(&mut harness, "motion");
    assert!(shows(&harness, MOTION_UNKNOWN));
}

#[test]
fn the_search_finds_a_setting_by_its_name_description_section_or_any_choice_in_any_case() {
    covers!(UI: "UX-164");
    for (query, found, not_found) in [
        ("compact", "Density", "Theme"),
        ("Comfortable", "Density", "Motion"),
        ("REDUCED", "Motion", "Density"),
        ("full", "Motion", "Theme"),
        ("dark", "Theme", "Density"),
        ("follow the SYSTEM", "Motion", "Density"),
        ("larger interface", "Interface scale", "Theme"),
        ("rows and controls", "Density", "Motion"),
        ("Motion", "Motion", "Density"),
        ("appearance", "Theme", "Trademarks"),
    ] {
        let mut harness = settings(&Rig::new(), 1280.0);
        search(&mut harness, query);
        assert!(shows(&harness, found), "{query}: no {found}");
        assert!(!shows(&harness, not_found), "{query}: {not_found} too");
    }
}

#[test]
fn opening_about_again_retries_what_failed_or_was_cancelled() {
    covers!(UI: "UX-160", "UX-166");
    use firecraft_model::{Category, Error};
    // A cancelled request tells the user to open the view again, which is now what retries.
    let cancelled = firecraft_ui::app::view::cancelled("What failed");
    assert_eq!(cancelled.next_step, "Open this view again to retry.");
    let rig = Rig::new();
    // The engine could not start the request, at start and when Settings first opens (which
    // retries).
    for _ in 0..2 {
        rig.spawner.faults().fail_next(
            firecraft_ports::fakes::FakeSpawner::SPAWN,
            Error::new(Category::Cancelled, error_code!("test.cancelled")),
        );
    }
    let mut harness = rig.mount(1280.0);
    click(&mut harness, "Settings");
    assert!(has(
        &harness,
        Role::Alert,
        "The version and build of FireCraft could not be read."
    ));
    // Opening it again asks again; this time it works.
    click(&mut harness, "Home");
    click(&mut harness, "Settings");
    assert!(has(
        &harness,
        Role::ProgressIndicator,
        "Reading the version and build"
    ));
    rig.spawner.run_until_stalled();
    harness.run_ok();
    assert!(shows(&harness, "0123456789ab"), "not retried");
    assert!(!has(
        &harness,
        Role::Alert,
        "The version and build of FireCraft could not be read."
    ));

    // From the app menu, on Settings already, About retries too.
    let rig = Rig::new();
    for _ in 0..2 {
        rig.spawner.faults().fail_next(
            firecraft_ports::fakes::FakeSpawner::SPAWN,
            Error::new(Category::Cancelled, error_code!("test.cancelled")),
        );
    }
    let mut harness = rig.mount(1280.0);
    click(&mut harness, "Settings");
    rig.spawner.run_until_stalled();
    harness.run_ok();
    assert!(has(
        &harness,
        Role::Alert,
        "The version and build of FireCraft could not be read."
    ));
    click(&mut harness, "Menu");
    activate(&mut harness, Role::MenuItem, "About FireCraft");
    rig.spawner.run_until_stalled();
    harness.run_ok();
    assert!(shows(&harness, "0123456789ab"), "not retried from the menu");
}
