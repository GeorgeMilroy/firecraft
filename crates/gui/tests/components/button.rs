use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use firecraft_gui::components::Use;
use firecraft_gui::components::button::{self, Button, Kind};
use firecraft_gui::components::field::{Breaks, TextField};
use firecraft_gui::icons::Icon;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use gpui::prelude::*;
use gpui::{Modifiers, MouseButton, div, px};

use crate::{Log, Scene, scene};

fn bar(log: &Log) -> Stage<Scene> {
    let log = log.clone();
    scene(Setup::new(480.0, 200.0), move |_, _| {
        let press = |what: &'static str| {
            let log = log.clone();
            move |_: &gpui::ClickEvent, _: &mut gpui::Window, _: &mut gpui::App| log.add(what)
        };
        div()
            .flex()
            .gap_2()
            .child(
                Button::new("save", "Save")
                    .kind(Kind::Primary)
                    .shortcut("Ctrl+S")
                    .on_click(press("save")),
            )
            .child(
                Button::new("delete", "Delete")
                    .kind(Kind::Danger)
                    .disabled("The connection is read-only.")
                    .on_click(press("delete")),
            )
            .child(
                Button::new("load", "Load")
                    .usable(Use::Busy)
                    .on_click(press("load")),
            )
            .child(
                Button::icon_only("more", Icon::Settings, "Settings").on_click(press("settings")),
            )
            .into_any_element()
    })
}

#[test]
fn a_click_enter_and_space_press_a_button_once_each() {
    covers!(UI: "UX-121");
    let log = Log::default();
    let mut stage = bar(&log);
    stage.click_on("Button", "Save");
    assert_eq!(log.take(), ["save"]);
    stage.press("enter");
    assert_eq!(log.take(), ["save"]);
    stage.press("space");
    assert_eq!(log.take(), ["save"]);
    stage.click_on("Button", "Settings");
    assert_eq!(log.take(), ["settings"]);
}

#[test]
fn a_disabled_or_busy_button_does_nothing_and_says_why() {
    covers!(UI: "UX-081", "UX-083");
    let log = Log::default();
    let mut stage = bar(&log);
    stage.click_on("Button", "Delete");
    stage.press("enter space");
    stage.click_on("Button", "Load");
    stage.press("enter space");
    assert!(log.take().is_empty());
    let delete = stage.node("Button", "Delete");
    assert!(delete.disabled);
    assert_eq!(delete.description, "The connection is read-only.");
    assert!(stage.node("Button", "Load").busy);
}

/// Keys that go to no other control, each in a run that ends with everything closed again.
const NO_MOVE: [&str; 13] = [
    "a",
    "enter",
    "space",
    "escape",
    "f9",
    "delete",
    "backspace",
    "insert",
    "shift-a",
    "alt-a",
    "secondary-b",
    "secondary-k escape",
    "secondary-left",
];

/// Whichever key was pressed before, a control that Tab reaches says what it is, and one that
/// cannot be used says why.
#[test]
fn a_tooltip_shows_on_the_control_that_tab_reaches_after_any_other_key() {
    covers!(UI: "UX-083");
    for key in NO_MOVE {
        // The disabled one, and the last one, whose name is shown nowhere else.
        for (there, name) in [("tab", "Delete"), ("shift-tab shift-tab", "Settings")] {
            let mut stage = bar(&Log::default());
            stage.press("tab");
            assert_eq!(stage.tree().focused().unwrap().name, "Save");
            stage.press(key);
            stage.press(there);
            if stage.tree().focused().unwrap().name != name {
                stage.press("tab");
            }
            assert_eq!(stage.tree().focused().unwrap().name, name, "{key}");
            assert!(tells(&mut stage, name), "{name} after {key}");
            // Escape puts it away, and it is there when Tab comes back.
            stage.press("escape");
            assert!(!tells(&mut stage, name), "{name} after {key}");
            stage.press("tab shift-tab");
            assert!(tells(&mut stage, name), "{name} again after {key}");
        }
    }
}

