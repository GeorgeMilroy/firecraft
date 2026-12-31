//! Settings: every setting with its default and its reset, the search, what must be confirmed,
//! the saved data, settings files, and About.

use std::time::Duration;

use firecraft_engine::Caller;
use firecraft_engine::commands::data::{
    Clear, ClearParams, DataFamily, EraseAll, EraseParams, Summary, SummaryParams,
};
use firecraft_engine::commands::known_names::{List as KnownNames, ListParams as KnownParams};
use firecraft_engine::commands::settings::{Set, SetParams};
use firecraft_engine::connections::view::Tag;
use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_ports::fakes::{FakeFileSink, FakeFileSource, FakeKeyProtector};
use firecraft_ports::{ClockHours, KeyUnavailable, PlatformKind, Table};
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Setup, Stage, Tree};
use firecraft_ui_core::app::data::{clear_action, family_name};
use firecraft_ui_core::app::settings::Setting;
use serde_json::json;

use crate::activity::creates;
use crate::firestore::{DEFAULT, collection, stocked};
use crate::pictures::{first, furnished, pictures};
use crate::rig::{ACCOUNT, PROJECT, Rig, Saved, window};
use crate::say::{assert_says, enabled, everything, fill, has, says};
use crate::shell::{WIDTHS, is_sound, is_walked, windows};

/// The store's table of records, as the store names it.
pub const RECORDS: Table = Table::new("records");
const LARGE_READ: &str = "Documents a read may reach before FireCraft asks";
pub const SECTIONS: [&str; 6] = [
    "Appearance",
    "Behavior",
    "Safety",
    "Privacy",
    "Data",
    "About",
];

/// A window tall enough to show a section whole, so that a click finds what it wants.
pub fn tall() -> Setup {
    window(1_280.0, 4_000.0)
}

pub fn open(rig: &Rig, setup: Setup, section: &str) -> Stage<AppView> {
    let mut stage = rig.mount(setup);
    rig.press(&mut stage, "secondary-,");
    rig.click(&mut stage, "Button", section);
    stage
}

pub fn search(rig: &Rig, stage: &mut Stage<AppView>, text: &str) {
    fill(rig, stage, "Search settings", text);
}

pub fn export(rig: &Rig, stage: &mut Stage<AppView>) -> String {
    let (sink, contents) = FakeFileSink::new();
    rig.picker.choose_save(Some(sink));
    rig.click(stage, "Button", "Export settings");
    rig.click(stage, "Button", "Choose the file…");
    String::from_utf8(contents.get().expect("a file was written")).unwrap()
}

pub fn import(rig: &Rig, stage: &mut Stage<AppView>, contents: &str) {
    let file = FakeFileSource::new("laptop.json", contents.as_bytes().to_vec());
    rig.picker.choose_files(vec![file]);
    rig.click(stage, "Button", "Import settings");
}

/// Whether the dialog that is open says `text`.
fn in_dialog(stage: &mut Stage<AppView>, text: &str) -> bool {
    let tree = stage.tree();
    let is_dialog = |role: &str| role == "Dialog" || role == "AlertDialog";
    let dialog = tree.nodes.iter().rfind(|node| is_dialog(&node.role));
    let dialog = dialog.expect("a dialog is open");
    let mut inside = tree
        .nodes
        .iter()
        .filter(|node| tree.is_inside(node, dialog));
    inside.any(|node| node.name.contains(text) || node.description.contains(text))
}

fn no_dialog(stage: &mut Stage<AppView>) -> bool {
    let tree = stage.tree();
    tree.all("Dialog").chain(tree.all("AlertDialog")).count() == 0
}

/// The change of `key` that another caller of the engine makes.
pub fn change_elsewhere(rig: &Rig, key: &str, value: serde_json::Value) {
    let params = SetParams {
        key: key.to_owned(),
        value,
    };
    let engine = rig.engine.by(Caller::Cli);
    let running = engine.call_confirming::<Set>(params, vec![key.to_owned()]);
    rig.spawner.run_until_stalled();
    drop(running);
}

#[test]
fn each_section_in_every_window() {
    covers!(UI: "UX-046", "UX-064", "UX-122");
    let rig = Rig::open();
    let mut stage = rig.mount(first());
    rig.press(&mut stage, "secondary-,");
    for (section, name) in [
        ("Appearance", "settings-appearance"),
        ("Behavior", "settings-behavior"),
        ("Safety", "settings-safety"),
        ("Privacy", "settings-privacy"),
        ("Data", "settings-data"),
        ("About", "settings-about"),
    ] {
        rig.click(&mut stage, "Button", section);
        pictures(&rig, &mut stage, name, false);
    }
}

#[test]
fn every_section_speaks_and_is_walked_with_the_keyboard() {
    covers!(UI: "UX-044", "UX-121");
    let rig = furnished();
    for section in SECTIONS {
        let mut stage = open(&rig, window(WIDTHS[0], 900.0), section);
        for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
            rig.adapt(&mut stage, setup);
            is_sound(section, setup, &mut stage);
        }
        let mut stage = open(&rig, window(WIDTHS[3], 900.0), section);
        is_walked(section, WIDTHS[3], &mut stage);
    }
}

#[test]
fn each_setting_shows_its_default_and_goes_back_to_it() {
    covers!(UI: "UX-164");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Appearance");
    assert_says(&mut stage, "Default: System");
    assert!(!enabled(&mut stage, "Reset density"));
    rig.click(&mut stage, "RadioButton", "Compact");
    assert_eq!(rig.setting("appearance.density"), "compact");
    rig.click(&mut stage, "Button", "Reset density");
    assert_eq!(rig.setting("appearance.density"), "comfortable");
    assert!(!enabled(&mut stage, "Reset density"));

    // As many defaults as there are settings, in every section.
    let mut defaults = 0_usize;
    for section in ["Appearance", "Behavior", "Safety", "Data"] {
        rig.click(&mut stage, "Button", section);
        let tree = stage.tree();
        let shown = tree
            .nodes
            .iter()
            .filter(|node| node.name.starts_with("Default: ") && !node.role.is_empty());
        defaults = defaults.saturating_add(shown.count());
    }
    assert_eq!(
        defaults,
        firecraft_ui_core::app::settings::Setting::ALL.len()
    );
}

#[test]
fn a_number_that_does_not_fit_stays_with_its_reason_and_is_not_saved() {
    covers!(UI: "UX-164", "UX-129", "CON-118");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Behavior");
    fill(&rig, &mut stage, "Emulator UI port", "99999");
    rig.press(&mut stage, "enter");
    assert_says(&mut stage, "Enter a port from 1 to 65535.");
    assert_eq!(rig.setting("behavior.emulator_ui_port"), 4_000);
    fill(&rig, &mut stage, "Emulator UI port", "4001");
    // It is applied when the field is left too.
    rig.press(&mut stage, "tab");
    assert!(!says(&mut stage, "Enter a port from 1 to 65535."));
    assert_eq!(rig.setting("behavior.emulator_ui_port"), 4_001);
}

#[test]
fn a_change_the_engine_refuses_goes_back_and_its_row_says_why() {
    covers!(UI: "UX-164", "ARC-040");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Appearance");
    rig.saved.kv.cut_after(0);
    rig.click(&mut stage, "RadioButton", "Compact");
    assert_says(&mut stage, "This was not saved: ");
    assert_says(&mut stage, "fake.kv.cut");
    assert!(
        !enabled(&mut stage, "Reset density"),
        "the default is shown again"
    );
}

#[test]
fn the_search_finds_names_defaults_choices_sections_and_shortcuts() {
    covers!(UI: "UX-164", "UX-142");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Appearance");
    for (text, found, other) in [
        ("DENSITY", "Reset density", "Reset theme"),
        ("24-hour", "Reset clock", "Reset theme"),
        ("4400", "Reset Emulator Hub port", "Reset theme"),
        (
            "safety",
            "Reset when FireCraft asks before a read",
            "Reset theme",
        ),
    ] {
        search(&rig, &mut stage, text);
        assert!(has(&mut stage, "Button", found), "{text}");
        assert!(!has(&mut stage, "Button", other), "{text}");
    }
    search(&rig, &mut stage, "palette");
    assert_says(&mut stage, "Open the command palette: ");
    assert!(!says(&mut stage, "Close the tab: "));
    search(&rig, &mut stage, "nothing like it");
    assert_says(&mut stage, "No setting was found");
}

#[test]
fn settings_shortcuts_and_about_open_from_the_menu_and_with_their_keys() {
    covers!(UI: "UX-164", "UX-142");
    let rig = furnished();
    let mut stage = rig.mount(tall());
    rig.press(&mut stage, "f1");
    assert_says(&mut stage, "Close the tab: ");
    for (offer, heading) in [
        ("Settings", "Settings"),
        ("Keyboard shortcuts", "Behavior"),
        ("About FireCraft", "About"),
    ] {
        rig.click(&mut stage, "Button", "Home");
        rig.click(&mut stage, "Button", "Menu");
        rig.click(&mut stage, "MenuItem", offer);
        assert!(has(&mut stage, "Heading", heading), "{offer}");
    }
}

#[test]
fn about_shows_the_build_the_licenses_and_the_trademark_notice() {
    covers!(UI: "UX-166", "PRD-041");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "About");
    assert_says(&mut stage, "9.8.7");
    assert_says(&mut stage, "0123456789ab");
    assert_says(&mut stage, "trademark");
    assert_says(&mut stage, "Rust libraries");
    assert!(!says(&mut stage, "Permission is hereby granted"));
    rig.click(&mut stage, "Button", "MIT license");
    assert_says(&mut stage, "Permission is hereby granted");
    // To its last word, however long it is, and it can be copied.
    stage.press("tab");
    assert_eq!(stage.tree().focused().unwrap().role, "Document");
    stage.press("secondary-a secondary-c");
    let license = include_str!("../../../../LICENSE-MIT").replace("\r\n", "\n");
    assert_eq!(stage.clipboard().unwrap(), license);
}

#[test]
fn a_verbose_log_is_said_wherever_the_user_is_until_it_is_off() {
    covers!(UI: "SEC-041");
    let rig = furnished();
    let mut stage = open(&rig, tall(), "About");
    let indicator = firecraft_ui_core::app::diagnostics::verbose_indicator();
    assert!(!says(&mut stage, &indicator));
    rig.click(&mut stage, "Switch", "Keep a verbose log for this session");
    rig.click(&mut stage, "Button", "Home");
    assert_says(&mut stage, &indicator);
}

