//! Blocks of cells, taken by the keyboard and by dragging, and rows that are dragged over.

use std::rc::Rc;

use firecraft_gui::components::table::{Before, Column, Event, Place, Places, Table};
use firecraft_gui::keys;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use gpui::prelude::*;
use gpui::{Context, Entity, Modifiers, MouseButton, Subscription, Window, div};

use crate::table::Numbers;

struct Page {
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
    let names = (0..count).map(|at| (format!("{at}"), format!("Field {at}")));
    let columns = names.map(|(id, name)| Column::new(id, name, 100.0));
    columns.collect()
}

/// Fifty rows of eight columns, with their numbers before them where there are blocks.
fn stage(blocks: bool) -> Stage<Page> {
    Setup::new(524.0, 380.0).mount(move |_, cx| {
        let names = ["Rows".into(), "Columns".into()];
        let rows = Rc::new(Numbers::new(50));
        let table = cx.new(|cx| {
            let table = Table::new("Documents", names, columns(8), rows, cx);
            if blocks {
                table.numbered().blocks()
            } else {
                table
            }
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

/// The rows and the columns of the block, from the first to the last; none while there is none.
type Taken = Option<([usize; 2], [usize; 2])>;

fn block(stage: &mut Stage<Page>) -> Taken {
    stage.change(|page, _, cx| {
        let block = page.table.read(cx).block()?;
        let (rows, columns) = (block.rows(), block.columns());
        Some((
            [*rows.start(), *rows.end()],
            [*columns.start(), *columns.end()],
        ))
    })
}

fn selected(stage: &mut Stage<Page>) -> Vec<usize> {
    stage.change(|page, _, cx| page.table.read(cx).selected().iter().copied().collect())
}

fn active(stage: &mut Stage<Page>) -> Place {
    stage.change(|page, _, cx| page.table.read(cx).active())
}

/// The middle of the cell that says `name`.
fn at(stage: &mut Stage<Page>, name: &str) -> (f32, f32) {
    stage.node("GridCell", name).middle()
}

/// The names of the cells that assistive technology is told are selected.
fn told(stage: &mut Stage<Page>) -> Vec<String> {
    let tree = stage.tree();
    let cells = tree
        .all("GridCell")
        .filter(|cell| cell.selected == Some(true));
    cells.map(|cell| cell.name.clone()).collect()
}

#[test]
fn shift_with_the_arrows_takes_a_block_of_cells() {
    covers!(UI: "UX-105", "UX-121");
    let mut stage = stage(true);
    stage.press("tab right right down down");
    stage.press("shift-right shift-down shift-down");
    assert_eq!(block(&mut stage), Some(([2, 4], [2, 3])));
    assert_eq!(selected(&mut stage), [0; 0], "cells are no rows");
    assert_eq!(told(&mut stage), ["2/2", "2/3", "3/2", "3/3", "4/2", "4/3"]);
    // To the other side of where it began.
    stage.press("shift-left shift-left shift-up shift-up shift-up");
    assert_eq!(block(&mut stage), Some(([1, 2], [1, 2])));
    stage.press("shift-end");
    assert_eq!(block(&mut stage), Some(([1, 2], [2, 7])));
    // Escape gives it up, and the active cell stays.
    let before = active(&mut stage);
    stage.press("escape");
    assert_eq!(block(&mut stage), None);
    assert_eq!(active(&mut stage), before);
    // So does a move without Shift.
    stage.press("shift-left left");
    assert_eq!(block(&mut stage), None);
}

#[test]
fn rows_and_cells_are_not_chosen_at_once() {
    covers!(UI: "UX-104", "UX-105");
    let mut stage = stage(true);
    stage.press("tab shift-down shift-down");
    assert_eq!(
        selected(&mut stage),
        [0, 1, 2],
        "Shift with Down is for rows"
    );
    stage.press("shift-right");
    assert_eq!(block(&mut stage), Some(([0, 2], [0, 1])));
    assert_eq!(selected(&mut stage), [0; 0]);
    for keys in ["space", "secondary-a"] {
        stage.press("shift-right");
        assert!(block(&mut stage).is_some(), "{keys}");
        stage.press(keys);
        assert_eq!(block(&mut stage), None, "{keys}");
        assert!(!selected(&mut stage).is_empty(), "{keys}");
    }
    let happened = stage.change(|page, _, _| std::mem::take(&mut page.events));
    assert!(happened.contains(&Event::Block));
}

#[test]
fn dragging_over_cells_takes_a_block_and_over_the_numbers_rows() {
    covers!(UI: "UX-105", "UX-207");
    let mut stage = stage(true);
    let (from, to) = (at(&mut stage, "1/2"), at(&mut stage, "4/3"));
    stage.drag(from, to);
    assert_eq!(block(&mut stage), Some(([1, 4], [2, 3])));
    assert_eq!(selected(&mut stage), [0; 0]);
    // It was let go of: moving on takes in no more.
    let far = at(&mut stage, "7/2");
    stage.point_at(far);
    assert_eq!(block(&mut stage), Some(([1, 4], [2, 3])));
    // A click elsewhere is a click.
    let elsewhere = at(&mut stage, "6/2");
    stage.click_at(elsewhere);
    assert_eq!((block(&mut stage), selected(&mut stage)), (None, vec![6]));

    let number = |stage: &mut Stage<Page>, row: usize| {
        let cell = stage.node("GridCell", &format!("row {row}"));
        (cell.bounds.unwrap()[0] - 4.0, cell.middle().1)
    };
    let (from, to) = (number(&mut stage, 5), number(&mut stage, 3));
    stage.drag(from, to);
    assert_eq!(selected(&mut stage), [3, 4, 5]);
    assert_eq!(block(&mut stage), None);
    // With Ctrl or Command, others come to them.
    let (from, to) = (number(&mut stage, 7), number(&mut stage, 8));
    stage.push(from, MouseButton::Left, Modifiers::control(), 1);
    stage.pull(to);
    stage.release(to, MouseButton::Left, Modifiers::control());
    assert_eq!(selected(&mut stage), [3, 4, 5, 7, 8]);
}

#[test]
fn a_table_without_blocks_selects_the_rows_that_are_dragged_over() {
    covers!(UI: "UX-207");
    let mut stage = stage(false);
    let (from, to) = (at(&mut stage, "1/2"), at(&mut stage, "4/3"));
    stage.drag(from, to);
    assert_eq!(selected(&mut stage), [1, 2, 3, 4]);
    assert_eq!(block(&mut stage), None);
}

#[test]
fn escape_cancels_the_dragging() {
    covers!(UI: "UX-207", "UX-121");
    for blocks in [true, false] {
        let mut stage = stage(blocks);
        // Two rows are selected, and the press alone would select another one.
        let (first, last) = (at(&mut stage, "5/2"), at(&mut stage, "6/2"));
        stage.click_at(first);
        let shift = Modifiers {
            shift: true,
            ..Modifiers::none()
        };
        stage.click_with(last, MouseButton::Left, shift);
        assert_eq!(
            (block(&mut stage), selected(&mut stage)),
            (None, vec![5, 6])
        );
        let was = active(&mut stage);
        let (from, to) = (at(&mut stage, "1/2"), at(&mut stage, "4/3"));
        stage.push(from, MouseButton::Left, Modifiers::none(), 1);
        stage.pull(to);
        assert_eq!(block(&mut stage).is_some(), blocks);
        stage.press("escape");
        assert_eq!(
            (block(&mut stage), selected(&mut stage)),
            (None, vec![5, 6])
        );
        assert_eq!(active(&mut stage), was);
        // The button is still down, and what it is dragged over now is nothing.
        stage.pull(from);
        stage.pull(to);
        stage.release(to, MouseButton::Left, Modifiers::none());
        assert_eq!(
            (block(&mut stage), selected(&mut stage)),
            (None, vec![5, 6])
        );
        // A range goes on from where it began before.
        let third = at(&mut stage, "7/2");
        stage.click_with(third, MouseButton::Left, shift);
        assert_eq!(selected(&mut stage), [5, 6, 7]);
    }
}

#[test]
fn dragging_beyond_the_edge_brings_more_into_view() {
    covers!(UI: "UX-207", "UX-105");
    let mut stage = stage(true);
    let from = at(&mut stage, "1/2");
    stage.push(from, MouseButton::Left, Modifiers::none(), 1);
    for step in 0..12 {
        let by = if step % 2 == 0 { 0.0 } else { 1.0 };
        stage.pull((600.0 + by, 420.0 + by));
    }
    stage.release((600.0, 420.0), MouseButton::Left, Modifiers::none());
    let (rows, columns) = block(&mut stage).unwrap();
    assert!(rows[0] == 1 && rows[1] > 20, "{rows:?}");
    assert_eq!(columns, [2, 7]);
}

#[test]
fn a_block_is_of_the_cells_it_was_taken_of() {
    covers!(UI: "UX-105", "UX-207");
    let taken = Some(([1, 2], [1, 2]));
    // Whether the rows stayed, and the columns there are then.
    for (steady, order, stays) in [
        (true, [0, 1, 2, 3], true),
        (false, [0, 1, 2, 3], false),
        (true, [0, 2, 1, 3], false),
        (true, [0, 1, 2, 7], true),
    ] {
        let mut stage = stage(true);
        stage.press("tab right down shift-right shift-down");
        assert_eq!(block(&mut stage), taken);
        stage.change(|page, _, cx| {
            page.table.update(cx, |table, cx| {
                let all = columns(8);
                let columns = order.iter().filter_map(|at| all.get(*at).cloned());
                table.set_columns(columns.collect(), cx);
                let places = Places {
                    steady,
                    ..table.places(true)
                };
                table.set_rows_at(Rc::new(Numbers::new(60)), places, cx);
            });
        });
        let now = block(&mut stage);
        assert_eq!(now, taken.filter(|_| stays), "{steady} {order:?}");
    }
}

/// What Escape goes back to is where the view says that it is by then.
#[test]
fn escape_goes_back_to_where_the_rows_are_that_were_chosen() {
    covers!(UI: "UX-207", "UX-105");
    for (said, rows, gives) in [
        (Some(true), vec![8, 9], Some(([5, 6], [2, 2]))),
        (Some(false), vec![8, 9], None),
        (None, vec![], None),
    ] {
        for of_cells in [true, false] {
            let mut stage = stage(true);
            let (first, last) = (at(&mut stage, "5/2"), at(&mut stage, "6/2"));
            if of_cells {
                stage.drag(first, last);
            } else {
                stage.click_at(first);
                stage.click_with(last, MouseButton::Left, Modifiers::shift());
                assert_eq!(selected(&mut stage), [5, 6]);
            }
            let (from, to) = (at(&mut stage, "1/2"), at(&mut stage, "3/3"));
            stage.push(from, MouseButton::Left, Modifiers::none(), 1);
            stage.pull(to);
            stage.change(|page, _, cx| {
                page.table.update(cx, |table, cx| {
                    let places = table.places(true);
                    let before = places.before.clone().unwrap();
                    assert_eq!(before.block, of_cells.then_some(5..=6));
                    let before = said.map(|block_stays| Before {
                        active: Some(8),
                        anchor: 8,
                        selected: before.selected.map(|_| rows.iter().copied().collect()),
                        block: before.block.filter(|_| block_stays),
                        ..before
                    });
                    let places = Places {
                        steady: true,
                        before,
                        ..places
                    };
                    table.set_rows_at(Rc::new(Numbers::new(60)), places, cx);
                });
            });
            stage.press("escape");
            assert_eq!(block(&mut stage), gives.filter(|_| of_cells));
            if !of_cells {
                assert_eq!(selected(&mut stage), rows);
            }
            if said.is_some() {
                assert_eq!(active(&mut stage).row, Some(8));
            }
        }
    }
}

#[test]
fn a_block_of_rows_that_went_is_none() {
    covers!(UI: "UX-105");
    let mut stage = stage(true);
    stage.press("tab secondary-end shift-left shift-up");
    assert!(block(&mut stage).is_some());
    stage.change(|page, _, cx| {
        page.table.update(cx, |table, cx| {
            table.set_rows(Rc::new(Numbers::new(5)), cx);
        });
    });
    assert_eq!(block(&mut stage), None);
}

/// What Escape goes back to is in the columns that it was in, wherever those are by then.
#[test]
fn escape_goes_back_to_the_columns_that_were_chosen() {
    covers!(UI: "UX-207", "UX-105");
    let taken = Some(([5, 6], [2, 2]));
    for (order, column, stays) in [
        ([0, 1, 2, 3], 2, true),
        ([0, 2, 1, 3], 1, false),
        ([0, 1, 3, 2], 3, false),
        ([0, 1, 2, 7], 2, true),
    ] {
        for of_cells in [true, false] {
            let mut stage = stage(true);
            let (first, last) = (at(&mut stage, "5/2"), at(&mut stage, "6/2"));
            if of_cells {
                stage.drag(first, last);
            } else {
                stage.click_at(first);
                stage.click_with(last, MouseButton::Left, Modifiers::shift());
            }
            let was = active(&mut stage);
            assert_eq!(was.column, 2);
            // Rows are dragged over, so that the columns are not what is being chosen.
            let (from, to) = (at(&mut stage, "row 1"), at(&mut stage, "row 3"));
            stage.push(from, MouseButton::Left, Modifiers::control(), 1);
            stage.pull(to);
            assert_eq!((block(&mut stage), active(&mut stage).column), (None, 0));
            stage.change(|page, _, cx| {
                page.table.update(cx, |table, cx| {
                    let all = columns(8);
                    let columns = order.iter().filter_map(|at| all.get(*at).cloned());
                    table.set_columns(columns.collect(), cx);
                });
            });
            stage.press("escape");
            let now = Place { column, ..was };
            assert_eq!(active(&mut stage), now, "{order:?}");
            let given = taken.filter(|_| of_cells && stays);
            assert_eq!(block(&mut stage), given, "{order:?}");
            let rows = if of_cells { vec![] } else { vec![5, 6] };
            assert_eq!(selected(&mut stage), rows, "{order:?}");
        }
    }
}