/// Whether something is drawn below the button `name`, where its tooltip goes.
fn tells(stage: &mut Stage<Scene>, name: &str) -> bool {
    let [_, _, _, bottom] = stage.node("Button", name).bounds.unwrap_or_default();
    let picture = stage.picture();
    let ground = *picture.get_pixel(5, 190);
    let drawn = picture
        .enumerate_pixels()
        .filter(|(_, y, pixel)| *y as f32 > bottom + 4.0 && **pixel != ground)
        .count();
    drawn > 500
}

#[test]
fn every_button_is_a_tab_stop_with_a_role_and_a_name() {
    covers!(UI: "UX-081", "UX-121");
    let mut stage = bar(&Log::default());
    let forward: Vec<String> = stage.walk(true).into_iter().map(|node| node.name).collect();
    assert_eq!(forward, ["Save", "Delete", "Load", "Settings"]);
    let mut stage = bar(&Log::default());
    let mut backward: Vec<String> = stage
        .walk(false)
        .into_iter()
        .map(|node| node.name)
        .collect();
    backward.reverse();
    assert_eq!(backward, forward);
    let tree = stage.tree();
    assert_eq!(tree.problems(), Vec::<String>::new());
    let save = tree.get("Button", "Save");
    assert_eq!(save.shortcut, "Ctrl+S");
    assert!((save.height() - 28.0).abs() < 0.01, "{save}");
}

#[test]
fn a_disabled_button_shows_its_reason_on_hover_and_on_focus() {
    covers!(UI: "UX-083");
    let mut stage = bar(&Log::default());
    let rest = stage.picture();
    let delete = stage.node("Button", "Delete");
    stage.hover(&delete);
    assert_eq!(stage.picture(), rest, "not before the pointer has rested");
    stage.advance(Duration::from_secs(1));
    // Below the button, where the reason goes.
    let [left, _, _, bottom] = delete.bounds.unwrap_or_default();
    let below = |picture: &image::RgbaImage| {
        let ground = *rest.get_pixel(470, 190);
        picture
            .enumerate_pixels()
            .filter(|(x, y, _)| *x as f32 > left && *y as f32 > bottom + 4.0)
            .filter(|(_, _, pixel)| **pixel != ground)
            .count()
    };
    assert_eq!(below(&rest), 0);
    assert!(below(&stage.picture()) > 1_000, "on hover");
    stage.point_at((470.0, 190.0));
    stage.advance(Duration::from_secs(1));
    assert_eq!(below(&stage.picture()), 0);
    stage.press("tab tab");
    assert!(below(&stage.picture()) > 1_000, "on focus");
}

#[test]
fn a_key_that_was_down_before_the_button_had_the_focus_does_not_press_it() {
    covers!(UI: "UX-121");
    for key in ["space", "enter"] {
        let log = Log::default();
        let mut stage = bar(&log);
        stage.press("tab");
        // It was pressed elsewhere, repeats here, and is let go.
        stage.repeat(key);
        stage.repeat(key);
        stage.let_go(key);
        assert!(log.take().is_empty(), "{key}");
        // One that goes down on the button presses it once, however long it is held.
        stage.hold(key);
        stage.repeat(key);
        assert!(log.take().is_empty(), "{key}: not before it is let go");
        stage.let_go(key);
        assert_eq!(log.take(), ["save"], "{key}");
    }
}

/// Who types fast has the next key down before the last one is up. The button is pressed once, by
/// the later of the two, whichever is let go first.
#[test]
fn two_keys_that_overlap_press_a_button_once() {
    covers!(UI: "UX-121");
    for (first, second) in [("space", "enter"), ("enter", "space")] {
        for up in [[first, second], [second, first]] {
            let log = Log::default();
            let mut stage = bar(&log);
            stage.press("tab");
            stage.hold(first);
            stage.hold(second);
            for key in up {
                stage.let_go(key);
            }
            assert_eq!(log.take(), ["save"], "{first}, {second}, and up {up:?}");
        }
    }
}

