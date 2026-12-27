//! Values that break formatting code and text that must never be obeyed, given to everything that
//! writes a value: nothing panics, each number is written, every setting stays in its range, and
//! no text keeps a character that would misrepresent it.

#![allow(
    clippy::unwrap_used,
    clippy::float_cmp,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use firecraft_model::firestore::{DatabaseName, GeoPoint, Map, Timestamp, Value};
use firecraft_model::must_escape;
use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, hostile_text};
use firecraft_ui_core::appearance::Appearance;
use firecraft_ui_core::data_views::json::fields_text;
use firecraft_ui_core::data_views::settings::{
    DisplaySettings, FractionDigits, GeopointFormat, TimestampFormat,
};
use firecraft_ui_core::data_views::value::{ShowContext, full_text, show};
use firecraft_ui_core::tokens::scale;

/// Values that break floating-point code.
const HOSTILE: [f32; 10] = [
    f32::NAN,
    f32::INFINITY,
    f32::NEG_INFINITY,
    -1.0,
    -0.0,
    0.0,
    f32::MIN_POSITIVE,
    1e-30,
    1e30,
    f32::MAX,
];

#[test]
fn a_hostile_scale_stays_in_its_range() {
    covers!("ARC-004");
    let range = scale::MIN..=scale::MAX;
    for asked in HOSTILE {
        let mut appearance = Appearance {
            scale: asked,
            ..Appearance::default()
        };
        assert!(range.contains(&appearance.clamped_scale()), "{asked}");
        appearance.zoom_in();
        assert!(range.contains(&appearance.clamped_scale()), "{asked}");
        appearance.zoom_out();
        assert!(range.contains(&appearance.clamped_scale()), "{asked}");
    }
}

#[test]
fn hostile_numbers_in_values_and_display_settings() {
    covers!("ARC-004");
    let mut settings = DisplaySettings::default();
    for width in HOSTILE {
        settings.column_width = width;
        let clamped = settings.column_width();
        assert!((64.0..=480.0).contains(&clamped), "{width} gave {clamped}");
    }
    for length in [0, 1, 7, 41, u8::MAX] {
        settings.id_length = Some(length);
        let clamped = settings.id_length().unwrap();
        assert!((8..=40).contains(&clamped), "{length} gave {clamped}");
    }
    let this = DatabaseName::new("demo-project", "(default)").unwrap();
    let doubles = [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        -0.0,
        f64::MIN_POSITIVE,
        5e-324,
        f64::MAX,
        f64::MIN,
    ];
    for digits in [
        FractionDigits::AsStored,
        FractionDigits::Fixed(0),
        FractionDigits::Fixed(u8::MAX),
    ] {
        settings.fraction_digits = digits;
        settings.number_grouping = true;
        let cx = ShowContext {
            settings: &settings,
            this: &this,
            system: None,
        };
        for number in doubles {
            let shown = show(Some(&Value::Double(number)), &cx);
            assert!(!shown.text.is_empty(), "{number}");
            assert!(shown.text.chars().count() <= 1_001, "{number}");
        }
        for number in [i64::MIN, i64::MAX, 0] {
            assert!(!show(Some(&Value::Integer(number)), &cx).text.is_empty());
        }
    }
    settings.geopoint_format = GeopointFormat::DegreesMinutesSeconds;
    let cx = ShowContext {
        settings: &settings,
        this: &this,
        system: None,
    };
    for (latitude, longitude) in [
        (90.0, 180.0),
        (-90.0, -180.0),
        (-0.0, 0.0),
        (1e-300, -1e-300),
    ] {
        let point = Value::GeoPoint(GeoPoint {
            latitude,
            longitude,
        });
        assert!(!show(Some(&point), &cx).text.is_empty());
    }
    let empty = Value::Vector(Vec::new());
    assert_eq!(show(Some(&empty), &cx).text, "0 dimensions: []");
    let odd = Value::Vector(vec![f64::NAN, f64::INFINITY, -0.0]);
    assert!(!show(Some(&odd), &cx).text.is_empty());
    for time in [Timestamp::MIN, Timestamp::MAX, Timestamp::EPOCH] {
        for format in [
            TimestampFormat::Iso8601,
            TimestampFormat::Locale,
            TimestampFormat::Custom,
        ] {
            settings.timestamp_format = format;
            let cx = ShowContext {
                settings: &settings,
                this: &this,
                system: None,
            };
            assert!(!show(Some(&Value::Timestamp(time)), &cx).text.is_empty());
        }
    }
}

proptest! {
    #![proptest_config(config(256))]

    /// A string value is written without a character that would misrepresent it, cut, and is a
    /// link only when it is a web address without such characters.
    #[test]
    fn any_string_value_is_written_inert(text in hostile_text(3_000)) {
        covers!("FS-026", "SEC-030");
        covers!(P: "ARC-004");
        let settings = DisplaySettings::default();
        let this = DatabaseName::new("demo-project", "(default)").unwrap();
        let cx = ShowContext { settings: &settings, this: &this, system: None };
        let bad = |c: char| c != '\n' && must_escape(c);
        let value = Value::String(text.clone());
        let shown = show(Some(&value), &cx);
        prop_assert!(!shown.text.contains(must_escape));
        prop_assert!(!shown.accessible.contains(must_escape));
        prop_assert!(shown.text.chars().count() <= 1_001);
        prop_assert!(!full_text(&value, &cx).contains(bad));
        if let Some(link) = shown.link {
            prop_assert!(!link.contains(must_escape));
            prop_assert!(link.to_ascii_lowercase().starts_with("http"));
        }
        // As a name and a value of the JSON view and the JSON editor.
        let fields: Map = [(text, value)].into_iter().collect();
        prop_assert!(!fields_text(&fields, &this).contains(bad));
    }
}
