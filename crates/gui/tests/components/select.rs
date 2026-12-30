use std::time::Duration;

use firecraft_gui::components::Use;
use firecraft_gui::components::select::{Choice, Chosen, Select};
use firecraft_gui::keys;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use gpui::prelude::*;
use gpui::{Context, Entity, Subscription, Window, div};

pub struct Form {
    select: Entity<Select>,
    chosen: Vec<usize>,
    _events: Subscription,
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        keys::root(div().p_4().w_full().child(self.select.clone()))
    }
}

fn stage() -> Stage<Form> {
    Setup::new(360.0, 400.0).mount(|_, cx| {
        let mut options: Vec<Choice> = ["Iowa", "Belgium", "Finland"].map(Choice::new).into();
        options.push(Choice::new("Tokyo").disabled("Not offered."));
        options.extend((0..20).map(|at| Choice::new(format!("Zone {at}"))));
        let select = cx.new(|cx| Select::new("Location", options, Some(1), cx));
        let events = cx.subscribe(&select, |form: &mut Form, _, Chosen(at), _| {
            form.chosen.push(*at)
        });
        Form {
            select,
            chosen: Vec::new(),
            _events: events,
        }
    })
}

fn chosen(stage: &mut Stage<Form>) -> Vec<usize> {
    stage.change(|form, _, _| std::mem::take(&mut form.chosen))
}

fn now(stage: &mut Stage<Form>) -> String {
    stage
        .tree()
        .focused()
        .map(|node| node.name.clone())
        .unwrap_or_default()
}

#[test]
fn the_keys_open_it_and_choose() {
    covers!(UI: "UX-081", "UX-086", "UX-121");
    let mut stage = stage();
    stage.press("tab");
    let node = stage.node("ComboBox", "Location");
    assert_eq!(
        (node.value.as_str(), node.expanded, node.popup),
        ("Belgium", Some(false), true)
    );
    stage.press("enter");
    assert_eq!(now(&mut stage), "Belgium");
    let tree = stage.tree();
    assert_eq!(tree.problems(), Vec::<String>::new());
    assert_eq!(tree.get("ListBoxOption", "Belgium").selected, Some(true));
    assert_eq!(tree.get("ListBoxOption", "Belgium").set_size, Some(24));
    stage.press("down down enter");
    assert!(
        chosen(&mut stage).is_empty(),
        "a disabled option is not chosen"
    );
    assert_eq!(now(&mut stage), "Tokyo");
    stage.press("home up enter");
    assert_eq!(chosen(&mut stage), [0]);
    assert_eq!(now(&mut stage), "Location");
    assert_eq!(stage.node("ComboBox", "Location").value, "Iowa");
    stage.press("f space end escape");
    assert_eq!(chosen(&mut stage), Vec::<usize>::new());
    stage.press("f enter");
    assert_eq!(chosen(&mut stage), [2]);
}

/// A key that is held opened the list, or was pressed elsewhere: it does not choose as well.
#[test]
fn a_key_that_is_held_chooses_nothing() {
    covers!(UI: "UX-086", "UX-121");
    for key in ["enter", "space"] {
        let mut stage = stage();
        stage.press("tab");
        stage.hold(key);
        stage.repeat(key);
        assert_eq!(now(&mut stage), "Belgium", "{key}");
        stage.go_away_and_back();
        stage.repeat(key);
        stage.let_go(key);
        assert!(chosen(&mut stage).is_empty(), "{key}");
    }
    let mut stage = stage();
    stage.press("tab enter home");
    stage.hold("enter");
    stage.repeat("enter");
    assert_eq!(chosen(&mut stage), [0]);
    assert_eq!(now(&mut stage), "Location", "it is not opened again");
}

#[test]
fn the_pointer_opens_it_and_the_list_scrolls() {
    covers!(UI: "UX-083");
    let mut stage = stage();
    stage.click_on("ComboBox", "Location");
    let far = stage.node("ListBoxOption", "Zone 19");
    let list = stage.node("ListBox", "Location");
    assert!(far.bounds.unwrap()[3] > list.bounds.unwrap()[3]);
    stage.scroll(list.middle(), (0.0, -2_000.0));
    stage.click_on("ListBoxOption", "Zone 19");
    assert_eq!(chosen(&mut stage), [23]);
    stage.click_on("ComboBox", "Location");
    stage.click_at((350.0, 390.0));
    assert!(stage.tree().all("ListBox").next().is_none());
    stage.change(|form, window, cx| {
        form.select.update(cx, |select, cx| {
            select.set_usable(Use::Disabled("No.".into()), window, cx)
        });
    });
    stage.click_on("ComboBox", "Location");
    stage.press("enter down f");
    assert!(stage.tree().all("ListBox").next().is_none());
    assert_eq!(stage.node("ComboBox", "Location").description, "No.");
}

