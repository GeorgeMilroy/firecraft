use std::cell::Cell as Count;
use std::rc::Rc;

use firecraft_gui::components::button::Button;
use firecraft_gui::components::drawn;
use firecraft_gui::components::table::{Cell, Column, Event, Manner, Order, Place, Rows, Table};
use firecraft_gui::keys;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use gpui::prelude::*;
use gpui::{Context, Entity, Modifiers, MouseButton, Subscription, Window, div, px};

pub struct Numbers {
    count: usize,
    /// How many cells were asked for.
    asked: Rc<Count<usize>>,
}

impl Numbers {
    pub fn new(count: usize) -> Self {
        Self {
            count,
            asked: Rc::default(),
        }
    }
}

impl Rows for Numbers {
    fn count(&self) -> usize {
        self.count
    }

    fn cell(&self, row: usize, column: &str) -> Cell {
        self.asked.set(self.asked.get().saturating_add(1));
        match column {
            "0" => Cell::new(format!("row {row}")).manner(Manner::Strong),
            "1" => Cell::default().spoken("absent"),
            _ => Cell::new(format!("{row}/{column}")),
        }
    }
}

pub struct Page {
    table: Entity<Table>,
    events: Vec<Event>,
    _events: Subscription,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        keys::root(div().size_full().child(self.table.clone()))
    }
}

fn columns(count: usize) -> Vec<Column> {
    (0..count)
        .map(|at| {
            let column = Column::new(format!("{at}"), format!("Field {at}"), 100.0);
            if at == 0 {
                column.pinned().order(Some(Order::Falling))
            } else {
                column
            }
        })
        .collect()
}

fn stage(rows: usize, columns_: usize, asked: &Rc<Count<usize>>) -> Stage<Page> {
    let asked = asked.clone();
    Setup::new(524.0, 380.0).mount(move |_, cx| {
        let rows = Rc::new(Numbers { count: rows, asked });
        let names = ["Rows".into(), "Columns".into()];
        let table = cx.new(|cx| {
            Table::new("Documents", names, columns(columns_), rows, cx)
                .description("More may exist.")
                .empty("Nothing here.")
        });
        let events = cx.subscribe(&table, |page: &mut Page, _, event: &Event, _| {
            page.events.push(event.clone());
        });
        Page {
            table,
            events: Vec::new(),
            _events: events,
        }
    })
}

fn events(stage: &mut Stage<Page>) -> Vec<Event> {
    stage.change(|page, _, _| std::mem::take(&mut page.events))
}

fn active(stage: &mut Stage<Page>) -> Place {
    stage.change(|page, _, cx| page.table.read(cx).active())
}

fn selected(stage: &mut Stage<Page>) -> Vec<usize> {
    stage.change(|page, _, cx| page.table.read(cx).selected().iter().copied().collect())
}

#[test]
fn a_million_rows_and_a_thousand_columns_build_only_what_is_in_view() {
    let asked = Rc::new(Count::new(0));
    let mut stage = stage(1_000_000, 1_000, &asked);
    asked.set(0);
    let frames = 1;
    stage.settle();
    // Ten rows of five columns, and the name of each row.
    assert!(asked.get() <= 11 * 7 * (frames + 1), "{}", asked.get());
    let tree = stage.tree();
    let grid = tree.get("Grid", "Documents");
    assert_eq!((grid.rows, grid.columns), (Some(1_000_001), Some(1_000)));
    assert_eq!(grid.description, "More may exist.");
    assert!(grid.multiselectable);
    assert_eq!(tree.all("ColumnHeader").count(), 5);

    stage.press("tab secondary-end");
    assert_eq!(
        active(&mut stage),
        Place {
            row: Some(999_999),
            column: 999
        }
    );
    let tree = stage.tree();
    let last = tree.focused().unwrap();
    assert_eq!(last.name, "999999/999");
    assert_eq!((last.row, last.column), (Some(1_000_000), Some(999)));
    let [left, top, right, bottom] = last.bounds.unwrap();
    assert!(
        left >= 100.0 && top >= 32.0 && right <= 500.5 && bottom <= 356.5,
        "{last}"
    );
    // The pinned column is still there.
    assert!(tree.find("GridCell", "row 999999").is_some());
    assert!(tree.find("ColumnHeader", "Field 0").is_some());
    assert_eq!(tree.problems(), Vec::<String>::new());
    // Last: Clippy reports the sums above when a constant stands before them.
    covers!(UI: "UX-128");
}

