//! Interface tests of the application shell: its regions (UX-001), the side regions' sizes and
//! states (UX-002), the layout classes (UX-040, UX-041, UX-042), that it stays idle (ARC-062),
//! and the window shortcuts of a Mac app (UX-007).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    reason = "a failed unwrap or assertion is how a test reports"
)]

mod common;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::{Rig, Shell, activate, click, has, resize, shows};
use egui::accesskit::Role;
use egui::os::OperatingSystem;
use egui::{Key, Modifiers, Pos2, Vec2, ViewportCommand, ViewportId};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_ports::PlatformKind;
use firecraft_testkit::covers;
use firecraft_testkit::ui::keyboard::{focused, press, press_with, tab_through};
use firecraft_testkit::ui::tree;
use firecraft_ui::app::{App, Destination, LayoutClass, Region, Which};
use firecraft_ui::components::TextArea;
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

/// The display's scale the harness reports: physical pixels per screen point.
fn native_scale(harness: &Shell) -> f32 {
    harness
        .ctx
        .input(|input| input.viewport().native_pixels_per_point)
        .unwrap_or(1.0)
}

/// Runs `frames` frames one at a time and applies each minimum-size command as a native host
/// does. egui-winit 0.38.1 (`process_viewport_command`) turns `MinInnerSize(s)` into a minimum
/// of `s · zoom factor · native pixels per point` physical pixels, with the zoom factor and
/// the display's scale in force when the frame has ended: a zoom factor set during a frame
/// takes effect only at the next one. The window keeps that minimum in physical pixels, and
/// enforces it as it is when the display's scale changes, until the app sends another (winit
/// 0.30). `host` keeps it, in physical pixels, as the window does. Returns how many commands
/// the frames sent. The test harness keeps the output of the last frame of a step only, so
/// each step here runs one frame: input goes straight into it, never queued.
fn frames_as_host(harness: &mut Shell, frames: usize, host: &mut Option<Vec2>) -> usize {
    let mut sent = 0;
    for _ in 0..frames {
        harness.step();
        if let Some(size) = minimum_asked(harness) {
            *host = Some(size * harness.ctx.zoom_factor() * native_scale(harness));
            sent += 1;
        }
    }
    sent
}

/// The window's minimum in screen points, at the display's scale the harness now reports.
fn minimum_on_screen(harness: &Shell, host: Option<Vec2>) -> Vec2 {
    host.expect("the app asked for a minimum") / native_scale(harness)
}

/// Asserts that `minimum`, in screen points, is the smallest window of UX-042 at `scale`: 360
/// by 320 layout points under that scale.
fn assert_minimum(minimum: Vec2, scale: f32, how: &str) {
    let want = Vec2::new(360.0, 320.0) * scale;
    assert!(
        (minimum.x - want.x).abs() < 0.5 && (minimum.y - want.y).abs() < 0.5,
        "{how}: the window's minimum is {minimum:?} screen points at {scale}, not {want:?}"
    );
}

#[test]
fn the_shell_keeps_the_window_at_least_360_layout_points_wide_at_any_scale() {
    covers!(UI: "UX-042");
    let rig = Rig::new();
    let mut harness = rig.mount_sized(1280.0, 720.0);
    click(&mut harness, "Settings");
    let mut host = None;
    // The minimum in screen points is 360 by 320 layout points under the scale, after every
    // step of the scale up and down and after a jump.
    let expect = |harness: &Shell, host: Option<Vec2>, scale: f32, how: &str| {
        assert_minimum(minimum_on_screen(harness, host), scale, how);
    };
    let mut preferences = harness.state().0.preferences();
    preferences.scale = 1.0;
    harness.state_mut().0.set_preferences(preferences);
    frames_as_host(&mut harness, 4, &mut host);
    let mut scale: f32 = 1.0;
    for _ in 0..10 {
        harness
            .get_by_role_and_label(Role::Button, "Larger interface")
            .click_accesskit();
        frames_as_host(&mut harness, 4, &mut host);
        scale += 0.1;
        expect(&harness, host, scale, "up one step");
    }
    for _ in 0..3 {
        // Pressed and released within one frame, so that no frame's commands go unread.
        for pressed in [true, false] {
            harness.input_mut().events.push(egui::Event::Key {
                key: Key::Minus,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::COMMAND,
            });
        }
        frames_as_host(&mut harness, 4, &mut host);
        scale -= 0.1;
        expect(&harness, host, scale, "the zoom-out shortcut");
    }
    let mut preferences = harness.state().0.preferences();
    preferences.scale = 1.0;
    harness.state_mut().0.set_preferences(preferences.clone());
    frames_as_host(&mut harness, 4, &mut host);
    expect(&harness, host, 1.0, "a jump back to 100%");
    preferences.scale = 2.0;
    harness.state_mut().0.set_preferences(preferences);
    frames_as_host(&mut harness, 4, &mut host);
    expect(&harness, host, 2.0, "a jump to 200%");
    assert_eq!(
        frames_as_host(&mut harness, 4, &mut host),
        0,
        "asked again without a change"
    );
    assert_eq!(
        firecraft_ui::app::min_window_size(2.0),
        Vec2::new(720.0, 640.0)
    );
    assert_eq!(
        firecraft_ui::app::min_window_size(9.0),
        Vec2::new(720.0, 640.0)
    );
    assert_eq!(
        firecraft_ui::app::min_window_size(f32::NAN),
        Vec2::new(360.0, 320.0)
    );
}

