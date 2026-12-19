//! Interface tests of accessibility on the component gallery: the tree walk and what each
//! control announces (UX-120), keyboard traversal, the focus ring and overlays (UX-121),
//! disabled reasons (UX-083), validation (UX-129), status without color alone (UX-123),
//! target sizes (UX-126, UX-044) and dialog sheets (UX-045).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use core::time::Duration;

use egui::accesskit::{Action, NodeId, Role};
use egui::{Id, Key, Modifiers, Rect, ViewportId};
use egui_kittest::Harness;
use egui_kittest::kittest::{AccessKitNode, NodeT as _, Queryable as _};
use firecraft_testkit::covers;
use firecraft_testkit::ui::keyboard::{focused, press, press_with, tab_through};
use firecraft_testkit::ui::tree::Facts;
use firecraft_testkit::ui::{Mount, fit_height, tree};
use firecraft_ui::appearance::{Appearance, Pointer, ThemeChoice};
use firecraft_ui::components::Environment;
use firecraft_ui::gallery::{self, GalleryState};
use firecraft_ui::tokens::color::Palette;

/// The reason every disabled sample in the gallery gives.
const REASON: &str = "Connect to a project first";

/// How long until the interface asks for its next frame; `Duration::MAX` when it waits for
/// input.
fn repaint_delay(harness: &Harness<'_, GalleryState>) -> Duration {
    harness
        .output()
        .viewport_output
        .get(&ViewportId::ROOT)
        .unwrap()
        .repaint_delay
}

/// The node of the tree with `id`.
fn node_with<'t>(harness: &'t Harness<'_, GalleryState>, id: NodeId) -> Option<AccessKitNode<'t>> {
    harness
        .root()
        .children_recursive()
        .map(|node| node.accesskit_node())
        .find(|node| node.locate().0 == id)
}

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
    // Every control that can take focus, disabled and busy ones included.
    let missed = walk.missed(&harness);
    assert!(missed.is_empty(), "Tab never reached: {missed:#?}");
    let reached = walk
        .reached
        .iter()
        .map(Id::accesskit_id)
        .collect::<Vec<_>>();
    let busy = visible_nodes(&harness)
        .into_iter()
        .filter(|node| node.role() == Role::Button && node.data().is_busy())
        .map(|node| node.locate().0)
        .collect::<Vec<_>>();
    assert!(busy.len() >= 4, "only {} busy buttons", busy.len());
    for id in &busy {
        assert!(reached.contains(id), "Tab never reached a busy button");
    }
    // Only the code fields keep Tab (to indent); Escape, then Tab, moves on from them.
    assert_eq!(
        walk.held.len(),
        2,
        "controls that held Tab: {:?}",
        walk.held
    );
    for id in &walk.held {
        let node = node_with(&harness, id.accesskit_id()).unwrap();
        assert_eq!(
            node.role(),
            Role::MultilineTextInput,
            "{}",
            tree::describe(&node)
        );
        assert_eq!(node.label().as_deref(), Some("Document"));
    }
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
fn the_focused_control_shows_a_ring_in_the_accent_color_of_each_theme() {
    covers!(UI: "UX-121", "UX-122");
    for (theme, dark) in [(ThemeChoice::Dark, true), (ThemeChoice::Light, false)] {
        let mut harness = gallery_at(Mount::new(1280.0).theme(theme));
        let id = focus_button(&mut harness, "Open dialog");
        let rect = rect_of(&harness, id);
        let image = firecraft_testkit::ui::render(&harness).unwrap();
        let accent = Palette::of(dark).accent;
        // Halfway through the ring's width, left of the control, at its middle.
        let offset = firecraft_ui::tokens::focus::OFFSET + firecraft_ui::tokens::focus::WIDTH * 0.5;
        let x = (rect.left() - offset).floor() as u32;
        let y = rect.center().y as u32;
        let pixel = image.get_pixel(x, y).0;
        assert_eq!(
            pixel,
            accent.to_array(),
            "{theme:?}: no focus ring at ({x}, {y})"
        );
    }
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
    // Every time it opens, not only the first.
    for opening in 1..=3 {
        focus_button(&mut harness, "Open confirmation");
        press(&mut harness, Key::Enter);
        let cancel = harness
            .query_all_by_role_and_label(Role::Button, "Cancel")
            .find(|node| node.is_focused());
        assert!(
            cancel.is_some(),
            "Cancel does not have the focus at opening {opening}"
        );
        press(&mut harness, Key::Escape);
        assert!(!dialog_named(&harness, "Delete this document?"));
    }
}

