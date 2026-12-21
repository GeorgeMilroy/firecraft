//! The JSON view and the Typed JSON editor (UX-111, UX-112, UX-216, FS-027, FS-086, FS-094,
//! FS-220): the text's checks as pure functions, and the view and the editor mounted alone
//! through the test rig. The clipboard is the rig's log of what the interface asked it to hold;
//! a link is only ever an action handed back.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::string_slice,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use firecraft_model::firestore::{
    DatabaseName, DocumentPath, Edition, FieldPath, Map, Reference, Timestamp, Value,
};
use firecraft_model::must_escape;
use firecraft_testkit::covers;
use firecraft_testkit::ui::{Mount, keyboard, snapshot, snapshot_name, tree};
use firecraft_ui::appearance::ThemeChoice;
use firecraft_ui::data_views::json::{
    EditContext, Markers, Outline, Piece, check, fields_text, format_text, inert_json, lex_line,
    link_at, plain_fields_text,
};
use firecraft_ui::data_views::{
    DisplaySettings, EditOffer, JsonEditorAction, JsonEditorInput, JsonEditorState, JsonForm,
    JsonSource, JsonViewAction, JsonViewInput, JsonViewState, json_editor, json_view,
};

fn this() -> DatabaseName {
    DatabaseName::new("demo-project", "(default)").unwrap()
}

fn document() -> DocumentPath {
    DocumentPath::parse("orders/o1").unwrap()
}

