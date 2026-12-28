//! The fields of a document while they are edited, by themselves.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use firecraft_gui::components::fields::FieldsEditor;
use firecraft_gui::keys;
use firecraft_model::firestore::{DatabaseName, DocumentPath, Edition, Kind, Map, Value};
use firecraft_testkit::covers;
use firecraft_testkit::gui::tree::Node;
use firecraft_testkit::gui::{Setup, Stage};
use firecraft_ui_core::app::front::firestore::drafts::Drafts;
use firecraft_ui_core::data_views::editor_ops::{Changing, Op};
use firecraft_ui_core::data_views::editors::Draft;
use firecraft_ui_core::data_views::list::touched;
use gpui::prelude::*;
use gpui::{Context, Entity, Window, div};

struct Held {
    view: Entity<FieldsEditor>,
    drafts: Rc<RefCell<Drafts>>,
}

impl Render for Held {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        keys::root(div().size_full().child(self.view.clone()))
    }
}

/// The fields `list`, an array of `count` numbers, `many`, a map of as many fields, and `last`.
fn editor(count: usize) -> Stage<Held> {
    let mut many = Map::new();
    for number in 0..count {
        many.insert(format!("field{number:06}"), Value::Boolean(true));
    }
    let mut fields = Map::new();
    fields.insert("last".to_owned(), Value::Integer(1));
    fields.insert(
        "list".to_owned(),
        Value::Array(vec![Value::Integer(1); count]),
    );
    fields.insert("many".to_owned(), Value::Map(many));
    let this = DatabaseName::new("demo-project", "(default)").unwrap();
    let path = DocumentPath::from_text("users/ada").unwrap();
    let drafts = Drafts::of(fields, path, this, Edition::Standard);
    let drafts = Rc::new(RefCell::new(drafts));
    let mut stage = Setup::new(700.0, 500.0).mount(|window, cx| Held {
        view: cx.new(|cx| FieldsEditor::new(Rc::clone(&drafts), window, cx)),
        drafts,
    });
    stage.settle();
    stage
}

/// The rows that were drawn last.
fn names(stage: &mut Stage<Held>) -> Vec<String> {
    let tree = stage.tree();
    tree.all("Group").map(|row| row.name.clone()).collect()
}

/// How many values and rows are read for a frame in which nothing changed.
fn reads(stage: &mut Stage<Held>) -> u64 {
    // What is built for the first time is measured, and made up for in the next frames.
    for _ in 0..4 {
        stage.settle();
    }
    let before = touched();
    stage.settle();
    touched().saturating_sub(before)
}

/// A turn of the wheel that goes far beyond an end shows what is there with its own frame: no other
/// one follows it.
#[test]
fn a_wheel_far_beyond_an_end_shows_what_is_there() {
    covers!(UI: "UX-110");
    let mut stage = editor(1_000);
    for (way, end) in [(-1.0, "field000999"), (1.0, "last")] {
        let mut turn = |by: f32| stage.wheel((350.0, 250.0), (0.0, by));
        turn(way * 1_000_000.0);
        turn(way * 1_000_000.0);
        // The heights of what is built there are known now.
        turn(way * -2_000.0);
        turn(way * 1_000_000.0);
        let at_once = names(&mut stage);
        stage.settle();
        assert_eq!(at_once, names(&mut stage), "beyond {end}");
        let is_there = at_once.iter().any(|name| name.ends_with(end));
        assert!(is_there && at_once.len() > 10, "{end}: {at_once:?}");
    }
}

/// When very much goes while the end is in view, the first frame shows what is left, and not the
/// room where the rest was.
#[test]
fn what_is_left_is_shown_with_the_frame_in_which_the_rest_goes() {
    covers!(UI: "UX-110");
    let mut stage = editor(1_000);
    for _ in 0..3 {
        stage.wheel((350.0, 250.0), (0.0, -1_000_000.0));
        stage.settle();
    }
    // Nothing is notified, so that the change is drawn once and not twice.
    let frames = stage.drawn();
    stage.change(|held, _, _| {
        let short = Draft::Array(vec![Draft::Null; 30]);
        held.drafts.borrow_mut().change(Op::Replace(vec![2], short));
    });
    assert_eq!(stage.drawn().saturating_sub(frames), 1);
    let at_once = names(&mut stage);
    stage.settle();
    assert_eq!(at_once, names(&mut stage));
    assert!(at_once.len() > 10, "{at_once:?}");
}