#[test]
fn giving_focus_back_behind_an_open_dialog_does_not_keep_asking_for_frames() {
    covers!(UI: "UX-121", "ARC-043");
    let mut harness = gallery(1280.0);
    let behind = focus_button(&mut harness, "Open peek");
    focus_button(&mut harness, "Open dialog");
    press(&mut harness, Key::Enter);
    assert!(dialog_named(&harness, "Rename connection"));
    // Focus is to go back to a control the open dialog covers: it waits, without a frame
    // of its own after the first few.
    firecraft_ui::focus::give_back(&harness.ctx, behind);
    let mut asked = 0;
    for _ in 0..12 {
        harness.step();
        if repaint_delay(&harness) != Duration::MAX {
            asked += 1;
        }
    }
    assert!(asked <= 3, "{asked} frames asked for while waiting");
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
    // The gallery shows one list open in place; the select's own list comes on top of it.
    let lists =
        |harness: &Harness<'_, GalleryState>| harness.query_all_by_role(Role::ListBox).count();
    let before = lists(&harness);
    press(&mut harness, Key::Enter);
    assert_eq!(lists(&harness), before + 1, "the select did not open");
    press(&mut harness, Key::Escape);
    assert_eq!(lists(&harness), before);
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
    // The reason first; a field's hint follows it. The sample menu's disabled item gives a
    // reason of its own.
    let reasons = [REASON, "The web app opens one window"];
    for (node, description) in &disabled {
        assert!(
            description
                .as_deref()
                .is_some_and(|text| reasons.iter().any(|reason| text.starts_with(reason))),
            "{node}: {description:?}"
        );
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

#[test]
fn a_disabled_field_or_select_is_announced_by_its_own_label() {
    covers!(UI: "UX-083", "UX-120");
    let harness = gallery(1280.0);
    for (role, name, description) in [
        (
            Role::TextInput,
            "Connection name",
            "Connect to a project first. Shown in tabs and the title bar",
        ),
        (Role::TextInput, "Search fields", REASON),
        (Role::MultilineTextInput, "Description", REASON),
        (Role::ComboBox, "Region", REASON),
        (Role::EditableComboBox, "Collection", REASON),
    ] {
        let found = visible_nodes(&harness)
            .into_iter()
            .filter(|node| node.role() == role && node.is_disabled())
            .map(|node| tree::facts(&node))
            .collect::<Vec<_>>();
        assert!(
            found.iter().any(
                |facts| facts.name == name && facts.description.as_deref() == Some(description)
            ),
            "no disabled {role:?} named {name:?} described {description:?}: {found:#?}"
        );
    }
}

/// What a control in the gallery must announce: its role, its name, and a fact about its
/// state (UX-120).
struct Expect {
    role: Role,
    name: &'static str,
    what: &'static str,
    holds: fn(&Facts) -> bool,
}

const EXPECTED: &[Expect] = &[
    Expect {
        role: Role::CheckBox,
        name: "Include subcollections",
        what: "checked",
        holds: |f| f.checked == Some(true),
    },
    Expect {
        role: Role::CheckBox,
        name: "Include metadata",
        what: "not checked",
        holds: |f| f.checked == Some(false),
    },
    Expect {
        role: Role::CheckBox,
        name: "Select all",
        what: "mixed",
        holds: |f| f.mixed,
    },
    Expect {
        role: Role::CheckBox,
        name: "Include subcollections",
        what: "disabled",
        holds: |f| f.disabled,
    },
    Expect {
        role: Role::Switch,
        name: "Live updates",
        what: "on",
        holds: |f| f.checked == Some(true),
    },
    Expect {
        role: Role::Switch,
        name: "Show hidden fields",
        what: "off",
        holds: |f| f.checked == Some(false),
    },
    Expect {
        role: Role::Switch,
        name: "Live updates",
        what: "disabled",
        holds: |f| f.disabled,
    },
    Expect {
        role: Role::RadioButton,
        name: "Ascending",
        what: "checked",
        holds: |f| f.checked == Some(true),
    },
    Expect {
        role: Role::RadioButton,
        name: "Descending",
        what: "not checked",
        holds: |f| f.checked == Some(false),
    },
    Expect {
        role: Role::RadioButton,
        name: "Table",
        what: "checked",
        holds: |f| f.checked == Some(true),
    },
    Expect {
        role: Role::RadioButton,
        name: "Tree",
        what: "not checked",
        holds: |f| f.checked == Some(false),
    },
    Expect {
        role: Role::RadioButton,
        name: "Table",
        what: "disabled",
        holds: |f| f.disabled,
    },
    Expect {
        role: Role::Tab,
        name: "Data",
        what: "selected",
        holds: |f| f.selected == Some(true),
    },
    Expect {
        role: Role::Tab,
        name: "Indexes",
        what: "not selected",
        holds: |f| f.selected == Some(false),
    },
    Expect {
        role: Role::Tab,
        name: "Rules",
        what: "disabled",
        holds: |f| f.disabled,
    },
    Expect {
        role: Role::ComboBox,
        name: "Region",
        what: "collapsed",
        holds: |f| f.expanded == Some(false),
    },
    Expect {
        role: Role::ComboBox,
        name: "Region",
        what: "disabled",
        holds: |f| f.disabled,
    },
    Expect {
        role: Role::EditableComboBox,
        name: "Collection",
        what: "invalid",
        holds: |f| f.invalid,
    },
    Expect {
        role: Role::ListBoxOption,
        name: "us-central1",
        what: "selected",
        holds: |f| f.selected == Some(true),
    },
    Expect {
        role: Role::ListBoxOption,
        name: "asia-east1",
        what: "not selected",
        holds: |f| f.selected == Some(false),
    },
    Expect {
        role: Role::Button,
        name: "Wrap lines",
        what: "pressed",
        holds: |f| f.checked == Some(true),
    },
    Expect {
        role: Role::Button,
        name: "Wrap lines",
        what: "not pressed",
        holds: |f| f.checked == Some(false),
    },
    Expect {
        role: Role::Button,
        name: "Show hidden fields",
        what: "pressed",
        holds: |f| f.checked == Some(true),
    },
    Expect {
        role: Role::Button,
        name: "Saving",
        what: "busy",
        holds: |f| f.busy,
    },
    Expect {
        role: Role::Button,
        name: "Add field",
        what: "disabled",
        holds: |f| f.disabled,
    },
    Expect {
        role: Role::TextInput,
        name: "Connection name",
        what: "invalid",
        holds: |f| f.invalid,
    },
    Expect {
        role: Role::TextInput,
        name: "Page size",
        what: "invalid",
        holds: |f| f.invalid,
    },
    Expect {
        role: Role::MultilineTextInput,
        name: "Description",
        what: "invalid",
        holds: |f| f.invalid,
    },
    Expect {
        role: Role::MenuItem,
        name: "Open in new window",
        what: "disabled",
        holds: |f| f.disabled,
    },
    Expect {
        role: Role::ProgressIndicator,
        name: "Exporting documents",
        what: "a value of 0.3 between 0 and 1",
        holds: |f| {
            f.value.is_some_and(|v| (v - 0.3).abs() < 1e-6)
                && f.range == Some((0.0, 1.0))
                && !f.busy
        },
    },
    Expect {
        role: Role::ProgressIndicator,
        name: "Counting documents",
        what: "busy, with no value",
        holds: |f| f.busy && f.value.is_none(),
    },
    Expect {
        role: Role::ProgressIndicator,
        name: "Loading",
        what: "busy",
        holds: |f| f.busy,
    },
    Expect {
        role: Role::Splitter,
        name: "Resize the tree",
        what: "a value within its range",
        holds: |f| match (f.value, f.range) {
            (Some(value), Some((min, max))) => min <= value && value <= max && min < max,
            _ => false,
        },
    },
];

#[test]
fn every_control_announces_its_role_name_and_state() {
    covers!(UI: "UX-120", "UX-081");
    let harness = gallery(1280.0);
    let facts = tree::all_facts(&harness);
    let mut failures = Vec::new();
    for expect in EXPECTED {
        let candidates = facts
            .iter()
            .filter(|(facts, _)| facts.role == Some(expect.role) && facts.name == expect.name)
            .collect::<Vec<_>>();
        if !candidates.iter().any(|(facts, _)| (expect.holds)(facts)) {
            failures.push(format!(
                "no {:?} {:?} that is {}; found {:#?}",
                expect.role, expect.name, expect.what, candidates
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
