//! Buttons, with a label or with an icon alone.

use std::rc::Rc;

use gpui::accesskit::HasPopup;
use gpui::prelude::*;
use gpui::{
    AnyWeakEntity, App, Bounds, ClickEvent, ElementId, FocusHandle, Global, GlobalElementId, Hsla,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Rgba, Role,
    SharedString, WeakEntity, WeakFocusHandle, Window, canvas, div, px, svg,
};

use super::dialog;
use super::menu::Menu;
use super::spinner::spinner;
use super::tooltip::{self, Tip, attach};
use super::{Elapsed, Look, Use, focus_of, from_now, is_ringed, ring};
use crate::icons::{Draw as _, Icon};
use crate::semantics::{Describe as _, States};
use crate::text::{Type, Typeset as _, inert, spoken};
use crate::theme::Theme;

/// What a button is for, which sets how much it stands out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// The one main action of a view.
    Primary,
    #[default]
    Secondary,
    /// An action among many, drawn without an edge until it is pointed at.
    Quiet,
    /// An action that deletes.
    Danger,
}

/// A button's height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Height {
    /// In a row or a dense bar.
    Compact,
    #[default]
    Regular,
    Large,
}

/// Whose turn it is where one button begins something and one with the same ID stops it, or waits
/// for its end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Turn {
    #[default]
    Begins,
    Waits,
    Stops,
}

/// The button that took the last press, until the user does something else. One that goes while what
/// it began is running, and comes back by itself, is known by it.
#[derive(Default)]
struct LastPressed {
    now: Option<GlobalElementId>,
    /// What `now` was as the key or the button of the pointer went down.
    before: Option<GlobalElementId>,
    /// The last press that a button took, and how long ago. A key in between does not end it: two
    /// quick presses are two of the same with a key between them as well.
    took: Option<(GlobalElementId, Elapsed)>,
}

impl Global for LastPressed {}

impl LastPressed {
    /// Whether the last press was of the button at `place`, or a quick one that no other followed.
    fn is_of(&self, place: &GlobalElementId, cx: &App) -> bool {
        let settles = Theme::of(cx).dialog_settles;
        let mut took = self.took.iter();
        self.now.as_ref() == Some(place) || took.any(|(of, ago)| of == place && ago(cx) < settles)
    }
}

/// A press of the primary button, or of Enter or Space, and those that follow it quickly in the
/// same place: a double press is one that was meant for what stood there at first.
struct Quick {
    /// Tells it from every other one.
    number: u64,
    /// Where the pointer was, or none for a key.
    at: Option<Point<Pixels>>,
    /// How long ago the first of them was.
    ago: Elapsed,
    /// Whether the last press is not the first one.
    again: bool,
    /// The button or the field that took the first press of the pointer.
    by: Option<AnyWeakEntity>,
    /// Whether that was a button whose press may be done again at once ([`Button::repeats`]).
    repeats: bool,
    /// What had the focus when a key was pressed first.
    focus: Option<WeakFocusHandle>,
}

/// The last quick presses of the pointer and of the keyboard.
#[derive(Default)]
struct QuickPresses {
    count: u64,
    /// How often any button of the pointer was pressed.
    clicks: u64,
    pointer: Option<Quick>,
    keyboard: Option<Quick>,
}

impl Global for QuickPresses {}

impl QuickPresses {
    fn of(event: &Pressing, cx: &App) -> Option<(u64, bool)> {
        let presses = cx.try_global::<Self>()?;
        let last = match event {
            Pressing::Pointer(_) => &presses.pointer,
            Pressing::Key => &presses.keyboard,
        };
        last.as_ref().map(|quick| (quick.number, quick.again))
    }
}

/// What a control is pressed with: the primary button at a place, or Enter or Space.
#[derive(Clone, Copy)]
pub(crate) enum Pressing {
    Pointer(Point<Pixels>),
    Key,
}

