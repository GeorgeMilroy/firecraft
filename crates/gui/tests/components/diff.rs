//! What a comparison tells of itself besides its differences (UX-114).

use firecraft_gui::components::diff::Differences;
use firecraft_model::firestore::{DatabaseName, Map, Value};
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use firecraft_ui_core::data_views::diff::diff_fields;

fn stage(before: Option<Map>, after: Option<Map>) -> Stage<Differences> {
    Setup::new(800.0, 400.0).mount(move |_, _| {
        let names = ["As it was read".into(), "Now".into()];
        let this = DatabaseName::new("demo-project", "(default)").unwrap();
        let diff = diff_fields(before.as_ref(), after.as_ref());
        Differences::new("users/ada", names, diff, this).whole(before, after)
    })
}

fn one() -> Map {
    let mut map = Map::new();
    map.insert(String::from("age"), Value::Integer(36));
    map
}

/// The role and the name of everything that says something of a version or of the whole.
fn said(stage: &mut Stage<Differences>) -> Vec<(String, String)> {
    let tree = stage.tree();
    let nodes = tree.nodes.iter();
    let of_it = nodes.filter(|node| {
        node.name.contains("there is no document") || node.name.contains("No field differs")
    });
    of_it
        .map(|node| (node.role.clone(), node.name.clone()))
        .collect()
}

#[test]
fn a_version_that_does_not_exist_is_said_not_to() {
    covers!(UI: "UX-114");
    let label = |text: &str| vec![(String::from("Label"), text.to_owned())];
    assert_eq!(
        said(&mut stage(None, Some(one()))),
        label("As it was read: there is no document.")
    );
    assert_eq!(
        said(&mut stage(Some(one()), None)),
        label("Now: there is no document.")
    );
    // One without a field that comes or goes is not like the one that is not there.
    assert_eq!(
        said(&mut stage(None, Some(Map::new()))),
        label("As it was read: there is no document.")
    );
    assert_eq!(
        said(&mut stage(Some(Map::new()), None)),
        label("Now: there is no document.")
    );
    // One without a field is there.
    let mut there = stage(Some(Map::new()), Some(one()));
    assert_eq!(said(&mut there), []);
}

#[test]
fn versions_that_are_alike_are_announced_to_be() {
    covers!(UI: "UX-114", "UX-127");
    let mut stage = stage(Some(one()), Some(one()));
    let same = (String::from("Status"), String::from("No field differs."));
    assert_eq!(said(&mut stage), [same]);
    let node = stage.node("Status", "No field differs.");
    assert_eq!(node.live.as_deref(), Some("Polite"));
}
