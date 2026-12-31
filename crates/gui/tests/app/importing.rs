//! A settings file from somewhere else: what is shown before anything is chosen, a name that would
//! mislead, and what a connection that it brings asks for on this device.

use firecraft_engine::Caller;
use firecraft_engine::commands::settings::{Set, SetParams};
use firecraft_engine::connections::view::{ConnectionState, CredentialNeed};
use firecraft_gui::app::AppView;
use firecraft_ports::fakes::FakeFileSource;
use firecraft_ports::{PlatformKind, Table};
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use serde_json::{Value, json};

use crate::rig::{Rig, Saved, window};
use crate::say::{assert_says, enabled, everything, has, says};

/// A window tall enough to show the whole dialog.
fn tall(width: f32) -> Setup {
    window(width, 4_000.0)
}

fn open(rig: &Rig, setup: Setup) -> Stage<AppView> {
    let mut stage = rig.mount(setup);
    rig.press(&mut stage, "secondary-,");
    rig.click(&mut stage, "Button", "Data");
    stage
}

fn import(rig: &Rig, stage: &mut Stage<AppView>, name: &str, contents: &str) {
    let file = FakeFileSource::new(name, contents.as_bytes().to_vec());
    rig.picker.choose_files(vec![file]);
    rig.click(stage, "Button", "Import settings");
}

/// A settings file with the connection `Imported` of `method`, and `more` of its members.
fn file_of(method: &str, environment: &str, more: &Value) -> String {
    let mut one = json!({
        "id": "5a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d",
        "name": "Imported",
        "projectId": "demo-project",
        "method": method,
        "environment": environment,
        "quotaProject": {"kind": "connectionProject"},
        "defaultDatabase": "(default)",
        "requestConcurrency": 8,
    });
    let all = one.as_object_mut().unwrap();
    all.extend(more.as_object().unwrap().clone());
    json!({"firecraft": "settings", "formatVersion": 1, "connections": [one]}).to_string()
}

/// Home, with the connection of `file` on a device where nothing was saved.
fn imported(file: &str) -> (Rig, Stage<AppView>) {
    let rig = Rig::open();
    let mut stage = open(&rig, tall(1_280.0));
    import(&rig, &mut stage, "laptop.json", file);
    rig.click(&mut stage, "RadioButton", "Add");
    rig.click(&mut stage, "Button", "Import 1 change");
    rig.click(&mut stage, "Button", "Show projects");
    assert_eq!(rig.connections().len(), 1);
    (rig, stage)
}

/// Why a connection cannot be replaced is said with its choices, and the others are there.
#[test]
fn a_replace_that_cannot_be_made_says_why_and_is_not_offered() {
    covers!(UI: "LOC-041", "LOC-023");
    let (rig, stage) = imported(&file_of("gcloud", "staging", &json!({})));
    drop(stage);
    let pointer = b"_meta/g1/current/known_names".to_vec();
    rig.saved
        .kv
        .tamper(Table::new("records"), pointer, vec![1, 2, 3]);
    let rig = Rig::over(PlatformKind::Desktop, Some(&rig.saved.after_restart()));
    for (project, said) in [("demo-project", false), ("demo-other", true)] {
        let mut stage = open(&rig, tall(1_280.0));
        let file = file_of("gcloud", "staging", &json!({"projectId": project}));
        import(&rig, &mut stage, "laptop.json", &file);
        assert!(has(&mut stage, "RadioButton", "Skip"));
        assert_eq!(has(&mut stage, "RadioButton", "Replace"), !said);
        let why = "It cannot replace the saved connection";
        assert_eq!(says(&mut stage, why), said, "{project}");
        assert_eq!(
            says(&mut stage, "removed then, as it is stored: Known names."),
            said
        );
    }
}

/// What the menu of the connection offers.
fn offered(rig: &Rig, stage: &mut Stage<AppView>) -> Vec<String> {
    rig.click(stage, "Button", "Actions for Imported");
    let tree = stage.tree();
    tree.all("MenuItem").map(|node| node.name.clone()).collect()
}