fn map(fields: &[(&str, Value)]) -> Map {
    fields
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

fn placed() -> Timestamp {
    Timestamp::new(1_714_566_896, 0).unwrap()
}

/// An order: a string, an integer, a timestamp, a reference, a link, a nested map and an array.
fn order() -> Map {
    map(&[
        ("status", text("open")),
        ("count", Value::Integer(2)),
        ("placed", Value::Timestamp(placed())),
        (
            "customer",
            Value::Reference(Reference {
                database: this(),
                path: DocumentPath::parse("customers/c1").unwrap(),
            }),
        ),
        ("site", text("https://example.com/orders/o1")),
        (
            "address",
            Value::Map(map(&[("city", text("Oslo")), ("zip", text("0150"))])),
        ),
        ("tags", Value::Array(vec![text("new"), text("gift")])),
    ])
}

/// A vector, which FireCraft does not edit (FS-094).
fn with_vector() -> Map {
    let mut fields = order();
    fields.insert("embedding".to_owned(), Value::Vector(vec![0.5, 1.5]));
    fields
}

fn check_against(text: &str, opened: &Map) -> firecraft_ui::data_views::json::Checked {
    let this = this();
    let path = document();
    check(
        text,
        &EditContext {
            edition: Edition::Standard,
            this: &this,
            path: &path,
            opened,
        },
    )
}

// ----- The text's checks -----------------------------------------------------------------------

#[test]
fn typed_json_as_written_reads_back_as_the_same_fields() {
    covers!("FS-086", "JOB-040");
    let fields = order();
    let written = fields_text(&fields, &this());
    let checked = check_against(&written, &fields);
    assert!(checked.is_valid(), "{:?}", checked.problems);
    assert_eq!(checked.fields, Some(fields));
    assert!(checked.size.is_some());
}

#[test]
fn text_that_is_not_json_is_refused_at_its_place() {
    covers!("FS-086");
    let broken = "{\n  \"status\": \"open\",\n  \"count\": ,\n}";
    let checked = check_against(broken, &order());
    assert!(!checked.is_valid());
    assert!(checked.fields.is_none());
    let first = &checked.problems[0];
    let at = first.at.expect("a JSON error has a place");
    assert_eq!(at.line, 3, "{at:?}");
    assert!(
        first.said().starts_with("Line 3, column "),
        "{}",
        first.said()
    );
}

#[test]
fn a_typed_json_error_is_placed_at_its_value() {
    covers!("FS-086");
    let text = "{\n  \"status\": \"open\",\n  \"placed\": {\"$timestamp\": \"yesterday\"}\n}";
    let checked = check_against(text, &order());
    assert!(!checked.is_valid());
    let at = checked.problems[0].at.expect("the bad value is found");
    assert_eq!(at.line, 3, "{at:?}");
}

#[test]
fn a_document_that_is_not_one_object_is_refused() {
    covers!("FS-086");
    let checked = check_against("[1, 2]", &order());
    assert!(!checked.is_valid());
    assert_eq!(checked.problems[0].at.map(|at| at.line), Some(1));
}

#[test]
fn a_write_rule_broken_is_said_at_its_field() {
    covers!("FS-086", "FS-093");
    let text = "{\n  \"status\": \"open\",\n  \"__secret__\": 1\n}";
    let checked = check_against(text, &order());
    assert!(!checked.is_valid());
    let problem = checked
        .problems
        .iter()
        .find(|problem| problem.field.as_deref() == Some("__secret__"))
        .expect("the reserved name is a problem at its field");
    assert_eq!(problem.at.map(|at| at.line), Some(3));
}

#[test]
fn a_change_to_a_value_firecraft_does_not_edit_is_refused() {
    covers!("FS-094", "FS-086");
    let opened = with_vector();
    // Unchanged, the vector is kept as it was read.
    let written = fields_text(&opened, &this());
    assert!(check_against(&written, &opened).is_valid());
    // Changed, the text is refused at the vector, saying why.
    let mut changed = opened.clone();
    changed.insert("embedding".to_owned(), Value::Vector(vec![0.5, 2.5]));
    let text = fields_text(&changed, &this());
    let checked = check_against(&text, &opened);
    assert!(!checked.is_valid());
    let problem = &checked.problems[0];
    assert_eq!(problem.field.as_deref(), Some("embedding"));
    assert!(
        problem.message.contains("does not edit"),
        "{}",
        problem.message
    );
    assert!(problem.at.is_some());
    // Removed, too.
    let mut removed = opened.clone();
    removed.remove("embedding");
    assert!(!check_against(&fields_text(&removed, &this()), &opened).is_valid());
}

#[test]
fn invisible_characters_in_strings_are_written_as_escapes() {
    covers!("SEC-030");
    let fields = map(&[("note", text("left\u{202e}right\u{200b}"))]);
    let written = fields_text(&fields, &this());
    assert!(
        !written
            .chars()
            .any(|character| character != '\n' && must_escape(character)),
        "{written:?}"
    );
    assert!(
        written.contains("\\u202e") || written.contains("\\u202E"),
        "{written}"
    );
    // The escapes read back as the characters.
    assert_eq!(check_against(&written, &fields).fields, Some(fields));
    // Outside a string nothing is changed: the model refuses it there.
    assert_eq!(inert_json("{}"), "{}");
}

// ----- The view --------------------------------------------------------------------------------

/// Widths of the three size classes: Compact, Medium and wide.
const WIDTHS: [f32; 3] = [360.0, 800.0, 1280.0];
const HEIGHT: f32 = 480.0;

/// What the interface asked the clipboard to hold, frame after frame. The harness has no
/// clipboard; this machine's is never touched.
#[derive(Default)]
struct CopyLog(Vec<String>);

impl egui::Plugin for CopyLog {
    fn debug_name(&self) -> &'static str {
        "copy log"
    }

    fn output_hook(&mut self, _ctx: &egui::Context, output: &mut egui::FullOutput) {
        for command in &output.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = command {
                self.0.push(text.clone());
            }
        }
    }
}

struct View {
    state: JsonViewState,
    fields: Map,
    edit: EditOffer,
    actions: Vec<JsonViewAction>,
}

type ViewRig = Harness<'static, View>;

fn mount_view(fields: Map, edit: EditOffer, mount: Mount) -> ViewRig {
    let settings = DisplaySettings::default();
    let this = this();
    let view = View {
        state: JsonViewState::default(),
        fields,
        edit,
        actions: Vec::new(),
    };
    mount.build(view, move |ui, view| {
        ui.ctx().add_plugin(CopyLog::default());
        let input = JsonViewInput {
            label: "o1",
            source: JsonSource::Fields(&view.fields),
            revision: 1,
            edit: view.edit.clone(),
            settings: &settings,
            this: &this,
            system: None,
        };
        let actions = json_view(ui, "json", &mut view.state, &input);
        view.actions.extend(actions);
    })
}

