//! Interface tests of the settings kept through the engine (ARC-090), of Settings → Data
//! (LOC-040, LOC-042, LOC-045, SEC-092, SEC-124) and of what the interface shows for each state
//! of the local store (LOC-016, LOC-023, ARC-045), on an engine over the ports' fakes. Each
//! state is reached by driving the fakes, as a real device would reach it; no test sets a state.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    reason = "a failed unwrap or assertion is how a test reports"
)]

mod common;

use std::sync::Arc;

use common::emulators::Emulating;
use common::home::{ACCOUNT, HomeRig};
use common::{Rig, Saved, Shell, activate, click, has, settle, shows};
use egui::Key;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_engine::CredentialHome;
use firecraft_engine::commands::settings::{Set, SetParams};
use firecraft_engine::connections::view::{ConnectionState, CredentialNeed, Tag};
use firecraft_engine::settings::{Settings, TABLE};
use firecraft_engine::{Caller, StoreState};
use firecraft_model::{Category, Error, error_code};
use firecraft_ports::fakes::{FakeFileSink, FakeFileSource, FakeKeyProtector, block_on};
use firecraft_ports::{InstanceLock as _, KeyUnavailable, PlatformKind, Table};
use firecraft_testkit::covers;
use firecraft_testkit::ui::keyboard::press;
use firecraft_testkit::ui::{Mount, snapshot, snapshot_name};
use firecraft_ui::app::{App, Destination, Host, Preferences, google_permissions_page};
use firecraft_ui::appearance::{Density, ThemeChoice};

/// The store's table of records, as the store names it.
const RECORDS: Table = Table::new("records");

/// The app over `saved`, mounted `width` wide and tall enough for Settings, with every answer
/// of the engine in.
fn mount(rig: &Rig, width: f32) -> Shell {
    let mut harness = rig.mount_at(width, 2400.0);
    settle(rig, &mut harness);
    harness
}

/// Opens Settings and shows its Data section.
fn open_data(rig: &Rig, harness: &mut Shell) {
    click(harness, "Settings");
    settle(rig, harness);
    harness
        .get_by_role_and_label(Role::Group, "Data")
        .scroll_to_me();
    harness.run_ok();
}

/// A device on which the user chose the dark theme and compact density in an earlier run.
fn device_with_settings() -> Saved {
    let saved = Saved::new();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    click(&mut harness, "Settings");
    activate(&mut harness, Role::RadioButton, "Dark");
    activate(&mut harness, Role::RadioButton, "Compact");
    settle(&rig, &mut harness);
    saved.after_restart()
}

/// The store's state, as the engine of the mounted app reports it.
/// The rig's report with the ports the web store needs all supported.
fn web_store_ports(rig: &Rig) -> firecraft_ports::CapabilityReport {
    use firecraft_ports::{PortKind, Support};
    [
        PortKind::KvStore,
        PortKind::KeyProtector,
        PortKind::InstanceLock,
    ]
    .into_iter()
    .fold(rig.capabilities.clone(), |report, port| {
        report.with(port, None, Support::Supported)
    })
}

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

fn state(harness: &Shell) -> StoreState {
    harness.state().0.engine().store_state()
}

/// Whether a button labelled `label` is there and can be pressed.
fn enabled(harness: &Shell, label: &str) -> bool {
    harness.query_all_by_role(Role::Button).any(|node| {
        node.accesskit_node().label().as_deref() == Some(label)
            && !node.accesskit_node().is_disabled()
    })
}

/// The label of the control that has the keyboard focus.
fn focused_label(harness: &Shell) -> Option<String> {
    harness
        .query_all_by_role(Role::Button)
        .find(|node| node.is_focused())
        .and_then(|node| node.accesskit_node().label())
}

/// Every label in the tree, for the message of a failed assertion.
fn labels(harness: &Shell) -> Vec<String> {
    harness
        .root()
        .children_recursive()
        .filter_map(|node| node.accesskit_node().label())
        .collect()
}

/// Types `text` into the field labelled `label`.
fn type_into(harness: &mut Shell, label: &str, text: &str) {
    let field = harness.get_by_role_and_label(Role::TextInput, label);
    field.focus();
    field.type_text(text);
    harness.run_ok();
}

/// Clicks the last button labelled `label`: the one in a dialog, which is drawn after the
/// screen's control of the same name.
fn click_last(harness: &mut Shell, label: &str) {
    harness
        .query_all_by_role(Role::Button)
        .rfind(|node| node.accesskit_node().label().as_deref() == Some(label))
        .expect("the button")
        .click();
    harness.run_ok();
}

// ----- settings kept -----------------------------------------------------------------------

#[test]
fn a_setting_changed_is_kept_and_is_there_after_a_restart() {
    covers!(UI: "ARC-090", "UX-164");
    let saved = Saved::new();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    assert_eq!(state(&harness), StoreState::Ready { created: true });
    click(&mut harness, "Settings");
    // Kept, so the screen does not say the settings last for the session.
    assert!(!shows(
        &harness,
        "Changes to settings last until FireCraft closes"
    ));
    activate(&mut harness, Role::RadioButton, "Dark");
    activate(&mut harness, Role::RadioButton, "24-hour");
    type_into(&mut harness, "Emulator Hub port", "1");
    // Applied when the field is left.
    harness.key_press(egui::Key::Enter);
    settle(&rig, &mut harness);
    assert_eq!(harness.state().0.preferences().emulator_hub_port, 44001);
    drop(harness);

    let again = Rig::with_saved(&saved.after_restart());
    let harness = mount(&again, 1280.0);
    let kept = harness.state().0.preferences();
    assert_eq!(kept.theme, ThemeChoice::Dark);
    assert_eq!(
        kept.clock,
        firecraft_engine::settings::ClockFormat::TwentyFourHour
    );
    assert_eq!(kept.emulator_hub_port, 44001);
    assert!(harness.ctx.global_style().visuals.dark_mode);
}

#[test]
fn a_port_that_discovery_cannot_use_stays_in_its_field_with_the_reason_and_is_not_sent() {
    covers!(UI: "UX-164", "CON-118");
    let saved = Saved::new();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    click(&mut harness, "Settings");
    // 4000 followed by 99: no port is that large.
    type_into(&mut harness, "Emulator UI port", "99");
    harness.key_press(egui::Key::Enter);
    settle(&rig, &mut harness);
    assert!(shows(&harness, "Enter a port from 1 to 65535."));
    assert_eq!(
        harness.state().0.preferences().emulator_ui_port,
        Preferences::default().emulator_ui_port
    );
}

