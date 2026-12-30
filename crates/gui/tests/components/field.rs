use firecraft_gui::components::Use;
use firecraft_gui::components::field::{Breaks, Event, TextField};
use firecraft_gui::keys;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use firecraft_ui_core::data_views::list::touched;
use gpui::prelude::*;
use gpui::{
    Context, Entity, EntityInputHandler as _, Modifiers, MouseButton, Subscription, Window, div,
};
use std::ops::Range;
use std::time::{Duration, Instant};

pub struct Form {
    field: Entity<TextField>,
    events: Vec<Event>,
    _events: Subscription,
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        keys::root(div().p_4().w_full().child(self.field.clone()))
    }
}

fn form(make: impl FnOnce(TextField) -> TextField) -> Stage<Form> {
    form_on(Setup::new(320.0, 160.0), make)
}

fn form_on(setup: Setup, make: impl FnOnce(TextField) -> TextField) -> Stage<Form> {
    form_of(Breaks::AtEnd, setup, make)
}

/// A field that is masked, which takes the line breaks of a key.
fn masked(make: impl FnOnce(TextField) -> TextField) -> Stage<Form> {
    form_of(Breaks::Kept, Setup::new(320.0, 160.0), make)
}

fn form_of(breaks: Breaks, setup: Setup, make: impl FnOnce(TextField) -> TextField) -> Stage<Form> {
    let mut stage = setup.mount(|window, cx| {
        let field = cx.new(|cx| make(TextField::new("Path", breaks, window, cx)));
        let events = cx.subscribe(&field, |form: &mut Form, _, event, _| {
            form.events.push(*event)
        });
        Form {
            field,
            events: Vec::new(),
            _events: events,
        }
    });
    stage.press("tab");
    stage
}

/// The quickest move of the caret with each of `keys` in the two `texts`, from the end of each,
/// with assistive technology listening if they are `heard`.
fn quickest(texts: [String; 2], heard: bool, keys: [&str; 2]) -> [[Duration; 2]; 2] {
    let [mut short, mut long] = texts.map(|text| {
        let setup = Setup::new(320.0, 400.0);
        let setup = if heard { setup } else { setup.unheard() };
        let mut stage = form_of(Breaks::Kept, setup, |field| {
            field.code(None, 100_000_000).text(text)
        });
        stage.press("ctrl-end");
        let is_heard = stage.change(|_, window, _| window.is_a11y_active());
        assert_eq!(is_heard, heard, "whether the text is told");
        stage
    });
    keys.map(|key| {
        // By turns: what else the machine does only adds to them.
        let mut least = [Duration::MAX; 2];
        for _ in 0..27 {
            for (stage, least) in [&mut short, &mut long].into_iter().zip(&mut least) {
                let before = caret(stage);
                let start = Instant::now();
                stage.hold(key);
                *least = start.elapsed().min(*least);
                assert!(caret(stage) < before, "{key} moves the caret");
            }
        }
        least
    })
}

fn lines(count: usize) -> String {
    "    true,\n".repeat(count)
}

/// Where the caret goes is found, and the rows in view are drawn, without a look at the whole
/// text. Nobody listens to the window, since the whole text is handed over with each frame then.
#[test]
fn frame_time_of_a_caret_in_a_long_text_is_that_of_a_short_one() {
    covers!(UI: "UX-112", "UX-216");
    for [short, long] in quickest([1_000, 200_000].map(lines), false, ["left", "up"]) {
        println!("many lines: {long:?} in 200,000, {short:?} in 1,000");
        assert!(
            long < short.saturating_mul(2),
            "{long:?} in 200,000 lines, {short:?} in 1,000"
        );
    }
}

/// The same in a text of one line, which goes on in the next row again and again.
#[test]
fn frame_time_of_a_caret_in_a_long_line_is_that_of_a_shorter_one() {
    covers!(UI: "UX-112", "UX-216");
    let line = |size: usize| "true, ".repeat(size.div_euclid(6));
    for [short, long] in quickest([20_000, 400_000].map(line), false, ["left", "up"]) {
        println!("one line: {long:?} in 400 KB, {short:?} in 20 KB");
        assert!(
            long < short.saturating_mul(2),
            "{long:?} in a line of 400 KB, {short:?} in one of 20 KB"
        );
    }
}

