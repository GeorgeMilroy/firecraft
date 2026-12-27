//! The usage history: what FireCraft counted, by day, database, source and path, and the counts
//! of the meter it is reached from.

use std::time::Duration;

use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;

use crate::editing::has;
use crate::firestore::{DEFAULT, collection, says, stocked};
use crate::pictures::{first, pictures};
use crate::querying::choose;
use crate::rig::{Rig, window};
use crate::shell::{is_sound, is_walked, windows};

fn open(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.click(stage, "Button", "Menu");
    rig.click(stage, "MenuItem", "Usage history");
}

/// The cells of the table, from its first row on.
fn cells(stage: &mut Stage<AppView>) -> Vec<String> {
    let tree = stage.tree();
    tree.all("GridCell").map(|cell| cell.name.clone()).collect()
}

/// Two days on which documents were read: three days ago those of a project, and today those of
/// the same project, of a database of the Enterprise edition and of an emulator.
pub fn counted() -> (Rig, Stage<AppView>) {
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    rig.clock.advance(Duration::from_secs(60));
    rig.settle(&mut stage);
    rig.clock.advance(Duration::from_secs(3 * 24 * 3600));
    rig.settle(&mut stage);
    rig.click(&mut stage, "TreeItem", "teams");
    rig.click(&mut stage, "TreeItem", "reports");
    rig.click(&mut stage, "Button", "Home");
    rig.open_project(&mut stage, "On this machine");
    rig.click(&mut stage, "Button", "Open Firestore");
    rig.click(&mut stage, "TreeItem", DEFAULT);
    rig.adapt(&mut stage, first());
    rig.network.forget_sent();
    (rig, stage)
}

#[test]
fn the_history_is_shown_by_day_database_source_and_path_and_asks_google_nothing() {
    covers!(UI: "PRD-051", "PRD-052", "FS-144");
    let (rig, mut stage) = counted();
    open(&rig, &mut stage);
    assert!(has(&mut stage, "Grid", "Usage history"));
    let days = cells(&mut stage);
    let day = |at: usize| days.iter().filter(|it| it.starts_with("20")).nth(at);
    // Today has a line of its own for what the emulator answered.
    assert_eq!(day(0), day(1), "{days:?}");
    assert_ne!(day(1), day(2));
    assert!(days.contains(&"Emulator, not billed".to_owned()));
    assert!(says(&mut stage, "Emulator requests, not billed: 1 read."));

    rig.click(&mut stage, "RadioButton", "Databases");
    for name in ["Shop, live", "On this machine", "reports", DEFAULT] {
        assert!(has(&mut stage, "GridCell", name), "{name}");
    }
    rig.click(&mut stage, "RadioButton", "Sources");
    assert!(has(&mut stage, "GridCell", "Interface or command line"));
    rig.click(&mut stage, "RadioButton", "Paths");
    for name in ["users", "teams", "The database itself"] {
        assert!(has(&mut stage, "GridCell", name), "{name}");
    }
    choose(&rig, &mut stage, "Period", "Today");
    assert!(!has(&mut stage, "GridCell", "users"));
    assert!(has(&mut stage, "GridCell", "teams"));
    choose(&rig, &mut stage, "Connection", "On this machine");
    assert!(!has(&mut stage, "GridCell", "teams"));
    choose(&rig, &mut stage, "Period", "Yesterday");
    assert!(says(&mut stage, "Nothing was counted in this time"));
    let sent = rig.network.sent();
    assert!(sent.is_empty(), "{sent:?}");
}

#[test]
fn a_day_is_opened_by_its_paths_and_every_day_comes_back() {
    covers!(UI: "PRD-051", "PRD-052");
    let (rig, mut stage) = counted();
    open(&rig, &mut stage);
    let days = cells(&mut stage);
    let mut days = days.iter().filter(|it| it.starts_with("20"));
    let old = days.nth(4).unwrap().clone();
    let cell = stage.tree().get("GridCell", &old).clone();
    stage.click(&cell);
    rig.settle(&mut stage);
    rig.press(&mut stage, "enter");
    rig.settle(&mut stage);
    assert!(has(&mut stage, "GridCell", "users"));
    assert!(!has(&mut stage, "GridCell", "teams"));
    // By days, the day that was chosen is the only line, as the total is of that day alone.
    rig.click(&mut stage, "RadioButton", "Days");
    let shown = cells(&mut stage);
    let shown: Vec<_> = shown.iter().filter(|it| it.starts_with("20")).collect();
    assert_eq!(shown, [&old]);
    assert!(says(&mut stage, "8 reads."));
    rig.click(&mut stage, "RadioButton", "Paths");
    choose(&rig, &mut stage, "Day", "Every day");
    assert!(has(&mut stage, "GridCell", "teams"));
}

