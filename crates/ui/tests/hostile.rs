//! Components given hostile numbers (ARC-004): not a number, either infinity, negative, zero
//! and huge values, wherever a component takes a number. None may panic, and each must still
//! draw something sensible: a value within its range, a size that is finite.
//!
//! These are table-driven unit tests rather than property tests: the workspace has no property
//! testing library, and the table holds the values that break floating-point code.

#![allow(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::float_cmp,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_testkit::covers;
use firecraft_testkit::ui::{Mount, used_rect};
use firecraft_ui::appearance::Appearance;
use firecraft_ui::components::layout::{self, Split, safe_limits};
use firecraft_ui::components::{TextArea, TextField, feedback};
use firecraft_ui::tokens::scale;

/// Values that break floating-point code.
const HOSTILE: [f32; 10] = [
    f32::NAN,
    f32::INFINITY,
    f32::NEG_INFINITY,
    -1.0,
    -0.0,
    0.0,
    f32::MIN_POSITIVE,
    1e-30,
    1e30,
    f32::MAX,
];

#[test]
fn splitter_limits_and_positions() {
    covers!("ARC-004");
    let mut limits = Vec::new();
    for start in HOSTILE {
        for end in HOSTILE {
            limits.push((start, end));
        }
    }
    // Inverted limits as well.
    limits.push((100.0, 10.0));
    let mounted = |start: f32, end: f32, position: f32, length: f32| {
        Mount::new(800.0).still().build(position, move |ui, at| {
            layout::splitter(ui, "Resize", Split::Horizontal, at, start..=end, length);
        })
    };
    for (start, end) in limits.iter().copied() {
        let (min, max) = safe_limits(&(start..=end));
        assert!(
            min.is_finite() && max.is_finite() && min <= max,
            "{start}..={end} gave {min}..={max}"
        );
        let at = *mounted(start, end, f32::NAN, f32::NAN).state();
        assert!((min..=max).contains(&at), "{start}..={end}: at {at}");
    }
    // Every position and length, between inverted limits and between limits that are not
    // numbers; then the keyboard, which must keep it within them too.
    for (start, end) in [(100.0, 10.0), (f32::NAN, f32::INFINITY), (0.0, f32::MAX)] {
        let (min, max) = safe_limits(&(start..=end));
        for position in HOSTILE {
            for length in [f32::NAN, f32::INFINITY, -5.0, 0.0, 40.0] {
                let at = *mounted(start, end, position, length).state();
                assert!(
                    at.is_finite() && (min..=max).contains(&at),
                    "{start}..={end} from {position}: at {at}"
                );
            }
            let mut harness = mounted(start, end, position, 40.0);
            harness.get_by_role(Role::Splitter).focus();
            harness.run_ok();
            for key in [egui::Key::ArrowRight, egui::Key::End, egui::Key::ArrowLeft] {
                harness.key_press(key);
                harness.run_ok();
                let at = *harness.state();
                assert!(
                    (min..=max).contains(&at),
                    "{start}..={end} after {key:?}: at {at}"
                );
            }
        }
    }
}

#[test]
fn progress_fractions() {
    covers!("ARC-004");
    for fraction in HOSTILE.into_iter().map(Some).chain([None, Some(2.0)]) {
        let harness = Mount::new(800.0).still().build((), move |ui, ()| {
            feedback::progress(ui, "Working", fraction);
        });
        let node = harness.get_by_role(Role::ProgressIndicator);
        let value = node.accesskit_node().data().numeric_value();
        match fraction {
            None => assert_eq!(value, None),
            Some(_) => {
                let value = value.unwrap();
                assert!(
                    (0.0..=1.0).contains(&value),
                    "{fraction:?} shown as {value}"
                );
            }
        }
        assert!(used_rect(&harness).unwrap().is_finite());
    }
}

#[test]
fn field_widths_and_area_rows() {
    covers!("ARC-004");
    for width in HOSTILE {
        let harness = Mount::new(800.0)
            .still()
            .build(String::from("text"), move |ui, text| {
                TextField::new("Name", text).width(width).show(ui);
            });
        let used = used_rect(&harness).unwrap();
        assert!(
            used.is_finite() && used.width() <= 800.0,
            "width {width}: {used:?}"
        );
    }
    for rows in [0, 1, usize::MAX] {
        let harness = Mount::new(800.0)
            .still()
            .build(String::from("text"), move |ui, text| {
                TextArea::new("Notes", text).rows(rows).show(ui);
                TextArea::code("Code", text).rows(rows).show(ui);
            });
        let used = used_rect(&harness).unwrap();
        assert!(
            used.is_finite() && used.height() < 10_000.0,
            "rows {rows}: {used:?}"
        );
    }
}

#[test]
fn skeleton_rows_counts() {
    covers!("ARC-004");
    for rows in [0, 1, usize::MAX] {
        let harness = Mount::new(800.0).still().build((), move |ui, ()| {
            feedback::skeleton_rows(ui, rows);
        });
        let used = used_rect(&harness).unwrap();
        assert!(
            used.is_finite() && used.height() < 10_000.0,
            "rows {rows}: {used:?}"
        );
    }
}

#[test]
fn interface_scales() {
    covers!("ARC-004");
    for asked in HOSTILE {
        let appearance = Appearance {
            scale: asked,
            ..Appearance::default()
        };
        let scale = appearance.clamped_scale();
        assert!(
            (scale::MIN..=scale::MAX).contains(&scale),
            "{asked} gave {scale}"
        );
        // Applying it, and zooming from it, stays in range as well.
        let mut zoomed = appearance;
        zoomed.zoom_in();
        zoomed.zoom_out();
        assert!((scale::MIN..=scale::MAX).contains(&zoomed.clamped_scale()));
        let harness = Mount::new(800.0)
            .appearance(appearance)
            .still()
            .build((), |ui, ()| {
                ui.label("Scaled");
            });
        assert!(harness.ctx.zoom_factor().is_finite());
    }
}