/// What assistive technology is told is worked out once for each text, and not again when the caret
/// moves, however long the text is. A build without debug assertions does not count.
#[test]
fn a_caret_in_a_text_that_is_told_does_not_go_through_the_text() {
    covers!(UI: "UX-112");
    let reads = |count: usize| {
        let text = lines(count);
        let size = u64::try_from(text.len()).expect("it is short");
        let before = touched();
        let mut stage = form_of(Breaks::Kept, Setup::new(320.0, 400.0), |field| {
            field.code(None, 100_000_000).text(text)
        });
        stage.press("tab ctrl-end");
        assert!(stage.change(|_, window, _| window.is_a11y_active()));
        let mut since = before;
        let mut read = || {
            let now = touched();
            now.saturating_sub(std::mem::replace(&mut since, now))
        };
        let once = |size: u64| if cfg!(debug_assertions) { size } else { 0 };
        assert_eq!(read(), once(size), "once for the text");
        let moves = ["left", "up", "ctrl-home", "down"].map(|key| {
            stage.press(key);
            read()
        });
        stage.enter("1");
        let other = size.saturating_add(1);
        assert_eq!(read(), once(other), "once for another text");
        moves
    };
    assert_eq!(reads(4_000), reads(1_000));
    assert_eq!(reads(1_000), [0; 4]);
}

/// What a move of the caret did, counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Work {
    frames: usize,
    /// What our own code read of the text.
    read: u64,
    /// What a frame hands to the toolkit for assistive technology: so many nodes, with so many
    /// bytes in their texts.
    nodes: usize,
    told: usize,
}

/// The work of a move of the caret with each of `keys` in a text of `count` lines that is told,
/// without the one time that the text itself is told.
fn work(count: usize, keys: [&str; 2]) -> [Work; 2] {
    let text = lines(count);
    let size = text.len();
    let mut stage = form_of(Breaks::Kept, Setup::new(320.0, 400.0), |field| {
        field.code(None, 100_000_000).text(text)
    });
    stage.press("ctrl-end");
    assert!(stage.change(|_, window, _| window.is_a11y_active()));
    keys.map(|key| {
        let (place, frames, read) = (caret(&mut stage), stage.drawn(), touched());
        stage.hold(key);
        let (frames, read) = (
            stage.drawn().saturating_sub(frames),
            touched().saturating_sub(read),
        );
        assert!(caret(&mut stage) < place, "{key} moves the caret");
        let tree = stage.tree();
        let told = tree.nodes.iter().map(|node| {
            let texts = [
                &node.name,
                &node.description,
                &node.value,
                &node.placeholder,
                &node.shortcut,
            ];
            texts.map(String::len).iter().sum::<usize>()
        });
        let told: usize = told.sum();
        assert!(told >= size, "the whole text is told");
        Work {
            frames,
            read,
            nodes: tree.nodes.len(),
            told: told.saturating_sub(size),
        }
    })
}

/// While assistive technology listens, the toolkit is handed the whole text with each frame, and
/// goes through it. A debug build counts what is handed over: the text once, in one node, however
/// long it is, and our own code does not read it again.
///
/// What the toolkit does with it cannot be counted. An optimized build times it: four times the
/// text takes about four times as long, and would take sixteen times as long if each piece looked
/// at all others. The bound is twice the one and half the other. Both texts are larger than the
/// caches of a processor: one that fits is quicker for its length.
#[test]
fn frame_time_of_a_caret_in_a_text_that_is_told_grows_no_faster_than_the_text() {
    covers!(UI: "UX-112");
    if cfg!(debug_assertions) {
        let short = work(1_000, ["left", "up"]);
        println!("beside the text: {short:?}");
        assert_eq!(work(4_000, ["left", "up"]), short);
        assert!(short.iter().all(|work| work.frames > 0 && work.read == 0));
        return;
    }
    for [short, long] in quickest([800_000, 3_200_000].map(lines), true, ["left", "up"]) {
        println!("told: {long:?} in 3,200,000 lines, {short:?} in 800,000");
        assert!(
            long < short.saturating_mul(8),
            "{long:?} in 3,200,000 lines, {short:?} in 800,000"
        );
    }
}

/// Three emoji that are joined to one letter.
const FAMILY: &str = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";

