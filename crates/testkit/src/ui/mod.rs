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

use std::fmt;
use std::path::{Path, PathBuf};

use egui::{CornerRadius, Id, LayerId, Rect, Theme, Ui, Vec2};
use egui_kittest::Harness;
use firecraft_ui::appearance::{Appearance, Apply as _, Density, Motion, ThemeChoice};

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

/// How far a color channel of a pixel may be from the committed one, out of 255, before the
/// pixel counts as different.
///
/// The renderer is deterministic, so on one platform the images match exactly. What may differ
/// between processors is glyph rasterization and the last bit of `sin` and `cos` (see
/// [`render`](mod@render)), which moves an edge pixel's coverage by a step or two. Anything
/// more is a change: a fill mixed a few percent differently already moves a channel by five or
/// more, and no pixel may fail.
pub const CHANNEL_TOLERANCE: u8 = 2;

/// The directory snapshots are kept in: `tests/snapshots` in the crate whose tests run.
fn snapshot_dir() -> PathBuf {
    // Cargo runs tests with the crate's directory as the current one, and sets this as well.
    std::env::var_os("CARGO_MANIFEST_DIR")
        .map_or_else(PathBuf::new, PathBuf::from)
        .join("tests")
        .join("snapshots")
}

/// Why a snapshot failed.
#[derive(Debug)]
pub enum SnapshotError {
    /// The frame could not be rendered.
    Render(String),
    /// There is no committed image; run with `UPDATE_SNAPSHOTS=1` to create it.
    Missing { path: PathBuf, new: PathBuf },
    /// `UPDATE_SNAPSHOTS` is set in a CI run, which may not accept images.
    UpdateInCi,
    /// The image is a different size from the committed one.
    Size {
        expected: (u32, u32),
        actual: (u32, u32),
        new: PathBuf,
    },
    /// Some pixels differ from the committed image by more than [`CHANNEL_TOLERANCE`].
    Pixels {
        difference: Difference,
        diff: PathBuf,
    },
    /// An image could not be read or written.
    File {
        path: PathBuf,
        error: image::ImageError,
    },
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Render(error) => write!(f, "could not render: {error}"),
            Self::Missing { path, new } => write!(
                f,
                "{} does not exist (the image is at {}); run locally with UPDATE_SNAPSHOTS=1 to \
                 create it, look at it, and commit it",
                path.display(),
                new.display()
            ),
            Self::UpdateInCi => write!(
                f,
                "UPDATE_SNAPSHOTS is set but so is CI: a CI run does not accept images; update \
                 them locally, look at them, and commit them"
            ),
            Self::Size {
                expected,
                actual,
                new,
            } => write!(
                f,
                "the image is {}x{}, the snapshot {}x{}; see {}",
                actual.0,
                actual.1,
                expected.0,
                expected.1,
                new.display()
            ),
            Self::Pixels { difference, diff } => {
                write!(f, "{difference}; see {}", diff.display())
            }
            Self::File { path, error } => write!(f, "{}: {error}", path.display()),
        }
    }
}

impl std::error::Error for SnapshotError {}

/// How an image differs from the committed one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Difference {
    /// The pixels with a channel beyond [`CHANNEL_TOLERANCE`].
    pub count: usize,
    /// The largest difference of one channel, out of 255.
    pub largest: u8,
    /// The pixel where it is, `(x, y)` in physical pixels.
    pub at: (u32, u32),
    /// The smallest rectangle holding every differing pixel: `(left, top, right, bottom)`,
    /// inclusive.
    pub bounds: Option<(u32, u32, u32, u32)>,
}

impl fmt::Display for Difference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} pixels differ by more than {CHANNEL_TOLERANCE}; the largest difference is {} at \
             ({}, {})",
            self.count, self.largest, self.at.0, self.at.1
        )?;
        if let Some((left, top, right, bottom)) = self.bounds {
            write!(f, ", all within ({left}, {top})-({right}, {bottom})")?;
        }
        Ok(())
    }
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
    let update = Update::from(
        std::env::var("UPDATE_SNAPSHOTS").ok().as_deref(),
        std::env::var_os("CI").is_some(),
    )?;
    let image = render(harness).map_err(SnapshotError::Render)?;
    check(&image, &snapshot_dir(), name, update)
}