/// Notes a press before anything takes it.
pub(crate) fn presses(event: &Pressing, cx: &mut App) {
    let theme = Theme::of(cx);
    let at = match event {
        Pressing::Pointer(at) => Some(*at),
        Pressing::Key => None,
    };
    let mut presses = std::mem::take(cx.default_global::<QuickPresses>());
    let last = match event {
        Pressing::Pointer(_) => {
            presses.keyboard = None;
            &mut presses.pointer
        }
        Pressing::Key => &mut presses.keyboard,
    };
    let near = |then: Option<Point<Pixels>>| match (at, then) {
        (Some(now), Some(then)) => {
            let across = f32::from(now.x) - f32::from(then.x);
            let down = f32::from(now.y) - f32::from(then.y);
            across.abs().max(down.abs()) <= theme.same_place
        }
        _ => true,
    };
    if let Some(quick) = last
        .as_mut()
        .filter(|quick| near(quick.at) && (quick.ago)(cx) < theme.dialog_settles)
    {
        quick.again = true;
    } else {
        presses.count = presses.count.wrapping_add(1);
        *last = Some(Quick {
            number: presses.count,
            at,
            ago: from_now(cx),
            again: false,
            by: None,
            repeats: false,
            focus: None,
        });
    }
    cx.set_global(presses);
}

/// Notes a press of Enter or Space before anything takes it. Returns whether it is the second one
/// of two quick presses of which the first moved the focus: what has the focus now came to it by
/// itself, as after what had it was closed. A run of them is held back however long it is.
pub(crate) fn key_presses(window: &Window, cx: &mut App) -> bool {
    presses(&Pressing::Key, cx);
    let (focus, now) = (window.focused(cx), from_now(cx));
    let Some(quick) = &mut cx.default_global::<QuickPresses>().keyboard else {
        return false;
    };
    if !quick.again {
        quick.focus = focus.map(|focus| focus.downgrade());
        return false;
    }
    let first = quick.focus.as_ref();
    let moved = first.is_some_and(|first| first.upgrade() != focus);
    if moved {
        quick.ago = now;
    }
    moved
}

/// The user pressed another key, also one that a field takes: the next Enter is no second press, and
/// is for what has the focus.
pub(crate) fn another_key(cx: &mut App) {
    cx.default_global::<QuickPresses>().keyboard = None;
}

/// Tells that `control` took the press of the pointer that goes on. While it is there, a quick press
/// close to it is one that is meant for what stands there. `repeats` says that it is a button whose
/// press may be done again at once.
pub(crate) fn taken_by(control: AnyWeakEntity, repeats: bool, cx: &mut App) {
    let last = cx.default_global::<QuickPresses>().pointer.as_mut();
    if let Some(quick) = last.filter(|quick| !quick.again) {
        quick.by = Some(control);
        quick.repeats = repeats;
    }
}

/// A button or a row was pressed: where that followed another press quickly, taken or held back, the
/// next one is measured from this one, so that a run of them is one however long it is.
pub(crate) fn goes_on(event: &Pressing, cx: &mut App) {
    let now = from_now(cx);
    let presses = cx.default_global::<QuickPresses>();
    let last = match event {
        Pressing::Pointer(_) => &mut presses.pointer,
        Pressing::Key => &mut presses.keyboard,
    };
    if let Some(quick) = last.as_mut().filter(|quick| quick.again) {
        quick.ago = now;
    }
}

/// Whether the quick presses of the pointer that go on began on a button whose press may be done again
/// at once.
fn began_on_one_that_repeats(cx: &App) -> bool {
    let presses = cx.try_global::<QuickPresses>();
    let first = presses.and_then(|presses| presses.pointer.as_ref());
    first.is_some_and(|quick| quick.repeats)
}

/// How often any button of the pointer was pressed so far, the press that goes on included.
pub(crate) fn clicks(cx: &App) -> u64 {
    cx.try_global::<QuickPresses>().map_or(0, |it| it.clicks)
}

/// Lets nothing below take the second of two quick presses of the pointer.
pub(crate) fn takes_no_second(event: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    let press = Pressing::Pointer(event.position);
    if event.button == MouseButton::Left && is_second(&press, cx) {
        goes_on(&press, cx);
        window.prevent_default();
        cx.stop_propagation();
    }
}