#[test]
fn the_window_minimum_follows_the_displays_scale_as_well_as_the_interface_scale() {
    covers!(UI: "UX-042");
    let mut harness = Rig::new().mount_sized(1280.0, 720.0);
    let mut host = None;
    let set_display = |harness: &mut Shell, scale: f32| {
        harness
            .input_mut()
            .viewports
            .get_mut(&ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(scale);
    };
    // The window moves between monitors of 100%, 150% and 200%, at two interface scales: after
    // each move the minimum is again 360 by 320 layout points under the interface scale, in
    // screen points of the new monitor.
    for interface in [1.0, 1.5] {
        let mut preferences = harness.state().0.preferences();
        preferences.scale = interface;
        harness.state_mut().0.set_preferences(preferences);
        frames_as_host(&mut harness, 4, &mut host);
        for display in [1.5, 1.0, 2.0, 1.0, 2.0, 1.5] {
            set_display(&mut harness, display);
            frames_as_host(&mut harness, 4, &mut host);
            assert_minimum(
                minimum_on_screen(&harness, host),
                interface,
                &format!("on a {display} display at {interface}"),
            );
            let physical = host.unwrap();
            let want = Vec2::new(360.0, 320.0) * interface * display;
            assert!(
                (physical - want).length() < 0.5,
                "{physical:?} physical pixels, not {want:?}"
            );
        }
    }
    assert_eq!(
        frames_as_host(&mut harness, 4, &mut host),
        0,
        "asked again without a change"
    );
}

#[test]
fn in_the_smallest_window_the_bars_a_workspace_and_every_control_are_there() {
    covers!(UI: "UX-042", "UX-121");
    let minimum = firecraft_ui::app::min_window_size(1.0);
    for screen in ["Home", "Settings", "Show navigator"] {
        let mut harness = Rig::new().mount_at(minimum.x, minimum.y);
        click(&mut harness, screen);
        harness.remove_cursor();
        harness.run_ok();
        let window = harness.ctx.content_rect();
        // The top bar, the bottom bar and the status bar whole, and the workspace or the page
        // between them with room for several rows.
        let middle = if screen == "Show navigator" {
            Region::Navigator
        } else {
            Region::Workspace
        };
        for region in [Region::TopBar, Region::Rail, Region::StatusBar, middle] {
            let rect = region_rect(&harness, region);
            assert!(window.contains_rect(rect), "{screen}: {region:?} is cut");
        }
        let room = region_rect(&harness, middle).height();
        assert!(room >= 180.0, "{screen}: {room} points for the content");
        // Tab reaches every control, and each can be scrolled into the window.
        let walk = tab_through(&mut harness, 200);
        assert!(walk.wrapped, "{screen}: Tab did not come round");
        let missed = walk.missed(&harness);
        assert!(missed.is_empty(), "{screen}: never reached {missed:#?}");
        for id in &walk.reached {
            harness
                .root()
                .children_recursive()
                .find(|node| node.accesskit_node().locate().0 == id.accesskit_id())
                .expect("a reached control is in the tree")
                .scroll_to_me();
            harness.run_ok();
            // The scroll is laid out in the frame after the one that asked for it.
            harness.step();
            let rect = harness.ctx.read_response(*id).unwrap().rect;
            assert!(
                window.contains_rect(rect),
                "{screen}: {rect:?} cannot be scrolled into the window"
            );
        }
    }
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
            // those the focus met: Settings at the narrowest width is the tallest.
            let mut harness = Rig::new().mount_at(width, 7000.0);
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

/// Whether the control with `role` and `label` has the keyboard focus.
fn has_focus(harness: &Shell, role: Role, label: &str) -> bool {
    harness.get_by_role_and_label(role, label).is_focused()
}

/// Opens Settings and puts the focus in its search field, with `text` typed.
fn focus_search(harness: &mut Shell, text: &str) {
    click(harness, "Settings");
    let field = harness.get_by_role_and_label(Role::TextInput, "Search settings");
    field.focus();
    field.type_text(text);
    harness.run_ok();
}

#[test]
fn every_way_of_closing_a_drawer_or_a_page_gives_the_focus_back_to_what_opened_it() {
    covers!(UI: "UX-121");
    let search = |harness: &Shell| has_focus(harness, Role::TextInput, "Search settings");
    // Medium: the shortcut opens the drawer and moves the focus into it, on its first control.
    let mut harness = Rig::new().mount(800.0);
    focus_search(&mut harness, "theme");
    for close in [
        "Escape",
        "close button",
        "shortcut",
        "toggle",
        "class change",
    ] {
        mod_key(&mut harness, Key::B);
        assert!(region_shown(&harness, Region::Navigator), "{close}");
        assert!(
            has_focus(&harness, Role::Button, "Close navigator"),
            "{close}: the drawer did not take the focus"
        );
        match close {
            "Escape" => press(&mut harness, Key::Escape),
            "close button" => press(&mut harness, Key::Enter),
            "shortcut" => mod_key(&mut harness, Key::B),
            "toggle" => activate(&mut harness, Role::Button, "Hide navigator"),
            _ => resize(&mut harness, 400.0, 720.0),
        }
        assert!(!region_shown(&harness, Region::Navigator), "{close}");
        assert!(search(&harness), "{close}: the focus did not go back");
        if close == "class change" {
            resize(&mut harness, 800.0, 720.0);
        }
    }

    // Compact: the page's Back button, and Escape.
    let mut harness = Rig::new().mount(400.0);
    focus_search(&mut harness, "theme");
    for close in ["Back", "Escape"] {
        mod_key(&mut harness, Key::I);
        assert!(has_focus(&harness, Role::Button, "Back"), "{close}");
        match close {
            "Back" => press(&mut harness, Key::Enter),
            _ => press(&mut harness, Key::Escape),
        }
        assert!(!region_shown(&harness, Region::Inspector), "{close}");
        assert!(search(&harness), "{close}: the focus did not go back");
    }

    // Opened from the app menu, Escape gives the focus to the menu's button.
    let mut harness = Rig::new().mount(800.0);
    click(&mut harness, "Menu");
    activate(&mut harness, Role::MenuItem, "Show inspector");
    assert!(has_focus(&harness, Role::Button, "Close inspector"));
    press(&mut harness, Key::Escape);
    assert!(!region_shown(&harness, Region::Inspector));
    assert!(has_focus(&harness, Role::Button, "Menu"));
}

/// Whether some node of the accessibility tree has the focus.
fn a_node_has_focus(harness: &Shell) -> bool {
    harness
        .root()
        .children_recursive()
        .any(|node| node.accesskit_node().is_focused())
}

#[test]
fn a_toggle_used_from_the_keyboard_moves_the_focus_into_a_page_or_drawer_not_into_a_panel() {
    covers!(UI: "UX-121");
    // The inspector is closed at first in Compact, Medium and Expanded. Opened by Enter or
    // Space on its toggle, a page or a drawer takes the focus on its first control; a panel
    // beside the workspace leaves it on the toggle.
    for (width, first) in [
        (400.0, Some("Back")),
        (800.0, Some("Close inspector")),
        (1280.0, None),
    ] {
        for key in [Key::Enter, Key::Space] {
            let mut harness = Rig::new().mount(width);
            harness
                .get_by_role_and_label(Role::Button, "Show inspector")
                .focus();
            harness.run_ok();
            press(&mut harness, key);
            assert!(region_shown(&harness, Region::Inspector), "{width} {key:?}");
            match first {
                Some(first) => {
                    assert!(
                        has_focus(&harness, Role::Button, first),
                        "{width} {key:?}: the focus did not move into it"
                    );
                    // Closed from inside, the focus goes back to the toggle.
                    press(&mut harness, Key::Enter);
                }
                None => {
                    assert!(
                        has_focus(&harness, Role::Button, "Hide inspector"),
                        "{width} {key:?}: the focus left the toggle"
                    );
                    press(&mut harness, key);
                }
            }
            assert!(
                !region_shown(&harness, Region::Inspector),
                "{width} {key:?}"
            );
            assert!(
                has_focus(&harness, Role::Button, "Show inspector"),
                "{width} {key:?}: the focus did not come back"
            );
        }
        // With the pointer, the toggle and the menu open it and move no focus.
        let mut harness = Rig::new().mount(width);
        click(&mut harness, "Show inspector");
        assert!(region_shown(&harness, Region::Inspector), "{width}");
        assert_eq!(focused(&harness), None, "{width}: a click moved the focus");
        let mut harness = Rig::new().mount(width);
        click(&mut harness, "Menu");
        harness
            .get_by_role_and_label(Role::MenuItem, "Show inspector")
            .click();
        harness.run_ok();
        assert!(region_shown(&harness, Region::Inspector), "{width}");
        assert_eq!(focused(&harness), None, "{width}: a click moved the focus");
    }
}

#[test]
fn a_class_change_never_leaves_the_focus_on_a_control_that_is_not_drawn() {
    covers!(UI: "UX-040", "UX-121");
    // The inspector opened from the navigator's page or drawer, whose Back or Close button
    // is its opener; then a wider class, one, two or three classes on, where neither button
    // is drawn. The inspector is closed there in Expanded and open in Wide.
    for (from, to, toggle) in [
        (800.0, 1280.0, "Show inspector"),
        (400.0, 1280.0, "Show inspector"),
        (800.0, 1920.0, "Hide inspector"),
        (400.0, 1920.0, "Hide inspector"),
    ] {
        let mut harness = Rig::new().mount(from);
        mod_key(&mut harness, Key::B);
        mod_key(&mut harness, Key::I);
        let inside = if from < breakpoint::MEDIUM {
            "Back"
        } else {
            "Close inspector"
        };
        assert!(has_focus(&harness, Role::Button, inside), "{from}");
        resize(&mut harness, to, 720.0);
        for settled in ["at once", "later"] {
            assert!(
                has_focus(&harness, Role::Button, toggle),
                "{from} to {to}, {settled}: the focus is not on {toggle}"
            );
            assert!(
                a_node_has_focus(&harness),
                "{from} to {to}: no focused node"
            );
            harness.run_ok();
        }
    }
    // The other way: the inspector opened beside the workspace from the navigator's edge, then
    // Compact, two or three classes down, where the navigator is a page (Compact's own state)
    // without that edge, and the inspector is closed.
    for from in [1280.0, 1920.0] {
        let mut harness = Rig::new().mount(400.0);
        mod_key(&mut harness, Key::B);
        resize(&mut harness, from, 720.0);
        harness
            .get_by_role_and_label(Role::Splitter, "Navigator width")
            .focus();
        harness.run_ok();
        if region_shown(&harness, Region::Inspector) {
            mod_key(&mut harness, Key::I);
        }
        mod_key(&mut harness, Key::I);
        assert!(region_shown(&harness, Region::Inspector), "{from}");
        harness
            .get_by_role_and_label(Role::Splitter, "Inspector width")
            .focus();
        harness.run_ok();
        resize(&mut harness, 400.0, 720.0);
        assert!(region_shown(&harness, Region::Navigator), "{from}");
        for settled in ["at once", "later"] {
            assert!(
                has_focus(&harness, Role::Button, "Show inspector"),
                "{from} to 400, {settled}: the focus is not on the inspector's toggle"
            );
            assert!(a_node_has_focus(&harness), "{from} to 400: no focused node");
            harness.run_ok();
        }
    }
}

#[test]
fn escape_with_a_menu_open_over_a_drawer_closes_the_menu_and_then_the_drawer() {
    covers!(UI: "UX-121");
    let mut harness = Rig::new().mount(800.0);
    mod_key(&mut harness, Key::B);
    assert!(region_shown(&harness, Region::Navigator));
    harness.get_by_role_and_label(Role::Button, "Menu").focus();
    harness.run_ok();
    press(&mut harness, Key::Enter);
    assert!(harness.query_by_role(Role::Menu).is_some(), "no menu");
    press(&mut harness, Key::Escape);
    assert!(
        harness.query_by_role(Role::Menu).is_none(),
        "the menu stayed"
    );
    assert!(
        region_shown(&harness, Region::Navigator),
        "the first Escape closed the drawer"
    );
    press(&mut harness, Key::Escape);
    assert!(!region_shown(&harness, Region::Navigator));
}

#[test]
fn escape_that_closes_a_page_or_drawer_leaves_the_focus_on_a_control_outside_it() {
    covers!(UI: "UX-121");
    // Compact: the navigator's page opened with the pointer, the focus on the inspector's
    // toggle in the top bar.
    let mut harness = Rig::new().mount(400.0);
    click(&mut harness, "Show navigator");
    assert!(region_shown(&harness, Region::Navigator));
    harness
        .get_by_role_and_label(Role::Button, "Show inspector")
        .focus();
    harness.run_ok();
    press(&mut harness, Key::Escape);
    assert!(!region_shown(&harness, Region::Navigator), "Escape kept it");
    assert!(
        has_focus(&harness, Role::Button, "Show inspector"),
        "the focus left the toggle"
    );
    assert!(a_node_has_focus(&harness));

    // Medium: the drawer opened by its shortcut from the search field, then Tab out of it to
    // the rail.
    let mut harness = Rig::new().mount(800.0);
    focus_search(&mut harness, "theme");
    mod_key(&mut harness, Key::B);
    assert!(has_focus(&harness, Role::Button, "Close navigator"));
    for _ in 0..6 {
        press(&mut harness, Key::Tab);
    }
    assert!(
        has_focus(&harness, Role::Button, "Settings"),
        "six Tabs did not reach the rail"
    );
    press(&mut harness, Key::Escape);
    assert!(!region_shown(&harness, Region::Navigator), "Escape kept it");
    assert!(
        has_focus(&harness, Role::Button, "Settings"),
        "the focus left the rail"
    );
    // And the next Tab moves on from there.
    press(&mut harness, Key::Tab);
    assert!(focused(&harness).is_some());
    assert!(!has_focus(&harness, Role::Button, "Settings"));
}

#[test]
fn escape_with_nothing_open_keeps_the_focus_where_it_is() {
    covers!(UI: "UX-121");
    for width in [400.0, 800.0, 1280.0] {
        let mut harness = Rig::new().mount(width);
        focus_search(&mut harness, "theme");
        press(&mut harness, Key::Escape);
        let field = harness.get_by_role_and_label(Role::TextInput, "Search settings");
        assert!(field.is_focused(), "{width}: the field lost the focus");
        assert_eq!(field.value().as_deref(), Some("theme"), "{width}");
        for (role, label) in [
            (Role::Button, "Home"),
            (Role::Button, "Menu"),
            (Role::Button, "Show inspector"),
        ] {
            harness.get_by_role_and_label(role, label).focus();
            harness.run_ok();
            press(&mut harness, Key::Escape);
            assert!(
                has_focus(&harness, role, label),
                "{width}: Escape took the focus from {label}"
            );
            assert!(a_node_has_focus(&harness), "{width}: {label}");
        }
    }
}

#[test]
fn nothing_under_a_page_can_be_reached_or_read_and_its_state_is_kept() {
    covers!(UI: "UX-121", "UX-120", "UX-040");
    let mut harness = Rig::new().mount_at(400.0, 3000.0);
    focus_search(&mut harness, "scale");
    mod_key(&mut harness, Key::B);
    assert!(region_shown(&harness, Region::Navigator));
    // Not in the tree, so not read and not reachable by Tab.
    for (role, label) in [
        (Role::TextInput, "Search settings"),
        (Role::Button, "Larger interface"),
        (Role::Main, "Workspace"),
    ] {
        assert!(
            !has(&harness, role, label),
            "{label} is exposed under the page"
        );
    }
    let walk = tab_through(&mut harness, 100);
    assert!(walk.wrapped, "Tab did not come round");
    let workspace = region_rect(&harness, Region::Navigator);
    for id in &walk.reached {
        let response = harness.ctx.read_response(*id).unwrap();
        let in_page = workspace.contains(response.rect.center());
        let on_page = response.layer_id.order == egui::Order::Foreground;
        assert!(
            !in_page || on_page,
            "Tab reached {:?} under the page",
            response.rect
        );
    }
    // Closed again, the workspace is as it was: the search and what it shows.
    press(&mut harness, Key::Escape);
    let field = harness.get_by_role_and_label(Role::TextInput, "Search settings");
    assert_eq!(field.value().as_deref(), Some("scale"));
    assert!(shows(&harness, "Interface scale"));
    assert!(!shows(&harness, "Density"));
}

#[test]
fn a_region_that_hides_the_focus_hands_it_to_its_toggle() {
    covers!(UI: "UX-040", "UX-121");
    // The navigator's edge has the focus at 1280; at 800 the navigator is a closed drawer.
    for hide in ["class change", "shortcut"] {
        let mut harness = Rig::new().mount(1280.0);
        harness
            .get_by_role_and_label(Role::Splitter, "Navigator width")
            .focus();
        harness.run_ok();
        assert!(focused(&harness).is_some());
        match hide {
            "class change" => resize(&mut harness, 800.0, 720.0),
            _ => mod_key(&mut harness, Key::B),
        }
        assert!(!region_shown(&harness, Region::Navigator), "{hide}");
        assert!(
            has_focus(&harness, Role::Button, "Show navigator"),
            "{hide}: the focus went nowhere"
        );
    }
}

#[test]
fn typing_in_a_field_types_and_toggles_nothing_while_mod_shortcuts_still_work() {
    covers!(UI: "UX-121", "UX-002");
    let mut harness = Rig::new().mount(1280.0);
    focus_search(&mut harness, "");
    for key in [Key::B, Key::I, Key::Comma] {
        press(&mut harness, key);
    }
    let field = harness.get_by_role_and_label(Role::TextInput, "Search settings");
    field.type_text("bi");
    harness.run_ok();
    let field = harness.get_by_role_and_label(Role::TextInput, "Search settings");
    assert_eq!(field.value().as_deref(), Some("bi"));
    assert!(field.is_focused());
    assert!(
        region_shown(&harness, Region::Navigator),
        "a plain B hid it"
    );
    assert!(
        !region_shown(&harness, Region::Inspector),
        "a plain I showed it"
    );
    // The shortcuts keep working with the focus in the field, as in comparable apps.
    mod_key(&mut harness, Key::B);
    assert!(!region_shown(&harness, Region::Navigator));
    let field = harness.get_by_role_and_label(Role::TextInput, "Search settings");
    assert_eq!(field.value().as_deref(), Some("bi"), "the shortcut typed");
}

#[test]
fn the_shell_shortcuts_act_only_with_their_own_modifiers() {
    covers!(UI: "UX-002");
    // As the hosts report Ctrl on Windows and Command on a Mac.
    let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
    let command = Modifiers::MAC_CMD | Modifiers::COMMAND;
    for (os, base, others) in [
        (
            OperatingSystem::Windows,
            ctrl,
            [
                Modifiers::SHIFT,
                Modifiers::ALT,
                Modifiers::SHIFT | Modifiers::ALT,
            ],
        ),
        (
            OperatingSystem::Mac,
            command,
            [Modifiers::SHIFT, Modifiers::ALT, Modifiers::CTRL],
        ),
    ] {
        let mut harness = Rig::new().mount(1280.0);
        harness.ctx.set_os(os);
        for extra in others {
            for key in [Key::B, Key::I, Key::Comma] {
                press_with(&mut harness, base | extra, key);
            }
            assert!(
                region_shown(&harness, Region::Navigator),
                "{os:?} {extra:?}: B hid the navigator"
            );
            assert!(
                !region_shown(&harness, Region::Inspector),
                "{os:?} {extra:?}: I showed the inspector"
            );
            assert_eq!(
                harness.state().0.destination(),
                Destination::Start,
                "{os:?} {extra:?}: Comma opened Settings"
            );
        }
        // With their own modifiers alone they act.
        for key in [Key::B, Key::I, Key::Comma] {
            press_with(&mut harness, base, key);
        }
        assert!(!region_shown(&harness, Region::Navigator), "{os:?}");
        assert!(region_shown(&harness, Region::Inspector), "{os:?}");
        assert_eq!(harness.state().0.destination(), Destination::Settings);
    }
}

/// Holds `key` down with `modifiers` for `repeats` frames after the first, as a host reports a
/// held key: one press, then a repeated press in each frame, then the release. Returns the
/// window commands of every frame.
fn hold(
    harness: &mut Shell,
    modifiers: Modifiers,
    key: Key,
    repeats: usize,
) -> Vec<ViewportCommand> {
    let mut sent = Vec::new();
    for repeat in std::iter::once(false).chain(std::iter::repeat_n(true, repeats)) {
        harness.input_mut().events.push(egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat,
            modifiers,
        });
        harness.step();
        sent.extend(window_commands(harness));
    }
    harness.input_mut().events.push(egui::Event::Key {
        key,
        physical_key: Some(key),
        pressed: false,
        repeat: false,
        modifiers,
    });
    harness.step();
    sent.extend(window_commands(harness));
    harness.run_ok();
    sent
}

#[test]
fn a_held_shortcut_acts_once_and_its_repeats_reach_nothing_else() {
    covers!(UI: "UX-002", "UX-007", "UX-121");
    // The presses of the shortcuts' keys that the app left in a frame's input for whatever is
    // drawn after it: none, whether first presses or repeats.
    let left = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&left);
    let mut harness = Rig::new().mount_then(1280.0, move |ui, _| {
        let found = ui.input(|input| {
            input
                .events
                .iter()
                .filter(|event| {
                    matches!(
                        event,
                        egui::Event::Key {
                            key: Key::B | Key::I | Key::M | Key::W,
                            pressed: true,
                            ..
                        }
                    )
                })
                .count()
        });
        count.fetch_add(found, Ordering::Relaxed);
    });
    // Windows: a held Ctrl+B hides the navigator once, and its repeats show it no more than
    // they hide it again.
    let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
    assert!(region_shown(&harness, Region::Navigator));
    let _ = hold(&mut harness, ctrl, Key::B, 7);
    assert!(
        !region_shown(&harness, Region::Navigator),
        "the repeats toggled it back"
    );
    let _ = hold(&mut harness, ctrl, Key::I, 7);
    assert!(
        region_shown(&harness, Region::Inspector),
        "the repeats toggled it back"
    );
    // A Mac: a held Command-M minimizes the window once.
    harness.ctx.set_os(OperatingSystem::Mac);
    let command = Modifiers::MAC_CMD | Modifiers::COMMAND;
    assert_eq!(
        hold(&mut harness, command, Key::M, 5),
        [ViewportCommand::Minimized(true)]
    );
    assert_eq!(
        hold(&mut harness, command, Key::W, 5),
        [ViewportCommand::Close]
    );
    assert_eq!(
        left.load(Ordering::Relaxed),
        0,
        "a shortcut's press reached what is drawn after the app"
    );
}