/// Tab, or a letter, may still be down when Enter goes down, and is let go before it.
#[test]
fn a_key_that_was_down_before_does_not_cancel_the_press() {
    covers!(UI: "UX-121");
    for earlier in ["tab", "a", "escape"] {
        for key in ["space", "enter"] {
            let log = Log::default();
            let mut stage = bar(&log);
            stage.press("tab");
            if earlier == "tab" {
                stage.press("shift-tab");
            }
            stage.hold(earlier);
            stage.hold(key);
            stage.let_go(earlier);
            stage.let_go(key);
            assert_eq!(log.take().len(), 1, "{earlier}, {key}");
            // One that goes down meanwhile cancels it.
            stage.hold(key);
            stage.hold("a");
            stage.let_go("a");
            stage.let_go(key);
            assert!(log.take().is_empty(), "{key}, a");
        }
    }
}

/// What stops something comes in the place of what began it, and gives it back. Neither takes a
/// press at first when it comes, and then the first one.
#[test]
fn a_button_that_comes_in_the_place_of_another_takes_no_press_at_first() {
    covers!(UI: "UX-369");
    for by_key in [true, false] {
        let log = Log::default();
        let runs = Rc::new(Cell::new(false));
        let (state, told) = (runs.clone(), log.clone());
        let mut stage = scene(Setup::new(400.0, 200.0), move |_, _| {
            let (state, told) = (state.clone(), told.clone());
            let button = if state.get() {
                Button::new("run", "Stop").stops()
            } else {
                Button::new("run", "Run")
            };
            button
                .on_click(move |_, window, _| {
                    told.add(if state.get() { "stop" } else { "run" });
                    state.set(!state.get());
                    window.refresh();
                })
                .into_any_element()
        });
        let at = stage.node("Button", "Run");
        stage.press("tab");
        let press = |stage: &mut Stage<_>| {
            if by_key {
                stage.press("enter");
            } else {
                stage.click(&at);
            }
        };
        // The first is there from the beginning.
        for does in ["run", "stop", "run"] {
            press(&mut stage);
            assert_eq!(log.take(), [does]);
            press(&mut stage);
            stage.advance(Duration::from_millis(599));
            press(&mut stage);
            assert!(log.take().is_empty(), "after {does}");
            stage.advance(Duration::from_millis(1));
        }
    }
}

/// The same for one that waits in its own place, busy or with the reason: the second press of two
/// would begin it once more.
#[test]
fn a_button_that_waited_takes_no_press_at_first() {
    covers!(UI: "UX-369");
    for says_why in [true, false] {
        let log = Log::default();
        let waits = Rc::new(Cell::new(false));
        let (state, told) = (waits.clone(), log.clone());
        let mut stage = scene(Setup::new(400.0, 200.0), move |_, _| {
            let told = told.clone();
            let button = Button::new("more", "Load more").on_click(move |_, _, _| told.add("more"));
            let button = match (state.get(), says_why) {
                (true, true) => button.disabled("A page is being read."),
                (true, false) => button.usable(Use::Busy),
                (false, _) => button,
            };
            button.into_any_element()
        });
        let at = stage.node("Button", "Load more");
        stage.click(&at);
        assert_eq!(log.take(), ["more"], "at once");
        for now in [true, false] {
            waits.set(now);
            stage.change(|_, window, _| window.refresh());
            stage.click(&at);
        }
        stage.advance(Duration::from_millis(599));
        stage.click(&at);
        assert!(log.take().is_empty(), "says why: {says_why}");
        stage.advance(Duration::from_millis(1));
        stage.click(&at);
        assert_eq!(log.take(), ["more"]);
    }
}

