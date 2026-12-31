//! The harness of the GPUI interface (ADR-0019, QA-065, QA-066), behind the `gui` feature.
//!
//! A [`Stage`] mounts a view in a window that is never opened, with FireCraft's fonts, keys and
//! theme installed as the app installs them. A test reads the accessibility tree ([`tree`]) by
//! role and name, presses keys, walks the tab stops, moves the pointer, and takes pictures drawn
//! on the CPU ([`Stage::picture`]), which are the same on every machine and are kept as
//! [`snapshot`](crate::snapshot)s.
//!
//! The clipboard, the clock and the input are the toolkit's stand-ins for tests: nothing of the
//! machine is read or changed.

#![expect(
    clippy::panic,
    reason = "a harness reports a broken test the way a test fails, at the call that found it"
)]

pub mod contrast;
mod render;
mod text;
pub mod tree;

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use firecraft_gui::components::drawn;
use firecraft_gui::keys;
use firecraft_gui::text::ICONS;
use firecraft_gui::theme::{Appearance, Density, Mode, Pointer, Theme};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, ClipboardItem, Context, Empty, Entity,
    ExternalPaths, FileDropEvent, HeadlessAppContext, IntoElement, KeyDownEvent, KeyUpEvent,
    Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    OperatingSystem, Pixels, PlatformInput, Point, Render, ScrollDelta, ScrollEvent,
    TestAppContext, TestDispatcher, VisualTestContext, Window, font, point, px, size,
};
use gpui_renderer_wgpu::CosmicTextSystem;
use image::RgbaImage;

use contrast::{Contrast, Seen};
pub use tree::{Node, Tree};

/// The most tab stops a walk follows before it is taken to have no end.
const MOST_STOPS: usize = 1_000;
/// How much of a focus ring may be cut off, in points, with the ring still counting as seen: its
/// line is two points wide on each side.
const RING_CUT: f32 = 3.0;

/// How a view is mounted.
#[derive(Clone, Copy, Debug)]
pub struct Setup {
    /// The window, in points.
    pub width: f32,
    pub height: f32,
    pub mode: Mode,
    pub density: Density,
    /// The interface scale (UX-068), and the pointer in use (UX-044).
    pub zoom: f32,
    pub pointer: Pointer,
    /// Whether the system asks for reduced motion (UX-125). On unless a test is about motion, so
    /// that a picture does not depend on the clock.
    pub still: bool,
    /// The physical pixels in a point.
    pub scale: f32,
    /// Whether the keyboard is a Mac's, with Cmd for Ctrl. Off on every machine unless a test is
    /// about it, so that a picture names the same keys everywhere.
    pub mac: bool,
    /// Whether assistive technology listens to the window. See [`Setup::unheard`].
    pub heard: bool,
}