#[test]
fn the_keys_move_select_sort_resize_and_open() {
    let mut stage = stage(100, 8, &Rc::default());
    stage.press("tab");
    assert_eq!(stage.tree().focused().unwrap().name, "row 0");
    stage.press("right");
    assert_eq!(stage.tree().focused().unwrap().name, "absent");
    stage.press("down pagedown");
    assert_eq!(
        active(&mut stage),
        Place {
            row: Some(12),
            column: 1
        }
    );
    stage.press("space");
    assert_eq!(selected(&mut stage), [12]);
    stage.press("shift-down shift-down");
    assert_eq!(selected(&mut stage), [12, 13, 14]);
    stage.press("shift-up");
    assert_eq!(selected(&mut stage), [12, 13]);
    stage.press("end enter secondary-c");
    let happened = events(&mut stage);
    assert_eq!(
        happened[happened.len() - 2..],
        [
            Event::Opened {
                row: 13,
                column: "7".into()
            },
            Event::Copy
        ]
    );
    let at = |row: usize, column: usize| Place {
        row: Some(row),
        column,
    };
    stage.press("home");
    assert_eq!(active(&mut stage), at(13, 0));
    stage.press("pageup");
    assert_eq!(active(&mut stage), at(2, 0));
    stage.press("secondary-end");
    assert_eq!(active(&mut stage), at(99, 7));
    stage.press("secondary-a");
    assert_eq!(selected(&mut stage).len(), 100);
    stage.press("secondary-home up");
    assert_eq!(
        active(&mut stage),
        Place {
            row: None,
            column: 0
        }
    );
    let header = stage.tree().focused().unwrap().clone();
    assert_eq!(
        (header.role.as_str(), header.name.as_str()),
        ("ColumnHeader", "Field 0")
    );
    assert_eq!(header.sort.as_deref(), Some("Descending"));
    events(&mut stage);
    stage.press("enter shift-right shift-f10");
    let happened = events(&mut stage);
    assert_eq!(
        happened[..2],
        [Event::Sort("0".into()), Event::Resized("0".into(), 125.0)]
    );
    assert!(matches!(&happened[2], Event::Menu { row: None, .. }));
    assert!((stage.node("ColumnHeader", "Field 0").width() - 125.0).abs() < 0.1);
    stage.press("down");
    assert_eq!(
        active(&mut stage),
        Place {
            row: Some(0),
            column: 0
        }
    );
    assert_eq!(stage.walk(true).len(), 1, "a table is one tab stop");
    // Last: Clippy reports the sums above when a constant stands before them.
    covers!(UI: "UX-104", "UX-105", "UX-121");
}

#[test]
fn the_pointer_selects_opens_scrolls_and_resizes() {
    covers!(UI: "UX-101", "UX-104");
    let mut stage = stage(100, 8, &Rc::default());
    let at = |row: f32, column: f32| (column * 100.0 + 50.0, 32.0 + row * 28.0 + 14.0);
    stage.click_at(at(2.0, 1.0));
    assert_eq!(selected(&mut stage), [2]);
    assert_eq!(
        active(&mut stage),
        Place {
            row: Some(2),
            column: 1
        }
    );
    let shift = Modifiers {
        shift: true,
        ..Modifiers::default()
    };
    stage.click_with(at(4.0, 1.0), MouseButton::Left, shift);
    assert_eq!(selected(&mut stage), [2, 3, 4]);
    stage.click_with(at(3.0, 1.0), MouseButton::Left, Modifiers::control());
    assert_eq!(selected(&mut stage), [2, 4]);
    stage.click_with(at(2.0, 1.0), MouseButton::Right, Modifiers::default());
    assert_eq!(
        selected(&mut stage),
        [2, 4],
        "the menu is for all that are selected"
    );
    // The first click of the two was of what was there before the table.
    stage.push(at(0.0, 3.0), MouseButton::Left, Modifiers::default(), 2);
    assert_eq!(events(&mut stage).last(), Some(&Event::Selected));
    stage.release(at(0.0, 3.0), MouseButton::Left, Modifiers::default());
    stage.click_at(at(0.0, 3.0));
    stage.push(at(0.0, 3.0), MouseButton::Left, Modifiers::default(), 2);
    assert_eq!(
        events(&mut stage).last(),
        Some(&Event::Opened {
            row: 0,
            column: "3".into()
        })
    );

    stage.scroll(at(3.0, 2.0), (-100.0, -280.0));
    stage.click_at(at(0.0, 1.0));
    assert_eq!(
        active(&mut stage),
        Place {
            row: Some(10),
            column: 2
        }
    );
    stage.click_at(at(0.0, 0.0));
    assert_eq!(
        active(&mut stage),
        Place {
            row: Some(10),
            column: 0
        },
        "it is pinned"
    );
    stage.scroll(at(3.0, 2.0), (9_999.0, 9_999.0));
    stage.click_at(at(0.0, 1.0));
    assert_eq!(
        active(&mut stage),
        Place {
            row: Some(0),
            column: 1
        }
    );

    events(&mut stage);
    stage.drag((197.0, 18.0), (237.0, 18.0));
    assert!((stage.node("ColumnHeader", "Field 1").width() - 140.0).abs() < 0.5);
    assert!(
        events(&mut stage)
            .iter()
            .all(|event| matches!(event, Event::Resized(..)))
    );
    stage.click_on("ColumnHeader", "Field 1");
    assert_eq!(events(&mut stage), [Event::Sort("1".into())]);

    let bar = stage.node("ScrollBar", "Rows").bounds.unwrap();
    stage.drag((bar[0] + 6.0, bar[1] + 5.0), (bar[0] + 6.0, bar[3] + 50.0));
    assert!(stage.tree().find("GridCell", "row 99").is_some());
}