/// Draws `add` at the foot of the workspace, on the shell's layer, as a screen draws its controls:
/// the shell tells which region holds a control by its layer and where it is. No screen of this
/// version has a code field, so the tests of the focus rules for one draw it here.
fn in_the_workspace(ui: &mut egui::Ui, app: &App, add: impl FnOnce(&mut egui::Ui)) {
    let Some(workspace) = app.region_rect(Region::Workspace) else {
        return;
    };
    let rect = egui::Rect::from_min_size(
        workspace.left_bottom() + Vec2::new(24.0, -200.0),
        Vec2::new(320.0, 180.0),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(rect), add);
}

/// The id of the control a test draws, once drawn.
type Drawn = Arc<Mutex<Option<egui::Id>>>;

fn drawn(cell: &Drawn) -> egui::Id {
    cell.lock().unwrap().expect("the control was drawn")
}

#[test]
fn escape_in_a_code_field_of_a_region_leaves_it_and_tab_moves_on() {
    covers!(UI: "UX-121");
    let field: Drawn = Arc::default();
    let cell = Arc::clone(&field);
    let mut text = String::from("select 1");
    let mut harness = Rig::new().mount_then(1280.0, move |ui, app| {
        in_the_workspace(ui, app, |ui| {
            let response = TextArea::code("Query", &mut text).show(ui);
            *cell.lock().unwrap() = Some(response.id);
        });
    });
    let field = drawn(&field);
    harness.ctx.memory_mut(|memory| memory.request_focus(field));
    harness.run_ok();
    assert_eq!(focused(&harness), Some(field));
    // Tab indents there; Escape is the way out, and the shell leaves it so.
    press(&mut harness, Key::Escape);
    assert_ne!(
        focused(&harness),
        Some(field),
        "Escape gave the focus back to the code field, which then cannot be left"
    );
    press(&mut harness, Key::Tab);
    let next = focused(&harness);
    assert!(
        next.is_some() && next != Some(field),
        "Tab after Escape did not move on"
    );
}

