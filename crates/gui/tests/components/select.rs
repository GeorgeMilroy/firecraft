use firecraft_gui::components::Use;
use firecraft_gui::components::select::{Choice, Chosen, Select};
use firecraft_gui::keys;
use firecraft_testkit::gui::{Setup, Stage};
use gpui::prelude::*;
use gpui::{Context, Entity, Subscription, Window, div};

pub struct Form {
    select: Entity<Select>,
    chosen: Vec<usize>,
    _events: Subscription,
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        keys::root(div().p_4().w_full().child(self.select.clone()))
    }
}

fn stage() -> Stage<Form> {
    Setup::new(360.0, 400.0).mount(|_, cx| {
        let mut options: Vec<Choice> = ["Iowa", "Belgium", "Finland"].map(Choice::new).into();
        options.push(Choice::new("Tokyo").disabled("Not offered."));
        options.extend((0..20).map(|at| Choice::new(format!("Zone {at}"))));
        let select = cx.new(|cx| Select::new("Location", options, Some(1), cx));
        let events = cx.subscribe(&select, |form: &mut Form, _, Chosen(at), _| {
            form.chosen.push(*at)
        });
        Form {
            select,
            chosen: Vec::new(),
            _events: events,
        }
    })
}

fn chosen(stage: &mut Stage<Form>) -> Vec<usize> {
    stage.change(|form, _, _| std::mem::take(&mut form.chosen))
}

fn now(stage: &mut Stage<Form>) -> String {
    stage
        .tree()
        .focused()
        .map(|node| node.name.clone())
        .unwrap_or_default()
}

#[test]
fn the_keys_open_it_and_choose() {
    let mut stage = stage();
    stage.press("tab");
    let node = stage.node("ComboBox", "Location");
    assert_eq!(
        (node.value.as_str(), node.expanded, node.popup),
        ("Belgium", Some(false), true)
    );
    stage.press("enter");
    assert_eq!(now(&mut stage), "Belgium");
    let tree = stage.tree();
    assert_eq!(tree.problems(), Vec::<String>::new());
    assert_eq!(tree.get("ListBoxOption", "Belgium").selected, Some(true));
    assert_eq!(tree.get("ListBoxOption", "Belgium").set_size, Some(24));
    stage.press("down down enter");
    assert!(
        chosen(&mut stage).is_empty(),
        "a disabled option is not chosen"
    );
    assert_eq!(now(&mut stage), "Tokyo");
    stage.press("home up enter");
    assert_eq!(chosen(&mut stage), [0]);
    assert_eq!(now(&mut stage), "Location");
    assert_eq!(stage.node("ComboBox", "Location").value, "Iowa");
    stage.press("f space end escape");
    assert_eq!(chosen(&mut stage), Vec::<usize>::new());
    stage.press("f enter");
    assert_eq!(chosen(&mut stage), [2]);
}

#[test]
fn the_pointer_opens_it_and_the_list_scrolls() {
    let mut stage = stage();
    stage.click_on("ComboBox", "Location");
    let far = stage.node("ListBoxOption", "Zone 19");
    let list = stage.node("ListBox", "Location");
    assert!(far.bounds.unwrap()[3] > list.bounds.unwrap()[3]);
    stage.scroll(list.middle(), (0.0, -2_000.0));
    stage.click_on("ListBoxOption", "Zone 19");
    assert_eq!(chosen(&mut stage), [23]);
    stage.click_on("ComboBox", "Location");
    stage.click_at((350.0, 390.0));
    assert!(stage.tree().all("ListBox").next().is_none());
    stage.change(|form, _, cx| {
        form.select.update(cx, |select, cx| {
            select.set_usable(Use::Disabled("No.".into()), cx)
        });
    });
    stage.click_on("ComboBox", "Location");
    stage.press("enter down f");
    assert!(stage.tree().all("ListBox").next().is_none());
    assert_eq!(stage.node("ComboBox", "Location").description, "No.");
}