#[test]
fn a_table_says_that_it_is_empty_and_keeps_its_place_when_rows_go() {
    covers!(UI: "UX-121");
    let mut stage = stage(100, 3, &Rc::default());
    stage.press("tab secondary-end secondary-a");
    let asked = Rc::default();
    stage.change(|page, _, cx| {
        page.table.update(cx, |table, cx| {
            table.set_rows(Rc::new(Numbers { count: 5, asked }), cx);
        });
    });
    assert_eq!(
        active(&mut stage),
        Place {
            row: Some(4),
            column: 2
        }
    );
    assert_eq!(selected(&mut stage), [0, 1, 2, 3, 4]);
    let before = stage.picture();
    stage.change(|page, _, cx| {
        page.table.update(cx, |table, cx| {
            table.set_rows(
                Rc::new(Numbers {
                    count: 0,
                    asked: Rc::default(),
                }),
                cx,
            );
        });
    });
    stage.press("down up home pagedown");
    assert_eq!(active(&mut stage).row, None);
    assert_ne!(stage.picture(), before);
    assert!(stage.tree().focused().is_some());
}

struct Hostile;

impl Rows for Hostile {
    fn count(&self) -> usize {
        3
    }

    fn cell(&self, row: usize, _: &str) -> Cell {
        match row {
            0 => Cell::new("a\u{202e}b\nc"),
            1 => Cell::new("x".repeat(2_000_000)).spoken("2,000,000 characters"),
            _ => Cell::new("مرحبا \u{0} क्षि 👩‍👩‍👧"),
        }
    }
}

#[test]
fn hostile_cells_are_drawn_inert_and_stay_in_their_cell() {
    covers!("SEC-128");
    let mut stage = Setup::new(400.0, 200.0).mount(|_, cx| {
        let names = ["Rows".into(), "Columns".into()];
        let table = cx.new(|cx| {
            let columns = vec![
                Column::new("a", "A", 150.0),
                Column::new("b", "B\u{202e}", 150.0),
            ];
            Table::new("Documents", names, columns, Rc::new(Hostile), cx)
        });
        let events = cx.subscribe(&table, |_: &mut Page, _, _: &Event, _| ());
        Page {
            table,
            events: Vec::new(),
            _events: events,
        }
    });
    let tree = stage.tree();
    assert_eq!(
        tree.all("GridCell")
            .filter(|cell| cell.name == "a□b□c")
            .count(),
        2
    );
    assert!(tree.find("ColumnHeader", "B□").is_some());
    assert!(tree.find("GridCell", "2,000,000 characters").is_some());
    let picture = stage.picture();
    // Nothing is drawn beside the cells: a pixel right of them is the ground.
    assert_eq!(picture.get_pixel(350, 84), picture.get_pixel(350, 90));
}