#[test]
fn a_control_outside_the_regions_is_not_the_one_escape_gives_the_focus_back_to() {
    covers!(UI: "UX-121");
    // A menu or a dialog: a layer of its own over the regions, which gives the focus back
    // itself when Escape closes it. This one does nothing on Escape, so what the shell does
    // shows.
    let outside: Drawn = Arc::default();
    let cell = Arc::clone(&outside);
    let mut harness = Rig::new().mount_then(1280.0, move |ui, _| {
        let _ = egui::Area::new(egui::Id::unique("test-overlay"))
            .order(egui::Order::Foreground)
            .fixed_pos(Pos2::new(600.0, 300.0))
            .show(ui.ctx(), |ui| {
                *cell.lock().unwrap() = Some(ui.button("Outside").id);
            });
    });
    // First a control of a region, then the one outside.
    harness
        .get_by_role_and_label(Role::Button, "Show inspector")
        .focus();
    harness.run_ok();
    let outside = drawn(&outside);
    harness
        .ctx
        .memory_mut(|memory| memory.request_focus(outside));
    harness.run_ok();
    assert_eq!(focused(&harness), Some(outside));
    press(&mut harness, Key::Escape);
    assert_ne!(
        focused(&harness),
        Some(outside),
        "the shell took a control outside its regions for its own"
    );
}