#[test]
fn a_verbose_log_ends_with_the_session() {
    covers!(UI: "SEC-041");
    let is_verbose = |stage: &mut Stage<AppView>| stage.read(|view| view.front().is_verbose());
    let saved = Saved::new();
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
    let mut stage = rig.mount(tall());
    rig.click(&mut stage, "Button", "Skip");
    rig.press(&mut stage, "secondary-,");
    rig.click(&mut stage, "Button", "About");
    assert!(!is_verbose(&mut stage));
    rig.click(&mut stage, "Switch", "Keep a verbose log for this session");
    assert!(is_verbose(&mut stage), "the logger writes more");
    drop(stage);
    drop(rig);
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved.after_restart()));
    let mut stage = rig.mount(tall());
    assert!(!is_verbose(&mut stage), "nothing saved it");
    let indicator = firecraft_ui_core::app::diagnostics::verbose_indicator();
    assert!(!says(&mut stage, &indicator));
}

#[test]
fn what_is_half_typed_stays_while_the_window_is_resized() {
    covers!(UI: "UX-040", "UX-164");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Behavior");
    let port = "Emulator UI port";
    fill(&rig, &mut stage, port, "41");
    for width in [WIDTHS[0], 800.0, 1_920.0, 1_280.0] {
        rig.adapt(&mut stage, window(width, 4_000.0));
        let field = stage.node("TextInput", port);
        assert_eq!(field.value, "41", "{width}");
        let focused = stage.tree().focused().map(|it| it.name.clone());
        assert_eq!(focused.as_deref(), Some(port), "{width}");
        assert_eq!(rig.setting("behavior.emulator_ui_port"), 4_000, "{width}");
    }
}

#[test]
fn the_diagnostics_are_copied_without_an_identifier() {
    covers!(UI: "ARC-082", "SEC-041");
    let rig = furnished();
    let mut stage = open(&rig, tall(), "About");
    // What draws the window is the host's to say.
    stage.change(|view, _, _| view.set_renderer("gpui, Metal".to_owned()));
    rig.click(&mut stage, "Button", "Copy diagnostics");
    let copied = stage.clipboard().expect("something was copied");
    for fact in [
        "Version: 9.8.7",
        "Build: ",
        "Platform: Desktop",
        "Verbose logging: off",
        "- Network requests: available",
        "Recent errors by category:",
    ] {
        assert!(copied.contains(fact), "{fact} not in {copied}");
    }
    assert!(copied.contains("Renderer: gpui, Metal\n"), "{copied}");
    let connections = rig.connections();
    assert!(!connections.is_empty());
    let ids = connections.iter().map(|view| view.id.as_str());
    for identifier in [PROJECT, ACCOUNT, "Shop"].into_iter().chain(ids) {
        assert!(!copied.contains(identifier), "{identifier}");
    }
    assert_says(&mut stage, "Copied.");
    // What is shown and selected there is the same.
    rig.click(&mut stage, "Button", "Show the diagnostics");
    stage.set_clipboard("");
    stage.click_on("Document", "Show the diagnostics");
    stage.press("secondary-a secondary-c");
    assert_eq!(stage.clipboard().unwrap(), copied);
}

#[test]
fn emulators_are_looked_for_at_start_only_while_the_setting_is_on() {
    covers!("CON-117");
    for on in [true, false] {
        let rig = Rig::open();
        rig.set("behavior.find_emulators_at_start", on);
        let _stage = rig.mount(first());
        let sent = rig.network.sent();
        assert_eq!(!sent.is_empty(), on);
        assert!(
            sent.iter().all(|sent| sent.starts_with("127.0.0.1 ")),
            "{sent:?}"
        );
        assert!(rig.connections().is_empty(), "nothing is added");
    }
}

// ----- what must be confirmed ---------------------------------------------------------------

/// A device that asks before 10 documents, in Safety, with 5000 typed and entered.
fn asked_about_a_limit() -> (Rig, Stage<AppView>) {
    let rig = Rig::open();
    rig.set("safety.large_read_items", 10);
    let mut stage = open(&rig, tall(), "Safety");
    fill(&rig, &mut stage, LARGE_READ, "5000");
    rig.press(&mut stage, "enter");
    (rig, stage)
}

#[test]
fn a_change_that_weakens_a_protection_is_asked_about_with_its_values() {
    covers!(UI: "SEC-131", "PRD-015");
    let (rig, mut stage) = asked_about_a_limit();
    assert_says(&mut stage, &format!("{LARGE_READ}: 10 to 5000"));
    assert_eq!(rig.setting("safety.large_read_items"), 10);
    // The safe choice has the focus.
    assert_eq!(stage.tree().focused().unwrap().name, "Cancel");
    pictures(&rig, &mut stage, "settings-weaken", true);
    rig.adapt(&mut stage, tall());
    rig.press(&mut stage, "escape");
    assert!(no_dialog(&mut stage));
    assert_eq!(rig.setting("safety.large_read_items"), 10);
    let field = stage.node("TextInput", LARGE_READ);
    assert_eq!(field.value, "10", "the saved number is shown again");

    fill(&rig, &mut stage, LARGE_READ, "5000");
    rig.press(&mut stage, "enter");
    rig.click(&mut stage, "Button", "Change setting");
    assert!(no_dialog(&mut stage));
    assert_eq!(rig.setting("safety.large_read_items"), 5_000);
    // A stricter one asks nothing.
    fill(&rig, &mut stage, LARGE_READ, "20");
    rig.press(&mut stage, "enter");
    assert!(no_dialog(&mut stage));
    assert_eq!(rig.setting("safety.large_read_items"), 20);
}

#[test]
fn an_answer_to_values_that_changed_meanwhile_saves_nothing() {
    covers!(UI: "SEC-131");
    let (rig, mut stage) = asked_about_a_limit();
    change_elsewhere(&rig, "safety.large_read_items", json!(300));
    // The window has not heard of it when the user answers.
    stage.click_on("Button", "Change setting");
    rig.settle(&mut stage);
    assert_eq!(rig.setting("safety.large_read_items"), 300);
}

#[test]
fn a_reset_whose_values_changed_meanwhile_resets_nothing_and_says_so() {
    covers!(UI: "SEC-131");
    let rig = Rig::open();
    rig.set("safety.large_read_items", 10);
    let mut stage = open(&rig, tall(), "Safety");
    rig.click(&mut stage, "Button", "Reset section");
    change_elsewhere(&rig, "safety.large_read_items", json!(20));
    stage.click_on("Button", "Reset settings");
    rig.settle(&mut stage);
    assert_eq!(rig.setting("safety.large_read_items"), 20);
    assert!(
        says(&mut stage, "The settings changed while you were asked")
            || says(&mut stage, &format!("{LARGE_READ}: 20 to 1000")),
        "it says so, or asks anew with the value as it is"
    );
}

#[test]
fn a_reset_names_what_it_weakens_and_what_it_deletes() {
    covers!(UI: "LOC-051", "SEC-131", "LOC-044");
    let rig = Rig::open();
    let kept = rig.add_key("Shop", Tag::Development, PROJECT);
    rig.set("safety.large_read_items", 10);
    rig.set("appearance.density", "compact");
    rig.set("undo.capture_items", 100);
    change_elsewhere(&rig, "retention.query_history_days", json!(90));
    let mut stage = open(&rig, tall(), "Appearance");
    rig.click(&mut stage, "Button", "Reset section");
    assert!(!says(&mut stage, "less safe"), "nothing here is weakened");
    rig.confirm(&mut stage);
    assert_eq!(rig.setting("appearance.density"), "comfortable");
    assert_eq!(rig.setting("safety.large_read_items"), 10);

    rig.click(&mut stage, "Button", "Reset all settings");
    assert_says(&mut stage, &format!("{LARGE_READ}: 10 to 1000"));
    assert_says(&mut stage, "Days the query history is kept: 90 to 30");
    // A limit that rises is no loss: more is kept for Undo.
    assert!(!in_dialog(&mut stage, "Items one change keeps"));
    assert_eq!(stage.tree().focused().unwrap().name, "Cancel");
    assert_says(
        &mut stage,
        "Every query in the history that is older than the new period is deleted at once.",
    );
    pictures(&rig, &mut stage, "settings-reset", true);
    rig.press(&mut stage, "escape");
    assert_eq!(rig.setting("safety.large_read_items"), 10);
    rig.adapt(&mut stage, tall());
    rig.click(&mut stage, "Button", "Reset all settings");
    rig.confirm(&mut stage);
    assert_eq!(rig.setting("safety.large_read_items"), 1_000);
    assert_eq!(rig.setting("retention.query_history_days"), 30);
    assert_eq!(rig.setting("undo.capture_items"), 500);
    assert_eq!(rig.connections().remove(0).id, kept);
}

/// A device where six names were seen `days` ago, three of them in the default database, which
/// are kept for a year, with Settings, Data open.
fn aged(days: u64) -> (Rig, Stage<AppView>) {
    let rig = stocked();
    change_elsewhere(&rig, NAMES_KEPT, json!(365));
    let mut stage = rig.mount(tall());
    collection(&rig, &mut stage, "users");
    pass_days(&rig, days);
    rig.settle(&mut stage);
    rig.press(&mut stage, "secondary-,");
    rig.click(&mut stage, "Button", "Data");
    assert_eq!(names(&rig), 3);
    (rig, stage)
}

fn pass_days(rig: &Rig, days: u64) {
    rig.clock
        .advance(Duration::from_secs(days.saturating_mul(24 * 60 * 60)));
}

/// How many names are kept that were seen in the default database.
fn names(rig: &Rig) -> usize {
    rig.connections()
        .iter()
        .map(|view| {
            let params = KnownParams {
                connection: view.id.clone(),
                database: Some("(default)".to_owned()),
                prefix: None,
            };
            rig.call::<KnownNames>(params).unwrap().names.len()
        })
        .sum()
}

const NAMES_KEPT: &str = "retention.known_names_days";
const NAMES_GO: &str = "Saved data past the new periods and limits is deleted at once: 6 known \
                        names. That cannot be undone.";

#[test]
fn a_shorter_period_says_in_its_row_what_it_deletes() {
    covers!(UI: "LOC-044", "SEC-131");
    let (rig, mut stage) = aged(100);
    fill(&rig, &mut stage, "Days the names seen are kept", "1");
    rig.press(&mut stage, "enter");
    assert_says(&mut stage, "Days the names seen are kept: 365 to 1");
    assert_says(
        &mut stage,
        "Every name seen that is older than the new period is deleted at once.",
    );
    assert_eq!(names(&rig), 3, "nothing goes before it is confirmed");
    rig.confirm(&mut stage);
    assert_eq!(names(&rig), 0);
    // Where the data is listed, what the clean-up took away is said, and why.
    assert_says(
        &mut stage,
        "The last clean-up removed 6 records older than their retention.",
    );
}

