//! Components given hostile numbers (ARC-004): not a number, either infinity, negative, zero
//! and huge values, wherever a component takes a number. None may panic, and each must still
//! draw something sensible: a value within its range, a size that is finite.
//!
//! These are table-driven unit tests rather than property tests: the workspace has no property
//! testing library, and the table holds the values that break floating-point code.
//!
//! The data views are given hostile data as well: text that holds control and format
//! characters, overrides of its direction, script and file addresses, and very long values and
//! names, all of which must be drawn inert (FS-026); and the numbers of values and display
//! settings that break formatting code.
//!
//! The workspace's tab titles are given the same hostile text, as custom titles and as paths
//! read from a project, and must be shown inert wherever a title is shown (SEC-030, SEC-128).

#![allow(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::float_cmp,
    reason = "a failed unwrap or assertion is how a test reports"
)]

mod common;

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_model::firestore::{DatabaseName, GeoPoint, Timestamp, Value};
use firecraft_testkit::covers;
use firecraft_testkit::ui::{Mount, used_rect};
use firecraft_ui::appearance::Appearance;
use firecraft_ui::components::layout::{self, Split, safe_limits};
use firecraft_ui::components::{TextArea, TextField, feedback};
use firecraft_ui::data_views::settings::{FractionDigits, GeopointFormat, TimestampFormat};
use firecraft_ui::data_views::value::{self, ShowContext, show};
use firecraft_ui::data_views::{DataRow, DisplaySettings, More, TableInput, TableState, table};
use firecraft_ui::tokens::scale;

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
fn splitter_limits_and_positions() {
    covers!("ARC-004");
    let mut limits = Vec::new();
    for start in HOSTILE {
        for end in HOSTILE {
            limits.push((start, end));
        }
    }
    // Inverted limits as well.
    limits.push((100.0, 10.0));
    let mounted = |start: f32, end: f32, position: f32, length: f32| {
        Mount::new(800.0).still().build(position, move |ui, at| {
            layout::splitter(ui, "Resize", Split::Horizontal, at, start..=end, length);
        })
    };
    for (start, end) in limits.iter().copied() {
        let (min, max) = safe_limits(&(start..=end));
        assert!(
            min.is_finite() && max.is_finite() && min <= max,
            "{start}..={end} gave {min}..={max}"
        );
        let at = *mounted(start, end, f32::NAN, f32::NAN).state();
        assert!((min..=max).contains(&at), "{start}..={end}: at {at}");
    }
    // Every position and length, between inverted limits and between limits that are not
    // numbers; then the keyboard, which must keep it within them too.
    for (start, end) in [(100.0, 10.0), (f32::NAN, f32::INFINITY), (0.0, f32::MAX)] {
        let (min, max) = safe_limits(&(start..=end));
        for position in HOSTILE {
            for length in [f32::NAN, f32::INFINITY, -5.0, 0.0, 40.0] {
                let at = *mounted(start, end, position, length).state();
                assert!(
                    at.is_finite() && (min..=max).contains(&at),
                    "{start}..={end} from {position}: at {at}"
                );
            }
            let mut harness = mounted(start, end, position, 40.0);
            harness.get_by_role(Role::Splitter).focus();
            harness.run_ok();
            for key in [egui::Key::ArrowRight, egui::Key::End, egui::Key::ArrowLeft] {
                harness.key_press(key);
                harness.run_ok();
                let at = *harness.state();
                assert!(
                    (min..=max).contains(&at),
                    "{start}..={end} after {key:?}: at {at}"
                );
            }
        }
    }
}

#[test]
fn progress_fractions() {
    covers!("ARC-004");
    for fraction in HOSTILE.into_iter().map(Some).chain([None, Some(2.0)]) {
        let harness = Mount::new(800.0).still().build((), move |ui, ()| {
            feedback::progress(ui, "Working", fraction);
        });
        let node = harness.get_by_role(Role::ProgressIndicator);
        let value = node.accesskit_node().data().numeric_value();
        match fraction {
            None => assert_eq!(value, None),
            Some(_) => {
                let value = value.unwrap();
                assert!(
                    (0.0..=1.0).contains(&value),
                    "{fraction:?} shown as {value}"
                );
            }
        }
        assert!(used_rect(&harness).unwrap().is_finite());
    }
}