impl Setup {
    /// A window of this size, dark, comfortable and still.
    #[must_use]
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            width,
            height,
            mode: Mode::Dark,
            density: Density::Comfortable,
            zoom: 1.0,
            pointer: Pointer::Fine,
            still: true,
            scale: 1.0,
            mac: false,
            heard: true,
        }
    }

    #[must_use]
    pub fn mode(self, mode: Mode) -> Self {
        Self { mode, ..self }
    }

    #[must_use]
    pub fn density(self, density: Density) -> Self {
        Self { density, ..self }
    }

    /// At the interface scale `zoom`, 1 for 100%.
    #[must_use]
    pub fn zoom(self, zoom: f32) -> Self {
        Self { zoom, ..self }
    }

    #[must_use]
    pub fn pointer(self, pointer: Pointer) -> Self {
        Self { pointer, ..self }
    }

    /// What the setup says of the appearance.
    #[must_use]
    pub fn appearance(self) -> Appearance {
        Appearance {
            density: self.density,
            scale: self.zoom,
            pointer: self.pointer,
            ..Appearance::default()
        }
    }

    /// Without assistive technology. It is there to measure what a view costs by itself, since a
    /// view that is heard hands all it says over with each frame. There is no
    /// accessibility tree then, and [`Stage::tree`] fails: a test of what a view says or does is
    /// never mounted like this.
    #[must_use]
    pub fn unheard(self) -> Self {
        Self {
            heard: false,
            ..self
        }
    }

    /// With the keyboard of a Mac.
    #[must_use]
    pub fn mac(self) -> Self {
        Self { mac: true, ..self }
    }

    #[must_use]
    pub fn moving(self) -> Self {
        Self {
            still: false,
            ..self
        }
    }

    #[must_use]
    pub fn scale(self, scale: f32) -> Self {
        Self { scale, ..self }
    }

    /// Mounts the view that `build` makes.
    ///
    /// # Panics
    /// The view cannot be mounted: the embedded fonts cannot be read, or its first frame fails.
    pub fn mount<V: Render + 'static>(
        self,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V,
    ) -> Stage<V> {
        let text = Arc::new(text::Lines::of(CosmicTextSystem::new_without_system_fonts(
            firecraft_gui::text::SANS,
        )));
        let lines = Arc::clone(&text);
        let seen = Rc::<RefCell<Seen>>::default();
        let tells = Rc::clone(&seen);
        let mut headless = HeadlessAppContext::with_platform(text, Arc::new(()), move || {
            let renderer = render::CpuRenderer::telling(Rc::clone(&tells));
            Ok(Some(Box::new(renderer)))
        });
        headless.update(|cx| {
            firecraft_gui::install(cx).unwrap_or_else(|error| panic!("cannot install: {error}"));
            assert_eq!(
                keys::is_mac(),
                cfg!(target_os = "macos"),
                "the interface takes the machine's keyboard when it is installed"
            );
            keys::set_mac(self.mac);
            let icons = cx.text_system().resolve_font(&font(ICONS));
            seen.borrow_mut().has_icons_in(icons);
            cx.set_global(Theme::new(self.mode, &self.appearance()));
            cx.set_reduce_motion(self.still);
        });
        let extent = size(px(self.width), px(self.height));
        let mut view = None;
        let frames = Rc::<Frames>::default();
        let count = Rc::clone(&frames);
        let window: AnyWindowHandle = headless
            .open_window(extent, |window, cx| {
                let built = cx.new(|cx| build(window, cx));
                view = Some(built.clone());
                cx.new(|_| Counted {
                    view: built,
                    frames: count,
                })
            })
            .unwrap_or_else(|error| panic!("cannot mount the view: {error:#}"))
            .into();
        // The helpers that act on a window belong to the toolkit's other test context. Its
        // parts are public so that one can stand on the app of this one, which alone takes a
        // renderer.
        let mut cx = TestAppContext::build(TestDispatcher::new(0), None);
        cx.app = headless.app.clone();
        cx.background_executor = headless.background_executor.clone();
        cx.foreground_executor = headless.foreground_executor.clone();
        // The toolkit's stand-in for a window starts at two pixels a point.
        cx.simulate_window_scale_factor_change(window, self.scale);
        let mut stage = Stage {
            scale: self.scale,
            moves: !self.still,
            view: view.unwrap_or_else(|| panic!("the window built no view")),
            cx: VisualTestContext::from_window(window, &cx),
            headless,
            window,
            frames,
            seen,
            lines,
        };
        // The window that a user works in. In another one the toolkit tells nobody that the focus
        // came or went.
        stage.cx.update(|window, _| window.activate_window());
        if self.heard {
            stage.cx.simulate_accessibility_activation();
        }
        stage.settle();
        stage
    }
}

/// What is known of the frames of a window.
#[derive(Default)]
struct Frames {
    drawn: Cell<usize>,
    /// The number of the frame whose accessibility tree is wanted, though another one follows it
    /// at once.
    wanted: Cell<Option<usize>>,
    tree: RefCell<Option<String>>,
}

/// The root of a window, which counts how often the window is drawn.
struct Counted<V: 'static> {
    view: Entity<V>,
    frames: Rc<Frames>,
}

impl<V: Render> Render for Counted<V> {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let drawn = self.frames.drawn.get();
        if self.frames.wanted.get() == Some(drawn) {
            self.frames.wanted.set(None);
            self.frames.tree.replace(window.debug_a11y_tree_json());
        }
        self.frames.drawn.set(drawn.saturating_add(1));
        self.view.clone()
    }
}

