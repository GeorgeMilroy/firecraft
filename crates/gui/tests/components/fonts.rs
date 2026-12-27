//! The fonts and the icons that come with the app: every character the interface draws of its
//! own is in them, and each file is named with its license.

use std::fs;
use std::path::Path;

use firecraft_gui::icons::{DataIcon, Icon};
use firecraft_gui::text::{ICONS, MONO, SANS, TITLES};
use firecraft_model::outside::{ELLIPSIS, MARK};
use firecraft_testkit::covers;
use firecraft_testkit::gui::Setup;
use gpui::{Empty, IntoElement as _, font, px};

use crate::scene;

/// The kit's text system has no fonts but those that the app installs, so that a character it
/// finds is embedded.
#[test]
fn every_character_the_interface_draws_is_embedded() {
    covers!("UX-065", "SEC-128");
    let mut stage = scene(Setup::new(100.0, 100.0), |_, _| Empty.into_any_element());
    let missing = stage.change(|_, _, cx| {
        let text = cx.text_system();
        let lacks = |family: &'static str, c: char| {
            let id = text.resolve_font(&font(family));
            let is_own = text
                .get_font_for_id(id)
                .is_some_and(|it| it.family == family);
            !is_own || text.typographic_bounds(id, px(16.0), c).is_err()
        };
        let icons = Icon::ALL.iter().map(|icon| icon.glyph());
        let icons = icons.chain(DataIcon::ALL.iter().map(|icon| icon.glyph()));
        let mut missing: Vec<_> = icons
            .filter(|c| lacks(ICONS, *c))
            .map(|c| (ICONS, c))
            .collect();
        // What stands for a character that is not shown, and what follows a cut value: the
        // toolkit takes from the interface's font what the others lack.
        for c in [MARK, ELLIPSIS].into_iter().chain("Αθήνα Київ".chars()) {
            if lacks(SANS, c) {
                missing.push((SANS, c));
            }
        }
        for family in [SANS, TITLES, MONO] {
            let usual = "FireCraft 0123456789 äéñ".chars();
            missing.extend(usual.filter(|c| lacks(family, *c)).map(|c| (family, c)));
        }
        assert!(lacks(MONO, '\u{4e00}'), "a missing character is seen");
        missing
    });
    assert_eq!(missing, []);
}

#[test]
fn each_embedded_font_is_named_in_the_notice_with_its_license() {
    covers!("UX-065");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let notice = fs::read_to_string(root.join("NOTICE")).unwrap();
    let mut files = 0;
    for file in fs::read_dir(root.join("crates/gui/assets/fonts")).unwrap() {
        let name = file.unwrap().file_name().into_string().unwrap();
        if !Path::new(&name).extension().is_some_and(|it| it == "ttf") {
            continue;
        }
        let named = format!("File: crates/gui/assets/fonts/{name}");
        assert!(notice.contains(&named), "{name} is not in NOTICE");
        files = usize::saturating_add(files, 1);
    }
    assert_eq!(files, 6);
    let licenses = notice
        .lines()
        .filter_map(|line| line.trim().strip_prefix("License text: "));
    for path in licenses {
        assert!(root.join(path).is_file(), "{path}");
    }
}