#[test]
fn field_widths_and_area_rows() {
    covers!("ARC-004");
    for width in HOSTILE {
        let harness = Mount::new(800.0)
            .still()
            .build(String::from("text"), move |ui, text| {
                TextField::new("Name", text).width(width).show(ui);
            });
        let used = used_rect(&harness).unwrap();
        assert!(
            used.is_finite() && used.width() <= 800.0,
            "width {width}: {used:?}"
        );
    }
    for rows in [0, 1, usize::MAX] {
        let harness = Mount::new(800.0)
            .still()
            .build(String::from("text"), move |ui, text| {
                TextArea::new("Notes", text).rows(rows).show(ui);
                TextArea::code("Code", text).rows(rows).show(ui);
            });
        let used = used_rect(&harness).unwrap();
        assert!(
            used.is_finite() && used.height() < 10_000.0,
            "rows {rows}: {used:?}"
        );
    }
}

#[test]
fn skeleton_rows_counts() {
    covers!("ARC-004");
    for rows in [0, 1, usize::MAX] {
        let harness = Mount::new(800.0).still().build((), move |ui, ()| {
            feedback::skeleton_rows(ui, rows);
        });
        let used = used_rect(&harness).unwrap();
        assert!(
            used.is_finite() && used.height() < 10_000.0,
            "rows {rows}: {used:?}"
        );
    }
}

#[test]
fn interface_scales() {
    covers!("ARC-004");
    for asked in HOSTILE {
        let appearance = Appearance {
            scale: asked,
            ..Appearance::default()
        };
        let scale = appearance.clamped_scale();
        assert!(
            (scale::MIN..=scale::MAX).contains(&scale),
            "{asked} gave {scale}"
        );
        // Applying it, and zooming from it, stays in range as well.
        let mut zoomed = appearance;
        zoomed.zoom_in();
        zoomed.zoom_out();
        assert!((scale::MIN..=scale::MAX).contains(&zoomed.clamped_scale()));
        let harness = Mount::new(800.0)
            .appearance(appearance)
            .still()
            .build((), |ui, ()| {
                ui.label("Scaled");
            });
        assert!(harness.ctx.zoom_factor().is_finite());
    }
}

// ----- Hostile data in the data views (FS-026, SEC-030) ---------------------------------------

/// Text that must never be obeyed: control and format characters, overrides of the direction
/// of text, a terminal's escape, script and file addresses, and very long values and names.
fn hostile_texts() -> Vec<String> {
    vec![
        String::from("nul\u{0}byte"),
        String::from("bell\u{7}and\u{1b}[31mred"),
        String::from("over\u{202E}ride\u{202C}"),
        String::from("isolate\u{2066}d\u{2069}"),
        String::from("zero\u{200B}width\u{FEFF}"),
        String::from("line\nbreak\rand\ttab"),
        String::from("javascript:alert(document.cookie)"),
        String::from("file:///etc/passwd"),
        String::from("data:text/html,<script>alert(1)</script>"),
        String::from("https://example.com/\u{202E}fdp.exe"),
        "x".repeat(100_000),
        "\u{0301}".repeat(1_000),
        "\u{1F600}".repeat(500),
    ]
}

fn data_mount(rows: Vec<DataRow>) -> egui_kittest::Harness<'static, (TableState, Vec<DataRow>)> {
    let settings = DisplaySettings::default();
    let this = DatabaseName::new("demo-project", "(default)").unwrap();
    Mount::new(1280.0).height(600.0).still().build(
        (TableState::new(None), rows),
        move |ui, (state, rows)| {
            let input = TableInput {
                label: "Hostile",
                rows,
                more: More::None,
                count: None,
                requeryable: true,
                editable: true,
                field_actions: true,
                metadata: &[],
                card_fields: 4,
                compact: false,
                settings: &settings,
                this: &this,
                system: None,
            };
            let _ = table(ui, "hostile", state, &input);
        },
    )
}