const COPY_GOES: &str = "The copy of your saved data kept before an update is deleted too";

#[test]
fn a_lowered_limit_and_a_reset_say_everything_that_goes_with_the_copy() {
    covers!(UI: "LOC-044", "LOC-051");
    covers!("LOC-073");
    let (rig, mut stage) = aged(100);
    rig.make_copy();
    fill(&rig, &mut stage, "Days the names seen are kept", "1");
    rig.press(&mut stage, "enter");
    assert_says(&mut stage, NAMES_GO);
    assert_says(&mut stage, COPY_GOES);
    rig.press(&mut stage, "escape");
    // A change made in another window meanwhile asks anew, and says it again.
    fill(&rig, &mut stage, "Days the names seen are kept", "1");
    rig.press(&mut stage, "enter");
    change_elsewhere(&rig, NAMES_KEPT, json!(364));
    rig.settle(&mut stage);
    assert_says(&mut stage, "Days the names seen are kept: 364 to 1");
    assert_says(&mut stage, COPY_GOES);
    rig.press(&mut stage, "escape");
    assert_eq!(names(&rig), 3);

    // The default is shorter as well.
    change_elsewhere(&rig, NAMES_KEPT, json!(365));
    rig.settle(&mut stage);
    for reset in ["Reset section", "Reset all settings"] {
        rig.click(&mut stage, "Button", reset);
        assert_says(&mut stage, "Days the names seen are kept: 365 to 30");
        assert_says(&mut stage, NAMES_GO);
        assert_says(&mut stage, COPY_GOES);
        assert_eq!(rig.setting(NAMES_KEPT), 365, "asking changes nothing");
        if reset == "Reset section" {
            pictures(&rig, &mut stage, "settings-reset-copy", false);
            rig.adapt(&mut stage, tall());
        }
        rig.press(&mut stage, "escape");
    }
    rig.click(&mut stage, "Button", "Reset section");
    rig.confirm(&mut stage);
    assert_eq!(names(&rig), 0);
    assert_eq!(rig.setting(NAMES_KEPT), 30);
}

#[test]
fn a_reset_of_the_size_limit_says_that_undo_is_lost() {
    covers!(UI: "LOC-044", "LOC-051", "LOC-033");
    let rig = Rig::open();
    rig.set("store.size_limit_mib", 2_048);
    let mut stage = open(&rig, tall(), "Data");
    rig.click(&mut stage, "Button", "Reset all settings");
    assert_says(&mut stage, &format!("{SAVED_SIZE}: 2048 to 1024"));
    assert_says(&mut stage, "so they can no longer be undone");
    assert_eq!(rig.setting("store.size_limit_mib"), 2_048);
}

#[test]
fn a_file_says_what_its_settings_delete_before_it_is_imported() {
    covers!(UI: "LOC-044");
    covers!("SEC-065", "LOC-045");
    let (rig, mut stage) = aged(100);
    let file = export(&rig, &mut stage).replace(
        "\"retention.known_names_days\": 365",
        "\"retention.known_names_days\": 1",
    );
    import(&rig, &mut stage, &file);
    let connections = stage.tree().starting("CheckBox", "Connections: ");
    stage.click(&connections);
    rig.settle(&mut stage);
    assert_says(&mut stage, "Days the names seen are kept: 365 to 1");
    assert_says(&mut stage, NAMES_GO);
    pictures(&rig, &mut stage, "data-import-deletes", true);
    rig.adapt(&mut stage, tall());
    // Without its settings the file deletes nothing.
    rig.click(&mut stage, "CheckBox", "Settings");
    assert!(!says(&mut stage, NAMES_GO));
    rig.click(&mut stage, "CheckBox", "Settings");
    let apply = "Apply this change to Days the names seen are kept";
    rig.click(&mut stage, "CheckBox", apply);
    assert_eq!(names(&rig), 3);
    rig.click(&mut stage, "Button", "Import 1 change");
    assert_eq!(names(&rig), 0);
}

#[test]
fn a_file_that_changes_nothing_says_so_once() {
    covers!("SEC-065");
    let rig = furnished();
    let mut stage = open(&rig, tall(), "Data");
    let file = export(&rig, &mut stage);
    import(&rig, &mut stage, &file);
    let connections = stage.tree().starting("CheckBox", "Connections: ");
    stage.click(&connections);
    rig.settle(&mut stage);
    let nothing = "The file changes no setting.";
    let tree = stage.tree();
    let said = tree.nodes.iter().filter(|node| node.name == nothing);
    assert_eq!(said.count(), 1);
}

#[test]
fn the_question_before_a_large_read_waits_for_a_dialog_that_is_open() {
    covers!(UI: "PRD-015", "UX-162");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        for number in 0..200 {
            firestore.put(DEFAULT, &format!("many/{number:04}"), json!({}));
        }
    });
    let mut stage = rig.mount(tall());
    collection(&rig, &mut stage, "many");
    rig.click(&mut stage, "Button", "Load more");
    rig.set("safety.large_read_items", 60);
    rig.settle(&mut stage);
    rig.network.gate.hold();
    rig.click(&mut stage, "Button", "Refresh");
    rig.press(&mut stage, "secondary-,");
    rig.click(&mut stage, "Button", "Data");
    rig.click(&mut stage, "Button", "Erase all data");
    fill(&rig, &mut stage, "Type erase to confirm", "eras");
    rig.network.gate.release();
    for _ in 0..3 {
        rig.settle(&mut stage);
    }
    let typed = stage.node("TextInput", "Type erase to confirm");
    assert_eq!(typed.value, "eras");
    rig.click(&mut stage, "Button", "Cancel");
    assert!(has(&mut stage, "Button", "Read on"));
}

#[test]
fn clearing_the_settings_says_what_the_defaults_then_delete() {
    covers!(UI: "LOC-044");
    let (rig, mut stage) = aged(100);
    rig.click(&mut stage, "Button", "Clear settings");
    assert_says(&mut stage, NAMES_GO);
    pictures(&rig, &mut stage, "data-clear-deletes", true);
    rig.adapt(&mut stage, tall());
    assert_eq!(names(&rig), 3);
    rig.confirm(&mut stage);
    assert_eq!(names(&rig), 0);
}

#[test]
fn a_clearing_that_would_delete_more_than_was_said_is_asked_again() {
    covers!(UI: "LOC-044", "SEC-124");
    let (rig, mut stage) = aged(20);
    rig.click(&mut stage, "Button", "Clear settings");
    assert!(!says(&mut stage, NAMES_GO), "nothing is old enough yet");
    pass_days(&rig, 80);
    rig.confirm(&mut stage);
    assert_says(&mut stage, "What this removes changed while you were asked");
    assert_says(&mut stage, NAMES_GO);
    assert_eq!(names(&rig), 3);
    assert_eq!(rig.setting(NAMES_KEPT), 365);
    rig.confirm(&mut stage);
    assert!(no_dialog(&mut stage));
    assert_eq!(names(&rig), 0);
}

const DONE: &str = "The settings are back to their defaults.";

/// How often the screen says `text`, whole.
fn times(stage: &mut Stage<AppView>, text: &str) -> usize {
    let tree = stage.tree();
    let says = |node: &&_| -> bool {
        let node: &firecraft_testkit::gui::Node = node;
        node.name == text && !node.role.is_empty()
    };
    tree.nodes.iter().filter(says).count()
}

/// Behavior with a setting changed in each of the two parts it is kept as.
fn behavior_changed() -> (Rig, Stage<AppView>) {
    let rig = Rig::open();
    rig.set("behavior.emulator_ui_port", 4_001);
    rig.set("interface.switcher_grouping", "credential");
    let stage = open(&rig, tall(), "Behavior");
    (rig, stage)
}

#[test]
fn a_reset_of_a_section_kept_in_two_parts_is_told_once() {
    covers!(UI: "LOC-051");
    let (rig, mut stage) = behavior_changed();
    let one = {
        // What one reset says, in a section that is kept as one.
        rig.set("appearance.density", "compact");
        rig.settle(&mut stage);
        rig.click(&mut stage, "Button", "Appearance");
        rig.click(&mut stage, "Button", "Reset section");
        rig.confirm(&mut stage);
        times(&mut stage, DONE)
    };
    assert!(one > 0);
    rig.click(&mut stage, "Button", "Behavior");
    rig.click(&mut stage, "Button", "Reset section");
    rig.confirm(&mut stage);
    assert_eq!(rig.setting("behavior.emulator_ui_port"), 4_000);
    assert_eq!(rig.setting("interface.switcher_grouping"), "groups");
    assert_eq!(times(&mut stage, DONE), one);
}

#[test]
fn a_reset_of_which_a_part_failed_says_which_settings_are_as_they_were() {
    covers!(UI: "LOC-051");
    let (rig, mut stage) = behavior_changed();
    rig.click(&mut stage, "Button", "Reset section");
    // The first part is written, the second is not.
    rig.saved.kv.cut_after(1);
    rig.confirm(&mut stage);
    assert_says(
        &mut stage,
        "Only some of the settings were reset. These were not: Projects in the switcher, \
         Place of short messages, Seconds a short message stays, Say when an action succeeded, \
         Show the count of reads and writes in the status bar.",
    );
    assert!(!says(&mut stage, "The settings were not reset."));
    assert!(!says(&mut stage, DONE));
}

