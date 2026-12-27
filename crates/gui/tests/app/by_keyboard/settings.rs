//! Settings and what is saved on the device.

use firecraft_ports::fakes::{FakeFileSink, FakeFileSource};

use super::*;

#[test]
fn settings_and_the_saved_data() {
    covers!(UI: "PRD-010", "UX-121", "UX-164");
    let rig = stocked();
    let mut walk = Walk::begin(&rig, "settings");
    let w = &mut walk;
    w.does(
        "Action::OpenSettings",
        press("secondary-,"),
        there("Heading", "Appearance"),
    );
    w.does(
        "Action::ShowSetting",
        palette("!Emulator UI port"),
        there("TextInput", "Emulator UI port"),
    );
    w.tab_to("SearchInput", "Search settings");
    w.press("secondary-a");
    w.press("delete");
    w.button("Behavior");
    w.tab_to("Switch", "Say when an action succeeded");
    w.press("space");
    w.button("Data");
    let (sink, saved) = FakeFileSink::new();
    w.rig.picker.choose_save(Some(sink));
    w.tab_to("Button", "Export settings");
    w.asks(
        "Action::ExportSettings",
        button("Export settings"),
        button("Choose the file…"),
        move |_| saved.get().is_some(),
    );
    let file = FakeFileSource::new("other.json", b"{}".to_vec());
    w.rig.picker.choose_files(vec![file]);
    w.does(
        "Action::ImportSettings",
        button("Import settings"),
        told_of("other.json was not imported"),
    );
    w.tab_to("Button", "Clear connections");
    w.asks(
        "Action::ClearData",
        button("Clear connections"),
        button("Clear connections"),
        |w| w.rig.connections().is_empty(),
    );
    w.tab_to("Button", "Reset all settings");
    let as_it_was =
        |w: &mut Walk| w.rig.setting("interface.success_toasts") == serde_json::json!(true);
    w.asks(
        "Action::ResetSettings",
        button("Reset all settings"),
        button("Reset settings"),
        as_it_was,
    );
    w.button("About");
    let verbose = |w: &mut Walk| {
        w.tab_to("Switch", "Keep a verbose log");
        w.press("space");
    };
    w.does(
        "Action::ToggleVerboseLogging",
        verbose,
        told_of("Verbose logging is on"),
    );

    // What was erased with a sign-in that Google does not know to be over.
    let account = Rig::open();
    account.sign_in();
    let mut walk = walk.goes_on(&account, account.mount(first()));
    let w = &mut walk;
    w.press("secondary-,");
    w.button("Data");
    w.tab_to("Button", "Erase all data");
    w.asks(
        "Action::EraseAllData",
        button("Erase all data"),
        |w| {
            w.types("erase");
            w.button("Erase all data");
        },
        told_of("not revoked at Google"),
    );
    w.does(
        "Action::DismissRevoke",
        button("Dismiss"),
        gone("Button", "Dismiss"),
    );
    walk.end();
}
