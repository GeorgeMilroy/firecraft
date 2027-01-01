//! What is kept from one start to the next, why a page keeps nothing, and what a settings file
//! brings to another device.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use firecraft_engine::commands::store::{Open, OpenParams};
use firecraft_engine::connections::view::{ConnectionState, CredentialNeed, Tag};
use firecraft_gui::app::AppView;
use firecraft_gui::theme::{Density, Mode, Theme};
use firecraft_model::Error;
use firecraft_ports::capability::reasons;
use firecraft_ports::fakes::FakeKeyProtector;
use firecraft_ports::{BoxFuture, PlatformKind, PortKind, Support};
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use firecraft_ui_core::app::capability::NotCanonical;
use firecraft_ui_core::app::persist::{Persistence, PersistentStorage};
use serde_json::json;

use crate::pictures::first;
use crate::rig::{PROJECT, Rig, Saved};
use crate::say::{assert_says, enabled, everything, fill, has, says};
use crate::settings::{RECORDS, change_elsewhere, export, import, open, tall};

/// The application over `saved`, with the first start left.
fn over(saved: &Saved) -> Rig {
    let rig = Rig::over(PlatformKind::Desktop, Some(saved));
    rig.call::<Open>(OpenParams {}).unwrap();
    rig.set("behavior.first_run_completed", true);
    rig.set("behavior.find_emulators_at_start", false);
    rig
}

#[test]
fn a_setting_changed_with_its_control_is_there_after_a_restart() {
    covers!(UI: "ARC-090", "UX-164");
    let saved = Saved::new();
    {
        let rig = over(&saved);
        let mut stage = open(&rig, tall(), "Appearance");
        assert!(!says(
            &mut stage,
            "Changes to settings last until FireCraft closes"
        ));
        rig.click(&mut stage, "RadioButton", "Dark");
        rig.click(&mut stage, "RadioButton", "24-hour");
        rig.click(&mut stage, "Button", "Behavior");
        fill(&rig, &mut stage, "Emulator Hub port", "4401");
        rig.press(&mut stage, "enter");
    }
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved.after_restart()));
    let mut stage = open(&rig, tall(), "Appearance");
    assert_eq!(stage.change(|_, _, cx| Theme::of(cx).mode), Mode::Dark);
    for choice in ["Dark", "24-hour"] {
        let chosen = stage.node("RadioButton", choice);
        assert_eq!(chosen.toggled.as_deref(), Some("True"), "{choice}");
    }
    rig.click(&mut stage, "Button", "Behavior");
    let port = stage.node("TextInput", "Emulator Hub port");
    assert_eq!(port.value, "4401");
}

/// Until the saved settings are read, the defaults are shown: in the theme of the system, which
/// stays what it is where the settings follow the system.
#[test]
fn a_saved_theme_that_follows_the_system_never_shows_another() {
    covers!(UI: "ARC-090", "ARC-040");
    for (theme, system) in [
        ("system", Mode::Light),
        ("system", Mode::Dark),
        ("light", Mode::Dark),
    ] {
        let saved = Saved::new();
        {
            let rig = over(&saved);
            rig.set("appearance.theme", theme);
            rig.set("appearance.density", "compact");
        }
        let rig = Rig::over(PlatformKind::Desktop, Some(&saved.after_restart()));
        let mut stage = rig.mount_waiting(first().mode(system));
        let mut mode = || stage.change(|_, _, cx| Theme::of(cx).mode);
        let before: Vec<Mode> = (0..3).map(|_| mode()).collect();
        assert_eq!(before, [system; 3], "{theme} on a {system:?} system");
        let mut after = Vec::new();
        for _ in 0..4 {
            rig.spawner.run_until_stalled();
            after.push(stage.change(|_, _, cx| Theme::of(cx).mode));
        }
        let density = stage.read(|view| view.front().preferences().density);
        assert_eq!(density, Density::Compact);
        let last = if theme == "light" {
            Mode::Light
        } else {
            system
        };
        // At most one change, to what was saved.
        after.dedup();
        assert!(
            after == [last] || after == [system, last],
            "{theme} on a {system:?} system: {after:?}"
        );
    }
}

