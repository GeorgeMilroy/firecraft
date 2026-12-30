//! Settings beyond each setting's own row: what is saved, family by family (LOC-002), resetting
//! all settings or one section (LOC-051), the diagnostics bundle (ARC-082), verbose logging for
//! the session (SEC-041), the errors the interface shows (ARC-050), and what the web app says
//! about where it came from (SEC-073) and where production credentials are safer (SEC-074).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a test reports a failed unwrap as its failure"
)]

mod common;

use common::home::{ACCOUNT, HomeRig};
use common::{Rig, Saved, Shell, activate, click, copies, has, settle, shows};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_engine::commands::settings::{Get, GetParams, Set, SetParams};
use firecraft_engine::commands::usage_history::{
    Get as HistoryGet, GetParams as HistoryGetParams, Period,
};
use firecraft_engine::connections::view::Tag;
use firecraft_engine::settings::TimeZone;
use firecraft_model::Level;
use firecraft_ports::{PlatformKind, Table};
use firecraft_testkit::covers;
use firecraft_testkit::ui::{Mount, snapshot, snapshot_name};
use firecraft_ui::app::{Destination, Preferences};
use firecraft_ui::appearance::{Density, ThemeChoice};

const WIDE: f32 = 1280.0;
const NARROW: f32 = 360.0;
/// Tall enough for the whole of Settings at a wide width.
const TALL: f32 = 4000.0;

/// The store's table of records, as the store names it.
const RECORDS: Table = Table::new("records");

/// Every label, value and description in the tree, one per line.
fn everything(harness: &Shell) -> String {
    let mut text = String::new();
    for node in harness.root().children_recursive() {
        let node = node.accesskit_node();
        for part in [node.label(), node.value(), node.description()]
            .into_iter()
            .flatten()
        {
            text.push_str(&part);
            text.push('\n');
        }
    }
    text
}

fn focused_label(harness: &Shell) -> Option<String> {
    harness
        .root()
        .children_recursive()
        .find(|node| node.is_focused())
        .and_then(|node| node.accesskit_node().label())
}

/// Clicks the last button labelled `label`: the one in a dialog.
fn click_last(harness: &mut Shell, label: &str) {
    harness
        .query_all_by_role(Role::Button)
        .rfind(|node| node.accesskit_node().label().as_deref() == Some(label))
        .expect("the button")
        .click();
    harness.run_ok();
}

/// Opens Settings and scrolls `section` into view.
fn open_section(rig: &Rig, harness: &mut Shell, section: &str) {
    click(harness, "Settings");
    settle(rig, harness);
    harness
        .get_by_role_and_label(Role::Group, section)
        .scroll_to_me();
    harness.run_ok();
}

// ----- Settings → Data (LOC-002) ---------------------------------------------------------------

#[test]
fn data_shows_every_family_with_its_count_size_and_retention_and_clears_each_on_its_own() {
    covers!(UI: "LOC-002");
    let home = HomeRig::new();
    home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let mut harness = home.mount(WIDE, TALL);
    let mut preferences = harness.state().0.preferences();
    preferences.density = Density::Compact;
    harness.state_mut().0.set_preferences(preferences);
    settle(&home.rig, &mut harness);
    open_section(&home.rig, &mut harness, "Data");
    let text = everything(&harness);
    // Each family: its name, its count, the size of its keys and values, and its retention.
    for (family, kept) in [
        ("Settings", "Kept until you change them."),
        ("Connections", "Kept until you remove them."),
        (
            "Credentials",
            "Kept until you sign out, or until no connection uses them.",
        ),
    ] {
        assert!(shows(&harness, family), "{family}");
        let line = text
            .lines()
            .find(|line| line.ends_with(kept))
            .unwrap_or_else(|| panic!("{kept} not in:\n{text}"));
        assert!(
            line.starts_with("1 record, ") && line.contains(" bytes."),
            "{family}: {line}"
        );
        let bytes: u64 = line
            .trim_start_matches("1 record, ")
            .split(' ')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert!(bytes > 0, "{family}: {line}");
    }
    // Each is cleared on its own: clearing the connections leaves the rest.
    for action in ["Clear settings", "Clear connections", "Clear credentials"] {
        assert!(
            harness
                .query_by_role_and_label(Role::Button, action)
                .is_some_and(|node| !node.accesskit_node().is_disabled()),
            "{action}"
        );
    }
    click(&mut harness, "Clear connections");
    settle(&home.rig, &mut harness);
    click_last(&mut harness, "Clear connections");
    settle(&home.rig, &mut harness);
    assert!(home.list().is_empty());
    assert_eq!(harness.state().0.preferences().density, Density::Compact);
    assert!(
        home.saved
            .kv
            .entries(RECORDS)
            .iter()
            .any(|(key, _)| key.starts_with(b"credentials")),
        "the credentials stay"
    );
}

