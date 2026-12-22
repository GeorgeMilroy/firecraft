//! The interface test harness (QA-065, QA-066), behind the `ui` feature.
//!
//! It mounts interface code in egui's test harness at a chosen width, theme, density and scale,
//! with FireCraft's fonts, focus ring and appearance installed as the app installs them; walks
//! the accessibility tree ([`tree`]); drives the keyboard ([`keyboard`]); and takes image
//! snapshots rendered on the CPU ([`render`]), so that they are the same on every platform.
//!
//! Snapshots are PNG files under the testing crate's `tests/snapshots`. A test fails when its
//! image differs from the committed one, when the committed one is missing, or when the two
//! differ in size; it then writes `<name>.new.png` and, for differing pixels, `<name>.diff.png`
//! next to it (both ignored by git), the second showing the differing pixels in red. To accept
//! a change, run the tests locally with `UPDATE_SNAPSHOTS=1` (or `force` to rewrite every
//! image), look at every changed image, and commit them. A run with `CI` set refuses to update:
//! images are accepted by a person, not written by the pipeline. Snapshots are stored with the
//! best PNG compression.

pub mod keyboard;
pub mod render;
pub mod tree;

use egui::{CornerRadius, Id, LayerId, Rect, Theme, Ui, Vec2};
use egui_kittest::Harness;
use firecraft_ui::appearance::{Appearance, Apply as _, Density, Motion, ThemeChoice};

pub use crate::snapshot::{CHANNEL_TOLERANCE, Difference, SnapshotError};
pub use egui_kittest;
pub use render::{CpuRenderer, SharedRenderer};

/// How many frames a harness may run before an interface that keeps asking for frames fails
/// the test. A settled interface needs two or three (ARC-043).
pub const MAX_STEPS: u64 = 8;

/// The height a harness starts with before [`fit_height`] fits it to the content, in points.
pub const START_HEIGHT: f32 = 800.0;

/// Where interface code is mounted, and how it looks.
#[derive(Clone, Copy, Debug)]
pub struct Mount {
    /// Window width, in screen points (before the interface scale).
    pub width: f32,
    /// Window height, in screen points (before the interface scale).
    pub height: f32,
    pub appearance: Appearance,
    /// The theme the system reports, which [`ThemeChoice::System`] follows.
    pub system_theme: Theme,
}

impl Mount {
    /// A window `width` points wide, in the default appearance, on a system in dark mode.
    #[must_use]
    pub fn new(width: f32) -> Self {
        Self {
            width,
            height: START_HEIGHT,
            appearance: Appearance::default(),
            system_theme: Theme::Dark,
        }
    }

    #[must_use]
    pub const fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    #[must_use]
    pub const fn appearance(mut self, appearance: Appearance) -> Self {
        self.appearance = appearance;
        self
    }

    #[must_use]
    pub const fn theme(mut self, theme: ThemeChoice) -> Self {
        self.appearance.theme = theme;
        self
    }

    #[must_use]
    pub const fn density(mut self, density: Density) -> Self {
        self.appearance.density = density;
        self
    }

    #[must_use]
    pub const fn scale(mut self, scale: f32) -> Self {
        self.appearance.scale = scale;
        self
    }

    #[must_use]
    pub const fn system_theme(mut self, theme: Theme) -> Self {
        self.system_theme = theme;
        self
    }

    /// The same mount with motion reduced, as snapshots take it: nothing moves, so every image
    /// is the settled one.
    #[must_use]
    pub const fn still(mut self) -> Self {
        self.appearance.motion = Motion::Reduced;
        self
    }

    /// Mounts `app` with `state`, runs it until it settles, and returns the harness.
    ///
    /// The harness checks after each run that every input control has a name, as egui's test
    /// library does by default; [`tree::problems`] checks more.
    pub fn build<'a, State>(
        &self,
        state: State,
        mut app: impl FnMut(&mut Ui, &mut State) + 'a,
    ) -> Harness<'a, State> {
        let appearance = self.appearance;
        // The test harness measures its window in the interface's points, which the scale
        // enlarges; a window of `width` screen points holds `width / scale` of them.
        let scale = appearance.clamped_scale();
        let renderer = SharedRenderer::default();
        let kept = renderer.clone();
        let mut harness = Harness::builder()
            .with_size(Vec2::new(self.width / scale, self.height / scale))
            .with_theme(self.system_theme)
            .with_max_steps(MAX_STEPS)
            .renderer(renderer)
            .with_context_setup(move |ctx| {
                ctx.data_mut(|data| data.insert_temp(renderer_id(), kept.clone()));
                firecraft_ui::install(ctx);
                appearance.apply(ctx);
            })
            .build_ui_state(
                move |ui, state| {
                    // The whole window gets the canvas color, margins included, as the app's
                    // window does: an image with transparent edges is not what a person sees.
                    let canvas = ui.visuals().panel_fill;
                    ui.ctx().layer_painter(LayerId::background()).rect_filled(
                        ui.ctx().content_rect(),
                        CornerRadius::ZERO,
                        canvas,
                    );
                    let used = ui.scope(|ui| app(ui, state)).response.rect;
                    ui.ctx().data_mut(|data| data.insert_temp(used_id(), used));
                },
                state,
            );
        // The harness sets its own theme and animation time after the setup above; put the
        // appearance back so the interface runs exactly as configured.
        harness.input_mut().system_theme = Some(self.system_theme);
        appearance.apply(&harness.ctx);
        harness.run_ok();
        harness
    }
}