#[test]
fn while_nothing_can_be_saved_a_reset_is_said_to_be_the_session_s() {
    covers!(UI: "LOC-051", "ARC-045", "UX-083");
    let saved = Saved::new();
    {
        let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
        let mut stage = rig.mount(first());
        rig.click(&mut stage, "Button", "Skip");
        rig.set("appearance.density", "compact");
    }
    let saved = saved.after_restart();
    let other = {
        use firecraft_ports::InstanceLock as _;
        firecraft_ports::fakes::block_on(saved.lock.try_acquire())
            .unwrap()
            .unwrap()
    };
    let before = saved.kv.entries(RECORDS);
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
    let mut stage = rig.mount(tall());
    rig.press(&mut stage, "secondary-,");
    rig.click(&mut stage, "RadioButton", "Compact");
    rig.click(&mut stage, "Button", "Reset all settings");
    assert_says(&mut stage, "For this session, every setting");
    assert_says(&mut stage, "Nothing that is saved changes.");
    rig.confirm(&mut stage);
    assert_says(&mut stage, "back to their defaults for this session");
    assert!(!says(&mut stage, DONE));
    assert!(!enabled(&mut stage, "Reset density"), "it was reset here");

    // What the engine goes by is the saved value: it is not offered, and says why.
    rig.click(&mut stage, "Button", "Safety");
    let field = stage.node("TextInput", LARGE_READ);
    assert!(field.disabled);
    assert!(!enabled(&mut stage, "Reset section"));
    assert_says(&mut stage, "cannot be changed meanwhile");
    pictures(&rig, &mut stage, "settings-fixed", true);
    rig.adapt(&mut stage, tall());
    rig.click(&mut stage, "Button", "Behavior");
    assert!(stage.node("Switch", "Find emulators at start").disabled);
    assert_eq!(saved.kv.entries(RECORDS), before);
    drop(other);
    rig.click(&mut stage, "Button", "Try again");
    assert_eq!(rig.setting("appearance.density"), "compact");
    rig.click(&mut stage, "Button", "Safety");
    assert!(!stage.node("TextInput", LARGE_READ).disabled);
}

// ----- the saved data -----------------------------------------------------------------------

/// Runs the command `id` as the command line does, which can save what no screen saves yet.
fn run(rig: &Rig, id: &str, params: &serde_json::Value) {
    let mut running = rig.engine.by(Caller::Cli).invoke(id, params);
    rig.spawner.run_until_stalled();
    let ended = firecraft_ports::fakes::block_on(running.outcome()).expect("it ended");
    assert!(ended.is_ok(), "{id}: {:?}", ended.err());
}

/// The families with something saved.
fn kept(rig: &Rig) -> Vec<DataFamily> {
    let families = rig.call::<Summary>(SummaryParams {}).unwrap().families;
    let full = families.iter().filter(|family| family.records > 0);
    full.map(|family| family.family).collect()
}

#[test]
fn each_kind_of_data_is_cleared_by_itself() {
    covers!(UI: "SEC-124");
    covers!("LOC-042");
    let rig = stocked();
    let mut stage = rig.mount(tall());
    collection(&rig, &mut stage, "users");
    let shop = rig
        .connections()
        .into_iter()
        .find(|view| view.name == "Shop, live")
        .unwrap()
        .id;
    let query = json!({
        "firecraft": "query", "formatVersion": 1, "parent": "",
        "structuredQuery": { "from": [{ "collectionId": "users" }] },
    });
    run(
        &rig,
        "firestore.documents.query",
        &json!({ "connection": shop, "query": query, "recordHistory": true }),
    );
    run(
        &rig,
        "firestore.queries.save",
        &json!({ "name": "Everyone", "scope": { "connection": shop }, "query": query }),
    );
    run(
        &rig,
        "data_views.save",
        &json!({
            "service": "firestore", "pattern": "users", "name": "Short",
            "view": { "view_kind": "table", "columns": "[]", "sort": "[]", "filter": "[]", "preview": "{}" },
        }),
    );
    let tab = json!({
        "connection": shop, "service": "firestore", "tab_type": "firestore.collection",
        "path": "users",
    });
    run(
        &rig,
        "workspace_session.save",
        &json!({ "session": { "panes": { "pane": { "tabs": [tab] } }, "focused": { "pane": 0, "tab": 0 } } }),
    );
    // What was read is counted once a minute.
    rig.clock.advance(Duration::from_secs(120));
    rig.settle(&mut stage);
    rig.press(&mut stage, "secondary-,");
    rig.click(&mut stage, "Button", "Data");
    // No command of this version changes a project, so nothing is logged or can be undone.
    let nothing = [DataFamily::Activity, DataFamily::UndoSnapshots];
    for family in nothing {
        assert!(!enabled(&mut stage, &clear_action(family)), "{family:?}");
    }
    let mut left = kept(&rig);
    for family in DataFamily::ALL {
        assert_eq!(
            left.contains(&family),
            !nothing.contains(&family),
            "{family:?}"
        );
    }
    // The connections last: what is saved for them goes with nothing else before.
    for family in left.clone().into_iter().rev() {
        rig.click(&mut stage, "Button", &clear_action(family));
        assert_eq!(
            kept(&rig),
            left,
            "{family:?} goes only once it is confirmed"
        );
        rig.confirm(&mut stage);
        assert!(no_dialog(&mut stage), "{family:?}");
        left.retain(|other| *other != family);
        assert_eq!(kept(&rig), left, "{family:?} went, and nothing else");
    }
    assert!(left.is_empty());
}

#[test]
fn a_kind_of_data_is_cleared_only_once_that_is_confirmed() {
    covers!(UI: "SEC-124");
    let rig = furnished();
    rig.set("appearance.density", "compact");
    let mut stage = open(&rig, tall(), "Data");
    pictures(&rig, &mut stage, "settings-data-kept", true);
    rig.adapt(&mut stage, tall());
    rig.click(&mut stage, "Button", "Clear settings");
    assert_says(&mut stage, "Every setting goes back to its default.");
    assert_eq!(stage.tree().focused().unwrap().name, "Cancel");
    pictures(&rig, &mut stage, "data-clear", true);
    rig.adapt(&mut stage, tall());
    rig.press(&mut stage, "escape");
    assert_eq!(rig.setting("appearance.density"), "compact");
    rig.click(&mut stage, "Button", "Clear settings");
    rig.confirm(&mut stage);
    assert_eq!(rig.setting("appearance.density"), "comfortable");
    assert_eq!(rig.connections().len(), 4, "nothing else went");
    assert_says(&mut stage, "removed");
}

#[test]
fn a_clearing_that_ends_elsewhere_is_said_there() {
    covers!(UI: "UX-160");
    let rig = furnished();
    let mut stage = open(&rig, tall(), "Data");
    rig.click(&mut stage, "Button", "Clear settings");
    let tree = stage.tree();
    let button = tree
        .nodes
        .iter()
        .rfind(|node| node.role == "Button" && node.name == "Clear settings")
        .unwrap();
    rig.read(&mut stage);
    // The user goes on before the engine has cleared anything.
    stage.click(button);
    stage.click_on("Button", "Home");
    assert!(!says(&mut stage, "removed"));
    rig.by_a_dialog("data.clear");
    rig.settle(&mut stage);
    assert!(has(&mut stage, "Heading", "Projects"));
    assert_says(&mut stage, "removed");
    rig.press(&mut stage, "secondary-,");
    assert!(!says(&mut stage, "removed"), "it was read");
}

#[test]
fn everything_is_erased_only_with_the_word_and_the_first_start_follows() {
    covers!(UI: "SEC-124", "SEC-112");
    covers!("SEC-092", "LOC-042");
    let rig = furnished();
    rig.set("safety.large_read_items", 10);
    let before = rig.saved.keys.created();
    let mut stage = open(&rig, tall(), "Data");
    rig.click(&mut stage, "Button", "Erase all data");
    // What goes is said, down to what no other screen shows.
    for what in [
        "your settings, connections and credentials",
        "the key that protects them",
        "the copy kept while saved data is updated",
        "the log files with the notes of earlier crashes",
        "This cannot be undone.",
    ] {
        assert_says(&mut stage, what);
    }
    assert_says(&mut stage, "not revoked at Google");
    assert_eq!(
        stage.tree().focused().unwrap().name,
        "Type erase to confirm"
    );
    pictures(&rig, &mut stage, "data-erase", true);
    rig.adapt(&mut stage, tall());
    for wrong in ["Erase", "ERASE", "erase all", "settings", ""] {
        fill(&rig, &mut stage, "Type erase to confirm", wrong);
        rig.confirm(&mut stage);
        assert!(!no_dialog(&mut stage), "{wrong} was accepted");
    }
    assert_eq!(rig.connections().len(), 4);
    assert_eq!(rig.setting("safety.large_read_items"), 10);
    fill(&rig, &mut stage, "Type erase to confirm", "erase");
    rig.confirm(&mut stage);
    assert!(no_dialog(&mut stage));
    assert!(rig.connections().is_empty());
    let after = rig.saved.keys.created();
    assert!(after > before, "the key is a new one: {before}, {after}");
    assert_eq!(rig.setting("safety.large_read_items"), 1_000);
    assert!(has(&mut stage, "Heading", "Welcome to FireCraft"));
    // The place to revoke the sign-in stays until it was read.
    assert_says(&mut stage, "myaccount.google.com");
    rig.click(&mut stage, "Button", "Dismiss");
    assert!(!says(&mut stage, "myaccount.google.com"));
}

#[test]
fn a_keychain_that_refuses_is_named_and_can_be_tried_again() {
    covers!(UI: "LOC-016");
    let saved = Saved::new();
    {
        let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
        let mut stage = rig.mount(first());
        rig.click(&mut stage, "Button", "Skip");
        rig.set("appearance.density", "compact");
    }
    let saved = saved.after_restart();
    saved.keys.set_unavailable(Some(KeyUnavailable::Locked));
    let before = saved.kv.entries(RECORDS);
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
    let mut stage = rig.mount(first());
    assert_says(
        &mut stage,
        "the keychain that holds the key that protects it is locked",
    );
    // Erasing is an action of its own, never the answer to this.
    assert!(!has(&mut stage, "Button", "Erase all data"));
    pictures(&rig, &mut stage, "store-keychain", true);
    rig.adapt(&mut stage, tall());
    rig.click(&mut stage, "Button", "Open Settings, Data");
    assert!(enabled(&mut stage, "Erase all data"));
    assert_says(
        &mut stage,
        "Changes to settings last until FireCraft closes",
    );
    assert_eq!(saved.kv.entries(RECORDS), before, "nothing was changed");
    saved.keys.set_unavailable(None);
    rig.click(&mut stage, "Button", "Try again");
    assert!(!has(&mut stage, "Button", "Try again"));
    assert_eq!(rig.setting("appearance.density"), "compact");
}

/// Saved data with a setting in it, whose key is not in the keychain any more.
fn without_its_key() -> Saved {
    let saved = Saved::new();
    {
        let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
        let mut stage = rig.mount(first());
        rig.click(&mut stage, "Button", "Skip");
        rig.set("appearance.density", "compact");
    }
    let mut saved = saved.after_restart();
    saved.keys = FakeKeyProtector::new().deriving();
    saved
}

