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

use common::{Rig, Saved, Shell, activate, click, has, settle, shows};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_engine::commands::settings::{Set, SetParams};
use firecraft_engine::settings::{Settings, TABLE};
use firecraft_engine::{Caller, StoreState};
use firecraft_model::{Category, Error, error_code};
use firecraft_ports::fakes::{FakeFileSink, FakeFileSource, FakeKeyProtector, block_on};
use firecraft_ports::{InstanceLock as _, KeyUnavailable, PlatformKind, Table};
use firecraft_testkit::covers;
use firecraft_testkit::ui::{Mount, snapshot, snapshot_name};
use firecraft_ui::app::{Destination, Preferences, google_permissions_page};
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
        "Changes to settings last until FireCraft closes, because your saved data cannot be read."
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
         your saved data."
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
            "\"connections\": [],\n  \"settings\": {\n    \"appearance.sparkle\": 3,",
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
    assert!(shows(&harness, "connections"));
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
             version 7. This version reads format version 1 and older.",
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
    assert!(
        failures.is_empty(),
        "snapshots differ:\n{}",
        failures.join("\n")
    );
}