#[test]
fn an_id_drawn_as_a_code_field_and_later_as_another_control_loses_the_exception() {
    covers!(UI: "UX-121");
    let code = Arc::new(AtomicBool::new(true));
    let id: Drawn = Arc::default();
    let (draw_code, cell) = (Arc::clone(&code), Arc::clone(&id));
    let mut text = String::from("select 1");
    let mut harness = Rig::new().mount_then(1280.0, move |ui, app| {
        in_the_workspace(ui, app, |ui| {
            if draw_code.load(Ordering::Relaxed) {
                let response = TextArea::code("Query", &mut text).show(ui);
                *cell.lock().unwrap() = Some(response.id);
            } else if let Some(id) = *cell.lock().unwrap() {
                // The same id, now a plain control that takes the focus.
                let (rect, _) =
                    ui.allocate_exact_size(Vec2::new(120.0, 32.0), egui::Sense::hover());
                let _ = ui.interact(rect, id, egui::Sense::click());
            }
        });
    });
    let id = drawn(&id);
    code.store(false, Ordering::Relaxed);
    for _ in 0..3 {
        harness.step();
    }
    harness.ctx.memory_mut(|memory| memory.request_focus(id));
    harness.run_ok();
    assert_eq!(focused(&harness), Some(id));
    // An ordinary control of a region: Escape leaves the focus on it (UX-121).
    press(&mut harness, Key::Escape);
    assert_eq!(
        focused(&harness),
        Some(id),
        "the control is still treated as the code field it once was"
    );
}

