//! The fields of a document while they are edited, by themselves.

use std::cell::RefCell;
use std::rc::Rc;

use firecraft_gui::components::fields::FieldsEditor;
use firecraft_gui::keys;
use firecraft_model::firestore::{DatabaseName, DocumentPath, Edition, Kind, Map, Value};
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use firecraft_ui_core::app::front::firestore::drafts::Drafts;
use firecraft_ui_core::data_views::editor_ops::{Changing, Op};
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
    let shown = |stage: &mut Stage<Held>| -> Vec<String> {
        let tree = stage.tree();
        tree.all("Group").map(|row| row.name.clone()).collect()
    };
    for (way, end) in [(-1.0, "field000999"), (1.0, "last")] {
        let mut turn = |by: f32| stage.wheel((350.0, 250.0), (0.0, by));
        turn(way * 1_000_000.0);
        turn(way * 1_000_000.0);
        // The heights of what is built there are known now.
        turn(way * -2_000.0);
        turn(way * 1_000_000.0);
        let at_once = shown(&mut stage);
        stage.settle();
        assert_eq!(at_once, shown(&mut stage), "beyond {end}");
        let is_there = at_once.iter().any(|name| name.ends_with(end));
        assert!(is_there && at_once.len() > 10, "{end}: {at_once:?}");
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
