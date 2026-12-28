//! What a frame and a key press cost in the panels (UX-214) with 3,000 documents in two of them,
//! however each shows them. The figures are printed, for an optimized build as `frame_time` says; no
//! time is held, which other work on the machine would disturb. Held is that no key press goes
//! through the documents, which a debug build counts, and that only those in view are drawn.

#![allow(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::print_stdout,
    reason = "the figures are the record of the test"
)]

use std::time::{Duration, Instant};

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;
use firecraft_ui_core::app::front::firestore::collection::PanelView;
use firecraft_ui_core::data_views::list::touched;
use gpui::{Modifiers, MouseButton};
use serde_json::{Value, json};

use crate::below::deep;
use crate::firestore::DEFAULT;
use crate::frame_time::figures;
use crate::panel_views::{shows, wide};
use crate::panels::{choose, panels};
use crate::rig::Rig;

const PAGES: usize = 3;
const PAGE: usize = 1_000;

fn fields(row: usize) -> Value {
    let field = |at: usize| {
        let value = if at.is_multiple_of(2) {
            json!({"stringValue": format!("v{}", (row * 7 + at) % 1_000)})
        } else {
            json!({"integerValue": (row * 31 + at).to_string()})
        };
        (format!("field{at:02}"), value)
    };
    (0..30).map(field).collect::<serde_json::Map<_, _>>().into()
}

fn stocked() -> Rig {
    let rig = deep();
    rig.set("behavior.firestore_page_size", PAGE);
    rig.set("safety.large_read_items", 1_000_000);
    rig.network.firestore(|firestore| {
        for row in 0..PAGE * PAGES {
            firestore.put(DEFAULT, &format!("users/row{row:06}"), fields(row));
            firestore.put(
                DEFAULT,
                &format!("users/ada/orders/row{row:06}"),
                fields(row),
            );
        }
    });
    rig
}

#[test]
fn a_key_press_in_a_panel_does_not_go_through_its_documents() {
    covers!(UI: "UX-110", "UX-214");
    let rig = stocked();
    let mut stage: Stage<AppView> = panels(&rig, wide());
    choose(&rig, &mut stage, "ada");
    choose(&rig, &mut stage, "orders");
    for name in ["users", "orders"] {
        for _ in 1..PAGES {
            rig.click(&mut stage, "Button", &format!("Load more: {name}"));
        }
    }
    for level in [2, 0] {
        for view in [
            PanelView::List,
            PanelView::Table,
            PanelView::Tree,
            PanelView::Json,
        ] {
            shows(&rig, &mut stage, level, view);
            let panel = ["users", "ada", "orders"][level];
            let tree = stage.tree();
            let group = tree
                .all("Group")
                .find(|it| it.name.ends_with(&format!(": {panel}")));
            let group = group.unwrap();
            let cell = tree.all("GridCell").find(|it| tree.is_inside(it, group));
            let [left, top, _, bottom] = cell.unwrap().bounds.unwrap();
            let at = (left + 12.0, f32::midpoint(top, bottom));
            stage.click_at(at);
            rig.settle(&mut stage);
            let mut keys = Vec::new();
            let mut frames = Vec::new();
            let before = touched();
            for _ in 0..60 {
                let start = Instant::now();
                stage.step("down");
                keys.push(start.elapsed());
            }
            let read = (touched() - before) / 60;
            for _ in 0..60 {
                let start = Instant::now();
                stage.wheel(at, (0.0, -960.0));
                frames.push(start.elapsed());
            }
            assert!(read < 1_000, "{level} {view:?}: {read}");
            let drawn = stage.tree().all("Row").count();
            assert!((1..200).contains(&drawn), "{level} {view:?}: {drawn}");
            println!("{level} {view:?}, {read} read by a key press");
            figures("  down", keys);
            figures("  scroll", frames);
        }
        shows(&rig, &mut stage, level, PanelView::List);
        let name = ["users", "ada", "orders"][level];
        let field = stage.node("SearchInput", &format!("Filter {name}"));
        stage.click(&field);
        let mut times: Vec<Duration> = Vec::new();
        for sign in ["r", "o", "w", "0", "0", "1"] {
            let start = Instant::now();
            stage.enter(sign);
            times.push(start.elapsed());
        }
        figures("  filter", times);
        rig.press(&mut stage, "secondary-a delete");
    }
    // Another document is chosen, and an edge is dragged with both panels in view.
    let names = ["berto", "ada"].iter().cycle().take(20);
    let mut times: Vec<Duration> = Vec::new();
    for name in names {
        let line = stage.tree().starting("GridCell", name);
        let start = Instant::now();
        stage.click(&line);
        times.push(start.elapsed());
    }
    figures("choose", times);
    let edge = stage.node("Splitter", "Width of the panel users").middle();
    stage.push(edge, MouseButton::Left, Modifiers::none(), 1);
    let mut times: Vec<Duration> = Vec::new();
    for step in 1..=60_u16 {
        let start = Instant::now();
        stage.pull((edge.0 + f32::from(step), edge.1));
        times.push(start.elapsed());
    }
    stage.release(edge, MouseButton::Left, Modifiers::none());
    figures("drag", times);
}