#[test]
fn hostile_strings_are_drawn_inert_in_cells() {
    covers!("FS-026");
    let rows = hostile_texts()
        .into_iter()
        .enumerate()
        .map(|(index, text)| DataRow {
            mark: None,
            gone: None,
            id: format!("row{index}"),
            fields: [(String::from("value"), Value::String(text))]
                .into_iter()
                .collect(),
            metadata: Vec::new(),
        })
        .collect::<Vec<_>>();
    let harness = data_mount(rows);
    for cell in harness.query_all_by_role(Role::Cell) {
        let value = cell.accesskit_node().value().unwrap_or_default();
        assert!(
            !value.chars().any(firecraft_model::must_escape),
            "a cell names a control or format character: {value:?}"
        );
    }
    let settings = DisplaySettings::default();
    let this = DatabaseName::new("demo-project", "(default)").unwrap();
    let cx = ShowContext {
        settings: &settings,
        this: &this,
        system: None,
    };
    for text in hostile_texts() {
        let shown = show(Some(&Value::String(text.clone())), &cx);
        assert!(
            !shown.text.chars().any(firecraft_model::must_escape),
            "{text:?}"
        );
        assert!(shown.text.chars().count() <= 1_001, "{text:?}");
        // Script and file addresses are never links, nor is an address with an override.
        assert_eq!(shown.link, None, "{text:?}");
        assert!(
            !value::full_text(&Value::String(text), &cx)
                .chars()
                .any(|c| c != '\n' && firecraft_model::must_escape(c))
        );
    }
}

