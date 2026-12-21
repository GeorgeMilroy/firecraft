//! The typed editors on screen (UX-113, FS-081 to FS-085, FS-029, FS-093, FS-094): one editor
//! for each value type, which states the type beside the value and accepts only what reads back
//! as a value of it; arrays and maps whose entries are added, removed, renamed and reordered;
//! a separate **Change type** action that shows the converted value first; and the size of the
//! document and every violation of `validate_write` at its field.
//!
//! [`value_editor`] edits one value (a cell of the table, a node of the tree) and returns it;
//! [`fields_editor`] edits a document's fields as a form and returns what [`Edited`] holds.
//! Neither sends anything.

use std::hash::Hash;

use egui::accesskit::{Live, Role};
use egui::{RichText, Ui};
use firecraft_i18n::tr;
use firecraft_model::firestore::{
    DatabaseName, DocumentPath, Edition, GeoPoint, Kind, Map, Place, Timestamp, Value, Violations,
    check_geopoint, validate_write,
};
use firecraft_model::must_escape;
use firecraft_model::typed_json::text as model_text;

use super::diff::{DiffPath, Step};
use super::editors::{
    BytesForm, Draft, DraftError, Edited, Entry, Outcome, SizeReport, may_add, size_report,
    text_error, type_changes, value_bytes,
};
use super::glyphs::{DataIcon, KINDS, type_name};
use super::json::rule_text;
use super::settings::DisplaySettings;
use super::value::{self, ShowContext};
use crate::a11y;
use crate::components::chip::Status;
use crate::components::layout::key_value_list;
use crate::components::menu::{MenuItem, menu_button};
use crate::components::{Button, TextArea, TextField, choice, feedback};
use crate::dates::SystemTime;
use crate::fonts::Type;
use crate::icons::Icon;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::{Ink, PANELS};
use crate::tokens::data::{NESTED_INDENT, STRING_EDITOR_ROWS, WIDE_FIELD_WIDTH};
use crate::tokens::{self, space};

/// A value's type beside it, and the words of a read-only value.
pub(super) const EDITOR_TYPE: Ink = Ink::text(Token::TextSecondary, PANELS);
/// A violation under its field.
pub(super) const EDITOR_PROBLEM: Ink = Ink::text(Token::Danger, PANELS);

/// The document's path and times, shown and not edited (FS-086).
pub fn document_header(
    ui: &mut Ui,
    path: &DocumentPath,
    create_time: Option<Timestamp>,
    update_time: Option<Timestamp>,
    this: &DatabaseName,
) {
    let _ = this;
    let not_written = tr!("not written yet");
    let pairs = vec![
        (tr!("Path"), value::inert(&path.format()).0),
        (
            tr!("Created"),
            create_time.map_or_else(|| not_written.clone(), Timestamp::format_rfc3339),
        ),
        (
            tr!("Updated"),
            update_time.map_or(not_written, Timestamp::format_rfc3339),
        ),
    ];
    key_value_list(ui, &pairs);
}

/// The size of the document against its limit, labeled an estimate (FS-028), with a warning
/// from 90% and a refusal above it (FS-029).
pub fn size_line(ui: &mut Ui, report: &SizeReport) {
    let palette = *Palette::of(ui.visuals().dark_mode);
    ui.label(
        RichText::new(tr!(
            "Size: {size} of {limit} bytes (an estimate)",
            size = report.size.to_string(),
            limit = report.limit.to_string()
        ))
        .text_style(Type::Small.style())
        .color(EDITOR_TYPE.color(&palette)),
    );
    if report.over {
        feedback::banner(
            ui,
            Status::Danger,
            &tr!(
                "The document is {size} bytes, above its limit of {limit} bytes: it cannot be saved.",
                size = report.size.to_string(),
                limit = report.limit.to_string()
            ),
            None,
        );
    } else if report.warn {
        feedback::banner(
            ui,
            Status::Warning,
            &tr!(
                "The document is {size} bytes, {percent}% of its limit of {limit} bytes.",
                size = report.size.to_string(),
                percent = report.percent().to_string(),
                limit = report.limit.to_string()
            ),
            None,
        );
    }
}

/// What every editor of a value is told.
#[derive(Clone, Copy, Debug)]
pub struct EditorContext<'a> {
    /// The database's edition (Standard when it is not known, FS-004).
    pub edition: Edition,
    pub settings: &'a DisplaySettings,
    pub this: &'a DatabaseName,
    pub system: Option<&'a SystemTime>,
}

impl EditorContext<'_> {
    fn show(&self) -> ShowContext<'_> {
        ShowContext {
            settings: self.settings,
            this: self.this,
            system: self.system,
        }
    }
}

/// A change of type being looked at (FS-085): the value's place, the type chosen, and whether
/// the loss is confirmed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Changing {
    at: Vec<usize>,
    kind: Option<Kind>,
    loss_confirmed: bool,
}

