//! Interface tests of accessibility on the component gallery: the tree walk (UX-120), keyboard
//! traversal and overlays (UX-121), disabled reasons (UX-083), validation (UX-129), status
//! without color alone (UX-123), target sizes (UX-126, UX-044) and dialog sheets (UX-045).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use egui::accesskit::{Action, Role};
use egui::{Id, Key, Modifiers, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{AccessKitNode, NodeT as _, Queryable as _};
use firecraft_testkit::covers;
use firecraft_testkit::ui::keyboard::{focused, press, press_with, tab_through};
use firecraft_testkit::ui::{Mount, fit_height, tree};
use firecraft_ui::appearance::{Appearance, Pointer, ThemeChoice};
use firecraft_ui::components::Environment;
use firecraft_ui::gallery::{self, GalleryState};
use firecraft_ui::tokens::color::Palette;

/// The reason every disabled sample in the gallery gives.
const REASON: &str = "Connect to a project first";

fn gallery_at(mount: Mount) -> Harness<'static, GalleryState> {
    let mut harness = mount.still().build(GalleryState::default(), gallery::show);
    fit_height(&mut harness);
    harness
}

fn gallery(width: f32) -> Harness<'static, GalleryState> {
    gallery_at(Mount::new(width))
}

/// Every visible node of the tree.
fn visible_nodes<'t>(harness: &'t Harness<'_, GalleryState>) -> Vec<AccessKitNode<'t>> {
    harness
        .root()
        .children_recursive()
        .map(|node| node.accesskit_node())
        .filter(|node| {
            !core::iter::successors(Some(*node), AccessKitNode::parent).any(|n| n.is_hidden())
        })
        .collect()
}

fn rect_of(harness: &Harness<'_, GalleryState>, id: Id) -> Rect {
    harness.ctx.read_response(id).unwrap().rect
}

/// Gives keyboard focus to the button named `label` and returns its id.
fn focus_button(harness: &mut Harness<'_, GalleryState>, label: &str) -> Id {
    harness.get_by_role_and_label(Role::Button, label).focus();
    harness.run_ok();
    focused(harness).expect("the button takes focus")
}

fn dialog_named(harness: &Harness<'_, GalleryState>, name: &str) -> bool {
    harness
        .query_all_by_role(Role::Dialog)
        .any(|node| node.accesskit_node().label().as_deref() == Some(name))
}

#[test]
fn every_node_has_a_role_and_every_control_a_name() {
    covers!(UI: "UX-120", "UX-081", "QA-066");
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        for width in [360.0, 1280.0] {
            let harness = gallery_at(Mount::new(width).theme(theme));
            let problems = tree::problems(&harness);
            assert!(problems.is_empty(), "at {width}: {problems:#?}");
        }
    }
}

#[test]
fn tab_reaches_every_control_in_reading_order_without_a_trap() {
    covers!(UI: "UX-121", "PRD-010", "QA-066");
    let mut harness = gallery(1280.0);
    let walk = tab_through(&mut harness, 2000);
    assert!(
        walk.wrapped,
        "Tab did not come back round to the first control"
    );
    let missed = walk.missed(&harness);
    assert!(missed.is_empty(), "Tab never reached: {missed:#?}");
    // Only the code field keeps Tab (to indent); Escape, then Tab, moves on from it.
    assert_eq!(
        walk.held.len(),
        1,
        "controls that held Tab: {:?}",
        walk.held
    );
    // Reading order: down the page, or across to the next column of a group; never back up
    // to an earlier row on the same side.
    for pair in walk.reached.windows(2) {
        let (previous, next) = (rect_of(&harness, pair[0]), rect_of(&harness, pair[1]));
        assert!(
            next.center().y >= previous.top() || next.left() >= previous.right(),
            "focus went back up the page from {previous:?} to {next:?}"
        );
    }
}

#[test]
fn the_focused_control_shows_a_ring_in_the_accent_color() {
    covers!(UI: "UX-121");
    let mut harness = gallery(1280.0);
    let id = focus_button(&mut harness, "Open dialog");
    let rect = rect_of(&harness, id);
    let image = firecraft_testkit::ui::render(&harness).unwrap();
    let accent = Palette::of(true).accent;
    // Halfway through the ring's width, left of the control, at its middle.
    let offset = firecraft_ui::tokens::focus::OFFSET + firecraft_ui::tokens::focus::WIDTH * 0.5;
    let x = (rect.left() - offset).floor() as u32;
    let y = rect.center().y as u32;
    let pixel = image.get_pixel(x, y).0;
    assert_eq!(pixel, accent.to_array(), "no focus ring at ({x}, {y})");
}

