use std::cell::Cell;
use std::rc::Rc;

use firecraft_gui::components::button::Button;
use firecraft_gui::components::field::{Breaks, TextField};
use firecraft_gui::components::scroll::{Axis, Extent, ScrollArea, ScrollBar};
use firecraft_gui::keys;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use gpui::prelude::*;
use gpui::{Context, Entity, ScrollHandle, Window, div, point, px};

use crate::scene;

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
