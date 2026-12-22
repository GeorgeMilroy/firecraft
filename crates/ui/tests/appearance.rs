//! Interface tests of the appearance settings: themes (UX-060), switching without loss of
//! state (UX-061), density (UX-063), interface scale (UX-068, UX-124, PRD-009), reduced motion
//! (UX-125) and repainting only when something changes (ARC-043, ARC-062).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use core::time::Duration;

use egui::accesskit::Role;
use egui::{Key, Modifiers, Theme, ViewportId};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_testkit::covers;
use firecraft_testkit::ui::keyboard::focused;
use firecraft_testkit::ui::{Mount, fit_height, render, tree, used_rect};
use firecraft_ui::appearance::{Appearance, Apply as _, Density, Motion, ThemeChoice};
use firecraft_ui::components::{Button, feedback};
use firecraft_ui::gallery::{self, GalleryState};
use firecraft_ui::tokens::color::Palette;

/// The gallery, with the appearance in its state so that the zoom shortcuts can change it.
type Settings = (GalleryState, Appearance);

fn settings_app(ui: &mut egui::Ui, (state, appearance): &mut Settings) {
    appearance.handle_shortcuts(ui.ctx());
    gallery::show(ui, state);
}

fn is_dark<State>(harness: &Harness<'_, State>) -> bool {
    harness.ctx.global_style().visuals.dark_mode
}

/// How long until the interface asks for its next frame; `Duration::MAX` when it waits for
/// input.
fn repaint_delay<State>(harness: &Harness<'_, State>) -> Duration {
    harness
        .output()
        .viewport_output
        .get(&ViewportId::ROOT)
        .unwrap()
        .repaint_delay
}

#[test]
fn light_dark_and_system_themes_with_system_followed_live() {
    covers!(UI: "UX-060", "PRD-008");
    for (system, dark) in [(Theme::Dark, true), (Theme::Light, false)] {
        let mount = Mount::new(800.0)
            .theme(ThemeChoice::System)
            .system_theme(system);
        let harness = mount.build(GalleryState::default(), gallery::show);
        assert_eq!(is_dark(&harness), dark, "System on a {system:?} system");
    }
    // System is the default, and follows a change while running.
    assert_eq!(Appearance::default().theme, ThemeChoice::System);
    let mut harness = Mount::new(800.0)
        .system_theme(Theme::Dark)
        .build(GalleryState::default(), gallery::show);
    assert!(is_dark(&harness));
    harness.input_mut().system_theme = Some(Theme::Light);
    harness.run_ok();
    assert!(!is_dark(&harness), "did not follow the system to light");
    // An explicit choice ignores the system.
    for (choice, dark) in [(ThemeChoice::Light, false), (ThemeChoice::Dark, true)] {
        let harness = Mount::new(800.0)
            .theme(choice)
            .system_theme(if dark { Theme::Light } else { Theme::Dark })
            .build(GalleryState::default(), gallery::show);
        assert_eq!(is_dark(&harness), dark, "{choice:?}");
    }
}

#[test]
fn switching_theme_density_and_scale_keeps_state_and_focus() {
    covers!(UI: "UX-061");
    let mut harness = Mount::new(1280.0).build(GalleryState::default(), gallery::show);
    let field = harness
        .query_all_by_role_and_label(Role::TextInput, "Connection name")
        .find(|node| !node.accesskit_node().is_disabled() && !node.accesskit_node().is_hidden())
        .unwrap();
    field.focus();
    harness.run_ok();
    let field = focused(&harness).unwrap();
    harness.key_press(Key::End);
    harness.event(egui::Event::Text(String::from("-eu")));
    harness.run_ok();
    assert_eq!(harness.state().text, "orders-prod-eu");

    let changed = Appearance {
        theme: ThemeChoice::Light,
        density: Density::Compact,
        scale: 1.5,
        ..Appearance::default()
    };
    changed.apply(&harness.ctx);
    harness.run_ok();
    assert!(!is_dark(&harness));
    assert!((harness.ctx.zoom_factor() - 1.5).abs() < 1e-6);
    assert_eq!(harness.state().text, "orders-prod-eu");
    assert_eq!(focused(&harness), Some(field), "the field lost focus");
}

#[test]
fn compact_density_makes_controls_and_rows_lower() {
    covers!(UI: "UX-063");
    // A control and a menu row, each by role and name.
    let height = |density, role, name: &str| {
        let mut harness = Mount::new(1280.0)
            .density(density)
            .build(GalleryState::default(), gallery::show);
        fit_height(&mut harness);
        let node = harness
            .query_all_by_role_and_label(role, name)
            .find(|node| !node.accesskit_node().is_hidden())
            .unwrap();
        node.accesskit_node().raw_bounds().unwrap().height()
    };
    for (role, name, comfortable, compact) in [
        (Role::Button, "Open dialog", 32.0, 24.0),
        (Role::MenuItem, "Rename", 32.0, 24.0),
    ] {
        let tall = height(Density::Comfortable, role, name);
        let low = height(Density::Compact, role, name);
        assert!(
            (tall - comfortable).abs() < 0.5,
            "{name}: comfortable {tall}"
        );
        assert!((low - compact).abs() < 0.5, "{name}: compact {low}");
    }
}