/// A field of code that wraps, with `text` in it.
fn wrapped(text: &str) -> Stage<Form> {
    let mut stage = form_of(Breaks::Kept, Setup::new(320.0, 400.0), |field| {
        field.code(None, 100_000).text(text.to_owned())
    });
    stage.change(|form, _, cx| form.field.update(cx, |field, cx| field.set_wrap(true, cx)));
    stage.settle();
    stage
}

fn bounds_of(stage: &mut Stage<Form>) -> [f32; 4] {
    let node = stage.tree().find("MultilineTextInput", "Path").cloned();
    let bounds = node.and_then(|node| node.bounds);
    bounds.unwrap_or_default()
}

/// A row ends where the room does, however many characters are joined to a letter and however
/// wide the font draws them.
#[test]
fn a_row_ends_where_the_room_does() {
    covers!(UI: "UX-216");
    for text in [FAMILY, "\u{416}\u{428}\u{42e}", "\u{2460}\u{2461}"] {
        let mut stage = wrapped(&text.repeat(60));
        let [_, top, right, bottom] = bounds_of(&mut stage);
        assert!(bottom - top > 100.0, "{text} takes more than a row");
        // A row that is cut is drawn up to where the padding begins; one that fits ends before.
        let picture = stage.picture();
        let ground = picture.get_pixel((right - 6.0) as u32, (top + 8.0) as u32);
        let is_cut = ((top + 8.0) as u32..(top + 100.0) as u32).any(|y| {
            let mut end = (right - 12.0) as u32..(right - 9.0) as u32;
            end.any(|x| picture.get_pixel(x, y) != ground)
        });
        assert!(!is_cut, "a row of {text} is cut");
    }
}

/// Neither a press nor a key puts the caret into a letter, also not into one that goes on in the
/// next rows.
#[test]
fn no_caret_stands_in_a_letter() {
    covers!(UI: "UX-216", "UX-112");
    let mut stage = wrapped(&FAMILY.repeat(20));
    let [left, top, right, _] = bounds_of(&mut stage);
    let mut x = left + 12.0;
    let mut places = std::collections::BTreeSet::new();
    while x < right - 12.0 {
        stage.click_at((x, top + 12.0));
        let at = caret(&mut stage);
        assert!(
            at.is_multiple_of(FAMILY.len()),
            "a press at {x} is in a letter"
        );
        places.insert(at);
        x += 5.0;
    }
    assert!(places.len() > 1, "{places:?}");

    let letter = "\u{1f469}\u{200d}".repeat(200);
    let mut stage = wrapped(&format!("{letter}b\nend"));
    stage.press("ctrl-home down");
    assert_eq!(caret(&mut stage), letter.len(), "down leaves the letter");
    stage.press("up");
    assert_eq!(caret(&mut stage), 0, "up leads to where it begins");
}

fn caret(stage: &mut Stage<Form>) -> usize {
    stage.change(|form, _, cx| form.field.read(cx).caret())
}

fn value(stage: &mut Stage<Form>) -> String {
    stage.change(|form, _, cx| form.field.read(cx).value().to_owned())
}

fn events(stage: &mut Stage<Form>) -> Vec<Event> {
    stage.change(|form, _, _| std::mem::take(&mut form.events))
}

#[test]
fn it_takes_text_and_moves_and_deletes_by_character_word_and_line() {
    covers!(UI: "UX-081", "UX-084", "UX-121");
    let mut stage = form(|field| field);
    stage.enter("users/ada lovelace");
    assert_eq!(value(&mut stage), "users/ada lovelace");
    assert_eq!(stage.node("TextInput", "Path").value, "users/ada lovelace");
    stage.press("ctrl-left");
    stage.enter("b. ");
    assert_eq!(value(&mut stage), "users/ada b. lovelace");
    stage.press("home delete end backspace");
    assert_eq!(value(&mut stage), "sers/ada b. lovelac");
    stage.press("ctrl-backspace");
    assert_eq!(value(&mut stage), "sers/ada b. ");
    stage.press("left shift-left shift-left backspace enter");
    assert_eq!(value(&mut stage), "sers/ada  ");
    assert_eq!(events(&mut stage).last(), Some(&Event::Submitted));
    // A letter with its accent is one step.
    stage.press("secondary-a");
    stage.enter("e\u{301}x");
    stage.press("left backspace");
    assert_eq!(value(&mut stage), "x");
}