#[test]
fn below_360_layout_points_the_window_scrolls_sideways_to_every_control_by_pointer() {
    covers!(UI: "UX-042");
    let mut rig = Rig::new();
    rig.preferences.scale = 2.0;
    // 600 screen points at 200%: a layout width of 300, narrower than the layout.
    let mut harness = rig.mount(600.0);
    let window = harness.ctx.content_rect();
    assert!(window.width() < breakpoint::NARROWEST - 50.0);
    assert!(region_rect(&harness, Region::TopBar).width() > window.width());
    // The right-most control of the top bar starts out of sight.
    let toggle = harness
        .get_by_role_and_label(Role::Button, "Show inspector")
        .rect();
    assert!(toggle.right() > window.right(), "{toggle:?} is in sight");
    // A sideways scroll over the top bar, as a trackpad sends it, brings it into sight.
    let over = Pos2::new(
        window.center().x,
        region_rect(&harness, Region::TopBar).center().y,
    );
    harness.hover_at(over);
    harness.run_ok();
    for phase in [egui::TouchPhase::Start, egui::TouchPhase::Move] {
        harness.input_mut().events.push(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(-200.0, 0.0),
            phase,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Trackpad,
        });
    }
    harness.step();
    harness.input_mut().events.push(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: Vec2::ZERO,
        phase: egui::TouchPhase::End,
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Trackpad,
    });
    harness.run_ok();
    let toggle = harness.get_by_role_and_label(Role::Button, "Show inspector");
    assert!(
        window.contains_rect(toggle.rect()),
        "{:?} is still out of sight",
        toggle.rect()
    );
    // And a pointer reaches it there.
    toggle.click();
    harness.run_ok();
    assert!(region_shown(&harness, Region::Inspector));
}

