//! Tests of the typed settings and the settings file, without a store.

use std::collections::BTreeMap;

use firecraft_model::Category;
use firecraft_testkit::covers;
use serde_json::{Value, json};

use super::{
    ClockFormat, FILE_INVALID_SECTION, FILE_MANIFEST, FILE_NEWER, FILE_NO_VERSION, FILE_NOT_JSON,
    FILE_OTHER_KIND, FILE_TOO_DEEP, FILE_TOO_LARGE, INVALID_VALUE, MAX_FILE_BYTES, MAX_FILE_DEPTH,
    Section, Setting, Settings, TABLE, Theme, UNKNOWN_SETTING, export, file_schema, plan,
    read_file, unconfirmed,
};

fn map(value: Value) -> BTreeMap<String, Value> {
    match value {
        Value::Object(members) => members.into_iter().collect(),
        _ => BTreeMap::new(),
    }
}

/// Every setting has a stable key, a section and a default, and its value can be read and
/// set back by that key.
#[test]
fn every_setting_is_named_by_a_stable_key_with_a_default() {
    covers!("LOC-046");
    let defaults = Settings::default();
    let mut keys: Vec<&str> = TABLE.iter().map(|setting| setting.key).collect();
    keys.dedup();
    assert_eq!(keys.len(), TABLE.len(), "keys are unique");
    for setting in TABLE {
        // Behavior shows the network settings too (ARC-052, SEC-123).
        let sections: &[&str] = match setting.section {
            Section::Appearance => &["appearance."],
            Section::Behavior => &["behavior.", "network."],
            Section::Interface => &["interface."],
            Section::Safety => &["safety."],
            Section::Data => &["retention.", "undo.", "store."],
        };
        assert!(
            sections
                .iter()
                .any(|section| setting.key.starts_with(section)),
            "{}",
            setting.key
        );
        let value = defaults.get(setting.key).unwrap();
        let mut copy = defaults.clone();
        copy.set(setting.key, &value).unwrap();
        assert_eq!(copy, defaults, "{}", setting.key);
        // Every setting of saved data weakens a protection (LOC-044), and so do the thresholds of
        // PRD-015 and SEC-052.
        assert_eq!(
            setting.weakens.is_some(),
            setting.section == Section::Data
                || ["safety.large_read_items", "safety.production_confirm_items"]
                    .contains(&setting.key),
            "{}",
            setting.key
        );
    }
    assert_eq!(defaults.get("appearance.theme").unwrap(), json!("system"));
    assert_eq!(defaults.get("appearance.clock").unwrap(), json!("system"));
    assert_eq!(
        defaults.get("behavior.emulator_hub_port").unwrap(),
        json!(4400)
    );
    assert_eq!(
        defaults.get("behavior.emulator_ui_port").unwrap(),
        json!(4000)
    );
    assert_eq!(
        defaults.get("behavior.find_emulators_at_start").unwrap(),
        json!(true)
    );
    assert_eq!(
        defaults.get("appearance.nothing").unwrap_err().code(),
        UNKNOWN_SETTING
    );
}

/// How many attempts a request gets in all (ARC-052): 5 by default, from 1, which means no
/// retry, to 10; reset with Behavior, and carried by a settings file as the others are.
#[test]
fn the_retry_attempts_go_from_one_to_ten_and_default_to_five() {
    covers!("ARC-052", "LOC-046");
    let defaults = Settings::default();
    assert_eq!(defaults.get("network.retry_attempts").unwrap(), json!(5));
    let mut settings = Settings::default();
    for attempts in [1_u8, 10] {
        settings
            .set("network.retry_attempts", &json!(attempts))
            .unwrap();
        assert_eq!(settings.retry_attempts.get(), attempts);
    }
    let row = TABLE
        .iter()
        .find(|setting| setting.key == "network.retry_attempts")
        .unwrap();
    assert_eq!(row.section, Section::Behavior);
    assert!(!row.device_local);
    // Exported, and taken from a file.
    let text = export(&settings, &[]);
    assert!(text.contains("\"network.retry_attempts\": 10"), "{text}");
    let planned = plan(
        &Settings::default(),
        &map(json!({"network.retry_attempts": 2})),
        TABLE,
    )
    .unwrap();
    assert_eq!(planned.after.retry_attempts.get(), 2);
    // A reset of Behavior brings the default back.
    settings.reset(Some(Section::Behavior));
    assert_eq!(settings.retry_attempts.get(), 5);
}

/// The large read threshold of PRD-015 goes from one to a million items and defaults to a
/// thousand; raising it weakens a safety check, so an import that raises it is confirmed on its
/// own (SEC-065), and lowering it is not.
#[test]
fn the_large_read_threshold_goes_from_one_to_a_million_and_raising_it_weakens() {
    covers!("SEC-065", "LOC-046");
    let key = "safety.large_read_items";
    assert_eq!(Settings::default().get(key).unwrap(), json!(1000));
    let mut settings = Settings::default();
    for items in [1_u32, 1_000_000] {
        settings.set(key, &json!(items)).unwrap();
        assert_eq!(settings.large_read_items, items);
    }
    for wrong in [
        json!(0),
        json!(1_000_001),
        json!(-1),
        json!("1000"),
        json!(2.5),
    ] {
        let refused = settings.set(key, &wrong).unwrap_err();
        assert_eq!(refused.code(), INVALID_VALUE, "{wrong}");
    }
    assert_eq!(settings.large_read_items, 1_000_000);
    let row = TABLE.iter().find(|setting| setting.key == key).unwrap();
    assert_eq!(row.section, Section::Safety);
    let current = Settings::default();
    let raised = plan(&current, &map(json!({key: 5000})), TABLE).unwrap();
    assert_eq!(unconfirmed(&raised.changes, &[]), 1);
    assert_eq!(unconfirmed(&raised.changes, &[key.to_owned()]), 0);
    let lowered = plan(&current, &map(json!({key: 10})), TABLE).unwrap();
    assert_eq!(unconfirmed(&lowered.changes, &[]), 0);
    settings.reset(Some(Section::Safety));
    assert_eq!(settings.large_read_items, 1000);
}

