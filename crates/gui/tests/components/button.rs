use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use firecraft_gui::components::Use;
use firecraft_gui::components::button::{self, Button, Kind};
use firecraft_gui::icons::Icon;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use gpui::div;
use gpui::prelude::*;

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
    covers!(UI: "UX-121");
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
    covers!(UI: "UX-121");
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
    covers!(UI: "UX-121");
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
    covers!(UI: "UX-121");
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
