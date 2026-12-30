use std::cell::Cell;
use std::rc::Rc;

use firecraft_gui::components::choice::{Choice, Item};
use firecraft_gui::theme::Mode;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use firecraft_ui_core::tokens::color::{DARK, LIGHT};
use gpui::prelude::*;
use gpui::{App, Window};

use crate::{Log, Scene, scene};

fn items() -> Vec<Item> {
    vec![
        Item::new("table", "Table"),
        Item::new("tree", "Tree"),
        Item::new("json", "JSON").disabled("Too large."),
        Item::new("text", "Text"),
    ]
}

type Make = fn(usize) -> Choice;

fn stage(make: Make, log: &Log) -> Stage<Scene> {
    let (chosen, log) = (Rc::new(Cell::new(0)), log.clone());
    scene(Setup::new(520.0, 200.0), move |_, _| {
        let (state, log, closing) = (chosen.clone(), log.clone(), log.clone());
        make(chosen.get())
            .on_choose(move |at, _: &mut Window, _: &mut App| {
                state.set(at);
                log.add(format!("choose {at}"));
            })
            .on_close(move |at, _, _| closing.add(format!("close {at}")))
            .into_any_element()
    })
}

/// The dot of a tab with changes that are not saved is too small for the check of the contrast, so
/// its color is held here to the token, whose contrast on every surface is checked.
#[test]
fn the_dot_of_an_unsaved_tab_has_the_color_of_a_warning() {
    covers!(UI: "UX-064", "UX-365");
    for (mode, palette) in [(Mode::Dark, &DARK), (Mode::Light, &LIGHT)] {
        for marked in [true, false] {
            let setup = Setup::new(520.0, 200.0).mode(mode);
            let mut stage = scene(setup, move |_, _| {
                let tab = Item::new("users", "users").marked(marked);
                Choice::tabs("tabs", "Tabs", vec![tab], 0).into_any_element()
            });
            let color = palette.warning;
            let warning = image::Rgba([color.r(), color.g(), color.b(), u8::MAX]);
            let picture = stage.picture();
            let dot = picture.pixels().filter(|pixel| **pixel == warning).count();
            assert_eq!(dot >= 12, marked, "{mode:?}: {dot}");
        }
    }
}

/// An arrow, Home and End go to an item as Tab goes to a control: it says why it cannot be used.
#[test]
fn an_item_that_a_key_reaches_says_why_it_is_disabled() {
    covers!(UI: "UX-083");
    for (before, keys) in [
        ("escape", "right right"),
        ("a", "end left"),
        ("secondary-b", "left left"),
        ("enter", "home right right"),
    ] {
        let mut stage = stage(
            |at| Choice::segments("view", "View", items(), at),
            &Log::default(),
        );
        stage.press("tab");
        stage.press(before);
        stage.press(keys);
        let focus = stage.tree().focused().unwrap().name.clone();
        assert_eq!(focus, "JSON", "{before}, {keys}");
        let shown = stage.picture();
        stage.press("escape");
        let away = stage.picture();
        assert_eq!(stage.tree().focused().unwrap().name, "JSON");
        assert_ne!(shown, away, "{before}, {keys}");
    }
}