#[test]
fn an_enterprise_database_is_marked_and_nothing_is_called_google_s() {
    covers!(UI: "FS-140", "PRD-053");
    let (rig, mut stage) = counted();
    open(&rig, &mut stage);
    assert!(says(&mut stage, "They are not Google's figures"));
    // The day on which only the other database was read is exact, whatever today's counts are.
    let days = cells(&mut stage);
    let of = |said: &str| days.iter().filter(|it| *it == said).count();
    assert_eq!((of("8"), of("about 8")), (1, 0), "{days:?}");
    assert!(days.iter().any(|it| it.starts_with("about ")), "{days:?}");
    rig.click(&mut stage, "RadioButton", "Databases");
    assert!(has(&mut stage, "GridCell", "about 1"), "the reports");
    assert!(says(&mut stage, "in read and write units"));
    rig.click(&mut stage, "Button", "What is counted");
    for said in ["Firebase console", "last minute", "Reads: Each document"] {
        assert!(says(&mut stage, said), "{said}");
    }
    // It stays said whose counts these are.
    assert!(says(&mut stage, "They are not Google's figures"));
    rig.click(&mut stage, "Button", "What is counted");
    assert!(has(&mut stage, "Grid", "Usage history"));
}

#[test]
fn the_history_is_cleared_only_after_its_confirmation_and_says_how_long_it_is_kept() {
    covers!(UI: "PRD-051");
    let (rig, mut stage) = counted();
    open(&rig, &mut stage);
    rig.click(&mut stage, "Button", "Clear…");
    rig.press(&mut stage, "escape");
    assert!(!says(&mut stage, "Nothing was counted in this time"));
    rig.set("retention.usage_history_days", 7);
    choose(&rig, &mut stage, "Period", "Last 30 days");
    assert!(says(&mut stage, "The history keeps 7 days."));
    rig.click(&mut stage, "Button", "Clear…");
    rig.confirm(&mut stage);
    assert!(says(&mut stage, "Nothing was counted in this time"));
}

#[test]
fn it_is_reached_from_the_menu_and_the_palette_in_every_window() {
    covers!(UI: "PRD-055", "UX-121");
    for setup in [first(), window(360.0, 760.0)] {
        let rig = stocked();
        let mut stage = rig.mount(setup);
        open(&rig, &mut stage);
        assert!(says(&mut stage, "They are not Google's figures"));
        rig.click(&mut stage, "Button", "Home");
        rig.press(&mut stage, "ctrl-k");
        stage.enter("usage history");
        rig.settle(&mut stage);
        rig.press(&mut stage, "enter");
        assert!(says(&mut stage, "They are not Google's figures"));
    }
}

#[test]
fn the_meter_leads_to_the_history_and_is_hidden_until_settings_show_it_again() {
    covers!(UI: "PRD-055");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    let meter = |stage: &mut Stage<AppView>| {
        let tree = stage.tree();
        let shown = tree
            .all("Button")
            .find(|it| it.name.contains("from the database"));
        shown.cloned()
    };
    let shown = meter(&mut stage).unwrap();
    stage.click(&shown);
    rig.settle(&mut stage);
    rig.click(&mut stage, "MenuItem", "Hide this count");
    assert!(meter(&mut stage).is_none());
    assert_eq!(rig.setting("interface.cost_meter"), false);
    // It is counted all the same.
    open(&rig, &mut stage);
    assert!(says(&mut stage, "8 reads."));
    rig.set("interface.cost_meter", true);
    rig.settle(&mut stage);
    rig.click(&mut stage, "Button", "Home");
    rig.open_project(&mut stage, "Shop, live");
    let shown = meter(&mut stage).unwrap();
    stage.click(&shown);
    rig.settle(&mut stage);
    rig.click(&mut stage, "MenuItem", "Usage history");
    assert!(has(&mut stage, "Grid", "Usage history"));
}

#[test]
fn the_usage_history_speaks_and_is_walked_in_every_window() {
    covers!(UI: "UX-044", "UX-121");
    let (rig, mut stage) = counted();
    open(&rig, &mut stage);
    for explained in [false, true] {
        if explained {
            rig.adapt(&mut stage, first());
            rig.click(&mut stage, "Button", "What is counted");
        }
        for setup in windows(&[Pointer::Fine, Pointer::Coarse]) {
            rig.adapt(&mut stage, setup);
            is_sound("usage", setup, &mut stage);
        }
        for setup in windows(&[Pointer::Fine]) {
            rig.adapt(&mut stage, setup);
            is_walked("usage", setup.width, &mut stage);
        }
    }
}

#[test]
fn pictures_of_the_usage_history() {
    covers!(UI: "UX-046");
    let (rig, mut stage) = counted();
    open(&rig, &mut stage);
    pictures(&rig, &mut stage, "usage", false);
    rig.adapt(&mut stage, first());
    rig.click(&mut stage, "RadioButton", "Paths");
    pictures(&rig, &mut stage, "usage-paths", false);
    rig.adapt(&mut stage, first());
    rig.click(&mut stage, "Button", "What is counted");
    pictures(&rig, &mut stage, "usage-explained", true);
}
