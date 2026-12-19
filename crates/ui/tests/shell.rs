//! Interface tests of the application shell: its regions (UX-001), the side regions' sizes and
//! states (UX-002), the layout classes (UX-040, UX-041, UX-042), and that it stays idle
//! (ARC-062).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    reason = "a failed unwrap or assertion is how a test reports"
)]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::{Rig, Shell, click, has, resize, shows};
use egui::accesskit::Role;
use egui::{Key, Modifiers, Pos2, Vec2, ViewportCommand, ViewportId};
use egui_kittest::kittest::Queryable as _;
use firecraft_testkit::covers;
use firecraft_testkit::ui::keyboard::{focused, press_with, tab_through};
use firecraft_testkit::ui::tree;
use firecraft_ui::app::{Destination, LayoutClass, Region, Which};
use firecraft_ui::tokens::{breakpoint, shell};

const REGIONS: [Region; 6] = [
    Region::TopBar,
    Region::Rail,
    Region::Navigator,
    Region::Workspace,
    Region::Inspector,
    Region::StatusBar,
];

/// The role each region has in the accessibility tree.
const fn role(region: Region) -> Role {
    match region {
        Region::TopBar => Role::Banner,
        Region::Rail | Region::Navigator => Role::Navigation,
        Region::Workspace => Role::Main,
        Region::Inspector => Role::Complementary,
        Region::StatusBar => Role::ContentInfo,
    }
}

fn region_shown(harness: &Shell, region: Region) -> bool {
    has(harness, role(region), &region.name())
}

fn region_rect(harness: &Shell, region: Region) -> egui::Rect {
    harness
        .state()
        .0
        .region_rect(region)
        .expect("the region is drawn")
}

fn mod_key(harness: &mut Shell, key: Key) {
    press_with(harness, Modifiers::COMMAND, key);
    harness.run_ok();
}

/// Drags from `from` by `by` points, as a pointer does.
fn drag(harness: &mut Shell, from: Pos2, by: Vec2) {
    harness.hover_at(from);
    harness.run_ok();
    harness.drag_at(from);
    harness.run_ok();
    harness.hover_at(from + by * 0.5);
    harness.run_ok();
    harness.hover_at(from + by);
    harness.run_ok();
    harness.drop_at(from + by);
    harness.run_ok();
}

#[test]
fn the_shell_has_its_regions_with_role_and_name_in_every_class() {
    covers!(UI: "UX-001", "UX-120");
    // Which regions show at first: the navigator from Expanded up, the inspector at Wide.
    for (width, navigator, inspector) in [
        (400.0, false, false),
        (800.0, false, false),
        (1280.0, true, false),
        (1920.0, true, true),
    ] {
        let harness = Rig::new().mount(width);
        for region in [
            Region::TopBar,
            Region::Rail,
            Region::Workspace,
            Region::StatusBar,
        ] {
            assert!(region_shown(&harness, region), "{width}: no {region:?}");
        }
        assert_eq!(
            region_shown(&harness, Region::Navigator),
            navigator,
            "{width}"
        );
        assert_eq!(
            region_shown(&harness, Region::Inspector),
            inspector,
            "{width}"
        );
        let problems = tree::problems(&harness);
        assert!(problems.is_empty(), "{width}: {problems:#?}");
    }
    // The regions tile the window: no overlap between the side regions and the workspace.
    let harness = Rig::new().mount(1920.0);
    let rects = REGIONS.map(|region| region_rect(&harness, region));
    for (index, a) in rects.iter().enumerate() {
        for b in rects.iter().skip(index + 1) {
            let overlap = a.intersect(*b);
            assert!(
                overlap.width() <= 1.0 || overlap.height() <= 1.0,
                "{a:?} overlaps {b:?}"
            );
        }
    }
}