#[test]
fn the_app_menu_used_with_the_pointer_leaves_no_focus_ring_and_from_the_keyboard_returns_it() {
    covers!(UI: "UX-121");
    let mut harness = Rig::new().mount(1280.0);
    harness.get_by_role_and_label(Role::Button, "Menu").click();
    harness.run_ok();
    harness
        .get_by_role_and_label(Role::MenuItem, "About FireCraft")
        .click();
    harness.run_ok();
    assert_eq!(harness.state().0.destination(), Destination::Settings);
    assert_eq!(focused(&harness), None, "a click left a focus ring");
    // An item chosen without the focus ever entering the menu leaves none either.
    harness.get_by_role_and_label(Role::Button, "Menu").click();
    harness.run_ok();
    harness
        .get_by_role_and_label(Role::MenuItem, "About FireCraft")
        .click_accesskit();
    harness.run_ok();
    assert!(harness.query_by_role(Role::Menu).is_none());
    assert_eq!(
        focused(&harness),
        None,
        "choosing an item left a focus ring"
    );
    // From the keyboard, Escape closes it and the focus is back on its button.
    harness.get_by_role_and_label(Role::Button, "Menu").focus();
    harness.run_ok();
    press(&mut harness, Key::Enter);
    assert!(harness.query_by_role(Role::Menu).is_some());
    press(&mut harness, Key::Escape);
    assert!(has_focus(&harness, Role::Button, "Menu"));
}

