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

mod accounts;
mod activity;
mod adding;
mod below;
mod changes;
mod home;
mod panels;
mod query;
mod reading;
mod regions;
mod rest;
mod saved;
mod settings;
mod start;
mod tabs;
mod targets;
mod tree;
mod usage;
mod views;
mod ways;
mod writes;

/// The most keys that lead to one control.
const MOST_KEYS: usize = 200;

/// What sends its commands only where something is still to be read, or once more is done where it
/// leads to. What each leads to here was read before, or waits until it is asked for.
const QUIET: &[&str] = &[
    "Action::ShowSetting",
    "Reading::Back",
    "Reading::Forward",
    "Reading::OpenPeeked",
    "Reading::ToggleService",
    "UsageDeed::By",
    "WriteDeed::Edit",
];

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
        Self::over(rig, rig.mount(first()), scene)
    }

    /// The same in a window that shows something already.
    fn over(rig: &'a Rig, stage: Stage<AppView>, scene: &'static str) -> Self {
        Self {
            rig,
            stage,
            scene,
            done: BTreeSet::new(),
            step: String::from("the start"),
            faults: Vec::new(),
        }
    }

    /// Goes on with the scene in another window, over what another rig holds.
    fn goes_on(self, rig: &'a Rig, stage: Stage<AppView>) -> Self {
        Self {
            done: self.done,
            faults: self.faults,
            ..Self::over(rig, stage, self.scene)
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

    /// The focus is on something in the tree, and its ring can be seen there.
    fn sees_the_focus(&mut self) {
        // A control that comes into view is where it is to stay once another frame was drawn.
        let rings = self.stage.rings();
        let tree = self.stage.tree();
        let (Some(owner), Some(now)) = (tree.focus_owner(), tree.focused()) else {
            self.fault("the focus is on nothing");
            return;
        };
        let role = now.role.as_str();
        // After an action the focus may be on a place rather than on a control, from which Tab goes
        // on: a dialog, a pane, the navigator or the workspace. That has no ring.
        if owner.id == now.id
            && matches!(
                role,
                "Main" | "Toolbar" | "Navigation" | "Group" | "Dialog" | "AlertDialog"
            )
        {
            return;
        }
        let around = |node: &Node| node.bounds.is_some_and(|at| is_around(&rings, at));
        // A text of several lines may be taller than what it scrolls in, which keeps the row of its
        // caret in view in place of the whole ring.
        let is_text = role == "MultilineTextInput";
        // The current one of a menu, a list or a table has a ring of its own.
        if !around(now) && !is_text {
            self.fault(&format!("no ring is seen on {now}: {rings:?}"));
        }
    }

    // ----- the keys -------------------------------------------------------------------------

    /// Presses `keys`, lets the engine do what they ask for, and looks at the focus. It leaves no
    /// control for a place that has none while the control is still there.
    fn press(&mut self, keys: &str) {
        let before = self.focused();
        self.rig.press(&mut self.stage, keys);
        self.sees_the_focus();
        let tree = self.stage.tree();
        if let (Some(before), Some(now)) = (before, tree.focused())
            && now.role == "Main"
            && before.role != "Main"
            && tree.find(&before.role, &before.name).is_some()
        {
            self.fault(&format!("{keys} took the focus off {before}"));
        }
    }

    /// Types `text` in place of what the field in focus holds.
    fn types(&mut self, text: &str) {
        self.stage.press("secondary-a");
        self.stage.enter(text);
        self.rig.settle(&mut self.stage);
        self.sees_the_focus();
    }

    /// Goes on with `key` until the focus is on what `is` it.
    fn goes(&mut self, key: &str, what: &str, is: impl Fn(&Node) -> bool) {
        let mut met = Vec::new();
        for at in 0..MOST_KEYS {
            let now = self.focused();
            let is_there = now.as_ref().is_some_and(&is);
            // Before the first key it may be on nothing, as in a window that was just opened.
            if at > 0 || is_there {
                self.sees_the_focus();
            }
            if is_there {
                return;
            }
            met.extend(now.as_ref().map(told));
            self.stage.step(key);
        }
        met.sort();
        met.dedup();
        panic!(
            "{}: {key} does not reach {what}: {met:#?}\n{:#?}",
            self.step, self.faults
        );
    }

    fn tab_to(&mut self, role: &str, name: &str) {
        // The one of just this name before one whose name begins so.
        let exact = self.has(role, name);
        let fits = |it: &Node| it.name == name || (!exact && it.name.starts_with(name));
        self.goes("tab", name, |it| it.role == role && fits(it));
    }

    /// Goes to the button `name` and presses it. One in a dialog that destroys something takes no
    /// press at once.
    fn button(&mut self, name: &str) {
        self.tab_to("Button", name);
        self.rig.read(&mut self.stage);
        // Nobody presses a button twice on purpose as fast as this walk.
        self.stage.advance(std::time::Duration::from_millis(600));
        self.press("enter");
    }

    /// Chooses `entry` in the menu that `key` opens on what has the focus. On the way every entry
    /// is stood on: one that cannot be chosen says why (UX-083).
    fn menu(&mut self, key: &str, entry: &str) {
        // As in [`Self::button`].
        self.stage.advance(std::time::Duration::from_millis(600));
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
        let chosen = self.focused().filter(|it| it.disabled);
        assert!(chosen.is_none(), "{}: {chosen:?}", self.step);
        self.press("enter");
    }

    /// Runs the command `title` from the palette, or the utility `!title`.
    fn palette(&mut self, title: &str) {
        let (kind, title) = title.strip_prefix('!').map_or((">", title), |it| ("!", it));
        self.rig.press(&mut self.stage, "secondary-k");
        self.sees_the_focus();
        self.stage
            .enter(&format!("{kind}{}", title.trim_end_matches('…')));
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
            self.sees_the_focus();
        }
        // The focus stays in the field, and the one that Enter takes has a ring as well.
        let rings = self.stage.rings();
        let tree = self.stage.tree();
        let chosen = tree.all("ListBoxOption").nth(place).cloned();
        if !chosen.is_some_and(|it| it.bounds.is_some_and(|at| is_around(&rings, at))) {
            self.fault("the current entry of the palette has no ring");
        }
        self.press("enter");
    }

    /// Goes on with `key` to what is named exactly so.
    fn goes_to(&mut self, key: &str, role: &str, name: &str) {
        self.goes(key, name, |it| it.role == role && it.name == name);
    }

    fn opens(&mut self, project: &str) {
        self.tab_to("Button", &format!("{project}, project "));
        self.press("enter");
    }

    /// Goes to the item `name` of the navigator.
    fn item(&mut self, name: &str) {
        self.tab_to("TreeItem", "");
        self.stage.step("home");
        self.goes_to("down", "TreeItem", name);
    }

    /// Opens the collection `id` of the default database of the project for sales.
    fn collection(&mut self, id: &str) {
        self.opens("Shop, live");
        self.button("Open Firestore");
        self.item("(default)");
        self.press("enter");
        self.item(id);
        self.press("enter");
    }

    /// Chooses `option` in the list of the select `name`.
    fn pick(&mut self, name: &str, option: &str) {
        self.goes_to("tab", "ComboBox", name);
        self.press("enter");
        self.press("home");
        self.goes("down", option, |it| it.name == option);
        self.press("enter");
    }

    /// Goes to the row of the table that begins with `name`.
    fn row(&mut self, name: &str) {
        self.goes("tab", "a table", |it| {
            matches!(it.role.as_str(), "GridCell" | "ColumnHeader")
        });
        self.press("down");
        self.press("ctrl-home");
        self.goes("down", name, |it| it.name == name);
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
        let before = names(&self.stage.tree());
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
            // What asks something first sends them once it is answered.
            let asks = dialog(&self.stage.tree()).is_some();
            let is_quiet = asks || QUIET.contains(&variant);
            if !is_quiet && !named.is_empty() && !named.iter().any(|id| sent.contains(id)) {
                self.fault(&format!("sent {sent:?}, and nothing of {named:?}"));
            }
        }
        let is_there = seen(self);
        let mut now = names(&self.stage.tree());
        now.retain(|it| !before.contains(it) && !it.starts_with("GridCell"));
        now.truncate(40);
        let faults = &self.faults;
        assert!(
            is_there,
            "{variant} was asked for, and nothing came of it but {now:#?}\n{faults:#?}"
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

/// What a tree says, for what a step that fails is told with.
fn names(tree: &Tree) -> Vec<String> {
    let name = |it: &Node| format!("{it} {:?} {:?}", it.value, it.description);
    tree.nodes.iter().map(name).collect()
}

// ----- how a step goes, and what it looks for ----------------------------------------------------

fn press(keys: &'static str) -> impl Fn(&mut Walk) {
    move |w| w.press(keys)
}

fn palette(title: &'static str) -> impl Fn(&mut Walk) {
    move |w| w.palette(title)
}

fn button(name: &'static str) -> impl Fn(&mut Walk) {
    move |w| w.button(name)
}

/// Chooses `entry` in the menu of the button `name`.
fn menu(name: &'static str, entry: &'static str) -> impl Fn(&mut Walk) {
    move |w| {
        w.tab_to("Button", name);
        w.menu("enter", entry);
    }
}

/// Chooses `option` in the list of the select `name`.
fn pick(name: &'static str, option: &'static str) -> impl Fn(&mut Walk) {
    move |w| w.pick(name, option)
}

/// Whether the status line of a table begins with `part`.
fn status(part: &'static str) -> impl Fn(&mut Walk) -> bool {
    move |w| {
        let tree = w.stage.tree();
        tree.all("Status").any(|it| it.name.starts_with(part))
    }
}

fn told_of(text: &'static str) -> impl Fn(&mut Walk) -> bool {
    move |w| w.says(text)
}

fn there(role: &'static str, name: &'static str) -> impl Fn(&mut Walk) -> bool {
    move |w| w.has(role, name)
}

fn gone(role: &'static str, name: &'static str) -> impl Fn(&mut Walk) -> bool {
    move |w| !w.has(role, name)
}

fn asks() -> impl Fn(&mut Walk) -> bool {
    |w| dialog(&w.stage.tree()).is_some()
}

fn dialog(tree: &Tree) -> Option<&Node> {
    tree.nodes.iter().rfind(|node| is_dialog(node))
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
const SCENES: &[&str] = &[
    "accounts", "activity", "adding", "below", "changes", "history", "home", "panels", "panes",
    "query", "reading", "regions", "rest", "saved", "settings", "start", "tabs", "targets", "tree",
    "usage", "views", "writes",
];

/// A row leads to a scene that is there, to a table, or to actions that have a way of their own,
/// which stand for one that cannot be done with keys.
#[test]
fn every_row_leads_to_a_way() {
    covers!(UI: "PRD-010", "UX-121");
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
        }
    }
    let variants: BTreeSet<&str> = rows.iter().map(|(variant, _)| *variant).collect();
    assert_eq!(variants.len(), rows.len(), "a variant has two rows");
}