#[test]
fn hostile_field_names_and_identifiers_are_drawn_inert() {
    covers!("FS-026");
    let names = [
        String::from("a\u{202E}b"),
        String::from("tab\tname"),
        String::from("javascript:void(0)"),
        "n".repeat(1_500),
        String::from(""),
    ];
    let fields = names
        .iter()
        .map(|name| (name.clone(), Value::Null))
        .collect();
    let rows = vec![DataRow {
        mark: None,
        gone: None,
        id: String::from("id\u{202E}gnp.exe"),
        fields,
        metadata: Vec::new(),
    }];
    let harness = data_mount(rows);
    for node in harness.root().children_recursive() {
        let node = node.accesskit_node();
        if matches!(node.role(), Role::Cell | Role::ColumnHeader | Role::Row) {
            for part in [node.label(), node.value()].into_iter().flatten() {
                assert!(
                    !part.chars().any(firecraft_model::must_escape),
                    "{:?} names a control or format character: {part:?}",
                    node.role()
                );
            }
        }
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

// ----- Hostile data in the tree view (FS-026, SEC-030, UX-210) --------------------------------

/// Hostile identifiers, field names, values inside maps and arrays, and a record preview of
/// them through a template: every node's name, value and the preview line are drawn inert.
#[test]
fn hostile_data_is_drawn_inert_in_the_tree() {
    covers!("FS-026", "SEC-030");
    use firecraft_ui::data_views::{
        LoadedChildren, NodePath, RecordPreview, TreeInput, TreeState, tree,
    };
    let texts = hostile_texts();
    let rows = texts
        .iter()
        .enumerate()
        .map(|(index, text)| {
            let inner = [(text.clone(), Value::String(text.clone()))]
                .into_iter()
                .collect();
            DataRow {
                mark: None,
                gone: None,
                id: format!("row{index}{text}"),
                fields: [
                    (String::from("value"), Value::String(text.clone())),
                    (text.clone(), Value::Map(inner)),
                    (
                        String::from("list"),
                        Value::Array(vec![Value::String(text.clone())]),
                    ),
                ]
                .into_iter()
                .collect(),
                metadata: Vec::new(),
            }
        })
        .collect::<Vec<_>>();
    let mut state = TreeState::new(None, None);
    for index in 0..rows.len() {
        state.expand(NodePath::row(index));
    }
    let settings = DisplaySettings::default();
    let this = DatabaseName::new("demo-project", "(default)").unwrap();
    let children = LoadedChildren::default();
    let preview = RecordPreview::Template(String::from("{value} {list[0]} {$id}"));
    let mut harness =
        Mount::new(1280.0)
            .height(600.0)
            .still()
            .build((state, rows), move |ui, (state, rows)| {
                let input = TreeInput {
                    label: "Hostile",
                    rows,
                    more: More::None,
                    count: None,
                    editable: true,
                    lazy: false,
                    children: &children,
                    record_kind: "Document",
                    group_kind: "Collection",
                    metadata: &[],
                    system_fields: &[],
                    record_preview: &preview,
                    expand_all_requests: 20,
                    settings: &settings,
                    this: &this,
                    system: None,
                };
                let _ = tree(ui, "hostile", state, &input);
            });
    let check = |harness: &egui_kittest::Harness<'static, (TreeState, Vec<DataRow>)>| {
        let mut seen = 0;
        for node in harness.query_all_by_role(Role::TreeItem) {
            let node = node.accesskit_node();
            for part in [node.label(), node.value()].into_iter().flatten() {
                assert!(
                    !part.chars().any(firecraft_model::must_escape),
                    "a node names a control or format character: {part:?}"
                );
                // Cut near 1,000 characters: a container's inline preview adds its marks.
                assert!(part.chars().count() <= 1_100, "a node is not cut");
            }
            seen += 1;
        }
        assert!(seen > 0);
    };
    check(&harness);
    // Down the whole tree, every record's nodes in view in turn; then every record closed, so
    // that the preview lines are drawn.
    let shown = harness.state().0.shown();
    for position in (0..shown).step_by(8) {
        harness.state_mut().0.focus_node(position);
        harness.run_ok();
        check(&harness);
    }
    for index in 0..texts.len() {
        harness.state_mut().0.collapse(&NodePath::row(index).0);
    }
    harness.state_mut().0.focus_node(0);
    harness.run_ok();
    check(&harness);
    assert!(
        harness
            .query_all_by_role(Role::TreeItem)
            .any(|node| node.accesskit_node().value().is_some()),
        "the preview lines are drawn"
    );
}

// ----- Hostile data in the JSON view, the typed editors and the difference view (SEC-030) -----

mod json_editors_and_differences {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT as _, Queryable as _};
    use firecraft_model::firestore::{DatabaseName, DocumentPath, Edition, Map, Value};
    use firecraft_model::must_escape;
    use firecraft_testkit::covers;
    use firecraft_testkit::ui::Mount;
    use firecraft_ui::data_views::json::fields_text;
    use firecraft_ui::data_views::{
        DiffInput, DiffState, DisplaySettings, EditOffer, EditorContext, FieldsEditorInput,
        FieldsEditorState, JsonEditorInput, JsonEditorState, JsonSource, JsonViewInput,
        JsonViewState, diff_view, fields_editor, json_editor, json_view,
    };

    fn this() -> DatabaseName {
        DatabaseName::new("demo-project", "(default)").unwrap()
    }

    /// Every hostile text as a value, and as a field's name.
    fn hostile_fields() -> Map {
        let mut fields = super::hostile_texts()
            .into_iter()
            .enumerate()
            .map(|(index, text)| (format!("v{index:02}"), Value::String(text)))
            .collect::<Map>();
        for (index, name) in ["a\u{202E}b", "tab\tname", "nul\u{0}", "\u{2066}x\u{2069}"]
            .into_iter()
            .enumerate()
        {
            fields.insert(
                name.to_owned(),
                Value::Integer(i64::try_from(index).unwrap()),
            );
        }
        fields
    }

    /// No node says a control or format character; a multi-line text's own line breaks aside.
    fn assert_inert<State>(harness: &Harness<'_, State>) {
        for node in harness.root().children_recursive() {
            let node = node.accesskit_node();
            let multiline = matches!(node.role(), Role::MultilineTextInput | Role::TextRun);
            for part in [node.label(), node.value(), node.description()]
                .into_iter()
                .flatten()
            {
                assert!(
                    !part
                        .chars()
                        .any(|c| !(multiline && c == '\n') && must_escape(c)),
                    "{:?} names a control or format character: {:?}",
                    node.role(),
                    part.chars().take(80).collect::<String>()
                );
            }
        }
    }

    #[test]
    fn the_json_view_draws_hostile_data_inert() {
        covers!(UI: "SEC-030");
        let settings = DisplaySettings::default();
        let this = this();
        let fields = hostile_fields();
        let harness = Mount::new(1280.0).height(600.0).still().build(
            JsonViewState::default(),
            move |ui, state| {
                let input = JsonViewInput {
                    label: "Hostile",
                    source: JsonSource::Fields(&fields),
                    revision: 1,
                    edit: EditOffer::Offered,
                    settings: &settings,
                    this: &this,
                    system: None,
                };
                let _ = json_view(ui, "hostile", state, &input);
            },
        );
        assert!(
            !harness
                .state()
                .text()
                .chars()
                .any(|c| c != '\n' && must_escape(c))
        );
        assert!(harness.query_all_by_role(Role::ListItem).count() > 1);
        assert_inert(&harness);
    }

    #[test]
    fn the_json_editor_opens_hostile_data_as_escapes() {
        covers!(UI: "SEC-030");
        let settings = DisplaySettings::default();
        let this = this();
        let path = DocumentPath::parse("orders/o1").unwrap();
        let opened = hostile_fields();
        let text = fields_text(&opened, &this);
        assert!(!text.chars().any(|c| c != '\n' && must_escape(c)));
        let harness = Mount::new(1280.0).height(600.0).still().build(
            JsonEditorState::open(&opened, &this),
            move |ui, state| {
                let input = JsonEditorInput {
                    label: "Hostile",
                    path: &path,
                    create_time: None,
                    update_time: None,
                    opened: &opened,
                    edition: Edition::Standard,
                    settings: &settings,
                    this: &this,
                    system: None,
                };
                let _ = json_editor(ui, "hostile", state, &input);
            },
        );
        // The escapes read back as the same fields.
        assert!(harness.state().checked().is_valid());
        assert_inert(&harness);
    }

    #[test]
    fn the_typed_editors_show_hostile_names_and_texts_inert() {
        covers!(UI: "SEC-030");
        let settings = DisplaySettings::default();
        let this = this();
        let path = DocumentPath::parse("orders/o1").unwrap();
        let opened = hostile_fields();
        let harness = Mount::new(1280.0).height(600.0).still().build(
            FieldsEditorState::open(&opened, &this),
            move |ui, state| {
                let input = FieldsEditorInput {
                    label: "Hostile",
                    path: &path,
                    create_time: None,
                    update_time: None,
                    opened: &opened,
                    cx: EditorContext {
                        edition: Edition::Standard,
                        settings: &settings,
                        this: &this,
                        system: None,
                    },
                };
                let _ = fields_editor(ui, "hostile", state, &input);
            },
        );
        assert_inert(&harness);
        // Shown inert, the fields still read back as they were.
        let cx = EditorContext {
            edition: Edition::Standard,
            settings: &DisplaySettings::default(),
            this: &DatabaseName::new("demo-project", "(default)").unwrap(),
            system: None,
        };
        assert_eq!(harness.state().fields(&cx).ok(), Some(hostile_fields()));
    }

    #[test]
    fn the_difference_view_draws_hostile_data_inert() {
        covers!(UI: "SEC-030");
        let settings = DisplaySettings::default();
        let this = this();
        let before = hostile_fields();
        let mut after = before.clone();
        after.insert(
            "a\u{202E}b".to_owned(),
            Value::String("\u{202E}".to_owned()),
        );
        after.insert("new\u{200B}".to_owned(), Value::Null);
        let texts = super::hostile_texts().join("\n");
        for state in [
            DiffState::records(Some(&before), Some(&after)),
            DiffState::texts(&texts, "plain\nline"),
        ] {
            let settings = settings.clone();
            let this = this.clone();
            let harness =
                Mount::new(1280.0)
                    .height(600.0)
                    .still()
                    .build(state, move |ui, state| {
                        let input = DiffInput {
                            label: "Hostile",
                            before_label: "As read",
                            after_label: "Your changes",
                            settings: &settings,
                            this: &this,
                            system: None,
                        };
                        diff_view(ui, "hostile", state, &input);
                    });
            assert!(harness.state().count() > 0);
            assert_inert(&harness);
        }
    }
}

