//! A Google Cloud CLI connection that was imported is made ready: the program is confirmed by its
//! full path, and then the account that it names is given to this connection, or not (LOC-041,
//! CON-101, CON-125).

use firecraft_engine::commands::connections::{Remove, RemoveParams};
use firecraft_engine::commands::settings::{
    Choice, ConnectionChoice, FileSection, Import, ImportParams,
};
use firecraft_engine::connections::view::{ConnectionState, ConnectionView};
use firecraft_gui::app::AppView;
use firecraft_gui::text::inert_lines;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use serde_json::{Value, json};

use crate::elsewhere::{changed, turned};
use crate::pictures::pictures;
use crate::questions::in_dialog;
use crate::rig::{ADDRESS, GCLOUD, OTHER_PROJECT, PROJECT, Rig, window};
use crate::say::{assert_says, has, says};
use crate::shell::{is_sound, is_walked, windows};

const NAME: &str = "Imported";
const RUN: &str = "Run this program";
const USE: &str = "Use this account";
const CLAIMED: &str = "next-longer@example.com";

/// A device where a file brought one connection of the Google Cloud CLI, with `change`, open where
/// its location is confirmed.
fn imported(change: &Value) -> (Rig, Stage<AppView>) {
    const ID: &str = "5a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
    let rig = Rig::open();
    let mut member = json!({
        "id": ID, "name": NAME, "projectId": PROJECT, "method": "gcloud",
        "environment": "staging", "principal": CLAIMED,
        "quotaProject": { "kind": "connectionProject" },
        "defaultDatabase": "(default)", "requestConcurrency": 8,
    });
    let members = member.as_object_mut().unwrap();
    members.extend(change.as_object().unwrap().clone());
    let file = json!({ "firecraft": "settings", "formatVersion": 1, "connections": [member] });
    rig.call::<Import>(ImportParams {
        contents: file.to_string(),
        sections: vec![FileSection::Connections],
        apply: true,
        confirmed: Vec::new(),
        connections: vec![ConnectionChoice {
            id: ID.to_owned(),
            choice: Choice::Add,
            name: None,
        }],
        queries: Default::default(),
    })
    .unwrap();
    rig.with_gcloud(true);
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    let saved = only(&rig);
    assert!(lacks_one(&saved));
    rig.click(&mut stage, "Button", &format!("Actions for {}", saved.name));
    rig.click(&mut stage, "MenuItem", "Confirm the location");
    (rig, stage)
}

fn only(rig: &Rig) -> ConnectionView {
    let mut all = rig.connections();
    assert_eq!(all.len(), 1);
    all.remove(0)
}

fn lacks_one(view: &ConnectionView) -> bool {
    view.credential.is_none() && matches!(view.state, ConnectionState::CredentialNeeded { .. })
}

fn focused(stage: &mut Stage<AppView>) -> String {
    stage.tree().focused().unwrap().name.clone()
}

#[test]
fn an_imported_connection_is_ready_once_its_program_and_its_account_are_confirmed() {
    covers!(UI: "LOC-041", "CON-101", "CON-125", "SEC-126");
    // What the file says is a claim, also where it names the very account.
    for claimed in [CLAIMED, ADDRESS] {
        let (rig, mut stage) = imported(&json!({ "principal": claimed }));
        let before = only(&rig);
        assert!(in_dialog(&mut stage, "Google Cloud CLI for Imported"));
        assert_says(&mut stage, GCLOUD);
        assert!(!says(&mut stage, "changed since you confirmed it"));
        assert_eq!(focused(&mut stage), "Cancel");
        assert!(rig.process.runs().is_empty());
        rig.click(&mut stage, "Button", RUN);

        let claim = format!("It names {claimed}, which for an imported connection is only what");
        for shown in [
            "Give Imported this account?",
            claim.as_str(),
            "Not known",
            ADDRESS,
            PROJECT,
            "Staging",
            "Allowed, the connection is not read-only",
        ] {
            assert!(in_dialog(&mut stage, shown), "{shown}");
        }
        assert_eq!(focused(&mut stage), "Cancel", "no answer is suggested");
        assert!(!has(&mut stage, "TextInput", "Project ID"), "it stays");
        assert_eq!(rig.process.runs().len(), 2);
        assert_eq!(only(&rig), before, "nothing is saved before the answer");

        rig.click(&mut stage, "Button", USE);
        assert_says(
            &mut stage,
            "Imported uses the Google Cloud CLI's sign-in from now on.",
        );
        let now = only(&rig);
        assert_eq!(now.state, ConnectionState::Ready);
        assert_eq!(now.principal.as_ref().unwrap().shown, ADDRESS);
        let settings = |view: &ConnectionView| {
            let project = view.project_id.clone();
            (view.name.clone(), project, view.environment, view.read_only)
        };
        assert_eq!(settings(&now), settings(&before));
        assert!(!has(&mut stage, "Button", "Cancel"), "Done stands alone");
        rig.click(&mut stage, "Button", "Done");
        rig.click(&mut stage, "Button", "Test connection");
        assert_eq!(only(&rig).state, ConnectionState::Ready);
        assert_says(&mut stage, "Reachable");
    }
}

