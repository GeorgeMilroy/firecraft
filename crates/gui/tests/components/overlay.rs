//! Dialogs and toasts.

use std::time::Duration;

use firecraft_engine::settings::ToastPosition;
use firecraft_gui::components::button::Button;
use firecraft_gui::components::dialog::{self, Dialog, Dismissed};
use firecraft_gui::components::field::{self, Breaks, TextField};
use firecraft_gui::components::select::{Choice, Select};
use firecraft_gui::components::tag::Tone;
use firecraft_gui::components::toast::{Acted, Manner, Toast, Toasts};
use firecraft_gui::keys;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Node, Setup, Stage};
use gpui::prelude::*;
use gpui::{
    Context, Entity, EntityInputHandler as _, FocusHandle, Focusable, Modifiers, MouseButton,
    Subscription, Window, div,
};

pub struct Page {
    dialog: Option<(Entity<Dialog>, Subscription)>,
    field: Entity<TextField>,
    select: Entity<Select>,
    toasts: Entity<Toasts>,
    behind: usize,
    acted: usize,
    /// The focus of something behind the dialog.
    elsewhere: FocusHandle,
    /// Whether the dialog has a button that goes away when it is used.
    extra: bool,
    /// What has the focus when the dialog opens, in place of the dialog itself.
    first: Option<FocusHandle>,
    /// How often it was answered, by a button or by Enter in its field.
    answered: usize,
    answer: FocusHandle,
    _acted: Subscription,
    _submitted: Subscription,
}

impl Page {
    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dialog =
            cx.new(|cx| Dialog::open("Rename the view", "The name is kept here only.", window, cx));
        let events = cx.subscribe_in(&dialog, window, |page, _, _: &Dismissed, window, cx| {
            page.close(window, cx);
        });
        self.dialog = Some((dialog, events));
        if let Some(first) = &self.first {
            window.focus(first, cx);
        }
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((dialog, _)) = self.dialog.take() {
            dialog.update(cx, |dialog, cx| dialog.close(window, cx));
            cx.notify();
        }
    }
}

impl Page {
    fn answer(&mut self) {
        self.answered = self.answered.saturating_add(1);
    }
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let layer = self.dialog.as_ref().map(|(dialog, _)| {
            let extra = self.extra.then(|| {
                Button::new("extra", "Extra")
                    .on_click(cx.listener(|page, _, _, cx| {
                        page.extra = false;
                        cx.notify();
                    }))
                    .into_any_element()
            });
            let close = Button::new("cancel", "Cancel")
                .on_click(cx.listener(|page, _, window, cx| page.close(window, cx)));
            let mut actions = vec![close.into_any_element()];
            let answer = self.first.is_some().then(|| {
                Button::new("answer", "Answer")
                    .focus(self.answer.clone())
                    .on_click(cx.listener(|page, _, _, _| page.answer()))
                    .into_any_element()
            });
            actions.extend(extra);
            actions.extend(answer);
            let select = self.first.is_some().then(|| self.select.clone());
            let content = div().child(self.field.clone()).children(select);
            dialog::layer(dialog, Some(content.into_any_element()), actions)
        });
        keys::root(
            div()
                .p_4()
                .flex()
                .gap_2()
                .child(
                    Button::new("rename", "Rename")
                        .on_click(cx.listener(|page, _, window, cx| page.open(window, cx))),
                )
                .child(
                    Button::new("behind", "Behind").on_click(cx.listener(|page, _, _, _| {
                        page.behind = page.behind.saturating_add(1);
                    })),
                )
                .child(div().track_focus(&self.elsewhere))
                .children(layer)
                .child(self.toasts.clone()),
        )
    }
}

fn stage(setup: Setup) -> Stage<Page> {
    setup.mount(|window, cx| {
        let toasts = cx.new(|cx| Toasts::new("Dismiss", cx));
        let acted = cx.subscribe(&toasts, |page: &mut Page, _, _: &Acted, _| {
            page.acted = page.acted.saturating_add(1);
        });
        let field = cx.new(|cx| TextField::new("Name", Breaks::of_name(), window, cx));
        let submitted = cx.subscribe(&field, |page: &mut Page, _, event: &field::Event, _| {
            if *event == field::Event::Submitted {
                page.answer();
            }
        });
        let choices = ["Iowa", "Belgium", "Finland"].map(Choice::new).into();
        Page {
            dialog: None,
            field,
            select: cx.new(|cx| Select::new("Location", choices, Some(0), cx)),
            toasts,
            behind: 0,
            acted: 0,
            elsewhere: cx.focus_handle(),
            extra: true,
            first: None,
            answered: 0,
            answer: cx.focus_handle().tab_stop(true),
            _acted: acted,
            _submitted: submitted,
        }
    })
}