#[test]
fn a_change_made_here_keeps_one_made_elsewhere() {
    covers!(UI: "ARC-090", "UX-164");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(), "Appearance");
    // The window has not drawn since the density was changed by another caller of the engine.
    change_elsewhere(&rig, "appearance.density", json!("compact"));
    rig.click(&mut stage, "RadioButton", "Dark");
    assert_eq!(rig.setting("appearance.theme"), "dark");
    assert_eq!(rig.setting("appearance.density"), "compact");
    let compact = stage.node("RadioButton", "Compact");
    assert_eq!(compact.toggled.as_deref(), Some("True"));
    // Both are there after a restart.
    drop(stage);
    let again = Rig::over(PlatformKind::Desktop, Some(&rig.saved.after_restart()));
    let mut stage = open(&again, tall(), "Appearance");
    for name in ["Dark", "Compact"] {
        let choice = stage.node("RadioButton", name);
        assert_eq!(choice.toggled.as_deref(), Some("True"), "{name}");
    }
}

// ----- a page that keeps nothing -----------------------------------------------------------------

#[test]
fn a_page_that_cannot_keep_data_says_why_and_offers_the_desktop_app() {
    covers!(UI: "SEC-125", "ARC-022");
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
        let mut rig = Rig::over(PlatformKind::Web, None);
        rig.capabilities =
            (rig.capabilities.clone()).with(port, None, Support::Unsupported(reason));
        let mut stage = rig.mount(tall());
        if has(&mut stage, "Button", "Skip") {
            rig.click(&mut stage, "Button", "Skip");
        }
        for place in ["Home", "Data"] {
            if place == "Data" {
                rig.press(&mut stage, "secondary-,");
                rig.click(&mut stage, "Button", place);
            }
            for said in [
                "FireCraft saves nothing in this browser",
                words,
                "What you change lasts until the tab closes. The desktop app for Windows and \
                 macOS keeps your projects and settings on your computer.",
            ] {
                assert!(says(&mut stage, said), "{place}, {port:?}: {said}");
            }
            assert!(!says(&mut stage, reason.as_str()), "{place}, {port:?}");
        }
    }
}

#[test]
fn at_an_address_that_is_not_the_sites_main_one_a_page_says_why_it_keeps_nothing() {
    covers!(UI: "REL-034", "SEC-125");
    for (why, words) in [
        (
            NotCanonical::Elsewhere,
            "FireCraft saves nothing here: this address is not the site's main address, and \
             FireCraft is taking you there.",
        ),
        (
            NotCanonical::Unreadable,
            "FireCraft saves nothing here: it could not read which address is the site's main \
             one, and data saved at another address would not be found at the main one. \
             Reloading the page tries again.",
        ),
        (
            NotCanonical::NotAsked,
            "FireCraft saves nothing here: this page was opened over http, which is not \
             encrypted. Only an https address, or this computer as localhost or 127.0.0.1, can \
             keep data. What you change lasts until the tab closes. The desktop app for Windows \
             and macOS keeps your projects and settings on your computer.",
        ),
    ] {
        let mut rig = Rig::over(PlatformKind::Web, None);
        rig.not_canonical = Some(why);
        let mut stage = rig.mount(tall());
        if has(&mut stage, "Button", "Skip") {
            rig.click(&mut stage, "Button", "Skip");
        }
        assert!(says(&mut stage, words), "Home, {why:?}");
        rig.press(&mut stage, "secondary-,");
        rig.click(&mut stage, "Button", "Data");
        assert!(says(&mut stage, words), "Data, {why:?}");
    }
}

/// A browser that gives `answer` when it is asked to keep the data, and does not keep it before.
struct Storage {
    answer: Persistence,
    seven_days: bool,
    asked: Arc<AtomicUsize>,
}