#[test]
fn the_first_frames_show_the_defaults_and_a_saved_system_theme_never_flashes_another() {
    covers!(UI: "ARC-090", "ARC-040");
    // The saved settings: compact, and the theme that follows the system.
    let saved = Saved::new();
    {
        let rig = Rig::with_saved(&saved);
        let mut harness = mount(&rig, 1280.0);
        click(&mut harness, "Settings");
        activate(&mut harness, Role::RadioButton, "Compact");
        settle(&rig, &mut harness);
    }
    for system_dark in [false, true] {
        let rig = Rig::with_saved(&saved.after_restart());
        // The engine has not answered: the first frames are drawn with the defaults.
        let mut harness = rig.mount_sized(1280.0, 720.0);
        harness.input_mut().system_theme = Some(if system_dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
        let mut seen = Vec::new();
        for _ in 0..3 {
            harness.step();
            seen.push(harness.ctx.global_style().visuals.dark_mode);
        }
        assert_eq!(harness.state().0.preferences(), Preferences::default());
        // The answer arrives: the density changes, the theme stays the system's throughout.
        for _ in 0..4 {
            rig.spawner.run_until_stalled();
            harness.step();
            seen.push(harness.ctx.global_style().visuals.dark_mode);
        }
        assert_eq!(harness.state().0.preferences().density, Density::Compact);
        assert!(
            seen.iter().all(|dark| *dark == seen[0]),
            "the theme changed while the settings were read: {seen:?}"
        );
    }
}

#[test]
fn a_change_the_engine_refuses_goes_back_to_what_is_saved_and_its_row_says_why() {
    covers!(UI: "UX-164", "ARC-040");
    let saved = Saved::new();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    click(&mut harness, "Settings");
    // The disk refuses every write from now on.
    saved.kv.cut_after(0);
    activate(&mut harness, Role::RadioButton, "Dark");
    // Shown at once, before the engine has answered.
    assert_eq!(harness.state().0.preferences().theme, ThemeChoice::Dark);
    settle(&rig, &mut harness);
    assert_eq!(harness.state().0.preferences().theme, ThemeChoice::System);
    assert!(
        harness
            .query_all_by_label_contains(
                "Your change was not saved: internal error, code fake.kv.cut."
            )
            .next()
            .is_some()
    );
    assert!(has(
        &harness,
        Role::Status,
        "Your change was not saved: internal error, code fake.kv.cut. The saved value is shown again."
    ));
    // The other rows say nothing.
    assert_eq!(
        harness
            .query_all_by_role(Role::Status)
            .filter(|node| node
                .accesskit_node()
                .label()
                .is_some_and(|label| label.starts_with("Your change was not saved")))
            .count(),
        1
    );
}

#[test]
fn a_change_made_here_sends_only_that_setting_and_keeps_one_made_elsewhere() {
    covers!(UI: "ARC-090", "UX-164");
    let saved = Saved::new();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    click(&mut harness, "Settings");
    // Another caller of the engine changes the density, and the window has not drawn since.
    let mut compact = Settings::default();
    compact.density = firecraft_engine::settings::Density::Compact;
    let density = TABLE
        .iter()
        .map(|row| row.key)
        .find(|key| compact.get(key) != Settings::default().get(key))
        .unwrap();
    let elsewhere = harness
        .state()
        .0
        .engine()
        .by(Caller::Cli)
        .call::<Set>(SetParams {
            key: density.to_owned(),
            value: compact.get(density).unwrap(),
        });
    rig.spawner.run_until_stalled();
    drop(elsewhere);
    // In the next frame, the user changes the theme.
    activate(&mut harness, Role::RadioButton, "Dark");
    settle(&rig, &mut harness);
    let shown = harness.state().0.preferences();
    assert_eq!(shown.theme, ThemeChoice::Dark);
    assert_eq!(
        shown.density,
        Density::Compact,
        "the change made elsewhere was overwritten"
    );
    drop(harness);
    let again = Rig::with_saved(&saved.after_restart());
    let harness = mount(&again, 1280.0);
    assert_eq!(harness.state().0.preferences().density, Density::Compact);
    assert_eq!(harness.state().0.preferences().theme, ThemeChoice::Dark);
}

// ----- the store's states ------------------------------------------------------------------

#[test]
fn a_store_whose_key_is_gone_says_so_offers_to_try_again_and_changes_nothing() {
    covers!(UI: "LOC-016");
    let mut saved = device_with_settings();
    let before = saved.kv.entries(RECORDS);
    saved.keys = FakeKeyProtector::new().deriving();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    assert!(matches!(state(&harness), StoreState::KeyUnreadable { .. }));
    let message = "Your saved data cannot be read: the key that protects it is not in this \
                   device's keychain. Nothing was changed. There is no way to read it without \
                   that key.";
    assert!(has(&harness, Role::Status, message));
    assert!(has(&harness, Role::Button, "Try again"));
    assert!(has(&harness, Role::Button, "Open Settings, Data"));
    // The banner never offers to erase: that is an action of its own in Settings → Data.
    assert!(!has(&harness, Role::Button, "Erase all data"));
    // The defaults, for this session only.
    assert_eq!(harness.state().0.preferences(), Preferences::default());
    click(&mut harness, "Try again");
    settle(&rig, &mut harness);
    assert_eq!(saved.kv.entries(RECORDS), before, "nothing was changed");
    assert_eq!(saved.keys.created(), 0, "no key was made in its place");

    // The banner leads to Settings → Data, which says the same and offers to erase.
    click(&mut harness, "Open Settings, Data");
    assert_eq!(harness.state().0.destination(), Destination::Settings);
    assert!(has(&harness, Role::Status, message));
    assert!(enabled(&harness, "Erase all data"));
    assert!(shows(
        &harness,
        "Changes to settings last until FireCraft closes, because your saved data cannot be read. \
         The settings that FireCraft reads from your saved data cannot be changed meanwhile."
    ));
    // Never an empty list while the store is not open.
    assert!(!shows(&harness, "Nothing is saved yet"));
}

#[test]
fn trying_again_once_the_keychain_gives_the_key_opens_the_saved_data() {
    covers!(UI: "LOC-016");
    let saved = device_with_settings();
    saved.keys.set_unavailable(Some(KeyUnavailable::Locked));
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    assert!(has(
        &harness,
        Role::Status,
        "Your saved data cannot be read: the keychain that holds the key that protects it is \
         locked. Nothing was changed. There is no way to read it without that key."
    ));
    // The user unlocks the keychain and tries again.
    saved.keys.set_unavailable(None);
    click(&mut harness, "Try again");
    settle(&rig, &mut harness);
    assert!(matches!(state(&harness), StoreState::Ready { .. }));
    assert!(!has(&harness, Role::Button, "Try again"));
    assert_eq!(harness.state().0.preferences().theme, ThemeChoice::Dark);
    assert_eq!(harness.state().0.preferences().density, Density::Compact);
}

#[test]
fn a_damaged_store_is_refused_left_untouched_and_never_retried() {
    covers!(UI: "LOC-023");
    let mut saved = Saved::new();
    saved.keys = FakeKeyProtector::with_device_key(1).deriving();
    saved
        .kv
        .tamper(RECORDS, b"settings/g1/00".to_vec(), vec![1, 2, 3]);
    let before = saved.kv.entries(RECORDS);
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    assert!(matches!(state(&harness), StoreState::Refused { .. }));
    assert!(
        harness
            .query_all_by_label_contains(
                "Your saved data is damaged in a way this version cannot read"
            )
            .next()
            .is_some()
    );
    assert!(
        harness
            .query_all_by_label_contains("so it was left untouched")
            .next()
            .is_some()
    );
    assert!(!has(&harness, Role::Button, "Try again"));
    open_data(&rig, &mut harness);
    assert_eq!(saved.kv.entries(RECORDS), before);
}

#[test]
fn while_another_firecraft_holds_the_store_this_window_says_so_and_keeps_nothing() {
    covers!(UI: "ARC-045", "UX-164");
    let saved = device_with_settings();
    let other = block_on(saved.lock.try_acquire()).unwrap().unwrap();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    assert_eq!(state(&harness), StoreState::HeldElsewhere);
    let message = "Another FireCraft is using your saved data, so this window changes nothing \
                   saved: what you change here lasts until it closes. Close the other FireCraft, \
                   then try again.";
    assert!(has(&harness, Role::Status, message));
    open_data(&rig, &mut harness);
    assert!(shows(
        &harness,
        "Changes to settings last until FireCraft closes, because another FireCraft is using \
         your saved data. The settings that FireCraft reads from your saved data cannot be \
         changed meanwhile."
    ));
    assert!(!enabled(&harness, "Erase all data"));
    assert!(!enabled(&harness, "Import settings"));
    let entries = saved.kv.entries(RECORDS);
    activate(&mut harness, Role::RadioButton, "Light");
    settle(&rig, &mut harness);
    assert_eq!(harness.state().0.preferences().theme, ThemeChoice::Light);
    assert_eq!(
        saved.kv.entries(RECORDS),
        entries,
        "nothing saved was changed"
    );
    // The other lets go; trying again opens the store and shows what is saved.
    drop(other);
    activate(&mut harness, Role::Button, "Try again");
    settle(&rig, &mut harness);
    assert!(matches!(state(&harness), StoreState::Ready { .. }));
    assert_eq!(harness.state().0.preferences().theme, ThemeChoice::Dark);
}

#[test]
fn a_store_that_failed_to_open_names_the_error_and_its_code_and_can_be_tried_again() {
    covers!(UI: "LOC-016", "UX-160");
    let saved = Saved::new();
    *saved.open_fails.lock().unwrap() = Some(Error::new(
        Category::Permission,
        error_code!("fake.folder.denied"),
    ));
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    assert!(matches!(state(&harness), StoreState::Failed { .. }));
    assert!(has(
        &harness,
        Role::Status,
        "Your saved data could not be opened: permission problem, code fake.folder.denied. \
         Nothing was changed."
    ));
    click(&mut harness, "Try again");
    settle(&rig, &mut harness);
    assert!(matches!(state(&harness), StoreState::Ready { .. }));
    assert!(!has(&harness, Role::Button, "Try again"));
}

#[test]
fn a_store_behind_a_link_says_what_is_wrong_and_what_to_do() {
    covers!(UI: "LOC-016", "UX-160");
    let saved = Saved::new();
    *saved.open_fails.lock().unwrap() = Some(Error::new(
        Category::InvalidInput,
        error_code!("store.location_is_link"),
    ));
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    assert!(has(
        &harness,
        Role::Status,
        "Your saved data was not opened: FireCraft's own folder, or a folder or file in it, is a \
         link to another place or has a second name elsewhere, which FireCraft does not accept. \
         Nothing was changed. Close FireCraft, put the folder or file itself where the link is, \
         then start it again."
    ));
    click(&mut harness, "Try again");
    settle(&rig, &mut harness);
    assert!(matches!(state(&harness), StoreState::Ready { .. }));
}

/// Where **Add project** is: while it cannot be used, a stand-in with its name keeps it in the
/// keyboard order, in the same place.
fn add_place(harness: &Shell) -> egui::Rect {
    harness
        .query_all_by_role_and_label(Role::Button, "Add project")
        .next()
        .unwrap()
        .rect()
}

#[test]
fn while_the_store_opens_only_the_status_bar_says_so_after_a_moment_and_nothing_moves() {
    covers!(UI: "UX-160", "ARC-040");
    let saved = Saved::new();
    saved.gate.hold();
    let rig = Rig::with_saved(&saved);
    let mut harness = rig.mount_sized(1280.0, 720.0);
    rig.spawner.run_until_stalled();
    harness.step();
    assert_eq!(state(&harness), StoreState::Opening);
    // At once, nothing is said.
    assert!(shows(&harness, "No connection"));
    let place = add_place(&harness);
    // After a moment, the status bar says so, quietly: no banner, no dialog.
    harness.run_ok();
    assert!(shows(&harness, "No connection · Opening your saved data"));
    assert!(harness.query_all_by_role(Role::Dialog).next().is_none());
    assert!(!has(&harness, Role::Button, "Try again"));
    assert_eq!(add_place(&harness), place);
    saved.gate.release();
    settle(&rig, &mut harness);
    assert!(matches!(state(&harness), StoreState::Ready { .. }));
    assert!(shows(&harness, "No connection"));
    assert_eq!(add_place(&harness), place);
}

#[test]
fn on_the_web_settings_say_once_that_nothing_is_kept_after_the_tab_closes() {
    covers!(UI: "UX-164", "ARC-090");
    let mut rig = Rig::new();
    rig.platform = PlatformKind::Web;
    // A report that names no reason for the store's absence.
    rig.capabilities = web_store_ports(&rig);
    let mut harness = mount(&rig, 1280.0);
    assert_eq!(state(&harness), StoreState::Absent);
    // No banner above the workspace.
    assert!(!has(&harness, Role::Button, "Try again"));
    open_data(&rig, &mut harness);
    assert!(shows(
        &harness,
        "FireCraft keeps nothing in this browser: your settings last until the tab closes."
    ));
    // Finding emulators at start is a desktop setting (CON-117).
    assert!(!shows(&harness, "Find emulators at start"));
    assert!(shows(&harness, "Emulator Hub port"));
}

#[test]
fn a_page_that_cannot_keep_data_says_why_on_home_and_in_data_and_offers_the_desktop_app() {
    // Session-only mode (SEC-125): the page lacks what keeping data needs, so the app opens no
    // store; Home and Settings → Data say why in words, never by the reason's code, and offer
    // the desktop app.
    covers!(UI: "SEC-125", "ARC-022");
    use firecraft_ports::capability::reasons;
    use firecraft_ports::{PortKind, Support};
    for (port, reason, words) in [
        (
            PortKind::KvStore,
            reasons::PAGE_NOT_SECURE,
            "not opened over a secure connection",
        ),
        (
            PortKind::KeyProtector,
            reasons::BROWSER_WITHOUT_WEBCRYPTO,
            "does not offer the page its protected keys",
        ),
        (
            PortKind::InstanceLock,
            reasons::BROWSER_WITHOUT_WEB_LOCKS,
            "whether another tab is using your saved data",
        ),
    ] {
        let mut rig = Rig::new();
        rig.platform = PlatformKind::Web;
        rig.capabilities = web_store_ports(&rig).with(port, None, Support::Unsupported(reason));
        let mut harness = mount(&rig, 1280.0);
        assert_eq!(state(&harness), StoreState::Absent);
        for place in ["Home", "Settings → Data"] {
            let text = everything(&harness);
            assert!(
                text.contains("FireCraft saves nothing in this browser"),
                "{place}"
            );
            assert!(text.contains(words), "{place} {port:?}");
            assert!(
                text.contains(
                    "What you change lasts until the tab closes. The desktop app for Windows \
                     and macOS keeps your projects and settings on your computer."
                ),
                "{place}"
            );
            assert!(!text.contains(reason.as_str()), "{place}");
            if place == "Home" {
                open_data(&rig, &mut harness);
            }
        }
    }
}

#[test]
fn at_an_address_that_is_not_the_sites_main_one_home_and_data_say_why_nothing_is_kept() {
    // The page keeps nothing at an origin that is not the deployment's canonical one, or when
    // it could not read which one is (REL-034); the browser host says which, and the interface
    // says it where it says why nothing is saved, in place of a reason the report does not give.
    covers!(UI: "REL-034");
    covers!(UI: "SEC-125");
    use firecraft_ui::app::capability::NotCanonical;
    for (why, words) in [
        (
            NotCanonical::Elsewhere,
            "this address is not the site's main address, and FireCraft is taking you there",
        ),
        (
            NotCanonical::Unreadable,
            "it could not read which address is the site's main one",
        ),
        (
            NotCanonical::NotAsked,
            "this page was opened over http, which is not encrypted",
        ),
    ] {
        let mut rig = Rig::new();
        rig.platform = PlatformKind::Web;
        rig.capabilities = web_store_ports(&rig);
        let mut harness = rig.mount_with(1280.0, 2400.0, |app| app.with_not_canonical(why));
        settle(&rig, &mut harness);
        assert_eq!(state(&harness), StoreState::Absent);
        for place in ["Home", "Settings → Data"] {
            let text = everything(&harness);
            assert!(text.contains("FireCraft saves nothing here"), "{place}");
            assert!(text.contains(words), "{place} {why:?}: {text}");
            if why == NotCanonical::Unreadable {
                assert!(text.contains("Reloading the page tries again."), "{place}");
            }
            if place == "Home" {
                open_data(&rig, &mut harness);
            }
        }
    }
}

/// A browser's persistent storage that answers `answer`, and counts how often it was asked.
struct Storage {
    answer: firecraft_ui::app::Persistence,
    seven_days: bool,
    asked: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl firecraft_ui::app::PersistentStorage for Storage {
    fn request(
        &self,
    ) -> firecraft_ports::BoxFuture<'static, Result<firecraft_ui::app::Persistence, Error>> {
        self.asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let answer = self.answer;
        Box::pin(async move { Ok(answer) })
    }
    fn state(
        &self,
    ) -> firecraft_ports::BoxFuture<'static, Result<firecraft_ui::app::Persistence, Error>> {
        Box::pin(async { Ok(firecraft_ui::app::Persistence::NotGranted) })
    }
    fn deletes_after_seven_days(&self) -> bool {
        self.seven_days
    }
}