// ----- tab titles ------------------------------------------------------------------------------

/// A note of `connection` at `path` as a session holds it, with the custom title `title`.
fn titled_note(
    connection: &str,
    kind: &str,
    path: &str,
    title: Option<String>,
) -> firecraft_ui::app::workspace::model::SessionTab {
    firecraft_ui::app::workspace::model::SessionTab {
        connection: connection.to_owned(),
        database: Some(String::from("(default)")),
        service: Some(String::from("notes")),
        kind: kind.to_owned(),
        path: Some(path.to_owned()),
        page_size: None,
        query: None,
        view: None,
        saved_view: None,
        title,
        pinned: false,
    }
}

/// Every name, description and value of `roles` in the tree, checked for a control or format
/// character drawn as it is.
fn names_are_inert(harness: &common::Shell, roles: &[Role], place: &str) -> usize {
    let mut seen = 0;
    for node in harness.root().children_recursive() {
        let node = node.accesskit_node();
        if !roles.contains(&node.role()) {
            continue;
        }
        for part in [node.label(), node.description(), node.value()]
            .into_iter()
            .flatten()
        {
            seen += 1;
            assert!(
                !part.chars().any(firecraft_model::must_escape),
                "{place}: {:?} shows a control or format character: {part:?}",
                node.role()
            );
        }
    }
    seen
}