/// One that comes back, or is ready again, after the user did something else takes a press at once:
/// that one is no second of two.
#[test]
fn a_button_that_returns_after_another_press_takes_one_at_once() {
    covers!(UI: "UX-369");
    for meanwhile in ["gone", "disabled", "busy"] {
        for between in ["nothing", "key", "late key", "pointer"] {
            let log = Log::default();
            let there = Rc::new(Cell::new(true));
            let (state, told) = (there.clone(), log.clone());
            let mut stage = scene(Setup::new(400.0, 200.0), move |_, _| {
                let told = told.clone();
                let button = Button::new("again", "Try again");
                let button = match (state.get(), meanwhile) {
                    (true, _) => Some(button.on_click(move |_, _, _| told.add("again"))),
                    (false, "gone") => None,
                    (false, "busy") => Some(button.usable(Use::Busy)),
                    (false, _) => Some(button.disabled("It is not known yet.")),
                };
                div().size_full().children(button).into_any_element()
            });
            let at = stage.node("Button", "Try again");
            stage.click(&at);
            assert_eq!(log.take(), ["again"]);
            there.set(false);
            stage.change(|_, window, _| window.refresh());
            match between {
                "key" => stage.press("x"),
                "late key" => {
                    stage.press("x");
                    stage.advance(Duration::from_millis(600));
                }
                "pointer" => stage.click_at((300.0, 150.0)),
                _ => {}
            }
            there.set(true);
            stage.change(|_, window, _| window.refresh());
            stage.click(&at);
            let expected = usize::from(between == "late key" || between == "pointer");
            assert_eq!(log.take().len(), expected, "{meanwhile}, {between}");
        }
    }
}

/// The answer may come before the next frame, so that the button is never drawn while it waits. One
/// that begins nothing takes each press.
#[test]
fn a_press_that_began_a_read_is_not_followed_by_a_second() {
    covers!(UI: "UX-369");
    for reads in [true, false] {
        let log = Log::default();
        let begun = Rc::new(Cell::new(0_u64));
        let (count, told) = (begun.clone(), log.clone());
        let mut stage = scene(Setup::new(400.0, 200.0), move |_, _| {
            let (count, told) = (count.clone(), told.clone());
            let button = Button::new("read", "Read").on_click(move |_, _, _| {
                count.set(count.get().wrapping_add(u64::from(reads)));
                told.add("read");
            });
            div().size_full().child(button).into_any_element()
        });
        stage.change(|_, _, cx| button::counts(move || begun.get(), cx));
        let at = stage.node("Button", "Read");
        let mut press = |ms: u64| {
            stage.advance(Duration::from_millis(ms));
            stage.click(&at);
            log.take().len()
        };
        let expected = if reads { [1, 0, 0, 1] } else { [1; 4] };
        assert_eq!([press(0), press(0), press(599), press(1)], expected);
        // A key in between does not make it another press.
        stage.press("x");
        stage.click(&at);
        assert_eq!(log.take().len(), usize::from(!reads));
        // A press after one of something else is no second one.
        stage.click_at((300.0, 150.0));
        stage.click(&at);
        assert_eq!(log.take(), ["read"]);
    }
}