#[test]
fn it_answers_the_keys_of_a_mac() {
    covers!(UI: "UX-084");
    let mut stage = form_on(Setup::new(320.0, 160.0).mac(), |field| field);
    stage.enter("users/ada lovelace");
    stage.press("cmd-a cmd-c");
    assert_eq!(stage.clipboard().as_deref(), Some("users/ada lovelace"));
    stage.press("cmd-x");
    assert_eq!(value(&mut stage), "");
    stage.press("cmd-z");
    assert_eq!(value(&mut stage), "users/ada lovelace");
    stage.press("cmd-shift-z");
    assert_eq!(value(&mut stage), "");
    if cfg!(not(target_family = "wasm")) {
        stage.press("cmd-v");
        assert_eq!(value(&mut stage), "users/ada lovelace");
    }
    stage.press("cmd-right alt-backspace");
    assert_eq!(value(&mut stage), "users/ada ");
    stage.press("cmd-left delete");
    assert_eq!(value(&mut stage), "sers/ada ");
    // The keys of the other systems do nothing here.
    stage.press("ctrl-a ctrl-x");
    assert_eq!(value(&mut stage), "sers/ada ");
}

#[test]
fn it_undoes_and_redoes_word_by_word() {
    covers!(UI: "UX-084");
    let mut stage = form(|field| field);
    stage.enter("one two");
    stage.press("secondary-z");
    assert_eq!(value(&mut stage), "one ");
    stage.press("secondary-z");
    assert_eq!(value(&mut stage), "");
    stage.press("secondary-z secondary-shift-z secondary-shift-z");
    assert_eq!(value(&mut stage), "one two");
    stage.press("secondary-a backspace");
    assert_eq!(value(&mut stage), "");
    stage.press("secondary-z");
    assert_eq!(value(&mut stage), "one two");
}

#[test]
fn it_copies_cuts_and_pastes_on_one_line() {
    covers!(UI: "UX-084");
    let mut stage = form(|field| field.text("alpha"));
    stage.press("secondary-a secondary-c end");
    assert_eq!(stage.clipboard().as_deref(), Some("alpha"));
    stage.set_clipboard(" b c\r\n");
    stage.press("secondary-v");
    assert_eq!(value(&mut stage), "alpha b c");
    stage.press("secondary-a secondary-x");
    assert_eq!(value(&mut stage), "");
    assert_eq!(stage.clipboard().as_deref(), Some("alpha b c"));
}

/// Every character that ends a line by the rules of Unicode.
const BREAKS: [&str; 8] = [
    "\n", "\r", "\r\n", "\u{b}", "\u{c}", "\u{85}", "\u{2028}", "\u{2029}",
];

fn paste(stage: &mut Stage<Form>, text: &str) {
    stage.set_clipboard(text);
    stage.press("secondary-v");
}

#[test]
fn no_line_break_of_a_paste_becomes_another_character() {
    covers!(UI: "UX-084", "UX-129");
    let reason = "Names hold no line break.";
    for breaks in [Breaks::Refused(reason.into()), Breaks::AtEnd] {
        for low in [false, true] {
            let mut stage = form_of(breaks.clone(), Setup::new(320.0, 160.0), |field| {
                let field = field.text("abc");
                if low { field.error_apart() } else { field }
            });
            stage.press("end");
            for end in BREAKS {
                paste(&mut stage, &format!("x{end}y"));
                assert_eq!(value(&mut stage), "abc", "{breaks:?} {end:?}");
                assert_eq!(events(&mut stage), [Event::Lines]);
                let node = stage.node("TextInput", "Path");
                assert!(node.invalid);
                let said = if breaks == Breaks::AtEnd {
                    "What was pasted has several lines, and this field takes one. It was not taken."
                } else {
                    reason
                };
                assert_eq!(node.description, said);
                // One at the end is refused where it may be meant, and else left out.
                paste(&mut stage, &format!("x{end}"));
                if breaks == Breaks::AtEnd {
                    assert_eq!(value(&mut stage), "abcx", "{end:?}");
                    assert!(!stage.node("TextInput", "Path").invalid);
                    stage.press("backspace");
                } else {
                    assert_eq!(value(&mut stage), "abc", "{end:?}");
                }
                events(&mut stage);
            }
            // An input method and the platform give their text in another way.
            stage.change(|form, window, cx| {
                form.field.update(cx, |field, cx| {
                    field.replace_text_in_range(None, "x\u{2028}y", window, cx);
                    field.replace_and_mark_text_in_range(None, "x\ny", None, window, cx);
                });
            });
            assert_eq!(value(&mut stage), "abc");
            assert_eq!(events(&mut stage), [Event::Lines, Event::Lines]);
        }
    }
}