fn show_rows(stage: &mut Stage<Page>, count: usize) {
    stage.change(|page, _, cx| {
        page.table.update(cx, |table, cx| {
            let asked = Rc::default();
            table.set_rows(Rc::new(Numbers { count, asked }), cx);
        });
    });
}

/// A table without rows opens and selects none: its keys are those of its headers until the
/// first rows come.
#[test]
fn a_table_without_rows_opens_and_selects_none() {
    covers!(UI: "UX-121");
    let mut stage = stage(0, 3, &Rc::default());
    assert_eq!(active(&mut stage).row, None);
    stage.press("tab enter space shift-space f2 secondary-a");
    assert_eq!(
        events(&mut stage),
        [
            Event::Sort("0".into()),
            Event::Sort("0".into()),
            Event::SortToo("0".into())
        ]
    );
    assert_eq!(selected(&mut stage), Vec::<usize>::new());
    show_rows(&mut stage, 5);
    assert_eq!(active(&mut stage).row, Some(0));
    stage.press("enter");
    assert_eq!(
        events(&mut stage),
        [Event::Opened {
            row: 0,
            column: "0".into()
        }]
    );
    // A header the user went to keeps the place while the rows are read again.
    stage.press("up");
    show_rows(&mut stage, 0);
    show_rows(&mut stage, 5);
    assert_eq!(active(&mut stage).row, None);
}

/// When rows go, the selection, the active row and the start of a range stay among those that
/// are left, and the view is told.
#[test]
fn a_range_never_reaches_rows_that_are_gone() {
    covers!(UI: "UX-121");
    let mut stage = stage(100, 3, &Rc::default());
    stage.press("tab secondary-end space");
    assert_eq!(selected(&mut stage), [99]);
    events(&mut stage);
    show_rows(&mut stage, 5);
    assert_eq!(selected(&mut stage), Vec::<usize>::new());
    assert_eq!(events(&mut stage), [Event::Selected]);
    stage.press("shift-up");
    assert_eq!(selected(&mut stage), [3, 4]);
    events(&mut stage);
    show_rows(&mut stage, 7);
    assert_eq!(events(&mut stage), [], "nothing that was selected is gone");

    // A range does not start from a row that went, not even when as many rows are back.
    stage.press("secondary-end space");
    show_rows(&mut stage, 5);
    show_rows(&mut stage, 100);
    stage.press("shift-up");
    assert_eq!(selected(&mut stage), [3, 4]);
}

/// The edge of a column that is dragged stays that column's when others come before it.
#[test]
fn a_dragged_edge_stays_with_its_column() {
    covers!(UI: "UX-101");
    let mut stage = stage(10, 4, &Rc::default());
    let none = Modifiers::default();
    stage.push((197.0, 18.0), MouseButton::Left, none, 1);
    stage.change(|page, _, cx| {
        page.table.update(cx, |table, cx| {
            let mut columns = columns(4);
            columns.insert(1, Column::new("new", "New", 100.0));
            table.set_columns(columns, cx);
        });
    });
    stage.point_at((227.0, 18.0));
    stage.release((227.0, 18.0), MouseButton::Left, none);
    let resized = events(&mut stage);
    assert!(!resized.is_empty());
    assert!(
        resized
            .iter()
            .all(|event| matches!(event, Event::Resized(id, _) if id == "1")),
        "{resized:?}"
    );
    assert!((stage.node("ColumnHeader", "New").width() - 100.0).abs() < 0.5);
    assert!((stage.node("ColumnHeader", "Field 1").width() - 130.0).abs() < 0.5);
}

struct Told;

impl Rows for Told {
    fn count(&self) -> usize {
        1
    }

    fn cell(&self, _: usize, _: &str) -> Cell {
        Cell::new("x").spoken("s\u{202e}t")
    }
}

/// What a cell is read as, the description and the name of a table are marked as text that is
/// drawn.
#[test]
fn what_is_read_of_a_table_is_marked() {
    covers!("SEC-128");
    let mut stage = stage(1, 1, &Rc::default());
    stage.change(|page, _, cx| {
        page.table.update(cx, |table, cx| {
            table.set_rows(Rc::new(Told), cx);
            table.set_description("d\u{202e}e", cx);
        });
    });
    let tree = stage.tree();
    assert_eq!(tree.get("Grid", "Documents").description, "d□e");
    assert!(tree.find("GridCell", "s□t").is_some());
    assert!(
        tree.nodes
            .iter()
            .all(|node| !format!("{node:?}").contains("202e"))
    );
}