/// A button that came where another was pressed takes no press of the same double press, whatever
/// it does. One that the user went to takes it, and so does one that was beside the other.
#[test]
fn a_button_under_a_double_press_on_another_takes_no_second_press() {
    covers!(UI: "UX-369");
    for by_key in [true, false] {
        for between in ["nothing", "elsewhere"] {
            let log = Log::default();
            let redo = Rc::new(Cell::new(false));
            let (state, told) = (redo.clone(), log.clone());
            let handle = Rc::new(std::cell::OnceCell::new());
            let mut stage = scene(Setup::new(400.0, 200.0), move |_, cx| {
                let focus = handle.get_or_init(|| cx.focus_handle()).clone();
                let (state, told) = (state.clone(), told.clone());
                let (id, name) = if state.get() {
                    ("redo", "Redo")
                } else {
                    ("undo", "Undo")
                };
                let button = Button::new(id, name).focus(focus);
                let button = button.on_click(move |_, window, _| {
                    told.add(name);
                    state.set(true);
                    window.refresh();
                });
                let beside = Button::new("beside", "Beside").on_click(|_, _, _| {});
                let both = div().size_full().flex().gap_2();
                both.child(button).child(beside).into_any_element()
            });
            let undo = stage.node("Button", "Undo");
            let beside = stage.node("Button", "Beside");
            stage.press("tab");
            let press = |stage: &mut Stage<_>| {
                if by_key {
                    stage.press("enter");
                } else {
                    stage.click(&undo);
                }
            };
            press(&mut stage);
            assert_eq!(log.take(), ["Undo"]);
            match (between, by_key) {
                ("elsewhere", true) => stage.press("tab shift-tab"),
                ("elsewhere", false) => stage.click(&beside),
                _ => {}
            }
            press(&mut stage);
            let case = format!("by key: {by_key}, {between}");
            if between == "elsewhere" {
                assert_eq!(log.take(), ["Redo"], "{case}");
                continue;
            }
            stage.advance(Duration::from_millis(599));
            press(&mut stage);
            assert!(log.take().is_empty(), "{case}");
            // It is held back too, and the time begins again.
            stage.advance(Duration::from_millis(600));
            press(&mut stage);
            assert_eq!(log.take(), ["Redo"], "{case}");
        }
    }
    // Two that were there from the beginning take a press each.
    let log = Log::default();
    let mut stage = bar(&log);
    stage.click_on("Button", "Save");
    stage.click_on("Button", "Settings");
    stage.click_on("Button", "Save");
    assert_eq!(log.take(), ["save", "settings", "save"]);
}

/// Two buttons side by side that are clicked quickly close to the edge
/// between them take a press each. One that comes there or moves there by the first press does not.
#[test]
fn two_that_lie_side_by_side_take_a_quick_press_each() {
    covers!(UI: "UX-369");
    for way in ["stays", "goes", "moves", "comes"] {
        let log = Log::default();
        let pressed = Rc::new(Cell::new(false));
        let (state, told) = (pressed.clone(), log.clone());
        let mut stage = scene(Setup::new(400.0, 200.0), move |_, _| {
            let (state, told) = (state.clone(), told.clone());
            let is_pressed = state.get();
            let first = told.clone();
            let one = Button::new("one", "One").on_click(move |_, window, _| {
                first.add("one");
                state.set(true);
                window.refresh();
            });
            let two = || {
                let told = told.clone();
                Button::new("two", "Two").on_click(move |_, _, _| told.add("two"))
            };
            // What was pressed first goes, and leaves its room.
            let one = (!is_pressed || way != "goes").then_some(one);
            let left = div().w(px(80.0)).flex().justify_end().children(one);
            let gap = if is_pressed || way != "moves" {
                0.0
            } else {
                60.0
            };
            let two = (is_pressed || way != "comes").then(two);
            let row = div().size_full().flex().child(left);
            row.child(div().pl(px(gap)).children(two))
                .into_any_element()
        });
        let [_, top, edge, _] = stage.node("Button", "One").bounds.unwrap();
        stage.click_at((edge - 3.0, top + 10.0));
        stage.click_at((edge + 3.0, top + 10.0));
        let expected: &[&str] = if way == "stays" {
            &["one", "two"]
        } else {
            &["one"]
        };
        assert_eq!(log.take(), expected, "{way}");
    }
}

