//! Every component in every state, as pictures and as assistive technology reads it (UX-082).

use firecraft_gui::gallery::{Gallery, Page};
use firecraft_gui::theme::{Density, Mode, Pointer, Theme};
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Setup, Stage};
use gpui::{Modifiers, MouseButton};
use image::RgbaImage;
use image::imageops::crop_imm;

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

/// The pages with the controls and the rows that are lower in this density.
#[test]
fn pictures_in_the_compact_density() {
    covers!(UI: "UX-080");
    for page in [Page::Actions, Page::Choices, Page::Data] {
        for (mode, theme) in MODES {
            let (width, height) = SIZES[1];
            let setup = Setup::new(width, height).mode(mode);
            let mut stage = gallery(page, setup.density(Density::Compact));
            stage.matches(&format!("{}-compact-{theme}-{width}", page.id()));
        }
    }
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

/// What `picture` shows at `at`, with the ring around it, but not what stands under it: the name of
/// the state.
fn around(picture: &RgbaImage, at: [f32; 4]) -> RgbaImage {
    const RING: f32 = 5.0;
    let [left, top, right, bottom] = at;
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a place in a picture"
    )]
    let place = |value: f32| value.max(0.0).round() as u32;
    let (x, y) = (place(left - RING), place(top - RING));
    let (width, height) = (place(right - left + 2.0 * RING), place(bottom - top + RING));
    crop_imm(picture, x, y, width, height).to_image()
}

/// The ring of the control that has the focus, by the pixels that a user sees.
#[test]
fn the_control_in_focus_has_a_ring_in_the_accent_colour_of_each_theme() {
    covers!(UI: "UX-121", "UX-122");
    let mut seen = Vec::new();
    for (mode, _) in MODES {
        let mut stage = gallery(Page::Actions, Setup::new(1_280.0, 900.0).mode(mode));
        go_to(&mut stage, "Filter");
        let accent = stage.change(|_, _, cx| Theme::of(cx).colors.accent);
        let accent = [accent.r, accent.g, accent.b].map(|part| (part * 255.0).round());
        // The page draws rings around its specimens too.
        let (x, y) = stage.node("Button", "Filter").middle();
        let rings = stage.rings();
        let holds = |ring: &&[f32; 4]| ring[0] < x && x < ring[2] && ring[1] < y && y < ring[3];
        let [left, top, _, bottom] = *rings.iter().find(holds).expect("it has a ring");
        let picture = stage.picture();
        // Its line crosses the row of pixels at half its height, at its left side.
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a place in a picture"
        )]
        let (left, y) = (left.round() as u32, f32::midpoint(top, bottom) as u32);
        let row: Vec<_> = (left.saturating_sub(4)..left.saturating_add(4))
            .map(|x| picture.get_pixel(x, y).0.map(f32::from))
            .collect();
        let is_accent = |[red, green, blue, _]: &[f32; 4]| {
            let parts = [red, green, blue].into_iter().zip(accent);
            parts
                .into_iter()
                .all(|(drawn, wanted)| (drawn - wanted).abs() <= 2.0)
        };
        assert!(
            row.iter().any(is_accent),
            "{mode:?}: {row:?}, not {accent:?}"
        );
        seen.push(accent);
    }
    assert_ne!(seen[0], seen[1], "each theme has its own");
}

/// The states that a control says it is in.
#[derive(Clone, Copy, Debug)]
enum State {
    Rest,
    Chosen,
    Partly,
    Disabled,
    Invalid,
    Busy,
}

impl State {
    fn is_of(self, node: &Node) -> bool {
        let chosen = node.toggled.as_deref() == Some("True") || node.selected == Some(true);
        let partly = node.toggled.as_deref() == Some("Mixed");
        match self {
            Self::Rest => !(chosen || partly || node.disabled || node.invalid || node.busy),
            Self::Chosen => chosen,
            Self::Partly => partly,
            Self::Disabled => node.disabled,
            Self::Invalid => node.invalid,
            Self::Busy => node.busy,
        }
    }
}