/// Compares `image` with the snapshot `name` in `dir`, or writes it, as `update` says.
fn check(
    image: &image::RgbaImage,
    dir: &Path,
    name: &str,
    update: Update,
) -> Result<(), SnapshotError> {
    let path = dir.join(format!("{name}.png"));
    let new = dir.join(format!("{name}.new.png"));
    let diff = dir.join(format!("{name}.diff.png"));
    if update == Update::Force {
        return save(image, &path);
    }
    let committed = match image::open(&path) {
        Ok(committed) => committed.into_rgba8(),
        Err(image::ImageError::IoError(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            return match update {
                Update::No => {
                    save(image, &new)?;
                    Err(SnapshotError::Missing { path, new })
                }
                Update::Changed | Update::Force => save(image, &path),
            };
        }
        Err(error) => return Err(SnapshotError::File { path, error }),
    };
    let failure = if committed.dimensions() == image.dimensions() {
        let (difference, picture) = compare(&committed, image);
        if difference.count == 0 {
            return Ok(());
        }
        save(&picture, &diff)?;
        SnapshotError::Pixels { difference, diff }
    } else {
        SnapshotError::Size {
            expected: committed.dimensions(),
            actual: image.dimensions(),
            new: new.clone(),
        }
    };
    if update == Update::Changed {
        return save(image, &path);
    }
    save(image, &new)?;
    Err(failure)
}

/// Whether the run updates snapshots, from `UPDATE_SNAPSHOTS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Update {
    No,
    /// Write images that are missing or differ.
    Changed,
    /// Write every image.
    Force,
}

impl Update {
    /// The mode for a value of `UPDATE_SNAPSHOTS`, refused in CI (`ci`): a pipeline that wrote
    /// its own reference images would pass whatever it drew.
    fn from(variable: Option<&str>, ci: bool) -> Result<Self, SnapshotError> {
        let update = match variable {
            Some("force") => Self::Force,
            Some("true" | "1" | "yes" | "on") => Self::Changed,
            _ => Self::No,
        };
        if update != Self::No && ci {
            return Err(SnapshotError::UpdateInCi);
        }
        Ok(update)
    }
}

/// Measures how `actual` differs from `expected` beyond the tolerance, and draws the differing
/// pixels in red over a faded copy of `actual`. Both images are the same size.
fn compare(
    expected: &image::RgbaImage,
    actual: &image::RgbaImage,
) -> (Difference, image::RgbaImage) {
    const RED: image::Rgba<u8> = image::Rgba([0xFF, 0x00, 0x00, 0xFF]);
    let mut picture = actual.clone();
    let mut difference = Difference::default();
    for (((x, y, want), got), out) in expected
        .enumerate_pixels()
        .zip(actual.pixels())
        .zip(picture.pixels_mut())
    {
        let largest = want
            .0
            .iter()
            .zip(got.0)
            .map(|(a, b)| a.abs_diff(b))
            .max()
            .unwrap_or(0);
        if largest > CHANNEL_TOLERANCE {
            difference.count = difference.count.saturating_add(1);
            if largest > difference.largest {
                difference.largest = largest;
                difference.at = (x, y);
            }
            difference.bounds = Some(match difference.bounds {
                None => (x, y, x, y),
                Some((left, top, right, bottom)) => {
                    (left.min(x), top.min(y), right.max(x), bottom.max(y))
                }
            });
            *out = RED;
        } else {
            // Fade unchanged pixels so the red ones stand out.
            out.0 = got.0.map(|channel| channel / 4);
            if let Some(alpha) = out.0.last_mut() {
                *alpha = u8::MAX;
            }
        }
    }
    (difference, picture)
}