/// A change to the entries, made after they are drawn.
#[derive(Clone, Debug, PartialEq)]
enum Op {
    Remove(Vec<usize>),
    Move(Vec<usize>, bool),
    Add(Vec<usize>, Kind),
    /// A new item of this type before the item at the path.
    Insert(Vec<usize>, Kind),
    Replace(Vec<usize>, Draft),
    /// Remove the other entry of the map at the path that has this one's name (FS-084's
    /// confirmed replacement).
    ReplaceNamesake(Vec<usize>),
    Changing(Option<Changing>),
}

/// The draft at index path `at` among `entries`.
fn draft_at<'a>(entries: &'a mut [Entry], at: &[usize]) -> Option<&'a mut Draft> {
    let (first, rest) = at.split_first()?;
    let mut draft = &mut entries.get_mut(*first)?.draft;
    for index in rest {
        draft = match draft {
            Draft::Map(entries) => &mut entries.get_mut(*index)?.draft,
            Draft::Array(items) => items.get_mut(*index)?,
            _ => return None,
        };
    }
    Some(draft)
}

fn apply(entries: &mut Vec<Entry>, op: Op, changing: &mut Option<Changing>, this: &DatabaseName) {
    match op {
        Op::Remove(at) => {
            let Some((last, parent)) = at.split_last() else {
                return;
            };
            if parent.is_empty() {
                if *last < entries.len() {
                    entries.remove(*last);
                }
            } else {
                match draft_at(entries, parent) {
                    Some(Draft::Map(children)) if *last < children.len() => {
                        children.remove(*last);
                    }
                    Some(Draft::Array(items)) if *last < items.len() => {
                        items.remove(*last);
                    }
                    _ => {}
                }
            }
            *changing = None;
        }
        Op::Move(at, up) => {
            let Some((last, parent)) = at.split_last() else {
                return;
            };
            let target = if up {
                last.checked_sub(1)
            } else {
                last.checked_add(1)
            };
            if let (Some(Draft::Array(items)), Some(target)) = (draft_at(entries, parent), target)
                && target < items.len()
            {
                items.swap(*last, target);
            }
            *changing = None;
        }
        Op::Add(at, kind) => {
            let Some(new) = Draft::new(kind, this) else {
                return;
            };
            if at.is_empty() {
                entries.push(Entry {
                    name: String::new(),
                    draft: new,
                });
                return;
            }
            match draft_at(entries, &at) {
                Some(Draft::Map(children)) => children.push(Entry {
                    name: String::new(),
                    draft: new,
                }),
                Some(Draft::Array(items)) => items.push(new),
                _ => {}
            }
        }
        Op::Insert(at, kind) => {
            let (Some((index, parent)), Some(new)) = (at.split_last(), Draft::new(kind, this))
            else {
                return;
            };
            if let Some(Draft::Array(items)) = draft_at(entries, parent) {
                items.insert((*index).min(items.len()), new);
            }
            *changing = None;
        }
        Op::Replace(at, draft) => {
            if let Some(slot) = draft_at(entries, &at) {
                *slot = draft;
            }
            *changing = None;
        }
        Op::ReplaceNamesake(at) => {
            let Some((last, parent)) = at.split_last() else {
                return;
            };
            let siblings = if parent.is_empty() {
                Some(&mut *entries)
            } else {
                match draft_at(entries, parent) {
                    Some(Draft::Map(children)) => Some(children),
                    _ => None,
                }
            };
            if let Some(siblings) = siblings
                && let Some(name) = siblings.get(*last).map(|entry| entry.name.clone())
                && let Some(other) = siblings
                    .iter()
                    .enumerate()
                    .position(|(index, entry)| index != *last && entry.name == name)
            {
                siblings.remove(other);
            }
        }
        Op::Changing(next) => *changing = next,
    }
}

/// The record path of index path `at`: field names through maps, indexes through arrays.
fn record_path(entries: &[Entry], at: &[usize]) -> DiffPath {
    let mut steps = Vec::new();
    let Some((first, rest)) = at.split_first() else {
        return DiffPath(steps);
    };
    let Some(entry) = entries.get(*first) else {
        return DiffPath(steps);
    };
    steps.push(Step::Field(entry.name.clone()));
    let mut draft = &entry.draft;
    for index in rest {
        match draft {
            Draft::Map(children) => {
                let Some(child) = children.get(*index) else {
                    break;
                };
                steps.push(Step::Field(child.name.clone()));
                draft = &child.draft;
            }
            Draft::Array(items) => {
                let Some(item) = items.get(*index) else {
                    break;
                };
                steps.push(Step::Index(*index));
                draft = item;
            }
            _ => break,
        }
    }
    DiffPath(steps)
}

// ----- One value --------------------------------------------------------------------------------

/// What the caller keeps while one value is edited.
#[derive(Clone, Debug, PartialEq)]
pub struct ValueEditorState {
    /// The value as its editor holds it.
    pub draft: Draft,
    entries: Vec<Entry>,
    changing: Option<Changing>,
}

