//! A connection's settings, its colour, the user's groups and order, removing a credential with
//! its connections, and the polish of Home, the overview, the navigator and the switcher, over
//! an engine on fakes whose connections the engine itself saved through its commands.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a test reports a failed unwrap as its failure"
)]

mod common;

use common::home::{ACCOUNT, HomeRig, PROJECT, entries, entry_label, key_file, open_add};
use common::{Shell, click, has, settle, shows};
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_engine::CredentialHome;
use firecraft_engine::commands::connections::{AddProject, AddProjectParams, Update, UpdateParams};
use firecraft_engine::commands::settings::{
    Choice, ConnectionChoice, Export, ExportParams, FileSection, Import, ImportParams, Set,
    SetParams,
};
use firecraft_engine::connections::view::{QuotaProject, Tag};
use firecraft_ports::Table;
use firecraft_testkit::covers;
use firecraft_testkit::ui::keyboard::{press, press_with};
use firecraft_testkit::ui::{Mount, snapshot, snapshot_name};
use firecraft_ui::app::Destination;
use firecraft_ui::appearance::ThemeChoice;
use firecraft_ui::tokens::color::{DARK, LIGHT, Token};
use firecraft_ui::tokens::contrast::contrast_ratio;

const WIDE: f32 = 1280.0;
const HIGH: f32 = 900.0;
/// The four widths of the layout classes: Compact, Medium, Expanded and Wide.
const WIDTHS: [f32; 4] = [360.0, 800.0, 1280.0, 1920.0];

const RECORDS: Table = Table::new("records");

/// The box of the read-only setting.
const READ_ONLY: &str = "Read-only: refuse every change to this project's data";

fn run(home: &HomeRig, harness: &mut Shell) {
    settle(&home.rig, harness);
}

/// Every label in the tree, for the message of a failed assertion.
fn labels(harness: &Shell) -> Vec<String> {
    harness
        .root()
        .children_recursive()
        .filter_map(|node| node.accesskit_node().label())
        .collect()
}

/// Whether any label contains `text`.
fn says(harness: &Shell, text: &str) -> bool {
    harness.query_all_by_label_contains(text).next().is_some()
}

/// The label of the node that has the keyboard focus.
fn focused_label(harness: &Shell) -> Option<String> {
    harness
        .root()
        .children_recursive()
        .find(|node| node.is_focused())
        .and_then(|node| node.accesskit_node().label())
}

/// Opens the menu of the entry `name` and chooses `item` in it.
fn choose(home: &HomeRig, harness: &mut Shell, name: &str, item: &str) {
    click(harness, &format!("Actions for {name}"));
    harness
        .get_by_role_and_label(Role::MenuItem, item)
        .click_accesskit();
    run(home, harness);
}

/// Opens the settings of the entry `name` from its menu.
fn open_settings(home: &HomeRig, harness: &mut Shell, name: &str) {
    choose(home, harness, name, "Settings");
    assert!(
        has(harness, Role::Dialog, &format!("Settings of {name}")),
        "{:#?}",
        labels(harness)
    );
}

/// The field `label`, of one line or several.
fn field<'a>(harness: &'a Shell, label: &str) -> egui_kittest::Node<'a> {
    let label = label.to_owned();
    harness
        .query_all_by(move |node| {
            matches!(node.role(), Role::TextInput | Role::MultilineTextInput)
                && node.label().as_deref() == Some(label.as_str())
                && !node.is_disabled()
        })
        .next()
        .expect("no field of that name")
}

/// Replaces the text of the field `label` with `text`.
fn set_field(harness: &mut Shell, label: &str, text: &str) {
    field(harness, label).focus();
    harness.run_ok();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.key_press(Key::Backspace);
    field(harness, label).type_text(text);
    harness.run_ok();
}

/// The value of the field `label`.
fn field_value(harness: &Shell, label: &str) -> String {
    field(harness, label)
        .accesskit_node()
        .value()
        .unwrap_or_default()
}

/// Activates the control `label` of `role`, wherever the dialog has scrolled it.
fn activate(home: &HomeRig, harness: &mut Shell, role: Role, label: &str) {
    harness.get_by_role_and_label(role, label).click_accesskit();
    run(home, harness);
}

/// Whether the radio button or check box `label` is on.
fn is_on(harness: &Shell, role: Role, label: &str) -> bool {
    harness
        .get_by_role_and_label(role, label)
        .accesskit_node()
        .toggled()
        .is_some_and(|toggled| toggled == egui::accesskit::Toggled::True)
}

/// The items of the switcher's menu, in the order shown.
fn switcher_items(harness: &Shell) -> Vec<String> {
    harness
        .query_all_by_role(Role::MenuItem)
        .filter_map(|node| node.accesskit_node().label())
        .collect()
}

/// Three connections: two keys in the group Team and a pasted token outside it.
fn three(home: &HomeRig) -> (String, String, String) {
    let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let beta = home.add_key("Beta", ACCOUNT, 5, Tag::Development);
    let gamma = home.add_token("Gamma", true);
    home.arrange(&[
        (gamma.as_str(), None),
        (beta.as_str(), Some("Team")),
        (alpha.as_str(), Some("Team")),
    ]);
    (alpha, beta, gamma)
}

// ----- settings ----------------------------------------------------------------------------------