#[test]
fn the_scale_follows_the_setting_and_the_shortcuts_within_80_to_200_percent() {
    covers!(UI: "UX-068");
    let mut harness = Mount::new(800.0).build(
        (GalleryState::default(), Appearance::default()),
        settings_app,
    );
    let zoom = |harness: &Harness<'_, Settings>| harness.ctx.zoom_factor();
    let press = |harness: &mut Harness<'_, Settings>, key| {
        harness.key_press_modifiers(Modifiers::COMMAND, key);
        harness.run_ok();
    };
    press(&mut harness, Key::Plus);
    assert!((zoom(&harness) - 1.1).abs() < 1e-5, "{}", zoom(&harness));
    for _ in 0..20 {
        press(&mut harness, Key::Plus);
    }
    assert!((zoom(&harness) - 2.0).abs() < 1e-5, "{}", zoom(&harness));
    for _ in 0..20 {
        press(&mut harness, Key::Minus);
    }
    assert!((zoom(&harness) - 0.8).abs() < 1e-5, "{}", zoom(&harness));
    press(&mut harness, Key::Num0);
    assert!((zoom(&harness) - 1.0).abs() < 1e-5, "{}", zoom(&harness));
    assert!((harness.state().1.scale - 1.0).abs() < 1e-5);

    // The setting is clamped and rounded to a step.
    for (asked, got) in [(0.5, 0.8), (1.26, 1.3), (3.0, 2.0)] {
        let appearance = Appearance {
            scale: asked,
            ..Appearance::default()
        };
        assert!((appearance.clamped_scale() - got).abs() < 1e-5, "{asked}");
    }
}

/// The narrowest layout width components are judged at, in interface points (spec 006,
/// section 5). Below it, sideways scrolling is the shell's to provide.
const NARROWEST_LAYOUT: f32 = 360.0;

#[test]
fn no_clipping_overlap_or_lost_control_from_80_to_200_percent() {
    covers!(UI: "UX-124", "PRD-009");
    // The layout width is the window's width divided by the scale: at 200% a window of 720
    // screen points lays out 360 interface points. Components are judged from the narrowest
    // layout width up, at every scale.
    let cases = [
        (360.0, 0.8),
        (360.0, 1.0),
        (720.0, 2.0),
        (1280.0, 1.5),
        (3840.0, 0.8),
        (3840.0, 2.0),
    ];
    for (width, scale) in cases {
        let layout = width / scale;
        assert!(
            layout >= NARROWEST_LAYOUT,
            "{width} at {scale} lays out {layout}"
        );
        let mut harness = Mount::new(width)
            .scale(scale)
            .still()
            .build(GalleryState::default(), gallery::show);
        fit_height(&mut harness);
        let content = harness.ctx.content_rect();
        let used = used_rect(&harness).unwrap();
        assert!(
            used.right() <= content.right() + 0.5,
            "{width} at {scale}: content runs to {} of {}",
            used.right(),
            content.right()
        );
        let problems = tree::problems(&harness);
        assert!(problems.is_empty(), "{width} at {scale}: {problems:#?}");
        let controls = tree::focusable(&harness);
        let bounds = harness
            .root()
            .children_recursive()
            .map(|node| node.accesskit_node())
            .filter(|node| controls.iter().any(|(id, _)| *id == node.locate().0))
            .filter_map(|node| Some((node.raw_bounds()?, tree::describe(&node))))
            .collect::<Vec<_>>();
        // A control wholly inside another is part of it by design: the clear button at the
        // end of a search field, the suggestions button of a combo box. Any other overlap
        // hides part of a control.
        let inside = |a: &egui::accesskit::Rect, b: &egui::accesskit::Rect| {
            a.x0 >= b.x0 - 0.5 && a.x1 <= b.x1 + 0.5 && a.y0 >= b.y0 - 0.5 && a.y1 <= b.y1 + 0.5
        };
        for (index, (a, name_a)) in bounds.iter().enumerate() {
            for (b, name_b) in bounds.iter().skip(index + 1) {
                let overlap_x = a.x1.min(b.x1) - a.x0.max(b.x0);
                let overlap_y = a.y1.min(b.y1) - a.y0.max(b.y0);
                assert!(
                    overlap_x <= 1.0 || overlap_y <= 1.0 || inside(a, b) || inside(b, a),
                    "{width} at {scale}: {name_a} overlaps {name_b}"
                );
            }
        }
    }
}