impl PersistentStorage for Storage {
    fn request(&self) -> BoxFuture<'static, Result<Persistence, Error>> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        let answer = self.answer;
        Box::pin(async move { Ok(answer) })
    }

    fn state(&self) -> BoxFuture<'static, Result<Persistence, Error>> {
        let state = match self.asked.load(Ordering::SeqCst) {
            0 => Persistence::NotGranted,
            _ => self.answer,
        };
        Box::pin(async move { Ok(state) })
    }

    fn deletes_after_seven_days(&self) -> bool {
        self.seven_days
    }
}

/// A browser that asks the user whether to keep the data, who does not answer; it counts how often
/// its state was read.
#[derive(Default)]
struct Waiting {
    asked: AtomicUsize,
    reads: AtomicUsize,
}

impl PersistentStorage for Waiting {
    fn request(&self) -> BoxFuture<'static, Result<Persistence, Error>> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Box::pin(std::future::pending())
    }

    fn state(&self) -> BoxFuture<'static, Result<Persistence, Error>> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(Persistence::NotGranted) })
    }

    fn deletes_after_seven_days(&self) -> bool {
        false
    }
}

/// Data says what the browser does now, each time it is chosen inside Settings, also while the
/// browser waits for the user's answer to the request of the first save.
#[test]
fn data_chosen_in_open_settings_says_what_a_browser_that_waits_for_the_user_does_now() {
    covers!(UI: "SEC-077");
    let browser = Arc::new(Waiting::default());
    let reads = || browser.reads.load(Ordering::SeqCst);
    let mut rig = Rig::over(PlatformKind::Web, Some(&Saved::new()));
    rig.storage = Some(browser.clone());
    let mut stage = open(&rig, tall(), "Appearance");
    rig.click(&mut stage, "RadioButton", "Dark");
    assert_eq!(browser.asked.load(Ordering::SeqCst), 1);
    assert_eq!(reads(), 0, "not before Data opens");
    for times in 1..=2 {
        rig.click(&mut stage, "Button", "Data");
        assert_says(
            &mut stage,
            "The browser has not agreed to keep FireCraft's data",
        );
        rig.click(&mut stage, "Button", "Data");
        assert_eq!(reads(), times, "once for each time it opens");
        rig.click(&mut stage, "Button", "Appearance");
    }
}

#[test]
fn the_first_save_asks_the_browser_once_to_keep_the_data_and_its_answer_is_shown() {
    covers!(UI: "SEC-077", "LOC-034");
    const KEEPING: &str = "Keeping data in this browser";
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
        let asked = Arc::new(AtomicUsize::new(0));
        let mut rig = Rig::over(PlatformKind::Web, Some(&Saved::new()));
        rig.storage = Some(Arc::new(Storage {
            answer,
            seven_days,
            asked: Arc::clone(&asked),
        }));
        let mut stage = open(&rig, tall(), "Appearance");
        assert_eq!(asked.load(Ordering::SeqCst), 0, "not before a save");
        rig.click(&mut stage, "RadioButton", "Dark");
        rig.click(&mut stage, "RadioButton", "Compact");
        assert_eq!(asked.load(Ordering::SeqCst), 1, "it is asked once");
        rig.click(&mut stage, "Button", "Data");
        assert_says(&mut stage, KEEPING);
        let warned = says(
            &mut stage,
            "The browser may clear what FireCraft saved here.",
        );
        assert_eq!(warned, answer != Persistence::Granted);
        let deletes = says(&mut stage, "Safari deletes a site's saved data");
        assert_eq!(deletes, seven_days);
        rig.click(&mut stage, "Button", "Home");
        if has(&mut stage, "Button", "Skip") {
            rig.click(&mut stage, "Button", "Skip");
        }
        assert_says(&mut stage, said);
    }
    // On a desktop there is no browser to ask.
    let mut stage = open(&Rig::open(), tall(), "Data");
    assert!(!says(&mut stage, KEEPING));
}

// ----- records that cannot be read ---------------------------------------------------------------