/// Writes `image` to `path` as a PNG with the best compression, which takes about a third
/// less space in the repository than the fast default.
fn save(image: &image::RgbaImage, path: &Path) -> Result<(), SnapshotError> {
    use image::ImageEncoder as _;
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};

    let file_error = |error: image::ImageError| SnapshotError::File {
        path: path.to_path_buf(),
        error,
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|error| file_error(error.into()))?;
    }
    let file = std::fs::File::create(path).map_err(|error| file_error(error.into()))?;
    PngEncoder::new_with_quality(
        std::io::BufWriter::new(file),
        CompressionType::Best,
        FilterType::Adaptive,
    )
    .write_image(
        image.as_raw(),
        image.width(),
        image.height(),
        image::ExtendedColorType::Rgba8,
    )
    .map_err(file_error)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::indexing_slicing,
        reason = "a failed unwrap or assertion is how a test reports"
    )]

    use super::{CHANNEL_TOLERANCE, Mount, SnapshotError, Update, check, compare, render};

    /// A fresh directory for one test's snapshots.
    fn scratch(test: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir()
            .join("firecraft-testkit-snapshots")
            .join(format!("{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_ci_run_refuses_to_update_snapshots() {
        crate::covers!("QA-065");
        for value in ["1", "true", "force"] {
            assert!(matches!(
                Update::from(Some(value), true),
                Err(SnapshotError::UpdateInCi)
            ));
            assert!(Update::from(Some(value), false).is_ok_and(|update| update != Update::No));
        }
        assert!(Update::from(None, true).is_ok_and(|update| update == Update::No));
        let message = SnapshotError::UpdateInCi.to_string();
        assert!(message.contains("CI"), "{message}");
    }

    #[test]
    fn a_missing_or_resized_snapshot_fails() {
        crate::covers!("QA-065");
        let dir = scratch("missing");
        let missing = check(&image(0x20), &dir, "missing", Update::No);
        assert!(
            matches!(missing, Err(SnapshotError::Missing { .. })),
            "{missing:?}"
        );
        assert!(dir.join("missing.new.png").exists());
        check(&image(0x20), &dir, "sized", Update::Changed).unwrap();
        let wider = image::RgbaImage::from_pixel(5, 3, image::Rgba([0x20, 0x40, 0x80, 0xFF]));
        let resized = check(&wider, &dir, "sized", Update::No).unwrap_err();
        let message = resized.to_string();
        assert!(
            message.contains("5x3") && message.contains("4x3"),
            "{message}"
        );
        let changed = check(&image(0x30), &dir, "sized", Update::No).unwrap_err();
        assert!(
            matches!(changed, SnapshotError::Pixels { difference, .. } if difference.count == 12),
            "{changed}"
        );
        check(&image(0x20), &dir, "sized", Update::No).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn image(red: u8) -> image::RgbaImage {
        image::RgbaImage::from_pixel(4, 3, image::Rgba([red, 0x40, 0x80, 0xFF]))
    }

    #[test]
    fn a_pixel_differs_only_beyond_the_tolerance() {
        crate::covers!("QA-065");
        assert_eq!(CHANNEL_TOLERANCE, 2);
        let base = image(0x20);
        assert_eq!(compare(&base, &base).0.count, 0);
        assert_eq!(compare(&base, &image(0x20 + CHANNEL_TOLERANCE)).0.count, 0);
        let mut changed = base.clone();
        changed.put_pixel(
            1,
            2,
            image::Rgba([0x20 + CHANNEL_TOLERANCE + 1, 0x40, 0x80, 0xFF]),
        );
        changed.put_pixel(3, 0, image::Rgba([0x20, 0x40 + 9, 0x80, 0xFF]));
        let (difference, picture) = compare(&base, &changed);
        assert_eq!(difference.count, 2);
        assert_eq!(difference.largest, 9);
        assert_eq!(difference.at, (3, 0));
        assert_eq!(difference.bounds, Some((1, 0, 3, 2)));
        assert_eq!(picture.get_pixel(1, 2).0, [0xFF, 0x00, 0x00, 0xFF]);
        let report = difference.to_string();
        assert!(
            report.contains("2 pixels") && report.contains("9 at (3, 0)"),
            "{report}"
        );
    }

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
