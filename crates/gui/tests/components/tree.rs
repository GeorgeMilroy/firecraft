//! A tree that is scrolled, by itself.

use firecraft_gui::components::scroll::ScrollArea;
use firecraft_gui::components::tree::{Node, Section, Tree};
use firecraft_gui::icons::Icon;
use firecraft_gui::keys;
use firecraft_testkit::covers;
use firecraft_testkit::gui::{Setup, Stage};
use gpui::prelude::*;
use gpui::{Context, ScrollHandle, Window, div};

struct Held {
    scroll: ScrollHandle,
    /// How many items each section has.
    counts: Vec<usize>,
}

impl Render for Held {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let sections: Vec<Section> = self
            .counts
            .iter()
            .enumerate()
            .map(|(place, count)| Section {
                label: format!("Section {place}").into(),
                nodes: (0..*count)
                    .map(|item| {
                        let name = format!("{place}-{item}");
                        Node::new(name.clone(), name, Icon::Braces)
                    })
                    .collect(),
            })
            .collect();
        let tree = Tree::new("tree", "Items", sections).scrolled_by(self.scroll.clone());
        let names = ["Items".into(), "Items, across".into()];
        let area = ScrollArea::new("area", names, tree).handle(self.scroll.clone());
        keys::root(div().size_full().flex().flex_col().child(area))
    }
}

/// When most items go while the end is in view, the first frame shows those that are left, also
/// where they went from the section above.
#[test]
fn the_items_that_are_left_are_shown_with_the_frame_in_which_the_others_go() {
    covers!(UI: "UX-128");
    let shown = |stage: &mut Stage<Held>| -> Vec<String> {
        let tree = stage.tree();
        tree.all("TreeItem").map(|item| item.name.clone()).collect()
    };
    let mut wrong = Vec::new();
    for (before, after) in [
        (vec![400], vec![60]),
        (vec![400, 60], vec![5, 60]),
        (vec![60, 400], vec![60, 5]),
        // A section goes as a whole, with its label.
        (vec![60, 400], vec![60]),
        (vec![400, 60], vec![60]),
        (vec![60, 400, 60], vec![60, 60]),
        // One gets shorter and the other longer.
        (vec![400, 60], vec![5, 300]),
        (vec![100, 400], vec![600, 60]),
    ] {
        let mut stage = Setup::new(300.0, 500.0).mount(|_, _| Held {
            scroll: ScrollHandle::new(),
            counts: before.clone(),
        });
        for _ in 0..2 {
            stage.wheel((150.0, 250.0), (0.0, -1_000_000.0));
            stage.settle();
        }
        // Nothing is notified, so that the change is drawn once and not twice.
        let frames = stage.drawn();
        stage.change(|held, _, _| held.counts.clone_from(&after));
        assert_eq!(stage.drawn().saturating_sub(frames), 1);
        let at_once = shown(&mut stage);
        stage.settle();
        let then = shown(&mut stage);
        assert!(then.len() > 10, "{before:?} to {after:?}: {then:?}");
        if at_once != then {
            wrong.push((before, after, at_once.len(), then.len()));
        }
    }
    assert!(wrong.is_empty(), "from, to, items at once, then: {wrong:?}");
}

/// The item with the focus is built wherever it is, also in the frame in which most others go.
#[test]
fn the_item_with_the_focus_stays_while_others_go() {
    covers!(UI: "UX-128");
    let mut stage = Setup::new(300.0, 500.0).mount(|_, _| Held {
        scroll: ScrollHandle::new(),
        counts: vec![60, 400],
    });
    stage.press("tab down down");
    let focused = |stage: &mut Stage<Held>| stage.tree().focused().map(|item| item.name.clone());
    assert_eq!(focused(&mut stage).as_deref(), Some("0-2"));
    for _ in 0..2 {
        stage.wheel((150.0, 250.0), (0.0, -1_000_000.0));
        stage.settle();
    }
    assert_eq!(focused(&mut stage).as_deref(), Some("0-2"));
    for counts in [vec![60, 60], vec![60]] {
        let frames = stage.drawn();
        stage.change(|held, _, _| held.counts.clone_from(&counts));
        assert_eq!(stage.drawn().saturating_sub(frames), 1);
        assert_eq!(focused(&mut stage).as_deref(), Some("0-2"), "{counts:?}");
        let tree = stage.tree();
        let far = tree.find("TreeItem", "0-30");
        assert!(far.is_none(), "only what is in view is built beside it");
    }
}