/// A button that was under the pressed one, and shows when that one moves away, does not lie beside it.
#[test]
fn a_button_that_the_pressed_one_covered_takes_no_second_press() {
    covers!(UI: "UX-369");
    let log = Log::default();
    let pressed = Rc::new(Cell::new(false));
    let told = log.clone();
    let mut stage = scene(Setup::new(400.0, 200.0), move |_, _| {
        let (state, over, under) = (pressed.clone(), told.clone(), told.clone());
        let left = if state.get() { 200.0 } else { 0.0 };
        let one = Button::new("one", "One").on_click(move |_, window, _| {
            over.add("one");
            state.set(true);
            window.refresh();
        });
        let two = Button::new("two", "Two").on_click(move |_, _, _| under.add("two"));
        let over = div().absolute().occlude().top_0().left(px(left)).child(one);
        let row = div().size_full().relative().child(div().flex().child(two));
        row.child(over).into_any_element()
    });
    let at = stage.node("Button", "One").middle();
    stage.click_at(at);
    stage.click_at(at);
    assert_eq!(log.take(), ["one"]);
    stage.advance(Duration::from_millis(600));
    stage.click_at(at);
    assert_eq!(log.take(), ["two"]);
}

/// Presses that go on for longer than 600 milliseconds, on what came in the place of the button
/// that was meant, are all of them held back. On the button itself each one counts.
#[test]
fn a_run_of_presses_is_for_the_first_button_however_long_it_is() {
    covers!(UI: "UX-369");
    for (wanted, by_key) in [(1_usize, false), (5, false), (1, true), (5, true)] {
        let log = Log::default();
        let done = Rc::new(Cell::new(0_usize));
        let told = log.clone();
        let handle = Rc::new(std::cell::OnceCell::new());
        let mut stage = scene(Setup::new(400.0, 200.0), move |_, cx| {
            let focus = handle.get_or_init(|| cx.focus_handle()).clone();
            let (state, told) = (done.clone(), told.clone());
            let name = if state.get() < wanted { "Undo" } else { "Redo" };
            Button::new(name, name)
                .focus(focus)
                .on_click(move |_, window, _| {
                    told.add(name);
                    state.set(state.get().saturating_add(1));
                    window.refresh();
                })
                .into_any_element()
        });
        let at = stage.node("Button", "Undo").middle();
        stage.press("tab");
        let press = |stage: &mut Stage<_>| {
            if by_key {
                stage.press("enter");
            } else {
                stage.click_at(at);
            }
        };
        for _ in 0..12 {
            press(&mut stage);
            stage.advance(Duration::from_millis(150));
        }
        assert_eq!(log.take(), vec!["Undo"; wanted], "{wanted}, {by_key}");
        stage.advance(Duration::from_millis(450));
        press(&mut stage);
        assert_eq!(log.take(), ["Redo"], "{wanted}, {by_key}");
    }
}

/// Steady clicks on what only shows something, such as the cross of a notice, take one after the other
/// away. Only the second click of a double click is left out.
#[test]
fn steady_clicks_repeat_what_only_changes_the_screen() {
    covers!(UI: "UX-369");
    // The system counts the clicks that follow each other within its own time.
    for (wait, counts, expected) in [
        (250, vec![1, 2, 3, 4, 5, 6, 7, 8], 7),
        (590, vec![1; 8], 8),
        (100, vec![1, 2], 1),
    ] {
        let log = Log::default();
        let gone = Rc::new(Cell::new(0_usize));
        let told = log.clone();
        let mut stage = scene(Setup::new(400.0, 200.0), move |_, _| {
            let (state, told) = (gone.clone(), told.clone());
            Button::new(("dismiss", state.get()), "Dismiss")
                .repeats()
                .on_click(move |_, window, _| {
                    told.add("gone");
                    state.set(state.get().saturating_add(1));
                    window.refresh();
                })
                .into_any_element()
        });
        let at = stage.node("Button", "Dismiss").middle();
        for count in counts {
            stage.push(at, MouseButton::Left, Modifiers::none(), count);
            stage.release(at, MouseButton::Left, Modifiers::none());
            stage.advance(Duration::from_millis(wait));
        }
        assert_eq!(log.take().len(), expected, "every {wait} ms");
    }
}