#[test]
fn on_the_web_the_first_save_asks_the_browser_to_keep_the_data_and_shows_its_answer() {
    // SEC-077: the browser is asked once, when the user first saves something, and its answer
    // is shown; Settings → Data shows the state, the warning and, in Safari, the seven days.
    covers!(UI: "SEC-077", "LOC-034");
    use firecraft_ui::app::Persistence;
    for (answer, seven_days, said) in [
        (
            Persistence::Granted,
            false,
            "The browser agreed to keep FireCraft's data when it runs short of space.",
        ),
        (
            Persistence::NotGranted,
            true,
            "The browser did not agree to keep FireCraft's data",
        ),
    ] {
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut rig = Rig::with_saved(&Saved::new());
        rig.platform = PlatformKind::Web;
        rig.capabilities = web_store_ports(&rig);
        rig.storage = Some(std::sync::Arc::new(Storage {
            answer,
            seven_days,
            asked: std::sync::Arc::clone(&asked),
        }));
        let mut harness = mount(&rig, 1280.0);
        assert!(matches!(state(&harness), StoreState::Ready { .. }));
        assert_eq!(
            asked.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "not before a save"
        );
        click(&mut harness, "Settings");
        activate(&mut harness, Role::RadioButton, "Dark");
        settle(&rig, &mut harness);
        activate(&mut harness, Role::RadioButton, "Compact");
        settle(&rig, &mut harness);
        assert_eq!(
            asked.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "asked once"
        );
        open_data(&rig, &mut harness);
        settle(&rig, &mut harness);
        let text = everything(&harness);
        let warning = "The browser may clear what FireCraft saved here.";
        assert_eq!(
            text.contains(warning),
            answer != Persistence::Granted,
            "{text}"
        );
        assert_eq!(
            text.contains("Safari deletes a site's saved data"),
            seven_days
        );
        click(&mut harness, "Home");
        settle(&rig, &mut harness);
        assert!(everything(&harness).contains(said), "{answer:?}");
    }
    // On desktop there is no browser to ask, and Data says nothing of it.
    let rig = Rig::with_saved(&Saved::new());
    let mut harness = mount(&rig, 1280.0);
    open_data(&rig, &mut harness);
    assert!(!everything(&harness).contains("Keeping data in this browser"));
}

/// A browser that does not keep the data when it is read the first time, and does from then on;
/// it counts how often it was read.
#[derive(Default)]
struct Turning(std::sync::atomic::AtomicUsize);

impl firecraft_ui::app::PersistentStorage for Turning {
    fn request(
        &self,
    ) -> firecraft_ports::BoxFuture<'static, Result<firecraft_ui::app::Persistence, Error>> {
        Box::pin(async { Ok(firecraft_ui::app::Persistence::NotOffered) })
    }
    fn state(
        &self,
    ) -> firecraft_ports::BoxFuture<'static, Result<firecraft_ui::app::Persistence, Error>> {
        let before = self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Box::pin(async move {
            Ok(if before == 0 {
                firecraft_ui::app::Persistence::NotGranted
            } else {
                firecraft_ui::app::Persistence::Granted
            })
        })
    }
    fn deletes_after_seven_days(&self) -> bool {
        false
    }
}

#[test]
fn whether_the_browser_keeps_the_data_is_read_once_each_time_settings_opens() {
    covers!(UI: "SEC-077");
    let browser = Arc::new(Turning::default());
    let reads = || browser.0.load(std::sync::atomic::Ordering::SeqCst);
    let mut rig = Rig::with_saved(&Saved::new());
    rig.platform = PlatformKind::Web;
    rig.capabilities = web_store_ports(&rig);
    rig.storage = Some(browser.clone());
    let mut harness = mount(&rig, 1280.0);
    assert_eq!(reads(), 0, "not before Settings opens");
    open_data(&rig, &mut harness);
    settle(&rig, &mut harness);
    assert_eq!(reads(), 1, "drawing it again reads nothing");
    assert!(everything(&harness).contains("The browser has not agreed to keep FireCraft's data"));
    click(&mut harness, "Home");
    settle(&rig, &mut harness);
    click(&mut harness, "Settings");
    assert_eq!(reads(), 2);
    // The answer draws the app again by itself.
    assert!(!harness.ctx.has_requested_repaint());
    rig.spawner.run_until_stalled();
    assert!(harness.ctx.has_requested_repaint());
    harness.run_ok();
    assert!(everything(&harness).contains("The browser keeps FireCraft's data even when"));
}

// ----- Settings → Data ---------------------------------------------------------------------

#[test]
fn the_data_section_lists_each_kind_of_saved_data() {
    covers!(UI: "UX-160", "UX-164");
    let saved = device_with_settings();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    open_data(&rig, &mut harness);
    for text in ["Settings", "Connections", "Credentials"] {
        assert!(shows(&harness, text), "{text}");
    }
    assert!(
        harness
            .query_all_by_label_contains("Kept until you change them.")
            .next()
            .is_some()
    );
    assert!(enabled(&harness, "Clear settings"));
    assert!(!enabled(&harness, "Clear connections"), "nothing to clear");
}

/// An M1 store as its build wrote it: connections and credentials at version 1, of format 1.
const M1_STORE: &str = include_str!("../../store/tests/fixtures/connections-credentials-v1.json");

/// A store that holds a record of every kind, as the build of M2 wrote it.
const M2_STORE: &str = include_str!("../../store/tests/fixtures/m2-families-v1.json");

/// A device holding the store of `fixture`, under the key of the fixtures.
fn device_of(fixture: &str) -> Saved {
    let mut saved = Saved::new();
    saved.keys = FakeKeyProtector::with_device_key(1).deriving();
    let hex = |text: &str| -> Vec<u8> {
        text.as_bytes()
            .chunks(2)
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    };
    // The fixture is a list of pairs of hexadecimal strings, key then value.
    let strings: Vec<&str> = fixture.split('"').skip(1).step_by(2).collect();
    for pair in strings.chunks(2) {
        let (key, value) = (pair.first().unwrap(), pair.get(1).unwrap());
        saved.kv.tamper(RECORDS, hex(key), hex(value));
    }
    saved
}

/// A device holding [`M1_STORE`] with one of its connections damaged, so that its migration to
/// this version stops (LOC-021).
fn device_whose_migration_stops() -> Saved {
    let saved = device_of(M1_STORE);
    let (key, mut value) = saved
        .kv
        .entries(RECORDS)
        .into_iter()
        .find(|(key, _)| key.starts_with(b"connections/g1/"))
        .unwrap();
    // One bit of the sealed bytes changed: the record no longer authenticates.
    let byte = value.get_mut(20).unwrap();
    *byte ^= 1;
    saved.kv.tamper(RECORDS, key, value);
    saved
}

/// The activity log and its undo snapshots change together: neither is offered for clearing while
/// the other is refused, and the row says why. A kind that is not known is said to be here.
#[test]
fn what_changes_with_a_refused_kind_of_data_is_not_offered_for_clearing() {
    covers!(UI: "LOC-023", "LOC-042");
    for (refused, other) in [
        ("undo_snapshots", "Clear activity log"),
        ("activity", "Clear undo snapshots"),
    ] {
        let saved = device_of(M2_STORE);
        let rig = Rig::with_saved(&saved);
        let mut harness = mount(&rig, 1280.0);
        open_data(&rig, &mut harness);
        assert!(enabled(&harness, other), "{refused} is read");
        let unknown = "of a kind that this version does not know is also here";
        assert!(!everything(&harness).contains(unknown));
        drop(harness);
        let pointer = format!("_meta/g1/current/{refused}").into_bytes();
        saved.kv.tamper(RECORDS, pointer, vec![1, 2, 3]);
        saved
            .kv
            .tamper(RECORDS, b"later/g1/00".to_vec(), vec![1; 40]);
        let saved = saved.after_restart();
        let before = saved.kv.entries(RECORDS);
        let rig = Rig::with_saved(&saved);
        let mut harness = mount(&rig, 1280.0);
        open_data(&rig, &mut harness);
        assert!(!enabled(&harness, other), "{refused} is refused");
        let text = everything(&harness);
        assert!(
            text.contains("Erase all data removes both, together with"),
            "{text}"
        );
        assert!(text.contains(unknown), "{text}");
        assert_eq!(saved.kv.entries(RECORDS), before);
    }
}