fn copies<State>(harness: &Harness<'_, State>) -> Vec<String> {
    harness
        .ctx
        .with_plugin(|log: &mut CopyLog| log.0.clone())
        .unwrap_or_default()
}

/// The one visible node of `label`: a disabled control has a hidden twin.
fn visible<'h, State>(harness: &'h Harness<'_, State>, label: &str) -> egui_kittest::Node<'h> {
    let label = label.to_owned();
    harness
        .query_all_by(move |node| {
            !node.is_hidden() && node.label().as_deref() == Some(label.as_str())
        })
        .next()
        .unwrap_or_else(|| panic!("no visible node of that label"))
}

/// What the live regions say.
fn statuses<State>(harness: &Harness<'_, State>) -> Vec<String> {
    harness
        .query_all_by_role(Role::Status)
        .map(|node| {
            let node = node.accesskit_node();
            node.label().or_else(|| node.value()).unwrap_or_default()
        })
        .collect()
}

fn lines<State>(harness: &Harness<'_, State>) -> Vec<String> {
    harness
        .query_all_by_role(Role::ListItem)
        .map(|node| node.accesskit_node().label().unwrap_or_default())
        .collect()
}

#[test]
fn the_view_is_read_only_and_offers_editing_as_typed_json() {
    covers!(UI: "UX-111", "FS-086");
    let mut harness = mount_view(
        order(),
        EditOffer::Offered,
        Mount::new(1280.0).height(HEIGHT).still(),
    );
    assert!(
        tree::problems(&harness).is_empty(),
        "{:#?}",
        tree::problems(&harness)
    );
    assert!(
        statuses(&harness)
            .iter()
            .any(|status| status.starts_with("This JSON is read-only."))
    );
    harness.get_by_label("Edit as Typed JSON").click();
    harness.run_ok();
    assert_eq!(harness.state().actions, vec![JsonViewAction::Edit]);
    // Where the service does not allow it, the banner says so and offers nothing.
    let plain = mount_view(
        order(),
        EditOffer::NotOffered,
        Mount::new(1280.0).height(HEIGHT).still(),
    );
    assert!(plain.query_by_label("Edit as Typed JSON").is_none());
}

#[test]
fn the_view_colors_names_markers_and_values() {
    covers!(UI: "UX-111");
    let markers = Markers::new(&this());
    let pieces = |line: &str| {
        lex_line(line, &markers)
            .into_iter()
            .filter(|token| token.piece != Piece::Space)
            .map(|token| (line[token.range].to_owned(), token.piece))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        pieces("  \"count\": 2,"),
        vec![
            ("\"count\"".to_owned(), Piece::Key),
            (":".to_owned(), Piece::Punctuation),
            ("2".to_owned(), Piece::Number),
            (",".to_owned(), Piece::Punctuation),
        ]
    );
    assert_eq!(
        pieces("{\"$timestamp\": \"2024-05-01T12:34:56Z\"}")[1],
        ("\"$timestamp\"".to_owned(), Piece::Marker)
    );
    let literal = pieces("[true, null]")[1].1 == Piece::Literal;
    assert!(literal, "true is a literal");
    // Each line is in the tree, with its place among the lines.
    let harness = mount_view(
        order(),
        EditOffer::NotOffered,
        Mount::new(1280.0).height(HEIGHT).still(),
    );
    let shown = lines(&harness);
    assert!(
        shown
            .iter()
            .any(|line| line.contains("\"status\": \"open\"")),
        "{shown:?}"
    );
}

