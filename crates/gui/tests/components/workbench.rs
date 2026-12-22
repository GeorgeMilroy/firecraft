use firecraft_gui::components::details::{self, Details, Field};
use firecraft_gui::components::palette::{self, Entry, Group, Palette};
use firecraft_gui::components::table::{Cell, Column, Rows, Table};
use firecraft_gui::components::value::Value;
use firecraft_gui::icons::Icon;
use firecraft_gui::keys;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use gpui::prelude::*;
use gpui::{Context, Entity, Subscription, Window, div};
use std::rc::Rc;

/// A component, and what it asked of the view.
pub struct Page<T, E> {
    part: Entity<T>,
    asked: Vec<E>,
    _asked: Subscription,
}

impl<T: Render, E: 'static> Render for Page<T, E> {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        keys::root(div().size_full().child(self.part.clone()))
    }
}

fn stage<T: Render + gpui::EventEmitter<E>, E: Clone + 'static>(
    make: impl Fn(&mut Window, &mut Context<T>) -> T + 'static,
) -> Stage<Page<T, E>> {
    Setup::new(640.0, 480.0).mount(move |window, cx| {
        let part = cx.new(|cx| make(window, cx));
        let asked = cx.subscribe(&part, |page: &mut Page<T, E>, _, event: &E, _| {
            page.asked.push(event.clone());
        });
        Page {
            part,
            asked: Vec::new(),
            _asked: asked,
        }
    })
}

fn groups() -> Vec<Group> {
    let entry = |id: &str| Entry::new(id.to_owned(), format!("Go to {id}"), Icon::Folder);
    vec![
        Group {
            label: "Collections".into(),
            entries: vec![entry("people"), entry("orders")],
        },
        Group {
            label: "Projects".into(),
            entries: vec![entry("shop")],
        },
    ]
}

#[test]
fn the_palette_is_used_from_its_field() {
    covers!(UI: "UX-121");
    use palette::Event;

    let mut stage: Stage<Page<Palette, Event>> = stage(|window, cx| {
        let scopes = vec![palette::Scope {
            label: "Projects".into(),
            mark: '@',
        }];
        Palette::new("Search", scopes, groups(), window, cx)
    });
    let asked = |stage: &mut Stage<Page<Palette, Event>>| {
        stage.change(|page, _, _| std::mem::take(&mut page.asked))
    };
    stage.press("tab");
    assert_eq!(stage.tree().focused().unwrap().role, "SearchInput");
    let said = stage.node("Status", "Go to people, 1 of 3");
    assert_eq!(said.live.as_deref(), Some("Polite"));
    // Round and round, through the groups, with the focus still in the field.
    stage.press("up enter down down enter");
    assert_eq!(stage.tree().focused().unwrap().role, "SearchInput");
    assert_eq!(
        asked(&mut stage),
        [Event::Chosen("shop".into()), Event::Chosen("orders".into())]
    );
    stage.enter("sh");
    assert_eq!(asked(&mut stage), [Event::Searched, Event::Searched]);
    stage.change(|page, _, cx| {
        page.part.update(cx, |palette, cx| {
            assert_eq!(palette.words(cx), "sh");
            palette.set(Vec::new(), cx);
        });
    });
    assert!(stage.tree().find("Status", "Nothing was found.").is_some());
    stage.press("enter down");
    assert_eq!(asked(&mut stage), []);
    let scope = |stage: &mut Stage<Page<Palette, Event>>| {
        stage.change(|page, _, cx| page.part.read(cx).scope())
    };
    stage.click_on("Button", "Projects");
    assert_eq!(asked(&mut stage), [Event::Searched]);
    assert_eq!(scope(&mut stage), Some(0), "the scope that was pressed");
    // Backspace deletes what is typed, then the scope; its mark typed first chooses it again.
    stage.press("backspace backspace");
    assert_eq!(scope(&mut stage), Some(0));
    stage.press("backspace");
    assert_eq!(scope(&mut stage), None);
    stage.enter("@sh@");
    assert_eq!(scope(&mut stage), Some(0));
    let words = stage.change(|page, _, cx| page.part.read(cx).words(cx).to_owned());
    assert_eq!(words, "sh@");
    let _ = asked(&mut stage);
    stage.press("escape");
    assert_eq!(asked(&mut stage), [Event::Dismissed]);
    assert_eq!(stage.tree().problems(), Vec::<String>::new());
}