/// Lets nothing below take the second click of a double click. Each later one is taken, so that a run
/// of steady clicks does what it is about again and again.
pub(crate) fn takes_no_double(event: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    let press = Pressing::Pointer(event.position);
    if event.button != MouseButton::Left {
        return;
    }
    goes_on(&press, cx);
    if event.click_count == 2 && is_second(&press, cx) {
        window.prevent_default();
        cx.stop_propagation();
    }
}

/// Whether the press that is taken now follows another one quickly in the same place.
pub(crate) fn is_second(event: &Pressing, cx: &App) -> bool {
    QuickPresses::of(event, cx).is_some_and(|(_, again)| again)
}

/// Whether `event` is Enter or Space going down, which presses what has the focus.
pub(crate) fn is_press(event: &KeyDownEvent) -> bool {
    !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space")
}

/// The user presses a key or a button of the pointer: what comes from now on is an answer to that.
pub(crate) fn begins_anew(by_pointer: bool, cx: &mut App) {
    let settles = Theme::of(cx).dialog_settles;
    let took = cx.default_global::<LastPressed>().took.take();
    let took = took.filter(|(_, ago)| ago(cx) < settles);
    let last = cx.default_global::<LastPressed>();
    last.before = last.now.take();
    if by_pointer {
        last.before = last.before.take().or(took.map(|(of, _)| of));
        let presses = cx.default_global::<QuickPresses>();
        presses.clicks = presses.clicks.wrapping_add(1);
    } else {
        last.took = took;
    }
}

/// Tells how many reads and writes were begun so far.
#[derive(Clone)]
struct Begun(Rc<dyn Fn() -> u64>);

impl Global for Begun {}

/// Asks `begun` before and after a press how many reads and writes were begun so far. The answer to
/// one may come before the next frame, which then draws the button as it was.
pub fn counts(begun: impl Fn() -> u64 + 'static, cx: &mut App) {
    cx.set_global(Begun(Rc::new(begun)));
}

/// How many reads and writes were begun so far, or none where nobody counts them. See [`counts`].
#[must_use]
pub fn begun(cx: &App) -> Option<u64> {
    cx.try_global::<Begun>().map(|begun| (begun.0)())
}

fn press_on(place: &GlobalElementId, cx: &mut App) {
    cx.default_global::<LastPressed>().now = Some(place.clone());
}

/// How a button was drawn last.
struct Drawn {
    turn: Turn,
    ready: bool,
    /// When its turn came. None for one that takes a press at once.
    came: Option<Elapsed>,
    /// When a press of it began a read or a write.
    began: Option<Elapsed>,
    /// The quick presses whose first one was of it.
    first: Option<u64>,
    /// Whether the press that goes on is a second one, whose first was of what stood here before.
    late: bool,
    /// Where it is drawn.
    place: Option<Bounds<Pixels>>,
    /// Where it was before it last moved, and how many presses there had been then.
    left: Option<(u64, Option<Bounds<Pixels>>)>,
    /// See [`Button::about`].
    about: Option<u64>,
    /// The menu that it opened last.
    menu: Option<WeakEntity<Menu>>,
}

impl Drawn {
    /// Takes in what it is about now. When that is something else, it is as if another button had
    /// come in the place of this one.
    fn is_about(&mut self, about: Option<u64>, cx: &App) {
        if self.about != about {
            let presses = cx.try_global::<QuickPresses>().map_or(0, |it| it.count);
            self.about = about;
            self.first = None;
            self.left = Some((presses, None));
        }
    }

    /// Takes in a press. `is_free` says that it is for this button whatever was pressed before.
    fn press(&mut self, event: &Pressing, is_free: bool, cx: &App) {
        let quick = QuickPresses::of(event, cx);
        self.late = quick.is_some_and(|(number, again)| {
            again && !is_free && self.first != Some(number) && !self.was_beside(event, number, cx)
        });
        if !self.late {
            self.first = quick.map(|(number, _)| number);
        }
    }