#[test]
fn saved_data_whose_key_is_gone_is_left_as_it_is() {
    covers!(UI: "LOC-016");
    let saved = without_its_key();
    let before = saved.kv.entries(RECORDS);
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
    let mut stage = rig.mount(tall());
    let why = "the key that protects it is not in this device's keychain. Nothing was changed. \
               There is no way to read it without that key.";
    assert_says(&mut stage, why);
    // Erasing is an action of its own, never the answer to this.
    assert!(!has(&mut stage, "Button", "Erase all data"));
    rig.click(&mut stage, "Button", "Try again");
    assert_says(&mut stage, why);
    assert_eq!(saved.kv.entries(RECORDS), before, "nothing was changed");
    assert_eq!(saved.keys.created(), 0, "no key was made in its place");

    rig.click(&mut stage, "Button", "Open Settings, Data");
    assert_says(&mut stage, why);
    assert!(enabled(&mut stage, "Erase all data"));
    assert_says(
        &mut stage,
        "Changes to settings last until FireCraft closes, because your saved data cannot be read.",
    );
    // An empty list would say that there is nothing to lose.
    assert!(!says(&mut stage, "Nothing is saved yet"));
    assert_eq!(saved.kv.entries(RECORDS), before, "nothing was changed");
    assert_eq!(saved.keys.created(), 0);
}

#[test]
fn erasing_data_that_cannot_be_read_says_where_sign_ins_are_revoked() {
    covers!(UI: "LOC-016");
    covers!("SEC-092");
    let saved = without_its_key();
    let before = saved.kv.entries(RECORDS);
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
    let mut stage = rig.mount(tall());
    rig.click(&mut stage, "Button", "Open Settings, Data");
    rig.click(&mut stage, "Button", "Erase all data");
    // The credentials cannot be counted, so sign-ins may be among them.
    assert_says(&mut stage, "not revoked at Google");
    assert_says(&mut stage, "myaccount.google.com");
    fill(&rig, &mut stage, "Type erase to confirm", "Erase");
    rig.confirm(&mut stage);
    assert_eq!(saved.kv.entries(RECORDS), before, "the word was wrong");
    fill(&rig, &mut stage, "Type erase to confirm", "erase");
    rig.confirm(&mut stage);
    assert!(has(&mut stage, "Heading", "Welcome to FireCraft"));
    assert!(rig.engine.store_state().is_open());
    let after = saved.kv.entries(RECORDS);
    assert!(before.iter().all(|old| !after.contains(old)), "it is gone");
    // The place to revoke them stays until it was read.
    assert_says(&mut stage, "myaccount.google.com");
    rig.click(&mut stage, "Button", "Dismiss");
    assert!(!says(&mut stage, "myaccount.google.com"));
}

/// An erasure whose keychain did not answer in time says that the key may or may not be gone and
/// what to do in either case; the notice of the closed store offers to try again (LOC-062).
#[test]
fn an_erasure_the_keychain_did_not_answer_says_what_to_do() {
    covers!(UI: "LOC-016");
    covers!("SEC-092");
    let saved = Saved::new();
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
    let mut stage = rig.mount(first());
    rig.click(&mut stage, "Button", "Skip");
    rig.set("appearance.density", "compact");
    rig.press(&mut stage, "secondary-,");
    rig.click(&mut stage, "Button", "Data");
    rig.adapt(&mut stage, tall());
    saved.keys.faults().fail_next(
        FakeKeyProtector::ERASE,
        firecraft_ports::keys::keychain_unavailable(KeyUnavailable::TimedOut),
    );
    saved.keys.set_unavailable(Some(KeyUnavailable::TimedOut));
    rig.click(&mut stage, "Button", "Erase all data");
    fill(&rig, &mut stage, "Type erase to confirm", "erase");
    rig.confirm(&mut stage);
    assert_says(&mut stage, "it is not known whether the key");
    assert_says(&mut stage, "or Erase all data to finish");
    assert_says(&mut stage, "Nothing can be saved until it does");
    assert!(!says(&mut stage, "Nothing was changed"));
    assert!(enabled(&mut stage, "Erase all data"));
    // As long as the store stays closed, trying again takes nothing back.
    rig.click(&mut stage, "Button", "Try again");
    assert_says(&mut stage, "it is not known whether the key");
    // The key was not removed after all: nothing says any more that it may have been.
    saved.keys.set_unavailable(None);
    rig.click(&mut stage, "Button", "Try again");
    assert_eq!(rig.setting("appearance.density"), "compact");
    assert!(!says(&mut stage, "it is not known whether the key"));
    assert!(!says(&mut stage, "Erase all data to finish"));
}

/// A first start whose new key the keychain does not confirm in time: the key may still be written,
/// so nothing says that nothing was changed, and trying again goes on (LOC-062).
#[test]
fn a_first_start_the_keychain_did_not_answer_says_what_to_do() {
    covers!(UI: "LOC-016");
    let saved = Saved::new();
    saved.keys.faults().fail_next(
        FakeKeyProtector::CREATE,
        firecraft_ports::keys::keychain_unavailable(KeyUnavailable::TimedOut),
    );
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
    let mut stage = rig.mount(first());
    assert_says(&mut stage, "the keychain did not answer in time");
    assert_says(&mut stage, "Nothing can be saved until it does");
    assert!(!says(&mut stage, "Nothing was changed"));
    rig.click(&mut stage, "Button", "Try again");
    assert!(!says(&mut stage, "did not answer in time"));
    assert!(!has(&mut stage, "Button", "Try again"));
}

#[test]
fn a_store_this_version_cannot_read_is_left_as_it_is() {
    covers!(UI: "LOC-023");
    let mut saved = Saved::new();
    saved.keys = FakeKeyProtector::with_device_key(1).deriving();
    saved
        .kv
        .tamper(RECORDS, b"settings/g1/00".to_vec(), vec![1, 2, 3]);
    let before = saved.kv.entries(RECORDS);
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
    let mut stage = rig.mount(first());
    assert_says(&mut stage, "it was left untouched");
    assert!(!has(&mut stage, "Button", "Try again"));
    pictures(&rig, &mut stage, "store-refused", true);
    assert_eq!(saved.kv.entries(RECORDS), before);
}

#[test]
fn a_window_beside_another_that_holds_the_data_changes_nothing_saved() {
    covers!(UI: "ARC-045");
    use firecraft_ports::InstanceLock as _;
    let saved = Saved::new();
    let other = firecraft_ports::fakes::block_on(saved.lock.try_acquire())
        .unwrap()
        .unwrap();
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
    let mut stage = rig.mount(first());
    assert_says(&mut stage, "Another FireCraft is using your saved data");
    // Another program cannot be made to let go of it.
    assert!(!has(&mut stage, "Button", "Take over"));
    pictures(&rig, &mut stage, "store-held", true);
    rig.adapt(&mut stage, tall());
    rig.click(&mut stage, "Button", "Open Settings, Data");
    assert!(!enabled(&mut stage, "Erase all data"));
    assert!(!enabled(&mut stage, "Import settings"));
    drop(other);
    rig.click(&mut stage, "Button", "Try again");
    assert!(enabled(&mut stage, "Erase all data"));
}

#[test]
fn a_tab_takes_the_data_from_another_one_only_when_it_is_asked_to() {
    covers!(UI: "ARC-045");
    use firecraft_ports::InstanceLock as _;
    let saved = Saved::in_browser();
    let other = firecraft_ports::fakes::block_on(saved.lock.try_acquire())
        .unwrap()
        .unwrap();
    let rig = Rig::over(PlatformKind::Web, Some(&saved));
    *rig.other_tab.lock().unwrap() = other;
    let mut stage = rig.mount(first());
    for said in [
        "the other one saves nothing more",
        "is cancelled, and it is then not known whether it was made",
        "sign-ins that it keeps for its session only are dropped",
    ] {
        assert_says(&mut stage, said);
    }
    pictures(&rig, &mut stage, "store-take-over", false);
    rig.adapt(&mut stage, tall());
    // Trying again asks for the data and takes it from no one.
    rig.click(&mut stage, "Button", "Try again");
    assert!(rig.other_tab.lock().unwrap().is_some());
    rig.click(&mut stage, "Button", "Take over");
    assert!(rig.other_tab.lock().unwrap().is_none());
    assert!(rig.engine.store_state().is_open());
    assert!(!has(&mut stage, "Button", "Take over"));
}

// ----- settings files -----------------------------------------------------------------------

#[test]
fn a_file_is_shown_before_it_changes_anything_and_holds_no_credential() {
    covers!(UI: "LOC-040");
    covers!("LOC-045", "SEC-065");
    let rig = furnished();
    let mut stage = open(&rig, tall(), "Data");
    let file = export(&rig, &mut stage);
    assert_says(&mut stage, "exported");
    assert_eq!(rig.picker.save_requests(), ["firecraft-settings.json"]);
    for secret in ["PRIVATE KEY", "synthetic-pasted-token", "synthetic-client"] {
        assert!(!file.contains(secret), "{secret}");
    }
    let edited = file
        .replace(
            "\"appearance.density\": \"comfortable\"",
            "\"appearance.density\": \"compact\"",
        )
        .replacen(
            "\"settings\": {",
            "\"workspaces\": [],\n  \"settings\": {\n    \"appearance.sparkle\": 3,",
            1,
        );
    assert_ne!(edited, file);
    import(&rig, &mut stage, &edited);
    assert_says(
        &mut stage,
        "Import settings and connections from laptop.json?",
    );
    // The safe choice has the focus.
    assert_eq!(stage.tree().focused().unwrap().name, "Cancel");
    assert_says(&mut stage, "Density: Comfortable to Compact");
    assert_says(&mut stage, "workspaces");
    assert_says(&mut stage, "is one this version does not know");
    // Each connection that is there already waits for a choice.
    assert_says(&mut stage, "Already saved here, as Shop, live.");
    let confirm = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        tree.nodes
            .iter()
            .find(|node| {
                node.role == "Button"
                    && node.name.starts_with("Import ")
                    && node.name.contains("change")
            })
            .unwrap()
            .clone()
    };
    assert!(confirm(&mut stage).disabled);
    pictures(&rig, &mut stage, "data-import", false);
    rig.adapt(&mut stage, tall());
    assert_eq!(rig.setting("appearance.density"), "comfortable");
    // The settings alone.
    let connections = stage.tree().starting("CheckBox", "Connections: ");
    stage.click(&connections);
    rig.settle(&mut stage);
    let button = confirm(&mut stage);
    assert_eq!(button.name, "Import 1 change");
    assert!(!button.disabled);
    stage.click(&button);
    rig.settle(&mut stage);
    assert_eq!(rig.setting("appearance.density"), "compact");
    assert_eq!(rig.connections().len(), 4);
    assert_says(&mut stage, "1 setting imported from laptop.json.");
    // The setting that this version does not know was left out.
    let again = export(&rig, &mut stage);
    assert!(again.contains("\"appearance.density\": \"compact\""));
    assert!(!again.contains("appearance.sparkle"), "{again}");
}