#[test]
fn what_is_current_in_the_palette_stays_so_when_more_arrives() {
    covers!(UI: "UX-121");
    use palette::Event;
    let mut stage: Stage<Page<Palette, Event>> =
        stage(|window, cx| Palette::new("Search", Vec::new(), groups(), window, cx));
    stage.press("tab down");
    assert!(
        stage
            .tree()
            .find("Status", "Go to orders, 2 of 3")
            .is_some()
    );
    stage.change(|page, _, cx| {
        page.part.update(cx, |palette, cx| {
            let mut more = groups();
            more[0].entries.insert(
                0,
                Entry::new("animals", "Go to animals".to_owned(), Icon::Folder),
            );
            palette.refresh(more, Some(String::from("Some are missing.")), cx);
        });
    });
    assert!(
        stage
            .tree()
            .find("Status", "Go to orders, 3 of 4")
            .is_some()
    );
    assert!(stage.tree().find("Label", "Some are missing.").is_some());
}

#[test]
fn the_details_are_filtered_by_name_and_by_value_and_closed() {
    covers!(UI: "UX-081");
    let mut stage: Stage<Page<Details, details::Dismissed>> = stage(|window, cx| {
        let fields = vec![
            Field::new("name", "string", "Ada", Value::Text),
            Field::json("address", "map", "{\"city\": \"London\"}"),
        ];
        Details::new("Row 9 of 50", fields, window, cx)
    });
    assert!(stage.tree().find("Complementary", "Row 9 of 50").is_some());
    let name = stage.node("Label", "name");
    assert_eq!(
        (name.description.as_str(), name.value.as_str()),
        ("string", "Ada")
    );
    stage.press("shift-tab");
    stage.click_on("SearchInput", "Filter fields and values");
    stage.enter("LOND");
    let tree = stage.tree();
    assert!(tree.find("Label", "name").is_none());
    assert!(tree.find("Label", "address").is_some());
    stage.click_on("Button", "Close the details");
    let closed = stage.change(|page, _, _| page.asked.len());
    assert_eq!(closed, 1);
}

struct Few;

impl Rows for Few {
    fn count(&self) -> usize {
        20
    }

    fn cell(&self, row: usize, column: &str) -> Cell {
        Cell::new(format!("{column}{row}"))
    }
}

#[test]
fn the_number_of_a_row_selects_it_and_the_type_of_a_column_is_said() {
    covers!(UI: "UX-104");
    let mut stage: Stage<Page<Table, firecraft_gui::components::table::Event>> = stage(|_, cx| {
        let columns = vec![
            Column::new("a", "name", 120.0).kind("string"),
            Column::new("b", "born", 120.0),
        ];
        Table::new(
            "People",
            ["Rows".into(), "Columns".into()],
            columns,
            Rc::new(Few),
            cx,
        )
        .numbered()
    });
    let header = stage.node("ColumnHeader", "name");
    assert_eq!(header.description, "string");
    let cell = stage.node("GridCell", "a2");
    let [left, top, _, bottom] = cell.bounds.unwrap();
    assert!(left > 10.0, "the numbers have room: {left}");
    stage.click_at((left / 2.0, f32::midpoint(top, bottom)));
    let selected: Vec<usize> =
        stage.change(|page, _, cx| page.part.read(cx).selected().iter().copied().collect());
    assert_eq!(selected, [2]);
}
