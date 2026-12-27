//! The ways to add a project, and the emulators that are found.

use firecraft_engine::connections::view::Tag;

use super::*;

#[test]
fn a_project_is_added() {
    covers!(UI: "PRD-010", "UX-121", "UX-362", "CON-014", "CON-030", "CON-123");
    let rig = Rig::open();
    let mut walk = Walk::begin(&rig, "adding");
    let w = &mut walk;
    w.does("Action::AddWith", button("Add a key file"), asks());
    w.press("escape");
    w.does("Action::AddConnection", button("Add project"), asks());
    w.press("escape");
    w.rig.network.emulator_runs("127.0.0.1:8080", true);
    w.rig.network.gate.hold();
    w.palette("Find emulators");
    w.does(
        "Action::StopFindingEmulators",
        button("Stop looking"),
        gone("Button", "Stop looking"),
    );
    w.rig.network.gate.release();
    let found = there("Button", "Add Cloud Firestore at http://127.0.0.1:8080");
    w.does("Action::FindEmulators", palette("Find emulators"), found);
    let add = button("Add Cloud Firestore at http://127.0.0.1:8080");
    w.does("Action::AddFoundEmulator", add, asks());

    let one = Rig::open();
    let _ = one.add_key("Shop", Tag::Staging, crate::rig::PROJECT);
    let mut walk = walk.goes_on(&one, one.mount(first()));
    let w = &mut walk;
    let menu = |entry| menu("Actions for Shop", entry);
    w.does(
        "Action::AddProjectWith",
        menu("Add another project"),
        asks(),
    );
    w.press("escape");
    w.does("Action::GiveCredential", menu("Replace credential"), asks());
    w.press("escape");
    w.opens("Shop");
    w.rig.network.gate.hold();
    w.button("Test");
    w.does(
        "Action::CancelTest",
        button("Cancel the test"),
        gone("Button", "Cancel the test"),
    );
    w.rig.network.gate.release();
    walk.end();
}