fn now(stage: &mut Stage<Page>) -> String {
    stage
        .tree()
        .focused()
        .map(|node| node.name.clone())
        .unwrap_or_default()
}

#[test]
fn a_dialog_keeps_the_focus_and_gives_it_back() {
    covers!(UI: "UX-121");
    let mut stage = stage(Setup::new(640.0, 480.0));
    stage.press("tab enter");
    let dialog = stage.node("Dialog", "Rename the view");
    assert!(dialog.modal);
    assert_eq!(dialog.description, "The name is kept here only.");
    assert_eq!(now(&mut stage), "Rename the view");
    assert_eq!(stage.tree().problems(), Vec::<String>::new());
    let names: Vec<String> = stage.walk(true).into_iter().map(|node| node.name).collect();
    assert_eq!(names, ["Name", "Cancel", "Extra"]);
    let back: Vec<String> = stage
        .walk(false)
        .into_iter()
        .map(|node| node.name)
        .collect();
    assert_eq!(back, ["Extra", "Cancel", "Name"]);

    // A control that goes away leaves the focus in the dialog.
    assert_eq!(now(&mut stage), "Extra");
    stage.press("enter");
    assert!(stage.tree().find("Button", "Extra").is_none());
    assert_eq!(now(&mut stage), "Rename the view");
    stage.press("tab");
    assert_eq!(now(&mut stage), "Name");

    // Nothing behind it takes a press, and a press beside it does not close it.
    let behind = stage.node("Button", "Behind");
    stage.click(&behind);
    assert_eq!(stage.read(|page| page.behind), 0);
    assert!(stage.tree().find("Dialog", "Rename the view").is_some());
    stage.press("tab");
    assert!(["Name", "Cancel"].contains(&now(&mut stage).as_str()));

    stage.press("escape");
    assert!(stage.tree().find("Dialog", "Rename the view").is_none());
    assert_eq!(now(&mut stage), "Rename");
}

/// The second of two quick presses is not meant for the dialog that the first one opened, whether
/// its field or a button has the focus. What was typed or pressed in it shows that it is.
#[test]
fn a_dialog_takes_enter_after_a_moment_or_once_it_was_used() {
    covers!(UI: "UX-373");
    let mut stage = stage(Setup::new(640.0, 480.0));
    for on_field in [true, false] {
        stage.change(|page, _, cx| {
            page.first = Some(if on_field {
                page.field.focus_handle(cx)
            } else {
                page.answer.clone()
            });
        });
        let answered =
            |stage: &mut Stage<Page>| stage.change(|page, _, _| std::mem::take(&mut page.answered));
        let open = |stage: &mut Stage<Page>| {
            stage.press("escape");
            stage.change(|page, window, cx| page.open(window, cx));
            assert_eq!(now(stage), if on_field { "Name" } else { "Answer" });
        };
        open(&mut stage);
        // Each press that is held back lets the wait begin again.
        for wait in [0, 150, 300, 300, 599] {
            stage.advance(Duration::from_millis(wait));
            stage.press("enter shift-enter");
            if !on_field {
                stage.press("space");
            }
            assert_eq!(answered(&mut stage), 0, "{on_field}, {wait}");
        }
        stage.advance(Duration::from_millis(600));
        stage.press("enter");
        assert_eq!(answered(&mut stage), 1, "{on_field}, after a moment");
        for used in ["a", "tab shift-tab"] {
            open(&mut stage);
            stage.press(used);
            stage.press("enter");
            assert_eq!(answered(&mut stage), 1, "{on_field}, {used}");
        }
        // A key that repeats was pressed for something else: it neither ends the wait nor lets it
        // begin again.
        open(&mut stage);
        stage.repeat("down");
        stage.press("enter");
        assert_eq!(answered(&mut stage), 0, "{on_field}, a held key");
        open(&mut stage);
        stage.advance(Duration::from_millis(400));
        stage.repeat("enter");
        assert_eq!(answered(&mut stage), 0, "{on_field}, Enter is held");
        stage.advance(Duration::from_millis(200));
        stage.press("enter");
        assert_eq!(answered(&mut stage), 1, "{on_field}, Enter was held");
        // The time of the next step runs anew.
        open(&mut stage);
        stage.advance(Duration::from_millis(600));
        stage.change(|page, _, cx| {
            if let Some((dialog, _)) = &page.dialog {
                dialog.update(cx, |dialog, cx| dialog.next_step(cx));
            }
        });
        stage.press("enter");
        assert_eq!(answered(&mut stage), 0, "{on_field}, the next step");
        stage.advance(Duration::from_millis(600));
        stage.press("enter");
        assert_eq!(answered(&mut stage), 1, "{on_field}, the next step");
        // So does that of one that was hidden, whatever was typed in it before.
        open(&mut stage);
        stage.press("a");
        stage.change(|page, window, cx| {
            if let Some((dialog, _)) = &page.dialog {
                dialog.update(cx, |dialog, cx| {
                    dialog.hide(window, cx);
                    dialog.show(window, cx);
                });
            }
        });
        stage.press("enter");
        assert_eq!(answered(&mut stage), 0, "{on_field}, shown again");
        stage.advance(Duration::from_millis(600));
        stage.press("enter");
        assert_eq!(answered(&mut stage), 1, "{on_field}, shown again");
    }
}

