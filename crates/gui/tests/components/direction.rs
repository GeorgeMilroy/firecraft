//! Text that is written from the right, in an interface that is laid out from the left (SEC-128):
//! it is drawn where its element is, whatever it begins with. The tree says of a text what it
//! holds, not whether it can be seen, so that these look at the places of the glyphs and at the
//! picture.

use std::ops::Range;
use std::rc::Rc;

use firecraft_gui::components::field::{Breaks, TextField};
use firecraft_gui::components::selectable::{Part, Selectable};
use firecraft_gui::components::table::{Cell, Column, Finds, Rows, Table};
use firecraft_gui::components::tree::{Node as Item, Section, Tree};
use firecraft_gui::icons::Icon;
use firecraft_gui::text::{SANS, Type, Typeset as _, cleaned, inert, inert_lines, inert_pieces};
use firecraft_gui::theme::Theme;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use firecraft_ui_core::data_views::search::Found;
use gpui::prelude::*;
use gpui::{Empty, SharedString, TextRun, black, div, font, px};
use image::RgbaImage;

use crate::{Scene, scene};

/// Hebrew, then words that could be the application's own, then Hebrew.
const NAME: &str = "אבג דה (Development) ו";
const ARABIC: &str = "مرحبا بالعالم";
const WIDTH: f32 = 200.0;

/// The rows in which the toolkit draws `text` in an element of [`WIDTH`], each with the places of
/// its first and its last glyph from the left. It follows `paint_line` of the toolkit: the first
/// glyph of a row that was wrapped stands at the left edge, and the others where they were shaped.
fn rows(stage: &mut Stage<Scene>, text: SharedString) -> Vec<[f32; 2]> {
    stage.change(|_, window, _| {
        let run = TextRun {
            len: text.len(),
            font: font(SANS),
            color: black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let system = window.text_system();
        let lines = system
            .shape_text(text, px(13.0), &[run], Some(px(WIDTH)), None)
            .unwrap();
        let mut rows = Vec::new();
        for line in &lines {
            let mut wraps = line.wrap_boundaries().iter().peekable();
            let mut anchor = 0.0;
            rows.push([f32::MAX, f32::MIN]);
            for (run_ix, run) in line.runs().iter().enumerate() {
                for (glyph_ix, glyph) in run.glyphs.iter().enumerate() {
                    let x = f32::from(glyph.position.x);
                    if wraps
                        .next_if(|at| (at.run_ix, at.glyph_ix) == (run_ix, glyph_ix))
                        .is_some()
                    {
                        anchor = x;
                        rows.push([f32::MAX, f32::MIN]);
                    }
                    let row = rows.last_mut().unwrap();
                    *row = [row[0].min(x - anchor), row[1].max(x - anchor)];
                }
            }
        }
        rows
    })
}

fn is_in_place(rows: &[[f32; 2]]) -> bool {
    rows.iter()
        .all(|[from, to]| *from >= -0.5 && *from < 1.0 && *to <= WIDTH + 0.5)
}

/// Every glyph of a wrapped text is within its element, and every row begins at its left edge.
#[test]
fn a_text_that_begins_from_the_right_is_wrapped_within_its_element() {
    covers!("SEC-128");
    let mut stage = scene(Setup::new(100.0, 100.0), |_, _| Empty.into_any_element());
    let sentence = format!("{NAME} never used a credential on this device. It names nobody.");
    // What went wrong: the letters of the whole line are placed from its right end.
    let before = rows(&mut stage, cleaned(&sentence));
    assert!(!is_in_place(&before), "{before:?}");

    let hebrew = "אבג דהו ".repeat(20);
    let later = format!("A line of the app.\n{sentence}\nאבג\n{}", ARABIC.repeat(9));
    for text in [NAME, &sentence, &hebrew, &ARABIC.repeat(9), &later] {
        let placed = rows(&mut stage, inert_lines(text));
        assert!(is_in_place(&placed), "{text}: {placed:?}");
    }
    for text in [&sentence, &hebrew] {
        let placed = rows(&mut stage, inert(text));
        assert!(placed.len() > 1 && is_in_place(&placed), "{placed:?}");
    }
    // A text in pieces, of which each is laid out by itself.
    let pieces = inert_pieces(&hebrew.repeat(10));
    assert!(pieces.len() > 1);
    for piece in pieces {
        let placed = rows(&mut stage, piece);
        assert!(is_in_place(&placed), "{placed:?}");
    }
    // Any other text is drawn as it is.
    assert_eq!(inert("Démo – プロジェクト").as_ref(), "Démo – プロジェクト");
}

/// How many points in `[left, top, right, bottom]` differ from the one at its corner.
fn ink(picture: &RgbaImage, [left, top, right, bottom]: [f32; 4]) -> usize {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "places in a small picture"
    )]
    let at = |x: f32| x.max(0.0) as u32;
    let ground = picture.get_pixel(at(left), at(top));
    (at(top)..at(bottom).min(picture.height()))
        .flat_map(|y| (at(left)..at(right).min(picture.width())).map(move |x| (x, y)))
        .filter(|(x, y)| picture.get_pixel(*x, *y) != ground)
        .count()
}

struct One;

impl Rows for One {
    fn count(&self) -> usize {
        1
    }

    fn cell(&self, _: usize, column: &str) -> Cell {
        match column {
            "alone" => Cell::new(NAME),
            "arabic" => Cell::new(ARABIC),
            "long" => Cell::new("אבג דהו ".repeat(20)),
            _ => Cell::new("plain"),
        }
    }
}