/// Every state that a component can say it is in is on its page: one that is missing would not be
/// seen in a picture.
#[test]
fn the_gallery_has_every_state_that_each_component_can_say() {
    use State::{Busy, Chosen, Disabled, Invalid, Partly, Rest};
    const REQUIRED: &[(Page, &str, &[State])] = &[
        (Page::Actions, "Button", &[Rest, Chosen, Disabled, Busy]),
        (Page::Actions, "MenuItem", &[Rest, Disabled]),
        (Page::Actions, "MenuItemCheckBox", &[Chosen]),
        (Page::Fields, "TextInput", &[Rest, Disabled, Invalid, Busy]),
        (Page::Fields, "ComboBox", &[Rest, Disabled, Invalid, Busy]),
        (
            Page::Choices,
            "CheckBox",
            &[Rest, Chosen, Partly, Disabled, Invalid, Busy],
        ),
        (Page::Choices, "Switch", &[Rest, Chosen, Disabled, Busy]),
        (Page::Choices, "RadioButton", &[Rest, Chosen, Disabled]),
        (Page::Choices, "RadioGroup", &[Rest, Invalid]),
        (Page::Choices, "Tab", &[Rest, Chosen, Disabled]),
    ];
    covers!(UI: "UX-080", "UX-082");
    let mut missing = Vec::new();
    for (page, role, states) in REQUIRED {
        let mut stage = gallery(*page, Setup::new(1_280.0, 3_000.0));
        if role.starts_with("MenuItem") {
            stage.click_on("Button", "Actions");
        }
        let tree = stage.tree();
        for state in *states {
            if !tree.all(role).any(|node| state.is_of(node)) {
                missing.push(format!("{role} {state:?}"));
            }
        }
    }
    assert!(missing.is_empty(), "not in the gallery: {missing:#?}");
}

/// The states in which a button and a toggle are drawn side by side all look different, and so does
/// each control when it is pointed at, pressed and reached with the keyboard.
#[test]
fn every_state_of_a_control_looks_different() {
    covers!(UI: "UX-080");
    for (mode, _) in MODES {
        let setup = Setup::new(1_280.0, 3_000.0).mode(mode);
        let mut stage = gallery(Page::Actions, setup);
        let picture = stage.picture();
        let tree = stage.tree();
        for name in ["Primary", "Secondary", "Quiet", "Danger", "Settings"] {
            let drawn: Vec<RgbaImage> = tree
                .all("Button")
                .filter(|node| node.name == name)
                .map(|node| around(&picture, node.bounds.unwrap()))
                .collect();
            // At rest, hovered, pressed, in focus, disabled and busy.
            assert_eq!(drawn.len(), 6, "{name}");
            for (at, one) in drawn.iter().enumerate() {
                let same = drawn.iter().take(at).position(|other| other == one);
                assert_eq!(
                    same, None,
                    "{name}, {mode:?}: state {at} looks like this one"
                );
            }
        }
        // A field has no pressed state, and Tab goes to the chosen one of a group.
        for (page, role, name, stop, is_pressed) in [
            (Page::Actions, "Button", "Filter", "Filter", true),
            (Page::Actions, "Button", "Actions", "Actions", true),
            (Page::Fields, "TextInput", "Name", "Name", false),
            (Page::Fields, "ComboBox", "Location", "Location", true),
            (
                Page::Choices,
                "CheckBox",
                "Show hidden collections",
                "Show hidden collections",
                true,
            ),
            (
                Page::Choices,
                "Switch",
                "Listen for changes",
                "Listen for changes",
                true,
            ),
            (
                Page::Choices,
                "RadioButton",
                "Ask every time",
                "Ask before deleting",
                true,
            ),
            (Page::Choices, "RadioButton", "Tree", "Table", true),
        ] {
            let look = |name: &str, lead: &dyn Fn(&mut Stage<Gallery>, &Node)| {
                let mut stage = gallery(page, setup);
                let tree = stage.tree();
                let node = tree
                    .all(role)
                    .find(|node| node.name == name && !node.disabled)
                    .unwrap_or_else(|| panic!("{page:?} has no {role} {name}"))
                    .clone();
                lead(&mut stage, &node);
                around(&stage.picture(), node.bounds.unwrap())
            };
            let rest = look(name, &|_, _| ());
            let hovered = look(name, &|stage, node| stage.hover(node));
            let pressed = look(name, &|stage, node| {
                stage.hover(node);
                stage.push(node.middle(), MouseButton::Left, Modifiers::default(), 1);
            });
            let focused = look(stop, &|stage, node| {
                for _ in 0..200 {
                    stage.step("tab");
                    if stage.tree().focused().is_some_and(|it| it.id == node.id) {
                        return;
                    }
                }
                panic!("{node} is not reached");
            });
            let told = format!("{role} {name}, {mode:?}");
            assert!(rest != hovered, "{told}: no sign of the pointer");
            assert!(
                look(stop, &|_, _| ()) != focused,
                "{told}: no sign of the focus"
            );
            assert!(
                !is_pressed || pressed != hovered,
                "{told}: no sign of the press"
            );
        }
    }
}
