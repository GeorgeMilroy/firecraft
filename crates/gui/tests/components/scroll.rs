use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use firecraft_gui::components::button::Button;
use firecraft_gui::components::field::{Breaks, TextField};
use firecraft_gui::components::scroll::{Axis, Extent, ScrollArea, ScrollBar};
use firecraft_gui::components::spinner::spinner;
use firecraft_gui::keys;
use firecraft_gui::theme::Theme;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use firecraft_ui_core::data_views::json::Hint;
use gpui::prelude::*;
use gpui::{Context, Entity, ScrollHandle, Window, div, point, px};

use crate::{Log, scene};

#[test]
fn a_bar_drags_pages_and_tells_its_place() {
    covers!(UI: "UX-081", "UX-085", "UX-126");
    for axis in [Axis::Down, Axis::Across] {
        let offset = Rc::new(Cell::new(0.0_f64));
        let state = offset.clone();
        let mut stage = scene(Setup::new(232.0, 232.0), move |_, _| {
            let state = state.clone();
            let extent = Extent {
                offset: state.get(),
                view: 200.0,
                content: 2_000.0,
            };
            div()
                .size(px(200.0))
                .child(ScrollBar::new("bar", "Rows", axis, extent).on_scroll(
                    move |to, window, _| {
                        state.set(to);
                        window.refresh();
                    },
                ))
                .into_any_element()
        });
        let node = stage.node("ScrollBar", "Rows");
        assert_eq!((node.number, node.range), (Some(0.0), Some((0.0, 1_800.0))));
        let [left, top, right, bottom] = node.bounds.unwrap();
        let (width, height) = (right - left, bottom - top);
        assert!((width.max(height) - 200.0).abs() < 0.1 && (width.min(height) - 24.0).abs() < 0.1);
        let at = |along: f32| match axis {
            Axis::Down => (left + 6.0, top + along),
            Axis::Across => (left + along, top + 6.0),
        };
        // The thumb is 28 long, so 172 are left to go.
        stage.drag(at(14.0), at(14.0 + 86.0));
        assert!((offset.get() - 900.0).abs() < 1.0, "{}", offset.get());
        stage.click_at(at(190.0));
        assert!((offset.get() - 1_100.0).abs() < 1.0, "{}", offset.get());
        stage.click_at(at(2.0));
        assert!((offset.get() - 900.0).abs() < 1.0, "{}", offset.get());
        stage.drag(at(100.0), at(5_000.0));
        assert!((offset.get() - 1_800.0).abs() < 1e-6);
        assert_eq!(stage.node("ScrollBar", "Rows").number, Some(1_800.0));
        // Moving without the button does nothing.
        stage.point_at(at(20.0));
        assert!((offset.get() - 1_800.0).abs() < 1e-6);
    }
}