/// What was selected all at once is known apart from the same rows picked as a range, and stays
/// so when one is taken out: it stands for everything.
#[test]
fn what_is_selected_all_at_once_is_known_from_what_is_picked() {
    covers!(UI: "UX-104");
    let mut stage = stage(10, 3, &Rc::default());
    let all =
        |stage: &mut Stage<Page>| stage.change(|page, _, cx| page.table.read(cx).is_all_selected());
    stage.press("tab secondary-home shift-secondary-end");
    assert_eq!((selected(&mut stage).len(), all(&mut stage)), (10, false));
    stage.press("secondary-a");
    assert_eq!((selected(&mut stage).len(), all(&mut stage)), (10, true));
    stage.press("space");
    assert_eq!((selected(&mut stage).len(), all(&mut stage)), (9, true));
    stage.press("secondary-home shift-secondary-end");
    assert!(!all(&mut stage));
}

/// Rows with nothing in them.
struct Blank;

impl Rows for Blank {
    fn count(&self) -> usize {
        1_234
    }

    fn cell(&self, _: usize, _: &str) -> Cell {
        Cell::default()
    }
}

/// A row without a name is named by its number, whose digits are in groups as every number of the
/// interface.
#[test]
fn the_number_of_a_row_is_grouped_as_settings_say() {
    covers!(UI: "ARC-094");
    for (grouped, name) in [(false, "1234"), (true, "1,234")] {
        firecraft_i18n::group_digits(grouped);
        let mut stage = stage(1, 1, &Rc::default());
        stage.change(|page, _, cx| {
            page.table
                .update(cx, |table, cx| table.set_rows(Rc::new(Blank), cx));
        });
        stage.press("tab secondary-end");
        assert!(stage.tree().find("Row", name).is_some(), "{name}");
    }
}

/// One press opens a row or changes what is selected once, however long the key is held, and none
/// that was pressed in another window does.
#[test]
fn a_key_that_is_held_acts_on_a_row_once() {
    covers!(UI: "UX-121");
    let mut stage = stage(10, 3, &Rc::default());
    stage.press("tab down");
    let _ = events(&mut stage);
    for key in ["enter", "space"] {
        stage.hold(key);
        stage.repeat(key);
        stage.repeat(key);
        assert_eq!(events(&mut stage).len(), 1, "{key}");
        stage.go_away_and_back();
        stage.repeat(key);
        stage.let_go(key);
        assert_eq!(events(&mut stage), [], "{key}");
    }
}

/// The table got narrower, or was scrolled, while the focus was elsewhere. It stays as it was left
/// until the keyboard comes back to it, and then shows the current cell.
#[test]
fn the_keyboard_comes_to_a_cell_that_is_seen() {
    covers!(UI: "UX-370");
    let mut stage = Setup::new(524.0, 380.0).mount(|_, cx| {
        let rows = Rc::new(Numbers::new(100));
        let names = ["Rows".into(), "Columns".into()];
        Beside(cx.new(|cx| Table::new("Documents", names, columns(20), rows, cx)))
    });
    stage.press("tab tab right right right right");
    let edges = |stage: &mut Stage<Beside>| {
        let tree = stage.tree();
        let cell = tree.all("GridCell").find(|it| it.name == "0/4")?;
        cell.bounds.map(|[left, _, right, _]| (left, right))
    };
    assert!(edges(&mut stage).unwrap().1 > 300.0);
    stage.press("shift-tab");
    stage.resize(300.0, 380.0);
    assert!(edges(&mut stage).is_none_or(|(_, right)| right > 300.0));
    stage.press("tab");
    let (left, right) = edges(&mut stage).unwrap();
    assert!(left >= 100.0 && right <= 300.0, "{left} to {right}");
    // A row that was scrolled away.
    stage.press("shift-tab");
    stage.change(|page, _, cx| {
        page.0
            .update(cx, |table, cx| table.scroll_back((50.0, 0.0), cx))
    });
    assert_eq!(edges(&mut stage), None);
    stage.press("tab");
    assert!(edges(&mut stage).is_some());
}

