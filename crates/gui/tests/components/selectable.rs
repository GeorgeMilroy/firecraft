//! Text that can be selected and copied though it is no field: with the pointer and with the
//! keyboard, without taking a key that is not its own.

use std::cell::RefCell;
use std::rc::Rc;

use firecraft_gui::components::selectable::{Part, Selectable};
use firecraft_gui::text::Type;
use firecraft_gui::theme::Theme;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Setup, Stage};
use gpui::prelude::*;
use gpui::{Modifiers, MouseButton, div};

use crate::{Scene, scene};

type Keys = Rc<RefCell<Vec<String>>>;

/// Three facts, the last with a character that would hide something, in what listens for keys.
fn facts() -> (Stage<Scene>, Keys) {
    let keys = Keys::default();
    let heard = keys.clone();
    let stage = scene(Setup::new(400.0, 300.0), move |_, cx| {
        let color = Theme::of(cx).colors.text;
        let part = |text: &str, name: &str| Part::new(text, Type::Small, color).named(name);
        let parts = vec![
            part("firestore.write_refused", "Code"),
            part("users/ada lovelace", "Path"),
            part("over\u{202e}ride", "Value"),
        ];
        let heard = heard.clone();
        div()
            .w_full()
            .on_key_down(move |event, _, _| heard.borrow_mut().push(event.keystroke.key.clone()))
            .child(Selectable::new("facts", "Details", parts))
            .into_any_element()
    });
    (stage, keys)
}

fn text(stage: &mut Stage<Scene>) -> Node {
    stage.tree().get("Document", "Details").clone()
}

/// What `Mod+C` writes; none when it writes nothing.
fn copied(stage: &mut Stage<Scene>) -> Option<String> {
    stage.set_clipboard("as before");
    stage.press("secondary-c");
    stage.clipboard().filter(|text| text != "as before")
}

/// The left end and the middle height of the line `at`, of three.
fn start_of(node: &Node, line: f32) -> (f32, f32) {
    let [left, top, _, bottom] = node.bounds.unwrap();
    (left, top + (bottom - top) * (line + 0.5) / 3.0)
}

#[test]
fn the_keyboard_selects_and_copies_across_the_parts() {
    covers!(UI: "UX-121", "SEC-033");
    let (mut stage, keys) = facts();
    stage.press("tab");
    assert_eq!(stage.tree().focused().unwrap().name, "Details");
    assert_eq!(copied(&mut stage), None, "nothing is selected");
    for _ in 0..9 {
        stage.press("shift-right");
    }
    assert_eq!(copied(&mut stage).unwrap(), "firestore");
    stage.press("shift-left");
    assert_eq!(copied(&mut stage).unwrap(), "firestor");
    // Over several parts each says what it is, and a hidden character is copied as its mark.
    stage.press("shift-end");
    let all = copied(&mut stage).unwrap();
    let lines: Vec<&str> = all.lines().collect();
    assert_eq!(lines.len(), 3, "{all}");
    assert_eq!(lines[0], "Code: firestore.write_refused");
    assert_eq!(lines[1], "Path: users/ada lovelace");
    assert!(lines[2].starts_with("Value: over") && !all.contains('\u{202e}'));
    stage.press("shift-home");
    assert_eq!(copied(&mut stage), None);
    stage.press("secondary-a");
    assert_eq!(copied(&mut stage).unwrap(), all);
    keys.borrow_mut().clear();
    // Escape gives up the selection first, and then closes what the text lies in.
    stage.press("escape");
    assert_eq!((copied(&mut stage), keys.borrow().len()), (None, 1));
    keys.borrow_mut().clear();
    stage.press("escape");
    assert_eq!(*keys.borrow(), ["escape"]);
    // It is one stop however many parts it has.
    assert_eq!(stage.walk(true).len(), 1);
}

#[test]
fn every_key_that_is_not_its_own_goes_on() {
    covers!(UI: "UX-121");
    let (mut stage, keys) = facts();
    stage.press("tab");
    let others = [
        "up", "down", "left", "right", "home", "end", "pageup", "pagedown", "enter", "space",
        "delete", "a", "c", "escape",
    ];
    for key in others {
        stage.press(key);
    }
    assert_eq!(*keys.borrow(), others);
    keys.borrow_mut().clear();
    stage.press("secondary-a");
    stage.press("shift-left");
    assert_eq!(*keys.borrow(), Vec::<String>::new());
}

#[test]
fn the_pointer_selects_a_stretch_a_word_or_a_part() {
    covers!(UI: "SEC-033", "SEC-128");
    let (mut stage, _) = facts();
    let node = text(&mut stage);
    let [left, top, right, bottom] = node.bounds.unwrap();
    stage.drag((left + 1.0, top + 2.0), (right - 1.0, bottom - 2.0));
    let all = copied(&mut stage).unwrap();
    assert_eq!(all.lines().count(), 3, "{all}");
    assert!(!all.contains('\u{202e}'), "{all}");
    // The pointer that moves on without its button selects nothing.
    stage.point_at((left + 1.0, top + 2.0));
    assert_eq!(copied(&mut stage).unwrap(), all);
    let second = start_of(&node, 1.0);
    let second = (second.0 + 3.0, second.1);
    for (count, found) in [(2, "users"), (3, "users/ada lovelace")] {
        stage.push(second, MouseButton::Left, Modifiers::default(), count);
        stage.release(second, MouseButton::Left, Modifiers::default());
        assert_eq!(copied(&mut stage).unwrap(), found, "{count}");
    }
    stage.click_at(second);
    assert_eq!(copied(&mut stage), None, "a click gives the selection up");
    // With Shift it selects up to there.
    let third = (right - 1.0, start_of(&node, 2.0).1);
    stage.click_with(third, MouseButton::Left, Modifiers::shift());
    assert_eq!(copied(&mut stage).unwrap().lines().count(), 2);
}

#[test]
fn a_long_text_is_whole_and_another_one_starts_with_nothing_selected() {
    covers!(UI: "UX-120", "UX-121");
    let line = "All of a license, however long, can be read and copied.";
    let whole: Vec<String> = (0..200).map(|at| format!("{at} {line}")).collect();
    let whole = whole.join("\n");
    let now = Rc::new(RefCell::new(whole.clone()));
    let shown = now.clone();
    let mut stage = scene(Setup::new(600.0, 400.0), move |_, cx| {
        let color = Theme::of(cx).colors.text;
        let parts = Part::all_of(&shown.borrow(), Type::MonoSmall, color);
        assert!(parts.len() > 1);
        Selectable::new("license", "License", parts).into_any_element()
    });
    stage.press("tab secondary-a");
    assert_eq!(copied(&mut stage).unwrap(), whole);
    // It is said as it is drawn.
    let tree = stage.tree();
    let said: Vec<&str> = tree.all("Label").map(|node| node.name.as_str()).collect();
    assert_eq!(said.join(" "), whole.replace('\n', " "));
    assert_eq!(tree.problems(), Vec::<String>::new());
    *now.borrow_mut() = whole.replace("license", "notice");
    stage.change(|_, _, cx| cx.notify());
    assert_eq!(copied(&mut stage), None);
}