#[test]
fn clearing_credentials_that_may_hold_a_google_sign_in_names_where_to_revoke_it() {
    covers!(UI: "LOC-002");
    covers!("SEC-092");
    let home = HomeRig::new();
    home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    // A credential that cannot be read may be a Google sign-in: the engine cannot count them.
    let (key, mut value) = home
        .saved
        .kv
        .entries(RECORDS)
        .into_iter()
        .find(|(key, _)| key.starts_with(b"credentials"))
        .unwrap();
    // Of the sealed bytes: with an envelope that no build knows the whole kind would be refused.
    *value.get_mut(20).unwrap() ^= 1;
    home.saved.kv.tamper(RECORDS, key, value);
    let home = home.restarted(firecraft_engine::CredentialHome::Vault, true);
    let mut harness = home.mount(WIDE, TALL);
    open_section(&home.rig, &mut harness, "Data");
    assert!(
        harness
            .query_by_role_and_label(Role::Button, "Clear credentials")
            .is_some(),
        "{}",
        everything(&harness)
    );
    click(&mut harness, "Clear credentials");
    settle(&home.rig, &mut harness);
    assert!(has(&harness, Role::Dialog, "Clear the saved credentials?"));
    let text = everything(&harness);
    assert!(text.contains("not revoked at Google"), "{text}");
    assert!(shows(
        &harness,
        firecraft_ui::app::google_permissions_page()
    ));
    click(&mut harness, "Cancel");
}

// ----- reset (LOC-051) -------------------------------------------------------------------------

/// The app over a device with a connection, with the theme, density and a port changed.
fn changed(home: &HomeRig) -> Shell {
    home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let mut harness = home.mount(WIDE, TALL);
    let mut preferences = harness.state().0.preferences();
    preferences.theme = ThemeChoice::Light;
    preferences.density = Density::Compact;
    preferences.emulator_hub_port = 4410;
    harness.state_mut().0.set_preferences(preferences);
    settle(&home.rig, &mut harness);
    click(&mut harness, "Settings");
    settle(&home.rig, &mut harness);
    harness
}

#[test]
fn reset_all_asks_first_and_then_leaves_every_setting_at_its_default_and_the_data_as_it_was() {
    covers!(UI: "LOC-051");
    let home = HomeRig::new();
    let mut harness = changed(&home);
    let records_before = home.saved.kv.entries(RECORDS).len();
    click(&mut harness, "Reset all settings");
    settle(&home.rig, &mut harness);
    assert!(has(&harness, Role::Dialog, "Reset all settings?"));
    assert!(
        shows(
            &harness,
            "Every setting goes back to its default. Your connections, credentials and other \
             saved data stay as they are."
        ),
        "{}",
        everything(&harness)
    );
    // The safe choice has the focus; Cancel changes nothing.
    assert_eq!(focused_label(&harness).as_deref(), Some("Cancel"));
    click(&mut harness, "Cancel");
    settle(&home.rig, &mut harness);
    assert_eq!(harness.state().0.preferences().density, Density::Compact);
    // Confirmed, one command resets them all.
    click(&mut harness, "Reset all settings");
    settle(&home.rig, &mut harness);
    click_last(&mut harness, "Reset settings");
    settle(&home.rig, &mut harness);
    assert!(harness.query_all_by_role(Role::Dialog).next().is_none());
    assert_eq!(harness.state().0.preferences(), Preferences::default());
    assert!(shows(&harness, "The settings are back to their defaults."));
    assert_eq!(home.list().len(), 1, "the connection stays");
    assert!(
        home.saved
            .kv
            .entries(RECORDS)
            .iter()
            .any(|(key, _)| key.starts_with(b"credentials")),
        "the credential stays"
    );
    assert!(home.saved.kv.entries(RECORDS).len() >= records_before.saturating_sub(1));
}