/// They do so only where the first of them was on such a button. After a press of anything else, as
/// **Save it** is where **Dismiss** comes, no click of the run is for what stands there now.
#[test]
fn clicks_that_began_on_another_button_repeat_nothing() {
    covers!(UI: "UX-369");
    for (wait, counts) in [(100, vec![1, 2, 3, 4]), (550, vec![1, 1, 1])] {
        let log = Log::default();
        let saved = Rc::new(Cell::new(false));
        let told = log.clone();
        let mut stage = scene(Setup::new(400.0, 200.0), move |_, _| {
            let (state, told) = (saved.clone(), told.clone());
            if state.get() {
                let dismiss = Button::new("dismiss", "Dismiss").repeats();
                return dismiss
                    .on_click(move |_, _, _| told.add("dismissed"))
                    .into_any_element();
            }
            Button::new("save", "Save it")
                .on_click(move |_, window, _| {
                    told.add("saved");
                    state.set(true);
                    window.refresh();
                })
                .into_any_element()
        });
        let at = stage.node("Button", "Save it").middle();
        for count in counts {
            stage.push(at, MouseButton::Left, Modifiers::none(), count);
            stage.release(at, MouseButton::Left, Modifiers::none());
            stage.advance(Duration::from_millis(wait));
        }
        assert_eq!(log.take(), ["saved"], "every {wait} ms");
        // After a rest it is pressed as any other.
        stage.advance(Duration::from_millis(600));
        stage.click_at(at);
        assert_eq!(log.take(), ["dismissed"], "every {wait} ms");
    }
}

/// So does a button beside a field, such as the one that empties it.
#[test]
fn a_button_beside_a_field_takes_a_quick_press_after_one_in_the_field() {
    covers!(UI: "UX-369");
    let log = Log::default();
    let told = log.clone();
    let mut stage = scene(Setup::new(400.0, 200.0), move |window, cx| {
        let field = window.use_keyed_state("field", cx, |window, cx| {
            TextField::new("Name", Breaks::of_name(), window, cx).label_hidden()
        });
        let told = told.clone();
        let button = Button::new("empty", "Empty").on_click(move |_, _, _| told.add("empty"));
        let row = div().size_full().flex();
        row.child(div().w(px(120.0)).child(field))
            .child(button)
            .into_any_element()
    });
    let [left, top, _, _] = stage.node("Button", "Empty").bounds.unwrap();
    stage.click_at((left - 5.0, top + 10.0));
    assert_eq!(stage.tree().focused().unwrap().name, "Name");
    stage.click_at((left + 3.0, top + 10.0));
    assert_eq!(log.take(), ["empty"]);
}

/// Enter or Space on a button that waits was meant for it, so that it does not begin a double press
/// that the button takes once it is ready.
#[test]
fn a_key_on_a_button_that_waits_is_the_first_of_two() {
    covers!(UI: "UX-369");
    for key in ["enter", "space"] {
        for busy in [true, false] {
            let log = Log::default();
            let waits = Rc::new(Cell::new(true));
            let (state, told) = (waits.clone(), log.clone());
            let mut stage = scene(Setup::new(400.0, 200.0), move |_, _| {
                let told = told.clone();
                let button = Button::new("more", "Load more");
                let button = match (state.get(), busy) {
                    (true, true) => button.usable(Use::Busy),
                    (true, false) => button.disabled("A page is being read."),
                    (false, _) => button.on_click(move |_, _, _| told.add("more")),
                };
                button.into_any_element()
            });
            stage.press("tab");
            stage.press(key);
            waits.set(false);
            stage.change(|_, window, _| window.refresh());
            stage.press(key);
            stage.advance(Duration::from_millis(599));
            stage.press(key);
            assert!(log.take().is_empty(), "{key}, busy: {busy}");
            stage.advance(Duration::from_millis(1));
            stage.press(key);
            assert_eq!(log.take(), ["more"], "{key}, busy: {busy}");
        }
    }
}