#[test]
fn why_a_paste_was_refused_stands_until_the_text_is_another() {
    covers!(UI: "UX-129");
    let mut stage = form_of(Breaks::of_name(), Setup::new(320.0, 160.0), |field| {
        field.text("abc")
    });
    let refused = |stage: &mut Stage<Form>| {
        let node = stage.node("TextInput", "Path");
        node.description.contains("holds a line break")
    };
    let set_error = |stage: &mut Stage<Form>, error: Option<&'static str>| {
        stage.change(move |form, _, cx| {
            form.field
                .update(cx, |field, cx| field.set_error(error.map(Into::into), cx));
        });
    };
    stage.press("end");
    paste(&mut stage, "x\n");
    assert!(refused(&mut stage));
    // The view says again and again what is wrong with the text, which is not about the paste.
    set_error(&mut stage, None);
    assert!(refused(&mut stage));
    stage.press("backspace");
    assert!(!refused(&mut stage));
    set_error(&mut stage, Some("No such name."));
    paste(&mut stage, "x\n");
    set_error(&mut stage, Some("No such name."));
    assert!(refused(&mut stage));
    set_error(&mut stage, Some("Too short."));
    let node = stage.node("TextInput", "Path");
    assert_eq!(node.description, "Too short.");
    // Undoing changes the text too.
    paste(&mut stage, "x\n");
    assert!(refused(&mut stage));
    stage.press("secondary-z");
    assert!(!refused(&mut stage));
}

#[test]
fn it_refuses_a_paste_that_is_too_long_and_changes_nothing() {
    covers!(UI: "UX-084");
    let mut stage = form(|field| field.text("abc").limit(5));
    stage.press("end");
    stage.set_clipboard("xyz");
    stage.press("secondary-v");
    assert_eq!(value(&mut stage), "abc");
    assert_eq!(events(&mut stage), [Event::TooLong]);
}

/// A text with a syntax is limited in bytes, as its reader limits it, and one that is longer than
/// that can be made shorter.
#[test]
fn json_is_limited_in_bytes_and_a_longer_one_can_be_cut() {
    covers!(UI: "UX-112");
    let written = |text: &'static str| {
        let make = |field: TextField| field.code(None, 6).text(text);
        let mut stage = form_of(Breaks::Kept, Setup::new(320.0, 160.0), make);
        stage.press("secondary-end");
        events(&mut stage);
        stage
    };
    let mut stage = written("éé");
    stage.enter("é");
    assert_eq!(value(&mut stage), "ééé");
    stage.enter("a");
    assert_eq!(value(&mut stage), "ééé", "seven bytes");
    assert_eq!(events(&mut stage).last(), Some(&Event::TooLong));

    let mut stage = written("12345678");
    stage.enter("9");
    assert_eq!(value(&mut stage), "12345678");
    stage.press("shift-left shift-left");
    stage.enter("0");
    assert_eq!(value(&mut stage), "1234560");
}

#[test]
fn a_masked_field_tells_nobody_what_it_holds() {
    covers!(UI: "SEC-033");
    let mut stage = masked(|field| field.masked(Some(("Show".into(), "Hide".into()))));
    stage.enter("hunter two");
    stage.set_clipboard("before");
    stage.press("secondary-a secondary-c secondary-x");
    assert_eq!(stage.clipboard().as_deref(), Some("before"));
    assert_eq!(value(&mut stage), "hunter two");
    let tree = stage.tree();
    assert_eq!(tree.get("PasswordInput", "Path").value, "");
    assert!(!format!("{:?}", tree.nodes).contains("hunter"));
    let hidden = stage.picture();
    stage.click_on("Button", "Show");
    assert_ne!(stage.picture(), hidden);
    assert!(!format!("{:?}", stage.tree().nodes).contains("hunter"));
    stage.click_on("Button", "Hide");
    // Undoing brings nothing back, and an input method cannot read it.
    stage.press("shift-tab secondary-z");
    assert_eq!(value(&mut stage), "hunter two");
    let read = stage.change(|form, window, cx| {
        form.field.update(cx, |field, cx| {
            field.text_for_range(0..6, &mut None, window, cx)
        })
    });
    assert_eq!(read, None);
}