#[test]
fn an_area_has_a_bar_only_where_it_overflows() {
    covers!(UI: "UX-085");
    let size = Rc::new(Cell::new((400.0, 100.0)));
    let state = size.clone();
    let mut stage = scene(Setup::new(232.0, 232.0), move |_, _| {
        let (width, height) = state.get();
        div()
            .size(px(200.0))
            .child(ScrollArea::new(
                "area",
                ["Down".into(), "Across".into()],
                div().w(px(width)).h(px(height)),
            ))
            .into_any_element()
    });
    let mut bars = |size_now| {
        size.set(size_now);
        stage.settle();
        stage.settle();
        stage
            .tree()
            .all("ScrollBar")
            .map(|bar| bar.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(bars((400.0, 100.0)), ["Across"]);
    assert_eq!(bars((100.0, 400.0)), ["Down"]);
    assert_eq!(bars((400.0, 400.0)), ["Down", "Across"]);
    assert!(bars((100.0, 100.0)).is_empty());
}

/// A button at the edge of the content is pressed in its middle, with a bar beside it and without.
#[test]
fn a_bar_lies_beside_a_button_and_not_on_it() {
    covers!(UI: "UX-085");
    for (height, bars) in [(100.0, 0), (1_000.0, 1)] {
        let log = Log::default();
        let told = log.clone();
        let mut stage = scene(Setup::new(232.0, 232.0), move |_, _| {
            let told = told.clone();
            let button = Button::new("one", "One").on_click(move |_, _, _| told.add("one"));
            let row = div()
                .w_full()
                .flex()
                .justify_end()
                .pr(px(4.0))
                .child(button);
            let content = div().w_full().h(px(height)).child(row);
            let names = ["Down".into(), "Across".into()];
            let area = ScrollArea::new("area", names, content);
            div()
                .size(px(200.0))
                .flex()
                .flex_col()
                .child(area.beside_bar(px(4.0)).down_only())
                .into_any_element()
        });
        stage.settle();
        let tree = stage.tree();
        assert_eq!(tree.all("ScrollBar").count(), bars);
        let button = tree.get("Button", "One").clone();
        if let Some(bar) = tree.all("ScrollBar").next() {
            assert!(button.bounds.unwrap()[2] <= bar.bounds.unwrap()[0]);
        }
        stage.click(&button);
        assert_eq!(log.take(), ["one"], "{bars}");
    }
}

/// Two buttons, and far below them an area with a text in it, in an area in the middle of the
/// window.
struct Far {
    outer: ScrollHandle,
    inner: ScrollHandle,
    field: Entity<TextField>,
    /// How much is between the buttons and the text.
    between: f32,
}

impl Render for Far {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let names = || ["Down".into(), "Across".into()];
        let text = ScrollArea::new("inner", names(), self.field.clone()).handle(self.inner.clone());
        let content = div()
            .w(px(250.0))
            .child(Button::new("one", "One"))
            .child(Button::new("two", "Two"))
            .child(div().h(px(self.between)))
            .child(div().h(px(300.0)).child(text))
            .child(div().h(px(3_000.0)));
        let area = ScrollArea::new("outer", names(), content).handle(self.outer.clone());
        keys::root(
            div()
                .size_full()
                .flex()
                .justify_center()
                .child(div().w(px(300.0)).h(px(400.0)).child(area)),
        )
    }
}

fn far(scale: f32, between: f32, lines: usize) -> Stage<Far> {
    let text = vec!["  1234,"; lines].join("\n");
    let mut stage = Setup::new(700.0, 400.0)
        .scale(scale)
        .mount(|window, cx| Far {
            outer: ScrollHandle::new(),
            inner: ScrollHandle::new(),
            field: cx.new(|cx| {
                TextField::new("Text", Breaks::Kept, window, cx)
                    .code(None, 100_000_000)
                    .text(text)
            }),
            between,
        });
    stage.settle();
    stage
}

fn at(stage: &mut Stage<Far>, handle: impl Fn(&Far) -> ScrollHandle) -> f32 {
    f32::from(stage.read(|far| handle(far).offset().y))
}

/// Scrolls an area without the pointer, which leaves the ring of the focus where it is.
fn go(stage: &mut Stage<Far>, handle: impl Fn(&Far) -> ScrollHandle, by: f32) {
    stage.change(|far, _, cx| {
        let handle = handle(far);
        let at = handle.offset();
        handle.set_offset(gpui::point(at.x, px(f32::from(at.y) + by)));
        cx.notify();
    });
    stage.settle();
}

/// Says whether an area that is scrolled goes that far and stays there, also when the window is
/// made narrower, which moves the area in it.
fn stays(
    stage: &mut Stage<Far>,
    handle: impl Fn(&Far) -> ScrollHandle + Copy,
    by: f32,
    wheel: bool,
) -> bool {
    let before = at(stage, handle);
    if wheel {
        stage.scroll((350.0, 200.0), (0.0, by));
    } else {
        go(stage, handle, by);
    }
    stage.settle();
    let after = at(stage, handle);
    stage.resize(633.0, 400.0);
    stage.settle();
    stage.settle();
    let narrow = at(stage, handle);
    stage.resize(700.0, 400.0);
    stage.settle();
    stage.settle();
    let is = |place: f32| (place - before - by).abs() < 1.0;
    is(after) && is(narrow) && is(at(stage, handle))
}

const SCALES: [f32; 3] = [1.0, 1.25, 1.5];
const PARTS: [f32; 7] = [10.0, 10.2, 10.4, 10.5, 10.6, 10.75, 10.9];

/// An offset is seldom whole, and the content is drawn at whole pixels of the screen. A text
/// stays where it is scrolled to all the same, however long it is.
#[test]
fn a_text_stays_where_it_is_scrolled_to_at_every_scale() {
    covers!(UI: "UX-085", "UX-216");
    for scale in SCALES {
        for lines in [600, 50_000, 150_000] {
            let mut stage = far(scale, 0.0, lines);
            stage.press("tab tab tab ctrl-end up up up up up up up home");
            stage.settle();
            // The area around the text is as far as it was needed for it.
            for part in PARTS {
                go(&mut stage, |far| far.inner.clone(), part);
                stage.press("right");
                stage.settle();
                for (by, wheel) in [(1_200.1, false), (1_200.6, true)] {
                    let stays = stays(&mut stage, |far| far.inner.clone(), by, wheel);
                    assert!(stays, "{part} {by} of {lines} at {scale}");
                }
                stage.press("left");
                stage.settle();
            }
        }
    }
}

/// So does what a control with the focus is in.
#[test]
fn an_area_stays_where_it_is_scrolled_to_at_every_scale() {
    covers!(UI: "UX-085", "UX-121");
    for scale in SCALES {
        for part in PARTS {
            let mut stage = far(scale, 3_000.0, 1);
            stage.press("tab");
            go(&mut stage, |far| far.outer.clone(), -part);
            stage.press("tab");
            stage.settle();
            for by in [-1_200.1, -1_200.6] {
                let stays = stays(&mut stage, |far| far.outer.clone(), by, false);
                assert!(stays, "{part} {by} at {scale}");
            }
        }
    }
}

/// Another text is shown from its beginning in its own area. The focus is elsewhere, so that the
/// area around that one stays where it is.
#[test]
fn a_text_that_is_put_in_moves_no_area_but_its_own() {
    covers!(UI: "UX-085", "FS-221");
    for down in [0.0, -2_600.0] {
        let mut stage = far(1.0, 2_800.0, 600);
        stage.change(|far, _, _| far.inner.set_offset(gpui::point(px(0.0), px(-900.0))));
        stage.press("tab");
        stage.scroll((350.0, 20.0), (0.0, down));
        stage.settle();
        let outer = |stage: &mut Stage<Far>| at(stage, |far| far.outer.clone());
        let before = outer(&mut stage);
        assert!((before - down).abs() < 1.0, "{before}");
        stage.change(|far, _, cx| {
            let text = vec!["other"; 500].join("\n");
            far.field.update(cx, |field, cx| field.set(text, cx));
        });
        stage.settle();
        stage.settle();
        let after = outer(&mut stage);
        assert!((after - before).abs() < 1.0, "{after} {before}");
        let inner = at(&mut stage, |far| far.inner.clone());
        // The label above the text may stay out of view.
        assert!(inner > -30.0, "{inner}");
    }
}

/// A button in an area in an area, both scrolled by parts of a pixel.
struct Nested {
    outer: ScrollHandle,
    inner: ScrollHandle,
}

impl Render for Nested {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let names = || ["Down".into(), "Across".into()];
        let content = div()
            .child(div().h(px(100.0)))
            .child(Button::new("one", "One"))
            .child(div().h(px(3_000.0)));
        let area = ScrollArea::new("inner", names(), content).handle(self.inner.clone());
        let content = div()
            .child(div().h(px(300.0)).child(area))
            .child(div().h(px(3_000.0)));
        keys::root(
            div()
                .size_full()
                .child(ScrollArea::new("outer", names(), content).handle(self.outer.clone())),
        )
    }
}