/// The threshold of SEC-052: 25 by default, from 1 to 1,000; raising it is confirmed, lowering it
/// is not, and while what the user chose is not known the lowest holds.
#[test]
fn the_production_threshold_goes_from_one_to_a_thousand_and_raising_it_weakens() {
    covers!("SEC-065", "SEC-052");
    let key = "safety.production_confirm_items";
    let mut settings = Settings::default();
    assert_eq!(settings.production_confirm_threshold(), 25);
    for items in [1_u32, 1_000] {
        settings.set(key, &json!(items)).unwrap();
        assert_eq!(settings.production_confirm_threshold(), u64::from(items));
    }
    for wrong in [json!(0), json!(1_001), json!("25"), json!(2.5)] {
        let refused = settings.set(key, &wrong).unwrap_err();
        assert_eq!(refused.code(), INVALID_VALUE, "{wrong}");
    }
    let current = Settings::default();
    let raised = plan(&current, &map(json!({key: 26})), TABLE).unwrap();
    assert_eq!(unconfirmed(&raised.changes, &[]), 1);
    let lowered = plan(&current, &map(json!({key: 1})), TABLE).unwrap();
    assert_eq!(unconfirmed(&lowered.changes, &[]), 0);
    let mut named = std::collections::BTreeMap::new();
    named.insert(key.to_owned(), json!("many"));
    assert_eq!(
        Settings::from_values(&named).production_confirm_threshold(),
        1
    );
}

/// How the side panels stand follows from this device's screen (UX-002): kept with the settings,
/// in no settings file, and left by a reset. A width that no panel has is refused.
#[test]
fn the_side_panels_are_kept_on_this_device_alone() {
    covers!("LOC-045");
    let mut settings = Settings::default();
    let stand = json!({
        "medium": {"navigator": {}, "inspector": {"width": 300}},
        "expanded": {"navigator": {"open": false}, "inspector": {"open": true, "width": 412}},
        "wide": {"navigator": {}, "inspector": {}},
    });
    settings.set("appearance.panels", &stand).unwrap();
    assert_eq!(settings.get("appearance.panels").unwrap(), stand);
    assert_eq!(Settings::from_values(&settings.to_values()), settings);
    assert!(!export(&settings, &[]).contains("panels"));
    let file = map(json!({"appearance.panels": {"wide": {"inspector": {"width": 900}}}}));
    let planned = plan(&settings, &file, TABLE).unwrap();
    assert_eq!(planned.after.panels, settings.panels);
    assert!(planned.changes.is_empty());
    settings.reset(None);
    assert_eq!(settings.panels.expanded.inspector.width, Some(412));
    for width in [json!(0), json!(9_999), json!(-1), json!("wide")] {
        let wrong = json!({"expanded": {"inspector": {"width": width}}});
        let error = settings.set("appearance.panels", &wrong).unwrap_err();
        assert_eq!(error.code(), INVALID_VALUE);
    }
    assert_eq!(settings.panels.expanded.inspector.width, Some(412));
}

/// Whether first run was left is a fact about this device (UX-165): off by default, never
/// written to a settings file nor taken from one, and kept by a reset.
#[test]
fn first_run_completed_is_device_local() {
    covers!("LOC-045", "LOC-046", "UX-165");
    let defaults = Settings::default();
    assert_eq!(
        defaults.get("behavior.first_run_completed").unwrap(),
        json!(false)
    );
    let row = TABLE
        .iter()
        .find(|setting| setting.key == "behavior.first_run_completed")
        .unwrap();
    assert!(row.device_local);
    assert_eq!(
        TABLE.iter().filter(|setting| setting.device_local).count(),
        2,
        "only first run and the side panels are device-local"
    );
    let mut settings = Settings::default();
    settings
        .set("behavior.first_run_completed", &json!(true))
        .unwrap();
    // Kept in the store with the other settings.
    assert_eq!(
        Settings::from_values(&settings.to_values()),
        settings,
        "it lasts across runs"
    );
    // Not in an exported file.
    let text = export(&settings, &[]);
    assert!(!text.contains("first_run"), "{text}");
    // Not taken from a file that holds it, and not counted as unknown either.
    let planned = plan(
        &Settings::default(),
        &map(json!({"behavior.first_run_completed": true})),
        TABLE,
    )
    .unwrap();
    assert!(!planned.after.first_run_completed);
    assert!(planned.changes.is_empty());
    assert_eq!(planned.unknown, 0);
    // A reset of its section or of everything leaves it.
    settings.reset(Some(Section::Behavior));
    settings.reset(None);
    assert!(settings.first_run_completed);
    let error = settings
        .set("behavior.first_run_completed", &json!("yes"))
        .unwrap_err();
    assert_eq!(error.code(), INVALID_VALUE);
}

/// A value that does not fit its setting is refused with the setting named, and nothing
/// changes.
#[test]
fn a_value_that_does_not_fit_is_refused_and_changes_nothing() {
    covers!("LOC-046");
    let mut settings = Settings::default();
    for (key, value) in [
        ("appearance.theme", json!("purple")),
        ("appearance.theme", json!(1)),
        ("appearance.scale_percent", json!(79)),
        ("appearance.scale_percent", json!(201)),
        ("appearance.clock", json!("13h")),
        ("behavior.emulator_hub_port", json!(0)),
        ("behavior.emulator_hub_port", json!(70_000)),
        ("behavior.find_emulators_at_start", json!("yes")),
        ("network.retry_attempts", json!(0)),
        ("network.retry_attempts", json!(11)),
        ("network.retry_attempts", json!("5")),
    ] {
        let error = settings.set(key, &value).unwrap_err();
        assert_eq!(error.code(), INVALID_VALUE, "{key} {value}");
        assert_eq!(error.category(), Category::InvalidInput);
        assert_eq!(
            error.fact("setting").and_then(|fact| fact.as_text()),
            Some(key)
        );
    }
    assert_eq!(settings, Settings::default());
    settings.set("appearance.clock", &json!("24h")).unwrap();
    assert_eq!(settings.clock, ClockFormat::TwentyFourHour);
    settings
        .set("appearance.scale_percent", &json!(200))
        .unwrap();
    assert_eq!(settings.scale_percent, 200);
}

