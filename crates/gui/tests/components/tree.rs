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
    for (before, after) in [
        (vec![400], vec![60]),
        (vec![400, 60], vec![5, 60]),
        (vec![60, 400], vec![60, 5]),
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
        assert_eq!(at_once, shown(&mut stage), "from {before:?} to {after:?}");
        assert!(at_once.len() > 10, "{before:?} to {after:?}: {at_once:?}");
    }
}