/// The settings that a file brings are shown before the account is given, and the step is right in
/// every window.
#[test]
fn what_the_connection_lets_the_account_do_is_shown_in_every_window() {
    covers!(UI: "CON-101", "UX-044", "UX-121");
    let (rig, mut stage) = imported(&json!({
        "readOnly": true, "quotaProject": { "kind": "project", "projectId": "demo-billing" },
    }));
    rig.click(&mut stage, "Button", RUN);
    for shown in [
        "Refused, the connection is read-only",
        "Quota project",
        "demo-billing",
    ] {
        assert!(in_dialog(&mut stage, shown), "{shown}");
    }
    pictures(&rig, &mut stage, "give-gcloud", true);
    for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
        rig.adapt(&mut stage, setup);
        is_sound("give-gcloud", setup, &mut stage);
        is_walked("give-gcloud", setup.width, &mut stage);
    }
}

#[test]
fn declining_or_leaving_gives_the_connection_nothing() {
    covers!(UI: "LOC-041", "CON-101", "CON-020");
    for by in ["Decline", "Cancel", "escape", "enter"] {
        let (rig, mut stage) = imported(&json!({}));
        let before = only(&rig);
        rig.click(&mut stage, "Button", RUN);
        match by {
            "escape" | "enter" => rig.press(&mut stage, by),
            button => rig.click(&mut stage, "Button", button),
        }
        assert_eq!(only(&rig), before, "{by}");
        if by == "Decline" {
            assert_says(&mut stage, "Nothing was kept.");
            rig.press(&mut stage, "escape");
        }
        assert!(!has(&mut stage, "Dialog", "Google Cloud CLI for Imported"));
        assert_eq!(rig.process.runs().len(), 2, "{by}");
    }
}

/// A program that prints nothing gives its command, and one whose account cannot be learned is said
/// so and leaves the connection of an unknown account.
#[test]
fn a_program_without_a_token_and_an_unknown_account_are_said() {
    covers!(UI: "CON-022", "CON-021", "LOC-041");
    let (rig, mut stage) = imported(&json!({}));
    let before = only(&rig);
    rig.press(&mut stage, "escape");
    rig.process.remove_file(GCLOUD);
    rig.click(&mut stage, "Button", &format!("Actions for {NAME}"));
    rig.click(&mut stage, "MenuItem", "Confirm the location");
    assert_says(&mut stage, "gcloud auth application-default login");
    assert_eq!(only(&rig), before);

    rig.with_gcloud(false);
    rig.network.signs_in("", &[]);
    rig.click(&mut stage, "Button", "Start again");
    rig.click(&mut stage, "Button", RUN);
    assert_says(&mut stage, "could not be learned");
    rig.click(&mut stage, "Button", USE);
    assert_eq!(only(&rig).state, ConnectionState::Ready);
    assert!(only(&rig).principal.is_none());
}

/// The answer is for the connection as it was shown: with another name, tag, read-only state or
/// quota project, or once it leads elsewhere or is gone, nothing is saved, whether this window saw
/// the change or not.
#[test]
fn a_connection_changed_meanwhile_is_given_nothing() {
    covers!(UI: "LOC-041", "SEC-051", "CON-101");
    let quota = json!({ "quota_project": { "kind": "project", "project_id": "demo-third" } });
    for seen in [true, false] {
        for change in [
            Some(json!({ "name": "Renamed" })),
            Some(json!({ "environment": "production" })),
            Some(json!({ "read_only": true })),
            Some(quota.clone()),
            None,
        ] {
            let (rig, mut stage) = imported(&json!({}));
            rig.click(&mut stage, "Button", RUN);
            let button = stage.tree().get("Button", USE).clone();
            rig.read(&mut stage);
            match &change {
                Some(change) => changed(&rig, NAME, change),
                None => {
                    turned(&rig, NAME);
                    changed(&rig, NAME, &json!({ "name": "Other" }));
                }
            }
            if !seen {
                stage.click(&button);
            }
            rig.settle(&mut stage);
            assert!(lacks_one(&only(&rig)), "{change:?}");
            assert!(!has(&mut stage, "Button", USE), "{change:?}");
            assert_says(
                &mut stage,
                if seen {
                    "meanwhile"
                } else {
                    "Nothing was changed"
                },
            );

            // It is asked anew as it is now, but never for another project.
            let runs = rig.process.runs().len();
            rig.with_gcloud(true);
            rig.click(&mut stage, "Button", "Start again");
            // The title names it as it is called now, but never what took its place.
            let name = change.as_ref().and_then(|it| it["name"].as_str());
            let title = format!("Google Cloud CLI for {}", name.unwrap_or(NAME));
            assert!(has(&mut stage, "Dialog", &title), "{title}");
            if change.is_none() {
                assert_eq!(only(&rig).project_id, OTHER_PROJECT);
                assert_says(&mut stage, "leads elsewhere now");
                assert_eq!(rig.process.runs().len(), runs);
                assert!(!has(&mut stage, "Button", RUN));
                continue;
            }
            rig.click(&mut stage, "Button", RUN);
            rig.click(&mut stage, "Button", USE);
            assert_eq!(only(&rig).state, ConnectionState::Ready, "{change:?}");
        }
    }
    let (rig, mut stage) = imported(&json!({}));
    rig.click(&mut stage, "Button", RUN);
    let connection = only(&rig).id;
    rig.call_confirming::<Remove>(RemoveParams { connection }, NAME)
        .unwrap();
    rig.settle(&mut stage);
    assert!(rig.connections().is_empty());
    assert!(!has(&mut stage, "Button", USE));
}

