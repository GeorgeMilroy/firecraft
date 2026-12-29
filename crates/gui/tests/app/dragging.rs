//! Files dragged over the page of a browser, as its host passes the page's events on.

use std::path::PathBuf;
use std::slice;

use firecraft_gui::app::AppView;
use firecraft_gui::dragging::{Dragged, Dragging};
use firecraft_ports::fakes::FakeFileSource;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use gpui::{PlatformInput, point, px};

use crate::pictures::first;
use crate::rig::key::key_file;
use crate::rig::{ACCOUNT, Rig};
use crate::say::assert_says;

/// Dispatches the toolkit's events for `dragged` as the host does.
fn drags(rig: &Rig, stage: &mut Stage<AppView>, dragging: &mut Dragging, dragged: Dragged) {
    for event in dragging.events(dragged) {
        // After the view is let go of: the host's events come from outside it.
        stage.change(|_, window, cx| {
            window.defer(cx, move |window, cx| {
                window.dispatch_event(PlatformInput::FileDrop(event), cx);
            });
        });
        rig.settle(stage);
    }
}

#[test]
fn a_file_whose_name_is_known_only_when_it_is_dropped_is_opened_once() {
    covers!(UI: "CON-010", "UX-362");
    let rig = Rig::open();
    let mut stage = rig.mount(first());
    let mut dragging = Dragging::default();
    let at = |x: f32| point(px(x), px(400.0));
    let path = PathBuf::from("dropped/1/0/key.json");
    let place = || {
        let text = key_file(ACCOUNT, 1).into_bytes();
        rig.picker.place_dropped(
            "dropped/1/0/key.json",
            FakeFileSource::new("key.json", text),
        );
    };
    place();
    let dropped = |paths: Vec<PathBuf>| Dragged::Dropped {
        at: at(620.0),
        paths,
    };

    // Over the page and away again, then over it once more: nothing is opened.
    for dragged in [
        Dragged::Over(at(600.0)),
        Dragged::Over(at(610.0)),
        Dragged::Left,
        Dragged::Left,
        Dragged::Over(at(600.0)),
    ] {
        drags(&rig, &mut stage, &mut dragging, dragged);
    }
    assert!(rig.picker.dropped_requests().is_empty());

    drags(&rig, &mut stage, &mut dragging, dropped(vec![path.clone()]));
    assert_eq!(rig.picker.dropped_requests(), slice::from_ref(&path));
    assert_says(&mut stage, "The key was accepted.");

    // A drop that was never said to be over the page is one all the same, and the next one has
    // its own files.
    let other = PathBuf::from("dropped/2/0/notes.json");
    drags(
        &rig,
        &mut stage,
        &mut dragging,
        dropped(vec![other.clone()]),
    );
    assert_eq!(rig.picker.dropped_requests(), [path, other]);
}