#[test]
fn every_setting_is_edited_saved_and_shown_again() {
    covers!(UI: "CON-060", "CON-112", "SEC-131");
    let home = HomeRig::new();
    let gamma = home.add_token("Gamma", false);
    let mut harness = home.mount(WIDE, HIGH);
    open_settings(&home, &mut harness, "Gamma");
    set_field(&mut harness, "Name", "Orders");
    activate(&home, &mut harness, Role::RadioButton, "Development");
    activate(
        &home,
        &mut harness,
        Role::CheckBox,
        "Read-only: refuse every change to this project's data",
    );
    activate(&home, &mut harness, Role::RadioButton, "Teal");
    set_field(&mut harness, "Default database", "orders-db");
    activate(&home, &mut harness, Role::RadioButton, "Another project");
    set_field(&mut harness, "Quota project ID", "demo-quota");
    set_field(&mut harness, "Request concurrency", "4");
    set_field(&mut harness, "Notes", "Nightly exports");
    click(&mut harness, "Save");
    run(&home, &mut harness);
    // The tag and the read-only mark are confirmed first, and the other settings named.
    assert!(shows(&harness, "Environment: Staging to Development"));
    assert!(shows(&harness, "Read-only: Off to On"));
    assert!(says(
        &harness,
        "Saved with it: Name, Colour, Default database, Quota project, Request concurrency, Notes."
    ));
    click(&mut harness, "Save settings");
    run(&home, &mut harness);
    assert!(!has(&harness, Role::Dialog, "Settings of Gamma"));
    assert!(shows(&harness, "The settings of Orders were saved."));

    let saved = home.view(&gamma);
    assert_eq!(saved.name, "Orders");
    assert_eq!(saved.environment, Tag::Development);
    assert!(saved.read_only);
    assert_eq!(saved.colour, Some(6));
    assert_eq!(saved.default_database, "orders-db");
    assert_eq!(
        saved.quota_project,
        QuotaProject::Project {
            project_id: String::from("demo-quota")
        }
    );
    assert_eq!(saved.request_concurrency, 4);
    assert_eq!(saved.notes, "Nightly exports");

    // Shown again: on Home, and in the settings when they open again.
    assert_eq!(entries(&harness), ["Orders"]);
    open_settings(&home, &mut harness, "Orders");
    assert_eq!(field_value(&harness, "Name"), "Orders");
    assert!(is_on(&harness, Role::RadioButton, "Development"));
    assert!(is_on(
        &harness,
        Role::CheckBox,
        "Read-only: refuse every change to this project's data"
    ));
    assert!(is_on(&harness, Role::RadioButton, "Teal"));
    assert_eq!(field_value(&harness, "Default database"), "orders-db");
    assert_eq!(field_value(&harness, "Quota project ID"), "demo-quota");
    assert_eq!(field_value(&harness, "Request concurrency"), "4");
    assert_eq!(field_value(&harness, "Notes"), "Nightly exports");
}

#[test]
fn the_settings_open_from_the_overview_and_escape_cancels() {
    covers!(UI: "CON-060");
    let home = HomeRig::new();
    let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let mut harness = home.mount(WIDE, HIGH);
    let label = entry_label(&harness, "Alpha");
    harness.get_by_role_and_label(Role::Button, &label).click();
    run(&home, &mut harness);
    assert_eq!(harness.state().0.destination(), Destination::Overview);
    click(&mut harness, "Connection settings");
    assert!(has(&harness, Role::Dialog, "Settings of Alpha"));
    set_field(&mut harness, "Name", "Changed");
    press(&mut harness, Key::Escape);
    run(&home, &mut harness);
    assert!(!has(&harness, Role::Dialog, "Settings of Alpha"));
    assert_eq!(home.view(&alpha).name, "Alpha", "Escape saved the name");
    // Cancel too saves nothing.
    click(&mut harness, "Connection settings");
    set_field(&mut harness, "Name", "Changed");
    click(&mut harness, "Cancel");
    run(&home, &mut harness);
    assert_eq!(home.view(&alpha).name, "Alpha", "Cancel saved the name");
    // A key's requests name no quota project, so the setting is not offered (CON-023).
    click(&mut harness, "Connection settings");
    assert!(harness.query_by_label("Quota project").is_none());
}

#[test]
fn the_project_and_the_hosts_are_shown_and_cannot_be_changed() {
    covers!(UI: "CON-060");
    let home = HomeRig::new();
    home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let mut harness = home.mount(WIDE, HIGH);
    open_settings(&home, &mut harness, "Alpha");
    assert!(
        shows(&harness, &format!("Project: {PROJECT}")),
        "{:#?}",
        labels(&harness)
    );
    assert!(shows(
        &harness,
        "Hosts: Google's service hosts (googleapis.com)"
    ));
    assert!(says(
        &harness,
        "The project and the hosts are fixed when a connection is created"
    ));
    // No field holds either.
    let fields: Vec<String> = harness
        .query_all_by_role(Role::TextInput)
        .filter_map(|node| node.accesskit_node().label())
        .collect();
    assert!(
        fields
            .iter()
            .all(|field| !field.contains("Project") && !field.contains("Hosts")),
        "{fields:?}"
    );
}

/// Opens the settings of `name`, turns read-only off, chooses Staging and presses Save.
fn save_weaker(home: &HomeRig, harness: &mut Shell, name: &str) {
    open_settings(home, harness, name);
    activate(home, harness, Role::CheckBox, READ_ONLY);
    assert!(says(harness, "Saving turns read-only off"));
    activate(home, harness, Role::RadioButton, "Staging");
    assert!(says(harness, "Saving takes away the Production tag"));
    click(harness, "Save");
    run(home, harness);
}

#[test]
fn turning_read_only_off_and_leaving_production_are_confirmed_before_they_are_saved() {
    covers!(UI: "SEC-131", "UX-162", "CON-060", "SEC-050", "SEC-051");
    let home = HomeRig::new();
    let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let twin = home.duplicate(&alpha, "Alpha twin", true);
    let mut harness = home.mount(WIDE, HIGH);
    save_weaker(&home, &mut harness, "Alpha twin");
    assert!(
        has(
            &harness,
            Role::Dialog,
            "Change how Alpha twin is protected?"
        ),
        "{:#?}",
        labels(&harness)
    );
    assert!(shows(&harness, "Environment: Production to Staging"));
    assert!(shows(&harness, "Read-only: On to Off"));
    assert!(shows(
        &harness,
        "You can change this back in the connection's settings."
    ));
    // Nothing is saved while it is asked, and the safe choice has the focus.
    let unsaved = home.view(&twin);
    assert!(unsaved.read_only);
    assert_eq!(unsaved.environment, Tag::Production);
    assert_eq!(focused_label(&harness).as_deref(), Some("Cancel"));
    // By the keyboard: the next control confirms.
    press(&mut harness, Key::Tab);
    assert_eq!(focused_label(&harness).as_deref(), Some("Save settings"));
    press(&mut harness, Key::Enter);
    run(&home, &mut harness);
    assert_eq!(harness.query_all_by_role(Role::Dialog).count(), 0);
    assert!(shows(&harness, "The settings of Alpha twin were saved."));
    let saved = home.view(&twin);
    assert!(!saved.read_only);
    assert_eq!(saved.environment, Tag::Staging);
}

