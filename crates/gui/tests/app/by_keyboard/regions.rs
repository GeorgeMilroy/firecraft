//! What lies around the workspace: the regions, the zoom, the meter and the views of the whole
//! application.

use serde_json::json;

use super::*;
use crate::firestore::DEFAULT;

#[test]
fn what_lies_around_the_workspace() {
    covers!(UI: "PRD-010", "UX-121", "UX-306", "PRD-051", "PRD-055", "SEC-032");
    let rig = stocked();
    rig.network.firestore(|firestore| {
        let link = json!({"page": {"stringValue": "https://example.com/a"}});
        firestore.put(DEFAULT, "links/one", link);
    });
    let mut walk = Walk::begin(&rig, "regions");
    let w = &mut walk;
    w.opens("Shop, live");
    let hidden = gone("Navigation", "Navigator");
    w.does("Action::ToggleNavigator", press("secondary-b"), hidden);
    w.press("secondary-b");
    let databases = there("TreeItem", "(default)");
    w.does("Reading::Browse", button("Open Firestore"), databases);
    let service = |w: &mut Walk| {
        w.item("Firestore");
        w.press("left");
    };
    w.does(
        "Reading::ToggleService",
        service,
        gone("TreeItem", "(default)"),
    );
    w.press("right");
    w.item("(default)");
    w.press("enter");
    w.item("links");
    w.press("enter");
    let details = there("Splitter", "Width of the details");
    w.does("Action::ToggleInspector", press("secondary-i"), details);
    let in_area = |role: &'static str, name: &'static str| {
        move |w: &mut Walk| {
            let tree = w.stage.tree();
            let area = tree
                .nodes
                .iter()
                .find(|it| it.role == role && it.name == name);
            let owner = tree.focus_owner();
            area.zip(owner)
                .is_some_and(|(area, owner)| tree.is_inside(owner, area))
        }
    };
    let [bar, details] = [
        in_area("ContentInfo", "Status bar"),
        in_area("Group", "Inspector"),
    ];
    if details(w) {
        w.press("f6");
    }
    while !bar(w) {
        w.press("f6");
    }
    w.does("Action::PreviousArea", press("shift-f6"), details);
    w.does("Action::NextArea", press("f6"), bar);
    let meter = "2 reads from the database (default)";
    w.does(
        "Reading::ResetMeter",
        menu(meter, "Count from zero again"),
        |w| {
            w.has(
                "Button",
                "0 reads from the database (default) in this session",
            )
        },
    );
    w.does(
        "Action::HideMeter",
        menu("0 reads from the database (default)", "Hide this count"),
        gone(
            "Button",
            "0 reads from the database (default) in this session",
        ),
    );
    w.row("one");
    w.press("right");
    w.asks(
        "Action::OpenLink",
        |w| w.menu("shift-f10", "Open the web address…"),
        button("Open in the browser"),
        |w| w.rig.opener.opened().len() == 1,
    );
    let size = |w: &mut Walk| -> f32 {
        let button = w.stage.node("Button", "Home").bounds;
        button.map_or(0.0, |it| it[3] - it[1])
    };
    let normal = size(w);
    let larger = move |w: &mut Walk| size(w) > normal;
    w.does("Action::ZoomIn", press("secondary-="), larger);
    let smaller = move |w: &mut Walk| size(w) < normal;
    w.press("secondary-0");
    w.does("Action::ZoomOut", press("secondary--"), smaller);
    let as_before = move |w: &mut Walk| (size(w) - normal).abs() < 0.1;
    w.does("Action::ZoomReset", press("secondary-0"), as_before);
    w.does(
        "Action::OpenUsage",
        palette("Usage history"),
        there("Grid", "Usage history"),
    );
    w.does(
        "Action::OpenActivity",
        palette("Activity"),
        told_of("Nothing was changed"),
    );
    walk.end();
}