#[test]
fn reduced_motion_removes_transitions_and_stills_the_spinner() {
    covers!(UI: "UX-125");
    let mut harness = Mount::new(800.0)
        .still()
        .build(GalleryState::default(), gallery::show);
    // The whole gallery on screen, the spinner and the indeterminate bar with it: a control
    // out of view draws nothing and so proves nothing.
    fit_height(&mut harness);
    let content = harness.ctx.content_rect();
    for (role, name) in [
        (Role::ProgressIndicator, "Loading"),
        (Role::ProgressIndicator, "Counting documents"),
    ] {
        let bounds = harness
            .get_by_role_and_label(role, name)
            .accesskit_node()
            .raw_bounds()
            .unwrap();
        assert!(
            bounds.y1 <= f64::from(content.bottom()),
            "{name} is not on screen"
        );
    }
    assert!(harness.ctx.global_style().animation_time.abs() < f32::EPSILON);
    harness.step();
    assert_eq!(repaint_delay(&harness), Duration::MAX);

    let moving = Mount::new(800.0).build(GalleryState::default(), gallery::show);
    assert!(moving.ctx.global_style().animation_time > 0.0);
}

#[test]
fn reduced_motion_keeps_an_indeterminate_bar_unlike_a_determinate_one() {
    covers!(UI: "UX-125");
    // Still, an indeterminate bar is dashed from end to end; a bar that is 30% done is one
    // block. Counted along the middle of the bar: the runs of the fill color.
    let runs = |fraction: Option<f32>| {
        let harness = Mount::new(800.0).still().build((), move |ui, ()| {
            feedback::progress(ui, "Working", fraction);
        });
        let bounds = harness
            .get_by_role(Role::ProgressIndicator)
            .accesskit_node()
            .raw_bounds()
            .unwrap();
        let image = render(&harness).unwrap();
        let fill = Palette::of(true).accent.to_array();
        let y = ((bounds.y0 + bounds.y1) / 2.0) as u32;
        let (mut runs, mut last_end, mut inside) = (0, 0, false);
        for x in (bounds.x0.ceil() as u32)..(bounds.x1.floor() as u32) {
            let filled = image.get_pixel(x, y).0 == fill;
            if filled && !inside {
                runs += 1;
            }
            if filled {
                last_end = x;
            }
            inside = filled;
        }
        let reach = f64::from(last_end) - bounds.x0;
        (runs, reach / (bounds.x1 - bounds.x0))
    };
    let (dashes, reach) = runs(None);
    assert!(dashes >= 8, "{dashes} dashes");
    assert!(reach > 0.9, "the dashes reach {reach:.2} of the bar");
    let (blocks, _) = runs(Some(0.3));
    assert_eq!(blocks, 1);
}

#[test]
fn the_whole_gallery_is_idle_without_input_in_either_motion_setting() {
    covers!("ARC-043", "ARC-062");
    for motion in [Motion::Full, Motion::Reduced] {
        let appearance = Appearance {
            motion,
            ..Appearance::default()
        };
        // Without the samples whose job is to move (the busy buttons, the spinner and the
        // indeterminate bar); everything else must sit still.
        let state = GalleryState {
            show_animated: false,
            ..GalleryState::default()
        };
        let mut harness = Mount::new(1280.0)
            .appearance(appearance)
            .build(state, gallery::show);
        fit_height(&mut harness);
        let mut asked = Vec::new();
        for frame in 0..20 {
            harness.step();
            if repaint_delay(&harness) != Duration::MAX {
                asked.push(frame);
            }
        }
        assert!(
            asked.is_empty(),
            "{motion:?}: frames asked for without input after frames {asked:?}"
        );
    }
}

#[test]
fn an_idle_interface_asks_for_no_frames() {
    covers!("ARC-043");
    // Controls at rest, with full motion: nothing to draw until input arrives.
    let harness = Mount::new(800.0).build((), |ui, ()| {
        Button::primary("Save").show(ui);
        Button::new("Cancel").show(ui);
    });
    assert_eq!(repaint_delay(&harness), Duration::MAX);

    // A spinner asks for frames while on screen, and stops when scrolled out of view.
    let visible = Mount::new(800.0).build((), |ui, ()| {
        feedback::spinner(ui, "Loading");
    });
    assert!(repaint_delay(&visible) < Duration::from_secs(1));
    let hidden = Mount::new(800.0).height(200.0).build((), |ui, ()| {
        ui.add_space(400.0);
        feedback::spinner(ui, "Loading");
    });
    assert_eq!(repaint_delay(&hidden), Duration::MAX);
}