#[test]
fn dragging_a_side_regions_edge_resizes_it_and_each_class_keeps_its_own_size() {
    covers!(UI: "UX-002");
    let rig = Rig::new();
    let mut harness = rig.mount(1280.0);
    // Grabbed on the workspace's side of the line: the whole grab area is the splitter's.
    let edge = harness.get_by_role_and_label(Role::Splitter, "Navigator width");
    let from = edge.rect().center() + Vec2::new(edge.rect().width() * 0.4, 0.0);
    drag(&mut harness, from, Vec2::new(60.0, 0.0));
    let app = &harness.state().0;
    assert_eq!(app.layout_class(), LayoutClass::Expanded);
    let width = app.side(LayoutClass::Expanded, Which::Navigator).width;
    assert!((width - (shell::NAVIGATOR + 60.0)).abs() < 1.0, "{width}");
    assert!((region_rect(&harness, Region::Navigator).width() - width).abs() < 1.0);

    // Wide has a size of its own; back in Expanded the dragged size is there again.
    resize(&mut harness, 1600.0, 720.0);
    assert_eq!(harness.state().0.layout_class(), LayoutClass::Wide);
    assert!((region_rect(&harness, Region::Navigator).width() - shell::NAVIGATOR).abs() < 1.0);
    resize(&mut harness, 1280.0, 720.0);
    assert!((region_rect(&harness, Region::Navigator).width() - width).abs() < 1.0);

    // The inspector's edge moves the other way: dragging it left widens it.
    resize(&mut harness, 1920.0, 720.0);
    let edge = harness.get_by_role_and_label(Role::Splitter, "Inspector width");
    let from = edge.rect().center();
    drag(&mut harness, from, Vec2::new(-40.0, 0.0));
    let inspector = harness
        .state()
        .0
        .side(LayoutClass::Wide, Which::Inspector)
        .width;
    assert!(
        (inspector - (shell::INSPECTOR + 40.0)).abs() < 1.0,
        "{inspector}"
    );

    // A drawer (Medium) is resized by its edge as well.
    resize(&mut harness, 800.0, 720.0);
    mod_key(&mut harness, Key::B);
    let edge = harness.get_by_role_and_label(Role::Splitter, "Navigator width");
    let from = edge.rect().center();
    drag(&mut harness, from, Vec2::new(20.0, 0.0));
    let drawer = harness
        .state()
        .0
        .side(LayoutClass::Medium, Which::Navigator)
        .width;
    assert!((drawer - (shell::NAVIGATOR + 20.0)).abs() < 1.0, "{drawer}");
}

#[test]
fn the_shortcuts_and_the_buttons_open_and_close_the_side_regions_per_class() {
    covers!(UI: "UX-002");
    let mut harness = Rig::new().mount(1280.0);
    assert!(region_shown(&harness, Region::Navigator));
    mod_key(&mut harness, Key::B);
    assert!(!region_shown(&harness, Region::Navigator), "Mod+B hides it");
    mod_key(&mut harness, Key::B);
    assert!(region_shown(&harness, Region::Navigator), "Mod+B shows it");
    mod_key(&mut harness, Key::I);
    assert!(region_shown(&harness, Region::Inspector), "Mod+I shows it");
    click(&mut harness, "Hide inspector");
    assert!(
        !region_shown(&harness, Region::Inspector),
        "its button hides it"
    );
    click(&mut harness, "Hide navigator");
    assert!(!region_shown(&harness, Region::Navigator));

    // Wide keeps its own state; Expanded's comes back with it.
    resize(&mut harness, 1920.0, 720.0);
    assert!(region_shown(&harness, Region::Navigator));
    assert!(region_shown(&harness, Region::Inspector));
    resize(&mut harness, 1280.0, 720.0);
    assert!(!region_shown(&harness, Region::Navigator));
    click(&mut harness, "Show navigator");
    assert!(region_shown(&harness, Region::Navigator));

    // In Medium a side region is a drawer over the workspace, closed by Escape or its button.
    resize(&mut harness, 800.0, 720.0);
    click(&mut harness, "Show inspector");
    assert!(region_shown(&harness, Region::Inspector));
    let workspace = region_rect(&harness, Region::Workspace);
    let drawer = region_rect(&harness, Region::Inspector);
    assert!(
        workspace.contains_rect(drawer),
        "a drawer lies over the workspace"
    );
    harness.key_press(Key::Escape);
    harness.run_ok();
    assert!(
        !region_shown(&harness, Region::Inspector),
        "Escape closes it"
    );
    mod_key(&mut harness, Key::B);
    click(&mut harness, "Close navigator");
    assert!(!region_shown(&harness, Region::Navigator));
}