#[test]
fn declining_the_confirmation_saves_nothing_and_keeps_what_was_edited() {
    covers!(UI: "SEC-131", "UX-162", "UX-121");
    let home = HomeRig::new();
    let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let twin = home.duplicate(&alpha, "Alpha twin", true);
    let mut harness = home.mount(WIDE, HIGH);
    save_weaker(&home, &mut harness, "Alpha twin");
    // Enter on Cancel, then Escape: each goes back to the form.
    for key in [Key::Enter, Key::Escape] {
        assert!(has(
            &harness,
            Role::Dialog,
            "Change how Alpha twin is protected?"
        ));
        press(&mut harness, key);
        run(&home, &mut harness);
        assert!(!has(
            &harness,
            Role::Dialog,
            "Change how Alpha twin is protected?"
        ));
        assert!(has(&harness, Role::Dialog, "Settings of Alpha twin"));
        assert!(!is_on(&harness, Role::CheckBox, READ_ONLY), "{key:?}");
        assert!(is_on(&harness, Role::RadioButton, "Staging"), "{key:?}");
        assert_eq!(
            focused_label(&harness).as_deref(),
            Some("Save"),
            "{key:?}: the focus did not go back to what asked"
        );
        let unsaved = home.view(&twin);
        assert!(unsaved.read_only, "{key:?}");
        assert_eq!(unsaved.environment, Tag::Production, "{key:?}");
        // Saving again asks again.
        press(&mut harness, Key::Enter);
        run(&home, &mut harness);
    }
}

#[test]
fn turning_read_only_on_is_confirmed_too_and_a_change_of_the_name_alone_is_not() {
    covers!(UI: "SEC-131");
    let home = HomeRig::new();
    let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let mut harness = home.mount(WIDE, HIGH);
    open_settings(&home, &mut harness, "Alpha");
    set_field(&mut harness, "Name", "Beta");
    click(&mut harness, "Save");
    run(&home, &mut harness);
    assert_eq!(harness.query_all_by_role(Role::Dialog).count(), 0);
    assert_eq!(home.view(&alpha).name, "Beta");
    open_settings(&home, &mut harness, "Beta");
    activate(&home, &mut harness, Role::CheckBox, READ_ONLY);
    click(&mut harness, "Save");
    run(&home, &mut harness);
    assert!(shows(&harness, "Read-only: Off to On"));
    assert!(!home.view(&alpha).read_only);
    click(&mut harness, "Save settings");
    run(&home, &mut harness);
    assert!(home.view(&alpha).read_only);
}