impl ValueEditorState {
    /// The editor of `value`.
    #[must_use]
    pub fn open(value: &Value, this: &DatabaseName) -> Self {
        Self {
            draft: Draft::of(value, this),
            entries: Vec::new(),
            changing: None,
        }
    }
}

/// What the caller tells the editor of one value.
#[derive(Clone, Copy, Debug)]
pub struct ValueEditorInput<'a> {
    /// The field's path, as the editor names the value.
    pub label: &'a str,
    /// The level of the value: 1 for a top-level field (FS-083).
    pub level: usize,
    /// The type of the container the value is in: a map for a field, an array for an item.
    pub parent: Kind,
    pub cx: EditorContext<'a>,
}

/// What the user asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum ValueEditorAction {
    /// The edited value, which reads back.
    Commit(Value),
    Cancel,
}

/// Edits one value. Enter in a one-line field, or `Mod+S`, commits; Escape cancels.
pub fn value_editor(
    ui: &mut Ui,
    id_salt: impl Hash + std::fmt::Debug,
    state: &mut ValueEditorState,
    input: &ValueEditorInput<'_>,
) -> Vec<ValueEditorAction> {
    let mut actions = Vec::new();
    ui.push_id(id_salt, |ui| {
        // The value is held as the only entry of a list, so one value and a document's fields
        // are drawn by the same code.
        state.entries = vec![Entry {
            name: input.label.to_owned(),
            draft: state.draft.clone(),
        }];
        let mut ops = Vec::new();
        let violations = Violations::default();
        let mut walk = Walk {
            cx: input.cx,
            ops: &mut ops,
            changing: state.changing.as_ref(),
            violations: &violations,
            root: &[],
        };
        if let Some(entry) = state.entries.first_mut() {
            walk.value(
                ui,
                &mut entry.draft,
                &[0],
                input.level.saturating_sub(1),
                input.parent,
                input.label,
            );
        }
        for op in ops {
            apply(&mut state.entries, op, &mut state.changing, input.cx.this);
        }
        if let Some(entry) = state.entries.first() {
            state.draft = entry.draft.clone();
        }
        let read = state.draft.value(input.cx.this, input.cx.edition);
        let keys = ui.input_mut(|keys| {
            (
                keys.consume_key(egui::Modifiers::COMMAND, egui::Key::S),
                keys.consume_key(egui::Modifiers::NONE, egui::Key::Escape),
            )
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = space::S;
            let commit = Button::primary(tr!("Done"))
                .disabled_if(read.as_ref().err().map(|error| error.message.clone()))
                .show(ui);
            if (commit.clicked() || keys.0)
                && let Ok(value) = &read
            {
                actions.push(ValueEditorAction::Commit(value.clone()));
            }
            if Button::new(tr!("Cancel")).show(ui).clicked() || keys.1 {
                actions.push(ValueEditorAction::Cancel);
            }
        });
    });
    actions
}

// ----- A document's fields ------------------------------------------------------------------------

/// What the caller keeps while a document's fields are edited as a form.
#[derive(Clone, Debug, PartialEq)]
pub struct FieldsEditorState {
    entries: Vec<Entry>,
    changing: Option<Changing>,
}

impl FieldsEditorState {
    /// The form opened on `fields`.
    #[must_use]
    pub fn open(fields: &Map, this: &DatabaseName) -> Self {
        Self {
            entries: super::editors::entries(fields, this),
            changing: None,
        }
    }

    /// The fields as their editors hold them.
    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The fields to change directly, as a test or a paste does.
    pub fn entries_mut(&mut self) -> &mut Vec<Entry> {
        &mut self.entries
    }

    /// The fields the form reads back as, or the first place that does not read back.
    ///
    /// # Errors
    ///
    /// The place and the reason.
    pub fn fields(&self, cx: &EditorContext<'_>) -> Result<Map, DraftError> {
        super::editors::map_value(&self.entries, cx.this, cx.edition, &DiffPath::default())
    }
}

/// What the caller tells the form.
#[derive(Clone, Copy, Debug)]
pub struct FieldsEditorInput<'a> {
    /// The name of the form (for example, "Fields of users/ada").
    pub label: &'a str,
    pub path: &'a DocumentPath,
    pub create_time: Option<Timestamp>,
    pub update_time: Option<Timestamp>,
    /// The fields as read, which the form opened with.
    pub opened: &'a Map,
    pub cx: EditorContext<'a>,
}

/// What the user asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum FieldsEditorAction {
    /// Save: the caller shows the difference (UX-114) and sends the update.
    Save(Edited),
    Cancel,
}