/// A value from the right that stands alone is seen in a cell, in a tree, in a field, in a text
/// that can be selected and in one that is wrapped; and assistive technology is given it as it is.
#[test]
fn a_value_from_the_right_is_seen_wherever_it_stands() {
    covers!(UI: "SEC-128");
    let mut stage = Setup::new(500.0, 500.0).mount(|window, cx| {
        let columns = ["alone", "arabic", "long"];
        let columns = columns.map(|id| Column::new(id, id, 140.0)).to_vec();
        let names = ["Rows".into(), "Columns".into()];
        let table = cx.new(|cx| Table::new("Documents", names, columns, Rc::new(One), cx));
        let field = |name: &'static str, text: String, window: &mut _, cx: &mut gpui::App| {
            cx.new(|cx| TextField::new(name, Breaks::AtEnd, window, cx).text(text))
        };
        let short = field("Short", NAME.to_owned(), window, cx);
        let long = field("Long", "אבג דהו ".repeat(20), window, cx);
        Scene {
            draw: Box::new(move |_, cx| {
                let theme = Theme::of(cx);
                let sections = vec![Section {
                    label: "Section".into(),
                    nodes: vec![Item::new("item", NAME, Icon::Braces)],
                }];
                let part = Part::new(NAME, Type::Small, theme.colors.text);
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .gap(theme.space.s)
                    .child(div().h(px(90.0)).w_full().child(table.clone()))
                    .child(Tree::new("tree", "Items", sections))
                    .child(short.clone())
                    .child(long.clone())
                    .child(Selectable::new("text", "Text", vec![part]))
                    .into_any_element()
            }),
        }
    });
    let picture = stage.picture();
    let tree = stage.tree();
    assert_eq!(tree.problems(), Vec::<String>::new());
    let seen = |role: &str, name: &str| {
        let bounds = tree.get(role, name).bounds.unwrap();
        let ink = ink(
            &picture,
            [
                bounds[0] + 2.0,
                bounds[1] + 3.0,
                bounds[2] - 2.0,
                bounds[3] - 3.0,
            ],
        );
        assert!(ink > 60, "{role} {name}: {ink}");
    };
    seen("GridCell", NAME);
    seen("GridCell", ARABIC);
    // A line that is longer than its cell is cut, and begins within it.
    seen("GridCell", &"אבג דהו ".repeat(20));
    seen("TreeItem", NAME);
    seen("TextInput", "Short");
    seen("TextInput", "Long");
    seen("Label", NAME);
}

/// Finds the second word of [`NAME`].
struct Second;

impl Finds for Second {
    fn cell(&self, _: usize, _: &str) -> Found {
        Found::No
    }

    fn ranges(&self, _: usize) -> Vec<(Range<usize>, Found)> {
        let at = NAME.find("דה").unwrap();
        vec![(at..at.saturating_add("דה".len()), Found::Match)]
    }
}

/// A match within a value from the right is framed by itself, as in any other text, not the whole
/// cell, and the value is still drawn.
#[test]
fn a_match_within_a_value_from_the_right_has_a_frame_of_its_own() {
    covers!(UI: "UX-108", "SEC-128");
    let mut made = None;
    let mut stage = Setup::new(500.0, 100.0).mount(|_, cx| {
        let names = ["Rows".into(), "Columns".into()];
        let columns = vec![Column::new("alone", "alone", 300.0)];
        let table = cx.new(|cx| Table::new("Documents", names, columns, Rc::new(One), cx));
        made = Some(table.clone());
        Scene {
            draw: Box::new(move |_, _| div().size_full().child(table.clone()).into_any_element()),
        }
    });
    let table = made.unwrap();
    let before = stage.picture();
    stage.change(|_, _, cx| {
        table.update(cx, |table, cx| table.set_found(Some(Rc::new(Second)), cx));
    });
    let after = stage.picture();
    let cell = stage.node("GridCell", NAME).bounds.unwrap();
    let changed = before
        .enumerate_pixels()
        .filter(|(x, y, point)| after.get_pixel(*x, *y) != *point)
        .map(|(x, _, _)| f64::from(x));
    let (from, to) = changed.fold((f64::MAX, f64::MIN), |(from, to), x| {
        (from.min(x), to.max(x))
    });
    let width = f64::from(cell[2] - cell[0]);
    assert!(
        from > f64::from(cell[0]) && to < f64::from(cell[2]),
        "{from} {to}"
    );
    // Two of the letters: neither nothing nor the cell, which is much wider than the value.
    assert!(to - from > 8.0 && to - from < width / 2.0, "{from} {to}");
    let seen = ink(
        &after,
        [cell[0] + 2.0, cell[1] + 3.0, cell[2] - 2.0, cell[3] - 3.0],
    );
    assert!(seen > 60, "{seen}");
}

/// What is selected and copied of such a text is the text alone, letter by letter: nothing of what
/// leads its line is a step of the caret or a part of the copy.
#[test]
fn what_leads_a_line_is_neither_copied_nor_a_step() {
    covers!(UI: "SEC-128", "UX-121");
    let mut stage = scene(Setup::new(400.0, 200.0), |_, cx| {
        let theme = Theme::of(cx);
        let part = Part::new("אב\nab\ncd", Type::Small, theme.colors.text);
        div()
            .w_full()
            .typeset(Type::Small, &theme)
            .child(Selectable::new("text", "Text", vec![part]))
            .into_any_element()
    });
    let mut copied = |keys: &[&str]| {
        for key in keys {
            stage.press(key);
        }
        stage.press("secondary-c");
        stage.clipboard()
    };
    assert_eq!(copied(&["tab", "shift-right"]).unwrap(), "א");
    assert_eq!(copied(&["shift-right", "shift-right"]).unwrap(), "אב\n");
    assert_eq!(copied(&["shift-down"]).unwrap(), "אב\nab\n");
    assert_eq!(copied(&["secondary-a"]).unwrap(), "אב\nab\ncd");
}