#[test]
fn a_hostile_name_is_shown_inert_in_the_confirmation_and_confirmed_as_it_is() {
    covers!(UI: "SEC-131", "SEC-128");
    // It turns the direction of what follows it, and breaks the line.
    const NAME: &str = r#""Shop \u202edorp\nRead-only: Off to On""#;
    let home = HomeRig::new();
    let id = home.add_key("Shop", ACCOUNT, 3, Tag::Production);
    // Nobody can type such a name, but a settings file can hold one.
    let sections = || vec![FileSection::Connections];
    let exported = home.call::<Export>(
        ExportParams {
            sections: Some(sections()),
        },
        None,
    );
    let contents = exported.unwrap().contents;
    assert_eq!(contents.matches(r#""Shop""#).count(), 1);
    home.call::<Import>(
        ImportParams {
            contents: contents.replace(r#""Shop""#, NAME),
            sections: sections(),
            apply: true,
            confirmed: Vec::new(),
            connections: vec![ConnectionChoice {
                id: id.clone(),
                choice: Choice::Replace,
                name: None,
            }],
            queries: Default::default(),
        },
        None,
    )
    .unwrap();
    let mut harness = home.mount(WIDE, HIGH);
    harness
        .query_all_by_role(Role::Button)
        .find(|node| {
            node.accesskit_node()
                .label()
                .is_some_and(|label| label.starts_with("Actions for Shop"))
        })
        .unwrap()
        .click();
    harness.run_ok();
    activate(&home, &mut harness, Role::MenuItem, "Settings");
    activate(&home, &mut harness, Role::RadioButton, "Development");
    click(&mut harness, "Save");
    run(&home, &mut harness);
    let dialog = harness.get_by_role(Role::Dialog);
    let mut said: Vec<String> = dialog
        .children_recursive()
        .flat_map(|node| {
            let node = node.accesskit_node();
            [node.label(), node.value()]
        })
        .flatten()
        .collect();
    said.extend(dialog.accesskit_node().label());
    assert!(
        said.iter()
            .any(|text| text == "Environment: Production to Development"),
        "{said:#?}"
    );
    assert!(
        said.iter().all(|text| !text.contains(['\u{202e}', '\n'])),
        "{said:#?}"
    );
    click(&mut harness, "Save settings");
    run(&home, &mut harness);
    let saved = home.view(&id);
    assert_eq!(saved.environment, Tag::Development);
    assert_eq!(saved.name, "Shop □dorp□Read-only: Off to On");
}

#[test]
fn settings_closed_while_they_are_sent_are_not_confirmed_and_say_they_were_not_saved() {
    covers!(UI: "SEC-131", "UX-160");
    let home = HomeRig::new();
    let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let mut harness = home.mount(WIDE, HIGH);
    open_settings(&home, &mut harness, "Alpha");
    activate(&home, &mut harness, Role::RadioButton, "Staging");
    click(&mut harness, "Save");
    // The engine has not answered yet.
    press(&mut harness, Key::Escape);
    run(&home, &mut harness);
    assert_eq!(harness.query_all_by_role(Role::Dialog).count(), 0);
    assert_eq!(home.view(&alpha).environment, Tag::Production);
    assert!(
        says(&harness, "The settings of Alpha were not saved."),
        "{:#?}",
        labels(&harness)
    );
}

#[test]
fn a_refusal_names_its_field_and_the_settings_stay_open() {
    covers!(UI: "CON-060", "UX-160");
    let home = HomeRig::new();
    let gamma = home.add_token("Gamma", false);
    let mut harness = home.mount(WIDE, HIGH);
    open_settings(&home, &mut harness, "Gamma");

    // A value the interface judges itself.
    set_field(&mut harness, "Name", "  ");
    click(&mut harness, "Save");
    run(&home, &mut harness);
    assert!(shows(&harness, "Name: Give the connection a name."));
    assert!(has(&harness, Role::Dialog, "Settings of Gamma"));
    set_field(&mut harness, "Name", "Gamma");

    // A value the engine refuses: the one setting sent is named.
    set_field(&mut harness, "Request concurrency", "65");
    click(&mut harness, "Save");
    run(&home, &mut harness);
    assert!(
        shows(
            &harness,
            "Request concurrency: FireCraft does not take this value, so nothing was saved."
        ),
        "{:#?}",
        labels(&harness)
    );
    set_field(&mut harness, "Request concurrency", "8");

    activate(&home, &mut harness, Role::RadioButton, "Another project");
    set_field(&mut harness, "Quota project ID", "Not A Project!");
    click(&mut harness, "Save");
    run(&home, &mut harness);
    assert!(shows(
        &harness,
        "Quota project: it is not a Google Cloud project ID, so nothing was saved."
    ));
    assert!(has(&harness, Role::Dialog, "Settings of Gamma"));
    assert_eq!(
        home.view(&gamma).quota_project,
        QuotaProject::ConnectionProject
    );
}

#[test]
fn a_refused_setting_is_the_one_the_engine_names_and_it_takes_the_focus() {
    covers!(UI: "CON-112");
    let home = HomeRig::new();
    let _ = home.add_token("Gamma", false);
    let mut harness = home.mount(WIDE, HIGH);
    open_settings(&home, &mut harness, "Gamma");
    // Two settings changed, one of them refused: the engine names which.
    set_field(&mut harness, "Name", "Gamma two");
    set_field(&mut harness, "Request concurrency", "65");
    click(&mut harness, "Save");
    run(&home, &mut harness);
    assert!(
        shows(
            &harness,
            "Request concurrency: FireCraft does not take this value, so nothing was saved."
        ),
        "{:#?}",
        labels(&harness)
    );
    assert!(!says(&harness, "Change one at a time"));
    assert_eq!(
        focused_label(&harness).as_deref(),
        Some("Request concurrency")
    );
    assert!(has(&harness, Role::Dialog, "Settings of Gamma"));
}

#[test]
fn while_saving_the_settings_wait_and_say_so() {
    covers!(UI: "UX-160");
    let home = HomeRig::new();
    home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let mut harness = home.mount(WIDE, HIGH);
    open_settings(&home, &mut harness, "Alpha");
    set_field(&mut harness, "Name", "Alpha prime");
    click(&mut harness, "Save");
    // The engine has not run yet: the save is on its way.
    harness.run_ok();
    assert!(
        harness
            .query_all_by_role_and_label(Role::TextInput, "Name")
            .any(|node| node.accesskit_node().is_disabled())
    );
    run(&home, &mut harness);
    assert!(shows(&harness, "The settings of Alpha prime were saved."));
}

// ----- colour ------------------------------------------------------------------------------------

#[test]
fn a_colour_is_chosen_shown_beside_the_tag_and_named() {
    covers!(UI: "CON-112", "SEC-051", "UX-120");
    let home = HomeRig::new();
    let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let mut harness = home.mount(WIDE, HIGH);
    open_settings(&home, &mut harness, "Alpha");
    // None is chosen at first.
    assert!(is_on(&harness, Role::RadioButton, "No colour"));
    activate(&home, &mut harness, Role::RadioButton, "Violet");
    click(&mut harness, "Save");
    run(&home, &mut harness);
    assert_eq!(home.view(&alpha).colour, Some(2));

    // On Home: the mark has the colour's name, and the entry's name reads it after the tag.
    assert!(has(&harness, Role::Image, "Colour Violet"));
    assert!(says(
        &harness,
        &format!("Alpha, project {PROJECT}, Production, colour Violet")
    ));
    // The tag is still there, by text: the colour is beside it, not in its place.
    let tag = harness
        .query_all_by_label("Production")
        .find_map(|node| node.accesskit_node().bounding_box())
        .unwrap();
    let mark = harness
        .get_by_role_and_label(Role::Image, "Colour Violet")
        .accesskit_node()
        .bounding_box()
        .unwrap();
    assert!(mark.x0 >= tag.x1, "the colour is not beside the tag");
    assert!((mark.y0 - tag.y0).abs() < tag.height());

    // In the switcher.
    click(&mut harness, "Choose a connection");
    assert_eq!(
        switcher_items(&harness),
        ["Alpha · Production, colour Violet"]
    );
}

#[test]
fn each_colour_token_passes_the_contrast_test_on_every_ground_in_both_themes() {
    covers!("UX-064");
    let grounds = [
        Token::Canvas,
        Token::Surface,
        Token::Raised,
        Token::Hover,
        Token::Selected,
    ];
    let mut failures = Vec::new();
    for (theme, palette) in [("dark", &DARK), ("light", &LIGHT)] {
        for token in Token::CONNECTION {
            let colour = palette.get(token);
            let lowest = grounds
                .iter()
                .map(|ground| contrast_ratio(colour, palette.get(*ground)))
                .fold(f64::INFINITY, f64::min);
            // Printed for whoever reads the run: each value with the lowest ratio it reaches.
            println!(
                "{theme} {} #{:02X}{:02X}{:02X} {lowest:.2}:1",
                token.name(),
                colour.r(),
                colour.g(),
                colour.b()
            );
            if lowest < 3.0 {
                failures.push(format!("{theme} {} is {lowest:.2}:1", token.name()));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

// ----- groups and order --------------------------------------------------------------------------

/// The order the switcher shows, by name.
fn switcher_order(home: &HomeRig, harness: &mut Shell) -> Vec<String> {
    click(harness, "Choose a connection");
    let order = switcher_items(harness)
        .into_iter()
        .map(|item| item.split(" · ").next().unwrap().to_owned())
        .collect();
    press(harness, Key::Escape);
    run(home, harness);
    order
}

#[test]
fn a_group_is_made_renamed_and_removed_and_its_connections_stay() {
    covers!(UI: "CON-061", "UX-360", "UX-003");
    let home = HomeRig::new();
    let (alpha, beta, gamma) = three(&home);
    let mut harness = home.mount(WIDE, HIGH);

    // Made: Gamma moves into a new group.
    choose(&home, &mut harness, "Gamma", "Move to group…");
    assert!(has(&harness, Role::Dialog, "Move Gamma to a group"));
    activate(&home, &mut harness, Role::RadioButton, "A new group");
    set_field(&mut harness, "Name of the new group", "Night");
    click(&mut harness, "Move");
    run(&home, &mut harness);
    assert_eq!(home.view(&gamma).group.as_deref(), Some("Night"));
    assert!(shows(&harness, "Night"));

    // Renamed, from the group's own menu.
    click(&mut harness, "Actions for the group Team");
    harness
        .get_by_role_and_label(Role::MenuItem, "Rename group")
        .click_accesskit();
    run(&home, &mut harness);
    set_field(&mut harness, "Name of the group", "Core");
    click(&mut harness, "Rename");
    run(&home, &mut harness);
    assert_eq!(home.view(&alpha).group.as_deref(), Some("Core"));
    assert_eq!(home.view(&beta).group.as_deref(), Some("Core"));
    assert!(shows(&harness, "The group Team is now called Core."));

    // Removed: its connections stay, in no group.
    click(&mut harness, "Actions for the group Core");
    harness
        .get_by_role_and_label(Role::MenuItem, "Remove group")
        .click_accesskit();
    run(&home, &mut harness);
    assert_eq!(home.list().len(), 3);
    assert!(home.view(&alpha).group.is_none());
    assert!(home.view(&beta).group.is_none());
    assert!(!shows(&harness, "Core"));
    assert_eq!(entries(&harness).len(), 3);
}

#[test]
fn a_connection_moves_by_menu_and_by_keyboard_and_home_and_the_switcher_agree() {
    covers!(UI: "CON-061", "UX-003", "UX-360", "UX-364");
    let home = HomeRig::new();
    let (alpha, _, _) = three(&home);
    let mut harness = home.mount(WIDE, HIGH);
    assert_eq!(entries(&harness), ["Gamma", "Beta", "Alpha"]);

    // By the menu: Alpha up within Team.
    choose(&home, &mut harness, "Alpha", "Move up");
    assert_eq!(entries(&harness), ["Gamma", "Alpha", "Beta"]);
    assert_eq!(switcher_order(&home, &mut harness), entries(&harness));

    // Out of its group, then by the keyboard: Alt and the arrows on the focused entry.
    choose(&home, &mut harness, "Alpha", "Remove from group");
    assert!(home.view(&alpha).group.is_none());
    assert_eq!(entries(&harness), ["Gamma", "Beta", "Alpha"]);
    let label = entry_label(&harness, "Gamma");
    harness.get_by_role_and_label(Role::Button, &label).focus();
    harness.run_ok();
    press_with(&mut harness, Modifiers::ALT, Key::ArrowDown);
    run(&home, &mut harness);
    // Gamma is in no group: it moves past the whole group below it.
    assert_eq!(entries(&harness), ["Beta", "Gamma", "Alpha"]);
    assert_eq!(
        focused_label(&harness),
        Some(entry_label(&harness, "Gamma")),
        "the moved entry keeps the focus"
    );
    press_with(&mut harness, Modifiers::ALT, Key::ArrowDown);
    run(&home, &mut harness);
    assert_eq!(entries(&harness), ["Beta", "Alpha", "Gamma"]);
    press_with(&mut harness, Modifiers::ALT, Key::ArrowUp);
    run(&home, &mut harness);
    assert_eq!(entries(&harness), ["Beta", "Gamma", "Alpha"]);
    assert_eq!(switcher_order(&home, &mut harness), entries(&harness));

    // The last in its place cannot go further down; the menu says why.
    click(&mut harness, "Actions for Alpha");
    assert!(
        harness
            .query_all_by_role_and_label(Role::MenuItem, "Move down")
            .all(|node| node.accesskit_node().is_disabled())
    );
}

// ----- by credential -----------------------------------------------------------------------------

#[test]
fn the_switcher_can_group_by_credential_under_each_principal() {
    covers!(UI: "CON-108", "UX-003");
    let home = HomeRig::new();
    let (alpha, _, _) = three(&home);
    home.duplicate(&alpha, "Alpha twin", false);
    let mut harness = home.mount(WIDE, HIGH);
    let teams = |harness: &Shell| harness.query_all_by_label("Team").count();
    let on_home = teams(&harness);
    click(&mut harness, "Choose a connection");
    assert_eq!(
        teams(&harness),
        on_home.checked_add(1).unwrap(),
        "the menu shows the user's group"
    );
    activate(&home, &mut harness, Role::RadioButton, "Credential");
    assert!(is_on(&harness, Role::RadioButton, "Credential"));
    // The user's groups give way to one section per credential, headed by its principal.
    assert_eq!(
        teams(&harness),
        on_home,
        "the menu still shows the user's group"
    );
    // Alpha and Beta use two keys of one service account: each section adds the end of its
    // key's ID to the principal, in what a screen reader is told too.
    assert!(
        shows(&harness, &format!("{ACCOUNT} · key …0005")),
        "{:?}",
        harness
            .query_all_by_label_contains(ACCOUNT)
            .filter_map(|node| node.accesskit_node().label())
            .collect::<Vec<_>>()
    );
    assert!(shows(&harness, &format!("{ACCOUNT} · key …0003")));
    assert_eq!(
        switcher_items(&harness),
        [
            "Gamma · Staging · read-only",
            "Beta · Development",
            "Alpha · Production",
            "Alpha twin · Production"
        ]
    );
    // The choice stays for the next opening.
    press(&mut harness, Key::Escape);
    run(&home, &mut harness);
    click(&mut harness, "Choose a connection");
    assert!(is_on(&harness, Role::RadioButton, "Credential"));
}

#[test]
fn grouped_by_credential_every_pasted_token_is_under_one_heading() {
    covers!(UI: "CON-108", "CON-029");
    let home = HomeRig::new();
    let gamma = home.add_token("Gamma", false);
    let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let delta = home.add_token("Delta", false);
    home.arrange(&[
        (gamma.as_str(), None),
        (alpha.as_str(), None),
        (delta.as_str(), None),
    ]);
    let mut harness = home.mount(WIDE, HIGH);
    // Each pasted token's principal, on Home.
    assert_eq!(
        harness.query_all_by_label("Unknown (pasted token)").count(),
        2
    );
    let on_home = harness.query_all_by_label("Pasted tokens").count();
    click(&mut harness, "Choose a connection");
    activate(&home, &mut harness, Role::RadioButton, "Credential");
    assert_eq!(
        harness.query_all_by_label("Pasted tokens").count(),
        on_home.checked_add(1).unwrap(),
        "one heading for both tokens"
    );
    assert_eq!(
        switcher_items(&harness),
        ["Gamma · Staging", "Delta · Staging", "Alpha · Production"]
    );
}

#[test]
fn the_switchers_grouping_is_kept_in_the_settings_and_read_again_at_the_next_start() {
    covers!(UI: "CON-108");
    use firecraft_engine::commands::settings::{Get, GetParams};
    let grouping = |home: &HomeRig| {
        home.call::<Get>(GetParams::default(), None)
            .unwrap()
            .settings
            .into_iter()
            .find(|setting| setting.key == "interface.switcher_grouping")
            .map(|setting| setting.value)
            .unwrap()
    };
    let home = HomeRig::new();
    let _ = three(&home);
    assert_eq!(grouping(&home), "groups");
    let mut harness = home.mount(WIDE, HIGH);
    click(&mut harness, "Choose a connection");
    activate(&home, &mut harness, Role::RadioButton, "Credential");
    run(&home, &mut harness);
    assert_eq!(grouping(&home), "credential");
    drop(harness);
    // Another start reads it from the settings.
    let later = home.restarted(CredentialHome::Vault, true);
    assert_eq!(grouping(&later), "credential");
    let mut harness = later.mount(WIDE, HIGH);
    click(&mut harness, "Choose a connection");
    assert!(is_on(&harness, Role::RadioButton, "Credential"));
}

// ----- removing a credential ---------------------------------------------------------------------

#[test]
fn removing_a_key_lists_its_connections_and_removes_them_all() {
    covers!(UI: "CON-109", "SEC-124");
    let home = HomeRig::new();
    let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    home.duplicate(&alpha, "Alpha twin", true);
    let beta = home.add_key("Beta", ACCOUNT, 5, Tag::Development);
    let mut harness = home.mount(WIDE, HIGH);
    choose(
        &home,
        &mut harness,
        "Alpha twin",
        "Remove key and its connections",
    );
    assert!(has(&harness, Role::Dialog, "Remove the key of Alpha twin?"));
    assert!(says(
        &harness,
        &format!("The service account key {ACCOUNT} is destroyed on this device")
    ));
    assert!(shows(&harness, "Alpha"));
    assert!(shows(&harness, "Alpha twin"));
    assert!(shows(
        &harness,
        "2 connections are removed, and the credential is destroyed. This cannot be undone."
    ));
    assert_eq!(focused_label(&harness).as_deref(), Some("Cancel"));
    // Cancel removes nothing.
    press(&mut harness, Key::Enter);
    run(&home, &mut harness);
    assert_eq!(home.list().len(), 3);

    choose(
        &home,
        &mut harness,
        "Alpha twin",
        "Remove key and its connections",
    );
    harness
        .get_by_role_and_label(Role::Button, "Remove key and its connections")
        .click();
    run(&home, &mut harness);
    assert!(shows(
        &harness,
        "The credential was destroyed, with 2 connections: Alpha, Alpha twin."
    ));
    let left = home.list();
    assert_eq!(left.len(), 1);
    assert_eq!(left.first().unwrap().id, beta);
    assert_eq!(entries(&harness), ["Beta"]);
}

#[test]
fn a_pasted_token_held_by_two_connections_goes_with_both_from_the_settings() {
    covers!(UI: "CON-109");
    let home = HomeRig::new();
    let gamma = home.add_token("Gamma", false);
    home.call::<AddProject>(
        AddProjectParams {
            from: Some(gamma),
            account: None,
            project_id: String::from("demo-project-two"),
            name: Some(String::from("Delta")),
            environment: Some(Tag::Development),
            read_only: false,
        },
        None,
    )
    .unwrap();
    home.network.forget_sent();
    let mut harness = home.mount(WIDE, HIGH);
    open_settings(&home, &mut harness, "Gamma");
    activate(
        &home,
        &mut harness,
        Role::Button,
        "Remove token and its connections",
    );
    assert!(has(&harness, Role::Dialog, "Remove the token of Gamma?"));
    assert!(shows(&harness, "Delta"));
    assert!(shows(
        &harness,
        "2 connections are removed, and the credential is destroyed. This cannot be undone."
    ));
    harness
        .get_by_role_and_label(Role::Button, "Remove token and its connections")
        .click();
    run(&home, &mut harness);
    assert!(home.list().is_empty());
}

#[test]
fn a_key_kept_for_a_connection_that_cannot_be_read_is_said_so() {
    covers!(UI: "CON-109");
    let home = HomeRig::new();
    let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    let before: Vec<Vec<u8>> = home
        .saved
        .kv
        .entries(RECORDS)
        .into_iter()
        .map(|(key, _)| key)
        .collect();
    home.duplicate(&alpha, "Alpha twin", false);
    let twin = home
        .saved
        .kv
        .entries(RECORDS)
        .into_iter()
        .map(|(key, _)| key)
        .find(|key| key.starts_with(b"connections/") && !before.contains(key))
        .unwrap();
    // Bytes that fail authentication: after a restart the twin cannot be read.
    home.saved.kv.tamper(RECORDS, twin, vec![1; 40]);
    let later = home.restarted(CredentialHome::Vault, true);
    let mut harness = later.mount(WIDE, HIGH);
    assert!(says(&harness, "cannot be read"));
    let label = entry_label(&harness, "Alpha");
    harness
        .get_by_role_and_label(Role::Button, &label)
        .click_secondary();
    harness.run_ok();
    harness
        .get_by_role_and_label(Role::MenuItem, "Remove")
        .click_accesskit();
    run(&later, &mut harness);
    click(&mut harness, "Remove connection");
    run(&later, &mut harness);
    assert!(
        shows(
            &harness,
            "Alpha was removed. Its service account key was kept, because a saved connection \
             that cannot be read may still use it. Settings → Data lists what cannot be read."
        ),
        "{:#?}",
        labels(&harness)
    );
}

// ----- polish ------------------------------------------------------------------------------------

#[test]
fn home_shows_no_version_line_under_its_heading() {
    covers!(UI: "UX-360");
    let home = HomeRig::new();
    three(&home);
    let harness = home.mount(WIDE, HIGH);
    assert!(shows(&harness, "Projects"));
    assert!(!says(&harness, "Version "));
}

#[test]
fn the_navigators_sentence_follows_the_state() {
    covers!(UI: "UX-160");
    let empty = HomeRig::new();
    let harness = empty.mount(WIDE, HIGH);
    assert!(says(&harness, "appear here once you add one"));
    drop(harness);

    let home = HomeRig::new();
    three(&home);
    let mut harness = home.mount(WIDE, HIGH);
    assert!(says(&harness, "Open a project from Home"));
    assert!(!says(&harness, "appear here once you add one"));
    let label = entry_label(&harness, "Alpha");
    harness.get_by_role_and_label(Role::Button, &label).click();
    run(&home, &mut harness);
    assert!(says(
        &harness,
        "Browsing the collections, users, files and data of Alpha comes in a later version"
    ));
}

#[test]
fn the_overviews_results_line_up_in_columns_at_every_width() {
    covers!(UI: "UX-361");
    for width in WIDTHS {
        let home = HomeRig::new();
        home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
        let mut harness = home.mount(width, HIGH);
        let label = entry_label(&harness, "Alpha");
        harness
            .get_by_role_and_label(Role::Button, &label)
            .click_accesskit();
        run(&home, &mut harness);
        click(&mut harness, "Test again");
        run(&home, &mut harness);
        let lefts = |label: &str| -> Vec<f32> {
            harness
                .query_all_by_label(label)
                .map(|node| node.rect().min.x)
                .collect()
        };
        let names: Vec<f32> = [
            "Cloud Firestore",
            "Authentication",
            "Cloud Storage",
            "Realtime Database",
        ]
        .iter()
        .flat_map(|name| lefts(name))
        .collect();
        let results = lefts("Reachable");
        assert_eq!(names.len(), 4, "{width}: {:#?}", labels(&harness));
        assert!(results.len() >= 3, "{width}: {results:?}");
        for column in [&names, &results] {
            let first = column.first().copied().unwrap();
            assert!(
                column.iter().all(|left| (left - first).abs() < 1.0),
                "{width}: not one column: {column:?}"
            );
        }
        assert!(
            results.first().unwrap() > names.first().unwrap(),
            "{width}: the result is not in a column of its own"
        );
    }
}

#[test]
fn the_switcher_shows_the_tag_by_text_icon_and_colour_and_the_lock_as_its_own_mark() {
    covers!(UI: "SEC-051", "UX-003");
    let home = HomeRig::new();
    three(&home);
    let mut harness = home.mount(WIDE, HIGH);
    click(&mut harness, "Choose a connection");
    // The read-only Gamma: its tag's name and its project ID are drawn in its item.
    let item = harness
        .get_by_role_and_label(Role::MenuItem, "Gamma · Staging · read-only")
        .rect();
    let menu_width = item.width();
    assert!(
        menu_width >= 360.0,
        "the menu is too narrow for a name and a project ID: {menu_width}"
    );
    // A name and its project ID side by side: one line holds both.
    assert!(
        item.height() < 40.0,
        "the name and the project ID do not fit side by side: {}",
        item.height()
    );
}

#[test]
fn after_saving_add_connection_offers_done_alone_with_the_focus_and_warns_once() {
    covers!(UI: "CON-002", "SEC-013");
    let home = HomeRig::new();
    let mut harness = home.mount(WIDE, HIGH);
    open_add(&mut harness);
    click(&mut harness, "Use a service account key");
    run(&home, &mut harness);
    let warning = "A service account key is long-lived and powerful";
    assert!(says(&harness, warning), "{:#?}", labels(&harness));
    let label = String::from("Key file text");
    harness
        .query_all_by(move |node| {
            matches!(node.role(), Role::PasswordInput | Role::TextInput)
                && node.label().as_deref() == Some(label.as_str())
        })
        .next()
        .expect("no key field")
        .focus();
    harness.run_ok();
    harness.event(egui::Event::Paste(key_file(ACCOUNT, 3)));
    run(&home, &mut harness);
    harness
        .get_by_role_and_label(Role::Button, "Use the pasted key")
        .click_accesskit();
    run(&home, &mut harness);
    activate(&home, &mut harness, Role::RadioButton, "Production");
    harness
        .get_by_role_and_label(Role::Button, "Add and test")
        .click_accesskit();
    run(&home, &mut harness);
    assert!(
        says(&harness, "Connection saved"),
        "{:#?}",
        labels(&harness)
    );
    assert!(!has(&harness, Role::Button, "Cancel"));
    assert_eq!(focused_label(&harness).as_deref(), Some("Done"));
    assert!(!says(&harness, warning), "the warning is repeated");
}

// ----- snapshots ---------------------------------------------------------------------------------

/// Gives the connection `id` the colour `colour`.
fn colour(home: &HomeRig, id: &str, colour: u8) {
    home.call::<Update>(
        UpdateParams {
            connection: id.to_owned(),
            name: None,
            environment: None,
            read_only: None,
            quota_project: None,
            colour: Some(colour),
            notes: None,
            default_database: None,
            request_concurrency: None,
            automatic_counts: None,
            principal_label: None,
        },
        None,
    )
    .unwrap();
}

/// A view to snapshot: its name and what brings it on screen.
type View = (&'static str, fn(&HomeRig, &mut Shell));

fn views() -> Vec<View> {
    vec![
        ("settings-open", |home, harness| {
            open_settings(home, harness, "Alpha");
        }),
        ("settings-colour", |home, harness| {
            open_settings(home, harness, "Alpha");
            activate(home, harness, Role::RadioButton, "Teal");
            harness
                .get_by_role_and_label(Role::RadioButton, "Teal")
                .scroll_to_me();
            harness.run_ok();
        }),
        ("settings-confirmation", |home, harness| {
            open_settings(home, harness, "Alpha");
            activate(home, harness, Role::RadioButton, "Staging");
            activate(home, harness, Role::CheckBox, READ_ONLY);
            click(harness, "Save");
            run(home, harness);
        }),
        ("settings-reset-weakening", |home, harness| {
            let key = "retention.activity_days";
            home.call::<Set>(
                SetParams {
                    key: key.to_owned(),
                    value: 60_u32.into(),
                },
                Some(key),
            )
            .unwrap();
            run(home, harness);
            click(harness, "Settings");
            click(harness, "Reset all settings");
            run(home, harness);
        }),
        ("home-groups", |_, _| {}),
        ("switcher-by-credential", |home, harness| {
            click(harness, "Choose a connection");
            activate(home, harness, Role::RadioButton, "Credential");
        }),
        ("credential-remove", |home, harness| {
            choose(home, harness, "Alpha", "Remove key and its connections");
        }),
    ]
}

#[test]
fn the_settings_groups_colours_and_credential_views_in_both_themes_at_four_widths() {
    covers!(UI: "UX-360", "UX-361", "UX-003");
    let mut failures = Vec::new();
    for (subject, setup) in views() {
        for theme in [ThemeChoice::Dark, ThemeChoice::Light] {
            for width in WIDTHS {
                let home = HomeRig::new();
                let (alpha, beta, _) = three(&home);
                colour(&home, &alpha, 2);
                colour(&home, &beta, 6);
                let mut harness = home.mount(width, HIGH);
                let mut preferences = harness.state().0.preferences();
                preferences.theme = theme;
                harness.state_mut().0.set_preferences(preferences);
                run(&home, &mut harness);
                setup(&home, &mut harness);
                harness.remove_cursor();
                harness.run_ok();
                let problems = firecraft_testkit::ui::tree::problems(&harness);
                assert!(problems.is_empty(), "{subject} {width}: {problems:#?}");
                let name = snapshot_name(subject, &Mount::new(width).theme(theme));
                if let Err(error) = snapshot(&harness, &name) {
                    failures.push(format!("{name}: {error}"));
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "snapshots differ:\n{}",
        failures.join("\n")
    );
}

#[test]
fn each_colour_option_keeps_its_swatch_beside_its_name_and_the_options_apart() {
    covers!(UI: "CON-112");
    const NAMES: [&str; 8] = [
        "Cyan", "Violet", "Magenta", "Pink", "Lime", "Teal", "Sand", "Grey",
    ];
    // The space inside an option (`space::XS`) and between options (`space::L`), in points.
    const INSIDE: f64 = 4.0;
    const BETWEEN: f64 = 16.0;
    for width in [360.0, WIDE] {
        let home = HomeRig::new();
        home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
        let mut harness = home.mount(width, HIGH);
        open_settings(&home, &mut harness, "Alpha");
        let radios: Vec<_> = harness
            .query_all_by_role(Role::RadioButton)
            .filter(|node| {
                node.accesskit_node()
                    .label()
                    .is_some_and(|label| NAMES.contains(&label.as_str()))
            })
            .map(|node| node.accesskit_node().bounding_box().unwrap())
            .collect();
        assert_eq!(radios.len(), 8, "at {width}");
        let swatches: Vec<_> = harness
            .query_all_by(|node| node.is_hidden())
            .filter_map(|node| node.accesskit_node().bounding_box())
            .filter(|rect| {
                (rect.width() - 16.0).abs() < 0.5
                    && (rect.height() - 16.0).abs() < 0.5
                    && rect.y0 >= radios[0].y0 - 16.0
            })
            .collect();
        for radio in &radios {
            assert!(
                radio.x1 <= f64::from(width),
                "an option runs past the edge at {width}"
            );
            // Its swatch is just before it, on the same line.
            let swatch = swatches
                .iter()
                .filter(|swatch| {
                    swatch.x1 <= radio.x0 + 0.5 && swatch.y0 < radio.y1 && swatch.y1 > radio.y0
                })
                .max_by(|a, b| a.x1.total_cmp(&b.x1))
                .unwrap_or_else(|| panic!("no swatch beside an option at {width}"));
            let inside = radio.x0 - swatch.x1;
            // The options of a line stand on the same line.
            for other in radios
                .iter()
                .filter(|other| other.y0 < radio.y1 && other.y1 > radio.y0)
            {
                assert!(
                    (other.y0 - radio.y0).abs() < 0.5,
                    "options of a line stagger at {width}"
                );
            }
            assert!(
                inside <= INSIDE + 0.5,
                "swatch {inside} points from its name at {width}"
            );
            // What comes before the swatch on its line is another option, further away.
            if let Some(before) = radios
                .iter()
                .filter(|other| {
                    other.x1 <= swatch.x0 + 0.5 && other.y0 < swatch.y1 && other.y1 > swatch.y0
                })
                .max_by(|a, b| a.x1.total_cmp(&b.x1))
            {
                let between = swatch.x0 - before.x1;
                assert!(
                    between >= BETWEEN - 0.5,
                    "options {between} points apart at {width}"
                );
                assert!(between > inside);
            }
        }
    }
}

/// The question names Staging; the connection becomes Production, or goes on under another name,
/// while it is asked. The question closes, the form says why, and nothing is saved until the user
/// saves again and is asked about the connection as it is.
#[test]
fn a_question_about_a_connection_closes_when_the_connection_changes() {
    covers!(UI: "SEC-131", "UX-162");
    for renamed in [false, true] {
        let home = HomeRig::new();
        let alpha = home.add_key("Alpha", ACCOUNT, 3, Tag::Staging);
        let mut harness = home.mount(WIDE, HIGH);
        open_settings(&home, &mut harness, "Alpha");
        activate(&home, &mut harness, Role::RadioButton, "Development");
        click(&mut harness, "Save");
        run(&home, &mut harness);
        assert!(shows(&harness, "Environment: Staging to Development"));
        home.call::<Update>(
            UpdateParams {
                connection: alpha.clone(),
                name: renamed.then(|| "Beta".to_owned()),
                environment: (!renamed).then_some(Tag::Production),
                read_only: None,
                quota_project: None,
                colour: None,
                notes: None,
                default_database: None,
                request_concurrency: None,
                automatic_counts: None,
                principal_label: None,
            },
            Some("Alpha"),
        )
        .unwrap();
        run(&home, &mut harness);
        assert!(!shows(&harness, "Environment: Staging to Development"));
        assert!(shows(
            &harness,
            "The connection changed while you were asked, so nothing was saved. Save again to \
             see what your change does now."
        ));
        let (now, line) = if renamed {
            (Tag::Staging, "Environment: Staging to Development")
        } else {
            (Tag::Production, "Environment: Production to Development")
        };
        assert_eq!(home.view(&alpha).environment, now);
        click(&mut harness, "Save");
        run(&home, &mut harness);
        assert!(shows(&harness, line));
        assert_eq!(home.view(&alpha).environment, now);
        click(&mut harness, "Save settings");
        run(&home, &mut harness);
        assert_eq!(home.view(&alpha).environment, Tag::Development);
    }
}

/// The same key was given for another connection too: nothing says that it is destroyed while it is
/// still saved here (SEC-007).
#[test]
fn a_key_that_another_connection_keeps_is_not_said_to_be_destroyed() {
    covers!(UI: "CON-109", "CON-054");
    let home = HomeRig::new();
    home.add_key("Alpha", ACCOUNT, 3, Tag::Production);
    home.add_key("Beta", ACCOUNT, 3, Tag::Development);
    home.add_key("Gamma", ACCOUNT, 3, Tag::Development);
    let mut harness = home.mount(WIDE, HIGH);
    choose(
        &home,
        &mut harness,
        "Alpha",
        "Remove key and its connections",
    );
    let stays = |count: &str| format!("The same key stays saved here for {count} other connection");
    assert!(says(&harness, &stays("2")) && !says(&harness, "destroy"));
    harness
        .get_by_role_and_label(Role::Button, "Remove key and its connections")
        .click();
    run(&home, &mut harness);
    assert!(says(
        &harness,
        "The credential was removed, with 1 connection: Alpha."
    ));
    assert!(says(&harness, &stays("2")) && !says(&harness, "destroy"));

    choose(&home, &mut harness, "Beta", "Remove");
    assert!(says(&harness, "Its credential is removed with it."));
    assert!(says(&harness, &stays("1")) && !says(&harness, "destroy"));
    activate(&home, &mut harness, Role::Button, "Remove connection");
    assert!(says(
        &harness,
        "Beta was removed. Its service account key is still saved here"
    ));

    choose(&home, &mut harness, "Gamma", "Remove");
    assert!(says(&harness, "no other connection uses it"));
}
