//! A picture is the same whenever and wherever it is drawn (QA-065): in every thread, beside any
//! number of others, and in another process.
#![allow(clippy::unwrap_used, reason = "tests")]

use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::process::Command;

use firecraft_gui::components::button::{Button, Kind};
use firecraft_gui::components::tooltip::{Tip, panel};
use firecraft_gui::icons::Icon;
use firecraft_gui::theme::Theme;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Setup;
use gpui::prelude::*;
use gpui::{Context, Window, div};

/// Set for the child process, which prints the picture's fingerprint and does nothing else.
const CHILD: &str = "FIRECRAFT_PICTURE_CHILD";

struct Sample;

impl Render for Sample {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::of(cx);
        // Every kind of thing the components draw: fills, edges, corners, shadows, the four
        // families, icons, and text half covered by its container.
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .p_4()
            .bg(theme.colors.surface)
            .text_color(theme.colors.text)
            .child(
                Button::new("a", "Save changes")
                    .kind(Kind::Primary)
                    .icon(Icon::Check),
            )
            .child(Button::new("b", "Überprüfen — Ελληνικά, Русский"))
            .child(panel(
                &Tip::new("A shadow under it").shortcut(Some("Ctrl+S".into())),
                &theme,
            ))
            // A letter on the shadow has no one ground to be measured on.
            .child(div().h_8())
            .child(
                div()
                    .w_12()
                    .h_3()
                    .overflow_hidden()
                    .child("cut off at the edge"),
            )
    }
}

fn fingerprint(scale: f32) -> u64 {
    let mut stage = Setup::new(320.0, 200.0).scale(scale).mount(|_, _| Sample);
    let picture = stage.picture();
    assert!(
        picture
            .pixels()
            .any(|pixel| pixel != picture.get_pixel(0, 0))
    );
    let mut hasher = DefaultHasher::new();
    (picture.dimensions(), picture.as_raw()).hash(&mut hasher);
    hasher.finish()
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "the test runs itself again, to compare what another process draws"
)]
fn a_picture_is_the_same_in_every_thread_and_every_process() {
    covers!("QA-060", "QA-065");
    let here = [fingerprint(1.0), fingerprint(1.5)];
    if std::env::var_os(CHILD).is_some() {
        println!("{CHILD}={here:?}");
        return;
    }
    assert_eq!([fingerprint(1.0), fingerprint(1.5)], here, "drawn again");
    let threads: Vec<_> = (0..6)
        .map(|_| std::thread::spawn(|| [fingerprint(1.0), fingerprint(1.5)]))
        .collect();
    for thread in threads {
        assert_eq!(thread.join().unwrap(), here, "in another thread");
    }
    for threads in ["1", "7"] {
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--nocapture", "--test-threads", threads])
            .env(CHILD, "1")
            .env("RAYON_NUM_THREADS", threads)
            .output()
            .unwrap();
        let printed = String::from_utf8_lossy(&child.stdout).into_owned();
        assert!(
            printed.contains(&format!("{CHILD}={here:?}")),
            "in another process: {printed}"
        );
    }
}
