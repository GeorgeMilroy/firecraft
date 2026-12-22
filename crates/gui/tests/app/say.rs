//! What a test reads of a window as a screen reader does, and how it types.

use firecraft_gui::app::AppView;
use firecraft_testkit::gui::Stage;

use crate::rig::Rig;

/// Whether anything on the screen says `text`, in part.
pub fn says(stage: &mut Stage<AppView>, text: &str) -> bool {
    stage.tree().nodes.iter().any(|node| {
        [&node.name, &node.value, &node.description]
            .iter()
            .any(|said| said.contains(text))
    })
}

#[track_caller]
pub fn assert_says(stage: &mut Stage<AppView>, text: &str) {
    if !says(stage, text) {
        let all: Vec<String> = stage
            .tree()
            .nodes
            .iter()
            .map(|node| node.name.clone())
            .filter(|name| !name.is_empty())
            .collect();
        panic!("nothing says {text:?} in {all:#?}");
    }
}

/// Everything the accessibility tree holds, as text.
pub fn everything(stage: &mut Stage<AppView>) -> String {
    format!("{:?}", stage.tree().nodes)
}

pub fn has(stage: &mut Stage<AppView>, role: &str, name: &str) -> bool {
    stage.tree().find(role, name).is_some()
}

pub fn enabled(stage: &mut Stage<AppView>, button: &str) -> bool {
    !stage.node("Button", button).disabled
}

/// Types `text` into the field `label`, of whatever kind it is, in place of what it held.
#[track_caller]
pub fn fill(rig: &Rig, stage: &mut Stage<AppView>, label: &str, text: &str) {
    let tree = stage.tree();
    let field = tree
        .nodes
        .iter()
        .find(|node| node.name == label && node.role.ends_with("Input"))
        .unwrap_or_else(|| panic!("no field {label}"));
    stage.click(field);
    stage.press("secondary-a");
    stage.press("backspace");
    stage.enter(text);
    rig.settle(stage);
}