/// A key that a field takes as a command shows that the dialog is used, as a letter does, also
/// where it changes nothing; and so does what an input method or assistive technology does.
#[test]
fn a_dialog_takes_enter_at_once_after_a_command_in_its_field() {
    covers!(UI: "UX-373");
    let mut stage = stage(Setup::new(640.0, 480.0));
    stage.change(|page, window, cx| {
        page.first = Some(page.field.focus_handle(cx));
        page.open(window, cx);
    });
    assert_eq!(stage.clipboard(), None);
    stage.press("ctrl-v enter");
    assert_eq!(stage.read(|page| page.answered), 1, "nothing to paste");
    stage.set_clipboard("Pasted");
    let mut ignored = Vec::new();
    for text in ["", "Views"] {
        for used in [
            "ctrl-v",
            "backspace",
            "delete",
            "left",
            "home",
            "end",
            "shift-left",
            "ctrl-a",
            "ctrl-c",
            "ctrl-x",
            "ctrl-z",
            "ctrl-shift-z",
            "composed",
            "selected",
        ] {
            stage.press("escape");
            stage.change(|page, window, cx| {
                page.field.update(cx, |field, cx| field.set(text, cx));
                page.answered = 0;
                page.open(window, cx);
            });
            match used {
                "composed" | "selected" => stage.change(|page, window, cx| {
                    page.field.update(cx, |field, cx| {
                        if used == "composed" {
                            field.replace_and_mark_text_in_range(None, "e", None, window, cx);
                            field.replace_text_in_range(None, "\u{e9}", window, cx);
                        } else {
                            field.set_selected_text_range(0..0, window, cx);
                        }
                    });
                }),
                keys => stage.press(keys),
            }
            stage.press("enter");
            if stage.read(|page| page.answered) != 1 {
                ignored.push(format!("{used} in {text:?}"));
            }
        }
    }
    assert_eq!(ignored, Vec::<String>::new());
}

#[test]
fn a_list_in_a_dialog_is_chosen_from_at_once() {
    covers!(UI: "UX-373");
    let mut stage = stage(Setup::new(640.0, 480.0));
    stage.change(|page, window, cx| {
        page.first = Some(page.select.focus_handle(cx));
        page.open(window, cx);
    });
    assert_eq!(now(&mut stage), "Location");
    stage.press("enter");
    assert_eq!(now(&mut stage), "Location", "the list opens too soon");
    stage.press("down down enter");
    assert_eq!(stage.node("ComboBox", "Location").value, "Belgium");
    // Tab closes the list, and is a press in the dialog as well: Enter opens the list again.
    stage.press("escape");
    stage.change(|page, window, cx| {
        page.open(window, cx);
        page.select.update(cx, |select, cx| select.open(window, cx));
    });
    stage.press("tab");
    assert_eq!(now(&mut stage), "Location");
    stage.press("enter");
    assert_eq!(now(&mut stage), "Belgium");
}