/// The place of the area is rounded, and that of what is in it once more, so that a control seems
/// to be up to two pixels from where it was.
#[test]
fn an_area_in_an_area_stays_where_it_is_scrolled_to() {
    covers!(UI: "UX-085", "UX-121");
    let mut stage = Setup::new(400.0, 400.0).mount(|_, _| Nested {
        outer: ScrollHandle::new(),
        inner: ScrollHandle::new(),
    });
    let mut go = |outer: f32, inner: f32, key: &str| {
        stage.change(|nested, _, cx| {
            nested.outer.set_offset(point(px(0.0), px(outer)));
            nested.inner.set_offset(point(px(0.0), px(inner)));
            cx.notify();
        });
        stage.settle();
        if !key.is_empty() {
            stage.press(key);
            stage.settle();
        }
        let found = stage.read(|nested| nested.inner.offset().y);
        assert!((f32::from(found) - inner).abs() < 0.01, "{found} {inner}");
    };
    go(-0.49, -0.02, "tab");
    go(-0.51, -1_200.98, "");
}

/// Two fields that are far from each other in one area.
struct Two {
    area: ScrollHandle,
    fields: [Entity<TextField>; 2],
}

impl Render for Two {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let [one, two] = self.fields.clone();
        let content = div()
            .child(one)
            .child(div().h(px(3_000.0)))
            .child(two)
            .child(div().h(px(3_000.0)));
        let names = ["Down".into(), "Across".into()];
        keys::root(
            div()
                .size_full()
                .child(ScrollArea::new("area", names, content).handle(self.area.clone())),
        )
    }
}

