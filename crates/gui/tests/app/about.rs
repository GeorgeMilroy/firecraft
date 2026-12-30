//! About while it reads, when that fails, and on the web; what a platform cannot do; and what
//! follows the system while the application runs.

use firecraft_engine::commands::usage_history::{Get, GetParams, Period};
use firecraft_gui::app::AppView;
use firecraft_gui::theme::{Pointer, Theme};
use firecraft_model::{Category, Error, ErrorCode, error_code};
use firecraft_ports::capability::{operations, reasons};
use firecraft_ports::fakes::FakeSpawner;
use firecraft_ports::{CapabilityReport, PlatformKind, PortKind, Support};
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use firecraft_ui_core::app::System;
use firecraft_ui_core::app::capability::reason_text;
use firecraft_ui_core::app::settings::motion_unread;
use firecraft_ui_core::appearance::Motion;

use crate::pictures::first;
use crate::rig::Rig;
use crate::say::{assert_says, has, says};
use crate::settings::{open, search, tall};

const COMMIT: &str = "0123456789ab";
const READING: &str = "Reading the version";
const NOT_READ: &str = "The version could not be read.";

/// A page that keeps nothing, whose browser lacks nothing of what a page can have.
fn page() -> Rig {
    Rig::over(PlatformKind::Web, None)
}

/// The next command is not started.
fn next_fails(rig: &Rig) {
    let error = Error::new(Category::Cancelled, error_code!("test.not_started"));
    rig.spawner.faults().fail_next(FakeSpawner::SPAWN, error);
}

#[test]
fn on_the_web_about_says_where_the_file_of_licenses_is() {
    covers!(UI: "UX-166");
    // A page installs nothing: the file is among the downloads of a release.
    let downloads = "which comes with it among the downloads of each FireCraft release.";
    let installed = "installed with the app.";
    for (rig, says_so, not) in [
        (page(), downloads, installed),
        (Rig::open(), installed, downloads),
    ] {
        let mut stage = open(&rig, tall(), "About");
        assert_says(&mut stage, "THIRD-PARTY-LICENSES.txt");
        assert_says(&mut stage, says_so);
        assert!(!says(&mut stage, not), "{not}");
    }
}

#[test]
fn about_says_that_it_reads_until_the_engine_has_answered() {
    covers!(UI: "UX-160");
    let rig = Rig::open();
    let mut stage = rig.mount(tall());
    // The engine has not had its turn.
    stage.click_on("Button", "Menu");
    stage.click_on("MenuItem", "About FireCraft");
    let reading = stage.node("Status", READING);
    assert!(reading.busy);
    assert!(!says(&mut stage, COMMIT));
    // The rest of About is there.
    assert!(has(&mut stage, "Button", "MIT license"));
    rig.settle(&mut stage);
    assert!(!says(&mut stage, READING));
    assert_says(&mut stage, COMMIT);
}

/// What failed is shown with its category, its message and what to do, and its code after them and
/// not in them. The diagnostics count it by its category and its code.
#[test]
fn about_shows_an_error_with_what_to_do_and_reads_again_when_asked() {
    covers!(UI: "UX-160", "ARC-050", "ARC-082");
    let rig = Rig::open();
    let mut stage = rig.mount(tall());
    rig.click(&mut stage, "Button", "Menu");
    next_fails(&rig);
    rig.click(&mut stage, "MenuItem", "About FireCraft");
    let tree = stage.tree();
    let alert = tree
        .nodes
        .iter()
        .find(|node| node.name.contains(NOT_READ))
        .expect("the error is shown")
        .name
        .clone();
    // What failed, what to do, and the code to tell to others.
    assert!(alert.starts_with("Internal error"), "{alert}");
    assert!(alert.contains("Restart FireCraft."), "{alert}");
    assert!(alert.ends_with("command.abandoned"), "{alert}");
    assert!(!says(&mut stage, COMMIT));
    // The rest of About is there.
    assert!(has(&mut stage, "Button", "MIT license"));
    assert_says(&mut stage, "trademark");
    rig.click(&mut stage, "Button", "Copy diagnostics");
    let copied = stage.clipboard().expect("something was copied");
    assert!(
        copied.contains("- Internal error: 1, code command.abandoned"),
        "{copied}"
    );
    assert!(!copied.contains(NOT_READ), "{copied}");
    rig.click(&mut stage, "Button", "Try again");
    assert!(!says(&mut stage, NOT_READ));
    assert_says(&mut stage, COMMIT);
}

/// Opening About again reads again what could not be read, from Home and where it is open.
#[test]
fn about_that_is_opened_again_reads_again_what_failed() {
    covers!(UI: "UX-160", "UX-166");
    for from_home in [true, false] {
        let rig = Rig::open();
        let mut stage = rig.mount(tall());
        rig.click(&mut stage, "Button", "Menu");
        next_fails(&rig);
        rig.click(&mut stage, "MenuItem", "About FireCraft");
        assert_says(&mut stage, NOT_READ);
        if from_home {
            rig.click(&mut stage, "Button", "Home");
        }
        rig.click(&mut stage, "Button", "Menu");
        rig.click(&mut stage, "MenuItem", "About FireCraft");
        assert!(!says(&mut stage, NOT_READ), "{from_home}");
        assert_says(&mut stage, COMMIT);
    }
}