    fn is_drawn_at(&mut self, place: Bounds<Pixels>, cx: &mut App) {
        if let Some(menu) = self.menu.as_ref().and_then(WeakEntity::upgrade) {
            menu.update(cx, |menu, cx| menu.stands_beside(place, cx));
        }
        if self.place != Some(place) {
            let presses = cx.try_global::<QuickPresses>().map_or(0, |it| it.count);
            if self.left.is_none_or(|(then, _)| then != presses) {
                self.left = Some((presses, self.place));
            }
            self.place = Some(place);
        }
    }

    /// Whether it was at the place of `event` already when the first of these presses, the one with
    /// this number, was taken by another control, which is there still, and was not at the place of
    /// this one: two that lie side by side were pressed.
    fn was_beside(&self, event: &Pressing, number: u64, cx: &App) -> bool {
        let Pressing::Pointer(at) = event else {
            return false;
        };
        let presses = cx.try_global::<QuickPresses>();
        let Some(first) = presses.and_then(|presses| presses.pointer.as_ref()) else {
            return false;
        };
        let place = match self.left {
            Some((then, before)) if then >= number => before,
            _ => self.place,
        };
        first.by.as_ref().is_some_and(|by| by.upgrade().is_some())
            && place.is_some_and(|place| {
                place.contains(at) && !first.at.is_some_and(|first| place.contains(&first))
            })
    }
}

type Clicked = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
/// Opens a menu beside a button that is at the given place.
type Opens = Rc<dyn Fn(Bounds<Pixels>, &mut Window, &mut App) -> Option<WeakEntity<Menu>>>;

/// A button. Enter, Space and a click press it.
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    name: SharedString,
    label: bool,
    /// What is drawn as the label where the name says more.
    shown: Option<SharedString>,
    icon: Option<Icon>,
    picture: Option<&'static [u8]>,
    trailing: Option<Icon>,
    kind: Kind,
    edge: Option<Rgba>,
    height: Height,
    usable: Use,
    pressed: Option<bool>,
    place: bool,
    expanded: Option<bool>,
    tip: Option<SharedString>,
    shortcut: Option<SharedString>,
    shrinks: bool,
    starts: bool,
    look: Look,
    focus: Option<FocusHandle>,
    clicked: Option<Clicked>,
    opens: Option<Opens>,
    destroys: bool,
    turn: Turn,
    about: Option<u64>,
    repeats: bool,
}