/// The caret of another field is another one, however often each was asked for.
#[test]
fn going_to_another_field_shows_it() {
    covers!(UI: "UX-085", "UX-121");
    let mut stage = Setup::new(400.0, 400.0).mount(|window, cx| Two {
        area: ScrollHandle::new(),
        fields: ["One", "Two"].map(|name| {
            cx.new(|cx| TextField::new(name, Breaks::Kept, window, cx).code(None, 1_000))
        }),
    });
    stage.press("tab");
    stage.settle();
    stage.scroll((200.0, 200.0), (0.0, -1_000.0));
    stage.settle();
    let at = |stage: &mut Stage<Two>| f32::from(stage.read(|two| two.area.offset().y));
    assert!((at(&mut stage) + 1_000.0).abs() < 1.0);
    stage.change(|two, window, cx| two.fields[1].update(cx, |field, cx| field.focus(window, cx)));
    stage.settle();
    let field = stage.node("MultilineTextInput", "Two");
    // The caret is in its first row.
    let [_, top, ..] = field.bounds.expect("it is drawn");
    assert!((0.0..380.0).contains(&top), "{field:?}");
}

/// A text in an area that is as large as what a notice above it leaves of the window.
struct Filling {
    area: ScrollHandle,
    field: Entity<TextField>,
    notice: f32,
}

impl Render for Filling {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let names = ["Down".into(), "Across".into()];
        let area = ScrollArea::new("area", names, self.field.clone())
            .handle(self.area.clone())
            .down_only();
        keys::root(
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(div().flex_none().h(px(self.notice)))
                .child(area)
                .child(div().flex_none().child(Button::new("beside", "Beside"))),
        )
    }
}

const LONG: usize = 400;
const SHORT: usize = 60;

fn filling(zoom: f32) -> Stage<Filling> {
    let mut lines = vec!["word word word word word word word word word word"; LONG];
    lines.extend([" 1,"; SHORT]);
    let text = lines.join("\n");
    let mut stage = Setup::new(700.0, 400.0)
        .zoom(zoom)
        .mount(|window, cx| Filling {
            area: ScrollHandle::new(),
            field: cx.new(|cx| {
                TextField::new("Text", Breaks::Kept, window, cx)
                    .code(None, 100_000)
                    .text(text)
            }),
            notice: 0.0,
        });
    stage.settle();
    stage
}

type Change = fn(&mut Stage<Filling>);

/// What moves the rows of a text or the edges of its area, one after the other.
const CHANGES: [(&str, Change); 8] = [
    ("a lower window", |stage| stage.resize(700.0, 200.0)),
    ("a higher window", |stage| stage.resize(700.0, 400.0)),
    ("a notice", |stage| {
        stage.change(|page, _, cx| {
            page.notice = 150.0;
            cx.notify();
        });
    }),
    ("wrapping", |stage| wrap(stage, true)),
    ("a narrow window", |stage| stage.resize(300.0, 400.0)),
    ("hints", |stage| {
        let hint = |line| Hint {
            line,
            end: 0,
            said: "said of this line, in a row of its own".into(),
        };
        let hints: Vec<Hint> = (0..LONG).map(hint).collect();
        stage.change(|page, _, cx| {
            page.field
                .update(cx, |field, cx| field.set_hints(hints, cx));
        });
    }),
    ("a wide window", |stage| stage.resize(700.0, 400.0)),
    ("no wrapping", |stage| wrap(stage, false)),
];

