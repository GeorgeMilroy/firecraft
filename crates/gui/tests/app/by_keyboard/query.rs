//! A query: writing it, running it, its totals and its file.

use firecraft_ports::fakes::{FakeFileSink, FakeFileSource};
use firecraft_testkit::documents::Mood;

use super::*;

const TEAMS: &str = r#"{"firecraft":"query","formatVersion":1,"parent":"","structuredQuery":{"from":[{"collectionId":"teams"}]}}"#;

#[test]
fn a_query_is_written_and_run() {
    covers!(UI: "PRD-010", "UX-121", "FS-051");
    let rig = stocked();
    let mut walk = Walk::begin(&rig, "query");
    let w = &mut walk;
    w.collection("users");
    w.button("Filter loaded rows");
    w.button("Add condition");
    w.types("age");
    w.pick("Operator", ">");
    w.pick("Type", "Integer");
    w.tab_to("TextInput", "Value");
    w.types("40");
    w.does(
        "Reading::RunFilter",
        button("Run on server"),
        status("3 documents"),
    );
    w.row("berto");
    let falling = |w: &mut Walk| {
        w.press("up");
        w.goes_to("right", "ColumnHeader", "age");
        w.menu("shift-f10", "Sort on the server");
        w.goes_to("down", "MenuItem", "Falling");
        w.press("enter");
    };
    let first = |w: &mut Walk| {
        let tree = w.stage.tree();
        let ids = ["berto", "dana", "fumiko"];
        let mut cells = tree.all("GridCell");
        let first = cells.find(|it| ids.contains(&it.name.as_str()));
        first.map(|it| it.name.clone())
    };
    let before = first(w);
    w.does("Reading::SortOnServer", falling, move |w| {
        first(w) != before
    });
    w.tab_to("TextInput", "Limit");
    w.types("2");
    w.does("Reading::Run", button("Run"), status("2 documents"));
    totals(w);
    let runs = |w: &mut Walk| {
        w.tab_to("RadioButton", "Builder");
        w.press("right");
        w.press("right");
    };
    w.does("Reading::ShowRuns", runs, there("Group", "Query history"));
    files(w);
    walk.end();
}

fn totals(w: &mut Walk) {
    w.button("Add total");
    let shown = there("Group", "Totals");
    let calculate = button("Calculate");
    w.does("Reading::Calculate", &calculate, &shown);
    w.button("Hide the totals");
    w.rig.network.gate.hold();
    calculate(w);
    let stop = button("Stop calculating");
    w.does("Reading::StopCalculating", stop, |w| !shown(w));
    w.rig.network.gate.release();
    w.rig
        .network
        .firestore(|firestore| firestore.mood = Mood::Refuses);
    calculate(w);
    w.rig
        .network
        .firestore(|firestore| firestore.mood = Mood::Answers);
    w.does(
        "Reading::CalculateAgain",
        button("Try again"),
        status("Count"),
    );
}

fn files(w: &mut Walk) {
    let menu = |entry| menu("Actions for the query", entry);
    w.press("left");
    let (sink, saved) = FakeFileSink::new();
    w.rig.picker.choose_save(Some(sink));
    w.does(
        "Reading::SaveFile",
        menu("Save the query to a file…"),
        move |_| saved.get().is_some(),
    );
    w.tab_to("MultilineTextInput", "Query as JSON");
    w.types(TEAMS);
    w.press("escape");
    let teams = there("Heading", "teams");
    w.does("Reading::RunThere", button("Run in its own tab"), &teams);
    w.press("secondary-w");
    let file = FakeFileSource::new("teams.json", TEAMS.as_bytes().to_vec());
    w.rig.picker.choose_files(vec![file]);
    w.does(
        "Reading::OpenFile",
        menu("Open a query from a file…"),
        teams,
    );
}