#[test]
fn about_lists_what_the_platform_cannot_do_and_why() {
    covers!(UI: "ARC-022", "PRD-003");
    let mut stage = open(&page(), tall(), "About");
    assert!(has(&mut stage, "Heading", "What is missing here"));
    for line in [
        "Running programs: a web page cannot start programs on your computer.",
        "Accepting connections from other programs: a web page cannot accept connections from \
         other programs.",
    ] {
        assert_says(&mut stage, line);
    }
    assert!(!says(&mut stage, "Network requests: "), "it works");
    let nothing = "Everything FireCraft does so far works on this platform.";
    assert!(!says(&mut stage, nothing));
    let mut stage = open(&Rig::open(), tall(), "About");
    assert_says(&mut stage, nothing);
    // A desktop can lack something too.
    let mut rig = Rig::open();
    let code = reasons::NOT_BUILT_YET;
    rig.capabilities = (rig.capabilities.clone()).with(
        PortKind::HttpClient,
        Some(operations::REDIRECT_TARGET),
        Support::Unsupported(code),
    );
    let mut stage = open(&rig, tall(), "About");
    assert_says(
        &mut stage,
        "Checking where a redirect leads before following it: this version of FireCraft does not \
         have it yet.",
    );
    assert!(!says(&mut stage, nothing));
}

/// The text in `text` that did not go through the translation layer, in the pseudo-language, which
/// accents every letter it can: a code, or three plain letters in a row.
fn untranslated(text: &str) -> bool {
    let plain = |run: &[char]| run.iter().all(char::is_ascii_alphabetic);
    let letters: Vec<char> = text.chars().collect();
    text.contains('_') || letters.windows(3).any(plain)
}

/// Every report that an adapter can make: each port, and each operation told apart, absent for
/// each reason.
#[test]
fn every_line_an_adapter_can_report_is_in_words_in_any_language() {
    covers!(UI: "ARC-022", "ARC-070");
    let pseudo = firecraft_i18n::language("en-XA").expect("the feature `pseudo` is on");
    let all_absent = |code: ErrorCode| {
        let absent = Support::Unsupported(code);
        let ports = PortKind::ALL.into_iter().map(|port| (port, None));
        let parts = operations::ALL.map(|(port, operation)| (port, Some(operation)));
        ports
            .chain(parts)
            .fold(CapabilityReport::new(), |report, (port, operation)| {
                report.with(port, operation, absent)
            })
    };
    let mut rig = page();
    for code in reasons::ALL {
        rig.capabilities = all_absent(code);
        let mut stage = open(&rig, tall(), "About");
        firecraft_i18n::with_language(pseudo, || {
            // The view is drawn again in the other language.
            stage.change(|_, _, cx| cx.notify());
            let why = reason_text(code);
            let tree = stage.tree();
            let lines: Vec<&str> = tree
                .nodes
                .iter()
                .map(|node| node.name.as_str())
                .filter(|name| name.contains(&why))
                .collect();
            let expected = PortKind::ALL.len().saturating_add(operations::ALL.len());
            // What the page says of its own data gives the reason too.
            assert!(lines.len() >= expected, "{code}: {lines:#?}");
            let left: Vec<&&str> = lines.iter().filter(|line| untranslated(line)).collect();
            assert!(left.is_empty(), "{code}: {left:#?}");
        });
    }
    // The check itself finds a code and a word.
    assert!(untranslated("Ñéţŵöŕķ (redirect_target)") && untranslated("Ñéţŵöŕķ was"));
    assert!(!untranslated("[Ñéţŵöŕķ ŕéqûéšţš]"));
}

#[test]
fn on_the_web_settings_say_why_emulators_are_not_looked_for_at_start() {
    covers!(UI: "PRD-003");
    let name = "Find emulators at start";
    let why = "Find emulators at start is not available: a browser may ask you for permission \
               before a web page reaches this computer, so the web app looks for emulators only \
               when you ask.";
    let mut stage = open(&page(), tall(), "Behavior");
    assert_says(&mut stage, why);
    assert!(!has(&mut stage, "Switch", name));
    assert!(!has(
        &mut stage,
        "Button",
        "Reset finding emulators at start"
    ));
    // The search finds the sentence where it finds the setting.
    let rig = page();
    let mut stage = open(&rig, tall(), "Appearance");
    search(&rig, &mut stage, "emulators at start");
    assert_says(&mut stage, why);
    let mut stage = open(&Rig::open(), tall(), "Behavior");
    assert!(has(&mut stage, "Switch", name));
    assert!(!says(&mut stage, why));
    // Nor does the palette offer there what the settings do not have.
    for (rig, there) in [(page(), false), (Rig::open(), true)] {
        let mut stage = rig.mount(tall());
        for (words, found) in [("Emulator Hub port", true), (name, there)] {
            rig.press(&mut stage, "secondary-k");
            stage.enter(words);
            rig.settle(&mut stage);
            assert_eq!(has(&mut stage, "ListBoxOption", words), found, "{words}");
            rig.press(&mut stage, "escape");
        }
    }
}