#[test]
fn regions_fold_and_unfold_by_pointer_and_by_keyboard() {
    covers!(UI: "UX-111", "UX-123");
    let mut harness = mount_view(
        order(),
        EditOffer::NotOffered,
        Mount::new(1280.0).height(HEIGHT).still(),
    );
    let all = harness.state().state.visible_lines();
    assert_eq!(all, harness.state().state.line_count());
    // The outline finds the nested map and the array.
    let outline = Outline::of(harness.state().state.text(), true);
    assert!(outline.folds.iter().flatten().count() >= 3);

    harness.get_by_label("Fold all").click();
    harness.run_ok();
    assert_eq!(harness.state().state.visible_lines(), 1);
    harness.get_by_label("Unfold all").click();
    harness.run_ok();
    assert_eq!(harness.state().state.visible_lines(), all);

    // From the keyboard: the lines take the focus, the arrows move, Left folds, Right unfolds.
    harness.get_by_role(Role::Document).focus();
    harness.run_ok();
    let address = harness
        .state()
        .state
        .text()
        .lines()
        .position(|line| line.contains("\"address\""))
        .unwrap();
    for _ in 0..address {
        keyboard::press(&mut harness, Key::ArrowDown);
    }
    assert_eq!(harness.state().state.cursor(), address);
    keyboard::press(&mut harness, Key::ArrowLeft);
    assert!(harness.state().state.visible_lines() < all);
    assert!(harness.query_by_label_contains("Unfold lines").is_some());
    keyboard::press(&mut harness, Key::ArrowRight);
    assert_eq!(harness.state().state.visible_lines(), all);
    keyboard::press_with(&mut harness, Modifiers::COMMAND, Key::End);
    assert_eq!(harness.state().state.cursor(), all - 1);
}

#[test]
fn copy_copies_the_text_as_shown() {
    covers!(UI: "UX-111");
    let mut harness = mount_view(
        order(),
        EditOffer::NotOffered,
        Mount::new(1280.0).height(HEIGHT).still(),
    );
    harness.get_by_label("Copy JSON").click();
    harness.run_ok();
    let text = harness.state().state.text().to_owned();
    assert_eq!(copies(&harness).last(), Some(&text));
    // And from the keyboard.
    harness.get_by_role(Role::Document).focus();
    harness.run_ok();
    keyboard::press_with(&mut harness, Modifiers::COMMAND, Key::C);
    assert_eq!(copies(&harness).len(), 2);
}

#[test]
fn find_goes_to_each_match() {
    covers!(UI: "UX-111", "UX-108");
    let mut harness = mount_view(
        order(),
        EditOffer::NotOffered,
        Mount::new(1280.0).height(HEIGHT).still(),
    );
    visible(&harness, "Find").click();
    harness.run_ok();
    assert!(harness.state().state.find.open);
    // And from the keyboard: Mod+F in the lines opens it, focused.
    harness.state_mut().state.find.open = false;
    harness.run_ok();
    harness.get_by_role(Role::Document).focus();
    harness.run_ok();
    keyboard::press_with(&mut harness, Modifiers::COMMAND, Key::F);
    harness.run_ok();
    harness.event(egui::Event::Text(String::from("o")));
    harness.run_ok();
    harness.run_ok();
    assert_eq!(harness.state().state.find.query, "o");
    let first = harness.state().state.cursor();
    let text = harness.state().state.text().to_owned();
    assert!(text.lines().nth(first).unwrap().contains('o'));
    // Enter goes to the next match, and on through the lines.
    let mut reached = first;
    for _ in 0..text.matches('o').count() {
        keyboard::press(&mut harness, Key::Enter);
        let next = harness.state().state.cursor();
        assert!(text.lines().nth(next).unwrap().contains('o'));
        reached = reached.max(next);
    }
    assert!(reached > first, "{first} then {reached}");
}

#[test]
fn plain_json_is_offered_under_a_label_that_says_it_loses_types() {
    covers!(UI: "FS-027");
    let mut harness = mount_view(
        order(),
        EditOffer::NotOffered,
        Mount::new(1280.0).height(HEIGHT).still(),
    );
    assert_eq!(harness.state().state.form, JsonForm::Typed);
    assert!(harness.state().state.text().contains("$timestamp"));
    harness.get_by_label("Plain JSON").click();
    harness.run_ok();
    assert_eq!(harness.state().state.form, JsonForm::Plain);
    assert!(
        harness
            .query_by_label("Plain JSON does not preserve types")
            .is_some()
    );
    let plain = plain_fields_text(&order(), &this());
    assert_eq!(harness.state().state.text(), plain);
    assert!(!plain.contains("$timestamp"));
}