#[test]
fn a_kind_of_data_whose_migration_stopped_says_why_beside_it() {
    // The partial state of a family whose migration stopped, with the reason LOC-021 has shown.
    covers!(UI: "LOC-021", "UX-160");
    let saved = device_whose_migration_stops();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    open_data(&rig, &mut harness);
    let text = everything(&harness);
    assert!(
        text.contains(
            "This kind of data is not used until it is brought up to this version, which \
             stopped at a record that cannot be read. Once that record is removed, it goes on at \
             the next start."
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "This kind of data is not used until it is brought up to this version, which waits \
             for Connections: they come first, and any of their records that cannot be read \
             must be removed."
        ),
        "{text}"
    );
    // Nothing of a record is shown.
    assert!(!text.contains("demo-project"));
}

/// The engine clears nothing that it refuses to read.
#[test]
fn a_kind_of_data_that_is_refused_cannot_be_cleared_and_says_why() {
    covers!(UI: "UX-160", "UX-164");
    let saved = device_with_settings();
    let pointer = b"_meta/g1/current/settings".to_vec();
    saved.kv.tamper(RECORDS, pointer, vec![1, 2, 3]);
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    open_data(&rig, &mut harness);
    assert!(has(&harness, Role::Button, "Clear settings"));
    assert!(!enabled(&harness, "Clear settings"));
    let text = everything(&harness);
    for said in [
        "This version cannot clear what it does not read.",
        "Erase all data removes it only together with everything else that FireCraft saved.",
    ] {
        assert!(text.contains(said), "{text}");
    }
    assert!(enabled(&harness, "Erase all data"));
}

#[test]
fn a_device_with_nothing_saved_shows_the_empty_state() {
    covers!(UI: "UX-160");
    let saved = Saved::new();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    open_data(&rig, &mut harness);
    assert!(shows(&harness, "Nothing is saved yet"));
}

#[test]
fn clearing_a_kind_of_data_asks_first_with_the_safe_choice_focused_and_clears_only_it() {
    covers!(UI: "SEC-124", "UX-164");
    let saved = device_with_settings();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    open_data(&rig, &mut harness);
    click(&mut harness, "Clear settings");
    settle(&rig, &mut harness);
    assert!(has(&harness, Role::Dialog, "Clear the saved settings?"));
    assert!(shows(
        &harness,
        "Every setting goes back to its default. Your connections and credentials stay as they are."
    ));
    assert_eq!(
        focused_label(&harness).as_deref(),
        Some("Cancel"),
        "{:#?}",
        labels(&harness)
    );
    // Cancel changes nothing.
    click(&mut harness, "Cancel");
    settle(&rig, &mut harness);
    assert_eq!(harness.state().0.preferences().theme, ThemeChoice::Dark);

    click(&mut harness, "Clear settings");
    settle(&rig, &mut harness);
    click_last(&mut harness, "Clear settings");
    settle(&rig, &mut harness);
    assert!(harness.query_all_by_role(Role::Dialog).next().is_none());
    assert_eq!(harness.state().0.preferences(), Preferences::default());
    assert!(
        harness
            .query_all_by_label_contains("Settings: ")
            .any(|node| node
                .accesskit_node()
                .label()
                .is_some_and(|label| label.contains("removed")))
    );
}

#[test]
fn erasing_needs_the_word_erase_and_ends_where_a_first_run_starts() {
    covers!(UI: "SEC-124");
    covers!("SEC-092");
    let saved = device_with_settings();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    open_data(&rig, &mut harness);
    click(&mut harness, "Erase all data");
    settle(&rig, &mut harness);
    assert!(has(&harness, Role::Dialog, "Erase all data?"));
    assert_eq!(
        focused_label(&harness).as_deref(),
        Some("Cancel"),
        "{:#?}",
        labels(&harness)
    );
    assert!(shows(
        &harness,
        "This removes from this device your settings, connections and credentials, the key that \
         protects them, the copy kept while saved data is updated, and the log files with the \
         notes of earlier crashes. FireCraft then starts as it did the first time. This cannot \
         be undone."
    ));
    for wrong in ["Erase", "ERASE", "erase all", "settings", ""] {
        let field = harness.get_by_role_and_label(Role::TextInput, "Type erase to confirm");
        field.focus();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.key_press(egui::Key::Backspace);
        harness.run_ok();
        if !wrong.is_empty() {
            type_into(&mut harness, "Type erase to confirm", wrong);
        }
        harness.run_ok();
        let erase = harness
            .query_all_by_role(Role::Button)
            .rfind(|node| node.accesskit_node().label().as_deref() == Some("Erase all data"))
            .unwrap();
        assert!(
            erase.accesskit_node().is_disabled(),
            "{wrong:?} was accepted"
        );
    }
    type_into(&mut harness, "Type erase to confirm", "erase");
    harness.run_ok();
    click_last(&mut harness, "Erase all data");
    settle(&rig, &mut harness);
    // The first-run state, without a restart.
    assert_eq!(harness.state().0.destination(), Destination::Start);
    assert_eq!(harness.state().0.preferences(), Preferences::default());
    assert!(shows(&harness, "Welcome to FireCraft"));
    assert!(matches!(
        state(&harness),
        StoreState::Ready { created: true }
    ));
    // Only what a new store holds is there.
    assert!(
        saved
            .kv
            .entries(RECORDS)
            .iter()
            .all(|(key, _)| !key.starts_with(b"settings/")),
        "the settings were erased"
    );
}

/// An erasure whose keychain did not answer in time says what is known and what to do, until the
/// saved data opens again (LOC-062).
#[test]
fn an_erasure_the_keychain_did_not_answer_says_what_to_do_until_the_data_opens() {
    covers!(UI: "LOC-016");
    covers!("SEC-092");
    let saved = device_with_settings();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    open_data(&rig, &mut harness);
    saved.keys.faults().fail_next(
        FakeKeyProtector::ERASE,
        firecraft_ports::keys::keychain_unavailable(KeyUnavailable::TimedOut),
    );
    click(&mut harness, "Erase all data");
    settle(&rig, &mut harness);
    saved.keys.set_unavailable(Some(KeyUnavailable::TimedOut));
    type_into(&mut harness, "Type erase to confirm", "erase");
    harness.run_ok();
    click_last(&mut harness, "Erase all data");
    settle(&rig, &mut harness);
    let said = |harness: &Shell| {
        harness
            .query_all_by_label_contains("it is not known whether the key")
            .next()
            .is_some()
    };
    assert!(said(&harness), "{:#?}", labels(&harness));
    saved.keys.set_unavailable(None);
    activate(&mut harness, Role::Button, "Try again");
    settle(&rig, &mut harness);
    assert!(matches!(state(&harness), StoreState::Ready { .. }));
    assert!(!said(&harness));
}

#[test]
fn erasing_a_store_that_cannot_be_read_says_where_to_revoke_google_sign_ins() {
    covers!(UI: "LOC-016");
    covers!("SEC-092");
    let mut saved = device_with_settings();
    saved.keys = FakeKeyProtector::new().deriving();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    click(&mut harness, "Open Settings, Data");
    harness
        .get_by_role_and_label(Role::Group, "Data")
        .scroll_to_me();
    harness.run_ok();
    click(&mut harness, "Erase all data");
    settle(&rig, &mut harness);
    // The credentials cannot be counted, so the dialog says sign-ins may be among them.
    assert!(
        harness
            .query_all_by_label_contains("not revoked at Google")
            .next()
            .is_some()
    );
    assert!(shows(&harness, google_permissions_page()));
    assert!(has(&harness, Role::Button, "Copy the address"));
    type_into(&mut harness, "Type erase to confirm", "erase");
    click_last(&mut harness, "Erase all data");
    settle(&rig, &mut harness);
    assert_eq!(harness.state().0.destination(), Destination::Start);
    assert!(matches!(
        state(&harness),
        StoreState::Ready { created: true }
    ));
    // After the erasure, the place to revoke them stays, as text to copy, until dismissed.
    assert!(shows(&harness, google_permissions_page()));
    click(&mut harness, "Copy the address");
    click(&mut harness, "Dismiss");
    assert!(!shows(&harness, google_permissions_page()));
}

// ----- export and import -------------------------------------------------------------------

/// Exports the settings of the mounted app through the fake picker and returns the file.
fn export(rig: &Rig, harness: &mut Shell) -> String {
    let (sink, contents) = FakeFileSink::new();
    rig.files.as_ref().unwrap().choose_save(Some(sink));
    // Below the families of saved data, which may reach past the window (LOC-002).
    harness
        .get_by_role_and_label(Role::Button, "Export settings")
        .scroll_to_me();
    harness.run_ok();
    click(harness, "Export settings");
    settle(rig, harness);
    String::from_utf8(contents.get().expect("the file was finished")).unwrap()
}

/// Imports `contents` under the file name `name` through the fake picker, up to the review.
fn import(rig: &Rig, harness: &mut Shell, name: &str, contents: &str) {
    rig.files
        .as_ref()
        .unwrap()
        .choose_files(vec![FakeFileSource::new(
            name,
            contents.as_bytes().to_vec(),
        )]);
    harness
        .get_by_role_and_label(Role::Button, "Import settings")
        .scroll_to_me();
    harness.run_ok();
    click(harness, "Import settings");
    settle(rig, harness);
}