/// Edits a document's fields as a form.
pub fn fields_editor(
    ui: &mut Ui,
    id_salt: impl Hash + std::fmt::Debug,
    state: &mut FieldsEditorState,
    input: &FieldsEditorInput<'_>,
) -> Vec<FieldsEditorAction> {
    let mut actions = Vec::new();
    ui.push_id(id_salt, |ui| {
        let palette = *Palette::of(ui.visuals().dark_mode);
        document_header(
            ui,
            input.path,
            input.create_time,
            input.update_time,
            input.cx.this,
        );
        let read = state.fields(&input.cx);
        let violations = read.as_ref().map_or_else(
            |_| Violations::default(),
            |fields| validate_write(input.cx.edition, input.cx.this, input.path, fields),
        );
        if let Ok(fields) = &read {
            size_line(
                ui,
                &size_report(
                    firecraft_model::firestore::document_size(input.path, fields),
                    input.cx.edition,
                ),
            );
        }
        // The violations of the document as a whole; those of a field are under it.
        for violation in violations.listed() {
            if violation.place == Place::Document {
                problem_line(ui, &rule_text(violation.rule), &palette);
            }
        }
        if violations.unlisted() > 0 {
            problem_line(
                ui,
                &tr!(
                    one: "{count} more problem is not listed.",
                    other: "{count} more problems are not listed.",
                    count = violations.unlisted(),
                ),
                &palette,
            );
        }
        let mut ops = Vec::new();
        let root = state.entries.clone();
        let mut walk = Walk {
            cx: input.cx,
            ops: &mut ops,
            changing: state.changing.as_ref(),
            violations: &violations,
            root: &root,
        };
        let label = input.label.to_owned();
        ui.scope_builder(
            egui::UiBuilder::new()
                .accessibility_role(Role::List)
                .accessibility_label(label.as_str()),
            |ui| {
                walk.entries(ui, &mut state.entries, &[], 0, None);
            },
        );
        for op in ops {
            apply(&mut state.entries, op, &mut state.changing, input.cx.this);
        }

        let read = state.fields(&input.cx);
        let saving = match &read {
            Err(error) => Err(tr!(
                "Fix the problems first: {problem}",
                problem = error.message.as_str()
            )),
            Ok(fields) => {
                let violations =
                    validate_write(input.cx.edition, input.cx.this, input.path, fields);
                if violations.is_empty() {
                    Edited::of(input.opened, fields.clone())
                        .ok_or_else(|| tr!("Nothing has changed."))
                } else {
                    Err(tr!(
                        one: "Fix the problem first: {count} rule is broken.",
                        other: "Fix the problems first: {count} rules are broken.",
                        count = violations.total(),
                    ))
                }
            }
        };
        let save_key =
            ui.input_mut(|keys| keys.consume_key(egui::Modifiers::COMMAND, egui::Key::S));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = space::S;
            let save = Button::primary(tr!("Save"))
                .disabled_if(saving.as_ref().err().cloned())
                .show(ui);
            if (save.clicked() || save_key)
                && let Ok(edited) = &saving
            {
                actions.push(FieldsEditorAction::Save(edited.clone()));
            }
            if Button::new(tr!("Cancel")).show(ui).clicked() {
                actions.push(FieldsEditorAction::Cancel);
            }
        });
    });
    actions
}

fn problem_line(ui: &mut Ui, text: &str, palette: &Palette) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::XS;
        a11y::icon_label(
            ui,
            Icon::CircleAlert,
            tokens::icon::XS,
            EDITOR_PROBLEM.color(palette),
        );
        let said = ui.label(
            Type::Caption
                .wrapped(text)
                .color(EDITOR_PROBLEM.color(palette)),
        );
        a11y::node(&said, |node| {
            node.set_role(Role::Status);
            node.set_live(Live::Polite);
        });
    });
}

/// The walk that draws entries and values, collecting the changes the user asks for.
struct Walk<'w, 'a> {
    cx: EditorContext<'a>,
    ops: &'w mut Vec<Op>,
    changing: Option<&'w Changing>,
    violations: &'w Violations,
    /// The fields as they stood when the frame began, to name paths by.
    root: &'w [Entry],
}

impl Walk<'_, '_> {
    /// The violations of `validate_write` at the field `at` names.
    fn violations_at(&self, at: &[usize]) -> Vec<String> {
        if self.root.is_empty() {
            return Vec::new();
        }
        let path = record_path(self.root, at);
        self.violations
            .listed()
            .iter()
            .filter(|violation| match &violation.place {
                Place::Field(field) => {
                    let steps = field
                        .segments()
                        .iter()
                        .cloned()
                        .map(Step::Field)
                        .collect::<Vec<_>>();
                    steps == path.0
                }
                Place::Document => false,
            })
            .map(|violation| rule_text(violation.rule))
            .collect()
    }

