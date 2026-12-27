//! The usage history.

use super::*;
use crate::activity::creates;
use crate::usage::counted;

#[test]
fn the_usage_history() {
    covers!(UI: "PRD-010", "UX-121", "PRD-051", "PRD-052");
    let (rig, stage) = counted();
    let mut walk = Walk::over(&rig, stage, "usage");
    let w = &mut walk;
    w.palette("Usage history");
    // By days, the newest is the first.
    let open = |w: &mut Walk| {
        w.tab_to("GridCell", "");
        w.press("enter");
    };
    let users = there("GridCell", "users");
    w.does("UsageDeed::OpenDay", open, there("GridCell", "teams"));
    w.does("UsageDeed::Day", pick("Day", "Every day"), &users);
    w.does("UsageDeed::Period", pick("Period", "Today"), |w| !users(w));
    w.pick("Period", "Last 7 days");
    let local = pick("Connection", "On this machine");
    w.does("UsageDeed::Connection", local, gone("GridCell", "teams"));
    let by = |w: &mut Walk| {
        w.tab_to("RadioButton", "Paths");
        w.press("left");
    };
    w.does("UsageDeed::By", by, gone("ColumnHeader", "Path"));
    let explained = told_of("Firebase console");
    w.does("UsageDeed::Explain", button("What is counted"), explained);
    w.button("What is counted");
    // What was counted meanwhile is there once they are read again.
    w.pick("Connection", "All connections");
    creates(&rig, "gita", serde_json::json!({}));
    let read = button("Read the counts again");
    w.does("UsageDeed::ReadAgain", read, told_of("1 write"));
    walk.end();
}