#[test]
fn reset_of_one_section_leaves_the_other_sections_settings() {
    covers!(UI: "LOC-051");
    let home = HomeRig::new();
    let mut harness = changed(&home);
    harness
        .get_by_role_and_label(Role::Button, "Reset Appearance settings")
        .scroll_to_me();
    harness.run_ok();
    click(&mut harness, "Reset Appearance settings");
    settle(&home.rig, &mut harness);
    assert!(has(
        &harness,
        Role::Dialog,
        "Reset the Appearance settings?"
    ));
    click_last(&mut harness, "Reset settings");
    settle(&home.rig, &mut harness);
    let preferences = harness.state().0.preferences();
    assert_eq!(preferences.theme, Preferences::default().theme);
    assert_eq!(preferences.density, Density::Comfortable);
    assert_eq!(preferences.emulator_hub_port, 4410, "Behavior stays");
    assert_eq!(home.list().len(), 1);
}

/// Saves the setting `key` as another program that asks would, with its confirmation.
fn save_setting(home: &HomeRig, key: &str, value: u32) {
    home.call::<Set>(
        SetParams {
            key: key.to_owned(),
            value: value.into(),
        },
        Some(key),
    )
    .unwrap();
}

fn saved_setting(home: &HomeRig, key: &str) -> Option<u64> {
    home.call::<Get>(
        GetParams {
            key: Some(key.to_owned()),
        },
        None,
    )
    .unwrap()
    .settings
    .pop()
    .and_then(|setting| setting.value.as_u64())
}

#[test]
fn a_reset_names_each_change_that_weakens_a_protection_and_confirms_exactly_those() {
    covers!(UI: "SEC-131", "LOC-051", "LOC-044");
    let home = HomeRig::new();
    save_setting(&home, "retention.activity_days", 60);
    save_setting(&home, "undo.capture_items", 100);
    save_setting(&home, "safety.large_read_items", 10);
    let mut harness = home.mount(WIDE, TALL);
    click(&mut harness, "Settings");
    settle(&home.rig, &mut harness);
    click(&mut harness, "Reset all settings");
    settle(&home.rig, &mut harness);
    for line in [
        "Days the activity log is kept: 60 to 30",
        "Documents a read may reach before FireCraft asks: 10 to 1000",
    ] {
        assert!(shows(&harness, line), "{line}: {}", everything(&harness));
    }
    // A limit raised is not one: more is kept for Undo.
    assert!(!everything(&harness).contains("Items one change keeps"));
    // It says what is deleted, and does not say that all saved data stays.
    assert!(everything(&harness).contains("is deleted at once"));
    assert!(!everything(&harness).contains("other saved data stay"));
    assert_eq!(focused_label(&harness).as_deref(), Some("Cancel"));
    click(&mut harness, "Cancel");
    settle(&home.rig, &mut harness);
    assert_eq!(saved_setting(&home, "retention.activity_days"), Some(60));
    click(&mut harness, "Reset all settings");
    settle(&home.rig, &mut harness);
    click_last(&mut harness, "Reset settings");
    settle(&home.rig, &mut harness);
    assert!(shows(&harness, "The settings are back to their defaults."));
    assert_eq!(saved_setting(&home, "retention.activity_days"), Some(30));
    assert_eq!(saved_setting(&home, "undo.capture_items"), Some(500));
    assert_eq!(saved_setting(&home, "safety.large_read_items"), Some(1000));
}