    /// The entries of a map (the document's fields at `at` = [], with no `map` name), and its
    /// **Add field**.
    fn entries(
        &mut self,
        ui: &mut Ui,
        entries: &mut [Entry],
        at: &[usize],
        level: usize,
        map: Option<&str>,
    ) {
        let parent = Kind::Map;
        let palette = *Palette::of(ui.visuals().dark_mode);
        let count = entries.len();
        for index in 0..count {
            let mut here = at.to_vec();
            here.push(index);
            let duplicate = entries.get(index).is_some_and(|entry| {
                entries
                    .iter()
                    .enumerate()
                    .any(|(other, sibling)| other != index && sibling.name == entry.name)
            });
            let Some(entry) = entries.get_mut(index) else {
                continue;
            };
            ui.push_id(index, |ui| {
                ui.separator();
                let read_only = holds_read_only(&entry.draft);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = space::S;
                    let name_error = firecraft_model::firestore::check_field_name(&entry.name)
                        .err()
                        .map(|rule| {
                            rule_text(firecraft_model::firestore::WriteRule::FieldName(rule))
                        })
                        .or_else(|| {
                            duplicate.then(|| tr!("Another field of this map has the same name."))
                        });
                    // Each name field is told apart by its place (UX-128).
                    let position = index.saturating_add(1).to_string();
                    let name_label = map.map_or_else(
                        || tr!("Name of field {position}", position = position.as_str()),
                        |map| {
                            tr!(
                                "{map}: name of field {position}",
                                map = map,
                                position = position.as_str()
                            )
                        },
                    );
                    if needs_inert(ui, &entry.name, false) {
                        shown_inert(ui, &name_label, &entry.name, self.cx, &palette);
                    } else {
                        let field = TextField::new(name_label, &mut entry.name).error(name_error);
                        let field = if read_only {
                            field.disabled(tr!(
                                "This value is not edited, so its field keeps its name."
                            ))
                        } else {
                            field
                        };
                        field.show(ui);
                    }
                    if duplicate
                        && Button::caution(tr!("Replace the other field of this name"))
                            .show(ui)
                            .clicked()
                    {
                        self.ops.push(Op::ReplaceNamesake(here.clone()));
                    }
                    let remove = Button::quiet(tr!("Remove field"))
                        .icon(Icon::Trash)
                        .disabled_if(read_only.then(|| {
                            tr!("FireCraft keeps a value it does not edit as it was read.")
                        }))
                        .show(ui);
                    if remove.clicked() {
                        self.ops.push(Op::Remove(here.clone()));
                    }
                });
                let label = value::inert(&entry.name).0;
                self.value(ui, &mut entry.draft, &here, level, parent, &label);
                for problem in self.violations_at(&here) {
                    problem_line(ui, &problem, &palette);
                }
            });
        }
        self.add_menu(ui, at, level, parent, Kind::Map);
    }

    /// **Add field** or **Add item**: every type the container may take, the others disabled
    /// with the reason (FS-083, UX-083).
    fn add_menu(&mut self, ui: &mut Ui, at: &[usize], level: usize, parent: Kind, this_kind: Kind) {
        let _ = parent;
        let label = if this_kind == Kind::Array {
            tr!("Add item")
        } else {
            tr!("Add field")
        };
        if let Some(kind) = self.kind_menu(ui, &label, this_kind, level) {
            self.ops.push(Op::Add(at.to_vec(), kind));
        }
    }

    /// A menu of every type a value in a `container` at `level` may take, the others disabled
    /// with the reason (FS-083, UX-083): the type chosen.
    fn kind_menu(&self, ui: &mut Ui, label: &str, container: Kind, level: usize) -> Option<Kind> {
        let edition = self.cx.edition;
        let mut chosen = None;
        menu_button(ui, label, Some(Icon::Plus), |ui| {
            for kind in KINDS {
                if kind == Kind::Vector {
                    continue;
                }
                let item = MenuItem::new(type_name(kind));
                let item = match may_add(container, level, kind, edition) {
                    Ok(()) => item,
                    Err(reason) => item.disabled(reason),
                };
                if item.show(ui).clicked() {
                    chosen = Some(kind);
                    ui.close();
                }
            }
        });
        chosen
    }

    /// One value: its type, its editor, and **Change type**.
    fn value(
        &mut self,
        ui: &mut Ui,
        draft: &mut Draft,
        at: &[usize],
        level: usize,
        parent: Kind,
        label: &str,
    ) {
        let palette = *Palette::of(ui.visuals().dark_mode);
        let kind = draft.kind();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = space::XS;
            let icon =
                ui.label(DataIcon::of(kind).text(tokens::icon::S, EDITOR_TYPE.color(&palette)));
            a11y::node(&icon, egui::accesskit::Node::set_hidden);
            ui.label(
                RichText::new(type_name(kind))
                    .text_style(Type::Small.style())
                    .color(EDITOR_TYPE.color(&palette)),
            );
            if !matches!(draft, Draft::ReadOnly(_)) {
                let open = self.changing.is_some_and(|changing| changing.at == at);
                if Button::quiet(tr!("Change type"))
                    .selected(open)
                    .show(ui)
                    .clicked()
                {
                    self.ops.push(Op::Changing((!open).then(|| Changing {
                        at: at.to_vec(),
                        kind: None,
                        loss_confirmed: false,
                    })));
                }
            }
        });
        if let Some(changing) = self.changing.filter(|changing| changing.at == at).cloned() {
            self.type_change(ui, draft, at, &changing, &palette);
        }
        let cx = self.cx;
        let show = cx.show();
        match draft {
            Draft::Null => {
                ui.label(model_text_null(&show));
            }
            Draft::Boolean(flag) => {
                let mut selected = usize::from(*flag);
                choice::segmented(
                    ui,
                    &named(label, &type_name(Kind::Boolean)),
                    &mut selected,
                    &[
                        model_text::format_boolean(false),
                        model_text::format_boolean(true),
                    ],
                    None,
                );
                *flag = selected == 1;
            }
            Draft::Integer(text) => {
                let error = model_text::parse_integer(text).err().map(text_error);
                TextField::number(named(label, &type_name(Kind::Integer)), text)
                    .error(error)
                    .show(ui);
            }
            Draft::Double(text) => {
                let error = model_text::parse_double(text).err().map(text_error);
                TextField::new(named(label, &type_name(Kind::Double)), text)
                    .kind(crate::components::FieldKind::Text)
                    .hint(tr!(
                        "A double: 42 stays a double. NaN, Infinity and -Infinity are allowed."
                    ))
                    .error(error)
                    .show(ui);
            }
            Draft::Timestamp(text) => {
                let parsed = model_text::parse_timestamp(text);
                let hint = parsed.as_ref().ok().map_or_else(
                    || tr!("RFC 3339 with its zone; stored in UTC to the microsecond."),
                    |time| {
                        tr!(
                            "In the display time zone: {time}",
                            time = value::timestamp_text(*time, &show).0
                        )
                    },
                );
                TextField::new(named(label, &type_name(Kind::Timestamp)), text)
                    .width(wide(ui))
                    .hint(hint)
                    .error(parsed.err().map(text_error))
                    .show(ui);
            }
            Draft::String(text) if needs_inert(ui, text, true) => {
                shown_inert(
                    ui,
                    &named(label, &type_name(Kind::String)),
                    text,
                    cx,
                    &palette,
                );
            }
            Draft::String(text) => {
                let (size, limit) = value_bytes(&Value::String(text.clone()), cx.edition);
                let error = (size > limit).then(|| {
                    super::json::range_text(firecraft_model::firestore::RangeRule::StringSize {
                        limit,
                    })
                });
                TextArea::new(named(label, &type_name(Kind::String)), text)
                    .rows(STRING_EDITOR_ROWS)
                    .hint(tr!(
                        "{size} of {limit} bytes",
                        size = size.to_string(),
                        limit = limit.to_string()
                    ))
                    .error(error)
                    .show(ui);
            }
            Draft::Bytes { text, form } => {
                let mut selected = usize::from(*form == BytesForm::Hex);
                choice::segmented(
                    ui,
                    &named(label, &tr!("Bytes entered as")),
                    &mut selected,
                    &[tr!("Base64"), tr!("Hexadecimal")],
                    None,
                );
                let wanted = if selected == 1 {
                    BytesForm::Hex
                } else {
                    BytesForm::Base64
                };
                if wanted != *form {
                    // The same bytes, written the other way, when they read.
                    let read = match form {
                        BytesForm::Base64 => model_text::parse_bytes(text),
                        BytesForm::Hex => model_text::parse_bytes_hex(text),
                    };
                    if let Ok(bytes) = read {
                        *text = match wanted {
                            BytesForm::Base64 => model_text::format_bytes(&bytes),
                            BytesForm::Hex => model_text::format_bytes_hex(&bytes),
                        };
                    }
                    *form = wanted;
                }
                let read = match form {
                    BytesForm::Base64 => model_text::parse_bytes(text),
                    BytesForm::Hex => model_text::parse_bytes_hex(text),
                };
                let error = match &read {
                    Err(error) => Some(text_error(*error)),
                    Ok(bytes) => {
                        let (size, limit) = value_bytes(&Value::Bytes(bytes.clone()), cx.edition);
                        (size > limit).then(|| {
                            super::json::range_text(
                                firecraft_model::firestore::RangeRule::BytesSize { limit },
                            )
                        })
                    }
                };
                TextField::new(named(label, &type_name(Kind::Bytes)), text)
                    .width(wide(ui))
                    .error(error)
                    .show(ui);
            }
            Draft::Reference {
                path,
                other_database,
                database,
                project,
            } => {
                if let Some(project) = project {
                    // A reference read into another project: its project and database are
                    // shown, and only its path is edited.
                    ui.label(tr!(
                        "In project {project}, database {database}",
                        project = value::inert(project).0,
                        database = value::inert(database).0
                    ));
                } else {
                    choice::checkbox(
                        ui,
                        other_database,
                        &named(label, &tr!("In another database of this project")),
                        false,
                        None,
                    );
                    if *other_database {
                        TextField::new(named(label, &tr!("Database ID")), database).show(ui);
                    }
                }
                let error = Draft::Reference {
                    path: path.clone(),
                    other_database: *other_database,
                    database: database.clone(),
                    project: project.clone(),
                }
                .value(cx.this, cx.edition)
                .err()
                .map(|error| error.message);
                if needs_inert(ui, path, false) {
                    shown_inert(ui, &named(label, &tr!("Document path")), path, cx, &palette);
                } else {
                    TextField::new(named(label, &tr!("Document path")), path)
                        .width(wide(ui))
                        .error(error)
                        .show(ui);
                }
            }
            Draft::GeoPoint {
                latitude,
                longitude,
            } => {
                let coordinate_error = |text: &str, latitude: bool| {
                    let number = match model_text::parse_double(text) {
                        Ok(number) => number,
                        Err(error) => return Some(text_error(error)),
                    };
                    let point = if latitude {
                        GeoPoint {
                            latitude: number,
                            longitude: 0.0,
                        }
                    } else {
                        GeoPoint {
                            latitude: 0.0,
                            longitude: number,
                        }
                    };
                    check_geopoint(point).err().map(super::json::range_text)
                };
                let latitude_error = coordinate_error(latitude, true);
                let longitude_error = coordinate_error(longitude, false);
                ui.horizontal_wrapped(|ui| {
                    TextField::new(named(label, &tr!("Latitude")), latitude)
                        .error(latitude_error)
                        .show(ui);
                    TextField::new(named(label, &tr!("Longitude")), longitude)
                        .error(longitude_error)
                        .show(ui);
                });
            }
            Draft::Array(items) => {
                let count = items.len();
                ui.indent(label.to_owned(), |ui| {
                    ui.spacing_mut().indent = NESTED_INDENT;
                    for index in 0..count {
                        let mut here = at.to_vec();
                        here.push(index);
                        ui.push_id(index, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = space::S;
                                ui.label(tr!("Item {index}", index = index.to_string()));
                                let first = (index == 0).then(|| tr!("This is the first item."));
                                if Button::quiet(tr!("Move up"))
                                    .icon(Icon::ChevronUp)
                                    .disabled_if(first)
                                    .show(ui)
                                    .clicked()
                                {
                                    self.ops.push(Op::Move(here.clone(), true));
                                }
                                let last = (index.saturating_add(1) == count)
                                    .then(|| tr!("This is the last item."));
                                if Button::quiet(tr!("Move down"))
                                    .icon(Icon::ChevronDown)
                                    .disabled_if(last)
                                    .show(ui)
                                    .clicked()
                                {
                                    self.ops.push(Op::Move(here.clone(), false));
                                }
                                if Button::quiet(tr!("Remove item"))
                                    .icon(Icon::Trash)
                                    .show(ui)
                                    .clicked()
                                {
                                    self.ops.push(Op::Remove(here.clone()));
                                }
                                // An item may be added at any position (FS-081).
                                if let Some(kind) = self.kind_menu(
                                    ui,
                                    &tr!("Insert item before"),
                                    Kind::Array,
                                    level.saturating_add(1),
                                ) {
                                    self.ops.push(Op::Insert(here.clone(), kind));
                                }
                            });
                            if let Some(item) = items.get_mut(index) {
                                let item_label = tr!(
                                    "{field}, item {index}",
                                    field = label,
                                    index = index.to_string()
                                );
                                self.value(
                                    ui,
                                    item,
                                    &here,
                                    level.saturating_add(1),
                                    Kind::Array,
                                    &item_label,
                                );
                            }
                        });
                    }
                    self.add_menu(ui, at, level.saturating_add(1), parent, Kind::Array);
                });
            }
            Draft::Map(children) => {
                ui.indent(label.to_owned(), |ui| {
                    ui.spacing_mut().indent = NESTED_INDENT;
                    self.entries(ui, children, at, level.saturating_add(1), Some(label));
                });
            }
            Draft::ReadOnly(value) => {
                let mut shown = value::show(Some(value), &show);
                value::mark_missing_glyphs(ui.ctx(), &cx.settings.data_font_id(), &mut shown);
                let text = ui.label(RichText::new(shown.text).font(cx.settings.data_font_id()));
                let reason = if matches!(value, Value::Vector(_)) {
                    tr!("FireCraft does not edit a vector yet; it is kept as it was read.")
                } else {
                    tr!(
                        "This map holds a name Firestore reserves; FireCraft keeps it as it was read."
                    )
                };
                let accessible = shown.accessible;
                a11y::node(&text, |node| {
                    node.set_value(accessible.as_str());
                    node.set_read_only();
                });
                ui.label(
                    RichText::new(reason)
                        .text_style(Type::Small.style())
                        .color(EDITOR_TYPE.color(&palette)),
                );
            }
        }
    }

    /// **Change type** open on a value (FS-085): every type it may become, what it becomes
    /// there, and the action that applies it.
    fn type_change(
        &mut self,
        ui: &mut Ui,
        draft: &Draft,
        at: &[usize],
        changing: &Changing,
        palette: &Palette,
    ) {
        let cx = self.cx;
        let show = cx.show();
        crate::components::layout::card(ui, Some(&tr!("Change type")), |ui| {
            let value = match draft.value(cx.this, cx.edition) {
                Ok(value) => value,
                Err(error) => {
                    problem_line(
                        ui,
                        &tr!(
                            "Fix the value first: {problem}",
                            problem = error.message.as_str()
                        ),
                        palette,
                    );
                    return;
                }
            };
            let changes = type_changes(&value, &KINDS, cx.this);
            if changes.is_empty() {
                ui.label(tr!("This value cannot change its type."));
                return;
            }
            let names = changes
                .iter()
                .map(|change| type_name(change.kind))
                .collect::<Vec<_>>();
            let mut selected = changing
                .kind
                .and_then(|kind| changes.iter().position(|change| change.kind == kind))
                .unwrap_or(usize::MAX);
            let before = selected;
            choice::radio_group(ui, &tr!("New type"), &mut selected, &names, None);
            let mut next = changing.clone();
            if selected != before {
                next.kind = changes.get(selected).map(|change| change.kind);
                next.loss_confirmed = false;
                self.ops.push(Op::Changing(Some(next.clone())));
            }
            let Some(change) = changes.get(selected) else {
                return;
            };
            let (converted, lossy) = match &change.outcome {
                Outcome::Exact(value) => (value, false),
                Outcome::Lossy(value) => (value, true),
                Outcome::Refused(reason) => {
                    problem_line(ui, reason, palette);
                    return;
                }
            };
            let shown = value::show(Some(converted), &show);
            ui.label(tr!("Becomes: {value}", value = shown.text.as_str()));
            let mut confirmed = next.loss_confirmed;
            if lossy {
                choice::checkbox(
                    ui,
                    &mut confirmed,
                    &tr!("I accept that this change loses part of the value."),
                    false,
                    None,
                );
                if confirmed != next.loss_confirmed {
                    next.loss_confirmed = confirmed;
                    self.ops.push(Op::Changing(Some(next.clone())));
                }
            }
            ui.horizontal_wrapped(|ui| {
                let apply = Button::primary(tr!("Apply new type"))
                    .disabled_if((lossy && !confirmed).then(|| tr!("Confirm the loss first.")))
                    .show(ui);
                if apply.clicked() {
                    self.ops
                        .push(Op::Replace(at.to_vec(), Draft::of(converted, cx.this)));
                }
                if Button::new(tr!("Keep the type")).show(ui).clicked() {
                    self.ops.push(Op::Changing(None));
                }
            });
        });
    }
}