/// A setting this build does not know survives a round trip through the stored values, and a
/// stored value that does not fit leaves the default without losing the others.
#[test]
fn unknown_settings_are_kept_and_a_bad_value_does_not_spoil_the_rest() {
    covers!("LOC-045");
    let stored = map(json!({
        "appearance.theme": "dark",
        "appearance.density": "enormous",
        "later.feature": {"on": true},
    }));
    let settings = Settings::from_values(&stored);
    assert_eq!(settings.theme, Theme::Dark);
    assert_eq!(settings.density, super::Density::Comfortable);
    assert_eq!(settings.unknown(), 1);
    let again = settings.to_values();
    assert_eq!(again["later.feature"], json!({"on": true}));
    assert_eq!(again["appearance.theme"], json!("dark"));
    assert_eq!(again["appearance.density"], json!("comfortable"));
}

/// Resetting one section leaves the other, and unknown settings stay (LOC-051).
#[test]
fn reset_sets_one_section_or_every_setting_to_its_default() {
    covers!("LOC-046");
    let mut settings = Settings::from_values(&map(json!({
        "appearance.theme": "dark",
        "behavior.find_emulators_at_start": false,
        "later.feature": 1,
    })));
    settings.reset(Some(Section::Appearance));
    assert_eq!(settings.theme, Theme::System);
    assert!(!settings.find_emulators_at_start);
    settings.reset(None);
    assert!(settings.find_emulators_at_start);
    assert_eq!(settings.unknown(), 1);
}

/// The file has its header and the settings section, and reads back as the same settings.
#[test]
fn an_exported_file_has_its_header_and_reads_back_as_the_same_settings() {
    covers!("LOC-045");
    let mut settings = Settings::default();
    settings.set("appearance.theme", &json!("light")).unwrap();
    settings
        .set("behavior.emulator_ui_port", &json!(4001))
        .unwrap();
    let text = export(&settings, &[]);
    let file: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(file["firecraft"], "settings");
    assert_eq!(file["formatVersion"], 2);
    let members: Vec<&String> = file.as_object().unwrap().keys().collect();
    assert_eq!(
        members,
        ["connections", "firecraft", "formatVersion", "settings"]
    );
    assert_eq!(file["connections"], json!([]));
    let read = read_file(&text).unwrap();
    assert!(read.skipped.is_empty());
    assert_eq!(read.unknown_sections, 0);
    let after = plan(&Settings::default(), &read.settings.unwrap(), TABLE)
        .unwrap()
        .after;
    assert_eq!(after, settings);
}

