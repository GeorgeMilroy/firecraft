//! Pictures of the interface kept in the repository, and the comparison with them (QA-065).
//!
//! Both interface harnesses use it: `ui` for egui and `gui` for GPUI (ADR-0019), each of which
//! draws its image on the CPU. The `ui` module's documentation says how a snapshot fails and how
//! a change is accepted.

use std::fmt;
use std::path::{Path, PathBuf};

/// How far a color channel of a pixel may be from the committed one, out of 255, before the
/// pixel counts as different.
///
/// The renderer is deterministic, so on one platform the images match exactly. What may differ
/// between processors is glyph rasterization and the last bit of `sin` and `cos`, which moves an
/// edge pixel's coverage by a step or two. Anything more is a change: a fill mixed a few percent
/// differently already moves a channel by five or more, and no pixel may fail.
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

/// Compares `image` with the committed snapshot `name` of the crate whose tests run.
///
/// A pixel fails when a color channel differs by more than [`CHANNEL_TOLERANCE`], and no pixel
/// may fail. With `UPDATE_SNAPSHOTS` set, a missing or differing image is written instead
/// (`force` writes every image), and the call succeeds; with `CI` set as well, the call fails
/// without writing anything.
///
/// # Errors
/// The snapshot differs, is missing, has another size, or could not be read or written; or an
/// update was asked for in CI.
pub fn accept(image: &image::RgbaImage, name: &str) -> Result<(), SnapshotError> {
    let update = Update::from(
        std::env::var("UPDATE_SNAPSHOTS").ok().as_deref(),
        std::env::var_os("CI").is_some(),
    )?;
    check(image, &snapshot_dir(), name, update)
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
pub(crate) fn compare(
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

    use super::{CHANNEL_TOLERANCE, SnapshotError, Update, check, compare};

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
}