fn wrap(stage: &mut Stage<Filling>, wrap: bool) {
    stage.change(|page, _, cx| {
        page.field.update(cx, |field, cx| field.set_wrap(wrap, cx));
    });
}

/// A caret that is seen is seen after every change of the layout too, whatever moves its row.
#[test]
fn a_caret_in_view_stays_in_view_when_the_layout_changes() {
    covers!(UI: "UX-085", "UX-216");
    // It does so while another control has the focus, too.
    for beside in [false, true] {
        caret_stays_in_view(beside);
    }
}

fn caret_stays_in_view(beside: bool) {
    let mut stage = filling(1.0);
    let height = stage.node("MultilineTextInput", "Text").height();
    let row = height / (LONG + SHORT) as f32;
    stage.press("tab ctrl-end");
    for _ in 0..SHORT - 10 {
        stage.press("up");
    }
    // It is near the lower edge.
    for _ in 0..25 {
        stage.press("down");
    }
    let below = (SHORT - 10 - 25) as f32;
    // How far the row of the caret is from the upper and the lower edge of the area.
    let room = |stage: &mut Stage<Filling>| {
        let node = stage.node("MultilineTextInput", "Text");
        let [.., bottom] = node.bounds.unwrap_or_default();
        let to = bottom - below * row;
        let area = stage.read(|page| page.area.bounds());
        let (top, bottom) = (f32::from(area.top()), f32::from(area.bottom()));
        (to - row - top, bottom - to)
    };
    let (_, under) = room(&mut stage);
    assert!((0.0..60.0).contains(&under), "{under}");
    // The user scrolls a little, and still sees it.
    stage.scroll((350.0, 100.0), (0.0, -30.0));
    stage.settle();
    if beside {
        stage.press("tab");
        assert!(stage.tree().focused().is_some_and(|it| it.name == "Beside"));
    }
    for (what, change) in CHANGES {
        let was = stage.node("MultilineTextInput", "Text").height();
        change(&mut stage);
        stage.settle();
        stage.settle();
        let (over, under) = room(&mut stage);
        assert!(
            over > -1.0 && under > -1.0,
            "{what} {beside}: {over} {under}"
        );
        let higher = stage.node("MultilineTextInput", "Text").height() - was;
        let rows = ["a narrow window", "hints"].contains(&what);
        assert!(!rows || higher > 1_000.0, "{what}: {higher}");
    }
}

/// A control with the focus is seen after a change of the layout too, and is left alone where the
/// user has scrolled away from it.
#[test]
fn a_control_in_view_stays_in_view_when_the_layout_changes() {
    covers!(UI: "UX-085", "UX-121");
    let (notice, area) = (Rc::new(Cell::new(0.0_f32)), ScrollHandle::new());
    let (state, handle) = (notice.clone(), area.clone());
    let mut stage = scene(Setup::new(232.0, 332.0), move |_, _| {
        let content = div()
            .child(Button::new("one", "One"))
            .child(div().h(px(600.0)))
            .child(Button::new("two", "Two"))
            .child(div().h(px(600.0)));
        let names = ["Down".into(), "Across".into()];
        div()
            .w(px(200.0))
            .h(px(300.0))
            .flex()
            .flex_col()
            .child(div().flex_none().h(px(state.get())))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(ScrollArea::new("area", names, content).handle(handle.clone())),
            )
            .into_any_element()
    });
    let change = |stage: &mut Stage<_>, height: f32| {
        notice.set(height);
        stage.settle();
        stage.settle();
    };
    stage.press("tab tab");
    let is_seen = |stage: &mut Stage<_>| {
        let [_, top, _, bottom] = stage.node("Button", "Two").bounds.expect("it is drawn");
        let view = area.bounds();
        top >= f32::from(view.top()) && bottom <= f32::from(view.bottom())
    };
    assert!(is_seen(&mut stage));
    for height in [120.0, 40.0, 200.0, 0.0] {
        change(&mut stage, height);
        assert!(is_seen(&mut stage), "a notice of {height}");
    }
    stage.wheel((100.0, 150.0), (0.0, 400.0));
    stage.settle();
    assert!(!is_seen(&mut stage));
    let before = f32::from(area.offset().y);
    for height in [120.0, 40.0, 200.0, 0.0] {
        change(&mut stage, height);
        let after = f32::from(area.offset().y);
        assert!(
            (after - before).abs() < 0.1,
            "a notice of {height}: {before} {after}"
        );
    }
}