/// The saved data of an early version, as its build wrote it.
const EARLY: &str = include_str!("../../../store/tests/fixtures/connections-credentials-v1.json");

/// A device with [`EARLY`] of which one connection is damaged, so that bringing it up to this
/// version stops there.
fn stopped() -> Saved {
    let mut saved = Saved::new();
    saved.keys = FakeKeyProtector::with_device_key(1).deriving();
    let bytes = |text: &str| -> Vec<u8> {
        let digits = text.as_bytes().chunks(2);
        digits
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect()
    };
    // Pairs of a key and a value, in hexadecimal digits.
    let pairs: Vec<[String; 2]> = serde_json::from_str(EARLY).unwrap();
    for [key, value] in pairs {
        saved.kv.tamper(RECORDS, bytes(&key), bytes(&value));
    }
    let entries = saved.kv.entries(RECORDS).into_iter();
    let (key, mut value) = { entries }
        .find(|(key, _)| key.starts_with(b"connections/g1/"))
        .unwrap();
    *value.get_mut(20).unwrap() ^= 1;
    saved.kv.tamper(RECORDS, key, value);
    saved
}

#[test]
fn a_kind_of_data_whose_migration_stopped_says_why_beside_it() {
    covers!(UI: "LOC-021", "UX-160");
    let rig = Rig::over(PlatformKind::Desktop, Some(&stopped()));
    let mut stage = open(&rig, tall(), "Data");
    for said in [
        "This kind of data is not used until it is brought up to this version, which stopped at \
         a record that cannot be read. Once that record is removed, it goes on at the next start.",
        "This kind of data is not used until it is brought up to this version, which waits for \
         Connections: they come first, and any of their records that cannot be read must be \
         removed.",
    ] {
        assert_says(&mut stage, said);
    }
    // Nothing of a record is shown.
    assert!(!everything(&mut stage).contains(PROJECT));
}

/// The engine cannot tell what a credential that cannot be read was: it may be a sign-in, which
/// Google goes on admitting.
#[test]
fn clearing_a_credential_that_cannot_be_read_says_where_a_sign_in_is_revoked() {
    covers!(UI: "LOC-002");
    covers!("SEC-092");
    let saved = Saved::new();
    over(&saved).add_key("Alpha", Tag::Production, PROJECT);
    let (key, mut value) = (saved.kv.entries(RECORDS).into_iter())
        .find(|(key, _)| key.starts_with(b"credentials"))
        .unwrap();
    // Of the sealed bytes: with an envelope that no build knows the whole kind would be refused.
    *value.get_mut(20).unwrap() ^= 1;
    saved.kv.tamper(RECORDS, key, value);
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved.after_restart()));
    let mut stage = open(&rig, tall(), "Data");
    rig.click(&mut stage, "Button", "Clear credentials");
    assert_says(&mut stage, "not revoked at Google");
    assert_says(&mut stage, "https://myaccount.google.com/permissions");
}

// ----- the connections of a settings file --------------------------------------------------------

#[test]
fn an_exported_connection_comes_to_another_device_and_asks_for_its_credential() {
    covers!(UI: "LOC-040", "LOC-041");
    let one = Rig::open();
    one.add_key("Billing", Tag::Production, PROJECT);
    let mut stage = open(&one, tall(), "Data");
    assert_says(
        &mut stage,
        "your 1 saved connection, and never a credential",
    );
    let file = export(&one, &mut stage);
    assert_says(
        &mut stage,
        "Your settings and 1 connection were exported, without its credential.",
    );
    assert!(file.contains("\"name\": \"Billing\""), "{file}");
    for secret in ["PRIVATE", "private_key", "credential"] {
        assert!(!file.contains(secret), "{secret} in {file}");
    }

    let other = Rig::open();
    let mut stage = open(&other, tall(), "Data");
    import(&other, &mut stage, &file);
    // Nothing is chosen at first, and what is missing is said.
    for choice in ["Add", "Skip"] {
        let choice = stage.node("RadioButton", choice);
        assert_ne!(choice.toggled.as_deref(), Some("True"), "{choice}");
    }
    assert_says(
        &mut stage,
        "Choose what to do with the connection that has no choice yet.",
    );
    assert!(!enabled(&mut stage, "Import 0 changes"));
    takes(&other, &mut stage, "Add");
    assert_says(&mut stage, "1 connection added");
    let listed = other.connections();
    assert_eq!(listed.len(), 1);
    let missing = ConnectionState::CredentialNeeded {
        reason: CredentialNeed::Missing,
    };
    assert_eq!(listed[0].name, "Billing");
    assert_eq!(listed[0].state, missing);
    assert!(listed[0].credential.is_none());
    // Home and its overview ask for the credential, and nothing is sent.
    shows_projects(&other, &mut stage);
    let needs = "Its credential is not on this device. Give it with Replace credential";
    assert_says(&mut stage, "Credential needed");
    other.open_project(&mut stage, "Billing");
    assert_says(&mut stage, needs);
    assert_eq!(other.network.sent(), Vec::<String>::new());
}