#[test]
fn escape_closes_each_overlay_and_gives_focus_back_to_its_opener() {
    covers!(UI: "UX-121", "QA-066");
    let mut harness = gallery(1280.0);
    for (opener, title) in [
        ("Open dialog", "Rename connection"),
        ("Open confirmation", "Delete this document?"),
        ("Open peek", "orders/A1b2C3"),
    ] {
        let id = focus_button(&mut harness, opener);
        press(&mut harness, Key::Enter);
        assert!(
            dialog_named(&harness, title),
            "{opener} did not open {title}"
        );
        let problems = tree::problems(&harness);
        assert!(problems.is_empty(), "with {title} open: {problems:#?}");
        press(&mut harness, Key::Escape);
        assert!(
            !dialog_named(&harness, title),
            "Escape did not close {title}"
        );
        assert_eq!(
            focused(&harness),
            Some(id),
            "focus did not go back to {opener}"
        );
    }
}

#[test]
fn the_confirmation_gives_focus_to_the_safe_choice() {
    covers!(UI: "UX-121");
    let mut harness = gallery(1280.0);
    focus_button(&mut harness, "Open confirmation");
    press(&mut harness, Key::Enter);
    let cancel = harness
        .query_all_by_role_and_label(Role::Button, "Cancel")
        .find(|node| node.is_focused());
    assert!(cancel.is_some(), "Cancel does not have the focus");
}

#[test]
fn escape_closes_menus_and_gives_focus_back() {
    covers!(UI: "UX-121", "PRD-010", "QA-066");
    let mut harness = gallery(1280.0);

    let actions = focus_button(&mut harness, "Actions");
    press(&mut harness, Key::Enter);
    assert!(
        harness.query_by_role(Role::Menu).is_some(),
        "the menu did not open"
    );
    assert!(tree::problems(&harness).is_empty());
    press(&mut harness, Key::Escape);
    assert!(
        harness.query_by_role(Role::Menu).is_none(),
        "Escape did not close the menu"
    );
    assert_eq!(focused(&harness), Some(actions));

    // The context menu opens from the keyboard too (UX-028).
    let row = focus_button(&mut harness, "orders/A1b2C3");
    press_with(&mut harness, Modifiers::SHIFT, Key::F10);
    assert!(
        harness.query_by_role(Role::Menu).is_some(),
        "Shift+F10 did not open the menu"
    );
    press(&mut harness, Key::Escape);
    assert!(harness.query_by_role(Role::Menu).is_none());
    assert_eq!(focused(&harness), Some(row));

    // The select's list.
    let select = harness
        .query_all_by_role(Role::ComboBox)
        .find(|node| !node.accesskit_node().is_disabled())
        .unwrap();
    select.focus();
    harness.run_ok();
    let select = focused(&harness).unwrap();
    press(&mut harness, Key::Enter);
    assert!(
        harness.query_by_role(Role::ListBox).is_some(),
        "the select did not open"
    );
    press(&mut harness, Key::Escape);
    assert!(harness.query_by_role(Role::ListBox).is_none());
    assert_eq!(focused(&harness), Some(select));
}

#[test]
fn a_disabled_control_says_why_on_focus_and_on_hover() {
    covers!(UI: "UX-083");
    let mut harness = gallery(1280.0);
    let disabled = visible_nodes(&harness)
        .into_iter()
        .filter(|node| node.is_disabled() && egui::accessibility::is_input(node.role()))
        // A busy control says what it is doing in its label instead.
        .filter(|node| !node.data().is_busy())
        .map(|node| (tree::describe(&node), node.description()))
        .collect::<Vec<_>>();
    assert!(
        disabled.len() >= 10,
        "too few disabled samples: {disabled:#?}"
    );
    for (node, description) in &disabled {
        assert_eq!(description.as_deref(), Some(REASON), "{node}");
    }

    let shown = |harness: &Harness<'_, GalleryState>| harness.query_all_by_label(REASON).count();
    let before = shown(&harness);
    // Disabled controls stay in the keyboard order so that their reason can be read.
    let control = harness
        .query_all_by(|node| node.is_disabled() && !node.is_hidden() && node.role() == Role::Button)
        .next()
        .unwrap();
    assert!(
        control
            .accesskit_node()
            .data()
            .supports_action(Action::Focus)
    );
    control.focus();
    harness.run_ok();
    assert!(shown(&harness) > before, "no tooltip on focus");

    let mut harness = gallery(1280.0);
    let control = harness
        .query_all_by(|node| node.is_disabled() && !node.is_hidden() && node.role() == Role::Button)
        .next()
        .unwrap();
    control.hover();
    harness.run_ok();
    assert!(shown(&harness) > before, "no tooltip on hover");
}