/// A text above 1 MiB: many fields of long strings.
fn large() -> Map {
    (0..1_100)
        .map(|index| (format!("field{index:04}"), text(&"x".repeat(1_000))))
        .collect()
}

#[test]
fn above_1_mib_coloring_and_folding_are_off_and_find_and_copy_stay() {
    covers!(UI: "UX-111");
    let mut harness = mount_view(
        large(),
        EditOffer::NotOffered,
        Mount::new(1280.0).height(HEIGHT).still(),
    );
    assert!(harness.state().state.is_large());
    assert!(
        statuses(&harness)
            .iter()
            .any(|status| status.contains("larger than 1 MiB"))
    );
    let fold = visible(&harness, "Fold all");
    assert!(fold.accesskit_node().is_disabled());
    assert!(harness.query_by_label_contains("Fold lines").is_none());
    harness.get_by_label("Copy JSON").click();
    harness.run_ok();
    assert_eq!(copies(&harness).len(), 1);
    assert!(!visible(&harness, "Find").accesskit_node().is_disabled());
}

// ----- The editor ------------------------------------------------------------------------------

struct Editor {
    state: JsonEditorState,
    opened: Map,
    actions: Vec<JsonEditorAction>,
}

type EditorRig = Harness<'static, Editor>;

fn mount_editor(opened: Map, text: Option<&str>, mount: Mount) -> EditorRig {
    let settings = DisplaySettings::default();
    let this = this();
    let path = document();
    let state = text.map_or_else(
        || JsonEditorState::open(&opened, &this),
        |text| JsonEditorState::with_text(text.to_owned()),
    );
    let editor = Editor {
        state,
        opened,
        actions: Vec::new(),
    };
    mount.build(editor, move |ui, editor| {
        let input = JsonEditorInput {
            label: "Fields of o1, as Typed JSON",
            path: &path,
            create_time: Some(placed()),
            update_time: Some(placed()),
            opened: &editor.opened,
            edition: Edition::Standard,
            settings: &settings,
            this: &this,
            system: None,
        };
        let actions = json_editor(ui, "editor", &mut editor.state, &input);
        editor.actions.extend(actions);
    })
}

fn editor_at(width: f32, opened: Map, text: Option<&str>) -> EditorRig {
    mount_editor(opened, text, Mount::new(width).height(720.0).still())
}

fn text_input<'h>(harness: &'h EditorRig) -> egui_kittest::Node<'h> {
    harness.get_by_role(Role::MultilineTextInput)
}

#[test]
fn an_error_is_marked_and_said_as_the_user_types() {
    covers!(UI: "UX-112", "FS-086", "UX-129");
    let mut harness = editor_at(1280.0, order(), None);
    assert!(
        tree::problems(&harness).is_empty(),
        "{:#?}",
        tree::problems(&harness)
    );
    assert!(
        !text_input(&harness)
            .accesskit_node()
            .data()
            .invalid()
            .is_some()
    );
    // Typing breaks the text: a comma where a value belongs.
    text_input(&harness).focus();
    harness.run_ok();
    keyboard::press_with(&mut harness, Modifiers::COMMAND, Key::End);
    text_input(&harness).type_text(",");
    harness.run_ok();
    harness.run_ok();
    assert!(!harness.state().state.checked().is_valid());
    let node = text_input(&harness);
    assert!(node.accesskit_node().data().invalid().is_some());
    let said = node.accesskit_node().description().unwrap_or_default();
    assert!(said.starts_with("Line "), "{said}");
    let said = statuses(&harness);
    assert!(
        said.iter().any(|status| status.starts_with("Line ")),
        "{said:?}"
    );
}

#[test]
fn saving_invalid_text_is_refused_with_the_reason() {
    covers!(UI: "UX-112", "FS-086");
    let mut harness = editor_at(1280.0, order(), Some("{\"status\": }"));
    harness.run_ok();
    let save = visible(&harness, "Save");
    assert!(save.accesskit_node().is_disabled());
    let why = save.accesskit_node().description().unwrap_or_default();
    assert!(why.contains("Fix the problems"), "{why}");
    keyboard::press_with(&mut harness, Modifiers::COMMAND, Key::S);
    assert!(harness.state().actions.is_empty());
    // Nothing changed: nothing to save, and it says so.
    let unchanged = editor_at(1280.0, order(), None);
    let why = visible(&unchanged, "Save")
        .accesskit_node()
        .description()
        .unwrap_or_default();
    assert!(why.contains("Nothing has changed"), "{why}");
}