/// A mounted view. See the module documentation.
pub struct Stage<V: 'static> {
    scale: f32,
    /// Whether transitions are drawn, which most tests turn off.
    moves: bool,
    view: Entity<V>,
    cx: VisualTestContext,
    headless: HeadlessAppContext,
    window: AnyWindowHandle,
    frames: Rc<Frames>,
    seen: Rc<RefCell<Seen>>,
    lines: Arc<text::Lines>,
}

impl<V: Render + 'static> Stage<V> {
    /// Draws a frame and lets everything that waits finish.
    pub fn settle(&mut self) {
        self.cx.update(|window, _| window.refresh());
        self.cx.run_until_parked();
    }

    /// Goes to another window and comes back to this one.
    ///
    /// # Panics
    /// The other window cannot be opened, or does not come to the front.
    pub fn go_away_and_back(&mut self) {
        // Another window of the same app takes the front; the test context cannot send this one
        // behind, since it does not know the headless app's platform.
        let other: AnyWindowHandle = self
            .headless
            .open_window(size(px(10.0), px(10.0)), |_, cx| cx.new(|_| Empty))
            .unwrap_or_else(|error| panic!("cannot open another window: {error:#}"))
            .into();
        let brings_forward = |cx: &mut VisualTestContext, window: AnyWindowHandle| {
            cx.update_window(window, |_, window, _| window.activate_window())
                .unwrap_or_else(|error| panic!("the window is gone: {error:#}"));
        };
        let is_in_front =
            |cx: &mut VisualTestContext| cx.update(|window, _| window.is_window_active());
        brings_forward(&mut self.cx, other);
        self.settle();
        assert!(!is_in_front(&mut self.cx), "the other window is in front");
        brings_forward(&mut self.cx, self.window);
        self.settle();
        assert!(is_in_front(&mut self.cx), "this window is in front again");
        self.cx
            .update_window(other, |_, window, _| window.remove_window())
            .unwrap_or_else(|error| panic!("the window is gone: {error:#}"));
        self.settle();
    }

    /// Moves the clock on.
    pub fn advance(&mut self, by: Duration) {
        self.headless.advance_clock(by);
        self.settle();
    }

    /// How often the window was drawn so far.
    #[must_use]
    pub fn drawn(&self) -> usize {
        self.frames.drawn.get()
    }

    /// Lets `by` pass without touching the window, a tenth of a second at a time, and gives it
    /// the frames it asks for. How many it drew or asked for, which is none while it is idle.
    pub fn wait(&mut self, by: Duration) -> usize {
        const STEP: Duration = Duration::from_millis(100);
        let before = self.drawn();
        let mut asked = 0_usize;
        let mut left = by;
        while !left.is_zero() {
            let step = left.min(STEP);
            left = left.saturating_sub(step);
            self.headless.advance_clock(step);
            self.cx.run_until_parked();
            let frames = self.cx.update(|window, cx| window.simulate_next_frame(cx));
            asked = asked.saturating_add(frames);
        }
        self.cx.run_until_parked();
        self.drawn().saturating_sub(before).saturating_add(asked)
    }

    /// Lets other threads wake what waits in the window, as those of the engine do. Time passes as
    /// before, but the order of what they do is not the same in every run.
    pub fn follow_other_threads(&self) {
        self.headless.allow_parking();
    }

    /// Presses `key` and looks at once: the accessibility tree of the first frame after it, drawn
    /// before anything that waits had its turn. None when no frame was drawn.
    ///
    /// # Panics
    /// The key is not one the toolkit knows.
    pub fn press_and_look(&mut self, key: &str) -> Option<Tree> {
        // The first key after the pointer has the toolkit draw what was there before once more,
        // which no screen shows. A key that means nothing takes that frame.
        self.press("f24");
        let keystroke = self.stroke(key);
        self.look(|window, cx| {
            window.dispatch_keystroke(keystroke, cx);
        })
    }

    /// The same for the primary button, whose press is already over: only its release counts.
    pub fn click_and_look(&mut self, node: &Node) -> Option<Tree> {
        let at = node.middle();
        self.push(at, MouseButton::Left, Modifiers::default(), 1);
        self.look(|window, cx| {
            let released = MouseUpEvent {
                button: MouseButton::Left,
                position: place(at),
                modifiers: Modifiers::default(),
                click_count: 1,
            };
            window.dispatch_event(PlatformInput::MouseUp(released), cx);
        })
    }

    fn look(&mut self, input: impl FnOnce(&mut Window, &mut App)) -> Option<Tree> {
        // What came before is drawn, so that the next frame is the input's.
        self.cx.run_until_parked();
        let first = self.drawn().saturating_add(1);
        self.frames.wanted.set(Some(first));
        self.frames.tree.replace(None);
        self.cx.update(input);
        self.frames.wanted.set(None);
        if self.drawn() < first {
            return None;
        }
        let kept = self.frames.tree.take();
        Some(match kept {
            Some(json) => Tree::read(&json, self.scale)
                .unwrap_or_else(|error| panic!("cannot read the tree: {error}")),
            None => self.tree(),
        })
    }

    /// The lines of text drawn since the last call, or since the view was mounted, with those that
    /// are drawn and not told to assistive technology. A line that still stands as it did is not
    /// among them again.
    pub fn drawn_text(&mut self) -> BTreeSet<String> {
        self.settle();
        self.lines.take()
    }

    /// Reads the view.
    pub fn read<R>(&mut self, read: impl FnOnce(&V) -> R) -> R {
        self.view.read_with(&self.cx, |view, _| read(view))
    }

    /// Changes the view.
    pub fn change<R>(
        &mut self,
        change: impl FnOnce(&mut V, &mut Window, &mut Context<V>) -> R,
    ) -> R {
        let view = self.view.clone();
        let result = self
            .cx
            .update(|window, cx| view.update(cx, |view, cx| change(view, window, cx)));
        self.settle();
        result
    }

    /// The accessibility tree of the last frame.
    ///
    /// # Panics
    /// The toolkit reports no tree.
    pub fn tree(&mut self) -> Tree {
        let json = self
            .cx
            .update(|window, _| window.debug_a11y_tree_json())
            .unwrap_or_else(|| panic!("the window has no accessibility tree"));
        Tree::read(&json, self.scale)
            .unwrap_or_else(|error| panic!("cannot read the tree: {error}"))
    }

    /// The node of `role` with exactly this name. See [`Tree::get`].
    pub fn node(&mut self, role: &str, name: &str) -> Node {
        self.tree().get(role, name).clone()
    }

    /// Presses and releases each of `keys`, which spaces separate, as in `"shift-tab enter"`.
    /// `secondary-` is Cmd with the keyboard of a Mac ([`Setup::mac`]) and Ctrl otherwise.
    ///
    /// # Panics
    /// A key is not one the toolkit knows.
    pub fn press(&mut self, keys: &str) {
        for key in keys.split(' ') {
            let keystroke = self.stroke(key);
            self.cx.update(|window, cx| {
                window.dispatch_keystroke(keystroke.clone(), cx);
            });
            self.cx.run_until_parked();
            self.send(PlatformInput::KeyUp(KeyUpEvent { keystroke }));
        }
        self.settle();
    }

    /// The same for one key that only moves the focus: what it changes is drawn, and the window is
    /// not drawn once more without a change, which is what [`Self::press`] does.
    ///
    /// # Panics
    /// The key is not one the toolkit knows.
    pub fn step(&mut self, key: &str) {
        let keystroke = self.stroke(key);
        self.cx.update(|window, cx| {
            window.dispatch_keystroke(keystroke.clone(), cx);
        });
        self.cx.run_until_parked();
        self.send(PlatformInput::KeyUp(KeyUpEvent { keystroke }));
    }

    /// The part of each focus ring of the last frame that can be seen, as left, top, right and
    /// bottom, in points. One that is cut off, in part or in whole, is not among them.
    pub fn rings(&mut self) -> Vec<[f32; 4]> {
        // The frame is drawn anew, so that the rings are those that are there now.
        let extent = self.cx.update(|window, cx| {
            let _ = drawn::take(cx);
            window.refresh();
            window.viewport_size()
        });
        self.cx.run_until_parked();
        let rings = self.cx.update(|_, cx| drawn::take(cx));
        let whole = |it: &drawn::Drawn| {
            let shown = it.seen.intersect(&Bounds::new(Point::default(), extent));
            // A ring that is larger than what it scrolls in cannot be seen whole.
            let is_whole = |all: Pixels, seen: Pixels| f32::from(all) - f32::from(seen) < RING_CUT;
            is_whole(it.ring.size.width, shown.size.width)
                && is_whole(it.ring.size.height, shown.size.height)
        };
        let edges = |it: drawn::Drawn| {
            let (from, to) = (it.ring.origin, it.ring.bottom_right());
            [from.x, from.y, to.x, to.y].map(f32::from)
        };
        rings.into_iter().filter(whole).map(edges).collect()
    }

    /// Holds `key` down without releasing it.
    ///
    /// # Panics
    /// The key is not one the toolkit knows.
    pub fn hold(&mut self, key: &str) {
        self.down(key, false);
    }

    /// What a key that is held down sends again and again.
    ///
    /// # Panics
    /// The key is not one the toolkit knows.
    pub fn repeat(&mut self, key: &str) {
        self.down(key, true);
    }

    /// Lets go of a key that is held.
    ///
    /// # Panics
    /// The key is not one the toolkit knows.
    pub fn let_go(&mut self, key: &str) {
        let keystroke = self.stroke(key);
        self.send(PlatformInput::KeyUp(KeyUpEvent { keystroke }));
        self.settle();
    }

    /// Presses `key` as a keyboard with AltGr sends it, which reports Ctrl and Alt, where it types
    /// `sign`. The system says that the sign goes first when `preferred`; a browser does not.
    ///
    /// # Panics
    /// The key is not one the toolkit knows.
    pub fn compose(&mut self, key: &str, sign: &str, preferred: bool) {
        let mut keystroke = self.stroke(key);
        keystroke.key_char = Some(sign.to_owned());
        self.send(PlatformInput::KeyDown(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: preferred,
        }));
        self.send(PlatformInput::KeyUp(KeyUpEvent { keystroke }));
        self.settle();
    }

    fn down(&mut self, key: &str, is_held: bool) {
        let keystroke = self.stroke(key);
        self.send(PlatformInput::KeyDown(KeyDownEvent {
            keystroke,
            is_held,
            prefer_character_input: false,
        }));
        self.settle();
    }

    /// Types `text`, one character at a time.
    pub fn enter(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.settle();
    }

    fn stroke(&mut self, key: &str) -> Keystroke {
        let os = if keys::is_mac() {
            OperatingSystem::Mac
        } else {
            OperatingSystem::Linux
        };
        Keystroke::parse_with_os(key, os).unwrap_or_else(|error| panic!("{key:?}: {error}"))
    }

    fn send(&mut self, event: PlatformInput) {
        self.cx.update(|window, cx| {
            window.dispatch_event(event, cx);
        });
        self.cx.run_until_parked();
    }

    /// Moves the pointer to `at`, in points.
    pub fn point_at(&mut self, at: (f32, f32)) {
        self.send(PlatformInput::MouseMove(MouseMoveEvent {
            position: place(at),
            pressed_button: None,
            modifiers: Modifiers::default(),
        }));
        self.settle();
    }

    /// Moves the pointer over the middle of `node`.
    pub fn hover(&mut self, node: &Node) {
        self.point_at(node.middle());
    }

    /// Presses the button at `at` and does not release it.
    pub fn push(
        &mut self,
        at: (f32, f32),
        button: MouseButton,
        modifiers: Modifiers,
        count: usize,
    ) {
        self.point_at(at);
        self.send(PlatformInput::MouseDown(MouseDownEvent {
            button,
            position: place(at),
            modifiers,
            click_count: count,
            first_mouse: false,
        }));
        self.settle();
    }

    /// Releases the button at `at`.
    pub fn release(&mut self, at: (f32, f32), button: MouseButton, modifiers: Modifiers) {
        self.release_after(at, button, modifiers, 1);
    }

    /// The same as the end of the `count`th press in a row.
    fn release_after(
        &mut self,
        at: (f32, f32),
        button: MouseButton,
        modifiers: Modifiers,
        count: usize,
    ) {
        self.send(PlatformInput::MouseUp(MouseUpEvent {
            button,
            position: place(at),
            modifiers,
            click_count: count,
        }));
        self.settle();
    }

    /// Clicks twice at `at` in a row, as a system reports it.
    pub fn double_click_at(&mut self, at: (f32, f32)) {
        for count in [1, 2] {
            self.push(at, MouseButton::Left, Modifiers::default(), count);
            self.release_after(at, MouseButton::Left, Modifiers::default(), count);
        }
    }

    /// Clicks at `at`, in points.
    pub fn click_at(&mut self, at: (f32, f32)) {
        self.click_with(at, MouseButton::Left, Modifiers::default());
    }

    /// Clicks at `at` with `button` while `modifiers` are held.
    pub fn click_with(&mut self, at: (f32, f32), button: MouseButton, modifiers: Modifiers) {
        self.push(at, button, modifiers, 1);
        self.release(at, button, modifiers);
    }

    /// Clicks the middle of `node`.
    pub fn click(&mut self, node: &Node) {
        self.click_at(node.middle());
    }

    /// Clicks the node of `role` with exactly this name.
    pub fn click_on(&mut self, role: &str, name: &str) {
        let node = self.node(role, name);
        self.click(&node);
    }

    /// Gives the window another size, in points.
    pub fn resize(&mut self, width: f32, height: f32) {
        self.resize_and_wait(width, height);
        self.settle();
    }

    /// The same without the frame that [`Self::settle`] draws in any case: what is only right in a
    /// second frame has to ask for that itself, as in a window that stands still afterwards.
    pub fn resize_and_wait(&mut self, width: f32, height: f32) {
        self.cx.simulate_resize(size(px(width), px(height)));
        self.cx.run_until_parked();
    }

    /// Drags files over the window to `at`, and drops them there when `drop` says so.
    pub fn drag_files(&mut self, paths: &[&str], at: (f32, f32), drop: bool) {
        let position = place(at);
        let paths = ExternalPaths(paths.iter().map(PathBuf::from).collect());
        self.send(PlatformInput::FileDrop(FileDropEvent::Entered {
            position,
            paths,
        }));
        self.send(PlatformInput::FileDrop(FileDropEvent::Pending { position }));
        if drop {
            self.send(PlatformInput::FileDrop(FileDropEvent::Submit { position }));
        }
        self.settle();
    }

    /// Drags from one place to another with the primary button, by way of the middle.
    pub fn drag(&mut self, from: (f32, f32), to: (f32, f32)) {
        self.push(from, MouseButton::Left, Modifiers::default(), 1);
        let middle = (f32::midpoint(from.0, to.0), f32::midpoint(from.1, to.1));
        for at in [middle, to] {
            self.pull(at);
        }
        self.release(to, MouseButton::Left, Modifiers::default());
    }

    /// Moves the pointer to `at` while its button is held down.
    pub fn pull(&mut self, at: (f32, f32)) {
        self.send(PlatformInput::MouseMove(MouseMoveEvent {
            position: place(at),
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }));
        self.settle();
    }

    /// Turns the wheel over `at` so that the content moves by `by` points: a negative number
    /// shows what lies further right or down.
    pub fn scroll(&mut self, at: (f32, f32), by: (f32, f32)) {
        self.point_at(at);
        self.wheel(at, by);
        self.settle();
    }

    /// Turns the wheel by `by` with the pointer at `at`, where it is already: what a frame of
    /// scrolling costs is the time that this takes, because nothing is drawn twice.
    pub fn wheel(&mut self, at: (f32, f32), by: (f32, f32)) {
        self.send(PlatformInput::Scroll(ScrollEvent {
            position: place(at),
            delta: ScrollDelta::Pixels(place(by)),
            ..ScrollEvent::default()
        }));
    }

    /// Presses Tab (or Shift+Tab) from where the focus is until it comes back to the first
    /// control it reached, and returns the controls in the order they took the focus.
    ///
    /// # Panics
    /// The focus goes nowhere, goes to something that is not in the tree, or never comes back:
    /// a keyboard user would be stuck or lost there (UX-121).
    pub fn walk(&mut self, forward: bool) -> Vec<Node> {
        let mut reached: Vec<Node> = Vec::new();
        for _ in 0..MOST_STOPS {
            self.step(if forward { "tab" } else { "shift-tab" });
            let tree = self.tree();
            let Some(now) = tree.focus_owner() else {
                panic!(
                    "the focus is on nothing in the tree after {}",
                    reached
                        .last()
                        .map_or_else(|| String::from("the start"), ToString::to_string)
                );
            };
            if reached.first().is_some_and(|first| first.id == now.id) {
                return reached;
            }
            assert!(
                reached.iter().all(|node| node.id != now.id),
                "the focus is caught: it came back to {now} without reaching the start"
            );
            reached.push(now.clone());
        }
        panic!("the focus never comes back after {MOST_STOPS} stops");
    }

    /// The text on the toolkit's stand-in for the clipboard.
    pub fn clipboard(&mut self) -> Option<String> {
        self.cx
            .update(|_, cx| cx.read_from_clipboard())
            .and_then(|item| item.text())
    }

    /// Puts text on the toolkit's stand-in for the clipboard.
    pub fn set_clipboard(&mut self, text: &str) {
        self.cx
            .update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned())));
    }

    /// The view as it is now, drawn on the CPU.
    ///
    /// # Panics
    /// The view draws something the renderer does not know, or something that cannot be told from
    /// what lies under it (UX-064), or something that the check does not measure and does not know.
    pub fn picture(&mut self) -> RgbaImage {
        let picture = self.drawn_picture();
        let contrast = self.judged();
        let faint: Vec<String> = contrast.faint.iter().map(ToString::to_string).collect();
        assert!(faint.is_empty(), "{contrast}:\n{}", faint.join("\n"));
        let unknown = contrast.unmeasured.iter().map(ToString::to_string);
        let unknown: Vec<String> = unknown.collect();
        assert!(unknown.is_empty(), "{contrast}:\n{}", unknown.join("\n"));
        picture
    }

    /// Draws the view and tells how well what is on it can be seen, and what of it may be weaker.
    /// [`Self::picture`] fails on what is too weak.
    ///
    /// # Panics
    /// The view draws something the renderer does not know.
    pub fn contrast(&mut self) -> Contrast {
        self.drawn_picture();
        self.judged()
    }

    fn drawn_picture(&mut self) -> RgbaImage {
        self.headless
            .capture_screenshot(self.window)
            .unwrap_or_else(|error| panic!("cannot draw the view: {error:#}"))
    }

    fn judged(&mut self) -> Contrast {
        // What is weak, and what is not measured, is looked up in what the interface says of itself.
        let tree = self.tree();
        let later = self.seen_later();
        let is_asked = contrast::focused_in_lower_list(&tree).is_some();
        let rings = if is_asked { self.rings() } else { Vec::new() };
        let seen = self.seen.borrow();
        seen.judged(&tree, self.scale, later.as_ref(), &rings)
    }

    /// What is seen a moment later, when something weak is drawn in part and may be fading: that
    /// looks different then. The clock of the stage goes on by that moment.
    fn seen_later(&mut self) -> Option<Seen> {
        const MOMENT: Duration = Duration::from_millis(5);
        // Only a stage that moves is asked, since its window then goes on by a frame.
        if !self.moves || !self.seen.borrow().is_any_faint_in_part() {
            return None;
        }
        if self.cx.update(|window, cx| window.simulate_next_frame(cx)) == 0 {
            return None;
        }
        let now = self.seen.borrow().clone();
        self.advance(MOMENT);
        self.drawn_picture();
        Some(self.seen.replace(now))
    }

    /// Compares the view with the committed picture `name`. See [`crate::snapshot`].
    ///
    /// # Panics
    /// The picture differs or is missing.
    pub fn matches(&mut self, name: &str) {
        let picture = self.picture();
        crate::snapshot::accept(&picture, name).unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

fn place((x, y): (f32, f32)) -> Point<Pixels> {
    point(px(x), px(y))
}