#[test]
fn an_input_method_composes_in_place_and_is_undone_in_one_step() {
    covers!(UI: "UX-121");
    let mut stage = form(|field| field.text("a"));
    stage.press("end");
    let compose = |stage: &mut Stage<Form>, text: &'static str, done: bool| {
        stage.change(move |form, window, cx| {
            form.field.update(cx, |field, cx| {
                if done {
                    field.replace_text_in_range(None, text, window, cx);
                } else {
                    field.replace_and_mark_text_in_range(None, text, Some(1..1), window, cx);
                }
                field.marked_text_range(window, cx)
            })
        })
    };
    assert_eq!(compose(&mut stage, "に", false), Some(1..2));
    assert_eq!(compose(&mut stage, "にほ", false), Some(1..3));
    assert_eq!(value(&mut stage), "aにほ");
    assert_eq!(compose(&mut stage, "日本", true), None);
    assert_eq!(value(&mut stage), "a日本");
    stage.press("secondary-z");
    assert_eq!(value(&mut stage), "a");
}

#[test]
fn the_pointer_places_the_caret_selects_and_drags_past_the_edge() {
    covers!(UI: "UX-084");
    let mut stage = form(|field| field.text("alpha beta gamma"));
    let [left, _, right, _] = stage.node("TextInput", "Path").bounds.unwrap();
    let y = stage.node("TextInput", "Path").middle().1;
    stage.click_at((left + 13.0, y));
    stage.enter(">");
    assert_eq!(value(&mut stage), ">alpha beta gamma");
    stage.push((left + 30.0, y), MouseButton::Left, Modifiers::default(), 2);
    stage.release((left + 30.0, y), MouseButton::Left, Modifiers::default());
    stage.enter("x");
    assert_eq!(value(&mut stage), ">x beta gamma");
    stage.drag((left + 13.0, y), (right + 200.0, y + 90.0));
    stage.enter("-");
    assert_eq!(value(&mut stage), "-");
}

#[test]
fn a_long_text_scrolls_to_the_caret() {
    covers!(UI: "UX-084");
    let mut stage = form(|field| field.text("m".repeat(200)));
    stage.press("end");
    let end = stage.picture();
    stage.press("home");
    assert_ne!(stage.picture(), end);
    let bounds = |stage: &mut Stage<Form>, at: usize| {
        stage.change(move |form, window, cx| {
            form.field.update(cx, |field, cx| {
                let bounds = gpui::Bounds::default();
                f32::from(
                    field
                        .bounds_for_range(at..at, bounds, window, cx)
                        .unwrap()
                        .left(),
                )
            })
        })
    };
    assert!(bounds(&mut stage, 0).abs() < 0.5);
    stage.press("end");
    let end = bounds(&mut stage, 200);
    assert!((0.0..=320.0).contains(&end), "{end}");
}

#[test]
fn hostile_text_is_drawn_inert_and_kept() {
    covers!("SEC-128");
    let hostile = "a\u{202e}b\u{0}";
    let mut stage = form(|field| field.text(hostile));
    assert_eq!(value(&mut stage), hostile);
    assert_eq!(stage.node("TextInput", "Path").value, "a□b□");
    stage.press("end backspace backspace");
    assert_eq!(value(&mut stage), "a\u{202e}");
}