#[test]
fn an_exported_file_imported_shows_each_change_the_skipped_sections_and_the_unknown_settings() {
    covers!("LOC-045");
    covers!(UI: "LOC-040", "UX-164");
    let saved = device_with_settings();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    open_data(&rig, &mut harness);
    let file = export(&rig, &mut harness);
    assert!(shows(&harness, "Your settings were exported."));
    assert!(file.contains("\"firecraft\": \"settings\""), "{file}");
    assert!(file.contains("\"appearance.theme\": \"dark\""), "{file}");
    assert_eq!(
        rig.files.as_ref().unwrap().save_requests(),
        vec![String::from("firecraft-settings.json")]
    );

    // The file as another device would have it: the light theme, a section this version does
    // not import, and a setting it does not know.
    let edited = file
        .replace(
            "\"appearance.theme\": \"dark\"",
            "\"appearance.theme\": \"light\"",
        )
        .replacen(
            "\"settings\": {",
            "\"workspaces\": [],\n  \"settings\": {\n    \"appearance.sparkle\": 3,",
            1,
        );
    import(&rig, &mut harness, "laptop.json", &edited);
    assert!(has(
        &harness,
        Role::Dialog,
        "Import settings from laptop.json?"
    ));
    assert_eq!(
        focused_label(&harness).as_deref(),
        Some("Cancel"),
        "{:#?}",
        labels(&harness)
    );
    assert!(shows(&harness, "Theme: Dark to Light"));
    assert!(shows(&harness, "workspaces"));
    assert!(shows(
        &harness,
        "1 setting in the file is one this version does not know; it is left out."
    ));
    // Nothing is applied before the user imports.
    assert_eq!(harness.state().0.preferences().theme, ThemeChoice::Dark);
    click(&mut harness, "Import 1 change");
    settle(&rig, &mut harness);
    assert_eq!(harness.state().0.preferences().theme, ThemeChoice::Light);
    assert!(shows(&harness, "1 setting imported from laptop.json."));
    // The setting this version does not know was left out, so it is not exported again.
    let again = export(&rig, &mut harness);
    assert!(!again.contains("appearance.sparkle"), "{again}");
}

/// The dialog showed 30 to 1; by the time the user imports, 90 days are kept.
#[test]
fn an_import_confirmed_for_values_that_changed_meanwhile_imports_nothing() {
    covers!(UI: "SEC-131");
    const KEY: &str = "retention.activity_days";
    let rig = Rig::with_saved(&device_with_settings());
    let mut harness = mount(&rig, 1280.0);
    open_data(&rig, &mut harness);
    let file = export(&rig, &mut harness).replace(
        "\"retention.activity_days\": 30",
        "\"retention.activity_days\": 1",
    );
    import(&rig, &mut harness, "laptop.json", &file);
    assert!(shows(&harness, "Days the activity log is kept: 30 to 1"));
    activate(
        &mut harness,
        Role::CheckBox,
        "Apply this change to Days the activity log is kept",
    );
    let change = SetParams {
        key: KEY.to_owned(),
        value: 90.into(),
    };
    let elsewhere = harness
        .state()
        .0
        .engine()
        .by(Caller::Cli)
        .call_confirming::<Set>(change, vec![KEY.to_owned()]);
    settle(&rig, &mut harness);
    drop(elsewhere);
    click(&mut harness, "Import 1 change");
    settle(&rig, &mut harness);
    assert!(
        shows(
            &harness,
            "laptop.json was not imported: what is saved here changed after it was read. Nothing \
             was changed; import it again."
        ),
        "{}",
        everything(&harness)
    );
    assert!(export(&rig, &mut harness).contains("\"retention.activity_days\": 90"));
}

/// A name with a right-to-left override and 300 more characters, as a file can be called.
fn hostile_file_name(extension: &str) -> String {
    format!("invoice\u{202E}nosj.{extension}{}", "x".repeat(300))
}

/// What the interface shows of `hostile_file_name`: the override as a visible mark, cut with an
/// ellipsis after 80 characters.
fn shown_file_name(extension: &str) -> String {
    let mut shown: String = format!("invoice\u{25A1}nosj.{extension}{}", "x".repeat(300))
        .chars()
        .take(80)
        .collect();
    shown.push('\u{2026}');
    shown
}

/// The name of an imported file is the system's, so it is shown cleaned and cut, in the
/// dialog's title, in what it says to a screen reader, and in the message after the import
/// (SEC-128).
#[test]
fn an_imported_files_name_is_shown_cleaned_and_cut() {
    covers!(UI: "SEC-128");
    let saved = Saved::new();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    open_data(&rig, &mut harness);
    let contents = "{\n  \"firecraft\": \"settings\",\n  \"formatVersion\": 1,\n  \"settings\": {\n    \"appearance.theme\": \"dark\"\n  }\n}\n";
    import(&rig, &mut harness, &hostile_file_name("exe"), contents);
    let shown = shown_file_name("exe");
    assert!(
        has(
            &harness,
            Role::Dialog,
            &format!("Import settings from {shown}?")
        ),
        "{:#?}",
        labels(&harness)
    );
    assert!(
        labels(&harness)
            .iter()
            .all(|label| !label.contains('\u{202E}') && !label.contains(&"x".repeat(100))),
        "{:#?}",
        labels(&harness)
    );
    click(&mut harness, "Import 1 change");
    settle(&rig, &mut harness);
    assert!(shows(
        &harness,
        &format!("1 setting imported from {shown}.")
    ));
    assert!(
        labels(&harness)
            .iter()
            .all(|label| !label.contains('\u{202E}'))
    );
}

#[test]
fn a_refusal_said_in_data_reaches_the_diagnostics_by_its_code() {
    // Data says a refused import in a sentence of its own; it goes through the one place that
    // reports errors, so the diagnostics count it by its code (ARC-050, ARC-082).
    covers!(UI: "ARC-050");
    let saved = Saved::new();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    open_data(&rig, &mut harness);
    import(&rig, &mut harness, "broken.json", "{\n  \"firecraft\": ");
    assert!(
        everything(&harness).contains("broken.json was not imported: it is not JSON."),
        "{}",
        everything(&harness)
    );
    harness
        .get_by_role_and_label(Role::Group, "About")
        .scroll_to_me();
    harness.run_ok();
    click(&mut harness, "Copy diagnostics");
    settle(&rig, &mut harness);
    let shown = harness
        .query_all_by_role(Role::MultilineTextInput)
        .find(|node| node.accesskit_node().label().as_deref() == Some("Diagnostics"))
        .expect("the bundle is shown")
        .accesskit_node()
        .value()
        .unwrap_or_default();
    assert!(shown.contains("settings.file.not_json"), "{shown}");
    assert!(!shown.contains("broken.json"), "{shown}");
}

#[test]
fn a_file_that_is_not_a_settings_file_is_refused_with_where_the_problem_is() {
    covers!("LOC-045", "SEC-061");
    let saved = Saved::new();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    open_data(&rig, &mut harness);
    for (contents, said) in [
        (
            "{\n  \"firecraft\": ",
            "broken.json was not imported: it is not JSON. The first problem is at line 2",
        ),
        (
            "{\"firecraft\": \"settings\", \"formatVersion\": 7}",
            "broken.json was not imported: a newer version of FireCraft wrote it, in format \
             version 7. This version reads format version 2 and older.",
        ),
        (
            "{\"name\": \"demo-project\"}",
            "broken.json was not imported: it is not a FireCraft settings file.",
        ),
    ] {
        import(&rig, &mut harness, "broken.json", contents);
        assert!(harness.query_all_by_role(Role::Dialog).next().is_none());
        assert!(
            harness.query_all_by_label_contains(said).next().is_some(),
            "{said}"
        );
    }
    assert_eq!(harness.state().0.preferences(), Preferences::default());
}

#[test]
fn a_cancelled_picker_changes_nothing_and_shows_nothing() {
    covers!(UI: "UX-164");
    let saved = device_with_settings();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    open_data(&rig, &mut harness);
    let entries = saved.kv.entries(RECORDS);
    // Nothing chosen: the fake picker answers as a cancelled dialog does.
    click(&mut harness, "Export settings");
    settle(&rig, &mut harness);
    click(&mut harness, "Import settings");
    settle(&rig, &mut harness);
    assert!(harness.query_all_by_role(Role::Dialog).next().is_none());
    assert!(!shows(&harness, "Your settings were exported."));
    assert!(
        harness
            .query_all_by_label_contains("was not imported")
            .next()
            .is_none()
    );
    assert_eq!(saved.kv.entries(RECORDS), entries);
    assert_eq!(rig.files.as_ref().unwrap().open_requests().len(), 1);
    assert_eq!(rig.files.as_ref().unwrap().save_requests().len(), 1);
}

// ----- connections in the settings file ---------------------------------------------------

/// A settings file that holds one connection, `Billing`, a service account key of
/// `demo-project` saved on no device: as another device's export holds it, without its key.
const ONE_CONNECTION: &str = "{\n  \"firecraft\": \"settings\",\n  \"formatVersion\": 1,\n  \"connections\": [\n    {\"id\": \"3f2b8c1e-4a5d-4e6f-9a7b-1c2d3e4f5a6b\", \"name\": \"Billing\", \"projectId\": \"demo-project\", \"method\": \"serviceAccountKey\", \"environment\": \"production\", \"principal\": \"fc-test@demo-project.iam.gserviceaccount.com\", \"quotaProject\": {\"kind\": \"connectionProject\"}, \"defaultDatabase\": \"(default)\", \"requestConcurrency\": 8}\n  ],\n  \"settings\": {}\n}\n";

/// A device with one connection, `Billing`, a service account key of `demo-project` saved
/// with its key.
fn device_with_a_key() -> Saved {
    let home = HomeRig::new();
    let _ = home.add_key("Billing", ACCOUNT, 3, Tag::Production);
    home.saved.after_restart()
}

/// The app over `home`'s engine, which has a network, with the file picker of its rig.
fn mount_over(home: &HomeRig) -> Shell {
    let app = App::new(Host {
        platform: home.rig.platform,
        capabilities: home.rig.capabilities.clone(),
        engine: home.engine.clone(),
        spawner: Arc::new(home.rig.spawner.clone()),
        files: home
            .rig
            .files
            .clone()
            .map(|picker| Arc::new(picker) as Arc<dyn firecraft_ports::FilePicker>),
        opener: None,
        storage: None,
        clock: Arc::new(home.rig.clock.clone()),
        time_format: Arc::new(home.rig.time_format.clone()),
    });
    let mut harness = home.rig.mount_app(1280.0, 2400.0, app);
    settle(&home.rig, &mut harness);
    harness
}

/// The label of whatever control has the keyboard focus, whatever its role.
fn focus_label(harness: &Shell) -> Option<String> {
    harness
        .root()
        .children_recursive()
        .find(|node| node.is_focused())
        .and_then(|node| node.accesskit_node().label())
}

/// Whether the control with `role` and `label` is on.
fn is_on(harness: &Shell, role: Role, label: &str) -> bool {
    harness
        .get_by_role_and_label(role, label)
        .accesskit_node()
        .toggled()
        .is_some_and(|toggled| toggled == egui::accesskit::Toggled::True)
}