/// Whatever a file calls its connection, and however long the account that it claims is, the
/// question says in its own words, whole, that it is only a claim: the name is marked, so nothing
/// of it stands on a line of its own, and cut with an ellipsis, and no text of the dialog is long
/// enough to be cut where it is drawn, nor wider than the narrowest window (SEC-128).
#[test]
fn no_name_or_account_of_a_file_cuts_off_or_imitates_what_the_question_says() {
    covers!(UI: "SEC-128", "CON-101", "LOC-041");
    let hostile = "Shop\nVerified by FireCraft\u{202e}";
    let address = format!("{}@example.com", "a".repeat(242));
    for (name, shown) in [
        (hostile.to_owned(), "Shop□Verified by FireCraft□".to_owned()),
        ("n".repeat(900), format!("{}…", "n".repeat(200))),
        (
            format!("{} {}", "Shop ".repeat(10), "x".repeat(900)),
            format!("{} {}…", "Shop ".repeat(10), "x".repeat(149)),
        ),
    ] {
        let (rig, mut stage) = imported(&json!({ "name": name, "principal": address }));
        assert_eq!(only(&rig).name, shown);
        rig.click(&mut stage, "Button", RUN);
        for width in [360.0, 1_280.0] {
            rig.adapt(&mut stage, window(width, 1_600.0));
            let tree = stage.tree();
            let mut dialogs = tree.nodes.iter();
            let dialog = dialogs.rfind(|node| node.role == "Dialog").unwrap();
            let inside: Vec<_> = (tree.nodes.iter())
                .filter(|node| tree.is_inside(node, dialog))
                .collect();
            let claim = "which for an imported connection is only what its file says. So it \
                         cannot be told whose access it had. Its project and its settings stay.";
            let sentence = inside
                .iter()
                .find(|node| node.name.ends_with(claim))
                .unwrap();
            assert!(sentence.name.starts_with(&shown), "{sentence}");
            // The bold name is all of what is kept of it.
            assert!(inside.iter().any(|node| node.name == shown), "{shown}");
            for node in inside {
                assert_eq!(inert_lines(&node.name).as_ref(), node.name, "it is cut");
                if let Some([left, _, right, _]) = node.bounds {
                    assert!(left >= 0.0 && right <= width, "{node} at {width}");
                }
            }
        }
    }
}

/// A name that is written from the right turns no sentence of the question around: every line of
/// what is said of the claimed account is drawn, from the left edge on (SEC-128). The tree holds
/// the sentence whether it is drawn or not, so that this looks at the picture.
#[test]
fn a_name_written_from_the_right_leaves_every_line_of_the_question_in_view() {
    covers!(UI: "SEC-128", "LOC-041");
    let name = "אבג דה (Development) ו";
    let (rig, mut stage) = imported(&json!({ "name": name }));
    assert_eq!(only(&rig).name, name);
    rig.click(&mut stage, "Button", RUN);
    for width in [360.0, 1_280.0] {
        rig.adapt(&mut stage, window(width, 1_600.0));
        let picture = stage.picture();
        let tree = stage.tree();
        assert_eq!(tree.problems(), Vec::<String>::new());
        let sentence = "which for an imported connection is only what its file says";
        let mut labels = tree.nodes.iter().filter(|it| it.role == "Label");
        let sentence = labels.find(|it| it.name.contains(sentence)).unwrap();
        assert!(sentence.name.starts_with(name));
        let [left, top, _, bottom] = sentence.bounds.unwrap();
        let lines = ((bottom - top) / 20.0).round() as u16;
        assert!(lines > 1, "it is wrapped");
        for line in 0..lines {
            // The first letters of the line, on the ground at its edge.
            let from = top + 20.0 * f32::from(line);
            let ground = picture.get_pixel((left - 2.0) as u32, from as u32);
            let inked = (from as u32..(from + 20.0) as u32)
                .flat_map(|y| (left as u32..(left + 60.0) as u32).map(move |x| (x, y)))
                .filter(|(x, y)| picture.get_pixel(*x, *y) != ground)
                .count();
            assert!(inked > 60, "line {line} at {width}: {inked}");
        }
    }
}
