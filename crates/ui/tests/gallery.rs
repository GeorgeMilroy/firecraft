//! Interface tests of the component gallery: snapshots (UX-082, UX-046, QA-065) and the states
//! it shows (UX-080).

#![allow(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use firecraft_testkit::covers;
use firecraft_testkit::ui::{Mount, fit_height, snapshot, snapshot_name};
use firecraft_ui::appearance::{Density, ThemeChoice};
use firecraft_ui::gallery::{self, GalleryState, REQUIRED, Section};

/// The widths each density is snapshotted at, in screen points. Compact matters most on large
/// windows and must still hold on the narrowest one; comfortable is seen at every width.
const WIDTHS: [(Density, &[f32]); 2] = [
    (Density::Comfortable, &[360.0, 800.0, 1280.0, 1920.0]),
    (Density::Compact, &[360.0, 1280.0]),
];

#[test]
fn gallery_snapshots_by_section_in_both_themes_and_densities() {
    covers!(UI: "UX-082", "UX-046", "UX-060", "UX-063", "QA-065");
    let mut failures = Vec::new();
    let mut taken = 0_usize;
    for section in Section::ALL {
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            for (density, widths) in WIDTHS {
                for width in widths {
                    let mount = Mount::new(*width).theme(theme).density(density).still();
                    let mut harness = mount.build(GalleryState::default(), move |ui, state| {
                        gallery::show_section(ui, state, section);
                    });
                    fit_height(&mut harness);
                    let name = snapshot_name(&format!("gallery-{}", section.slug()), &mount);
                    taken += 1;
                    if let Err(error) = snapshot(&harness, &name) {
                        failures.push(format!("{name}: {error}"));
                    }
                }
            }
        }
    }
    assert_eq!(taken, 144);
    assert!(
        failures.is_empty(),
        "snapshots differ:\n{}",
        failures.join("\n")
    );
}

#[test]
fn the_gallery_shows_every_state_each_component_can_be_in() {
    covers!(UI: "UX-080", "UX-082");
    let harness = Mount::new(1280.0)
        .still()
        .build(GalleryState::default(), gallery::show);
    let shown = gallery::shown(&harness.ctx);
    let mut missing = Vec::new();
    for (component, states) in REQUIRED {
        for state in *states {
            if !shown.contains(&(*component, *state)) {
                missing.push(format!("{component:?} {state:?}"));
            }
        }
    }
    assert!(missing.is_empty(), "not in the gallery: {missing:#?}");
    // Every section, drawn on its own, notes what it shows as well, so the snapshots hold
    // the same samples.
    let mut by_section = Vec::new();
    for section in Section::ALL {
        let harness =
            Mount::new(1280.0)
                .still()
                .build(GalleryState::default(), move |ui, state| {
                    gallery::show_section(ui, state, section);
                });
        by_section.extend(gallery::shown(&harness.ctx));
    }
    for entry in &shown {
        assert!(by_section.contains(entry), "{entry:?} is in no section");
    }
}