/// What the file is to hold is asked first; the saved queries, which may hold values from the
/// data, are left out until the user takes them, and the question says so (LOC-040).
#[test]
fn an_export_asks_what_the_file_is_to_hold() {
    covers!(UI: "LOC-040");
    let rig = furnished();
    let mut stage = open(&rig, tall(), "Data");
    rig.click(&mut stage, "Button", "Export settings");
    assert_says(&mut stage, "What should the settings file hold?");
    assert_says(&mut stage, "Saved queries may hold values from your data");
    let boxed = |stage: &mut Stage<AppView>, name: &str| stage.tree().starting("CheckBox", name);
    pictures(&rig, &mut stage, "data-export", false);
    rig.adapt(&mut stage, tall());
    // Without anything chosen there is no file.
    for name in ["Settings", "4 connections"] {
        let one = boxed(&mut stage, name);
        stage.click(&one);
        rig.settle(&mut stage);
    }
    assert!(!enabled(&mut stage, "Choose the file…"));
    let queries = boxed(&mut stage, "Saved queries");
    stage.click(&queries);
    rig.settle(&mut stage);
    let (sink, contents) = FakeFileSink::new();
    rig.picker.choose_save(Some(sink));
    rig.click(&mut stage, "Button", "Choose the file…");
    let file = String::from_utf8(contents.get().unwrap()).unwrap();
    assert!(file.contains("\"savedQueries\"") && !file.contains("\"connections\""));
    assert_says(&mut stage, "0 saved queries were exported.");
}

/// The saved queries of a settings file with the connections that come with them: what becomes of
/// each is chosen, the names that get a number are said, and all of it is brought in at once.
#[test]
fn a_file_brings_saved_queries_with_its_settings_once_each_has_a_choice() {
    covers!(UI: "LOC-040");
    let rig = furnished();
    let query = serde_json::json!({
        "firecraft": "query", "formatVersion": 1, "parent": "",
        "structuredQuery": {"from": [{"collectionId": "orders"}]},
    });
    let entry = |at: usize, name: &str, folder: &str| {
        serde_json::json!({
            "id": format!("33333333-3333-4333-8333-{at:012}"), "name": name, "folder": folder,
            "scope": "all", "query": query.to_string(),
        })
    };
    let file = |queries: &[serde_json::Value]| {
        serde_json::json!({
            "firecraft": "settings", "formatVersion": 2,
            "settings": {"appearance.density": "compact"}, "savedQueries": queries,
        })
        .to_string()
    };
    let mut stage = open(&rig, tall(), "Data");
    let first = [entry(1, "Paid", "Shop"), entry(2, "Late", "")];
    import(&rig, &mut stage, &file(&first));
    assert_says(
        &mut stage,
        "Import settings and saved queries from laptop.json?",
    );
    rig.click(&mut stage, "Button", "Import 3 changes");
    assert_says(&mut stage, "Saved queries: 2 added.");

    let again = [
        entry(3, "Late", "Team"),
        entry(1, "Paid", "Shop"),
        entry(2, "Late, all", ""),
    ];
    import(&rig, &mut stage, &file(&again));
    assert_says(&mut stage, "2 queries are saved here already");
    let button =
        |stage: &mut Stage<AppView>, name: &str| stage.tree().starting("Button", name).disabled;
    assert!(button(&mut stage, "Import 1 change"));
    rig.click(
        &mut stage,
        "RadioButton",
        "Replace mine by those of the file",
    );
    let copies = stage.tree();
    let copies: Vec<_> = copies.all("RadioButton").cloned().collect();
    let copy = copies.iter().find(|it| it.name == "Add as a copy").unwrap();
    stage.click(copy);
    rig.settle(&mut stage);
    assert_says(&mut stage, "Its name is taken: it comes in as Paid (2)");
    assert_says(
        &mut stage,
        "The query that is replaced cannot be brought back.",
    );
    pictures(&rig, &mut stage, "data-import-queries", false);
    rig.adapt(&mut stage, tall());
    rig.click(&mut stage, "Button", "Import 3 changes");
    assert_says(&mut stage, "1 added, 1 added as a copy, 1 replaced");
    assert!(stage.tree().focused().is_some());
}

#[test]
fn a_file_weakens_a_protection_only_with_a_box_of_its_own() {
    covers!(UI: "SEC-131");
    covers!("SEC-065");
    let rig = Rig::open();
    rig.set("safety.large_read_items", 10);
    let mut stage = open(&rig, tall(), "Data");
    let file = export(&rig, &mut stage).replace(
        "\"safety.large_read_items\": 10",
        "\"safety.large_read_items\": 5000",
    );
    import(&rig, &mut stage, &file);
    assert_says(&mut stage, &format!("{LARGE_READ}: 10 to 5000"));
    assert_says(&mut stage, "Less safe");
    let apply = format!("Apply this change to {LARGE_READ}");
    rig.click(&mut stage, "CheckBox", &apply);
    // It is another number by the time the user imports.
    change_elsewhere(&rig, "safety.large_read_items", json!(300));
    stage.click_on("Button", "Import 1 change");
    rig.settle(&mut stage);
    assert_says(&mut stage, "laptop.json was not imported");
    assert_eq!(rig.setting("safety.large_read_items"), 300);
}

#[test]
fn a_saved_connection_is_replaced_only_once_each_change_is_ticked() {
    covers!(UI: "LOC-041");
    covers!("SEC-065");
    let rig = Rig::open();
    rig.add_key("Billing", Tag::Production, PROJECT);
    let mut stage = open(&rig, tall(), "Data");
    let file = export(&rig, &mut stage).replace(
        "\"environment\": \"production\"",
        "\"environment\": \"staging\"",
    );
    import(&rig, &mut stage, &file);
    rig.click(&mut stage, "RadioButton", "Replace");
    assert!(!enabled(&mut stage, "Import 1 change"));
    rig.click(
        &mut stage,
        "CheckBox",
        "Change its environment from Production to Staging",
    );
    rig.click(&mut stage, "Button", "Import 1 change");
    assert_eq!(rig.connections().remove(0).environment, Tag::Staging);
    assert_says(&mut stage, "1 replaced");
    // Each of several changes has a box, and all of them have to be ticked.
    let other = "other@demo-project.iam.gserviceaccount.com";
    let file = export(&rig, &mut stage)
        .replace(ACCOUNT, other)
        .replace("\"readOnly\": false", "\"readOnly\": true");
    import(&rig, &mut stage, &file);
    rig.click(&mut stage, "RadioButton", "Replace");
    for part in ["Make it read-only", "Drop its link to its credential"] {
        assert!(!enabled(&mut stage, "Import 1 change"), "{part}");
        let change = stage.tree().starting("CheckBox", part);
        stage.click(&change);
        rig.settle(&mut stage);
    }
    rig.click(&mut stage, "Button", "Import 1 change");
    assert!(rig.connections().remove(0).read_only);
    rig.click(&mut stage, "Button", "Show projects");
    assert!(has(&mut stage, "Heading", "Projects"));
}

/// What a file does to the resource set is said by name where it is confirmed, however many there
/// are, and every name can be shown before the box is ticked (SEC-065).
#[test]
fn a_replace_names_the_resources_that_a_file_brings() {
    covers!("SEC-065");
    let rig = Rig::open();
    rig.add_key("Billing", Tag::Production, PROJECT);
    let mut stage = open(&rig, tall(), "Data");
    let mut file: serde_json::Value = serde_json::from_str(&export(&rig, &mut stage)).unwrap();
    let bucket = |number: usize| json!({"kind": "bucket", "name": format!("bucket-{number}"), "mark": "confirmed"});
    file["connections"][0]["resourceSet"] = (0..41).map(bucket).collect();
    import(&rig, &mut stage, &file.to_string());
    rig.click(&mut stage, "RadioButton", "Replace");
    assert_says(
        &mut stage,
        "Resource set, added: bucket bucket-0, bucket bucket-1, ",
    );
    assert!(!says(&mut stage, "none to none"));
    assert!(has(
        &mut stage,
        "CheckBox",
        "Apply this change to Resource set"
    ));
    let listed = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let labels = tree.all("Label").map(|label| label.name.clone());
        labels
            .filter(|name| name.starts_with("bucket bucket-"))
            .collect::<Vec<_>>()
    };
    assert_eq!(listed(&mut stage), Vec::<String>::new());
    rig.click(
        &mut stage,
        "Button",
        "Show all 41 that are added: Resource set, Billing",
    );
    let all: Vec<_> = (0..41).map(|at| format!("bucket bucket-{at}")).collect();
    assert_eq!(listed(&mut stage), all);
    assert_eq!(stage.tree().problems(), Vec::<String>::new());
    rig.click(
        &mut stage,
        "Button",
        "Hide the names of what is added: Resource set, Billing",
    );
    assert_eq!(listed(&mut stage), Vec::<String>::new());
}

#[test]
fn a_file_that_is_no_settings_file_and_a_picker_that_is_closed_change_nothing() {
    covers!(UI: "LOC-040");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Data");
    // One that is broken says where; one of a later version, that it is.
    for (contents, why) in [
        ("{\n  \"firecraft\": settings\n}", "line 2"),
        (
            "{\"firecraft\": \"settings\", \"formatVersion\": 7}",
            "version",
        ),
    ] {
        import(&rig, &mut stage, contents);
        assert!(no_dialog(&mut stage));
        assert_says(&mut stage, "laptop.json");
        assert_says(&mut stage, why);
    }
    rig.picker.choose_files(Vec::new());
    rig.click(&mut stage, "Button", "Import settings");
    assert!(no_dialog(&mut stage));
    assert!(
        !everything(&mut stage).contains("laptop.json"),
        "it was read"
    );
    assert!(enabled(&mut stage, "Import settings"));
}

// ----- how much is kept, and for how long ----------------------------------------------------

const LOG_DAYS: &str = "Days the activity log is kept";
const LOG_SIZE: &str = "Size of the activity log, in MiB";
const CAPTURE_SIZE: &str = "Size one change keeps for Undo, in MiB";
const SAVED_SIZE: &str = "Size limit of the saved data, in MiB";