#[test]
fn a_dialog_fits_a_narrow_and_low_window() {
    covers!(UI: "UX-045");
    let mut stage = stage(Setup::new(320.0, 240.0));
    stage.click_on("Button", "Rename");
    let [left, top, right, bottom] = stage.node("Dialog", "Rename the view").bounds.unwrap();
    assert!(left >= 0.0 && top >= 0.0 && right <= 320.0 && bottom <= 240.0);
    let cancel = stage.node("Button", "Cancel").bounds.unwrap();
    assert!(cancel[3] <= bottom);
}

#[test]
fn a_toast_is_announced_and_goes_unless_it_has_an_action() {
    let mut stage = stage(Setup::new(640.0, 480.0));
    let show = |stage: &mut Stage<Page>, toast: Toast| {
        stage.change(|page, window, cx| {
            page.toasts
                .update(cx, |toasts, cx| toasts.show(toast, window, cx));
        });
    };
    show(&mut stage, Toast::new(Tone::Success, "Saved."));
    show(
        &mut stage,
        Toast::new(Tone::Info, "Deleted.").action("Undo"),
    );
    show(
        &mut stage,
        Toast::new(Tone::Danger, "It could not be saved."),
    );
    let tree = stage.tree();
    assert_eq!(tree.problems(), Vec::<String>::new());
    assert_eq!(tree.get("Status", "Saved.").live.as_deref(), Some("Polite"));
    assert_eq!(
        tree.get("Alert", "It could not be saved.").live.as_deref(),
        Some("Assertive")
    );
    // The pointer over them holds them.
    let saved = tree.get("Status", "Saved.").clone();
    stage.hover(&saved);
    stage.advance(Duration::from_secs(20));
    assert!(stage.tree().find("Status", "Saved.").is_some());
    stage.point_at((10.0, 200.0));
    stage.advance(Duration::from_secs(20));
    assert!(stage.tree().find("Status", "Saved.").is_none());
    assert!(stage.tree().find("Status", "Deleted.").is_some());
    stage.click_on("Button", "Undo");
    assert_eq!(stage.read(|page| page.acted), 1);
    stage.click_on("Button", "Dismiss");
    assert_eq!(
        stage.tree().all("Alert").count() + stage.tree().all("Status").count(),
        0
    );
    // Last: Clippy reports the sums above when a constant stands before them.
    covers!(UI: "UX-127", "UX-130");
}

#[test]
fn a_dialog_and_a_toast_fade_in_unless_motion_is_reduced() {
    covers!(UI: "UX-125");
    let first_frame = |setup: Setup| {
        let mut stage = stage(setup);
        stage.change(|page, window, cx| page.open(window, cx));
        let first = stage.picture();
        stage.advance(Duration::from_secs(1));
        (first, stage.picture())
    };
    let (first, last) = first_frame(Setup::new(400.0, 300.0));
    assert_eq!(first, last);
    let (first, last) = first_frame(Setup::new(400.0, 300.0).moving());
    assert_ne!(first, last);
}

fn show(stage: &mut Stage<Page>, toast: Toast) {
    stage.change(|page, window, cx| {
        page.toasts
            .update(cx, |toasts, cx| toasts.show(toast, window, cx));
    });
}

/// Notices are taken away one after the other by steady clicks on one place, and one of them by a
/// double click.
#[test]
fn steady_clicks_dismiss_one_notice_after_the_other() {
    covers!(UI: "UX-369");
    for (counts, left) in [(vec![1, 1, 1], 1), (vec![1, 2, 3], 2), (vec![1, 2], 3)] {
        let mut stage = stage(Setup::new(640.0, 480.0));
        for text in ["One.", "Two.", "Three.", "Four."] {
            show(&mut stage, Toast::new(Tone::Danger, text));
        }
        stage.advance(Duration::from_millis(600));
        // The first one is taken away, and those above it come down.
        let tree = stage.tree();
        let lowest = tree.all("Button").filter(|node| node.name == "Dismiss");
        let at = lowest.last().unwrap().middle();
        for count in &counts {
            stage.push(at, MouseButton::Left, Modifiers::default(), *count);
            stage.release(at, MouseButton::Left, Modifiers::default());
            stage.advance(Duration::from_millis(300));
        }
        assert_eq!(stage.tree().all("Alert").count(), left, "{counts:?}");
    }
}