#[test]
fn a_reset_of_a_section_names_only_that_sections_changes() {
    covers!(UI: "SEC-131", "LOC-051");
    let home = HomeRig::new();
    save_setting(&home, "retention.activity_days", 60);
    save_setting(&home, "safety.large_read_items", 10);
    save_setting(&home, "behavior.emulator_hub_port", 4_500);
    let mut harness = changed(&home);
    click(&mut harness, "Reset Behavior settings");
    settle(&home.rig, &mut harness);
    let named = everything(&harness);
    assert!(!named.contains("before FireCraft asks"));
    assert!(!named.contains("activity log is kept"));
    click_last(&mut harness, "Reset settings");
    settle(&home.rig, &mut harness);
    assert_eq!(
        saved_setting(&home, "behavior.emulator_hub_port"),
        Some(4_400)
    );
    assert_eq!(saved_setting(&home, "safety.large_read_items"), Some(10));
    assert_eq!(saved_setting(&home, "retention.activity_days"), Some(60));
}

/// A setting changed elsewhere between the question and the answer: the user was not asked about
/// it, so nothing is confirmed for them and nothing is reset.
#[test]
fn a_reset_confirms_nothing_the_user_was_not_asked_about() {
    covers!(UI: "SEC-131");
    let home = HomeRig::new();
    let mut harness = changed(&home);
    click(&mut harness, "Reset all settings");
    settle(&home.rig, &mut harness);
    assert!(!everything(&harness).contains("activity log is kept"));
    save_setting(&home, "retention.activity_days", 60);
    click_last(&mut harness, "Reset settings");
    settle(&home.rig, &mut harness);
    assert_eq!(saved_setting(&home, "retention.activity_days"), Some(60));
    assert_eq!(harness.state().0.preferences().density, Density::Compact);
    assert!(
        everything(&harness).contains("so they were not reset"),
        "{}",
        everything(&harness)
    );
    // Asked again, it is named.
    click(&mut harness, "Reset all settings");
    settle(&home.rig, &mut harness);
    assert!(shows(&harness, "Days the activity log is kept: 60 to 30"));
}

/// The press comes in the very frame that learns of the change: the button pressed belongs to the
/// dialog drawn before, which did not name it.
#[test]
fn a_reset_confirms_nothing_that_was_not_drawn_before_the_press() {
    covers!(UI: "SEC-131", "UX-162");
    let home = HomeRig::new();
    let mut harness = changed(&home);
    click(&mut harness, "Reset all settings");
    settle(&home.rig, &mut harness);
    assert!(!everything(&harness).contains("activity log is kept"));
    save_setting(&home, "retention.activity_days", 60);
    // One frame hears of the change and asks for the settings again; the engine answers.
    harness.step();
    home.rig.spawner.run_until_stalled();
    assert!(!everything(&harness).contains("activity log is kept"));
    // Pressed at once, in the next frame: a click of the pointer would take several.
    harness
        .query_all_by_role(Role::Button)
        .rfind(|node| node.accesskit_node().label().as_deref() == Some("Reset settings"))
        .expect("the button")
        .click_accesskit();
    settle(&home.rig, &mut harness);
    assert_eq!(saved_setting(&home, "retention.activity_days"), Some(60));
    // The dialog is still there and names it now, with what the shorter period deletes.
    assert!(shows(&harness, "Days the activity log is kept: 60 to 30"));
    assert!(everything(&harness).contains("Every activity entry older than the new period"));
    click_last(&mut harness, "Reset settings");
    settle(&home.rig, &mut harness);
    assert_eq!(saved_setting(&home, "retention.activity_days"), Some(30));
    assert!(shows(&harness, "The settings are back to their defaults."));
}