fn needs(rig: &Rig) -> bool {
    let state = rig.connections().remove(0).state;
    matches!(state, ConnectionState::CredentialNeeded { .. })
}

#[test]
fn an_import_shows_the_emulators_of_a_connection_before_anything_is_chosen() {
    covers!(UI: "CON-035");
    covers!("SEC-065");
    let here = "http://127.0.0.1:8080";
    let elsewhere = "http://192.168.1.20:8080";
    let warned = format!("Not encrypted: requests to {elsewhere} travel over the network in clear");
    let file = file_of(
        "emulator",
        "local",
        &json!({"emulators": [
            {"service": "firestore", "address": elsewhere},
            {"service": "authentication", "address": here.replace("8080", "9099")},
        ]}),
    );
    for width in [360.0, 1_280.0] {
        let rig = Rig::open();
        let mut stage = open(&rig, tall(width));
        import(&rig, &mut stage, "desktop.json", &file);
        assert!(has(&mut stage, "RadioGroup", "What to do with Imported"));
        assert!(!enabled(&mut stage, "Import 0 changes"));
        assert_says(&mut stage, elsewhere);
        assert_says(&mut stage, "http://127.0.0.1:9099");
        assert_says(&mut stage, &warned);
        // Only the one that is on another computer is warned of.
        assert!(!says(&mut stage, "requests to http://127.0.0.1"));
        assert!(rig.connections().is_empty());
        assert!(
            rig.network
                .sent()
                .iter()
                .all(|sent| !sent.contains("192.168"))
        );

        // A page cannot reach it, so it is left out, and nothing warns of what is not added.
        let web = Rig::over(PlatformKind::Web, Some(&Saved::new()));
        let mut stage = open(&web, tall(width));
        import(&web, &mut stage, "desktop.json", &file);
        assert_says(&mut stage, elsewhere);
        assert_says(
            &mut stage,
            "which a web page cannot reach, so it is left out",
        );
        assert!(!says(&mut stage, &warned));
        assert!(!has(&mut stage, "RadioGroup", "What to do with Imported"));
    }
}

#[test]
fn the_name_of_an_imported_file_is_cleaned_and_cut_wherever_it_is_said() {
    covers!(UI: "SEC-128");
    let hostile = format!("invoice\u{202E}nosj.exe{}", "x".repeat(300));
    let mut shown: String = hostile.replace('\u{202E}', "\u{25A1}");
    shown.truncate(shown.char_indices().nth(80).unwrap().0);
    shown.push('\u{2026}');
    let is_clean = |stage: &mut Stage<AppView>| {
        let said = everything(stage);
        !said.contains('\u{202E}') && !said.contains("202e") && !said.contains(&"x".repeat(100))
    };
    let rig = Rig::open();
    let mut stage = open(&rig, tall(1_280.0));
    let settings = json!({
        "firecraft": "settings", "formatVersion": 1, "settings": {"appearance.theme": "dark"},
    });
    import(&rig, &mut stage, &hostile, &settings.to_string());
    let title = format!("Import settings from {shown}?");
    assert!(
        has(&mut stage, "Dialog", &title),
        "{}",
        everything(&mut stage)
    );
    assert!(is_clean(&mut stage));
    rig.click(&mut stage, "Button", "Import 1 change");
    assert_says(&mut stage, &format!("1 setting imported from {shown}."));
    assert!(is_clean(&mut stage));
    // A file that is refused is named in the same way.
    import(&rig, &mut stage, &hostile, "{");
    assert_says(&mut stage, &format!("{shown} was not imported"));
    assert!(is_clean(&mut stage));
}

#[test]
fn a_refused_import_is_in_the_diagnostics_by_its_code_and_not_by_the_file() {
    covers!(UI: "ARC-050");
    let rig = Rig::open();
    let mut stage = open(&rig, tall(1_280.0));
    import(&rig, &mut stage, "broken.json", "{\"firecraft\": ");
    assert_says(&mut stage, "broken.json was not imported: it is not JSON.");
    rig.click(&mut stage, "Button", "About");
    rig.click(&mut stage, "Button", "Copy diagnostics");
    let copied = stage.clipboard().expect("something was copied");
    assert!(copied.contains("settings.file.not_json"), "{copied}");
    assert!(!copied.contains("broken.json"), "{copied}");
}