#[test]
fn a_validation_error_is_text_next_to_its_field() {
    covers!(UI: "UX-129", "UX-123");
    let harness = gallery(1280.0);
    let message = "Use letters, digits and hyphens only";
    let field = harness
        .query_all_by_role(Role::TextInput)
        .map(|node| node.accesskit_node())
        .find(|node| node.data().invalid().is_some())
        .expect("an invalid field");
    assert_eq!(field.label().as_deref(), Some("Connection name"));
    assert_eq!(field.description().as_deref(), Some(message));
    let text = harness.get_by_label(message);
    let (field, text) = (
        field.raw_bounds().unwrap(),
        text.accesskit_node().raw_bounds().unwrap(),
    );
    assert!(
        text.y0 >= field.y1 && text.y0 - field.y1 < 16.0,
        "{text:?} is not below {field:?}"
    );
}

#[test]
fn status_and_environment_are_text_as_well_as_color() {
    covers!(UI: "UX-123");
    let harness = gallery(1280.0);
    for environment in Environment::ALL {
        let name = environment.name();
        assert!(
            harness.query_all_by_label(&name).next().is_some(),
            "no text for {name}"
        );
    }
    for status in harness.query_all_by_role(Role::Status) {
        let label = status.accesskit_node().label().unwrap_or_default();
        assert!(!label.trim().is_empty(), "a status without text");
    }
}

#[test]
fn targets_are_large_enough_for_the_pointer() {
    covers!(UI: "UX-126", "UX-044");
    for (pointer, minimum) in [(Pointer::Fine, 24.0), (Pointer::Coarse, 44.0)] {
        let appearance = Appearance {
            pointer,
            ..Appearance::default()
        };
        let harness = gallery_at(Mount::new(1280.0).appearance(appearance));
        let small = visible_nodes(&harness)
            .into_iter()
            .filter(|node| egui::accessibility::is_input(node.role()))
            .filter_map(|node| {
                let bounds = node.raw_bounds()?;
                let too_small = bounds.width() < minimum - 0.5 || bounds.height() < minimum - 0.5;
                too_small.then(|| tree::describe(&node))
            })
            .collect::<Vec<_>>();
        assert!(small.is_empty(), "smaller than {minimum}: {small:#?}");
    }
}

#[test]
fn a_dialog_is_a_full_screen_sheet_on_a_narrow_window() {
    covers!(UI: "UX-045");
    // A phone-sized window: the gallery runs far below it, and the sheet covers it.
    let mut harness = Mount::new(360.0)
        .height(640.0)
        .still()
        .build(GalleryState::default(), gallery::show);
    focus_button(&mut harness, "Open dialog");
    press(&mut harness, Key::Enter);
    let viewport = harness.ctx.content_rect();
    assert!(dialog_named(&harness, "Rename connection"));
    // The dialog's node has no bounds of its own; its area has.
    let area = harness
        .ctx
        .memory(|memory| memory.area_rect(Id::unique("gallery-dialog")))
        .unwrap();
    assert!(
        area.width() >= viewport.width() - 1.0,
        "{area:?} in {viewport:?}"
    );
    assert!(
        area.height() >= viewport.height() - 1.0,
        "{area:?} in {viewport:?}"
    );
    let dialog = egui::accesskit::Rect {
        x0: f64::from(area.left()),
        y0: f64::from(area.top()),
        x1: f64::from(area.right()),
        y1: f64::from(area.bottom()),
    };
    for action in ["Save", "Cancel"] {
        let visible = harness
            .query_all_by_role_and_label(Role::Button, action)
            .filter_map(|node| node.accesskit_node().raw_bounds())
            .any(|bounds| {
                bounds.x0 >= dialog.x0
                    && bounds.x1 <= dialog.x1
                    && bounds.y1 <= f64::from(viewport.bottom())
                    && bounds.y0 >= dialog.y0
            });
        assert!(visible, "{action} is not visible in the sheet");
    }
}
