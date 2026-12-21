//! FS-003's judgement over every combination of the three properties it reads, and the console
//! address of CON-115.

use firecraft_clients::ReceivedText;
use firecraft_clients::firestore::{Attribute, DataAccess, DatabaseMode};
use firecraft_model::firestore::Edition;
use firecraft_model::{Category, FactValue, text};
use firecraft_testkit::covers;

use super::{DATABASE_UNSUPPORTED, Property, Received, Unsupported, console_address, judge};

fn editions() -> Vec<Attribute<Edition>> {
    vec![
        Attribute::Known(Edition::Standard),
        Attribute::Known(Edition::Enterprise),
        Attribute::Absent,
        Attribute::Unspecified,
        Attribute::NotKnown(ReceivedText::new("FUTURE_EDITION".to_owned())),
    ]
}

fn modes() -> Vec<Attribute<DatabaseMode>> {
    vec![
        Attribute::Known(DatabaseMode::FirestoreNative),
        Attribute::Known(DatabaseMode::DatastoreMode),
        Attribute::Absent,
        Attribute::Unspecified,
        Attribute::NotKnown(ReceivedText::new("FUTURE_MODE".to_owned())),
    ]
}

fn accesses() -> Vec<Attribute<DataAccess>> {
    vec![
        Attribute::Known(DataAccess::Enabled),
        Attribute::Known(DataAccess::Disabled),
        Attribute::Absent,
        Attribute::Unspecified,
        Attribute::NotKnown(ReceivedText::new("FUTURE_ACCESS".to_owned())),
    ]
}

/// The rule of FS-003 written out once more, case by case, as the row states it.
fn expected(
    edition: &Attribute<Edition>,
    mode: &Attribute<DatabaseMode>,
    access: &Attribute<DataAccess>,
) -> (Edition, Option<Property>) {
    let edition = match edition {
        Attribute::Known(known) => *known,
        _ => Edition::Standard,
    };
    let mode_refused = matches!(
        mode,
        Attribute::Known(DatabaseMode::DatastoreMode) | Attribute::NotKnown(_)
    );
    let access_enabled = match access {
        Attribute::Known(DataAccess::Enabled) => true,
        Attribute::Known(DataAccess::Disabled) | Attribute::NotKnown(_) => false,
        Attribute::Absent | Attribute::Unspecified => edition == Edition::Standard,
    };
    let refused = if mode_refused {
        Some(Property::Mode)
    } else if !access_enabled {
        Some(Property::FirestoreAccess)
    } else {
        None
    };
    (edition, refused)
}

#[test]
fn every_combination_of_the_three_properties_is_judged_as_fs_003_says() {
    covers!("FS-003");
    let mut cases: u32 = 0;
    for edition in editions() {
        for mode in modes() {
            for access in accesses() {
                cases = cases.saturating_add(1);
                let judgement = judge(&edition, &mode, &access);
                let (read_edition, refused) = expected(&edition, &mode, &access);
                assert_eq!(
                    judgement.edition, read_edition,
                    "{edition:?} {mode:?} {access:?}"
                );
                assert_eq!(
                    judgement.unsupported.as_ref().map(|u| u.property),
                    refused,
                    "{edition:?} {mode:?} {access:?}"
                );
                if let Some(unsupported) = &judgement.unsupported {
                    assert_eq!(unsupported.edition, read_edition);
                }
                // Every property absent, unspecified or not known says what it was read as;
                // a known one says nothing.
                let noted = |property| {
                    judgement
                        .read_as
                        .iter()
                        .find(|note| note.property == property)
                        .map(|note| note.read_as.as_str())
                };
                let edition_note = match edition {
                    Attribute::Known(_) => None,
                    _ => Some("STANDARD"),
                };
                assert_eq!(noted(Property::Edition), edition_note);
                let mode_note = match mode {
                    Attribute::Absent | Attribute::Unspecified => Some("FIRESTORE_NATIVE"),
                    _ => None,
                };
                assert_eq!(noted(Property::Mode), mode_note);
                let access_note = match (&access, read_edition) {
                    (Attribute::Absent | Attribute::Unspecified, Edition::Standard) => {
                        Some("DATA_ACCESS_MODE_ENABLED")
                    }
                    (Attribute::Absent | Attribute::Unspecified, Edition::Enterprise) => {
                        Some("DATA_ACCESS_MODE_DISABLED")
                    }
                    _ => None,
                };
                assert_eq!(noted(Property::FirestoreAccess), access_note);
            }
        }
    }
    assert_eq!(cases, 125);
}

#[test]
fn a_database_that_must_not_open_is_refused_naming_the_property_and_its_value() {
    covers!("FS-003");
    // An Enterprise database created with Firestore data access off (KC-470).
    let judgement = judge(
        &Attribute::Known(Edition::Enterprise),
        &Attribute::Known(DatabaseMode::FirestoreNative),
        &Attribute::Known(DataAccess::Disabled),
    );
    let error = judgement.unsupported.unwrap().error();
    assert_eq!(error.category(), Category::Unsupported);
    assert_eq!(error.code(), DATABASE_UNSUPPORTED);
    let fact = |name: &str| error.fact(name);
    assert_eq!(
        fact("property"),
        Some(FactValue::Static(text!("firestoreDataAccessMode")))
    );
    assert_eq!(
        fact("value"),
        Some(FactValue::Static(text!("DATA_ACCESS_MODE_DISABLED")))
    );
    assert_eq!(
        fact("edition"),
        Some(FactValue::Static(text!("ENTERPRISE")))
    );
    assert_eq!(fact("read_as"), None);

    // An absent access mode on an unspecified edition of Datastore mode: the mode decides.
    let judgement = judge(
        &Attribute::Unspecified,
        &Attribute::Known(DatabaseMode::DatastoreMode),
        &Attribute::Absent,
    );
    assert_eq!(
        judgement.unsupported,
        Some(Unsupported {
            property: Property::Mode,
            received: Received::Value(text!("DATASTORE_MODE")),
            read_as: None,
            edition: Edition::Standard,
        })
    );

    // An Enterprise database whose access mode is absent: read as disabled, and the refusal says
    // what it was read as.
    let judgement = judge(
        &Attribute::Known(Edition::Enterprise),
        &Attribute::Absent,
        &Attribute::Absent,
    );
    let error = judgement.unsupported.unwrap().error();
    assert_eq!(
        error.fact("read_as"),
        Some(FactValue::Static(text!("DATA_ACCESS_MODE_DISABLED")))
    );
    assert_eq!(
        error.fact("value"),
        Some(FactValue::Static(text!("absent")))
    );
}

#[test]
fn the_console_address_is_a_constant_and_the_encoded_project_id() {
    covers!("SEC-011");
    assert_eq!(
        console_address("demo-project").as_deref(),
        Some("https://console.firebase.google.com/project/demo-project/firestore")
    );
    // Every byte but the unreserved ones is encoded, so that the ID stays one path segment.
    assert_eq!(
        console_address("a/b?c#d%e").as_deref(),
        Some("https://console.firebase.google.com/project/a%2Fb%3Fc%23d%25e/firestore")
    );
    // Refused as SEC-011 refuses a project ID: empty, longer than 128 bytes, a space, a byte
    // outside printable ASCII.
    assert_eq!(console_address(""), None);
    assert_eq!(console_address(&"p".repeat(129)), None);
    assert!(console_address(&"p".repeat(128)).is_some());
    assert_eq!(console_address("demo project"), None);
    assert_eq!(console_address("démo"), None);
    assert_eq!(console_address("demo\u{7}"), None);
}
