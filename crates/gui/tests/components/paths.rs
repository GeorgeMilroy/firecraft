use std::collections::BTreeSet;

use firecraft_gui::components::paths::Paths;
use firecraft_gui::keys;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use gpui::prelude::*;
use gpui::{Context, Entity, Window, div};

const ALL: u64 = 500;

struct Page(Entity<Paths>);

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        keys::root(div().size_full().child(self.0.clone()))
    }
}

fn stage(paths: Vec<String>) -> Stage<Page> {
    Setup::new(360.0, 700.0)
        .mount(move |_, cx| Page(cx.new(|cx| Paths::new("All documents", &paths, cx))))
}

fn many() -> Vec<String> {
    (0..ALL).map(|at| format!("orders/{at:04}")).collect()
}

/// The path that the keys are on.
fn active(stage: &mut Stage<Page>) -> String {
    stage.tree().focused().unwrap().name.clone()
}

/// The paths that are built, whole.
fn built(stage: &mut Stage<Page>) -> Vec<String> {
    let tree = stage.tree();
    let items = tree.all("ListItem").map(|item| item.name.clone());
    items.collect()
}

/// Whether the item `name` lies in the list.
fn is_in_view(stage: &mut Stage<Page>, name: &str) -> bool {
    let tree = stage.tree();
    let [_, low, _, high] = tree.get("List", "All documents").bounds.unwrap();
    let [_, top, _, bottom] = tree.get("ListItem", name).bounds.unwrap();
    top >= low - 1.0 && bottom <= high + 1.0
}

#[test]
fn five_hundred_paths_are_no_higher_than_a_part_of_the_window_and_only_those_in_view_are_built() {
    covers!(UI: "UX-128", "UX-120", "UX-085");
    let mut stage = stage(many());
    let tree = stage.tree();
    assert_eq!(tree.problems(), Vec::<String>::new());
    assert!(tree.get("List", "All documents").height() <= 350.0);
    let first = tree.get("ListItem", "orders/0000");
    assert_eq!((first.position, first.set_size), (Some(1), Some(ALL)));
    assert!(tree.find("ScrollBar", "Documents").is_some());
    assert!(built(&mut stage).len() < 50);
    // The wheel leads to all of them too.
    stage.scroll((100.0, 100.0), (0.0, -100_000.0));
    stage.scroll((100.0, 100.0), (0.0, -100_000.0));
    assert!(is_in_view(&mut stage, "orders/0499"));
    assert!(built(&mut stage).len() < 60);
}

#[test]
fn the_keys_lead_to_every_path_and_bring_it_into_view() {
    covers!(UI: "UX-121", "UX-085");
    let mut stage = stage(many());
    stage.press("tab");
    assert_eq!(active(&mut stage), "orders/0000");
    for (keys, there) in [
        ("end", "orders/0499"),
        ("down", "orders/0499"),
        ("up", "orders/0498"),
        ("pageup", "orders/0488"),
        ("home", "orders/0000"),
        ("up", "orders/0000"),
        ("pagedown", "orders/0010"),
        ("down", "orders/0011"),
    ] {
        stage.press(keys);
        assert_eq!(active(&mut stage), there, "{keys}");
        assert!(is_in_view(&mut stage, there), "{keys}");
    }
    stage.press("home");
    let mut seen = BTreeSet::new();
    for _ in 0..ALL / 10 + 1 {
        seen.extend(built(&mut stage));
        stage.press("pagedown");
    }
    assert_eq!(seen.len() as u64, ALL);
}

#[test]
fn a_path_that_is_higher_than_the_list_is_gone_through_and_marked() {
    covers!(UI: "UX-121", "SEC-030");
    let long = format!("odd/{}", "b".repeat(4_000));
    let mut paths = many();
    paths[1].clone_from(&long);
    paths[2] = String::from("odd/a\u{202e}b\nodd/c");
    let mut stage = stage(paths);
    stage.press("tab");
    stage.press("down");
    let place = |stage: &mut Stage<Page>| {
        let tree = stage.tree();
        let [_, low, _, high] = tree.get("List", "All documents").bounds.unwrap();
        let item = tree.starting("ListItem", "odd/bbb");
        let [_, top, _, bottom] = item.bounds.unwrap();
        (top - low, bottom - high)
    };
    assert_eq!(active(&mut stage), long);
    assert!(place(&mut stage).0 >= -1.0, "it is shown from its start");
    let mut presses = 0..30;
    while active(&mut stage) == long {
        let below = place(&mut stage).1;
        stage.press("down");
        presses.next().expect("it goes no further");
        if active(&mut stage) != long {
            assert!(below <= 1.0, "its end was passed over");
        }
    }
    assert!(presses.len() < 28, "it was gone through at once");
    let shown = active(&mut stage);
    assert!(shown.starts_with("odd/a") && !shown.contains('\u{202e}'));
    // A line break in it writes no path of its own.
    let tree = stage.tree();
    let other = tree.get("ListItem", "orders/0003").height();
    let odd = tree.starting("ListItem", "odd/a").height();
    assert!((odd - other).abs() < 1.0);
}