#[test]
fn the_limits_of_the_log_and_of_undo_are_changed_only_once_confirmed() {
    covers!(UI: "ARC-090", "LOC-044", "JOB-123");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Data");
    for (label, key, from, to, goes) in [
        (
            LOG_DAYS,
            "retention.activity_days",
            30,
            7,
            Some("Every activity entry older than the new period is deleted at once"),
        ),
        (
            LOG_SIZE,
            "retention.activity_mib",
            500,
            100,
            Some("The oldest activity entries beyond the new size are deleted at once"),
        ),
        (
            "Items one change keeps for Undo",
            "undo.capture_items",
            500,
            50,
            None,
        ),
        (CAPTURE_SIZE, "undo.capture_mib", 32, 16, None),
        (
            SAVED_SIZE,
            "store.size_limit_mib",
            1_024,
            128,
            Some("so they can no longer be undone, and then the oldest activity entries."),
        ),
    ] {
        fill(&rig, &mut stage, label, &to.to_string());
        rig.press(&mut stage, "enter");
        assert_says(&mut stage, &format!("{label}: {from} to {to}"));
        if let Some(goes) = goes {
            assert_says(&mut stage, goes);
        }
        assert_eq!(stage.tree().focused().unwrap().name, "Cancel");
        assert_eq!(rig.setting(key), from, "nothing is changed unasked");
        rig.press(&mut stage, "escape");
        assert_eq!(rig.setting(key), from);
        assert_eq!(stage.node("TextInput", label).value, from.to_string());

        fill(&rig, &mut stage, label, &to.to_string());
        rig.press(&mut stage, "enter");
        rig.confirm(&mut stage);
        assert!(no_dialog(&mut stage), "{label}");
        assert_eq!(rig.setting(key), to, "{label}");
    }
}

#[test]
fn a_size_that_does_not_fit_the_other_says_which_would() {
    covers!(UI: "LOC-044", "LOC-033", "UX-129", "UX-162");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Data");
    fill(&rig, &mut stage, CAPTURE_SIZE, "513");
    rig.press(&mut stage, "enter");
    assert_says(&mut stage, "Enter at most 512, half of the size limit");
    assert!(no_dialog(&mut stage));
    assert_eq!(rig.setting("undo.capture_mib"), 32);

    rig.set("store.size_limit_mib", 4_096);
    rig.set("undo.capture_mib", 1_024);
    rig.settle(&mut stage);
    // A reset lowers it as well, and says what that deletes first.
    rig.click(&mut stage, "Button", "Reset all settings");
    assert_says(&mut stage, &format!("{SAVED_SIZE}: 4096 to 1024"));
    assert_says(&mut stage, "so they can no longer be undone");
    rig.press(&mut stage, "escape");
    assert_eq!(rig.setting("store.size_limit_mib"), 4_096);
    fill(&rig, &mut stage, SAVED_SIZE, "2000");
    rig.press(&mut stage, "enter");
    assert_says(&mut stage, "Enter at least 2048, twice what one change");
    // The default does not fit either: it says so and stays.
    rig.click(&mut stage, "Button", "Reset size limit of the saved data");
    assert_says(&mut stage, "Enter at least 2048, twice what one change");
    assert!(no_dialog(&mut stage));
    assert_eq!(rig.setting("store.size_limit_mib"), 4_096);
    // The section as a whole goes back in an order that fits.
    rig.click(&mut stage, "Button", "Reset section");
    rig.confirm(&mut stage);
    assert_eq!(rig.setting("store.size_limit_mib"), 1_024);
    assert_eq!(rig.setting("undo.capture_mib"), 32);
}

// ----- short messages ------------------------------------------------------------------------

#[test]
fn where_messages_appear_how_long_and_whether_successes_do_is_chosen_in_behavior() {
    covers!(UI: "UX-353");
    let rig = stocked();
    let mut stage = rig.mount(tall());
    rig.press(&mut stage, "secondary-,");
    rig.click(&mut stage, "Button", "Behavior");
    rig.click(&mut stage, "RadioButton", "Top left");
    fill(&rig, &mut stage, "Seconds a short message stays", "31");
    rig.press(&mut stage, "enter");
    assert_says(&mut stage, "Enter a whole number from 4 to 30.");
    fill(&rig, &mut stage, "Seconds a short message stays", "20");
    rig.press(&mut stage, "enter");
    assert!(no_dialog(&mut stage), "nothing here weakens a protection");
    assert_eq!(rig.setting("interface.toast_position"), "top_left");
    assert_eq!(rig.setting("interface.toast_seconds"), 20);
    rig.click(&mut stage, "Switch", "Say when an action succeeded");
    assert_eq!(rig.setting("interface.success_toasts"), false);
}

/// Each kind of data has its count, its size and how long it is kept, and clearing the
/// credentials says that Google goes on admitting the sign-ins, and where to end that.
#[test]
fn each_kind_of_data_says_how_much_there_is_and_how_long_it_is_kept() {
    covers!(UI: "LOC-002");
    let rig = furnished();
    let mut stage = open(&rig, tall(), "Data");
    let families = rig.call::<Summary>(SummaryParams {}).unwrap().families;
    assert_eq!(families.len(), DataFamily::ALL.len());
    for family in &families {
        let records = if family.records == 1 {
            "record"
        } else {
            "records"
        };
        let (count, size) = (family.records, firecraft_ui_core::dates::size(family.bytes));
        let kept = firecraft_ui_core::app::data::retention(family.retention);
        let said = format!("{count} {records}, {size}. {kept}");
        assert_says(&mut stage, &said);
        assert!(has(&mut stage, "Button", &clear_action(family.family)));
    }
    let credentials = families
        .iter()
        .find(|it| it.family == DataFamily::Credentials)
        .unwrap();
    assert!(credentials.records > 0 && credentials.bytes > 0);
    rig.click(&mut stage, "Button", &clear_action(DataFamily::Credentials));
    assert_says(&mut stage, "not revoked at Google");
    assert_says(&mut stage, "https://myaccount.google.com/permissions");
}

/// About says where the page came from and what it was built from, and that an altered copy could
/// say the same.
#[test]
fn a_page_names_its_origin_and_its_build_and_how_little_that_proves() {
    covers!(UI: "SEC-073");
    let mut rig = Rig::over(PlatformKind::Web, Some(&Saved::new()));
    rig.origin = Some(String::from("https://firecraft.example"));
    let mut stage = open(&rig, tall(), "About");
    assert_says(&mut stage, "https://firecraft.example");
    assert_says(&mut stage, "0123456789abcdef0123456789abcdef01234567");
    assert_says(&mut stage, &firecraft_ui_core::app::about::origin_note());
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "About");
    assert!(!says(&mut stage, "Served from"), "a desktop has no origin");
}

#[test]
fn the_time_zone_that_the_system_reports_is_said_and_that_it_reports_none() {
    covers!(UI: "ARC-072");
    for (offset, clock, said) in [
        (
            Some(240),
            Some(ClockHours::Twelve),
            "Your system reports the time zone UTC+04:00 now.",
        ),
        (
            None,
            None,
            "This system does not report its time zone, so times are shown in UTC.",
        ),
    ] {
        let rig = Rig::open();
        rig.time_format.set(offset, clock);
        assert_says(&mut open(&rig, tall(), "Appearance"), said);
    }
}

#[test]
fn a_copy_that_keeps_nothing_says_once_in_settings_why() {
    covers!(UI: "PRD-003", "SEC-125");
    for (platform, why) in [
        (
            PlatformKind::Desktop,
            "This copy of FireCraft keeps nothing on this device: your settings last until it \
             closes.",
        ),
        (
            PlatformKind::Web,
            "FireCraft keeps nothing in this browser: your settings last until the tab closes.",
        ),
    ] {
        let rig = Rig::over(platform, None);
        let mut stage = open(&rig, tall(), "Data");
        let tree = stage.tree();
        let said: Vec<String> = tree
            .nodes
            .iter()
            .filter(|it| it.role != "TextRun" && it.name.contains(why))
            .map(ToString::to_string)
            .collect();
        assert_eq!(said.len(), 1, "{platform:?}: {said:#?}");
    }
}

#[test]
fn privacy_in_settings_holds_every_line_of_the_statement() {
    covers!(UI: "SEC-093");
    let rig = Rig::open();
    let mut stage = open(&rig, window(1_280.0, 8_000.0), "Privacy");
    let whole = "Read the whole privacy statement";
    if has(&mut stage, "Button", whole) {
        rig.click(&mut stage, "Button", whole);
    }
    for text in firecraft_ui_core::app::privacy::statement_texts() {
        assert_says(&mut stage, &text);
    }
}

/// The fonts with their versions, and every row of the list of libraries, with the keyboard.
#[test]
fn about_lists_what_the_app_contains_with_its_versions() {
    covers!(UI: "UX-166", "UX-120", "UX-121");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "About");
    for one in firecraft_ui_core::app::about::bundled() {
        assert!(one.name.contains(|sign: char| sign.is_ascii_digit()));
        assert_says(&mut stage, &one.name);
    }
    let read = firecraft_ui_core::app::about::Libraries::embedded();
    let (first, last) = (&read.entries[0], read.entries.last().unwrap());
    for one in [first, last] {
        assert!(!one.version.is_empty() && !one.license.is_empty());
    }
    let row = |stage: &mut Stage<AppView>, of: [&str; 3]| {
        let tree = stage.tree();
        of.iter().all(|cell| {
            let mut cells = tree.all("GridCell");
            cells.any(|it| it.name.starts_with(cell))
        })
    };
    let parts = |one: &firecraft_ui_core::app::about::Library| {
        [one.name.clone(), one.version.clone(), one.license.clone()]
    };
    let [name, version, license] = parts(first);
    assert!(row(&mut stage, [&name, &version, &license]));
    let cell = stage.tree().starting("GridCell", &name);
    stage.click(&cell);
    rig.settle(&mut stage);
    rig.press(&mut stage, "ctrl-end");
    let [name, version, license] = parts(last);
    // The columns in the middle go under the pinned one when the last is brought into view.
    assert!(row(&mut stage, [&name, &name, &license]), "{name}");
    rig.press(&mut stage, "left");
    assert!(row(&mut stage, [&name, &version, &version]), "{name}");
    assert_eq!(
        stage.tree().all("Grid").next().unwrap().rows,
        u64::try_from(read.entries.len().saturating_add(1)).ok()
    );
}