#[test]
fn an_import_of_values_that_changed_meanwhile_imports_nothing() {
    covers!(UI: "SEC-131");
    const KEY: &str = "retention.activity_days";
    let rig = Rig::open();
    let mut stage = open(&rig, tall(1_280.0));
    let file = json!({"firecraft": "settings", "formatVersion": 1, "settings": {KEY: 1}});
    import(&rig, &mut stage, "laptop.json", &file.to_string());
    assert_says(&mut stage, "Days the activity log is kept: 30 to 1");
    let apply = "Apply this change to Days the activity log is kept";
    rig.click(&mut stage, "CheckBox", apply);
    let params = SetParams {
        key: KEY.to_owned(),
        value: 90.into(),
    };
    let engine = rig.engine.by(Caller::Cli);
    let running = engine.call_confirming::<Set>(params, vec![KEY.to_owned()]);
    rig.spawner.run_until_stalled();
    drop(running);
    stage.click_on("Button", "Import 1 change");
    rig.settle(&mut stage);
    assert_says(&mut stage, "laptop.json was not imported");
    assert_says(&mut stage, "Nothing was changed; import it again");
    assert_eq!(rig.setting(KEY), 90);
}

#[test]
fn an_imported_connection_asks_for_what_its_method_needs_on_this_device() {
    covers!(UI: "LOC-041");
    covers!("CON-028");
    let someone = json!({"principal": "someone@example.com"});
    for (method, more, said, offer, next) in [
        (
            "gcloud",
            &someone,
            "The Google Cloud CLI it runs is not confirmed on this device",
            "Confirm the location",
            "Google Cloud CLI for Imported",
        ),
        (
            "pastedToken",
            &json!({}),
            "Paste the token again",
            "Paste token",
            "Access token",
        ),
        (
            "googleSignIn",
            &someone,
            "Its Google sign-in is not on this device",
            "Sign in",
            "Sign in with a Google account",
        ),
    ] {
        let (rig, mut stage) = imported(&file_of(method, "development", more));
        assert!(needs(&rig), "{method}");
        let row = "Imported, project demo-project, Development, Credential needed";
        rig.click(&mut stage, "Button", row);
        assert_says(&mut stage, said);
        rig.click(&mut stage, "Button", "Home");
        let offers = offered(&rig, &mut stage);
        assert!(offers.iter().any(|it| it == offer), "{method}: {offers:?}");
        assert!(
            !offers.iter().any(|it| it == "Replace credential"),
            "{method}: {offers:?}"
        );
        assert!(rig.process.runs().is_empty(), "nothing runs unasked");
        rig.click(&mut stage, "MenuItem", offer);
        assert!(stage.tree().all("Dialog").next().is_some(), "{method}");
        assert_says(&mut stage, next);
        if method == "googleSignIn" {
            rig.click(&mut stage, "Button", next);
            assert_says(&mut stage, "Choose the client file");
        }
        assert!(rig.process.runs().is_empty(), "nothing runs unasked");
    }
}

#[test]
fn an_imported_connection_to_emulators_asks_for_no_credential() {
    covers!(UI: "LOC-041");
    let emulators = json!([{"service": "firestore", "address": "http://127.0.0.1:8080"}]);
    let file = file_of("emulator", "local", &json!({"emulators": emulators}));
    let (rig, mut stage) = imported(&file);
    assert!(!needs(&rig));
    assert!(!says(&mut stage, "Credential needed"));
    let offers = offered(&rig, &mut stage);
    for credential in [
        "Replace credential",
        "Paste token",
        "Sign in",
        "Confirm the location",
        "Confirm the location again",
    ] {
        assert!(!offers.iter().any(|it| it == credential), "{offers:?}");
    }
    assert!(
        offers.iter().any(|it| it == "Test connection"),
        "{offers:?}"
    );
}

