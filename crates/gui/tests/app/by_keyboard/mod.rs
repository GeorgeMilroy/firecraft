//! Every action of the interface, done with the keyboard alone (PRD-010).
//!
//! `ways` has a row for each action, which names the scene that does it. A scene is one window,
//! and its steps go to a control as a user does: with a shortcut, the palette, a menu, Tab and the
//! arrows. A step counts when the action was asked for and its effect is there, and after each key
//! the focus has to be on something and to be seen.

use std::collections::BTreeSet;

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Stage, Tree};

use self::ways::Way;
use crate::firestore::stocked;
use crate::pictures::first;
use crate::rig::Rig;
use crate::rig::parity::{Parity, commands_of, of_actions};
use crate::say::{has, says};

mod home;
mod tabs;
mod ways;

/// The most keys that lead to one control.
const MOST_KEYS: usize = 200;

fn is_dialog(node: &Node) -> bool {
    matches!(node.role.as_str(), "Dialog" | "AlertDialog")
}

/// What the focus is on: a name that is the same after another frame.
fn told(node: &Node) -> String {
    format!("{} {:?}", node.role, node.name)
}

struct Walk<'a> {
    rig: &'a Rig,
    stage: Stage<AppView>,
    scene: &'static str,
    done: BTreeSet<&'static str>,
    /// The step that is under way, and what was wrong in it and those before.
    step: String,
    faults: Vec<String>,
}

impl<'a> Walk<'a> {
    fn begin(rig: &'a Rig, scene: &'static str) -> Self {
        Self {
            rig,
            stage: rig.mount(first()),
            scene,
            done: BTreeSet::new(),
            step: String::from("the start"),
            faults: Vec::new(),
        }
    }

    /// That every row of the scene was done, and that nothing was wrong.
    fn end(self) {
        let mine = ways::rows().filter(|(_, way)| *way == Way::In(self.scene));
        let mine: BTreeSet<&str> = mine.map(|(variant, _)| variant).collect();
        assert_eq!(self.done, mine, "the steps and the rows of {}", self.scene);
        assert!(self.faults.is_empty(), "{:#?}", self.faults);
    }

    fn fault(&mut self, what: &str) {
        self.faults.push(format!("{}: {what}", self.step));
    }

    fn says(&mut self, text: &str) -> bool {
        says(&mut self.stage, text)
    }

    fn has(&mut self, role: &str, name: &str) -> bool {
        has(&mut self.stage, role, name)
    }

    // ----- the focus ------------------------------------------------------------------------

    fn focused(&mut self) -> Option<Node> {
        self.stage.tree().focused().cloned()
    }

    /// The focus is on something in the tree, and it can be seen there: with its ring, or as the
    /// current entry of an open list, whose ground says which it is.
    fn sees_the_focus(&mut self) {
        let tree = self.stage.tree();
        let (Some(owner), Some(now)) = (tree.focus_owner(), tree.focused()) else {
            self.fault("the focus is on nothing");
            return;
        };
        let role = now.role.as_str();
        if role.starts_with("MenuItem") || role == "ListBoxOption" || owner.role == "Menu" {
            if now.bounds.is_none_or(|it| !is_within(it)) {
                self.fault(&format!("{now} has the focus out of sight"));
            }
            return;
        }
        // After an action the focus may be on a place rather than on a control, from which Tab goes
        // on: a dialog, a pane or the workspace. That has no ring.
        if owner.id == now.id && matches!(role, "Main" | "Group" | "Dialog" | "AlertDialog") {
            return;
        }
        let rings = self.stage.rings();
        let around = |node: &Node| node.bounds.is_some_and(|at| is_around(&rings, at));
        if !around(now) && !around(owner) {
            self.fault(&format!("no ring is seen on {now}: {rings:?}"));
        }
    }

    // ----- the keys -------------------------------------------------------------------------

    /// Presses `keys`, lets the engine do what they ask for, and looks at the focus.
    fn press(&mut self, keys: &str) {
        self.rig.press(&mut self.stage, keys);
        self.sees_the_focus();
    }

    /// Types `text` in place of what the field in focus holds.
    fn types(&mut self, text: &str) {
        self.stage.press("secondary-a");
        self.stage.enter(text);
        self.rig.settle(&mut self.stage);
    }

    /// Goes on with `key` until the focus is on what `is` it.
    fn goes(&mut self, key: &str, what: &str, is: impl Fn(&Node) -> bool) {
        let mut met = Vec::new();
        for _ in 0..MOST_KEYS {
            if let Some(now) = self.focused() {
                if is(&now) {
                    self.sees_the_focus();
                    return;
                }
                met.push(told(&now));
            }
            self.stage.step(key);
        }
        met.truncate(60);
        panic!(
            "{}: {key} does not reach {what}: {met:#?}\n{:#?}",
            self.step, self.faults
        );
    }

    fn tab_to(&mut self, role: &str, name: &str) {
        self.goes("tab", name, |it| {
            it.role == role && it.name.starts_with(name)
        });
    }

    /// Goes to the button `name` and presses it. One in a dialog that destroys something takes no
    /// press at once.
    fn button(&mut self, name: &str) {
        self.tab_to("Button", name);
        self.rig.read(&mut self.stage);
        self.press("enter");
    }

    /// Chooses `entry` in the menu that `key` opens on what has the focus. On the way every entry
    /// is stood on: one that cannot be chosen says why (UX-083).
    fn menu(&mut self, key: &str, entry: &str) {
        self.press(key);
        let tree = self.stage.tree();
        let entries = tree.all("MenuItem").count();
        assert!(entries > 0, "{}: {key} opens no menu", self.step);
        for _ in 0..entries {
            if let Some(now) = self.focused()
                && now.disabled
                && now.description.trim().is_empty()
            {
                self.fault(&format!("{now} does not say why it cannot be chosen"));
            }
            self.stage.step("down");
        }
        self.goes("down", entry, |it| it.name == entry);
        self.press("enter");
    }