// ----- what follows the system -------------------------------------------------------------------

/// The motion in force: whether transitions are left out.
fn is_still(stage: &mut Stage<AppView>) -> bool {
    stage.change(|_, _, cx| cx.reduce_motion())
}

#[test]
fn motion_follows_the_system_until_one_is_chosen() {
    covers!(UI: "UX-125", "UX-164");
    for (system, followed) in [
        (Some(Motion::Reduced), true),
        (Some(Motion::Full), false),
        // Where the system's setting cannot be read, transitions run, and Appearance says so.
        (None, false),
    ] {
        let mut rig = Rig::open();
        rig.system.motion = system;
        let mut stage = open(&rig, tall(), "Appearance");
        assert_eq!(is_still(&mut stage), followed, "{system:?}");
        assert_eq!(says(&mut stage, &motion_unread()), system.is_none());
        for (choice, still) in [
            ("Full", false),
            ("Reduced", true),
            ("Follow the system", followed),
        ] {
            rig.click(&mut stage, "RadioButton", choice);
            assert_eq!(is_still(&mut stage), still, "{choice}, {system:?}");
            // Nor does a change of the system's undo a choice.
            for now in [Motion::Reduced, Motion::Full] {
                let system = System {
                    motion: Some(now),
                    ..System::default()
                };
                stage.change(|view, _, cx| view.set_system(system, cx));
                let expected = match choice {
                    "Follow the system" => now == Motion::Reduced,
                    _ => still,
                };
                assert_eq!(is_still(&mut stage), expected, "{choice}, now {now:?}");
            }
            let system = rig.system;
            stage.change(|view, _, cx| view.set_system(system, cx));
        }
        // The search finds the sentence with the setting.
        search(&rig, &mut stage, "motion");
        assert_eq!(says(&mut stage, &motion_unread()), system.is_none());
    }
}

/// A finger in place of the pointer, while the application runs: what it touches grows.
#[test]
fn a_change_of_the_pointer_takes_effect_while_the_application_runs() {
    covers!(UI: "UX-044");
    let rig = Rig::open();
    let mut stage = rig.mount(first());
    let height = |stage: &mut Stage<AppView>| stage.node("Button", "Menu").height();
    let fine = height(&mut stage);
    assert!(fine < 40.0, "{fine}");
    for (pointer, is_large) in [(Pointer::Coarse, true), (Pointer::Fine, false)] {
        let system = System {
            pointer,
            ..rig.system
        };
        stage.change(|view, _, cx| view.set_system(system, cx));
        assert_eq!(stage.change(|_, _, cx| Theme::of(cx).pointer), pointer);
        let now = height(&mut stage);
        assert_eq!(now >= 43.9, is_large, "{pointer:?}: {now}");
    }
}

/// The days of the usage history are those of the time zone in which times are shown.
#[test]
fn a_change_of_the_time_zone_tells_the_engine_how_the_system_shows_times() {
    covers!(UI: "ARC-072", "PRD-051");
    let rig = Rig::open();
    // It is midnight in UTC, and still the day before here.
    rig.time_format.set(Some(-300), None);
    let today = |rig: &Rig| {
        let params = GetParams {
            period: Period::Today,
            connection: None,
            day: None,
        };
        rig.call::<Get>(params).unwrap().to
    };
    let mut stage = open(&rig, tall(), "Appearance");
    let zone = firecraft_ui_core::dates::zone(Some(-300));
    let now = format!("Your system reports the time zone {zone} now.");
    assert_says(&mut stage, &now);
    assert_eq!(today(&rig), "2025-12-19", "nothing was told yet");
    rig.click(&mut stage, "RadioButton", "UTC");
    assert_eq!(today(&rig), "2025-12-19");
    rig.click(&mut stage, "RadioButton", "Your system's time zone");
    assert_eq!(today(&rig), "2025-12-18");
}

/// An answer of the engine is drawn without anything the user does, and then the window rests.
#[test]
fn an_answer_of_the_engine_is_drawn_by_itself_and_then_the_window_rests() {
    covers!("ARC-043");
    let rig = Rig::open();
    let mut stage = rig.mount(tall());
    stage.click_on("Button", "Menu");
    stage.click_on("MenuItem", "About FireCraft");
    assert_says(&mut stage, READING);
    let second = std::time::Duration::from_secs(1);
    // Nothing is drawn while the engine has not answered.
    stage.wait(second);
    assert_eq!(stage.wait(second), 0);
    let before = stage.drawn();
    assert!(rig.spawner.run_until_stalled() > 0);
    assert!(stage.wait(second) > 0, "the answer is not drawn");
    assert!(stage.drawn() > before);
    assert_says(&mut stage, COMMIT);
    stage.wait(second);
    assert_eq!(stage.wait(second), 0, "it goes on drawing");
}