/// Who scrolled the table with the pointer and then presses a key that does not move in it still
/// sees what he scrolled to. The pointer hid the ring, and the key shows it again.
#[test]
fn a_key_after_scrolling_leaves_the_table_where_it_is() {
    covers!(UI: "UX-370");
    let mut stage = Setup::new(524.0, 380.0).mount(|_, cx| {
        let rows = Rc::new(Numbers::new(100));
        let names = ["Rows".into(), "Columns".into()];
        Beside(cx.new(|cx| Table::new("Documents", names, columns(20), rows, cx)))
    });
    let scrolled =
        |stage: &mut Stage<Beside>| stage.change(|page, _, cx| page.0.read(cx).scrolled());
    stage.press("tab tab");
    stage.scroll((300.0, 200.0), (0.0, -900.0));
    let there = scrolled(&mut stage);
    assert!(there.0 > 10.0, "{there:?}");
    for key in ["secondary-c", "f24"] {
        stage.press(key);
        assert_eq!(scrolled(&mut stage), there, "{key}");
    }
    stage.go_away_and_back();
    stage.press("f24");
    assert_eq!(scrolled(&mut stage), there, "another window");
    // Tab away and back is what comes to it.
    stage.press("shift-tab tab");
    assert!(scrolled(&mut stage).0 < 1.0);
}

/// A table with a button before it.
struct Beside(Entity<Table>);

impl Render for Beside {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        keys::root(
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(Button::new("before", "Before"))
                .child(div().flex_1().min_h_0().child(self.0.clone())),
        )
    }
}

/// A ring that is cut off is none: where no whole cell fits, it is around the table.
#[test]
fn the_ring_is_around_the_table_where_it_has_no_room_for_a_cell() {
    covers!(UI: "UX-042", "UX-121");
    let mut stage = stage(100, 3, &Rc::default());
    stage.press("tab down");
    // First in a row, then in the header.
    for (key, height, of_table) in [
        ("down", 380.0, false),
        ("down", 50.0, true),
        ("up", 380.0, false),
        ("secondary-home up", 50.0, false),
        ("right", 20.0, true),
    ] {
        stage.resize(524.0, height);
        stage.press(key);
        let rings = stage.rings();
        let [[left, top, right, bottom]] = rings.as_slice() else {
            panic!("{key}, {height}: {rings:?}");
        };
        let is_table = right - left > 500.0 && (bottom - top - height).abs() < 5.0;
        assert_eq!(is_table, of_table, "{key}, {height}: {rings:?}");
        // Nor is there one that is cut off.
        stage.change(|_, window, _| window.refresh());
        let drawn = stage.change(|_, _, cx| drawn::take(cx));
        let first = drawn.first().unwrap().ring;
        let is_one = drawn.iter().all(|it| it.ring == first);
        assert!(is_one, "{key}, {height}: {drawn:?}");
    }
}

/// A table of two rows whose cells have a tooltip, `height` points high in a higher window.
struct Tight {
    table: Entity<Table>,
    height: f32,
}

struct Tipped;

impl Rows for Tipped {
    fn count(&self) -> usize {
        2
    }

    fn cell(&self, row: usize, _: &str) -> Cell {
        Cell::new(format!("cell {row}")).tip("Told below it")
    }
}

impl Render for Tight {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let table = div().w_full().h(px(self.height)).child(self.table.clone());
        keys::root(div().size_full().child(table))
    }
}

/// The active cell tells what it has no room for also where the table has the ring in its place.
#[test]
fn the_active_cell_has_its_tooltip_while_the_ring_is_around_the_table() {
    covers!(UI: "UX-042", "UX-083");
    for height in [200.0, 50.0] {
        let mut stage = Setup::new(400.0, 300.0).mount(move |_, cx| {
            let names = ["Rows".into(), "Columns".into()];
            let table = cx.new(|cx| Table::new("Told", names, columns(1), Rc::new(Tipped), cx));
            Tight { table, height }
        });
        let below = |stage: &mut Stage<Tight>| {
            let [_, top, _, bottom] = stage.node("GridCell", "cell 0").bounds.unwrap();
            let words = "Told below it";
            let is_told = stage.drawn_text().iter().any(|line| line.contains(words));
            assert!(top >= 0.0 && bottom > top);
            is_told
        };
        assert!(!below(&mut stage), "{height}");
        stage.press("tab");
        let [[_, top, _, _]] = stage.rings()[..] else {
            panic!("{height}: {:?}", stage.rings());
        };
        assert_eq!(top < 10.0, height < 100.0, "{height}: {top}");
        assert!(below(&mut stage), "{height}");
    }
}