    /// Runs the command `title` from the palette.
    fn palette(&mut self, title: &str) {
        self.rig.press(&mut self.stage, "secondary-k");
        self.stage
            .enter(&format!(">{}", title.trim_end_matches('…')));
        self.rig.settle(&mut self.stage);
        let options: Vec<String> = {
            let tree = self.stage.tree();
            tree.all("ListBoxOption")
                .map(|it| it.name.clone())
                .collect()
        };
        let place = options.iter().position(|it| it.starts_with(title));
        let place =
            place.unwrap_or_else(|| panic!("{}: {title} is not offered: {options:#?}", self.step));
        for _ in 0..place {
            self.stage.step("down");
        }
        self.press("enter");
    }

    // ----- the steps ------------------------------------------------------------------------

    /// Does the action `variant` in this `way`. What `seen` looks for is not there before and is
    /// there after it, and one of the commands was sent that its row in the table of ARC-034 names,
    /// when it names any.
    fn does(
        &mut self,
        variant: &'static str,
        way: impl FnOnce(&mut Self),
        seen: impl Fn(&mut Self) -> bool,
    ) {
        self.step = variant.to_owned();
        assert!(!seen(self), "{variant}: it is there before it is done");
        let _ = self.rig.take_heard();
        way(self);
        let (asked, sent) = self.rig.take_heard();
        let of_it = asked
            .iter()
            .find(|action| ways::variants(action).contains(&variant));
        let Some(action) = of_it else {
            panic!("{variant} was not asked for, but {asked:?}");
        };
        if !matches!(of_actions(action), Parity::InterfaceOnly(_)) {
            let named = commands_of(action);
            if !named.is_empty() && !named.iter().any(|id| sent.contains(id)) {
                self.fault(&format!("sent {sent:?}, and nothing of {named:?}"));
            }
        }
        let is_there = seen(self);
        let faults = &self.faults;
        assert!(
            is_there,
            "{variant} was asked for, and nothing came of it\n{faults:#?}"
        );
        self.sees_the_focus();
        self.done.insert(variant);
    }

    /// The same for an action that asks something first. `opens` brings its dialog up, which takes
    /// the focus; Escape closes it and gives the focus back; then it is opened again and
    /// `answers`.
    fn asks(
        &mut self,
        variant: &'static str,
        opens: impl Fn(&mut Self),
        answers: impl FnOnce(&mut Self),
        seen: impl Fn(&mut Self) -> bool,
    ) {
        self.step = format!("{variant}, asked");
        let before = self.focused().map(|it| told(&it));
        opens(self);
        let tree = self.stage.tree();
        match (dialog(&tree), tree.focus_owner()) {
            (Some(dialog), Some(now)) if now.id == dialog.id || tree.is_inside(now, dialog) => {}
            (Some(dialog), _) => self.fault(&format!("the focus is not in {dialog}")),
            (None, _) => panic!("{variant} opens no dialog\n{:#?}", self.faults),
        }
        self.press("escape");
        let tree = self.stage.tree();
        if dialog(&tree).is_some() {
            self.fault("Escape does not close the dialog");
            self.press("escape");
        }
        let after = self.focused().map(|it| told(&it));
        if after != before {
            self.fault(&format!(
                "the focus was on {before:?} and came back to {after:?}"
            ));
        }
        self.does(
            variant,
            |walk| {
                opens(walk);
                answers(walk);
            },
            seen,
        );
    }
}

fn dialog(tree: &Tree) -> Option<&Node> {
    tree.nodes.iter().rfind(|node| is_dialog(node))
}

/// Whether some of a node can be seen in the window.
fn is_within([left, top, right, bottom]: [f32; 4]) -> bool {
    let window = first();
    right > 0.0 && bottom > 0.0 && left < window.width && top < window.height
}

/// Whether one of `rings` is that of what is at `at`: its middle lies there.
fn is_around(rings: &[[f32; 4]], at: [f32; 4]) -> bool {
    const SLACK: f32 = 2.0;
    rings.iter().any(|[left, top, right, bottom]| {
        let (x, y) = (f32::midpoint(*left, *right), f32::midpoint(*top, *bottom));
        x > at[0] - SLACK && x < at[2] + SLACK && y > at[1] - SLACK && y < at[3] + SLACK
    })
}

// ----- the table ---------------------------------------------------------------------------------

/// The scenes, each of which is a test.
const SCENES: &[&str] = &["home", "tabs"];

/// A row leads to a scene that is there, to a table, or to actions that have a way of their own,
/// which stand for one that cannot be done with keys.
#[test]
fn every_row_leads_to_a_way() {
    covers!(UI: "UX-121");
    let rows: Vec<_> = ways::rows().collect();
    let tables: BTreeSet<&str> = ways::tables().collect();
    for (variant, way) in &rows {
        match way {
            Way::In(scene) => assert!(SCENES.contains(scene), "{variant}: {scene}"),
            Way::Carries(table) => assert!(tables.contains(table), "{variant}: {table}"),
            Way::Instead(others, why) => {
                assert!(!others.is_empty() && why.len() > 10, "{variant}");
                for other in *others {
                    let has_way =
                        |(it, way): &(&str, Way)| it == other && matches!(way, Way::In(_));
                    assert!(rows.iter().any(has_way), "{variant}: {other} has no way");
                }
            }
            Way::Later => {}
        }
    }
    let variants: BTreeSet<&str> = rows.iter().map(|(variant, _)| *variant).collect();
    assert_eq!(variants.len(), rows.len(), "a variant has two rows");
}