impl Button {
    /// A button with `label`.
    #[must_use]
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            name: label.into(),
            label: true,
            shown: None,
            icon: None,
            picture: None,
            trailing: None,
            kind: Kind::default(),
            edge: None,
            height: Height::default(),
            usable: Use::default(),
            pressed: None,
            place: false,
            expanded: None,
            tip: None,
            shortcut: None,
            shrinks: false,
            starts: false,
            look: Look::default(),
            focus: None,
            clicked: None,
            opens: None,
            destroys: false,
            turn: Turn::default(),
            about: None,
            repeats: false,
        }
    }

    /// A quiet square button with an icon alone. `name` is its name for assistive technology and
    /// its tooltip.
    #[must_use]
    pub fn icon_only(id: impl Into<ElementId>, icon: Icon, name: impl Into<SharedString>) -> Self {
        Self {
            label: false,
            icon: Some(icon),
            kind: Kind::Quiet,
            ..Self::new(id, name)
        }
    }

    /// Shows its icon alone. Its name is said as before, and in its tooltip.
    #[must_use]
    pub fn without_words(self) -> Self {
        Self {
            label: false,
            kind: Kind::Quiet,
            ..self
        }
    }

    /// As [`Self::icon_only`], with an SVG in place of the icon, drawn in the color of the
    /// text.
    #[must_use]
    pub fn picture_only(
        id: impl Into<ElementId>,
        picture: &'static [u8],
        name: impl Into<SharedString>,
    ) -> Self {
        Self {
            label: false,
            picture: Some(picture),
            kind: Kind::Quiet,
            ..Self::new(id, name)
        }
    }

    /// Draws `label`, with which the name must begin: the name says more than there is room for.
    #[must_use]
    pub fn shown(self, label: impl Into<SharedString>) -> Self {
        Self {
            shown: Some(label.into()),
            ..self
        }
    }

    /// It destroys something though it does not look like it. As one of [`Kind::Danger`], it
    /// takes no press in the first moment of the dialog it is in.
    #[must_use]
    pub fn destroys(self, destroys: bool) -> Self {
        Self { destroys, ..self }
    }

    /// It stops what another button began, often in the place of that one. A press in the first
    /// moment after it came was meant for the other: a second Enter, or a double click.
    #[must_use]
    pub fn stops(self) -> Self {
        Self {
            turn: Turn::Stops,
            ..self
        }
    }

    /// What it acts on, where its ID stays while that changes, as that of a button in the row of a
    /// value does when the value before it goes. A second quick press was not meant for the other.
    #[must_use]
    pub fn about(self, about: u64) -> Self {
        Self {
            about: Some(about),
            ..self
        }
    }

    /// Its press changes only what is on the screen, and the next of its kind comes in its place, such
    /// as the one that takes a notice away. Of clicks that follow each other quickly and began on a
    /// button of this kind, that one leaves out the second click of a double click alone.
    #[must_use]
    pub fn repeats(self) -> Self {
        Self {
            repeats: true,
            ..self
        }
    }

    #[must_use]
    pub fn kind(self, kind: Kind) -> Self {
        Self { kind, ..self }
    }

    /// Draws the edge of one of [`Kind::Secondary`] in `edge`, a color of the theme for the ground
    /// that the button is on, where the usual one is too weak.
    #[must_use]
    pub fn edge(self, edge: Rgba) -> Self {
        Self {
            edge: Some(edge),
            ..self
        }
    }

    #[must_use]
    pub fn height(self, height: Height) -> Self {
        Self { height, ..self }
    }

    /// An icon before the label.
    #[must_use]
    pub fn icon(self, icon: Icon) -> Self {
        Self {
            icon: Some(icon),
            ..self
        }
    }

    /// An icon after the label.
    #[must_use]
    pub fn trailing(self, icon: Icon) -> Self {
        Self {
            trailing: Some(icon),
            ..self
        }
    }

    #[must_use]
    pub fn usable(self, usable: Use) -> Self {
        Self { usable, ..self }
    }

    /// Cannot be used; `reason` says why, on hover and on focus.
    #[must_use]
    pub fn disabled(self, reason: impl Into<SharedString>) -> Self {
        self.usable(Use::Disabled(reason.into()))
    }

    /// Makes the button one that stays pressed or not, such as **Bold**.
    #[must_use]
    pub fn pressed(self, pressed: bool) -> Self {
        Self {
            pressed: Some(pressed),
            ..self
        }
    }

    /// Makes the button one that goes to a place, and says whether that place is `here`. It marks
    /// it with a quiet ground alone: a bar beside it, which the caller draws, is what shows it.
    #[must_use]
    pub fn place(self, here: bool) -> Self {
        Self {
            place: true,
            ..self.pressed(here)
        }
    }

    /// Says whether what the button opens is open.
    #[must_use]
    pub fn expanded(self, expanded: bool) -> Self {
        Self {
            expanded: Some(expanded),
            ..self
        }
    }

    #[must_use]
    pub fn tip(self, tip: impl Into<SharedString>) -> Self {
        Self {
            tip: Some(tip.into()),
            ..self
        }
    }

    /// The keys that do the same, as the user reads them.
    #[must_use]
    pub fn shortcut(self, keys: impl Into<SharedString>) -> Self {
        Self {
            shortcut: Some(keys.into()),
            ..self
        }
    }

    /// Gets narrower than its label where there is no room, and cuts the label short.
    #[must_use]
    pub fn fits(self) -> Self {
        Self {
            shrinks: true,
            ..self
        }
    }

    /// Puts the label at the start of the button, for one as wide as the list it is in.
    #[must_use]
    pub fn starts(self) -> Self {
        Self {
            starts: true,
            ..self
        }
    }

    /// Draws a state for the gallery.
    #[must_use]
    pub fn look(self, look: Look) -> Self {
        Self { look, ..self }
    }

    /// Uses `focus` in place of a focus of the button's own, so that a view can move the focus
    /// to the button.
    #[must_use]
    pub fn focus(self, focus: FocusHandle) -> Self {
        Self {
            focus: Some(focus),
            ..self
        }
    }

    #[must_use]
    pub fn on_click(self, clicked: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        Self {
            clicked: Some(Rc::new(clicked)),
            ..self
        }
    }

    /// Has a press open a menu, which `opens` draws beside the place it is given and returns. The
    /// button says that it has a menu and whether that is open. A press of it while the menu is
    /// open is one outside of the menu, and closes it.
    #[must_use]
    pub fn on_menu(
        self,
        opens: impl Fn(Bounds<Pixels>, &mut Window, &mut App) -> Option<WeakEntity<Menu>> + 'static,
    ) -> Self {
        Self {
            opens: Some(Rc::new(opens)),
            ..self
        }
    }
}