/// While a dialog is open the focus is never outside it: not after a press on a toast above it,
/// finished or not, with any button, and not when something else moves it.
#[test]
fn the_focus_never_leaves_an_open_dialog() {
    covers!(UI: "UX-373");
    let none = Modifiers::default();
    for way in ["press", "right press", "dismiss", "card", "moved"] {
        let mut stage = stage(Setup::new(640.0, 480.0));
        stage.press("tab enter tab");
        assert_eq!(now(&mut stage), "Name");
        for text in ["Deleted.", "Moved."] {
            show(
                &mut stage,
                Toast::new(Tone::Danger, text).action("Try again"),
            );
        }
        let tree = stage.tree();
        // What would lead away from the question is not offered over it.
        assert!(tree.find("Button", "Try again").is_none());
        let last = |name: &str| {
            let named = tree.all("Button").filter(|node| node.name == name);
            named.last().unwrap().middle()
        };
        match way {
            "press" => {
                stage.push(last("Dismiss"), MouseButton::Left, none, 1);
                assert_eq!(now(&mut stage), "Name");
                stage.release((5.0, 200.0), MouseButton::Left, none);
            }
            "right press" => stage.click_with(last("Dismiss"), MouseButton::Right, none),
            "dismiss" => stage.click_at(last("Dismiss")),
            "card" => {
                let [left, top, ..] = tree.get("Alert", "Moved.").bounds.unwrap();
                stage.click_at((left + 3.0, top + 3.0));
            }
            _ => stage.change(|page, window, cx| window.focus(&page.elsewhere, cx)),
        }
        let expected = if way == "moved" {
            "Rename the view"
        } else {
            "Name"
        };
        assert_eq!(now(&mut stage), expected, "{way}");
        for _ in 0..6 {
            stage.press("tab");
            let now = now(&mut stage);
            assert!(["Name", "Cancel", "Extra"].contains(&&*now), "{way}: {now}");
        }
        stage.press("escape");
        assert!(stage.tree().find("Dialog", "Rename the view").is_none());
        assert_eq!(now(&mut stage), "Rename", "{way}");
        assert_eq!(stage.read(|page| page.behind), 0);
    }
}

/// No toast covers the answers of a dialog, in a wide window or a narrow one: what went wrong is
/// said clear of them, and what went well is said when the dialog closed, for its whole time.
#[test]
fn no_toast_covers_the_answers_of_a_dialog() {
    covers!(UI: "UX-353", "UX-127");
    let corners = [
        ToastPosition::TopLeft,
        ToastPosition::TopRight,
        ToastPosition::BottomLeft,
        ToastPosition::BottomRight,
    ];
    let sizes = [(320.0, 300.0), (360.0, 640.0), (900.0, 500.0)];
    for ((width, height), corner) in sizes
        .into_iter()
        .flat_map(|size| corners.map(|corner| (size, corner)))
    {
        let mut stage = stage(Setup::new(width, height));
        stage.change(|page, window, cx| {
            let manner = Manner {
                corner,
                narrow: width < 600.0,
                stays: Duration::from_secs(4),
                successes: true,
            };
            page.toasts
                .update(cx, |toasts, cx| toasts.set_manner(manner, cx));
            page.open(window, cx);
        });
        show(&mut stage, Toast::new(Tone::Success, "Saved."));
        show(&mut stage, Toast::new(Tone::Info, "Moved.").action("Undo"));
        for text in ["It broke.", "It broke again.", "And again."] {
            show(&mut stage, Toast::new(Tone::Danger, text));
        }
        stage.advance(Duration::from_secs(9));
        let tree = stage.tree();
        assert_eq!(tree.all("Status").count(), 0);
        let [_, answers, ..] = tree.get("Button", "Cancel").bounds.unwrap();
        let [_, top, _, bottom] = tree.get("Alert", "It broke.").bounds.unwrap();
        assert!(
            top >= 0.0 && bottom <= answers,
            "{width}: {bottom}, {answers}"
        );
        for alert in tree.all("Alert") {
            if let Some([_, _, _, bottom]) = alert.bounds {
                assert!(bottom <= answers, "{width}: {bottom}, {answers}");
            }
        }
        // More than there is room for: the wheel brings the last into view.
        for at in 0..10 {
            show(&mut stage, Toast::new(Tone::Danger, format!("Broken {at}")));
        }
        let is_clear = |node: &Node| {
            let [_, top, _, bottom] = node.bounds.unwrap();
            top >= 0.0 && bottom <= answers
        };
        let tree = stage.tree();
        assert!(!is_clear(tree.get("Alert", "Broken 9")), "{width}");
        let first = tree.get("Alert", "It broke.").middle();
        stage.scroll(first, (0.0, -9_000.0));
        assert!(is_clear(stage.tree().get("Alert", "Broken 9")), "{width}");
        // The answer takes the press.
        stage.click_on("Button", "Cancel");
        stage.point_at((1.0, 1.0));
        assert!(stage.tree().find("Dialog", "Rename the view").is_none());
        assert!(stage.tree().find("Status", "Saved.").is_some());
        assert!(stage.tree().find("Button", "Undo").is_some());
        stage.advance(Duration::from_millis(3_900));
        assert!(stage.tree().find("Status", "Saved.").is_some());
        stage.advance(Duration::from_secs(4));
        assert!(stage.tree().find("Status", "Saved.").is_none());
        assert!(stage.tree().find("Status", "Moved.").is_some());
    }
}