/// A text that the user has scrolled away from the caret is left there by the same changes.
#[test]
fn a_text_that_is_scrolled_away_stays_away_when_the_layout_changes() {
    covers!(UI: "UX-085", "UX-216");
    let mut stage = filling(1.0);
    stage.press("tab ctrl-end");
    stage.settle();
    stage.scroll((350.0, 100.0), (0.0, 5_000.3));
    stage.settle();
    let at = |stage: &mut Stage<Filling>| f32::from(stage.read(|page| page.area.offset().y));
    let before = at(&mut stage);
    for (what, change) in CHANGES {
        change(&mut stage);
        stage.settle();
        stage.settle();
        let after = at(&mut stage);
        assert!((after - before).abs() < 0.1, "{what}: {before} {after}");
    }
    // What the user does in the same moment counts, and not the layout.
    stage.press("right");
    stage.settle();
    let before = at(&mut stage);
    stage.change(|page, _, cx| {
        let at = page.area.offset();
        page.area
            .set_offset(point(at.x, px(f32::from(at.y) + 2_000.0)));
        page.notice = 0.0;
        cx.notify();
    });
    stage.settle();
    stage.settle();
    let after = at(&mut stage);
    assert!((after - before - 2_000.0).abs() < 0.1, "{before} {after}");
}

/// An area that is too low for the caret and what is left free around it shows the start of the
/// row, and does not look for a better place frame after frame.
#[test]
fn an_area_that_is_too_low_for_the_caret_comes_to_rest() {
    covers!(UI: "UX-085", "UX-216");
    for zoom in [1.0, 1.1, 1.25] {
        let mut stage = filling(zoom);
        stage.press("tab ctrl-end up up up up up up up up up up up up");
        stage.settle();
        // The caret blinks, and nothing else is drawn.
        let second = Duration::from_secs(2);
        stage.wait(second);
        let blinking = stage.wait(second);
        for height in [40.0, 30.0, 24.0] {
            stage.resize(700.0, height);
            stage.settle();
            stage.wait(second);
            let drawn = stage.wait(second);
            assert!(drawn <= blinking, "{drawn} {blinking} at {height}, {zoom}");
        }
    }
}

/// What gives the focus back to a text leaves it where it was scrolled to. The keyboard goes to
/// its caret.
#[test]
fn a_text_is_where_it_was_when_the_focus_comes_back() {
    covers!(UI: "UX-085", "UX-121", "UX-216");
    let mut stage = filling(1.0);
    stage.press("tab ctrl-end");
    stage.settle();
    let at = |stage: &mut Stage<Filling>| f32::from(stage.read(|page| page.area.offset().y));
    let caret = at(&mut stage);
    stage.wheel((350.0, 100.0), (0.0, 5_000.3));
    stage.settle();
    let away = at(&mut stage);
    assert!((away - caret - 5_000.3).abs() < 0.1, "{caret} {away}");
    let text = stage.change(|_, window, cx| window.focused(cx).expect("the text has it"));
    for (what, change) in CHANGES {
        stage.change(|_, window, cx| window.blur(cx));
        stage.settle();
        change(&mut stage);
        stage.settle();
        stage.change(|_, window, cx| window.focus(&text, cx));
        stage.settle();
        stage.settle();
        let now = at(&mut stage);
        assert!((now - away).abs() < 0.1, "{what}: {away} {now}");
    }
    stage.press("tab");
    stage.settle();
    assert!((at(&mut stage) - away).abs() < 0.1);
    stage.press("shift-tab");
    stage.settle();
    stage.settle();
    let now = at(&mut stage);
    assert!(now < caret + 400.0, "the caret is not seen: {caret} {now}");
}