/// The window commands of UX-007 (minimize and close) the app sent in the last frame.
fn window_commands(harness: &Shell) -> Vec<ViewportCommand> {
    harness
        .output()
        .viewport_output
        .get(&ViewportId::ROOT)
        .unwrap()
        .commands
        .iter()
        .filter(|command| {
            matches!(
                command,
                ViewportCommand::Minimized(_) | ViewportCommand::Close
            )
        })
        .cloned()
        .collect()
}

/// Presses `key` with `modifiers`, as the host reports it, pressed and released within one
/// frame, and returns the window commands of that frame and of the few after it. Each step runs
/// one frame, so that no frame's commands go unread.
fn window_commands_after(
    harness: &mut Shell,
    modifiers: Modifiers,
    key: Key,
) -> Vec<ViewportCommand> {
    for pressed in [true, false] {
        harness.input_mut().events.push(egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers,
        });
    }
    let mut sent = Vec::new();
    for _ in 0..4 {
        harness.step();
        sent.extend(window_commands(harness));
    }
    sent
}

#[test]
fn on_a_mac_command_m_minimizes_and_command_w_closes_the_window_once_each() {
    covers!(UI: "UX-007");
    let mut harness = Rig::new().mount(1280.0);
    harness.ctx.set_os(egui::os::OperatingSystem::Mac);
    // What the host reports for the Command key on a Mac (egui-winit sets both).
    let command = Modifiers::MAC_CMD | Modifiers::COMMAND;
    assert_eq!(
        window_commands_after(&mut harness, command, Key::M),
        [ViewportCommand::Minimized(true)]
    );
    assert_eq!(
        window_commands_after(&mut harness, command, Key::W),
        [ViewportCommand::Close]
    );
    // The letters alone do nothing, nor do they with Shift, Option or Control held as well as
    // Command, nor with Control alone.
    assert_eq!(
        window_commands_after(&mut harness, Modifiers::NONE, Key::M),
        []
    );
    assert_eq!(
        window_commands_after(&mut harness, Modifiers::NONE, Key::W),
        []
    );
    for (extra, name) in [
        (Modifiers::SHIFT, "Shift"),
        (Modifiers::ALT, "Option"),
        (Modifiers::CTRL, "Control"),
    ] {
        for key in [Key::M, Key::W] {
            assert_eq!(
                window_commands_after(&mut harness, command | extra, key),
                [],
                "Command-{name}-{key:?}"
            );
        }
    }
    for key in [Key::M, Key::W] {
        assert_eq!(
            window_commands_after(&mut harness, Modifiers::CTRL, key),
            [],
            "Control-{key:?}"
        );
    }
    // With Settings open and its search field being edited, the keys still work and type
    // nothing.
    focus_search(&mut harness, "ab");
    assert_eq!(
        window_commands_after(&mut harness, command, Key::M),
        [ViewportCommand::Minimized(true)]
    );
    assert_eq!(
        window_commands_after(&mut harness, command, Key::W),
        [ViewportCommand::Close]
    );
    assert_eq!(harness.state().0.destination(), Destination::Settings);
    let field = harness.get_by_role_and_label(Role::TextInput, "Search settings");
    assert_eq!(field.value().as_deref(), Some("ab"), "the shortcut typed");
}

#[test]
fn the_window_shortcuts_do_nothing_on_windows_or_on_the_web() {
    covers!(UI: "UX-007");
    let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
    let cases = [
        // Windows: Ctrl+M and Ctrl+W mean nothing for a window there.
        (PlatformKind::Desktop, OperatingSystem::Windows, ctrl),
        (PlatformKind::Desktop, OperatingSystem::Nix, ctrl),
        // The web, on any system: the keys belong to the browser.
        (
            PlatformKind::Web,
            OperatingSystem::Mac,
            Modifiers::MAC_CMD | Modifiers::COMMAND,
        ),
        (PlatformKind::Web, OperatingSystem::Windows, ctrl),
    ];
    for (platform, os, modifiers) in cases {
        let mut rig = Rig::new();
        rig.platform = platform;
        let mut harness = rig.mount(1280.0);
        harness.ctx.set_os(os);
        for key in [Key::M, Key::W] {
            assert_eq!(
                window_commands_after(&mut harness, modifiers, key),
                [],
                "{platform:?} on {os:?}: {key:?}"
            );
        }
        click(&mut harness, "Settings");
        for key in [Key::M, Key::W] {
            assert_eq!(
                window_commands_after(&mut harness, modifiers, key),
                [],
                "{platform:?} on {os:?}, Settings open: {key:?}"
            );
        }
    }
}