#[test]
fn a_group_is_one_tab_stop_and_the_arrows_choose_in_it() {
    covers!(UI: "UX-081", "UX-121");
    let groups: [(Make, &str, &str); 3] = [
        (
            |at| Choice::radios("view", "View", items(), Some(at)),
            "RadioGroup",
            "RadioButton",
        ),
        (
            |at| Choice::segments("view", "View", items(), at),
            "RadioGroup",
            "RadioButton",
        ),
        (
            |at| Choice::tabs("view", "View", items(), at),
            "TabList",
            "Tab",
        ),
    ];
    for (make, group, role) in groups {
        let log = Log::default();
        let mut stage = stage(make, &log);
        let tree = stage.tree();
        assert_eq!(tree.problems(), Vec::<String>::new());
        let outer = tree.get(group, "View");
        assert!(tree.all(role).all(|item| tree.is_inside(item, outer)));
        assert_eq!(
            tree.all(role)
                .filter_map(|item| item.position)
                .collect::<Vec<_>>(),
            [1, 2, 3, 4]
        );
        assert_eq!(tree.get(role, "Tree").set_size, Some(4));

        let on = |stage: &mut Stage<Scene>| {
            let tree = stage.tree();
            let on: Vec<String> = tree
                .all(role)
                .filter(|item| {
                    item.selected == Some(true) || item.toggled.as_deref() == Some("True")
                })
                .map(|item| item.name.clone())
                .collect();
            (
                on.concat(),
                tree.focused()
                    .map(|node| node.name.clone())
                    .unwrap_or_default(),
            )
        };
        assert_eq!(stage.walk(true).len(), 1, "{group}");
        assert_eq!(on(&mut stage), ("Table".into(), "Table".into()));
        stage.press("right");
        assert_eq!(on(&mut stage), ("Tree".into(), "Tree".into()));
        // The disabled one is reached, to say why, and is not chosen.
        stage.press("right");
        assert_eq!(on(&mut stage), ("Tree".into(), "JSON".into()));
        stage.press("right right");
        assert_eq!(on(&mut stage), ("Table".into(), "Table".into()));
        stage.press("end");
        assert_eq!(on(&mut stage), ("Text".into(), "Text".into()));
        stage.click_on(role, "JSON");
        stage.click_on(role, "Tree");
        assert_eq!(on(&mut stage), ("Tree".into(), "Tree".into()));
        assert_eq!(
            log.take(),
            ["choose 1", "choose 3", "choose 0", "choose 3", "choose 1"]
                .map(String::from)
                .into_iter()
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn a_tab_closes_with_delete_the_middle_button_and_its_cross() {
    covers!(UI: "UX-021", "UX-121", "UX-369");
    let log = Log::default();
    let mut stage = stage(|at| Choice::tabs("view", "View", items(), at), &log);
    stage.press("tab delete");
    assert_eq!(log.take(), ["close 0"]);
    stage.repeat("delete");
    assert_eq!(log.take(), Vec::<String>::new(), "one press closes one");
    let tab = stage.node("Tab", "Tree");
    stage.click_with(
        tab.middle(),
        gpui::MouseButton::Middle,
        gpui::Modifiers::default(),
    );
    assert_eq!(log.take(), ["close 1"]);
    let right = tab.bounds.unwrap()[2];
    stage.click_at((right - 14.0, tab.middle().1));
    assert_eq!(log.take(), ["close 1"], "closing a tab does not choose it");
    // The second click of a double click is left out, and a third one is not.
    let none = gpui::Modifiers::default();
    for (at, button) in [
        (tab.middle(), gpui::MouseButton::Middle),
        ((right - 14.0, tab.middle().1), gpui::MouseButton::Left),
    ] {
        stage.advance(std::time::Duration::from_millis(600));
        for count in 1..=3 {
            stage.push(at, button, none, count);
            stage.release(at, button, none);
        }
        assert_eq!(log.take(), ["close 1", "close 1"], "{button:?}");
    }
}

#[test]
fn tabs_that_do_not_fit_scroll_to_the_chosen_one() {
    covers!(UI: "UX-021");
    let mut stage = Setup::new(300.0, 120.0).mount(|_, _| Many(0));
    assert!(stage.node("Tab", "Tab number 19").bounds.unwrap()[0] > 300.0);
    stage.press("tab end");
    let last = stage.node("Tab", "Tab number 19").bounds.unwrap();
    assert!(last[0] >= 0.0 && last[2] <= 300.0, "{last:?}");
}

struct Many(usize);

impl Render for Many {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let items = (0..20)
            .map(|at| Item::new(format!("{at}"), format!("Tab number {at}")))
            .collect();
        let choose = cx.listener(|this, at: &usize, _, cx| {
            this.0 = *at;
            cx.notify();
        });
        firecraft_gui::keys::root(
            Choice::tabs("tabs", "Open views", items, self.0)
                .on_choose(move |at, window, cx| choose(&at, window, cx)),
        )
    }
}

#[test]
fn a_tab_offers_a_menu_to_the_right_button_and_to_the_keyboard() {
    covers!(UI: "UX-028");
    let log = Log::default();
    let seen = log.clone();
    let mut stage = scene(Setup::new(520.0, 200.0), move |_, _| {
        let log = seen.clone();
        Choice::tabs("tabs", "Open", items(), 1)
            .on_menu(move |at, place, _, _| log.add(format!("menu {at} {}", place.is_some())))
            .into_any_element()
    });
    stage.press("tab shift-f10");
    assert_eq!(log.take(), ["menu 1 false"]);
    let tab = stage.node("Tab", "Text");
    stage.click_with(
        tab.middle(),
        gpui::MouseButton::Right,
        gpui::Modifiers::default(),
    );
    assert_eq!(log.take(), ["menu 3 true"]);
}