/// The colors of a button: its ground at rest, hovered and pressed, its edge and its ink.
struct Paint {
    rest: Hsla,
    hover: Hsla,
    press: Hsla,
    edge: Hsla,
    ink: Hsla,
}

impl Paint {
    fn new(kind: Kind, usable: &Use, on: bool, theme: &Theme) -> Self {
        let c = &theme.colors;
        let clear = c.clear;
        if matches!(usable, Use::Disabled(_)) {
            let ground = if kind == Kind::Quiet {
                clear
            } else {
                c.surface.into()
            };
            return Self {
                rest: ground,
                hover: ground,
                press: ground,
                edge: if kind == Kind::Quiet {
                    clear
                } else {
                    c.border.into()
                },
                ink: c.text_muted.into(),
            };
        }
        match kind {
            Kind::Primary => Self {
                rest: c.accent_fill.into(),
                hover: c.accent_fill_hover.into(),
                press: c.accent_fill_pressed.into(),
                edge: c.accent_fill_edge.into(),
                ink: c.accent_fill_ink.into(),
            },
            Kind::Danger => Self {
                rest: c.danger_fill.into(),
                hover: c.danger_fill_hover.into(),
                press: c.danger_fill_pressed.into(),
                edge: clear,
                ink: c.danger_ink.into(),
            },
            Kind::Secondary | Kind::Quiet => Self {
                rest: if on {
                    c.selected.into()
                } else if kind == Kind::Quiet {
                    clear
                } else {
                    c.raised.into()
                },
                hover: c.hover.into(),
                press: c.pressed.into(),
                edge: if on {
                    c.accent.into()
                } else if kind == Kind::Quiet {
                    clear
                } else {
                    c.border_strong.into()
                },
                ink: c.text.into(),
            },
        }
    }
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = Theme::of(cx);
        // One that a view keeps is a tab stop as well, as every button is.
        let focus = self.focus.map(|focus| focus.tab_stop(true));
        let focus = focus.unwrap_or_else(|| focus_of(&self.id, window, cx));
        let ready = self.usable.is_ready();
        let busy = self.usable == Use::Busy;
        let on = self.pressed == Some(true);
        let mut paint = Paint::new(self.kind, &self.usable, on, &theme);
        if self.place && on {
            paint.rest = theme.colors.hover.into();
            paint.edge = theme.colors.clear;
        }
        if let Some(edge) = self.edge {
            let is_usual = self.kind == Kind::Secondary && !on;
            if is_usual && !matches!(self.usable, Use::Disabled(_)) {
                paint.edge = edge.into();
            }
        }
        let ringed = is_ringed(&focus, self.look, window);
        let tip = self
            .usable
            .reason()
            .or_else(|| self.tip.clone())
            .or_else(|| (!self.label).then(|| self.name.clone()))
            .map(|text| Tip::new(text).shortcut(self.shortcut.clone()));
        let description = tip
            .as_ref()
            .map(|tip| tip.text.clone())
            .filter(|text| *text != self.name);
        let height = match self.height {
            Height::Compact => theme.control_compact,
            Height::Regular => theme.control,
            Height::Large => theme.control_large,
        };
        let icon_size = if self.height == Height::Compact {
            theme.icon_xs
        } else {
            theme.icon_s
        };
        let (step, side) = match self.height {
            Height::Compact => (Type::Caption, theme.space.s),
            Height::Regular => (Type::Button, theme.space.m),
            Height::Large => (Type::Button, theme.space.l),
        };
        let ground = match self.look {
            Look::Hovered => paint.hover,
            Look::Pressed => paint.press,
            Look::Live | Look::Focused => paint.rest,
        };
        let leading = if busy {
            Some(spinner("busy", icon_size, paint.ink, &theme))
        } else {
            self.icon.map(|icon| icon.draw(icon_size, paint.ink))
        };
        let picture = self.picture.map(|picture| {
            svg()
                .data(picture)
                .flex_none()
                .size(px(theme.widths.brand))
                .text_color(paint.ink)
        });
        let label = inert(self.shown.as_ref().unwrap_or(&self.name));
        // When its turn came. One that begins something and was there first takes a press at once;
        // when it comes back, the press was the second of two on what was there before, and would
        // read or write once more. It is forgotten once no button with this ID is drawn, so that one
        // that went while it ran is known as the one that was pressed last.
        let turn = if busy { Turn::Waits } else { self.turn };
        let id = ElementId::from((self.id.clone(), "turn"));
        let place = window.with_global_id(id.clone(), |place, _| place.clone());
        let last = cx.try_global::<LastPressed>();
        let is_last = last.is_some_and(|last| last.is_of(&place, cx));
        let drawn = window.use_keyed_state(id, cx, |_, cx| Drawn {
            turn,
            ready,
            came: (is_last || turn == Turn::Stops).then(|| from_now(cx)),
            began: None,
            first: None,
            late: false,
            place: None,
            left: None,
            about: self.about,
            menu: None,
        });
        let is_open = drawn.read(cx).menu.as_ref().and_then(WeakEntity::upgrade);
        let is_open = is_open.is_some_and(|menu| menu.read(cx).is_open());
        let expanded = self.opens.as_ref().map(|_| is_open).or(self.expanded);
        let states = States {
            popup: self.opens.as_ref().map(|_| HasPopup::Menu),
            ..self.usable.states()
        };
        let menu_of = drawn.clone();
        let opens = self.opens.map(|opens| -> Clicked {
            Rc::new(move |_, window, cx| {
                let place = menu_of.read(cx).place.unwrap_or_default();
                let menu = opens(place, window, cx);
                menu_of.update(cx, |drawn, _| drawn.menu = menu);
            })
        });
        let clicked = opens.or(self.clicked);
        drawn.update(cx, |drawn, cx| {
            drawn.is_about(self.about, cx);
            // One that waited did so for what its press began, when nothing else was pressed since.
            // Otherwise it may be about something else by now, such as another project, and in a form
            // it may be what is typed that makes it ready.
            let comes = if drawn.ready || turn == Turn::Stops {
                drawn.turn != turn
            } else {
                ready && is_last
            };
            if turn == Turn::Waits {
                drawn.came = None;
            } else if comes {
                drawn.came = Some(from_now(cx));
            }
            (drawn.turn, drawn.ready) = (turn, ready);
        });
        let mut control = div()
            .id(self.id)
            .semantics(Role::Button, spoken(&self.name), states)
            .track_focus(&focus)
            .relative()
            .map(|el| {
                if self.shrinks {
                    el.min_w_0().max_w_full()
                } else {
                    el.flex_none().min_w(theme.target)
                }
            })
            .flex()
            .items_center()
            .map(|el| {
                if self.starts {
                    el.justify_start()
                } else {
                    el.justify_center()
                }
            })
            .gap(theme.space.s)
            .h(height)
            .rounded(theme.radius_control)
            .border(theme.hairline)
            .border_color(paint.edge)
            .bg(ground)
            .text_color(paint.ink)
            .typeset(step, &theme)
            .whitespace_nowrap()
            .map(|el| {
                if self.label {
                    el.px(side)
                } else {
                    el.w(height)
                }
            })
            .children(leading)
            .children(picture)
            .when(self.label, |el| {
                if self.shrinks {
                    el.child(div().min_w_0().truncate().child(label))
                } else {
                    el.child(label)
                }
            })
            .children(self.trailing.map(|icon| icon.draw(icon_size, paint.ink)))
            .when_some(description, |el, text| el.described(text))
            .when_some(self.shortcut, |el, keys| el.with_shortcut(keys))
            .when_some(expanded, gpui::StatefulInteractiveElement::aria_expanded)
            .when_some(self.pressed, |el, on| el.aria_toggled(on.into()))
            .when(ringed, |el| el.child(ring(&theme, theme.radius_control)));
        let (by_pointer, by_key) = (drawn.clone(), drawn.clone());
        let repeats = self.repeats;
        let placed = drawn.clone();
        control = control.child(
            canvas(
                move |place, _, cx| placed.update(cx, |drawn, cx| drawn.is_drawn_at(place, cx)),
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        );
        control = control
            .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                let is_free = repeats && event.click_count != 2 && began_on_one_that_repeats(cx);
                let event = Pressing::Pointer(event.position);
                by_pointer.update(cx, |drawn, cx| drawn.press(&event, is_free, cx));
                goes_on(&event, cx);
                taken_by(by_pointer.downgrade().into(), repeats, cx);
            })
            .on_key_down(move |event, _, cx| {
                if is_press(event) {
                    by_key.update(cx, |drawn, cx| drawn.press(&Pressing::Key, false, cx));
                    goes_on(&Pressing::Key, cx);
                }
            });
        if ready {
            let (hover, press) = (paint.hover, paint.press);
            let destroys = self.destroys || self.kind == Kind::Danger;
            control = control
                .when(destroys, |el| {
                    el.capture_any_mouse_down(|_, window, cx| {
                        if dialog::is_new(window, cx) {
                            window.prevent_default();
                            cx.stop_propagation();
                        }
                    })
                })
                .cursor_pointer()
                .when(self.look == Look::Live, |el| {
                    el.hover(move |style| style.bg(hover))
                        .active(move |style| style.bg(press))
                })
                .when_some(clicked, |el, clicked| {
                    // A key that was down before the button had the focus was pressed for
                    // something else: letting it go is no press of the button.
                    el.capture_key_down(|event, window, _| {
                        if event.is_held {
                            window.prevent_default();
                        }
                    })
                    .on_click(move |event, window, cx| {
                        let late = drawn.update(cx, |drawn, _| std::mem::take(&mut drawn.late));
                        let settles = Theme::of(cx).dialog_settles;
                        let recent = |since: &Option<Elapsed>| {
                            since.as_ref().is_some_and(|since| since(cx) < settles)
                        };
                        let last = cx.try_global::<LastPressed>();
                        let is_second = last.is_some_and(|last| {
                            last.before.as_ref() == Some(&place) || last.is_of(&place, cx)
                        });
                        let drawn_last = drawn.read(cx);
                        let is_new = recent(&drawn_last.came);
                        let is_held = late || is_new || (is_second && recent(&drawn_last.began));
                        press_on(&place, cx);
                        if !is_held {
                            let before = begun(cx);
                            let took = Some((place.clone(), from_now(cx)));
                            cx.default_global::<LastPressed>().took = took;
                            clicked(event, window, cx);
                            if begun(cx) != before {
                                let now = from_now(cx);
                                drawn.update(cx, |drawn, _| drawn.began = Some(now));
                            }
                        }
                    })
                });
        } else {
            // A press while it waits is meant for it as well.
            let by_key = place.clone();
            control = control
                .on_mouse_down(MouseButton::Left, move |_, _, cx| press_on(&place, cx))
                .on_key_down(move |event, _, cx| {
                    if is_press(event) {
                        press_on(&by_key, cx);
                    }
                });
        }
        let tipped =
            ringed && self.look == Look::Live && tip.is_some() && tooltip::on_focus(window, cx);
        attach(control, tip, tipped, &theme)
    }
}