#[test]
fn the_layout_class_comes_from_the_window_width_divided_by_the_scale() {
    covers!(UI: "UX-040");
    for (width, class) in [
        (360.0, LayoutClass::Compact),
        (639.0, LayoutClass::Compact),
        (640.0, LayoutClass::Medium),
        (1023.0, LayoutClass::Medium),
        (1024.0, LayoutClass::Expanded),
        (1439.0, LayoutClass::Expanded),
        (1440.0, LayoutClass::Wide),
    ] {
        assert_eq!(LayoutClass::of_width(width), class, "{width}");
        let harness = Rig::new().mount(width);
        assert_eq!(harness.state().0.layout_class(), class, "{width}");
    }
    // A window 1280 points wide at 200% has a layout width of 640 points: Medium.
    assert_eq!(LayoutClass::of_window(1280.0, 2.0), LayoutClass::Medium);
    let mut rig = Rig::new();
    rig.preferences.scale = 2.0;
    let harness = rig.mount(1280.0);
    assert_eq!(harness.state().0.layout_class(), LayoutClass::Medium);
}

#[test]
fn resizing_through_every_class_keeps_the_state_and_the_focus() {
    covers!(UI: "UX-040");
    let mut harness = Rig::new().mount(1920.0);
    click(&mut harness, "Settings");
    let search = harness.get_by_role_and_label(Role::TextInput, "Search settings");
    search.focus();
    search.type_text("scale");
    harness.run_ok();
    let field = focused(&harness).expect("the search field has the focus");
    for width in [1280.0, 800.0, 400.0, 1600.0, 360.0, 1920.0] {
        resize(&mut harness, width, 720.0);
        assert_eq!(focused(&harness), Some(field), "{width}: the focus moved");
        assert_eq!(harness.state().0.destination(), Destination::Settings);
        assert!(
            shows(&harness, "Interface scale"),
            "{width}: the search was lost"
        );
        assert!(!shows(&harness, "Density"), "{width}: the search was lost");
    }
}

#[test]
fn every_destination_and_region_is_reachable_in_every_class() {
    covers!(UI: "UX-041");
    for width in [400.0, 800.0, 1280.0, 1920.0] {
        let mut harness = Rig::new().mount(width);
        click(&mut harness, "Settings");
        assert_eq!(harness.state().0.destination(), Destination::Settings);
        click(&mut harness, "Home");
        assert_eq!(harness.state().0.destination(), Destination::Start);
        // About, from the app menu.
        click(&mut harness, "Menu");
        harness
            .get_by_role_and_label(Role::MenuItem, "About FireCraft")
            .click();
        harness.run_ok();
        assert_eq!(harness.state().0.destination(), Destination::Settings);
        assert!(shows(&harness, "Trademarks"), "{width}: no About");
        // The navigator and the inspector: shown, or one button away.
        for (region, show, hide) in [
            (Region::Navigator, "Show navigator", "Hide navigator"),
            (Region::Inspector, "Show inspector", "Hide inspector"),
        ] {
            if !region_shown(&harness, region) {
                click(&mut harness, show);
            }
            assert!(region_shown(&harness, region), "{width}: no {region:?}");
            // In Compact it is a page with a way back to the workspace.
            if width < breakpoint::MEDIUM {
                click(&mut harness, "Back");
                assert!(!region_shown(&harness, region));
            } else {
                click(&mut harness, hide);
            }
        }
    }
}

#[test]
fn below_360_layout_points_the_layout_stays_360_wide_and_every_control_is_reachable() {
    covers!(UI: "UX-042");
    let mut rig = Rig::new();
    rig.preferences.scale = 2.0;
    // 600 screen points at 200%: a layout width of 300.
    let mut harness = rig.mount(600.0);
    let window = harness.ctx.content_rect();
    assert!(window.width() < breakpoint::NARROWEST);
    let top = region_rect(&harness, Region::TopBar);
    assert!(
        (top.width() - breakpoint::NARROWEST).abs() < 1.0,
        "{}",
        top.width()
    );
    let walk = tab_through(&mut harness, 200);
    assert!(walk.wrapped, "Tab did not come round");
    let missed = walk.missed(&harness);
    assert!(missed.is_empty(), "Tab never reached: {missed:#?}");

    // From 360 up the layout is the window's width: nothing to scroll sideways.
    for width in [360.0, 800.0, 1920.0] {
        let harness = Rig::new().mount(width);
        let top = region_rect(&harness, Region::TopBar);
        assert!(
            (top.width() - width).abs() < 1.0,
            "{width}: {}",
            top.width()
        );
    }
}