#[test]
fn a_disabled_field_takes_nothing_and_an_invalid_one_says_why() {
    covers!(UI: "UX-081", "UX-083", "UX-129");
    let mut stage = form(|field| field.text("a"));
    stage.change(|form, _, cx| {
        form.field.update(cx, |field, cx| {
            field.set_usable(Use::Disabled("Read-only.".into()), cx);
        });
    });
    stage.enter("b");
    stage.press("backspace secondary-x enter");
    assert_eq!(value(&mut stage), "a");
    let node = stage.node("TextInput", "Path");
    assert!(node.disabled);
    assert_eq!(node.description, "Read-only.");
    stage.change(|form, _, cx| {
        form.field.update(cx, |field, cx| {
            field.set_usable(Use::Ready, cx);
            field.set_error(Some("There is no such path.".into()), cx);
        });
    });
    let node = stage.node("TextInput", "Path");
    assert!(node.invalid && !node.disabled);
    assert_eq!(node.description, "There is no such path.");
    assert_eq!(stage.tree().problems(), Vec::<String>::new());
}

/// How many pixels within 40 points below the field are not as in `before`.
fn changed_below(stage: &mut Stage<Form>, before: &image::RgbaImage) -> usize {
    let [_, _, _, bottom] = stage.node("TextInput", "Path").bounds.unwrap();
    let now = stage.picture();
    let is_below = |y: u32| {
        let y = f64::from(y) - f64::from(bottom);
        (4.0..40.0).contains(&y)
    };
    let pixels = now.enumerate_pixels();
    pixels
        .filter(|(x, y, pixel)| is_below(*y) && before.get_pixel(*x, *y) != *pixel)
        .count()
}

#[test]
fn why_a_field_is_disabled_or_wrong_is_shown_right_below_it() {
    covers!(UI: "UX-083", "UX-129");
    for (usable, error) in [
        (Use::Disabled("Read-only.".into()), None),
        (Use::Ready, Some("There is no such path.")),
    ] {
        let mut stage = form(|field| field.text("a"));
        let before = stage.picture();
        assert_eq!(changed_below(&mut stage, &before), 0);
        stage.change(|form, _, cx| {
            form.field.update(cx, |field, cx| {
                field.set_usable(usable.clone(), cx);
                field.set_error(error.map(Into::into), cx);
            });
        });
        stage.settle();
        let changed = changed_below(&mut stage, &before);
        assert!(changed > 50, "{error:?}: {changed}");
    }
}

/// Text from outside in the hint, the error, the reason and the placeholder is read with the
/// marks it is drawn with.
#[test]
fn what_is_read_beside_a_field_is_marked_as_it_is_drawn() {
    covers!("SEC-128");
    let mut stage = form(|field| field.placeholder("p\u{202e}q").hint("h\u{200b}i"));
    let node = stage.node("TextInput", "Path");
    assert_eq!(
        (node.placeholder.as_str(), node.description.as_str()),
        ("p□q", "h□i")
    );
    stage.change(|form, _, cx| {
        form.field.update(cx, |field, cx| {
            field.set_error(Some("no field a\u{202e}b\u{0}".into()), cx);
        });
    });
    assert_eq!(stage.node("TextInput", "Path").description, "no field a□b□");
    stage.change(|form, _, cx| {
        form.field.update(cx, |field, cx| {
            field.set_usable(Use::Disabled("of \u{2066}x".into()), cx);
        });
    });
    assert_eq!(stage.node("TextInput", "Path").description, "of □x");
}

/// A cut, or a place the platform names in a text that has changed since, while an input method
/// composes: what it commits then goes where the text is now.
#[test]
fn an_input_method_goes_on_after_the_text_it_composed_was_cut() {
    covers!(UI: "UX-121");
    let mut stage = form(|field| field.text("a"));
    stage.press("end");
    stage.change(|form, window, cx| {
        form.field.update(cx, |field, cx| {
            field.replace_and_mark_text_in_range(None, "bcd", None, window, cx);
            assert_eq!(field.marked_text_range(window, cx), Some(1..4));
        });
    });
    stage.press("secondary-a secondary-x");
    assert_eq!(value(&mut stage), "");
    stage.change(|form, window, cx| {
        form.field.update(cx, |field, cx| {
            assert_eq!(field.marked_text_range(window, cx), None);
            field.replace_text_in_range(None, "xé", window, cx);
            field.replace_text_in_range(Some(7..9), "y", window, cx);
            field.replace_and_mark_text_in_range(
                Some(Range { start: 8, end: 5 }),
                "z",
                None,
                window,
                cx,
            );
            // One that ends before it starts, inside the text.
            field.replace_text_in_range(Some(Range { start: 2, end: 1 }), "-", window, cx);
        });
    });
    assert_eq!(value(&mut stage), "xé-yz");
}