/// Lowering the size limit deletes what Undo needs first (LOC-033), which no other limit does.
#[test]
fn a_reset_of_the_size_limit_says_that_undo_is_lost() {
    covers!(UI: "LOC-044", "LOC-033", "UX-162");
    let home = HomeRig::new();
    save_setting(&home, "store.size_limit_mib", 2048);
    let mut harness = home.mount(WIDE, TALL);
    click(&mut harness, "Settings");
    settle(&home.rig, &mut harness);
    click(&mut harness, "Reset all settings");
    settle(&home.rig, &mut harness);
    let said = everything(&harness);
    assert!(
        said.contains("Size limit of the saved data, in MiB: 2048 to 1024"),
        "{said}"
    );
    assert!(said.contains("so they can no longer be undone"), "{said}");
}

/// The usage history counts its days in the system's time zone: the engine is told how the
/// system shows times when the setting changes. Five hours west of UTC, the epoch is the day
/// before.
#[test]
fn a_change_of_the_time_zone_tells_the_engine_how_the_system_shows_times() {
    covers!(UI: "ARC-072", "PRD-051");
    let home = HomeRig::new();
    home.rig.time_format.set(Some(-300), None);
    let mut harness = home.mount(WIDE, TALL);
    let today = |home: &HomeRig| {
        let output = home
            .call::<HistoryGet>(
                HistoryGetParams {
                    period: Period::Today,
                    connection: None,
                    day: None,
                },
                None,
            )
            .unwrap();
        output.to
    };
    assert_eq!(today(&home), "1970-01-01", "nothing was told yet");
    for time_zone in [TimeZone::Utc, TimeZone::System] {
        let mut preferences = harness.state().0.preferences();
        preferences.time_zone = time_zone;
        harness.state_mut().0.set_preferences(preferences);
        settle(&home.rig, &mut harness);
    }
    assert_eq!(today(&home), "1969-12-31");
}

#[test]
fn without_a_store_the_session_settings_are_reset() {
    covers!(UI: "LOC-051");
    let mut rig = Rig::new();
    rig.preferences.density = Density::Compact;
    let mut harness = rig.mount_at(WIDE, TALL);
    click(&mut harness, "Settings");
    click(&mut harness, "Reset all settings");
    click_last(&mut harness, "Reset settings");
    settle(&rig, &mut harness);
    assert_eq!(harness.state().0.preferences(), Preferences::default());
}

// ----- diagnostics and verbose logging (ARC-082, SEC-041) --------------------------------------

#[test]
fn copy_diagnostics_shows_the_bundle_to_select_and_copies_it_without_identifiers() {
    covers!(UI: "ARC-082", "SEC-041");
    let home = HomeRig::new();
    home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let mut harness = home.mount(WIDE, TALL);
    let view = home.list().pop().unwrap();
    open_section(&home.rig, &mut harness, "About");
    click(&mut harness, "Copy diagnostics");
    settle(&home.rig, &mut harness);
    // Shown as text to select, in a field that reads it out.
    let field = harness
        .query_all_by_role(Role::MultilineTextInput)
        .find(|node| node.accesskit_node().label().as_deref() == Some("Diagnostics"))
        .expect("the bundle is shown in a field of its own");
    let shown = field.accesskit_node().value().unwrap_or_default();
    for fact in [
        "Version: 9.8.7",
        "Build: 0123456789ab",
        "Platform: Desktop",
        "Renderer: not reported by this host",
        "Verbose logging: off",
        "- Network requests: available",
        "Recent errors by category:",
    ] {
        assert!(shown.contains(fact), "{fact} not in:\n{shown}");
    }
    click(&mut harness, "Copy");
    let copied = copies(&harness).pop().expect("Copy asked to copy");
    assert_eq!(copied, shown);
    for identifier in [
        view.project_id.as_str(),
        view.id.as_str(),
        view.name.as_str(),
        ACCOUNT,
    ] {
        assert!(!copied.contains(identifier), "{identifier} in:\n{copied}");
    }
}