/// The radio buttons of the group `group`, and whether any is on.
fn chosen_in(harness: &Shell, group: &str) -> (usize, bool) {
    let group = harness.get_by_role_and_label(Role::RadioGroup, group);
    let radios: Vec<_> = group
        .children_recursive()
        .filter(|node| node.accesskit_node().role() == Role::RadioButton)
        .collect();
    let on = radios
        .iter()
        .any(|node| node.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True));
    (radios.len(), on)
}

#[test]
fn an_exported_connection_comes_to_another_device_without_its_credential_once_added() {
    covers!(UI: "LOC-040", "LOC-041");
    // The first device: one connection, with its key.
    let first = HomeRig::new();
    let _ = first.add_key("Billing", ACCOUNT, 3, Tag::Production);
    let mut harness = mount_over(&first);
    open_data(&first.rig, &mut harness);
    // What the file holds is said before the picker opens.
    assert!(shows(
        &harness,
        "A settings file holds your settings and your 1 saved connection, and never a \
         credential, so you can bring them to another device, where each connection asks for \
         its credential again. Importing shows what would change before anything does."
    ));
    let file = export(&first.rig, &mut harness);
    assert!(shows(
        &harness,
        "Your settings and 1 connection were exported, without its credential."
    ));
    assert!(file.contains("\"name\": \"Billing\""), "{file}");
    for secret in ["PRIVATE", "private_key", "credential", "0123456789abcdef"] {
        assert!(!file.contains(secret), "{secret} in {file}");
    }

    // The second device: nothing saved. The connection is listed with nothing chosen, and the
    // import waits for a choice.
    let second = HomeRig::new();
    let mut harness = mount_over(&second);
    open_data(&second.rig, &mut harness);
    import(&second.rig, &mut harness, "laptop.json", &file);
    assert!(shows(&harness, "Billing"), "{:#?}", labels(&harness));
    assert!(shows(&harness, "Project demo-project, Service account key"));
    assert!(has(&harness, Role::RadioGroup, "What to do with Billing"));
    assert_eq!(
        chosen_in(&harness, "What to do with Billing"),
        (2, false),
        "Add and Skip, nothing chosen at first"
    );
    assert!(!enabled(&harness, "Import 0 changes"));
    // The reason is said beside the disabled button.
    assert!(
        everything(&harness)
            .contains("Choose what to do with the connection that has no choice yet.")
    );
    activate(&mut harness, Role::RadioButton, "Add");
    assert!(shows(
        &harness,
        "It comes without its key: give it the key file again before it can be used."
    ));
    assert!(
        enabled(&harness, "Import 1 change"),
        "{:#?}",
        labels(&harness)
    );
    click(&mut harness, "Import 1 change");
    settle(&second.rig, &mut harness);
    assert!(
        everything(&harness).contains(
            "Imported from laptop.json. Connections: 1 connection added, 0 added as copies, 0 \
             replaced, 0 left out. Connections added from a file need their credentials before \
             they can be used: Home says what each one needs."
        ),
        "{}",
        everything(&harness)
    );
    // Saved without its key: it asks for it and sends nothing.
    let listed = second.list();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "Billing");
    assert_eq!(
        listed[0].state,
        ConnectionState::CredentialNeeded {
            reason: CredentialNeed::Missing
        }
    );
    assert!(listed[0].credential.is_none());
    // The summary leads to Home, where the connection is.
    click(&mut harness, "Go to Home");
    settle(&second.rig, &mut harness);
    assert_eq!(harness.state().0.destination(), Destination::Start);
    assert!(shows(&harness, "Billing"));
}

/// A settings file that holds one connection, `Imported`, of `demo-project`, signing in by
/// `method` with the extra members `members` (each beginning with a comma), and no settings.
/// An emulator connection is tagged Local, the only tag it takes; any other, Development.
fn one_connection_by(method: &str, members: &str) -> String {
    let environment = if method == "emulator" {
        "local"
    } else {
        "development"
    };
    format!(
        "{{\n  \"firecraft\": \"settings\",\n  \"formatVersion\": 1,\n  \"connections\": [\n    \
         {{\"id\": \"5a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d\", \"name\": \"Imported\", \
         \"projectId\": \"demo-project\", \"method\": \"{method}\", \"environment\": \
         \"{environment}\", \"quotaProject\": {{\"kind\": \"connectionProject\"}}, \
         \"defaultDatabase\": \"(default)\", \"requestConcurrency\": 8{members}}}\n  ]\n}}\n"
    )
}

/// A device with nothing saved, where the file `file` was imported with **Add** for its one
/// connection, and the summary's **Go to Home** was followed.
fn imported_to_home(file: &str) -> (HomeRig, Shell) {
    let home = HomeRig::new();
    let mut harness = mount_over(&home);
    open_data(&home.rig, &mut harness);
    import(&home.rig, &mut harness, "laptop.json", file);
    activate(&mut harness, Role::RadioButton, "Add");
    click(&mut harness, "Import 1 change");
    settle(&home.rig, &mut harness);
    click(&mut harness, "Go to Home");
    settle(&home.rig, &mut harness);
    assert_eq!(harness.state().0.destination(), Destination::Start);
    (home, harness)
}

/// Whether Home says `text` in a label of its own or within one.
fn home_says(harness: &Shell, text: &str) -> bool {
    harness.query_all_by_label_contains(text).next().is_some()
}

/// Opens the menu of the imported connection's entry on Home and returns the names of its
/// items.
fn imported_menu(home: &HomeRig, harness: &mut Shell) -> Vec<String> {
    activate(harness, Role::Button, "Actions for Imported");
    settle(&home.rig, harness);
    harness
        .query_all_by_role(Role::MenuItem)
        .filter_map(|node| node.accesskit_node().label())
        .collect()
}

#[test]
fn an_imported_google_cloud_cli_connection_asks_to_confirm_the_program_on_this_device() {
    covers!(UI: "LOC-041");
    covers!("CON-125");
    let (home, mut harness) = imported_to_home(&one_connection_by(
        "gcloud",
        ", \"principal\": \"someone@example.com\"",
    ));
    let listed = home.list();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        listed[0].state,
        ConnectionState::CredentialNeeded {
            reason: CredentialNeed::Missing
        }
    );
    assert!(
        home_says(
            &harness,
            "Credential needed: The Google Cloud CLI it runs is not confirmed on this device. \
             Confirm the program's location, from its overview."
        ),
        "{}",
        everything(&harness)
    );
    let items = imported_menu(&home, &mut harness);
    assert!(
        items.iter().any(|item| item == "Confirm the location"),
        "{items:?}"
    );
    assert!(
        !items.iter().any(|item| item == "Replace credential"),
        "{items:?}"
    );
    // The action leads to confirming the program's location, in Add connection.
    activate(&mut harness, Role::MenuItem, "Confirm the location");
    settle(&home.rig, &mut harness);
    assert!(has(&harness, Role::Dialog, "Add connection"));
}

#[test]
fn an_imported_pasted_token_connection_asks_for_a_token() {
    covers!(UI: "LOC-041");
    covers!("CON-028");
    let (home, mut harness) = imported_to_home(&one_connection_by("pastedToken", ""));
    let listed = home.list();
    assert_eq!(listed.len(), 1);
    assert!(
        matches!(listed[0].state, ConnectionState::CredentialNeeded { .. }),
        "{:?}",
        listed[0].state
    );
    // What Home says names the action its menu offers.
    assert!(
        home_says(
            &harness,
            "Credential needed: A pasted token is kept only while FireCraft runs. Paste the \
             token again, from its menu."
        ),
        "{}",
        everything(&harness)
    );
    let items = imported_menu(&home, &mut harness);
    assert!(items.iter().any(|item| item == "Paste token"), "{items:?}");
    assert!(
        !items.iter().any(|item| item == "Replace credential"),
        "{items:?}"
    );
    // The action leads to the field the token is pasted into.
    activate(&mut harness, Role::MenuItem, "Paste token");
    settle(&home.rig, &mut harness);
    assert!(has(&harness, Role::Dialog, "Add connection"));
    assert!(
        harness
            .query_all_by_role(Role::PasswordInput)
            .any(|node| node.accesskit_node().label().as_deref() == Some("Access token")),
        "{}",
        everything(&harness)
    );
}

#[test]
fn an_imported_google_sign_in_connection_asks_for_its_client_and_a_sign_in() {
    covers!(UI: "LOC-041");
    covers!("CON-129");
    let (home, mut harness) = imported_to_home(&one_connection_by(
        "googleSignIn",
        ", \"principal\": \"someone@example.com\"",
    ));
    let listed = home.list();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        listed[0].state,
        ConnectionState::CredentialNeeded {
            reason: CredentialNeed::Missing
        }
    );
    assert!(
        home_says(
            &harness,
            "Credential needed: Its Google sign-in is not on this device. This window cannot give \
             it one: sign in and add its project again, then remove this connection."
        ),
        "{}",
        everything(&harness)
    );
    let items = imported_menu(&home, &mut harness);
    assert!(items.iter().any(|item| item == "Sign in"), "{items:?}");
    assert!(
        !items.iter().any(|item| item == "Replace credential"),
        "{items:?}"
    );
    // The action begins with the client: one is supplied, or one saved is chosen.
    activate(&mut harness, Role::MenuItem, "Sign in");
    settle(&home.rig, &mut harness);
    assert!(has(&harness, Role::Dialog, "Add connection"));
    let shown = everything(&harness);
    assert!(
        shown.contains("Choose the client file") || shown.contains("Use this client"),
        "{shown}"
    );
}

#[test]
fn an_imported_emulator_connection_is_not_shown_as_needing_a_credential() {
    covers!(UI: "LOC-041");
    let (home, mut harness) = imported_to_home(&one_connection_by(
        "emulator",
        ", \"emulators\": [{\"service\": \"firestore\", \"address\": \"http://127.0.0.1:8080\"}]",
    ));
    let listed = home.list();
    assert_eq!(listed.len(), 1);
    assert!(
        !matches!(listed[0].state, ConnectionState::CredentialNeeded { .. }),
        "{:?}",
        listed[0].state
    );
    assert!(shows(&harness, "Imported"), "{}", everything(&harness));
    assert!(
        !home_says(&harness, "Credential needed"),
        "{}",
        everything(&harness)
    );
    let items = imported_menu(&home, &mut harness);
    for credential in [
        "Replace credential",
        "Paste token",
        "Sign in",
        "Confirm the location",
        "Confirm the location again",
    ] {
        assert!(!items.iter().any(|item| item == credential), "{items:?}");
    }
    assert!(
        items.iter().any(|item| item == "Test connection"),
        "{items:?}"
    );
}

