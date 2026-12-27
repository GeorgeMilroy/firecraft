use std::cell::Cell as Count;
use std::rc::Rc;

use firecraft_gui::components::cards::{Cards, Event, Line};
use firecraft_gui::components::table::{Cell, Rows};
use firecraft_gui::keys;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use gpui::prelude::*;
use gpui::{Context, Entity, Subscription, Window, div};

const ALL: usize = 100_000;

struct People(Rc<Count<usize>>);

impl Rows for People {
    fn count(&self) -> usize {
        ALL
    }

    fn cell(&self, row: usize, column: &str) -> Cell {
        self.0.set(self.0.get().saturating_add(1));
        Cell::new(format!("{column} {row}"))
    }
}

struct Page {
    cards: Entity<Cards>,
    events: Vec<Event>,
    _events: Subscription,
}

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        keys::root(div().size_full().child(self.cards.clone()))
    }
}

fn stage(asked: &Rc<Count<usize>>) -> Stage<Page> {
    let rows = Rc::new(People(asked.clone()));
    Setup::new(360.0, 700.0).mount(move |_, cx| {
        let line = |id: &'static str| Line {
            id: id.into(),
            label: id.into(),
        };
        let lines = vec![line("age"), line("town")];
        let cards = cx.new(|cx| Cards::new("People", "name", lines, rows, cx));
        let events = cx.subscribe(&cards, |page: &mut Page, _, event: &Event, _| {
            page.events.push(event.clone());
        });
        Page {
            cards,
            events: Vec::new(),
            _events: events,
        }
    })
}

#[test]
fn a_hundred_thousand_cards_build_only_what_is_in_view() {
    covers!(UI: "UX-120");
    let asked = Rc::new(Count::new(0));
    let mut stage = stage(&asked);
    asked.set(0);
    let tree = stage.tree();
    assert_eq!(tree.problems(), Vec::<String>::new());
    assert!(asked.get() < 200, "{} cells were asked for", asked.get());
    let card = tree.get("ListItem", "name 0, age: age 0, town: town 0");
    assert_eq!(card.position, Some(1));
    assert_eq!(card.set_size, Some(100_000));
}

#[test]
fn the_keys_move_between_the_cards_and_open_one() {
    covers!(UI: "UX-121");
    let mut stage = stage(&Rc::default());
    stage.press("tab");
    stage.press("end");
    assert_eq!(stage.tree().focused().unwrap().position, Some(100_000));
    stage.press("up");
    stage.press("enter");
    stage.press("home");
    stage.press("shift-f10");
    let card = stage.tree().starting("ListItem", "name 1,");
    stage.click(&card);
    let events = stage.change(|page, _, _| std::mem::take(&mut page.events));
    assert_eq!(
        events,
        [
            Event::Opened(ALL - 2),
            Event::Menu(0, None),
            Event::Opened(1)
        ]
    );
}

/// One press opens a card once, however long the key is held, and none that was pressed in
/// another window does.
#[test]
fn a_key_that_is_held_opens_a_card_once() {
    covers!(UI: "UX-121");
    let mut stage = stage(&Rc::default());
    let opened =
        |stage: &mut Stage<Page>| stage.change(|page, _, _| std::mem::take(&mut page.events).len());
    stage.press("tab");
    for key in ["enter", "space"] {
        stage.hold(key);
        stage.repeat(key);
        assert_eq!(opened(&mut stage), 1, "{key}");
        stage.go_away_and_back();
        stage.repeat(key);
        stage.let_go(key);
        assert_eq!(opened(&mut stage), 0, "{key}");
    }
}
