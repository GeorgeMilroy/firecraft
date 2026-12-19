//! Interface tests of the component gallery: snapshots (UX-082, UX-046, QA-065), the
//! accessibility tree (UX-120, UX-081) and keyboard traversal (UX-121).

#![allow(clippy::unwrap_used, reason = "a failed unwrap is how a test reports")]

use firecraft_testkit::covers;
use firecraft_testkit::ui::{Mount, fit_height, snapshot, snapshot_name};
use firecraft_ui::appearance::{Density, ThemeChoice};
use firecraft_ui::gallery::{self, GalleryState};
use firecraft_ui::tokens::SNAPSHOT_WIDTHS;

#[test]
fn gallery_snapshots_in_both_themes_and_densities_at_every_width() {
    covers!(UI: "UX-082", "UX-046", "UX-060", "UX-063");
    let mut failures = Vec::new();
    for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
        for density in [Density::Comfortable, Density::Compact] {
            for width in SNAPSHOT_WIDTHS {
                let mount = Mount::new(width).theme(theme).density(density).still();
                let mut harness = mount.build(GalleryState::default(), gallery::show);
                fit_height(&mut harness);
                let name = snapshot_name("gallery", &mount);
                if let Err(error) = snapshot(&harness, &name) {
                    failures.push(format!("{name}: {error}"));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "snapshots differ:\n{}",
        failures.join("\n")
    );
}