/// A toast is in the corner that was chosen, and at the bottom over the whole width in a narrow
/// window; it stays as long as was chosen; and a success alone can be left out.
#[test]
fn toasts_are_shown_where_and_as_long_as_the_user_chose() {
    covers!(UI: "UX-353");
    let (width, height) = (900.0, 700.0);
    let mut stage = stage(Setup::new(width, height));
    let manner = |corner, narrow, seconds, successes| Manner {
        corner,
        narrow,
        stays: Duration::from_secs(seconds),
        successes,
    };
    let set = |stage: &mut Stage<Page>, manner| {
        stage.change(|page, _, cx| {
            page.toasts
                .update(cx, |toasts, cx| toasts.set_manner(manner, cx));
        });
    };
    for (corner, left, top) in [
        (ToastPosition::TopLeft, true, true),
        (ToastPosition::TopRight, false, true),
        (ToastPosition::BottomLeft, true, false),
        (ToastPosition::BottomRight, false, false),
    ] {
        set(&mut stage, manner(corner, false, 4, true));
        show(&mut stage, Toast::new(Tone::Success, "Saved."));
        let [x0, y0, x1, y1] = stage.node("Status", "Saved.").bounds.unwrap();
        assert_eq!(x0 < width - x1, left, "{corner:?}");
        assert_eq!(y0 < height - y1, top, "{corner:?}");

        set(&mut stage, manner(corner, true, 4, true));
        let [x0, y0, x1, y1] = stage.node("Status", "Saved.").bounds.unwrap();
        assert!(x1 - x0 > width - 40.0, "{corner:?}: {x0} to {x1}");
        assert!(y0 > height - y1, "{corner:?}");
        stage.advance(Duration::from_secs(5));
        assert!(stage.tree().find("Status", "Saved.").is_none());
    }
    set(&mut stage, manner(ToastPosition::TopLeft, false, 30, true));
    show(&mut stage, Toast::new(Tone::Success, "Saved."));
    stage.advance(Duration::from_secs(29));
    assert!(stage.tree().find("Status", "Saved.").is_some());
    stage.advance(Duration::from_secs(2));
    assert!(stage.tree().find("Status", "Saved.").is_none());

    set(&mut stage, manner(ToastPosition::TopLeft, false, 4, false));
    show(&mut stage, Toast::new(Tone::Success, "Saved."));
    assert!(stage.tree().find("Status", "Saved.").is_none());
    for (tone, text) in [(Tone::Warning, "Slow."), (Tone::Info, "Noted.")] {
        show(&mut stage, Toast::new(tone, text));
        assert!(stage.tree().find("Status", text).is_some());
    }
    show(&mut stage, Toast::new(Tone::Danger, "Failed."));
    show(
        &mut stage,
        Toast::new(Tone::Success, "Deleted.").action("Undo"),
    );
    // One that offers Undo stays however short the time that was chosen.
    stage.advance(Duration::from_secs(60));
    assert!(stage.tree().find("Alert", "Failed.").is_some());
    assert!(stage.tree().find("Status", "Deleted.").is_some());
    assert!(stage.tree().find("Status", "Slow.").is_none());
}