/// Two types that are looked at one after the other for the same value are each said as they are.
#[test]
fn another_type_that_is_looked_at_is_said_at_once() {
    covers!(UI: "FS-085");
    let mut stage = editor(3);
    let mut look = |kind: Kind| {
        stage.change(|held, _, cx| {
            let changing = Changing {
                at: vec![0],
                kind: Some(kind),
                loss_confirmed: false,
            };
            let op = Op::Changing(Some(changing));
            held.drafts.borrow_mut().change(op);
            cx.notify();
        });
        let tree = stage.tree();
        let said = tree.all("Group").map(|row| row.name.clone());
        said.filter(|name| name.starts_with("Change "))
            .collect::<Vec<_>>()
    };
    assert_eq!(look(Kind::String), ["Change last to String"]);
    assert_eq!(look(Kind::Double), ["Change last to Double"]);
}

/// A row that got higher while no row came or went keeps its height once it is scrolled out of
/// view: the others go exactly as far as the wheel.
#[test]
fn rows_that_got_higher_keep_their_height_out_of_view() {
    covers!(UI: "UX-110");
    let mut stage = editor(200);
    let height = |stage: &mut Stage<Held>| {
        let node = stage.node("Group", "list");
        node.height()
    };
    let before = height(&mut stage);
    // The first two fields have one name, which is said at both.
    stage.change(|held, _, cx| {
        held.drafts.borrow_mut().set_name(&[0], "list".to_owned());
        cx.notify();
    });
    stage.settle();
    let tops = |stage: &mut Stage<Held>| -> HashMap<String, f32> {
        let tree = stage.tree();
        let rows = tree
            .all("Group")
            .filter(|row| row.name.starts_with("list["));
        rows.filter_map(|row| Some((row.name.clone(), row.bounds?[1])))
            .collect()
    };
    let after = stage
        .tree()
        .all("Group")
        .map(Node::height)
        .fold(0.0, f32::max);
    assert!(after > before + 10.0, "{after} is higher than {before}");
    let mut last = tops(&mut stage);
    for _ in 0..12 {
        stage.wheel((350.0, 250.0), (0.0, -100.0));
        stage.settle();
        let now = tops(&mut stage);
        let mut compared = 0_usize;
        for (name, top) in &now {
            if let Some(last) = last.get(name) {
                compared = compared.saturating_add(1);
                assert!((last - top - 100.0).abs() < 1.0, "{name}: {last}, {top}");
            }
        }
        assert!(compared > 5);
        last = now;
    }
}

/// A frame of a document with very many values costs what is in view: at the start, far down, in
/// a map, with all of it folded, with a change of type looked at, and with a fault.
#[test]
fn a_frame_of_the_fields_reads_what_is_in_view() {
    covers!(UI: "UX-110");
    let frames = |count: usize| {
        let mut stage = editor(count);
        let mut read = vec![("at the start", reads(&mut stage))];
        let at = (350.0, 250.0);
        let row = 40.0;
        stage.wheel(at, (0.0, -row * count as f32 * 0.5));
        assert!(
            stage.tree().find("Group", "list").is_none(),
            "it is scrolled away"
        );
        read.push(("in the list", reads(&mut stage)));
        stage.wheel(at, (0.0, -row * count as f32));
        read.push(("in the map", reads(&mut stage)));
        stage.wheel(at, (0.0, row * 10.0 * count as f32));
        for field in ["list", "many"] {
            stage.click_on("Button", &format!("Fold {field}"));
        }
        read.push(("folded", reads(&mut stage)));
        let look = |stage: &mut Stage<Held>, op: Op| {
            stage.change(|held, _, cx| {
                held.drafts.borrow_mut().change(op);
                cx.notify();
            });
        };
        let changing = Changing {
            at: vec![1],
            kind: Some(Kind::Null),
            loss_confirmed: false,
        };
        look(&mut stage, Op::Changing(Some(changing)));
        stage.settle();
        assert!(stage.tree().find("Group", "Change list to Null").is_some());
        read.push(("a change of type", reads(&mut stage)));
        look(&mut stage, Op::Changing(None));
        // The second field has the name of the first, which is said at both.
        stage.change(|held, _, cx| {
            held.drafts.borrow_mut().set_name(&[2], "list".to_owned());
            cx.notify();
        });
        stage.settle();
        let marked = "Another field has this name. Nothing is saved while both have it.";
        assert_eq!(
            stage
                .tree()
                .all("Label")
                .filter(|it| it.name == marked)
                .count(),
            2
        );
        read.push(("two of a name", reads(&mut stage)));
        read
    };
    assert_eq!(frames(4_000), frames(1_000));
}