/// Every refusal of SEC-061 and LOC-045, none of which quotes the file.
#[test]
fn a_file_that_is_too_large_too_deep_of_another_kind_or_newer_is_refused() {
    covers!("SEC-061", "LOC-045");
    let secret = "do-not-quote-me";
    let deep = format!(
        r#"{{"firecraft":"settings","formatVersion":1,"x":{}{}}}"#,
        "[".repeat(MAX_FILE_DEPTH),
        "]".repeat(MAX_FILE_DEPTH)
    );
    let shallow = format!(
        r#"{{"firecraft":"settings","formatVersion":1,"x":{}{}}}"#,
        "[".repeat(MAX_FILE_DEPTH - 1),
        "]".repeat(MAX_FILE_DEPTH - 1)
    );
    assert!(read_file(&shallow).is_ok());
    let large = format!(
        r#"{{"firecraft":"settings","formatVersion":1,"x":"{}"}}"#,
        "a".repeat(MAX_FILE_BYTES)
    );
    let cases: Vec<(String, firecraft_model::ErrorCode)> = vec![
        (large, FILE_TOO_LARGE),
        (deep, FILE_TOO_DEEP),
        (format!("{{\"{secret}\""), FILE_NOT_JSON),
        (
            format!(r#"{{"firecraft":"settings","formatVersion":1,"{secret}":1,"{secret}":2}}"#),
            FILE_NOT_JSON,
        ),
        (format!(r#"["{secret}"]"#), FILE_OTHER_KIND),
        (
            format!(r#"{{"firecraft":"{secret}","formatVersion":1}}"#),
            FILE_OTHER_KIND,
        ),
        (r#"{"formatVersion":1}"#.to_owned(), FILE_OTHER_KIND),
        (r#"{"firecraft":"settings"}"#.to_owned(), FILE_NO_VERSION),
        (
            r#"{"firecraft":"settings","formatVersion":"1"}"#.to_owned(),
            FILE_NO_VERSION,
        ),
        (
            r#"{"firecraft":"settings","formatVersion":0}"#.to_owned(),
            FILE_NO_VERSION,
        ),
        (
            r#"{"firecraft":"settings","formatVersion":3}"#.to_owned(),
            FILE_NEWER,
        ),
        (
            r#"{"firecraft":"settings","formatVersion":1,"manifest":{}}"#.to_owned(),
            FILE_MANIFEST,
        ),
        (
            r#"{"firecraft":"settings","formatVersion":1,"settings":[1]}"#.to_owned(),
            FILE_INVALID_SECTION,
        ),
    ];
    for (text, code) in cases {
        let error = read_file(&text).unwrap_err();
        assert_eq!(
            error.code(),
            code,
            "{}",
            text.chars().take(80).collect::<String>()
        );
        assert!(!error.to_string().contains(secret), "{error}");
    }
    let newer = read_file(r#"{"firecraft":"settings","formatVersion":7}"#).unwrap_err();
    assert_eq!(newer.category(), Category::Unsupported);
    assert_eq!(
        newer.fact("found"),
        Some(firecraft_model::FactValue::Unsigned(7))
    );
}

/// Sections of LOC-045 that this build does not read are named as skipped; other members are
/// counted, never quoted. `connections` is read.
#[test]
fn sections_this_build_does_not_read_are_named_and_others_counted() {
    covers!("LOC-045");
    let read = read_file(
        r#"{"firecraft":"settings","formatVersion":1,"settings":{},"connections":[],
            "bookmarks":[],"fromTheFuture":{}}"#,
    )
    .unwrap();
    assert_eq!(read.skipped, ["bookmarks"]);
    assert_eq!(read.unknown_sections, 1);
    assert_eq!(read.settings, Some(BTreeMap::new()));
    assert_eq!(read.connections, Some(Vec::new()));
}

/// An import lists the settings it changes; a setting that weakens a protection must be
/// confirmed on its own, and a change in the other direction need not be (SEC-065).
#[test]
fn a_weakening_change_is_listed_and_counted_until_confirmed_on_its_own() {
    covers!("SEC-065");
    // The table of M1 has no weakening setting; this one stands for those of later stages.
    let table: Vec<Setting> = TABLE
        .iter()
        .map(|setting| Setting {
            weakens: (setting.key == "behavior.find_emulators_at_start")
                .then_some((|_from: &Value, to: &Value| to == &json!(true)) as super::Weakens),
            ..*setting
        })
        .collect();
    let mut current = Settings::default();
    current
        .set("behavior.find_emulators_at_start", &json!(false))
        .unwrap();
    let incoming = map(json!({
        "behavior.find_emulators_at_start": true,
        "appearance.theme": "dark",
        "appearance.density": "comfortable",
    }));
    let planned = plan(&current, &incoming, &table).unwrap();
    let changed: Vec<(&str, bool)> = planned
        .changes
        .iter()
        .map(|change| (change.key, change.weakens))
        .collect();
    assert_eq!(
        changed,
        [
            ("appearance.theme", false),
            ("behavior.find_emulators_at_start", true)
        ]
    );
    assert_eq!(unconfirmed(&planned.changes, &[]), 1);
    assert_eq!(
        unconfirmed(&planned.changes, &["appearance.theme".to_owned()]),
        1
    );
    assert_eq!(
        unconfirmed(
            &planned.changes,
            &["behavior.find_emulators_at_start".to_owned()]
        ),
        0
    );
    // Back to the safer value: nothing to confirm.
    let safer = plan(
        &planned.after,
        &map(json!({"behavior.find_emulators_at_start": false})),
        &table,
    )
    .unwrap();
    assert_eq!(unconfirmed(&safer.changes, &[]), 0);
    // A value that does not fit refuses the whole file.
    let bad = plan(&current, &map(json!({"appearance.theme": 3})), &table).unwrap_err();
    assert_eq!(bad.code(), INVALID_VALUE);
}

/// Whatever a file holds, an import leaves in the settings only the keys that were stored before
/// it and the keys this build knows: a setting this build does not know is never taken from a
/// file (SEC-065, LOC-045).
mod properties {
    use std::collections::{BTreeMap, BTreeSet};

    use firecraft_testkit::covers;
    use firecraft_testkit::property::proptest::prelude::*;
    use firecraft_testkit::property::{config, hostile_text};
    use serde_json::{Value, json};

    use super::super::{Settings, TABLE, plan};

    /// A key: one of the table's, one a later build might add, or any text.
    fn key() -> impl Strategy<Value = String> {
        prop_oneof![
            (0..TABLE.len()).prop_map(|index| TABLE[index].key.to_owned()),
            prop::sample::select(vec![
                "safety.production_confirmation_threshold",
                "safety.skip_release_check",
                "later.feature",
            ])
            .prop_map(str::to_owned),
            hostile_text(24),
        ]
    }

    /// A value that fits some setting of the table, or none.
    fn value() -> impl Strategy<Value = Value> {
        prop_oneof![
            prop::sample::select(vec![
                json!("dark"),
                json!("system"),
                json!("compact"),
                json!("24h"),
                json!("utc"),
                json!(100),
                json!(4401),
                json!(true),
                json!(0),
                json!(null),
                json!({"nested": [1, 2]}),
            ]),
            any::<i64>().prop_map(Value::from),
        ]
    }

    fn values() -> impl Strategy<Value = BTreeMap<String, Value>> {
        prop::collection::btree_map(key(), value(), 0..8)
    }

    proptest! {
        #![proptest_config(config(512))]

        #[test]
        fn an_import_keeps_only_the_stored_keys_and_those_this_build_knows(
            stored in values(),
            incoming in values(),
        ) {
            covers!(P: "SEC-065", "LOC-045");
            let current = Settings::from_values(&stored);
            let before: BTreeSet<String> = current.to_values().into_keys().collect();
            let known: BTreeSet<String> =
                TABLE.iter().map(|setting| setting.key.to_owned()).collect();
            if let Ok(planned) = plan(&current, &incoming, TABLE) {
                for key in planned.after.to_values().into_keys() {
                    prop_assert!(
                        before.contains(&key) || known.contains(&key),
                        "an imported key this build does not know was kept"
                    );
                }
            }
        }
    }
}

/// How the connection switcher groups connections is a setting like the others: `groups` by
/// default, `credential` the other choice, anything else refused with the setting named, reset
/// with its section, and exported and imported (CON-108, LOC-045, LOC-046).
#[test]
fn the_switchers_grouping_is_a_setting_exported_and_imported() {
    covers!("LOC-045", "LOC-046", "CON-108");
    let defaults = Settings::default();
    assert_eq!(
        defaults.get("interface.switcher_grouping").unwrap(),
        json!("groups")
    );
    let row = TABLE
        .iter()
        .find(|setting| setting.key == "interface.switcher_grouping")
        .unwrap();
    assert_eq!(row.section, Section::Interface);
    assert!(!row.device_local);
    let mut settings = Settings::default();
    settings
        .set("interface.switcher_grouping", &json!("credential"))
        .unwrap();
    assert_eq!(
        settings.switcher_grouping,
        super::SwitcherGrouping::Credential
    );
    let refused = settings
        .set("interface.switcher_grouping", &json!("project"))
        .unwrap_err();
    assert_eq!(refused.code(), INVALID_VALUE);
    assert_eq!(
        refused.fact("setting").and_then(|fact| fact.as_text()),
        Some("interface.switcher_grouping")
    );
    // Stored, exported and read back.
    assert_eq!(Settings::from_values(&settings.to_values()), settings);
    let text = export(&settings, &[]);
    let file: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        file["settings"]["interface.switcher_grouping"],
        "credential"
    );
    let read = read_file(&text).unwrap();
    let planned = plan(&Settings::default(), &read.settings.unwrap(), TABLE).unwrap();
    assert_eq!(
        planned.after.switcher_grouping,
        super::SwitcherGrouping::Credential
    );
    // A reset of its section brings the default back and leaves the others.
    settings.set("appearance.theme", &json!("dark")).unwrap();
    settings.reset(Some(Section::Interface));
    assert_eq!(settings.switcher_grouping, super::SwitcherGrouping::Groups);
    assert_eq!(settings.theme, Theme::Dark);
}

/// Where toasts appear, how long they stay and whether successes are told are settings like the
/// others, each within its own values.
#[test]
fn the_settings_of_toasts_are_exported_and_imported_within_their_ranges() {
    covers!("LOC-045", "LOC-046");
    let mut settings = Settings::default();
    for (key, default, chosen, wrong) in [
        (
            "interface.toast_position",
            json!("bottom_right"),
            json!("top_left"),
            json!("center"),
        ),
        ("interface.toast_seconds", json!(6), json!(30), json!(31)),
        ("interface.toast_seconds", json!(30), json!(4), json!(3)),
        (
            "interface.success_toasts",
            json!(true),
            json!(false),
            json!("no"),
        ),
        ("interface.cost_meter", json!(true), json!(false), json!(0)),
    ] {
        assert_eq!(settings.get(key).unwrap(), default);
        settings.set(key, &chosen).unwrap();
        let refused = settings.set(key, &wrong).unwrap_err();
        assert_eq!(refused.code(), INVALID_VALUE);
        assert_eq!(settings.get(key).unwrap(), chosen, "{key}");
    }
    let read = read_file(&export(&settings, &[])).unwrap();
    let planned = plan(&Settings::default(), &read.settings.unwrap(), TABLE).unwrap();
    assert_eq!(planned.after, settings);
    settings.reset(Some(Section::Interface));
    assert_eq!(settings, Settings::default());
}

/// No proxy is used until the user turns one on (SEC-028): this build has no setting that turns
/// one on, and a proxy named in an imported settings file, or stored by another version, takes no
/// effect here: it is not among the settings this build applies, and an import leaves it out.
/// The adapter's own contract test shows that a proxy named by the environment takes no effect
/// either (`firecraft-platform-native`, `proxy_variables_take_no_effect`).
#[test]
fn no_setting_turns_a_proxy_on() {
    covers!("SEC-028");
    assert!(
        TABLE
            .iter()
            .all(|setting| !setting.key.to_ascii_lowercase().contains("proxy")),
        "a proxy setting arrives with SEC-123"
    );
    let named = map(json!({
        "network.proxy": "http://127.0.0.1:3128",
        "network.proxy_enabled": true,
    }));
    let planned = plan(&Settings::default(), &named, TABLE).unwrap();
    assert!(planned.changes.is_empty());
    assert_eq!(planned.unknown, 2);
    assert_eq!(planned.after, Settings::default());
    // Stored by a newer version, it is kept as it was and never read as a setting of this build.
    let stored = Settings::from_values(&named);
    assert_eq!(stored.unknown(), 2);
    assert!(stored.get("network.proxy").is_err());
}

/// The schema kept in the repository, read when the test is built.
const KEPT_SCHEMA: &str = include_str!("../../../../docs/formats/settings-v2.schema.json");

/// The schema of version 1, kept as the proof of what a file of version 1 is (LOC-071).
const VERSION_1_SCHEMA: &str = include_str!("../../../../docs/formats/settings-v1.schema.json");

/// LOC-045, LOC-071: the JSON Schema kept at `docs/formats/settings-v2.schema.json` is the one
/// the code generates. When a setting changes, write the file again from the text this test
/// prints.
#[test]
fn the_kept_schema_of_the_settings_file_is_the_one_the_code_generates() {
    covers!("LOC-045", "LOC-071");
    let generated = format!(
        "{}\n",
        serde_json::to_string_pretty(&file_schema()).unwrap()
    );
    assert!(
        KEPT_SCHEMA.replace("\r\n", "\n") == generated,
        "{} differs from what the code generates; it should read:\n{generated}",
        super::FILE_SCHEMA_PATH
    );
}

/// LOC-071: version 2 differs from version 1 only in the members of a connection, the six it
/// adds, and admits no other; the schema of version 1 stays as it was written.
#[test]
fn version_2_adds_six_members_of_a_connection_to_version_1() {
    covers!("LOC-071");
    let version_1: Value = serde_json::from_str(VERSION_1_SCHEMA).unwrap();
    let version_2 = file_schema();
    assert_eq!(
        version_1["properties"]["formatVersion"],
        json!({ "const": 1 })
    );
    assert_eq!(
        version_2["properties"]["formatVersion"],
        json!({ "const": 2 })
    );
    let members = |schema: &Value| -> Vec<String> {
        let item = &schema["properties"]["connections"]["items"];
        assert_eq!(item["additionalProperties"], json!(false));
        item["properties"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect()
    };
    let (old, new) = (members(&version_1), members(&version_2));
    assert_eq!(old.len(), 15);
    let mut added: Vec<&str> = new
        .iter()
        .filter(|member| !old.contains(member))
        .map(String::as_str)
        .collect();
    added.sort_unstable();
    let mut expected = crate::connections::transfer::VERSION_2_MEMBERS;
    expected.sort_unstable();
    assert_eq!(added, expected);
    assert!(old.iter().all(|member| new.contains(member)));
    for member in &old {
        assert_eq!(
            version_1["properties"]["connections"]["items"]["properties"][member],
            version_2["properties"]["connections"]["items"]["properties"][member],
            "{member}"
        );
    }
}

/// Whether `value` fits `schema`, for the few keywords the settings' schemas use.
fn fits(schema: &Value, value: &Value) -> bool {
    let typed = match schema.get("type").and_then(Value::as_str) {
        Some("string") => value.is_string(),
        Some("integer") => value.is_u64() || value.is_i64(),
        Some("boolean") => value.is_boolean(),
        Some("object") => value.is_object(),
        _ => true,
    };
    let listed = schema
        .get("enum")
        .and_then(Value::as_array)
        .is_none_or(|values| values.contains(value));
    let constant = schema.get("const").is_none_or(|constant| constant == value);
    let one_of = schema
        .get("oneOf")
        .and_then(Value::as_array)
        .is_none_or(|options| options.iter().filter(|option| fits(option, value)).count() == 1);
    let at_least = schema
        .get("minimum")
        .and_then(Value::as_i64)
        .is_none_or(|minimum| value.as_i64().is_some_and(|value| value >= minimum));
    let at_most = schema
        .get("maximum")
        .and_then(Value::as_i64)
        .is_none_or(|maximum| value.as_i64().is_some_and(|value| value <= maximum));
    let characters = |member: &str| schema.get(member).and_then(Value::as_u64);
    let text = value.as_str().unwrap_or_default().chars().count() as u64;
    let least = characters("minLength").is_none_or(|least| text >= least);
    let most = characters("maxLength").is_none_or(|most| text <= most);
    typed && listed && constant && one_of && at_least && at_most && least && most
}

/// LOC-045: what the schema states is what the code reads and writes: a file exported with the
/// defaults fits it, every setting a file may hold is named, no device-local one is, every value
/// a setting accepts fits its schema and a value it refuses does not.
#[test]
fn the_schema_states_what_the_settings_file_holds() {
    covers!("LOC-045");
    let schema = file_schema();
    let exported: Value = serde_json::from_str(&export(&Settings::default(), &[])).unwrap();
    for (member, value) in exported.as_object().unwrap() {
        assert!(fits(&schema["properties"][member], value), "{member}");
    }
    let properties = schema["properties"]["settings"]["properties"]
        .as_object()
        .unwrap();
    for setting in TABLE {
        assert_eq!(
            properties.contains_key(setting.key),
            !setting.device_local,
            "{}",
            setting.key
        );
    }
    for (key, value) in exported["settings"].as_object().unwrap() {
        assert!(fits(&properties[key], value), "{key}: {value}");
    }
    let candidates = [
        json!("system"),
        json!("light"),
        json!("dark"),
        json!("compact"),
        json!("full"),
        json!("reduced"),
        json!("utc"),
        json!("12h"),
        json!("24h"),
        json!("groups"),
        json!("credential"),
        json!("other"),
        json!("none"),
        json!("as_stored"),
        json!("locale"),
        json!("interface"),
        json!("custom"),
        json!(""),
        json!("x".repeat(40)),
        json!("x".repeat(41)),
        json!("x".repeat(64)),
        json!("x".repeat(65)),
        json!(0),
        json!(1),
        json!(6),
        json!(7),
        json!(8),
        json!(12),
        json!(13),
        json!(40),
        json!(41),
        json!(64),
        json!(79),
        json!(80),
        json!(200),
        json!(201),
        json!(4000),
        json!(65535),
        json!(65536),
        json!(true),
        json!(null),
    ];
    for (key, property) in properties {
        for candidate in &candidates {
            let accepted = Settings::default().set(key, candidate).is_ok();
            assert_eq!(fits(property, candidate), accepted, "{key}: {candidate}");
        }
    }
    assert_eq!(schema["not"], json!({ "required": ["manifest"] }));
}

/// The ten settings of saved data, with the defaults and ranges of their rows (LOC-044), each
/// shown in Settings → Data.
#[test]
fn the_settings_of_saved_data_have_their_defaults_and_ranges() {
    covers!("LOC-044");
    type Row = (&'static str, Value, Option<(u64, u64)>);
    let rows: [Row; 10] = [
        ("retention.query_history_days", json!(30), Some((1, 365))),
        (
            "retention.query_history_items",
            json!(100),
            Some((10, 1000)),
        ),
        ("retention.known_names_days", json!(30), Some((1, 365))),
        ("retention.activity_days", json!(30), Some((1, 365))),
        ("retention.activity_mib", json!(500), Some((10, 10_000))),
        ("retention.usage_history_days", json!(30), Some((1, 365))),
        ("undo.capture", json!(true), None),
        ("undo.capture_items", json!(500), Some((1, 10_000))),
        ("undo.capture_mib", json!(32), Some((1, 1024))),
        ("store.size_limit_mib", json!(1024), Some((64, 1_048_576))),
    ];
    let defaults = Settings::default();
    for (key, default, range) in rows {
        let row = super::find(key).unwrap();
        assert_eq!(row.section, Section::Data, "{key}");
        assert!(!row.device_local, "{key}");
        assert_eq!(defaults.get(key).unwrap(), default, "{key}");
        let mut settings = Settings::default();
        // The size limit is raised first, so that the capture rule never decides here.
        settings
            .set("store.size_limit_mib", &json!(1_048_576))
            .unwrap();
        if let Some((min, max)) = range {
            settings.set(key, &json!(min)).unwrap();
            settings.set(key, &json!(max)).unwrap();
            assert_eq!(settings.get(key).unwrap(), json!(max), "{key}");
            for refused in [
                json!(min.saturating_sub(1)),
                json!(max.saturating_add(1)),
                json!("7"),
                json!(1.5),
            ] {
                let error = settings.set(key, &refused).unwrap_err();
                assert_eq!(error.code(), INVALID_VALUE, "{key} {refused}");
                assert_eq!(settings.get(key).unwrap(), json!(max), "nothing changes");
            }
        } else {
            settings.set(key, &json!(false)).unwrap();
            assert_eq!(
                settings.set(key, &json!(0)).unwrap_err().code(),
                INVALID_VALUE
            );
        }
        // In the file's schema with the same range.
        let schema = file_schema();
        let shown = &schema["properties"]["settings"]["properties"][key];
        match range {
            Some((min, max)) => {
                assert_eq!(shown["minimum"], json!(min), "{key}");
                assert_eq!(shown["maximum"], json!(max), "{key}");
            }
            None => assert_eq!(shown["type"], "boolean"),
        }
    }
    // A reset of Data brings each back.
    let mut settings = Settings::default();
    settings.set("retention.activity_days", &json!(3)).unwrap();
    settings.reset(Some(Section::Data));
    assert_eq!(settings, Settings::default());
    let policy = defaults.data.policy(super::TimeZone::Utc);
    assert_eq!(policy, firecraft_store::retention::Policy::default());
    assert_eq!(
        defaults.data.policy(super::TimeZone::System).offset_minutes,
        None
    );
}

/// `undo.capture_mib` is at most half of `store.size_limit_mib`: a value of either that breaks
/// this is refused and changes nothing, and so is an import, which applies neither (LOC-044).
#[test]
fn the_capture_limit_is_at_most_half_of_the_size_limit() {
    covers!("LOC-044");
    let mut settings = Settings::default();
    settings.set("store.size_limit_mib", &json!(64)).unwrap();
    let refused = settings.set("undo.capture_mib", &json!(33)).unwrap_err();
    assert_eq!(refused.code(), INVALID_VALUE);
    assert_eq!(
        refused
            .fact("setting")
            .and_then(|fact| fact.as_text().map(str::to_owned)),
        Some(String::from("undo.capture_mib"))
    );
    settings.set("undo.capture_mib", &json!(32)).unwrap();
    let refused = settings
        .set("store.size_limit_mib", &json!(63))
        .unwrap_err();
    assert_eq!(refused.code(), INVALID_VALUE);
    settings.set("store.size_limit_mib", &json!(100)).unwrap();
    let refused = settings.set("undo.capture_mib", &json!(51)).unwrap_err();
    assert_eq!(
        refused
            .fact("setting")
            .and_then(|fact| fact.as_text().map(str::to_owned)),
        Some(String::from("undo.capture_mib"))
    );
    assert_eq!(settings.get("undo.capture_mib").unwrap(), json!(32));
    settings.set("store.size_limit_mib", &json!(64)).unwrap();

    // An import may change both, in any order of its keys; one that breaks the rule applies
    // neither.
    let current = Settings::default();
    let raised = plan(
        &current,
        &map(json!({"undo.capture_mib": 600, "store.size_limit_mib": 1200})),
        TABLE,
    )
    .unwrap();
    assert_eq!(raised.after.get("undo.capture_mib").unwrap(), json!(600));
    let mut high = Settings::default();
    high.set("store.size_limit_mib", &json!(2048)).unwrap();
    high.set("undo.capture_mib", &json!(1000)).unwrap();
    let lowered = plan(
        &high,
        &map(json!({"undo.capture_mib": 20, "store.size_limit_mib": 64})),
        TABLE,
    )
    .unwrap();
    assert_eq!(
        lowered.after.get("store.size_limit_mib").unwrap(),
        json!(64)
    );
    let broken = plan(
        &current,
        &map(json!({"undo.capture_mib": 100, "store.size_limit_mib": 128})),
        TABLE,
    )
    .unwrap_err();
    assert_eq!(broken.code(), INVALID_VALUE);
}

/// Which changes of the settings of saved data an import lists for confirmation (SEC-065):
/// every change of a retention period, turning capture off, and lowering a capture or size
/// limit; turning capture on and raising a limit are not.
#[test]
fn the_settings_of_saved_data_weaken_as_their_rows_say() {
    covers!("SEC-065");
    let current = Settings::default();
    let incoming = map(json!({
        "retention.activity_days": 60,
        "retention.known_names_days": 7,
        "undo.capture": false,
        "undo.capture_items": 100,
        "undo.capture_mib": 64,
        "store.size_limit_mib": 512,
    }));
    let planned = plan(&current, &incoming, TABLE).unwrap();
    let weakening: Vec<(&str, bool)> = planned
        .changes
        .iter()
        .map(|change| (change.key, change.weakens))
        .collect();
    assert_eq!(
        weakening,
        [
            ("retention.known_names_days", true),
            ("retention.activity_days", true),
            ("undo.capture", true),
            ("undo.capture_items", true),
            ("undo.capture_mib", false),
            ("store.size_limit_mib", true),
        ]
    );
    let back = plan(
        &planned.after,
        &map(json!({"undo.capture": true, "store.size_limit_mib": 2048})),
        TABLE,
    )
    .unwrap();
    assert_eq!(unconfirmed(&back.changes, &[]), 0);
}

/// UX-209: the preview of a document holds no more than it may, travels with the settings file,
/// and is printed without the fields it names (SEC-091).
#[test]
fn the_preview_of_a_document_is_bounded_exported_and_not_printed() {
    covers!("LOC-045", "SEC-091");
    const KEY: &str = "appearance.record_preview";
    let mut settings = Settings::default();
    assert_eq!(settings.get(KEY).unwrap(), json!("none"));
    for refused in [
        json!("some"),
        json!({"fields": []}),
        json!({"fields": ["a", "b..c"]}),
        json!({"fields": vec!["a"; 51]}),
        json!({"fields": ["x".repeat(2_001)]}),
        json!({"template": ""}),
        json!({"template": "x".repeat(2_001)}),
        json!({"template": "a", "fields": ["b"]}),
    ] {
        assert!(settings.set(KEY, &refused).is_err(), "{refused:.60}");
        assert_eq!(settings, Settings::default());
    }
    for taken in [
        json!("whole"),
        json!({"fields": ["salary", "`a b`.c"]}),
        json!({"template": "{salary} {$id}"}),
    ] {
        settings.set(KEY, &taken).unwrap();
        let file: Value =
            serde_json::from_str(&super::file_of(Some(&settings), None, None)).unwrap();
        assert_eq!(file["settings"][KEY], taken);
        assert!(!format!("{settings:?}").contains("salary"));
    }
}

/// UX-212, UX-346, UX-201, UX-204, ARC-094: how values are shown, with the defaults and ranges of
/// their rows. Each travels in a settings file, a store written before they existed opens with
/// their defaults, and one bad value leaves its own default only.
#[test]
fn how_values_are_shown_has_its_defaults_and_ranges_and_travels() {
    covers!("UX-212", "ARC-094", "LOC-045");
    let rows = [
        (
            "data_font",
            json!("monospace"),
            json!("interface"),
            vec![json!("serif")],
        ),
        (
            "data_text_size",
            json!(14),
            json!(16),
            vec![json!(13), json!("14"), json!(18)],
        ),
        ("grid_lines", json!(true), json!(false), vec![json!(1)]),
        (
            "fixed_column_width",
            json!(false),
            json!(true),
            vec![json!("on")],
        ),
        (
            "column_width",
            json!(160),
            json!(480),
            vec![json!(63), json!(481), json!(99.5)],
        ),
        (
            "inline_previews",
            json!(true),
            json!(false),
            vec![json!(null)],
        ),
        (
            "timestamp_format",
            json!("iso_8601"),
            json!("custom"),
            vec![json!("unix")],
        ),
        (
            "timestamp_pattern",
            json!("yyyy-MM-dd HH:mm:ss.SSSSSS"),
            json!("dd.MM.yyyy 'at' HH:mm"),
            vec![
                json!(""),
                json!("  "),
                json!("y".repeat(65)),
                json!("yyyy\u{202e}MM"),
            ],
        ),
        (
            "number_grouping",
            json!(false),
            json!(true),
            vec![json!("locale")],
        ),
        (
            "fraction_digits",
            json!("as_stored"),
            json!(6),
            vec![json!(7), json!(-1), json!("2")],
        ),
        (
            "geopoint_format",
            json!("decimal"),
            json!("degrees_minutes_seconds"),
            vec![json!("dms")],
        ),
        (
            "id_length",
            json!("none"),
            json!(8),
            vec![json!(7), json!(41), json!(null)],
        ),
        ("string_quotes", json!(false), json!(true), vec![json!(0)]),
        (
            "empty_string_label",
            json!("\"\""),
            json!("(empty)"),
            vec![json!(""), json!("x".repeat(41)), json!("a\nb")],
        ),
        (
            "digit_grouping",
            json!("locale"),
            json!("none"),
            vec![json!(true)],
        ),
    ];
    assert_eq!(rows.len(), super::display::ROWS.len());
    let mut changed = Settings::default();
    for (name, default, other, refused) in &rows {
        let key = format!("appearance.{name}");
        assert_eq!(super::find(&key).unwrap().section, Section::Appearance);
        assert_eq!(&changed.get(&key).unwrap(), default, "{key}");
        for value in refused {
            let error = changed.set(&key, value).unwrap_err();
            assert_eq!(error.code(), INVALID_VALUE, "{key}: {value}");
            assert_eq!(
                error.fact("setting").and_then(|fact| fact.as_text()),
                Some(key.as_str())
            );
            assert_eq!(&changed.get(&key).unwrap(), default, "{key}");
        }
        changed.set(&key, other).unwrap();
        assert_eq!(&changed.get(&key).unwrap(), other, "{key}");
    }
    // Through a settings file into other settings, and through what the store holds.
    let read = read_file(&export(&changed, &[])).unwrap();
    let planned = plan(&Settings::default(), &read.settings.unwrap(), TABLE).unwrap();
    assert_eq!(planned.after, changed);
    assert_eq!(planned.changes.len(), rows.len());
    assert!(planned.changes.iter().all(|change| !change.weakens));
    let mut stored = changed.to_values();
    assert_eq!(Settings::from_values(&stored), changed);
    // As a store was written before these settings existed.
    stored.retain(|key, _| super::display::key(key).is_none());
    assert_eq!(Settings::from_values(&stored), Settings::default());
    let one_bad = map(json!({ "appearance.id_length": 3, "appearance.string_quotes": true }));
    let settings = Settings::from_values(&one_bad);
    assert_eq!(settings.display.id_length, None);
    assert!(settings.display.string_quotes);
    changed.reset(Some(Section::Appearance));
    assert_eq!(changed, Settings::default());
}