/// An area around the one that a text is in goes to the text when the focus comes back to it.
#[test]
fn a_text_that_gets_the_focus_back_is_found_in_the_area_around_its_own() {
    covers!(UI: "UX-085", "UX-121");
    let mut stage = far(1.0, 2_800.0, 5);
    stage.press("tab tab tab");
    stage.settle();
    let outer = |stage: &mut Stage<Far>| at(stage, |far| far.outer.clone());
    let there = outer(&mut stage);
    assert!(there < -2_000.0, "{there}");
    let text = stage.change(|_, window, cx| window.focused(cx).expect("the text has it"));
    stage.change(|_, window, cx| window.blur(cx));
    stage.settle();
    go(&mut stage, |far| far.outer.clone(), -there);
    assert!(outer(&mut stage).abs() < 1.0);
    stage.change(|_, window, cx| window.focus(&text, cx));
    stage.settle();
    stage.settle();
    let back = outer(&mut stage);
    assert!(back < -2_000.0, "{back}");
}

/// Turning the wheel over an area whose content fits draws no frame. Once there is more in it than
/// fits, the first turn scrolls it.
#[test]
fn the_wheel_draws_nothing_where_nothing_scrolls() {
    covers!(UI: "UX-085");
    for down_only in [false, true] {
        let height = Rc::new(Cell::new(100.0));
        let state = height.clone();
        let mut stage = scene(Setup::new(232.0, 232.0), move |_, _| {
            let content = div().w_full().flex_none().h(px(state.get()));
            let area = ScrollArea::new("area", ["Down".into(), "Across".into()], content);
            let area = if down_only { area.down_only() } else { area };
            div()
                .size(px(200.0))
                .flex()
                .flex_col()
                .child(area)
                .into_any_element()
        });
        stage.point_at((100.0, 100.0));
        stage.settle();
        let before = stage.drawn();
        for _ in 0..10 {
            stage.wheel((100.0, 100.0), (0.0, -30.0));
        }
        assert_eq!(stage.drawn(), before, "down only: {down_only}");
        height.set(400.0);
        stage.change(|_, window, _| window.refresh());
        stage.settle();
        stage.wheel((100.0, 100.0), (0.0, -30.0));
        stage.settle();
        let bar = stage.node("ScrollBar", "Down");
        assert_eq!(bar.number, Some(30.0), "down only: {down_only}");
        // It is at its beginning again when everything fits.
        height.set(100.0);
        stage.change(|_, window, _| window.refresh());
        stage.settle();
        assert!(stage.tree().find("ScrollBar", "Down").is_none());
    }
}

/// What turns is drawn again while it is in view, and not while it is scrolled out of it.
#[test]
fn a_spinner_out_of_view_asks_for_no_frames() {
    covers!("ARC-043");
    for above in [0.0, 1_000.0] {
        let mut stage = scene(Setup::new(232.0, 232.0).moving(), move |_, cx| {
            let theme = Theme::of(cx);
            let turns = spinner("turns", px(16.0), theme.colors.text.into(), &theme);
            let body = div()
                .child(div().h(px(above)))
                .child(turns)
                .child(div().h(px(500.0)));
            div()
                .size(px(200.0))
                .child(ScrollArea::new(
                    "area",
                    ["Rows".into(), "Rows, across".into()],
                    body,
                ))
                .into_any_element()
        });
        // The first frame, and those in which the area learns how large it is.
        stage.wait(Duration::from_secs(1));
        let drawn = stage.wait(Duration::from_secs(1));
        assert_eq!(drawn > 0, above < 1.0, "{above}: {drawn}");
        // It turns again when it is brought into view, and stops when it leaves that.
        for (by, turns) in [(-1_000.0, above > 1.0), (1_000.0, above < 1.0)] {
            stage.wheel((100.0, 100.0), (0.0, by));
            stage.wait(Duration::from_secs(1));
            let drawn = stage.wait(Duration::from_secs(1));
            assert_eq!(drawn > 0, turns, "{above}, scrolled by {by}: {drawn}");
        }
    }
}
