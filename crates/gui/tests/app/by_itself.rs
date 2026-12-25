//! Automatic counts (FS-202): turned on in a connection's settings, and shown where the documents
//! are listed.

use std::time::Duration;

use firecraft_gui::app::AppView;
use firecraft_gui::theme::Pointer;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;

use crate::editing::has;
use crate::firestore::{DEFAULT, collection, says, stocked};
use crate::pictures::{first, pictures};
use crate::rig::{Rig, window};
use crate::shell::{is_sound, is_walked};

const SHOP: &str = "Shop, live";
const OPTION: &str = "Automatic counts: count documents without being asked";

fn settings(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.click(stage, "Button", "Home");
    rig.click(stage, "Button", &format!("Actions for {SHOP}"));
    rig.click(stage, "MenuItem", "Settings");
}

fn is_on(rig: &Rig) -> bool {
    let all = rig.connections();
    all.iter()
        .any(|view| view.name == SHOP && view.automatic_counts)
}

fn pause(rig: &Rig, stage: &mut Stage<AppView>) {
    rig.clock.advance(Duration::from_secs(1));
    rig.settle(stage);
    rig.settle(stage);
}

fn counts(rig: &Rig) -> usize {
    let sent = rig.network.sent();
    sent.iter()
        .filter(|url| url.contains("runAggregationQuery"))
        .count()
}

#[test]
fn they_are_turned_on_with_their_cost_confirmed_and_shown_where_the_documents_are() {
    covers!(UI: "FS-202", "UX-162");
    let rig = stocked();
    let mut stage = rig.mount(first());
    collection(&rig, &mut stage, "users");
    pause(&rig, &mut stage);
    assert_eq!(counts(&rig), 0);

    settings(&rig, &mut stage);
    let billed = "Each count is billed as at least one read, and as one read for each 1,000 index \
                  entries that it reads.";
    assert!(says(&mut stage, billed));
    pictures(&rig, &mut stage, "automatic-counts-settings", true);
    rig.adapt(&mut stage, first());
    rig.click(&mut stage, "CheckBox", OPTION);
    rig.click(&mut stage, "Button", "Save");
    // Nothing is on before the user agreed to what it costs.
    assert!(says(&mut stage, "Automatic counts: Off to On"));
    assert!(says(&mut stage, billed));
    assert!(!is_on(&rig));
    is_sound("the cost of automatic counts", first(), &mut stage);
    is_walked("the cost of automatic counts", 1_280.0, &mut stage);
    pictures(&rig, &mut stage, "automatic-counts-confirm", true);
    rig.adapt(&mut stage, first());
    rig.click(&mut stage, "Button", "Save settings");
    assert!(is_on(&rig));

    collection(&rig, &mut stage, "users");
    pause(&rig, &mut stage);
    assert_eq!(counts(&rig), 1);
    assert!(says(&mut stage, "Counted by the server: "));
    rig.click(&mut stage, "Button", "Refresh");
    pause(&rig, &mut stage);
    assert_eq!(counts(&rig), 2);
    // The collections are counted when they are listed again.
    rig.click(&mut stage, "TreeItem", DEFAULT);
    rig.click(&mut stage, "Button", "Refresh");
    rig.settle(&mut stage);
    assert!(counts(&rig) > 3);
    rig.click(&mut stage, "TreeItem", "users");
    pause(&rig, &mut stage);
    is_sound("automatic counts", first(), &mut stage);
    pictures(&rig, &mut stage, "automatic-counts", false);
    let narrow = window(360.0, 800.0).pointer(Pointer::Coarse);
    rig.adapt(&mut stage, narrow);
    is_sound("automatic counts", narrow, &mut stage);
    assert!(!has(&mut stage, "Alert", "users"));
}
