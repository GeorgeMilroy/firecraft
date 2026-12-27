//! The tabs, the panes and what a tab shows.

use super::*;

impl Walk<'_> {
    fn tabs(&mut self) -> Vec<Node> {
        self.stage.tree().all("Tab").cloned().collect()
    }

    fn names(&mut self) -> Vec<String> {
        self.tabs().into_iter().map(|tab| tab.name).collect()
    }

    /// The place of the tab in front, among all.
    fn in_front(&mut self) -> Option<usize> {
        let mut tabs = self.tabs().into_iter();
        tabs.position(|tab| tab.selected == Some(true))
    }

    fn is_in_use(&mut self, pane: &str) -> bool {
        let tree = self.stage.tree();
        let pane = tree.find("Group", pane);
        pane.is_some_and(|it| it.description.contains("in use"))
    }
}

#[test]
fn the_tabs_and_the_panes() {
    covers!(UI: "UX-121", "UX-021", "UX-310");
    let rig = stocked();
    let mut walk = Walk::begin(&rig, "tabs");
    let w = &mut walk;
    w.tab_to("Button", "Shop, live, project ");
    w.press("enter");
    // The overview names no database, so that is asked for. The connection that the tab goes to
    // later does not have this one.
    w.does(
        "Action::NewTab",
        |w| w.press("secondary-t"),
        |w| w.has("Dialog", "Databases"),
    );
    w.does(
        "Action::NewTabAt",
        |w| w.button("reports, "),
        |w| w.tabs().len() == 2,
    );
    w.types("users");
    w.press("enter");
    let palette = |title: &'static str| move |w: &mut Walk| w.palette(title);
    w.does("Action::DuplicateTab", palette("Duplicate tab"), |w| {
        w.tabs().len() == 3
    });
    w.asks(
        "Action::RenameTab",
        palette("Rename tab…"),
        |w| {
            w.types("Mine");
            w.press("enter");
        },
        |w| w.names().iter().any(|it| it.starts_with("Mine")),
    );
    w.does(
        "Action::UseAutomaticTitle",
        palette("Use the automatic title"),
        |w| w.names().iter().all(|it| !it.starts_with("Mine")),
    );
    pinned(w);
    in_order(w);
    asked(w);
    panes(w);
    closed(w);
    walk.end();
}

/// From the menu of the tab, which says why the others cannot be chosen.
fn pinned(w: &mut Walk) {
    let is_pinned = |w: &mut Walk| {
        let tabs = w.tabs();
        tabs.iter().any(|tab| tab.description.contains("pinned"))
    };
    let menu = |entry: &'static str| {
        move |w: &mut Walk| {
            w.tab_to("Tab", "users");
            w.menu("shift-f10", entry);
        }
    };
    w.does("Action::PinTab", menu("Pin tab"), is_pinned);
    w.does("Action::UnpinTab", menu("Unpin tab"), |w| !is_pinned(w));
}

/// The tab in front is the first of three.
fn in_order(w: &mut Walk) {
    let at = |place: usize| move |w: &mut Walk| w.in_front() == Some(place);
    let press = |keys: &'static str| move |w: &mut Walk| w.press(keys);
    let palette = |title: &'static str| move |w: &mut Walk| w.palette(title);
    w.does("Action::MoveTabRight", palette("Move tab right"), at(1));
    w.does("Action::MoveTabLeft", palette("Move tab left"), at(0));
    w.does("Action::NextTab", press("ctrl-tab"), at(1));
    w.does("Action::PreviousTab", press("ctrl-shift-tab"), at(0));
    w.does("Action::GoToTab", press("secondary-2"), at(1));
    w.does("Action::GoToLastTab", press("secondary-9"), at(2));
    w.does(
        "Action::ShowTab",
        |w| {
            w.tab_to("Tab", "");
            w.press("home");
            w.press("enter");
        },
        at(0),
    );
}

/// What is asked of a tab, which is not loaded.
fn asked(w: &mut Walk) {
    let palette = |title: &'static str| move |w: &mut Walk| w.palette(title);
    w.asks(
        "Action::AskPageSize",
        palette("Page size…"),
        |w| {
            w.types("12");
            w.button("Set the page size");
        },
        |w| w.says("up to 12 documents"),
    );
    w.asks(
        "Action::ChangeConnection",
        palette("Change connection…"),
        |_| (),
        |w| dialog(&w.stage.tree()).is_some(),
    );
    w.does(
        "Action::SetConnection",
        |w| w.button("On this machine"),
        |w| w.says("not known to have the database reports"),
    );
    w.does(
        "Action::SetDatabase",
        |w| w.button("(default)"),
        |w| !w.says("not known to have the database reports"),
    );
}

fn panes(w: &mut Walk) {
    let press = |keys: &'static str| move |w: &mut Walk| w.press(keys);
    let [one, two] = ["Pane 1 of 2", "Pane 2 of 2"];
    w.does("Action::Split", press("secondary-\\"), |w| w.is_in_use(two));
    let previous = press("secondary-alt-[");
    w.does("Action::PreviousPane", previous, |w| w.is_in_use(one));
    w.does("Action::NextPane", press("secondary-alt-]"), |w| {
        w.is_in_use(two)
    });
    // Tab leads there too, without a command of its own.
    w.does(
        "Action::ShowPane",
        |w| {
            for _ in 0..MOST_KEYS {
                if w.is_in_use(one) {
                    break;
                }
                w.stage.step("shift-tab");
                w.rig.settle(&mut w.stage);
            }
        },
        |w| w.is_in_use(one),
    );
    let there = |w: &mut Walk| {
        let tree = w.stage.tree();
        let pane = tree.find("Group", two);
        let inside = |pane: &Node| {
            tree.all("Tab")
                .filter(|it| tree.is_inside(it, pane))
                .count()
        };
        pane.map_or(0, inside)
    };
    let there = move |w: &mut Walk| there(w) == 2;
    // As the toolkit reports the key: the sign that it writes with Shift, and no Shift.
    let next = press("secondary-alt-}");
    w.does("Action::MoveTabToNextPane", next, there);
}

fn closed(w: &mut Walk) {
    let press = |keys: &'static str| move |w: &mut Walk| w.press(keys);
    let palette = |title: &'static str| move |w: &mut Walk| w.palette(title);
    let count = |count: usize| move |w: &mut Walk| w.tabs().len() == count;
    w.does("Action::CloseTab", press("secondary-w"), count(3));
    w.does("Action::ReopenTab", press("secondary-shift-t"), count(4));
    w.press("secondary-1");
    let right = palette("Close tabs to the right");
    w.does("Action::CloseTabsToTheRight", right, |w| w.tabs().len() < 4);
    w.palette("Duplicate tab");
    let left = w.tabs().len().saturating_sub(1);
    let others = palette("Close other tabs");
    w.does("Action::CloseOtherTabs", others, count(left));
}
