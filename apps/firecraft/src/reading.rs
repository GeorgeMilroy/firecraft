//! `--self-test`: draws frames of the app into the hidden window, reads one back from the
//! graphics adapter where this build can, and decides.
//!
//! The system never asks a hidden window for a frame, so the test draws each one itself. Every
//! frame carries the marker (`view.rs`). The toolkit has a way to draw the last frame into a
//! texture on the adapter and to copy it back, for tests only: in a build with the feature
//! `gpui-readback` the pixels that come back must show the marker and the app's own drawing
//! ([`firecraft_host::frame`]). A pass then proves that the toolkit's renderer drew a whole frame
//! of the app on the adapter it chose; not that a frame reached the screen, since the window is
//! hidden, nor that the adapter is a hardware one.
//!
//! A build without that feature cannot pass, and its verdict (`app_frame_drawn`) has an exit code
//! of its own. It shows only that the window and its renderer were made and that frames with the
//! marker were laid out and painted into the toolkit's list of what to draw. The adapter is not
//! asked to draw that list, and nobody looks whether the app's own drawing is in it.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use firecraft_host::frame::Evidence;
#[cfg(feature = "gpui-readback")]
use firecraft_host::frame::{Shot, judge, rgb};
use firecraft_host::self_test::{Decision, Seen, Verdict};
use firecraft_model::{StaticText, text};
use firecraft_ui_core::app::window::FIRST;
use gpui::{AnyWindowHandle, AsyncApp, Window};

use crate::window::points;

/// How many frames are drawn before one is looked at.
const FRAMES: u32 = 5;

/// The time between them, in which the engine answers what the start asked.
const BETWEEN: Duration = Duration::from_millis(50);

/// The graphics interface the toolkit draws with on this system, for the log.
const BACKEND: StaticText = if cfg!(windows) {
    text!("d3d11")
} else {
    text!("metal")
};

/// Draws, decides, and quits.
pub async fn run(
    window: AnyWindowHandle,
    decision: Decision,
    painted: Rc<Cell<u32>>,
    cx: &mut AsyncApp,
) {
    // On Windows a window gets the size it was opened with only when it is shown, and until then
    // its renderer draws a single pixel.
    let _ = window.update(cx, |_, window, _| window.resize(points(FIRST)));
    for _ in 0..FRAMES {
        cx.background_executor().timer(BETWEEN).await;
        // A window that is gone leaves the test without a verdict, which has a code of its own.
        let _ = window.update(cx, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    let _ = window.update(cx, |_, window, cx| {
        let device = device(window);
        let (verdict, evidence) = if cfg!(windows) && device.is_none() {
            (Verdict::NoRenderer, Evidence::default())
        } else if painted.get() < FRAMES {
            (Verdict::NoAppFrame, Evidence::default())
        } else {
            look(window, cx)
        };
        decision.decide(
            verdict,
            &Seen {
                frames: Some(painted.get()),
                backend: Some(BACKEND),
                device,
                evidence,
            },
        );
    });
    cx.update(|cx| cx.quit());
}

/// The kind of adapter, where the toolkit tells it: on Windows. A runner without a graphics
/// processor has a software one.
fn device(window: &Window) -> Option<StaticText> {
    window.gpu_specs().map(|specs| {
        if specs.is_software_emulated {
            text!("software")
        } else {
            text!("hardware")
        }
    })
}

#[cfg(feature = "gpui-readback")]
fn look(window: &Window, cx: &gpui::App) -> (Verdict, Evidence) {
    use firecraft_gui::theme::{Mode, Theme};
    use firecraft_ui_core::tokens::color::Palette;

    let Ok(image) = window.render_to_image() else {
        return (Verdict::NotReadBack, Evidence::default());
    };
    let shot = Shot {
        width: usize::try_from(image.width()).unwrap_or_default(),
        pixels: image.as_raw().as_chunks::<4>().0,
    };
    let dark = Theme::of(cx).mode == Mode::Dark;
    judge(&shot, window.scale_factor(), rgb(Palette::of(dark).canvas))
}

#[cfg(not(feature = "gpui-readback"))]
fn look(_: &Window, _: &gpui::App) -> (Verdict, Evidence) {
    (Verdict::Drawn, Evidence::default())
}
