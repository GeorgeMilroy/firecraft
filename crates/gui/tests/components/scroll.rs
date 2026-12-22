use std::cell::Cell;
use std::rc::Rc;

use firecraft_gui::components::scroll::{Axis, Extent, ScrollArea, ScrollBar};
use firecraft_testkit::covers;
use firecraft_testkit::gui::Setup;
use gpui::prelude::*;
use gpui::{div, px};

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