/// A secret that was shown does not leave the field open for the next one.
#[test]
fn a_masked_field_hides_the_next_secret() {
    covers!(UI: "UX-121");
    let mut stage = masked(|field| field.masked(Some(("Show".into(), "Hide".into()))));
    let hidden = |stage: &mut Stage<Form>| stage.tree().find("Button", "Show").is_some();
    stage.enter("first");
    let masked = stage.picture();
    stage.click_on("Button", "Show");
    assert!(!hidden(&mut stage));
    let taken = stage.change(|form, _, cx| form.field.update(cx, |field, cx| field.take(cx)));
    assert_eq!(taken, "first");
    assert!(hidden(&mut stage));
    stage.click_on("Button", "Show");
    stage.change(|form, window, cx| {
        form.field.update(cx, |field, cx| {
            field.set("other", cx);
            field.focus(window, cx);
        });
    });
    assert!(hidden(&mut stage));
    stage.press("end");
    assert_eq!(stage.picture(), masked, "as many dots, and nothing else");
}

#[test]
fn a_masked_field_gives_its_text_up_as_a_secret_and_takes_a_whole_key() {
    covers!(UI: "CON-012");
    let mut stage = masked(|field| field.masked(None).limit(4_000));
    // The line breaks of a key stay, by which the engine says where it is wrong.
    let key = format!("{{\n  \"a\": \"{}\"\n}}", "x".repeat(3_000));
    stage.set_clipboard(&format!("{key}\n"));
    stage.press("secondary-v");
    let taken =
        stage.change(|form, _, cx| form.field.update(cx, |field, cx| field.take_secret(cx)));
    assert_eq!(taken.expose(), key.as_bytes());
    assert_eq!(value(&mut stage), "");
    stage.set_clipboard(&"y".repeat(4_001));
    stage.press("secondary-v");
    assert_eq!(value(&mut stage), "");
    assert_eq!(events(&mut stage).last(), Some(&Event::TooLong));
}

/// Tab takes the whole text, so that what is typed replaces it. A window that comes to the front
/// again does not: the user types on where he was.
#[test]
fn what_is_typed_on_after_another_window_replaces_nothing() {
    covers!(UI: "UX-372");
    let mut stage = form(|field| field.text("users"));
    stage.enter("orders");
    assert_eq!(value(&mut stage), "orders", "Tab takes the whole text");
    stage.go_away_and_back();
    stage.enter("/ada");
    assert_eq!(value(&mut stage), "orders/ada");
    // Asked for anew, as by a shortcut, it is taken whole again.
    stage.change(|_, window, cx| window.blur(cx));
    stage.change(|form, window, cx| {
        form.field.update(cx, |field, cx| field.focus(window, cx));
    });
    stage.enter("teams");
    assert_eq!(value(&mut stage), "teams");
}

/// Tab that finds no other stop reaches nothing: the window that comes to the front again leaves
/// the text as it is, also then.
#[test]
fn tab_on_the_only_stop_selects_nothing_later() {
    covers!(UI: "UX-372");
    let mut stage = form(|field| field.text("users"));
    stage.enter("orders");
    stage.press("tab");
    stage.go_away_and_back();
    stage.enter("/ada");
    assert_eq!(value(&mut stage), "orders/ada");
}

/// One press of Enter submits once, however long it is held, and none that was pressed in another
/// window does. In a text of several lines it goes on.
#[test]
fn an_enter_that_is_held_submits_once() {
    covers!(UI: "UX-121");
    let mut stage = form(|field| field.text("users"));
    let submitted = |stage: &mut Stage<Form>| {
        let all = stage.change(|form, _, _| std::mem::take(&mut form.events));
        all.iter().filter(|it| **it == Event::Submitted).count()
    };
    stage.hold("enter");
    stage.repeat("enter");
    assert_eq!(submitted(&mut stage), 1);
    stage.go_away_and_back();
    stage.repeat("enter");
    stage.let_go("enter");
    assert_eq!(submitted(&mut stage), 0);
    let mut stage = wrapped("");
    stage.hold("enter");
    stage.repeat("enter");
    stage.repeat("enter");
    assert_eq!(value(&mut stage), "\n\n\n");
}
