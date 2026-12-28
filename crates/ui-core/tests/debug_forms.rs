//! No `Debug` form of a type that holds data of the project prints it (SEC-091): a log line or a
//! failed assertion shows its size and kind only.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use firecraft_model::firestore::{DatabaseName, FieldPath, Kind, Map, Value};
use firecraft_testkit::covers;
use firecraft_ui_core::data_views::copy::Copied;
use firecraft_ui_core::data_views::diff_state::DiffInput;
use firecraft_ui_core::data_views::editors::Outcome;
use firecraft_ui_core::data_views::find::FindState;
use firecraft_ui_core::data_views::json_state::{
    EditOffer, JsonSource, JsonViewInput, JsonViewState,
};
use firecraft_ui_core::data_views::layout::Discovery;
use firecraft_ui_core::data_views::paste::{PasteTarget, parse_cells};
use firecraft_ui_core::data_views::previews::{PathStep, RecordPreview, Template, TemplatePath};
use firecraft_ui_core::data_views::rows::{CellPlace, DataRow, More, TableAction, TableInput};
use firecraft_ui_core::data_views::settings::DisplaySettings;
use firecraft_ui_core::data_views::tree_nodes::{
    LoadedChildren, NodePath, Step, TreeAction, TreeInput,
};
use firecraft_ui_core::data_views::value::{ShowContext, show};

const SECRET: &str = "held-secret";

#[test]
fn no_debug_form_prints_an_identifier_a_name_or_a_value() {
    covers!("SEC-091");
    let this = DatabaseName::new("demo-project", "(default)").unwrap();
    let settings = DisplaySettings::default();
    let cx = ShowContext {
        settings: &settings,
        this: &this,
        system: None,
    };
    let held = || Value::String(SECRET.to_owned());
    let fields: Map = [(SECRET.to_owned(), held())].into_iter().collect();
    let target = PasteTarget {
        row: 0,
        row_id: SECRET.to_owned(),
        column: FieldPath::of(SECRET).unwrap(),
        before: Some(Value::Integer(1)),
        place: CellPlace::Open,
    };
    let copied = Copied {
        headers: vec![SECRET.to_owned()],
        rows: vec![vec![Some(held())]],
    };
    let find = FindState {
        query: SECRET.to_owned(),
        ..FindState::default()
    };
    let json_view = JsonViewState {
        find: find.clone(),
        ..JsonViewState::default()
    };
    let mut discovery = Discovery::default();
    discovery.scan(&[&fields], |fields| *fields);
    let quoted = format!("`{SECRET}`");
    let template = format!("{SECRET} {{{quoted}}}");
    let rows = [DataRow {
        mark: None,
        gone: None,
        id: SECRET.to_owned(),
        fields: fields.clone(),
        metadata: Vec::new(),
    }];
    let refused = parse_cells(
        vec![(SECRET.to_owned(), target.clone())],
        Kind::Integer,
        &this,
    );
    assert!(refused.is_err());
    let forms = [
        format!("{:?}", show(Some(&held()), &cx)),
        format!("{copied:?}"),
        format!("{target:?}"),
        format!("{refused:?}"),
        format!("{find:?}"),
        format!("{discovery:?}"),
        format!("{:?}", RecordPreview::Template(template.clone())),
        format!("{:?}", Template::parse(&template).unwrap()),
        format!(
            "{:?}",
            TemplatePath::parse(&quoted.chars().collect::<Vec<_>>(), 0).unwrap()
        ),
        format!("{:?}", PathStep::Field(SECRET.to_owned())),
        format!("{:?}", Outcome::Exact(held())),
        format!("{:?}", Outcome::Refused(SECRET.to_owned())),
        format!("{rows:?}"),
        format!(
            "{:?}",
            TableAction::OpenLink(format!("https://example.com/{SECRET}"))
        ),
        format!(
            "{:?}",
            TableInput {
                label: SECRET,
                rows: &rows,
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
            }
        ),
        format!(
            "{:?}",
            JsonViewInput {
                label: SECRET,
                source: JsonSource::Fields(&fields),
                revision: 1,
                edit: EditOffer::NotOffered,
                settings: &settings,
                this: &this,
                system: None,
            }
        ),
        format!("{json_view:?}"),
        format!(
            "{:?}",
            TreeInput {
                label: SECRET,
                rows: &rows,
                more: More::None,
                count: None,
                editable: true,
                lazy: true,
                children: &LoadedChildren::default(),
                record_kind: "Document",
                group_kind: "Collection",
                metadata: &[],
                system_fields: &[],
                record_preview: &RecordPreview::Template(template.clone()),
                expand_all_requests: 1,
                settings: &settings,
                this: &this,
                system: None,
            }
        ),
        format!(
            "{:?}",
            TreeAction::Cell {
                record: NodePath(vec![Step::Field(SECRET.to_owned())]),
                action: TableAction::OpenLink(SECRET.to_owned()),
            }
        ),
        format!(
            "{:?}",
            DiffInput {
                label: SECRET,
                before_label: SECRET,
                after_label: SECRET,
                settings: &settings,
                this: &this,
                system: None,
            }
        ),
    ];
    for form in forms {
        assert!(!form.contains(SECRET), "{form}");
    }
}