#[test]
fn saving_hands_back_the_fields_and_what_changed() {
    covers!(UI: "FS-086", "UX-112");
    let opened = order();
    let mut changed = opened.clone();
    changed.insert("status".to_owned(), text("shipped"));
    changed.remove("tags");
    let written = fields_text(&changed, &this());
    let mut harness = editor_at(1280.0, opened, Some(&written));
    harness.run_ok();
    harness.get_by_label("Save").click();
    harness.run_ok();
    let [JsonEditorAction::Save(edited)] = harness.state().actions.as_slice() else {
        panic!("one save");
    };
    assert_eq!(edited.fields, changed);
    let mask = edited
        .mask
        .iter()
        .map(FieldPath::format)
        .collect::<Vec<_>>();
    assert_eq!(mask, vec!["status".to_owned(), "tags".to_owned()]);
    // The path and the times are shown, not edited.
    assert!(harness.query_by_label("orders/o1").is_some());
}

#[test]
fn a_change_to_a_vector_is_refused_with_the_reason() {
    covers!(UI: "FS-094", "FS-086");
    let opened = with_vector();
    let mut changed = opened.clone();
    changed.insert("embedding".to_owned(), Value::Vector(vec![9.0, 9.0]));
    let written = fields_text(&changed, &this());
    let harness = editor_at(1280.0, opened, Some(&written));
    let said = text_input(&harness)
        .accesskit_node()
        .description()
        .unwrap_or_default();
    assert!(said.contains("embedding"), "{said}");
    assert!(said.contains("does not edit"), "{said}");
    assert!(visible(&harness, "Save").accesskit_node().is_disabled());
}

#[test]
fn format_indents_the_text_and_wrap_is_a_toggle() {
    covers!(UI: "UX-216");
    let mut harness = editor_at(1280.0, order(), Some("{\"status\":\"open\",\"count\":2}"));
    harness.get_by_label("Format").click();
    harness.run_ok();
    assert_eq!(
        harness.state().state.text(),
        format_text("{\"status\":\"open\",\"count\":2}").unwrap()
    );
    assert!(harness.state().state.text().contains('\n'));
    assert!(!harness.state().state.wrap);
    harness.get_by_label("Wrap lines").click();
    harness.run_ok();
    assert!(harness.state().state.wrap);
    // A text the model cannot read stays as it is, and the problem is said.
    let mut broken = editor_at(1280.0, order(), Some("{\"status\":"));
    broken.get_by_label("Format").click();
    broken.run_ok();
    assert_eq!(broken.state().state.text(), "{\"status\":");
    assert!(
        text_input(&broken)
            .accesskit_node()
            .data()
            .invalid()
            .is_some()
    );
}

#[test]
fn a_link_is_opened_only_as_an_action_handed_back() {
    covers!(UI: "UX-216", "SEC-032");
    let mut harness = editor_at(1280.0, order(), None);
    // Without the cursor in a link, the action says why it is off.
    let open = visible(&harness, "Open link");
    assert!(open.accesskit_node().is_disabled());
    // The cursor in the link's string.
    let text = harness.state().state.text().to_owned();
    let at = text.find("https://").unwrap();
    let outline = Outline::of(&text, false);
    assert_eq!(
        link_at(&text, &outline, at + 3).as_deref(),
        Some("https://example.com/orders/o1")
    );
    let chars = text[..at + 3].chars().count();
    harness.state_mut().state.insert(chars, "");
    harness.run_ok();
    harness.run_ok();
    harness.get_by_label("Open link").click();
    harness.run_ok();
    assert_eq!(
        harness.state().actions,
        vec![JsonEditorAction::OpenLink(
            "https://example.com/orders/o1".to_owned()
        )]
    );
}

