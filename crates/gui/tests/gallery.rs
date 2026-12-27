//! Every component in every state, as pictures and as assistive technology reads it (UX-082).

use firecraft_gui::gallery::{Gallery, Page};
use firecraft_gui::theme::{Density, Mode, Pointer};
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};

/// The width and the height of the pictures, narrow and wide.
const SIZES: [(f32, f32); 2] = [(360.0, 1_500.0), (1_280.0, 900.0)];
const MODES: [(Mode, &str); 2] = [(Mode::Dark, "dark"), (Mode::Light, "light")];

fn gallery(page: Page, setup: Setup) -> Stage<Gallery> {
    let mut stage = setup.mount(|window, cx| Gallery::new(page, window, cx));
    stage.settle();
    stage
}

fn pictures(page: Page) {
    for (mode, theme) in MODES {
        for (width, height) in SIZES {
            // These pages are longer than the others and are shown whole.
            let height = match page {
                Page::Workbench => height + 700.0,
                Page::Fields => height + 1_100.0,
                _ => height,
            };
            let mut stage = gallery(page, Setup::new(width, height).mode(mode));
            stage.matches(&format!("{}-{theme}-{width}", page.id()));
        }
    }
}

#[test]
fn pictures_of_actions() {
    covers!(UI: "UX-080");
    pictures(Page::Actions);
}

#[test]
fn pictures_of_fields() {
    covers!(UI: "UX-080");
    pictures(Page::Fields);
}

#[test]
fn pictures_of_choices() {
    covers!(UI: "UX-080");
    pictures(Page::Choices);
}

#[test]
fn pictures_of_messages() {
    covers!(UI: "UX-080");
    pictures(Page::Messages);
}

#[test]
fn pictures_of_data() {
    covers!(UI: "UX-080");
    pictures(Page::Data);
}

#[test]
fn pictures_of_the_workbench() {
    covers!(UI: "UX-080");
    pictures(Page::Workbench);
}

#[test]
fn pictures_of_foundations() {
    covers!(UI: "UX-082");
    pictures(Page::Foundations);
}

/// Moves the focus with Tab to the button `name`, which comes into view.
fn go_to(stage: &mut Stage<Gallery>, name: &str) {
    for _ in 0..100 {
        stage.press("tab");
        let tree = stage.tree();
        if let Some(node) = tree
            .focused()
            .filter(|node| node.role == "Button" && node.name == name)
        {
            let id = node.id.clone();
            stage.settle();
            let tree = stage.tree();
            let [_, top, _, bottom] = tree
                .nodes
                .iter()
                .find(|node| node.id == id)
                .and_then(|node| node.bounds)
                .unwrap_or_default();
            let height = stage.picture().height();
            #[allow(clippy::cast_precision_loss, reason = "a picture is small")]
            let height = height as f32;
            assert!(
                top >= 48.0 && bottom <= height,
                "{name} is not in view: {top} to {bottom}"
            );
            return;
        }
    }
    let there = stage.tree();
    let _ = there.get("Button", name);
    assert!(
        there.nodes.is_empty(),
        "Tab does not reach the button {name}"
    );
}

#[test]
fn pictures_of_what_opens_over_the_view() {
    covers!(UI: "UX-080");
    for (mode, theme) in MODES {
        for (width, height) in [(360.0, 640.0), (1_280.0, 720.0)] {
            let setup = Setup::new(width, height).mode(mode);
            let mut stage = gallery(Page::Actions, setup);
            go_to(&mut stage, "Get started");
            stage.press("enter tab");
            stage.enter("Sample");
            stage.matches(&format!("dialog-{theme}-{width}"));

            let mut stage = gallery(Page::Actions, setup);
            go_to(&mut stage, "Actions");
            stage.press("enter down right down");
            stage.matches(&format!("menu-{theme}-{width}"));

            let mut stage = gallery(Page::Fields, setup);
            stage.scroll((width / 2.0, height / 2.0), (0.0, -5_000.0));
            stage.click_on("ComboBox", "Location");
            stage.matches(&format!("select-{theme}-{width}"));
        }
    }
}

#[test]
fn every_page_speaks_and_every_target_is_large_enough() {
    covers!(UI: "UX-081", "UX-044");
    for page in Page::ALL {
        for (density, pointer, least) in [
            (Density::Comfortable, Pointer::Fine, 23.9),
            (Density::Compact, Pointer::Fine, 23.9),
            (Density::Compact, Pointer::Coarse, 43.9),
        ] {
            for (width, height) in SIZES {
                let setup = Setup::new(width, height).density(density).pointer(pointer);
                let mut stage = gallery(page, setup);
                let tree = stage.tree();
                assert_eq!(tree.problems(), Vec::<String>::new(), "{page:?}");
                for node in tree.nodes.iter().filter(|node| {
                    node.takes_focus() || node.actions.iter().any(|action| action == "Click")
                }) {
                    // A bar is a pointer's tool of its own size (UX-126): a finger drags the
                    // content itself.
                    let least = if node.role == "ScrollBar" {
                        23.9
                    } else {
                        least
                    };
                    // The edge of a text field takes a press too, and is not part of its node.
                    let edge = if node.role.ends_with("Input") {
                        2.0
                    } else {
                        0.0
                    };
                    assert!(
                        node.width() >= least && node.height() + edge >= least,
                        "{page:?} {density:?} {pointer:?} {width}: {node} is too small"
                    );
                }
            }
        }
    }
}

#[test]
fn the_keyboard_reaches_every_control_of_every_page_and_comes_back() {
    covers!(UI: "UX-121", "QA-066");
    for page in Page::ALL {
        let mut stage = gallery(page, Setup::new(1_280.0, 900.0));
        let stops = stage.walk(true);
        let mut back = stage.walk(false);
        back.reverse();
        let names = |nodes: &[firecraft_testkit::gui::Node]| {
            let mut names: Vec<_> = nodes.iter().map(|node| node.id.clone()).collect();
            names.sort();
            names
        };
        assert_eq!(names(&stops), names(&back), "{page:?}");
        for control in [
            "Button",
            "CheckBox",
            "Switch",
            "TextInput",
            "ComboBox",
            "Grid",
        ] {
            let tree = stage.tree();
            for node in tree.all(control) {
                assert!(
                    stops.iter().any(|stop| stop.id == node.id),
                    "{node} is not reached"
                );
            }
        }
    }
}

#[test]
fn every_page_holds_together_at_every_scale() {
    covers!(UI: "UX-068", "UX-124");
    for page in Page::ALL {
        for zoom in [0.8, 2.0] {
            for width in [720.0, 1_280.0] {
                let mut stage = gallery(page, Setup::new(width, 900.0).zoom(zoom));
                let tree = stage.tree();
                assert_eq!(tree.problems(), Vec::<String>::new(), "{page:?} {zoom}");
                // So high that nothing has to be scrolled to.
                let mut stage = gallery(page, Setup::new(width, 30_000.0).zoom(zoom));
                let wrong = stage.tree().misplaced(width, 30_000.0);
                assert_eq!(wrong, Vec::<String>::new(), "{page:?} at {width}, {zoom}");
            }
        }
    }
    let mut stage = gallery(Page::Actions, Setup::new(1_280.0, 900.0).zoom(2.0));
    stage.matches("actions-dark-1280-zoomed");
}