/// The sentence comes with what it is about: it goes once something is saved.
#[test]
fn a_device_with_nothing_saved_says_so_and_what_will_be_kept() {
    covers!(UI: "CON-127", "UX-160");
    let nothing = "Nothing is saved yet";
    let next = "Settings you change are kept here, and connections once you add one.";
    let rig = Rig::over(PlatformKind::Desktop, Some(&Saved::new()));
    let mut stage = open(&rig, tall(), "Data");
    let tree = stage.tree();
    let at = |said: &str| {
        let node = tree.nodes.iter().find(|node| node.name == said);
        node.and_then(|node| node.bounds).unwrap()
    };
    // It stands under the heading, in place of the rows of nothing.
    let [_, _, _, heading] = at("Saved on this device");
    let [_, top, _, bottom] = at(nothing);
    assert!(top > heading && top - heading < 120.0, "{heading}, {top}");
    let [_, after, ..] = at(next);
    assert!(
        after >= bottom && after - bottom < 40.0,
        "{bottom}, {after}"
    );
    assert!(!says(&mut stage, "0 records"));
    rig.set("appearance.theme", "dark");
    rig.settle(&mut stage);
    assert!(!says(&mut stage, nothing) && !says(&mut stage, next));
    assert_says(&mut stage, "0 records");
}

/// A copy kept before an update is saved, though every family is empty.
#[test]
fn a_device_with_nothing_but_a_copy_kept_before_an_update_does_not_say_that_nothing_is_saved() {
    covers!(UI: "CON-127");
    let rig = Rig::over(PlatformKind::Desktop, Some(&Saved::new()));
    rig.set("appearance.theme", "dark");
    let family = DataFamily::Settings;
    rig.call_confirming::<Clear>(ClearParams { family }, "settings")
        .unwrap();
    let mut stage = open(&rig, tall(), "Data");
    assert_says(&mut stage, "Nothing is saved yet");
    rig.make_copy();
    // Not `Rig::mount`, which clears the open tabs, and with them the copy (LOC-073).
    let mut stage = rig.mount_again(tall());
    rig.press(&mut stage, "secondary-,");
    rig.click(&mut stage, "Button", "Data");
    assert!(has(&mut stage, "Group", "Copy kept before an update"));
    assert_says(&mut stage, "Every update has finished; the copy is removed");
    assert!(enabled(&mut stage, "Delete the copy"));
    assert_says(&mut stage, "0 records");
    assert!(!says(&mut stage, "Nothing is saved yet"));
}

/// The name over a row is told as well as drawn, before what the row says.
#[test]
fn every_setting_and_every_kind_of_saved_data_has_its_name_before_what_is_said_of_it() {
    covers!(UI: "UX-120");
    for platform in [PlatformKind::Desktop, PlatformKind::Web] {
        let rig = Rig::over(platform, Some(&Saved::new()));
        rig.set("appearance.theme", "dark");
        let mut stage = open(&rig, window(1_280.0, 6_000.0), "Data");
        let tree = stage.tree();
        let first_in = |tree: &Tree, group: &Node| {
            let mut inside = tree.nodes.iter().filter(|it| tree.is_inside(it, group));
            inside.next().map(|it| it.name.clone()).unwrap_or_default()
        };
        let summary = rig.call::<Summary>(SummaryParams::default()).unwrap();
        assert!(!summary.families.is_empty());
        for kept in summary.families {
            let group = tree.get("Group", &family_name(kept.family));
            let says = first_in(&tree, group);
            assert!(says.contains(" record"), "{}: {says}", group.name);
            let clear = tree.get("Button", &clear_action(kept.family));
            assert!(tree.is_inside(clear, group), "{}", group.name);
        }
        let mut left = Setting::ALL.to_vec();
        for section in SECTIONS {
            rig.click(&mut stage, "Button", section);
            let tree = stage.tree();
            left.retain(|setting| {
                let Some(group) = tree.find("Group", &setting.label()) else {
                    return true;
                };
                let says =
                    (setting.why_not_here(platform)).unwrap_or_else(|| setting.description());
                assert_eq!(first_in(&tree, group), says);
                false
            });
        }
        assert_eq!(left, [], "{platform:?}");
    }
}

/// A kind of data that is refused holds something, though nothing of it can be counted.
#[test]
fn a_kind_of_data_that_is_refused_is_listed_though_it_holds_nothing_that_is_read() {
    covers!(UI: "CON-127");
    let saved = Saved::new();
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
    rig.set("appearance.theme", "dark");
    let family = DataFamily::Settings;
    rig.call_confirming::<Clear>(ClearParams { family }, "settings")
        .unwrap();
    let pointer = b"_meta/g1/current/settings".to_vec();
    saved.kv.tamper(RECORDS, pointer, vec![1, 2, 3]);
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved.after_restart()));
    let mut stage = open(&rig, tall(), "Data");
    assert!(!says(&mut stage, "Nothing is saved yet"));
    assert_says(
        &mut stage,
        "This version does not read this kind of data as it is stored (reason unreadable_pointer)",
    );
    let clear = stage.node("Button", "Clear settings");
    assert!(clear.disabled, "{clear}");
    let why = "This version cannot clear what it does not read.";
    assert_eq!(clear.description, why);
    // What is empty and read says that.
    let clear = stage.node("Button", "Clear connections");
    assert_eq!(clear.description, "Nothing of this kind is saved.");
    // The way out is named as its button is, and it is one.
    let instead = "Erase all data removes it only together with everything else that FireCraft";
    assert_says(&mut stage, instead);
    assert!(!stage.node("Button", "Erase all data").disabled);
    for height in [4_000.0, 320.0] {
        let small = window(360.0, height);
        rig.adapt(&mut stage, small);
        is_sound("a refused kind of data", small, &mut stage);
        assert_says(&mut stage, instead);
        let _ = is_walked("a refused kind of data", 360.0, &mut stage);
    }
    rig.call_confirming::<EraseAll>(EraseParams {}, "erase")
        .unwrap();
    let left = saved.kv.entries(RECORDS).into_iter();
    assert_eq!(left.filter(|(_, value)| *value == [1, 2, 3]).count(), 0);
}

/// The activity log and its undo snapshots change together, so neither is cleared while this version
/// does not read the other.
#[test]
fn a_kind_of_data_whose_partner_is_refused_is_not_offered_for_clearing() {
    covers!(UI: "LOC-023", "LOC-042");
    let instead = "A newer version may; Erase all data removes both, together with everything else";
    for (refused, id, other, confirm, why) in [
        (
            DataFamily::UndoSnapshots,
            "undo_snapshots",
            DataFamily::Activity,
            "activity",
            "Clearing it clears the undo snapshots too, which this version does not read.",
        ),
        (
            DataFamily::Activity,
            "activity",
            DataFamily::UndoSnapshots,
            "undo_snapshots",
            "Clearing them changes the activity log too, which this version does not read.",
        ),
    ] {
        let rig = stocked();
        creates(&rig, "gina", json!({}));
        // While both are read, both are offered.
        let mut stage = open(&rig, tall(), "Data");
        assert!(enabled(&mut stage, &clear_action(other)), "{other:?}");
        let pointer = format!("_meta/g1/current/{id}").into_bytes();
        rig.saved.kv.tamper(RECORDS, pointer, vec![1, 2, 3]);
        let rig = Rig::over(PlatformKind::Desktop, Some(&rig.saved.after_restart()));
        // The engine deletes nothing of either.
        let before = rig.saved.kv.entries(RECORDS);
        let family = other;
        let error = rig
            .call_confirming::<Clear>(ClearParams { family }, confirm)
            .unwrap_err();
        assert_eq!(error.code().as_str(), "store.family.refused");
        assert_eq!(rig.saved.kv.entries(RECORDS), before);
        // So the button says that before it is pressed, and the row what there is to do instead.
        let mut stage = open(&rig, tall(), "Data");
        let clear = stage.node("Button", &clear_action(other));
        assert!(clear.disabled, "{clear}");
        assert_eq!(clear.description, why);
        assert_says(&mut stage, instead);
        assert!(!stage.node("Button", "Erase all data").disabled);
        assert!(!enabled(&mut stage, &clear_action(refused)));
        let small = window(360.0, 4_000.0);
        rig.adapt(&mut stage, small);
        is_sound("a kind of data whose partner is refused", small, &mut stage);
        assert_says(&mut stage, instead);
    }
}

/// Saved data of a kind that only a newer version knows has no row of its own.
#[test]
fn saved_data_of_an_unknown_kind_is_said_to_be_here_with_the_way_out() {
    covers!(UI: "LOC-023", "LOC-042");
    let saved = Saved::new();
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
    rig.set("appearance.theme", "dark");
    let said = "Saved data of a kind that this version does not know is also here";
    let mut stage = open(&rig, tall(), "Data");
    assert!(!says(&mut stage, said));
    let (key, value) = (b"later/g1/00".to_vec(), vec![1; 40]);
    saved.kv.tamper(RECORDS, key.clone(), value.clone());
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved.after_restart()));
    let mut stage = open(&rig, tall(), "Data");
    assert_says(&mut stage, said);
    assert_says(
        &mut stage,
        "Erase all data removes it only together with everything else",
    );
    let small = window(360.0, 4_000.0);
    rig.adapt(&mut stage, small);
    is_sound("an unknown kind of data", small, &mut stage);
    let entries = saved.kv.entries(RECORDS);
    assert!(entries.contains(&(key, value)));
    let erase = EraseParams {};
    rig.call_confirming::<EraseAll>(erase, "erase").unwrap();
    let left = saved.kv.entries(RECORDS);
    assert!(!left.iter().any(|(key, _)| key.starts_with(b"later/")));
}

/// What a clean-up removed is said also when nothing is left.
#[test]
fn a_clean_up_is_said_beside_that_nothing_is_saved() {
    covers!(UI: "CON-127");
    let (rig, mut stage) = aged(100);
    let removed = "older than their retention.";
    change_elsewhere(&rig, NAMES_KEPT, json!(1));
    rig.settle(&mut stage);
    assert_says(&mut stage, removed);
    let summary = rig.call::<Summary>(SummaryParams::default()).unwrap();
    for family in summary.families.into_iter().map(|kept| kept.family) {
        let named = serde_json::to_value(family).unwrap();
        rig.call_confirming::<Clear>(ClearParams { family }, named.as_str().unwrap())
            .unwrap();
    }
    rig.settle(&mut stage);
    assert_says(&mut stage, "Nothing is saved yet");
    assert_says(&mut stage, removed);
}