/// Every resource that a file adds to a saved connection can be read by name before the change is
/// confirmed (SEC-065).
#[test]
fn a_replace_shows_every_resource_that_a_file_brings() {
    covers!("SEC-065");
    let home = HomeRig::new();
    home.add_key("Billing", ACCOUNT, 3, Tag::Production);
    let mut harness = mount_over(&home);
    open_data(&home.rig, &mut harness);
    let file = export(&home.rig, &mut harness);
    let bucket = |number: usize| {
        format!("{{\"kind\": \"bucket\", \"name\": \"bucket-{number}\", \"mark\": \"confirmed\"}}")
    };
    let buckets: Vec<_> = (0..41).map(bucket).collect();
    let next = "\"defaultDatabase\"";
    let with = format!("\"resourceSet\": [{}], {next}", buckets.join(", "));
    let edited = file.replace(next, &with);
    assert_ne!(edited, file);
    import(&home.rig, &mut harness, "laptop.json", &edited);
    activate(&mut harness, Role::RadioButton, "Replace");
    assert!(!shows(&harness, "bucket bucket-40"));
    activate(
        &mut harness,
        Role::Button,
        "Show all 41 that are added: Resource set, Billing",
    );
    for number in 0..41 {
        assert!(
            shows(&harness, &format!("bucket bucket-{number}")),
            "{number}"
        );
    }
    activate(
        &mut harness,
        Role::Button,
        "Hide the names of what is added: Resource set, Billing",
    );
    assert!(!shows(&harness, "bucket bucket-40"));
}

/// Why a connection cannot be replaced is said with its choices, and the others are there.
#[test]
fn a_replace_that_cannot_be_made_says_why_and_is_not_offered() {
    covers!(UI: "LOC-041", "LOC-023");
    let home = HomeRig::new();
    home.add_key("Billing", ACCOUNT, 3, Tag::Production);
    let mut harness = mount_over(&home);
    open_data(&home.rig, &mut harness);
    let file = export(&home.rig, &mut harness);
    drop(harness);
    let pointer = b"_meta/g1/current/known_names".to_vec();
    home.saved.kv.tamper(RECORDS, pointer, vec![1, 2, 3]);
    for (project, said) in [("demo-project", false), ("demo-other", true)] {
        let home = home.restarted(CredentialHome::Vault, true);
        let mut harness = mount_over(&home);
        open_data(&home.rig, &mut harness);
        let from = "\"projectId\": \"demo-project\"";
        assert!(file.contains(from), "{file}");
        let edited = file.replace(from, &format!("\"projectId\": \"{project}\""));
        import(&home.rig, &mut harness, "laptop.json", &edited);
        for choice in ["Skip", "Add as a copy"] {
            assert!(has(&harness, Role::RadioButton, choice), "{choice}");
        }
        assert_eq!(has(&harness, Role::RadioButton, "Replace"), !said);
        let why = "It cannot replace the saved connection: it leads to another project, or to an \
                   emulator in place of the real project or the other way round, and this version \
                   does not use what must be removed then, as it is stored: Known names.";
        assert_eq!(everything(&harness).contains(why), said, "{project}");
    }
}

#[test]
fn a_saved_connection_is_replaced_only_once_each_change_is_confirmed_in_words() {
    covers!(UI: "LOC-041");
    covers!("SEC-065", "LOC-045");
    let home = HomeRig::new();
    let id = home.add_key("Billing", ACCOUNT, 3, Tag::Production);
    let mut harness = mount_over(&home);
    open_data(&home.rig, &mut harness);
    let file = export(&home.rig, &mut harness);
    // The same connection as another device changed it: another account, read-only, staging.
    let edited = file
        .replace(ACCOUNT, "other@demo-project.iam.gserviceaccount.com")
        .replace("\"readOnly\": false", "\"readOnly\": true")
        .replace(
            "\"environment\": \"production\"",
            "\"environment\": \"staging\"",
        );
    assert_ne!(edited, file);
    import(&home.rig, &mut harness, "laptop.json", &edited);
    assert!(shows(&harness, "Already saved here, as Billing."));
    for choice in ["Skip", "Replace", "Add as a copy"] {
        assert!(has(&harness, Role::RadioButton, choice), "{choice}");
    }
    assert_eq!(
        chosen_in(&harness, "What to do with Billing"),
        (3, false),
        "nothing is chosen at first"
    );
    activate(&mut harness, Role::RadioButton, "Replace");
    assert!(is_on(&harness, Role::RadioButton, "Replace"));
    // Each difference in words, and each change to confirm as a box of its own, off.
    assert!(
        shows(&harness, "Read-only: No to Yes"),
        "{:#?}",
        labels(&harness)
    );
    assert!(shows(
        &harness,
        "Account: fc-test@demo-project.iam.gserviceaccount.com to \
         other@demo-project.iam.gserviceaccount.com"
    ));
    let boxes = [
        "Change its environment from Production to Staging",
        "Make it read-only",
        "Drop its link to its credential: the method, project or account changes, so it asks \
         for its credential again. The credential stays saved.",
    ];
    for label in boxes {
        assert!(!is_on(&harness, Role::CheckBox, label), "{label}");
    }
    // No key of the engine is shown.
    assert!(!everything(&harness).contains("connection:"));
    assert!(!enabled(&harness, "Import 1 change"));
    // The reason is said beside the disabled button.
    assert!(everything(&harness).contains(
        "Tick each of the 3 changes to confirm under the connections you replace, or cancel."
    ));
    for (ticked, label) in boxes.iter().enumerate() {
        assert!(!enabled(&harness, "Import 1 change"), "{ticked} ticked");
        activate(&mut harness, Role::CheckBox, label);
    }
    assert!(enabled(&harness, "Import 1 change"));
    click(&mut harness, "Import 1 change");
    settle(&home.rig, &mut harness);
    assert!(
        everything(&harness).contains(
            "Connections: 0 connections added, 0 added as copies, 1 replaced, 0 left out."
        ),
        "{}",
        everything(&harness)
    );
    let view = home.view(&id);
    assert!(view.read_only);
    assert_eq!(view.environment, Tag::Staging);
    // The link to the key is dropped: it asks for its credential again.
    assert_eq!(
        view.state,
        ConnectionState::CredentialNeeded {
            reason: CredentialNeed::Missing
        }
    );
}

#[test]
fn a_saved_connection_added_as_a_copy_keeps_the_saved_one_and_says_it_is_a_copy() {
    covers!(UI: "LOC-040");
    covers!("LOC-045");
    let home = HomeRig::new();
    let id = home.add_key("Billing", ACCOUNT, 3, Tag::Production);
    let mut harness = mount_over(&home);
    open_data(&home.rig, &mut harness);
    let file = export(&home.rig, &mut harness);
    import(&home.rig, &mut harness, "laptop.json", &file);
    activate(&mut harness, Role::RadioButton, "Add as a copy");
    assert!(shows(
        &harness,
        "The copy gets a new ID and the name Billing (copy)."
    ));
    click(&mut harness, "Import 1 change");
    settle(&home.rig, &mut harness);
    let listed = home.list();
    assert_eq!(listed.len(), 2);
    let saved = home.view(&id);
    assert_eq!(saved.state, ConnectionState::Ready);
    let copy = listed.iter().find(|view| view.id != id).unwrap();
    assert_eq!(copy.name, "Billing (copy)");
    assert!(copy.credential.is_none());
}

#[test]
fn the_import_dialog_works_from_the_keyboard_and_escape_imports_nothing() {
    covers!(UI: "LOC-040", "UX-164");
    let saved = Saved::new();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    open_data(&rig, &mut harness);

    // Escape closes the dialog and nothing is saved.
    import(&rig, &mut harness, "laptop.json", ONE_CONNECTION);
    assert_eq!(focus_label(&harness).as_deref(), Some("Cancel"));
    press(&mut harness, Key::Escape);
    settle(&rig, &mut harness);
    assert!(harness.query_all_by_role(Role::Dialog).next().is_none());
    assert!(harness.state().0.engine().store_state().is_open());

    // From Cancel, Tab reaches the choices, Space chooses, and Tab reaches Import.
    import(&rig, &mut harness, "laptop.json", ONE_CONNECTION);
    let mut seen = Vec::new();
    for _ in 0..20 {
        press(&mut harness, Key::Tab);
        let label = focus_label(&harness).unwrap_or_default();
        seen.push(label.clone());
        if label == "Add" {
            break;
        }
    }
    assert_eq!(seen.last().map(String::as_str), Some("Add"), "{seen:#?}");
    press(&mut harness, Key::Space);
    assert!(is_on(&harness, Role::RadioButton, "Add"));
    let mut seen = Vec::new();
    for _ in 0..20 {
        press(&mut harness, Key::Tab);
        let label = focus_label(&harness).unwrap_or_default();
        seen.push(label.clone());
        if label == "Import 1 change" {
            break;
        }
    }
    assert_eq!(
        seen.last().map(String::as_str),
        Some("Import 1 change"),
        "{seen:#?}"
    );
    press(&mut harness, Key::Enter);
    settle(&rig, &mut harness);
    assert!(
        everything(&harness).contains("Connections: 1 connection added"),
        "{}",
        everything(&harness)
    );
    click(&mut harness, "Go to Home");
    settle(&rig, &mut harness);
    assert!(shows(&harness, "Billing"));
}

#[test]
fn a_connection_the_file_cannot_hold_refuses_the_file_and_says_where() {
    covers!("LOC-045", "SEC-061");
    let saved = Saved::new();
    let rig = Rig::with_saved(&saved);
    let mut harness = mount(&rig, 1280.0);
    open_data(&rig, &mut harness);
    let twice = ONE_CONNECTION.replace(
        "\n  ],",
        ",\n    {\"id\": \"3f2b8c1e-4a5d-4e6f-9a7b-1c2d3e4f5a6b\", \"name\": \"Again\", \"projectId\": \"demo-project\", \"method\": \"emulator\", \"environment\": \"local\", \"quotaProject\": {\"kind\": \"connectionProject\"}, \"emulators\": [{\"service\": \"firestore\", \"address\": \"http://127.0.0.1:8080\"}], \"defaultDatabase\": \"(default)\", \"requestConcurrency\": 8}\n  ],",
    );
    let with_key = ONE_CONNECTION.replace(
        "\"requestConcurrency\": 8}",
        "\"requestConcurrency\": 8, \"credential\": \"abc\"}",
    );
    for (contents, said) in [
        (
            twice.as_str(),
            "broken.json was not imported: connection 2 has the same ID as one before it.",
        ),
        (
            with_key.as_str(),
            "broken.json was not imported: connection 1 is not a connection this version reads.",
        ),
    ] {
        import(&rig, &mut harness, "broken.json", contents);
        assert!(harness.query_all_by_role(Role::Dialog).next().is_none());
        assert!(
            harness.query_all_by_label_contains(said).next().is_some(),
            "{said}: {}",
            everything(&harness)
        );
    }
}