/// The minimum inner size the app asked for in the last frame, if it asked.
fn minimum_asked(harness: &Shell) -> Option<Vec2> {
    harness
        .output()
        .viewport_output
        .get(&ViewportId::ROOT)
        .unwrap()
        .commands
        .iter()
        .find_map(|command| match command {
            ViewportCommand::MinInnerSize(size) => Some(*size),
            _ => None,
        })
}

#[test]
fn the_shell_keeps_the_window_at_least_360_layout_points_wide_at_any_scale() {
    covers!(UI: "UX-042");
    let rig = Rig::new();
    let mut harness = rig.mount_sized(1280.0, 720.0);
    harness.state_mut().0.set_preferences(rig.preferences);
    // The first frame asked for the minimum at 100%; a change of scale asks again.
    let mut preferences = harness.state().0.preferences();
    preferences.scale = 1.5;
    harness.state_mut().0.set_preferences(preferences);
    harness.step();
    assert_eq!(minimum_asked(&harness), Some(Vec2::splat(540.0)));
    harness.run_ok();
    harness.step();
    assert_eq!(
        minimum_asked(&harness),
        None,
        "asked again without a change"
    );
    assert_eq!(firecraft_ui::app::min_window_size(2.0), Vec2::splat(720.0));
    assert_eq!(firecraft_ui::app::min_window_size(9.0), Vec2::splat(720.0));
    assert_eq!(
        firecraft_ui::app::min_window_size(f32::NAN),
        Vec2::splat(360.0)
    );
}

#[test]
fn the_shell_asks_for_no_frame_while_idle_in_any_class_or_screen() {
    covers!(UI: "ARC-062");
    for width in [400.0, 800.0, 1280.0, 1920.0] {
        let mut harness = Rig::new().mount(width);
        for screen in ["Home", "Settings"] {
            click(&mut harness, screen);
            let count = Arc::new(AtomicUsize::new(0));
            let seen = Arc::clone(&count);
            harness.ctx.set_repaint_observer(move |_| {
                seen.fetch_add(1, Ordering::SeqCst);
            });
            harness.remove_cursor();
            harness.run_ok();
            count.store(0, Ordering::SeqCst);
            for _ in 0..20 {
                harness.step();
            }
            assert_eq!(count.load(Ordering::SeqCst), 0, "{width} {screen}");
        }
    }
}

#[test]
fn the_keyboard_reaches_every_control_in_reading_order_with_its_ring_on_screen() {
    covers!(UI: "UX-121", "UX-120");
    for width in [360.0, 800.0, 1920.0] {
        for screen in ["Home", "Settings"] {
            // Tall enough that nothing scrolls, so the positions read after the walk are
            // those the focus met.
            let mut harness = Rig::new().mount_at(width, 3000.0);
            click(&mut harness, screen);
            harness.remove_cursor();
            harness.run_ok();
            let walk = tab_through(&mut harness, 400);
            assert!(walk.wrapped, "{width} {screen}: Tab did not come round");
            let missed = walk.missed(&harness);
            assert!(
                missed.is_empty(),
                "{width} {screen}: never reached {missed:#?}"
            );
            assert!(walk.held.is_empty(), "{width} {screen}: a control kept Tab");
            let window = harness.ctx.content_rect();
            let ring = firecraft_ui::tokens::focus::OFFSET + firecraft_ui::tokens::focus::WIDTH;
            let rects: Vec<egui::Rect> = walk
                .reached
                .iter()
                .map(|id| harness.ctx.read_response(*id).unwrap().rect)
                .collect();
            for rect in &rects {
                assert!(
                    window.contains_rect(rect.expand(ring)),
                    "{width} {screen}: a focus ring leaves the window at {rect:?}"
                );
            }
            for pair in rects.windows(2) {
                let (previous, next) = (pair[0], pair[1]);
                assert!(
                    next.center().y >= previous.top() || next.left() >= previous.right(),
                    "{width} {screen}: the focus went back up from {previous:?} to {next:?}"
                );
            }
        }
    }
}