#[test]
fn every_marker_has_a_snippet_and_timestamps_and_references_have_hints() {
    covers!(UI: "FS-220");
    let markers = Markers::new(&this());
    let mut names = markers
        .snippets()
        .iter()
        .map(|snippet| snippet.marker.clone())
        .collect::<Vec<_>>();
    names.sort();
    assert_eq!(
        names,
        [
            "$bytes",
            "$double",
            "$geopoint",
            "$int",
            "$map",
            "$reference",
            "$timestamp",
            "$vector"
        ]
    );
    let mut harness = editor_at(1280.0, order(), None);
    let hints = harness.state().state.hints().to_vec();
    assert_eq!(hints.len(), 2, "{hints:?}");
    assert!(
        hints.iter().any(|(_, hint)| hint.contains("2024")),
        "{hints:?}"
    );
    assert!(
        hints.iter().any(|(_, hint)| hint.contains("customers/c1")),
        "{hints:?}"
    );
    // Each snippet is in the Insert menu, and inserts its text.
    harness.get_by_label("Insert").click();
    harness.run_ok();
    let items = harness
        .query_all_by_role(Role::MenuItem)
        .map(|node| node.accesskit_node().label().unwrap_or_default())
        .collect::<Vec<_>>();
    assert_eq!(items.len(), names.len(), "{items:?}");
    let before = harness.state().state.text().len();
    harness.get_by_label_contains("$geopoint").click();
    harness.run_ok();
    assert!(harness.state().state.text().len() > before);
    assert!(harness.state().state.text().contains("$geopoint"));
}

// ----- Pictures --------------------------------------------------------------------------------

fn view_pictures(subject: &str, fields: impl Fn() -> Map, after: impl Fn(&mut ViewRig)) {
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        for width in WIDTHS {
            let mount_at = Mount::new(width).height(HEIGHT).theme(theme).still();
            let mut harness = mount_view(fields(), EditOffer::Offered, mount_at);
            after(&mut harness);
            harness.run_ok();
            assert!(
                tree::problems(&harness).is_empty(),
                "{:#?}",
                tree::problems(&harness)
            );
            snapshot(&harness, &snapshot_name(subject, &mount_at)).unwrap();
        }
    }
}

fn editor_pictures(subject: &str, text: Option<&str>) {
    for theme in [ThemeChoice::Light, ThemeChoice::Dark] {
        for width in WIDTHS {
            let mount_at = Mount::new(width).height(720.0).theme(theme).still();
            let mut harness = mount_editor(order(), text, mount_at);
            harness.run_ok();
            assert!(
                tree::problems(&harness).is_empty(),
                "{:#?}",
                tree::problems(&harness)
            );
            snapshot(&harness, &snapshot_name(subject, &mount_at)).unwrap();
        }
    }
}

#[test]
fn pictures_of_the_view() {
    covers!(UI: "UX-111");
    view_pictures("data-json-view", order, |_| {});
}

#[test]
fn pictures_of_the_view_folded_and_found() {
    covers!(UI: "UX-111", "UX-108");
    view_pictures("data-json-view-folded", order, |harness| {
        let state = &mut harness.state_mut().state;
        let address = state
            .text()
            .lines()
            .position(|line| line.contains("\"address\""))
            .unwrap();
        state.toggle_fold(address);
        state.find.open = true;
        state.find.query = "gift".to_owned();
    });
}

#[test]
fn pictures_of_plain_json() {
    covers!(UI: "FS-027");
    view_pictures("data-json-view-plain", order, |harness| {
        harness.state_mut().state.form = JsonForm::Plain;
    });
}

#[test]
fn pictures_of_a_value_above_1_mib() {
    covers!(UI: "UX-111");
    view_pictures("data-json-view-large", large, |_| {});
}

#[test]
fn pictures_of_the_editor() {
    covers!(UI: "UX-216", "FS-220");
    editor_pictures("data-json-editor", None);
}

#[test]
fn pictures_of_the_editor_with_an_error() {
    covers!(UI: "UX-112");
    editor_pictures(
        "data-json-editor-error",
        Some("{\n  \"status\": \"open\",\n  \"count\": ,\n  \"__secret__\": 1\n}"),
    );
}