/// A list that is open closes when the select can no longer be used or gets other options: Enter
/// chooses nothing from it, and the focus is back on the select.
#[test]
fn an_open_list_closes_when_its_select_changes() {
    covers!(UI: "UX-121");
    let mut stage = stage();
    stage.press("tab enter down");
    stage.change(|form, window, cx| {
        form.select.update(cx, |select, cx| {
            select.set_usable(Use::Disabled("Read-only.".into()), window, cx);
        });
    });
    assert!(stage.tree().all("ListBox").next().is_none());
    assert_eq!(now(&mut stage), "Location");
    stage.press("enter");
    assert_eq!(chosen(&mut stage), Vec::<usize>::new());

    stage.change(|form, window, cx| {
        form.select.update(cx, |select, cx| {
            select.set_usable(Use::Ready, window, cx);
        });
    });
    stage.press("enter down");
    stage.change(|form, window, cx| {
        form.select.update(cx, |select, cx| {
            select.set(vec![Choice::new("Only")], None, window, cx);
        });
    });
    assert!(stage.tree().all("ListBox").next().is_none());
    assert_eq!(now(&mut stage), "Location");
    // Of two quick presses the second one chooses nothing in the list that the first one opened.
    stage.press("enter enter");
    assert_eq!(chosen(&mut stage), Vec::<usize>::new());
    stage.advance(Duration::from_millis(600));
    stage.press("enter");
    assert_eq!(chosen(&mut stage), [0]);
}

#[test]
fn an_open_list_is_as_wide_as_its_select_in_a_window_of_another_size() {
    covers!(UI: "UX-372");
    let mut stage = stage();
    stage.press("tab enter down");
    for width in [600.0, 360.0] {
        stage.resize_and_wait(width, 400.0);
        let tree = stage.tree();
        let right = |role| tree.get(role, "Location").bounds.unwrap()[2];
        let (list, select) = (right("ListBox"), right("ComboBox"));
        assert!((list - select).abs() < 4.0, "{width}: {list}, {select}");
        assert_eq!(now(&mut stage), "Finland", "{width}");
    }
}

/// The second line of an option and why it cannot be chosen are read as they are drawn.
#[test]
fn what_is_read_with_an_option_is_marked_as_it_is_drawn() {
    covers!("SEC-128");
    let mut stage = stage();
    stage.change(|form, window, cx| {
        form.select.update(cx, |select, cx| {
            let options = vec![
                Choice::new("One").detail("d\u{202e}e"),
                Choice::new("Two").disabled("r\u{200b}s"),
            ];
            select.set(options, None, window, cx);
        });
    });
    stage.press("tab enter");
    for (name, description) in [("One", "d□e"), ("Two", "r□s")] {
        assert_eq!(stage.node("ListBoxOption", name).description, description);
    }
}

#[test]
fn a_disabled_select_says_why_and_opens_nothing() {
    covers!(UI: "UX-083", "UX-081");
    let mut stage = stage();
    stage.press("tab");
    let before = stage.picture();
    stage.change(|form, window, cx| {
        form.select.update(cx, |select, cx| {
            select.set_usable(Use::Disabled("Not in this region.".into()), window, cx);
        });
    });
    stage.settle();
    let node = stage.node("ComboBox", "Location");
    assert!(node.disabled);
    assert_eq!(node.description, "Not in this region.");
    let [_, _, _, bottom] = node.bounds.unwrap();
    let after = stage.picture();
    let below = after.enumerate_pixels().filter(|(x, y, pixel)| {
        f64::from(*y) > f64::from(bottom) + 4.0 && before.get_pixel(*x, *y) != *pixel
    });
    assert!(below.count() > 50, "the reason is shown below it");
    stage.press("enter");
    assert_eq!(stage.tree().all("ListBoxOption").count(), 0);
    assert_eq!(chosen(&mut stage), Vec::<usize>::new());
}