/// The time of a toast runs only while it is shown: a dialog that hides one takes none of it, and
/// one that came meanwhile has all of it afterwards.
#[test]
fn the_time_of_a_toast_runs_only_while_it_is_shown() {
    covers!(UI: "UX-353");
    let mut stage = stage(Setup::new(900.0, 700.0));
    let manner = Manner {
        corner: ToastPosition::BottomRight,
        narrow: false,
        stays: Duration::from_secs(4),
        successes: true,
    };
    stage.change(|page, _, cx| {
        page.toasts
            .update(cx, |toasts, cx| toasts.set_manner(manner, cx));
    });
    let shown = |stage: &mut Stage<Page>, text: &str| {
        let tree = stage.tree();
        tree.find("Status", text).is_some()
    };
    show(&mut stage, Toast::new(Tone::Warning, "Slow."));
    stage.advance(Duration::from_secs(2));
    // Hidden twice, each time for longer than it stays.
    for _ in 0..2 {
        stage.change(|page, window, cx| page.open(window, cx));
        assert!(!shown(&mut stage, "Slow."));
        stage.advance(Duration::from_secs(10));
        stage.change(|page, window, cx| page.close(window, cx));
        assert!(shown(&mut stage, "Slow."), "it ended unseen");
    }
    stage.change(|page, window, cx| page.open(window, cx));
    show(&mut stage, Toast::new(Tone::Success, "Saved."));
    stage.advance(Duration::from_secs(10));
    stage.change(|page, window, cx| page.close(window, cx));
    stage.advance(Duration::from_secs(1));
    assert!(shown(&mut stage, "Slow."), "it had two seconds left");
    stage.advance(Duration::from_secs(2));
    assert!(!shown(&mut stage, "Slow."), "its time is over");
    assert!(shown(&mut stage, "Saved."), "it has all of its time");
    stage.advance(Duration::from_secs(2));
    assert!(!shown(&mut stage, "Saved."));
}

/// Without a dialog Tab reaches a toast's buttons, and a press on one leaves the focus where the
/// user works.
#[test]
fn a_toast_is_reached_by_tab_and_takes_no_focus_from_the_pointer() {
    covers!(UI: "UX-121", "UX-373");
    let mut stage = stage(Setup::new(640.0, 480.0));
    show(
        &mut stage,
        Toast::new(Tone::Info, "Deleted.").action("Undo"),
    );
    let names: Vec<String> = stage.walk(true).into_iter().map(|node| node.name).collect();
    assert_eq!(names, ["Rename", "Behind", "Undo", "Dismiss"]);
    stage.press("tab");
    assert_eq!(now(&mut stage), "Behind");
    stage.click_on("Button", "Undo");
    assert_eq!(stage.read(|page| page.acted), 1);
    assert_eq!(now(&mut stage), "Behind");
}

/// The newest toast is always shown, however many stay.
#[test]
fn a_new_toast_is_shown_beside_those_that_stay() {
    covers!(UI: "UX-127");
    let mut stage = stage(Setup::new(640.0, 480.0));
    for text in ["1", "2", "3", "4"] {
        show(&mut stage, Toast::new(Tone::Danger, text));
    }
    show(&mut stage, Toast::new(Tone::Success, "Saved."));
    show(&mut stage, Toast::new(Tone::Success, "Copied."));
    let tree = stage.tree();
    assert_eq!(tree.all("Alert").count(), 4);
    let saved: Vec<&str> = tree.all("Status").map(|node| node.name.as_str()).collect();
    assert_eq!(saved, ["Copied."], "the older one made room");
}

#[test]
fn a_dialog_that_does_not_fit_shows_a_bar_and_in_the_narrow_class_covers_the_window() {
    covers!(UI: "UX-041");
    let mut low = stage(Setup::new(800.0, 200.0));
    low.press("tab enter");
    let bar = low.node("ScrollBar", "Dialog");
    assert!(bar.width() >= 24.0 && bar.height() > 24.0, "{bar}");
    low.press("escape");
    let mut narrow = stage(Setup::new(360.0, 640.0));
    narrow.press("tab enter");
    let sheet = narrow.node("Dialog", "Rename the view");
    assert!((sheet.width() - 360.0).abs() < 0.5 && (sheet.height() - 640.0).abs() < 0.5);
    assert!(narrow.tree().find("ScrollBar", "Dialog").is_none());
}