/// SEC-030, SEC-128: a tab's title, whether a custom title from a restored session or the
/// automatic title made from a path read from a project, is shown inert wherever it is shown:
/// on the tab and in its accessible name, in its close button's name, in **All tabs**, in
/// **Recently closed**, in the palette and in the rename dialog's sentence.
#[test]
fn hostile_tab_titles_are_shown_inert_everywhere() {
    covers!(UI: "SEC-030", "SEC-128");
    use common::home::{ACCOUNT, HomeRig};
    use common::workspace::{NoteType, Shared};
    use egui::{Key, Modifiers};
    use firecraft_testkit::ui::keyboard::{press, press_with};
    use firecraft_ui::app::workspace::model::{Session, SessionLayout};

    let home = HomeRig::new();
    let alpha = home.add_key(
        "Alpha",
        ACCOUNT,
        3,
        firecraft_engine::connections::view::Tag::Production,
    );
    let log = Shared::default();
    let kept = std::rc::Rc::clone(&log);
    let mut harness = home.mount_built(800.0, 900.0, move |app| {
        app.with_tab_type(std::rc::Rc::new(NoteType(kept)))
    });
    let texts: Vec<String> = hostile_texts()
        .into_iter()
        .filter(|text| text.chars().any(firecraft_model::must_escape))
        .collect();
    assert!(texts.len() >= 5);
    let mut tabs = Vec::new();
    for text in &texts {
        tabs.push(titled_note(&alpha, "test.note", "a", Some(text.clone())));
        tabs.push(titled_note(&alpha, "test.note", text, None));
        tabs.push(titled_note(&alpha, "later.kind", text, None));
    }
    harness
        .state_mut()
        .0
        .restore_workspace(&Session {
            layout: SessionLayout::Pane(tabs),
            focused: None,
        })
        .unwrap();
    common::settle(&home.rig, &mut harness);
    let shown = names_are_inert(&harness, &[Role::Tab, Role::Button], "the tab bar");
    assert!(shown > texts.len() * 3, "{shown}");
    assert!(
        harness
            .query_all_by_role(Role::Button)
            .filter_map(|node| node.accesskit_node().label())
            .any(|label| label.starts_with("Close ") && label.contains('\u{25A1}')),
        "no close button names a cleaned title"
    );
    // All tabs.
    common::click(&mut harness, "All tabs");
    common::settle(&home.rig, &mut harness);
    assert!(names_are_inert(&harness, &[Role::MenuItem], "All tabs") > texts.len());
    press(&mut harness, Key::Escape);
    common::settle(&home.rig, &mut harness);
    // The palette.
    press_with(&mut harness, Modifiers::COMMAND, Key::K);
    harness.run_ok();
    assert!(names_are_inert(&harness, &[Role::ListBoxOption], "the palette") > texts.len());
    press(&mut harness, Key::Escape);
    common::settle(&home.rig, &mut harness);
    // The rename dialog's sentence names the automatic title.
    harness
        .query_all_by_role(Role::Tab)
        .find(|node| {
            node.accesskit_node()
                .label()
                .is_some_and(|label| label.contains('\u{25A1}'))
        })
        .unwrap()
        .focus();
    harness.run_ok();
    press_with(&mut harness, Modifiers::SHIFT, Key::F10);
    harness.run_ok();
    harness
        .get_by_role_and_label(Role::MenuItem, "Rename…")
        .focus();
    harness.run_ok();
    press(&mut harness, Key::Enter);
    common::settle(&home.rig, &mut harness);
    assert!(names_are_inert(&harness, &[Role::Label, Role::Dialog], "the rename dialog") > 0);
    press(&mut harness, Key::Escape);
    common::settle(&home.rig, &mut harness);
    // Recently closed, after closing every tab but the last.
    for _ in 1..texts.len() * 3 {
        press_with(&mut harness, Modifiers::COMMAND, Key::W);
        common::settle(&home.rig, &mut harness);
    }
    harness.query_all_by_role(Role::Tab).next().unwrap().focus();
    harness.run_ok();
    press_with(&mut harness, Modifiers::SHIFT, Key::F10);
    harness.run_ok();
    let at = harness
        .get_by_role_and_label(Role::Button, "Recently closed")
        .rect()
        .center();
    harness.hover_at(at);
    harness.run_ok();
    harness.run_ok();
    assert!(names_are_inert(&harness, &[Role::MenuItem], "Recently closed") > texts.len());
}