/// A settings file with two emulator connections, `Here` on this computer and `Elsewhere` on
/// another computer of the user's network, as the desktop app exports them.
const TWO_EMULATORS: &str = "{\n  \"firecraft\": \"settings\",\n  \"formatVersion\": 1,\n  \"connections\": [\n    {\"id\": \"6f1c2a40-1b2c-4d3e-8f40-5a6b7c8d9e14\", \"name\": \"Here\", \"projectId\": \"demo-project\", \"method\": \"emulator\", \"environment\": \"local\", \"quotaProject\": {\"kind\": \"connectionProject\"}, \"emulators\": [{\"service\": \"firestore\", \"address\": \"http://127.0.0.1:8080\"}], \"defaultDatabase\": \"(default)\", \"requestConcurrency\": 8},\n    {\"id\": \"6f1c2a40-1b2c-4d3e-8f40-5a6b7c8d9e15\", \"name\": \"Elsewhere\", \"projectId\": \"demo-project\", \"method\": \"emulator\", \"environment\": \"local\", \"quotaProject\": {\"kind\": \"connectionProject\"}, \"emulators\": [{\"service\": \"firestore\", \"address\": \"http://192.168.1.20:8080\"}], \"defaultDatabase\": \"(default)\", \"requestConcurrency\": 8}\n  ],\n  \"settings\": {}\n}\n";

/// In the web app, a connection to an emulator on another computer is listed like the others,
/// with the reason in words where its choices would be, takes no choice, and is left out; the
/// rest of the file is imported (LOC-040).
#[test]
fn on_the_web_a_connection_the_page_cannot_reach_is_shown_as_left_out_with_why() {
    covers!(UI: "LOC-040");
    let saved = Saved::new();
    let mut rig = Rig::with_saved(&saved);
    rig.platform = PlatformKind::Web;
    rig.capabilities = web_store_ports(&rig);
    let mut harness = mount(&rig, 1280.0);
    open_data(&rig, &mut harness);
    import(&rig, &mut harness, "desktop.json", TWO_EMULATORS);
    assert!(
        has(
            &harness,
            Role::Dialog,
            "Import settings and connections from desktop.json?"
        ),
        "{}",
        everything(&harness)
    );
    assert!(shows(&harness, "Elsewhere"));
    assert!(shows(
        &harness,
        "This connection uses an emulator on another computer, which a web page cannot reach, \
         so it is left out. The desktop app can import it."
    ));
    assert!(has(&harness, Role::RadioGroup, "What to do with Here"));
    assert!(!has(
        &harness,
        Role::RadioGroup,
        "What to do with Elsewhere"
    ));
    // Only the connection that takes a choice waits for one.
    assert!(!enabled(&harness, "Import 0 changes"));
    activate(&mut harness, Role::RadioButton, "Add");
    assert!(
        enabled(&harness, "Import 1 change"),
        "{}",
        everything(&harness)
    );
    click(&mut harness, "Import 1 change");
    settle(&rig, &mut harness);
    assert!(
        everything(&harness).contains(
            "Imported from desktop.json. Connections: 1 connection added, 0 added as copies, 0 \
             replaced, 1 left out."
        ),
        "{}",
        everything(&harness)
    );
}

/// Before **Add**, the import shows each emulator address of a connection it would add, service
/// by service, as the connection's overview lists them, and warns of one on another computer
/// reached without encryption, as the emulators method of Add connection does (CON-035, SEC-022,
/// SEC-065). In the web app the connection the page cannot reach is shown with its address too,
/// and with why it is left out.
#[test]
fn the_import_shows_the_emulator_addresses_of_a_connection_it_would_add() {
    covers!(UI: "CON-035");
    let elsewhere = "http://192.168.1.20:8080";
    let warning = format!(
        "Not encrypted: requests to {elsewhere} travel over the network in clear. Anyone on that \
         network can read and change them, the emulators' admin token included. Use this only on \
         a network you trust, or put the emulators behind a TLS proxy and use https."
    );
    for width in [360.0, 1280.0] {
        let emulating = Emulating::new();
        let mut harness = emulating.mount(width, 2400.0);
        open_data(&emulating.rig, &mut harness);
        import(&emulating.rig, &mut harness, "desktop.json", TWO_EMULATORS);
        assert!(
            has(&harness, Role::RadioGroup, "What to do with Elsewhere"),
            "{width}: {}",
            everything(&harness)
        );
        for address in ["http://127.0.0.1:8080", elsewhere] {
            assert!(
                shows(&harness, address),
                "{width} {address}: {}",
                everything(&harness)
            );
        }
        assert_eq!(
            harness.query_all_by_label("Cloud Firestore").count(),
            2,
            "{width}: {}",
            everything(&harness)
        );
        assert!(
            has(&harness, Role::Status, &warning),
            "{width}: {}",
            everything(&harness)
        );
        // Only the address off loopback is warned of.
        assert!(!everything(&harness).contains("requests to http://127.0.0.1:8080"));

        let web = Emulating::on(PlatformKind::Web);
        let mut harness = web.mount(width, 2400.0);
        open_data(&web.rig, &mut harness);
        import(&web.rig, &mut harness, "desktop.json", TWO_EMULATORS);
        assert!(
            shows(&harness, elsewhere),
            "{width}: {}",
            everything(&harness)
        );
        assert!(shows(
            &harness,
            "This connection uses an emulator on another computer, which a web page cannot reach, \
             so it is left out. The desktop app can import it."
        ));
        // It is left out, so nothing warns of a host the import does not add.
        assert!(!has(&harness, Role::Status, &warning));
    }
}

// ----- snapshots and the accessibility tree ------------------------------------------------

/// A view to snapshot: its name, how to reach it, and the device it is drawn on.
type View = (&'static str, fn(&Rig, &mut Shell), fn() -> Saved);

/// The new views: Settings → Data with saved data, the notice of a store whose key is gone,
/// and the clear, erase and import dialogs.
fn views() -> Vec<View> {
    vec![
        (
            "data-section",
            |rig, harness| open_data(rig, harness),
            device_with_settings,
        ),
        (
            "data-key-unreadable",
            |_, _| {},
            || {
                let mut saved = device_with_settings();
                saved.keys = FakeKeyProtector::new().deriving();
                saved
            },
        ),
        (
            "data-clear-dialog",
            |rig, harness| {
                open_data(rig, harness);
                click(harness, "Clear settings");
                settle(rig, harness);
            },
            device_with_settings,
        ),
        (
            "data-erase-dialog",
            |rig, harness| {
                open_data(rig, harness);
                click(harness, "Erase all data");
                settle(rig, harness);
            },
            device_with_settings,
        ),
        (
            "data-import-dialog",
            |rig, harness| {
                open_data(rig, harness);
                let file = export(rig, harness);
                let edited = file
                    .replace(
                        "\"appearance.density\": \"compact\"",
                        "\"appearance.density\": \"comfortable\"",
                    )
                    .replacen(
                        "\"settings\": {",
                        "\"workspaces\": [],\n  \"settings\": {",
                        1,
                    );
                import(rig, harness, "laptop.json", &edited);
            },
            device_with_settings,
        ),
        (
            "data-import-new-connection",
            |rig, harness| {
                open_data(rig, harness);
                import(rig, harness, "laptop.json", ONE_CONNECTION);
            },
            Saved::new,
        ),
        (
            "data-import-saved-connection",
            |rig, harness| {
                open_data(rig, harness);
                let file = export(rig, harness);
                import(rig, harness, "laptop.json", &file);
            },
            device_with_a_key,
        ),
        (
            "data-import-replace-drops-credential",
            |rig, harness| {
                open_data(rig, harness);
                let file = export(rig, harness)
                    .replace(ACCOUNT, "other@demo-project.iam.gserviceaccount.com")
                    .replace("\"readOnly\": false", "\"readOnly\": true");
                import(rig, harness, "laptop.json", &file);
                activate(harness, Role::RadioButton, "Replace");
            },
            device_with_a_key,
        ),
        (
            "data-import-summary",
            |rig, harness| {
                open_data(rig, harness);
                import(rig, harness, "laptop.json", ONE_CONNECTION);
                activate(harness, Role::RadioButton, "Add");
                click(harness, "Import 1 change");
                settle(rig, harness);
            },
            Saved::new,
        ),
    ]
}

#[test]
fn the_data_views_in_both_themes_at_the_narrowest_and_a_wide_width() {
    covers!(UI: "UX-046", "QA-065", "UX-160", "UX-164", "UX-120");
    let mut failures = Vec::new();
    for (subject, setup, device) in views() {
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            for width in [360.0, 1280.0] {
                let saved = device();
                let mut rig = Rig::with_saved(&saved).theme(theme);
                rig.preferences.theme = theme;
                let mut harness = rig.mount_at(width, 900.0);
                settle(&rig, &mut harness);
                // The saved theme is dark; the subject's is set for the session.
                let mut preferences = harness.state().0.preferences();
                preferences.theme = theme;
                harness.state_mut().0.set_preferences(preferences);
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
    // The import of two emulator connections, one on another computer, over an engine whose
    // egress policy takes the hosts the user adds, as the desktop app's does (CON-035).
    let subject = "data-import-emulator-connections";
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        for width in [360.0, 1280.0] {
            let emulating = Emulating::new();
            let mut harness = emulating.mount(width, 900.0);
            let mut preferences = harness.state().0.preferences();
            preferences.theme = theme;
            harness.state_mut().0.set_preferences(preferences);
            settle(&emulating.rig, &mut harness);
            open_data(&emulating.rig, &mut harness);
            import(&emulating.rig, &mut harness, "desktop.json", TWO_EMULATORS);
            harness.remove_cursor();
            harness.run_ok();
            let problems = firecraft_testkit::ui::tree::problems(&harness);
            assert!(problems.is_empty(), "{subject} {width}: {problems:#?}");
            let name = snapshot_name(&format!("shell-{subject}"), &Mount::new(width).theme(theme));
            if let Err(error) = snapshot(&harness, &name) {
                failures.push(format!("{name}: {error}"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "snapshots differ:\n{}",
        failures.join("\n")
    );
}