/// Whether `text` holds a character a field would not show as it is: a control or format
/// character or an override of direction (SEC-030), in a `multiline` field line breaks and tabs
/// aside, or one the interface's fonts lack (UX-067). Such a text is shown inert, with marks,
/// not in a field, and is edited as Typed JSON, which writes it with escapes.
fn needs_inert(ui: &Ui, text: &str, multiline: bool) -> bool {
    let hidden = text.chars().any(|character| {
        !(multiline && matches!(character, '\n' | '\t')) && must_escape(character)
    });
    let font = egui::FontId::proportional(Type::Body.font().size);
    hidden || value::drawable(ui.ctx(), &font, text).1
}

/// A text with hidden characters, shown inert under its name with the reason it is not edited
/// here (SEC-030, UX-083).
fn shown_inert(ui: &mut Ui, name: &str, text: &str, cx: EditorContext<'_>, palette: &Palette) {
    ui.vertical(|ui| {
        ui.label(
            RichText::new(name)
                .text_style(Type::Small.style())
                .color(EDITOR_TYPE.color(palette)),
        );
        let shown = value::inert(text).0;
        let font = cx.settings.data_font_id();
        let drawn = value::drawable(ui.ctx(), &font, &shown).0;
        let label = ui.label(RichText::new(drawn).font(font));
        a11y::node(&label, |node| {
            node.set_label(name);
            node.set_value(shown.as_str());
            node.set_read_only();
        });
        ui.label(
            RichText::new(tr!(
                "This text holds characters shown here as marks: invisible ones, control characters or characters the fonts lack. Edit it as Typed JSON, which writes them as escapes."
            ))
            .text_style(Type::Small.style())
            .color(EDITOR_TYPE.color(palette)),
        );
    });
}

/// The width of a field for a long text: [`WIDE_FIELD_WIDTH`], or what room there is.
fn wide(ui: &Ui) -> f32 {
    WIDE_FIELD_WIDTH.min(ui.available_width())
}

/// The name of one input of the value `label` names: its type, or a part of it (UX-128).
fn named(label: &str, part: &str) -> String {
    tr!("{value}: {part}", value = label, part = part)
}

/// Whether a draft is, or holds, a value FireCraft does not edit (FS-094).
fn holds_read_only(draft: &Draft) -> bool {
    match draft {
        Draft::ReadOnly(_) => true,
        Draft::Map(entries) => entries.iter().any(|entry| holds_read_only(&entry.draft)),
        Draft::Array(items) => items.iter().any(holds_read_only),
        _ => false,
    }
}

/// The text of null, as the model writes it.
fn model_text_null(show: &ShowContext<'_>) -> String {
    value::show(Some(&Value::Null), show).text
}