fn used_id() -> Id {
    Id::unique("firecraft-testkit-used-rect")
}

fn renderer_id() -> Id {
    Id::unique("firecraft-testkit-renderer")
}

/// Renders the harness's last frame to an image, in physical pixels.
///
/// # Errors
/// The harness was not built by [`Mount::build`], or the frame holds a paint callback.
pub fn render<State>(harness: &Harness<'_, State>) -> Result<image::RgbaImage, String> {
    let renderer = harness
        .ctx
        .data(|data| data.get_temp::<SharedRenderer>(renderer_id()))
        .ok_or_else(|| String::from("the harness was not built by `Mount::build`"))?;
    renderer.render(&harness.ctx, harness.output())
}

/// The rectangle the mounted code used in the last frame, in points.
#[must_use]
pub fn used_rect<State>(harness: &Harness<'_, State>) -> Option<Rect> {
    harness.ctx.data(|data| data.get_temp::<Rect>(used_id()))
}

/// Makes the window exactly as tall as the mounted code, keeping its width, so a snapshot
/// holds all of it and nothing else.
pub fn fit_height<State>(harness: &mut Harness<'_, State>) {
    let Some(used) = used_rect(harness) else {
        return;
    };
    // Both in the interface's points, as the harness measures its window.
    let width = harness.ctx.content_rect().width();
    // The panel's margin is the same below the content as above it.
    let height = used.bottom() + used.top();
    harness.set_size(Vec2::new(width, height));
    harness.run_ok();
}

/// The snapshot name for a mount: `<subject>-<theme>-<density>-<width>`.
#[must_use]
pub fn snapshot_name(subject: &str, mount: &Mount) -> String {
    let theme = match mount.appearance.theme {
        ThemeChoice::Light => "light",
        ThemeChoice::Dark => "dark",
        ThemeChoice::System => match mount.system_theme {
            Theme::Light => "system-light",
            Theme::Dark => "system-dark",
        },
    };
    let density = match mount.appearance.density {
        Density::Comfortable => "comfortable",
        Density::Compact => "compact",
    };
    format!("{subject}-{theme}-{density}-{}", mount.width.round())
}

/// Renders the harness and compares it with the committed snapshot `name`.
///
/// A pixel fails when a color channel differs by more than [`CHANNEL_TOLERANCE`], and no pixel
/// may fail. With `UPDATE_SNAPSHOTS` set, a missing or differing image is written instead
/// (`force` writes every image), and the call succeeds; with `CI` set as well, the call fails
/// without writing anything.
///
/// # Errors
/// The snapshot differs, is missing, has another size, or could not be rendered, read or
/// written; or an update was asked for in CI.
pub fn snapshot<State>(harness: &Harness<'_, State>, name: &str) -> Result<(), SnapshotError> {
    let image = render(harness).map_err(SnapshotError::Render)?;
    crate::snapshot::accept(&image, name)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::indexing_slicing,
        reason = "a failed unwrap or assertion is how a test reports"
    )]

    use super::{Mount, render};
    use crate::snapshot::compare;

    #[test]
    fn rendering_the_same_interface_twice_gives_the_same_pixels() {
        crate::covers!("QA-060", "QA-065");
        let draw = |ui: &mut egui::Ui, (): &mut ()| {
            ui.heading("Heading");
            let _ = ui.button("Button");
        };
        let first = render(&Mount::new(320.0).still().build((), draw)).unwrap();
        let second = render(&Mount::new(320.0).still().build((), draw)).unwrap();
        assert_eq!(first.dimensions(), (320, 800));
        assert!(
            first
                .pixels()
                .any(|pixel| pixel.0 != first.get_pixel(0, 0).0)
        );
        assert_eq!(compare(&first, &second).0.count, 0);
        assert_eq!(first.as_raw(), second.as_raw());
    }
}