#[test]
fn an_import_is_gone_through_with_the_keyboard_and_escape_imports_nothing() {
    covers!(UI: "LOC-040", "PRD-010");
    let key = json!({"principal": "fc-test@demo-project.iam.gserviceaccount.com"});
    let file = file_of("serviceAccountKey", "production", &key);
    let rig = Rig::open();
    let mut stage = open(&rig, tall(1_280.0));
    import(&rig, &mut stage, "laptop.json", &file);
    rig.click(&mut stage, "RadioButton", "Add");
    rig.press(&mut stage, "escape");
    assert!(stage.tree().all("Dialog").next().is_none());
    assert!(rig.connections().is_empty());
    assert_eq!(stage.tree().focused().unwrap().name, "Import settings");

    let to = |stage: &mut Stage<AppView>, role: &str, name: &str| {
        for _ in 0..40 {
            let tree = stage.tree();
            if tree
                .focused()
                .is_some_and(|it| it.role == role && it.name == name)
            {
                return;
            }
            stage.press("tab");
        }
        panic!("{role} {name} is not reached");
    };
    let again = |stage: &mut Stage<AppView>| {
        let source = FakeFileSource::new("laptop.json", file.as_bytes().to_vec());
        rig.picker.choose_files(vec![source]);
        rig.press(stage, "enter");
        assert!(stage.tree().all("Dialog").next().is_some());
        assert_eq!(stage.tree().focused().unwrap().name, "Cancel");
    };
    // Nothing is chosen for the user, and Enter alone is a no.
    again(&mut stage);
    rig.press(&mut stage, "enter");
    assert!(stage.tree().all("Dialog").next().is_none());
    assert!(rig.connections().is_empty());
    // A quick second Enter would do nothing.
    stage.advance(std::time::Duration::from_millis(600));
    again(&mut stage);
    for _ in 0..40 {
        let tree = stage.tree();
        if tree.focused().is_some_and(|it| it.role == "RadioButton") {
            break;
        }
        stage.press("tab");
    }
    to_choice(&mut stage, "Add");
    to(&mut stage, "Button", "Import 1 change");
    rig.press(&mut stage, "enter");
    assert_eq!(rig.connections().len(), 1);
    let state = rig.connections().remove(0).state;
    let missing = ConnectionState::CredentialNeeded {
        reason: CredentialNeed::Missing,
    };
    assert_eq!(state, missing);
}

/// Chooses `name` in the radio group that has the focus, with the arrows and the space bar.
fn to_choice(stage: &mut Stage<AppView>, name: &str) {
    for _ in 0..6 {
        let tree = stage.tree();
        let at = tree.focused().expect("nothing has the focus");
        assert_eq!(at.role, "RadioButton", "{at}");
        if at.name == name {
            stage.press("space");
            let chosen = stage.tree().focused().unwrap().toggled.clone();
            assert_eq!(chosen.as_deref(), Some("True"));
            return;
        }
        stage.press("down");
    }
    panic!("{name} is not reached");
}

/// The settings of a connection whose default database came with a space before it send only what
/// the user changed.
#[test]
fn a_name_is_saved_beside_a_default_database_that_came_with_a_space() {
    covers!(UI: "CON-060", "SEC-128");
    let more = json!({ "defaultDatabase": " Orders" });
    let (rig, mut stage) = imported(&file_of("gcloud", "development", &more));
    rig.click(&mut stage, "Button", "Home");
    rig.click(&mut stage, "Button", "Actions for Imported");
    rig.click(&mut stage, "MenuItem", "Settings");
    let field = stage.tree().get("TextInput", "Name").clone();
    stage.click(&field);
    stage.press("ctrl-a");
    stage.enter("Renamed");
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Save");
    assert_says(&mut stage, "The settings of Renamed were saved.");
    assert_eq!(rig.connections()[0].name, "Renamed");
    assert_eq!(rig.connections()[0].default_database, "Orders");
}