#[test]
fn verbose_logging_is_for_this_session_and_shows_while_it_is_on() {
    covers!(UI: "SEC-041");
    let saved = Saved::new();
    let rig = Rig::with_saved(&saved);
    let mut harness = rig.mount_at(WIDE, TALL);
    settle(&rig, &mut harness);
    assert!(!harness.state().0.engine().logger().enabled(Level::Debug));
    assert!(!shows(&harness, "Verbose logging is on"));
    open_section(&rig, &mut harness, "About");
    activate(
        &mut harness,
        Role::Switch,
        "Verbose logging for this session",
    );
    settle(&rig, &mut harness);
    assert!(harness.state().0.engine().logger().enabled(Level::Debug));
    // The status bar says so, whatever the workspace shows.
    click(&mut harness, "Home");
    assert!(shows(&harness, "Verbose logging is on"));
    // Nothing saved it: the next start logs at the default level again.
    drop(harness);
    let rig = Rig::with_saved(&saved.after_restart());
    let harness = rig.mount_at(WIDE, TALL);
    assert!(!harness.state().0.engine().logger().enabled(Level::Debug));
    assert!(!shows(&harness, "Verbose logging is on"));
}

// ----- errors as shown (ARC-050) ---------------------------------------------------------------

#[test]
fn an_error_shows_its_category_message_and_next_step_with_the_code_only_in_its_details() {
    covers!(UI: "ARC-050");
    let mut rig = Rig::new();
    // Without `app.info` the engine refuses the call: About shows the error panel.
    rig.with_commands = false;
    let mut harness = rig.mount_at(WIDE, TALL);
    click(&mut harness, "Settings");
    settle(&rig, &mut harness);
    assert!(
        harness.query_all_by_role(Role::Alert).any(|node| {
            node.accesskit_node().label().as_deref()
                == Some("The version and build of FireCraft could not be read.")
        }),
        "the error panel"
    );
    let text = everything(&harness);
    assert!(text.lines().any(|line| line == "Not found"), "{text}");
    assert!(
        text.lines()
            .any(|line| line.starts_with("Open About again to retry.")),
        "{text}"
    );
    // The code is in the details, folded away until asked for.
    assert!(
        !text.lines().any(|line| line == "command.not_found"),
        "{text}"
    );
    harness.get_by_label("Details").click();
    harness.run_ok();
    assert!(shows(&harness, "command.not_found"));
    // And the diagnostics count it by its category and code.
    activate(&mut harness, Role::Button, "Copy diagnostics");
    settle(&rig, &mut harness);
    let shown = harness
        .query_all_by_role(Role::MultilineTextInput)
        .find_map(|node| node.accesskit_node().value())
        .unwrap_or_else(|| everything(&harness));
    assert!(
        shown.contains("- Not found: 1, code command.not_found"),
        "{shown}"
    );
}

// ----- the web (SEC-073, SEC-074) --------------------------------------------------------------

/// The web app, with the origin the browser host gives it.
fn web(rig: &Rig) -> Shell {
    let app = rig.app().with_origin("https://firecraft.example.com");
    let mut harness = rig.mount_app(WIDE, TALL, app);
    settle(rig, &mut harness);
    harness
}

#[test]
fn the_web_app_shows_its_origin_and_build_hash_as_what_an_altered_copy_could_falsify() {
    covers!(UI: "SEC-073");
    let mut rig = Rig::new();
    rig.platform = PlatformKind::Web;
    let mut harness = web(&rig);
    open_section(&rig, &mut harness, "About");
    assert!(shows(&harness, "Where this page came from"));
    assert!(shows(&harness, "https://firecraft.example.com"));
    assert!(shows(&harness, common::COMMIT));
    let text = everything(&harness);
    assert!(
        text.contains("An altered copy of FireCraft could show other values here"),
        "{text}"
    );
    // The desktop app shows nothing of it.
    let rig = Rig::new();
    let mut harness = rig.mount_at(WIDE, TALL);
    open_section(&rig, &mut harness, "About");
    assert!(!shows(&harness, "Where this page came from"));
}