/// Takes the one connection of the file as `choice` says, and imports it.
fn takes(rig: &Rig, stage: &mut Stage<AppView>, choice: &str) {
    rig.click(stage, "RadioButton", choice);
    if choice == "Add" {
        assert_says(
            stage,
            "It comes without its key: give it the key file again",
        );
    } else {
        assert_says(stage, "The copy gets a new ID and the name Billing (copy).");
    }
    rig.click(stage, "Button", "Import 1 change");
}

fn shows_projects(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.click(stage, "Button", "Show projects");
    assert!(has(stage, "Heading", "Projects"));
}

#[test]
fn a_connection_taken_as_a_copy_leaves_the_saved_one_as_it_is() {
    covers!(UI: "LOC-040");
    covers!("LOC-045");
    let rig = Rig::open();
    let id = rig.add_key("Billing", Tag::Production, PROJECT);
    let before = rig.connections().remove(0);
    let mut stage = open(&rig, tall(), "Data");
    let file = export(&rig, &mut stage);
    import(&rig, &mut stage, &file);
    takes(&rig, &mut stage, "Add as a copy");
    let (saved, copies): (Vec<_>, Vec<_>) =
        (rig.connections().into_iter()).partition(|view| view.id == id);
    assert_eq!(saved, [before]);
    assert_eq!(copies.len(), 1);
    assert_eq!(copies[0].name, "Billing (copy)");
    assert!(copies[0].credential.is_none());
    shows_projects(&rig, &mut stage);
    assert_says(&mut stage, "Billing (copy)");
}

#[test]
fn a_file_with_a_connection_it_cannot_hold_is_refused_with_its_place() {
    covers!("LOC-045", "SEC-061");
    let rig = Rig::open();
    let connection = json!({
        "id": "3f2b8c1e-4a5d-4e6f-9a7b-1c2d3e4f5a6b", "name": "Billing",
        "projectId": PROJECT, "method": "serviceAccountKey", "environment": "production",
        "principal": "fc-test@demo-project.iam.gserviceaccount.com",
        "quotaProject": {"kind": "connectionProject"}, "defaultDatabase": "(default)",
        "requestConcurrency": 8,
    });
    let mut with_key = connection.clone();
    with_key["credential"] = json!("abc");
    let file = |connections: &[&serde_json::Value]| {
        json!({
            "firecraft": "settings", "formatVersion": 1, "connections": connections,
            "settings": {},
        })
        .to_string()
    };
    let mut stage = open(&rig, tall(), "Data");
    for (contents, said) in [
        (
            file(&[&connection, &connection]),
            "laptop.json was not imported: connection 2 has the same ID as one before it.",
        ),
        (
            file(&[&with_key]),
            "laptop.json was not imported: connection 1 is not a connection this version reads.",
        ),
    ] {
        import(&rig, &mut stage, &contents);
        assert!(stage.tree().all("Dialog").next().is_none());
        assert_says(&mut stage, said);
    }
    assert!(rig.connections().is_empty());
}