#[test]
fn the_web_home_says_that_the_desktop_app_or_a_hosted_copy_is_safer_for_production_credentials() {
    covers!(UI: "SEC-074");
    let sentence = firecraft_ui::app::capability::safer_choice();
    let mut rig = Rig::new();
    rig.platform = PlatformKind::Web;
    let mut harness = web(&rig);
    assert_eq!(harness.state().0.destination(), Destination::Start);
    assert!(shows(&harness, &sentence));
    // Only on Home, and only on the web.
    click(&mut harness, "Settings");
    assert!(!shows(&harness, &sentence));
    let rig = Rig::new();
    let harness = rig.mount(WIDE);
    assert!(!shows(&harness, &sentence));
}

#[test]
fn on_the_web_add_connection_says_where_production_credentials_are_safer_before_the_methods() {
    covers!(UI: "SEC-074");
    let sentence = firecraft_ui::app::capability::safer_choice();
    let web = common::adding::Adding::on(PlatformKind::Web);
    let mut harness = web.mount(WIDE, TALL);
    common::adding::open_add(&mut harness);
    // Read inside the dialog only: Home behind it says the same sentence.
    let mut text = String::new();
    for node in harness
        .get_by_role_and_label(Role::Dialog, "Add connection")
        .children_recursive()
    {
        let node = node.accesskit_node();
        for part in [node.label(), node.value(), node.description()]
            .into_iter()
            .flatten()
        {
            text.push_str(&part);
            text.push('\n');
        }
    }
    let notice = text.find(&sentence).expect("the notice in Add connection");
    let first_method = text
        .find("Use a service account key")
        .expect("the key method");
    assert!(notice < first_method, "{text}");
    // Not on desktop.
    let desktop = common::adding::Adding::on(PlatformKind::Desktop);
    let mut harness = desktop.mount(WIDE, TALL);
    common::adding::open_add(&mut harness);
    assert!(!everything(&harness).contains(&sentence));
}

// ----- pictures --------------------------------------------------------------------------------

/// A view to snapshot: its name, the platform and how to reach it.
type View = (&'static str, PlatformKind, fn(&Rig, &mut Shell));

fn views() -> Vec<View> {
    vec![
        (
            "settings-reset-dialog",
            PlatformKind::Desktop,
            |rig, harness| {
                click(harness, "Settings");
                click(harness, "Reset all settings");
                settle(rig, harness);
            },
        ),
        (
            "about-diagnostics",
            PlatformKind::Desktop,
            |rig, harness| {
                open_section(rig, harness, "About");
                activate(harness, Role::Button, "Copy diagnostics");
                settle(rig, harness);
                harness
                    .get_by_role_and_label(Role::Button, "Copy")
                    .scroll_to_me();
                harness.run_ok();
            },
        ),
        ("about-web-origin", PlatformKind::Web, |rig, harness| {
            open_section(rig, harness, "About");
            harness
                .get_by_label("Where this page came from")
                .scroll_to_me();
            harness.run_ok();
        }),
        ("home-web-safer-choice", PlatformKind::Web, |_, _| {}),
    ]
}

#[test]
fn the_new_settings_views_in_both_themes_at_the_narrowest_and_a_wide_width() {
    covers!(UI: "UX-046", "QA-065", "LOC-051", "ARC-082", "SEC-073", "SEC-074");
    let mut failures = Vec::new();
    for (subject, platform, setup) in views() {
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            for width in [NARROW, WIDE] {
                let mut rig = Rig::new().theme(theme);
                rig.platform = platform;
                let app = rig.app().with_origin("https://firecraft.example.com");
                let mut harness = rig.mount_app(width, 900.0, app);
                settle(&rig, &mut harness);
                setup(&rig, &mut harness);
                harness.remove_cursor();
                harness.run_ok();
                let problems = firecraft_testkit::ui::tree::problems(&harness);
                assert!(problems.is_empty(), "{subject} {width}: {problems:#?}");
                let name =
                    snapshot_name(&format!("shell-{subject}"), &Mount::new(width).theme(theme));
                if let Err(error) = snapshot(&harness, &name) {
                    failures.push(format!("{name}: {error}"));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "snapshots differ:\n{}",
        failures.join("\n")
    );
}
