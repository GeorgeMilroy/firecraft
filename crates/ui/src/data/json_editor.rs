//! The JSON editor (UX-112, UX-216, FS-086, FS-220): a document's fields edited as Typed JSON,
//! checked as the user types, with the place of the first problem marked in the text and said
//! in words; saving is refused while there is a problem, and the reason is given.
//!
//! The check is the model's ([`check`]): the text is read, decoded as Typed JSON of a map,
//! every value FireCraft does not edit is compared with the document as it was opened (FS-094),
//! and the fields are judged by `validate_write` with the edition the caller states, the size
//! against its limit with a warning from 90% (FS-029). The document's path and times are shown
//! and are not part of the text.
//!
//! **Format** writes the text again, indented; **Wrap lines** wraps long lines; **Insert** puts
//! a snippet of any Typed JSON marker at the cursor; **Open link** asks the caller to open the
//! web address in the string at the cursor, which it does only through SEC-032's confirmation.
//! Each timestamp's line shows the time in the display time zone, and each reference's line its
//! database and path, computed from the text alone.
//!
//! Saving returns the decoded fields, their difference from the document as read and the field
//! paths of FS-087's mask ([`Edited`]); the caller shows the difference (UX-114), and builds
//! and sends the write.

use std::hash::Hash;
use std::sync::Arc;

use egui::accesskit::{Invalid, Live, Role};
use egui::text::{CCursor, CCursorRange, LayoutJob, TextFormat};
use egui::text_edit::TextEditState;
use egui::{FontId, Galley, Key, Modifiers, Pos2, TextEdit, Ui};
use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, DocumentPath, Edition, Map, Timestamp};
use firecraft_model::must_escape;
use firecraft_model::outside::MARK;

use super::editors::{Edited, size_report};
use super::editors_view::{document_header, size_line};
use super::find::{self, FindState};
use super::json::{
    Checked, EditContext, Markers, Outline, Problem, check, fields_text, format_text, hints,
    link_at,
};
use super::json_view::{JSON_MUTED, LineLook, append_line, find_in};
use super::settings::{DataFace as _, DisplaySettings};
use super::value::ShowContext;
use crate::a11y;
use crate::appearance::{Look, LookOf as _};
use crate::components::menu::{MenuItem, menu_button};
use crate::components::{Button, choice};
use crate::dates::SystemTime;
use crate::fonts::Type;
use crate::icons::Icon;
use crate::ident;
use crate::tokens::color::{Palette, Token};
use crate::tokens::contrast::{Ink, PANELS};
use crate::tokens::data::JSON_EDITOR_ROWS;
use crate::tokens::{self, space};

/// The mark under the first problem's place, and the text that says it.
pub(super) const PROBLEM_MARK: Ink = Ink::graphic(Token::Danger, &[Token::Field]);
pub(super) const PROBLEM_TEXT: Ink = Ink::text(Token::Danger, PANELS);
/// An inline hint.
pub(super) const HINT_TEXT: Ink = Ink::text(Token::TextMuted, &[Token::Field]);

/// What the user asked for.
#[derive(Clone, PartialEq)]
pub enum JsonEditorAction {
    /// Save the edited fields; the caller shows the difference and sends the write.
    Save(Edited),
    /// Close the editor without saving.
    Cancel,
    /// Open this web address, which the caller does only through SEC-032's confirmation.
    OpenLink(String),
}

/// What the caller hands in each frame.
#[derive(Clone, Copy, Debug)]
pub struct JsonEditorInput<'a> {
    /// The name of the editor (for example, "Fields of users/ada as Typed JSON").
    pub label: &'a str,
    pub path: &'a DocumentPath,
    pub create_time: Option<Timestamp>,
    pub update_time: Option<Timestamp>,
    /// The fields as read, which the editor opened with.
    pub opened: &'a Map,
    /// The database's edition (Standard when it is not known, FS-004).
    pub edition: Edition,
    pub settings: &'a DisplaySettings,
    pub this: &'a DatabaseName,
    pub system: Option<&'a SystemTime>,
}

/// What shapes the laid-out text: the text, the wrap width, the first problem's place, the
/// theme and the matches of Find.
type LaidKey = (
    String,
    u32,
    Option<usize>,
    bool,
    Vec<std::ops::Range<usize>>,
);

/// The laid-out text, kept while nothing that shapes it changes.
#[derive(Clone, Default)]
struct Laid {
    key: Option<LaidKey>,
    galley: Option<Arc<Galley>>,
}

/// What the caller keeps while the editor is open. It has no `Debug` form: the text is the
/// document's data (SEC-091).
#[derive(Clone)]
pub struct JsonEditorState {
    text: String,
    /// Whether long lines wrap (UX-216).
    pub wrap: bool,
    /// The find bar (UX-108).
    pub find: FindState,
    checked: Checked,
    checked_text: Option<String>,
    outline: Outline,
    hints: Vec<(usize, String)>,
    markers: Option<Markers>,
    matches: Vec<std::ops::Range<usize>>,
    /// The query and case the matches were found for.
    found_for: (String, bool),
    laid: Laid,
    /// A problem of the last Format, shown until the text changes.
    format_problem: Option<Problem>,
    /// Put the text cursor here in the next frame, a character index.
    place_cursor: Option<(usize, usize)>,
}

impl JsonEditorState {
    /// The editor opened on `fields`, written as Typed JSON.
    #[must_use]
    pub fn open(fields: &Map, this: &DatabaseName) -> Self {
        Self::with_text(fields_text(fields, this))
    }

    /// The editor holding `text`, as if the user had typed it.
    #[must_use]
    pub fn with_text(text: String) -> Self {
        Self {
            text,
            wrap: false,
            find: FindState::default(),
            checked: Checked::default(),
            checked_text: None,
            outline: Outline::default(),
            hints: Vec::new(),
            markers: None,
            matches: Vec::new(),
            found_for: (String::new(), false),
            laid: Laid::default(),
            format_problem: None,
            place_cursor: None,
        }
    }

    /// The text as it stands.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Replaces the text, as typing would.
    pub fn set_text(&mut self, text: String) {
        self.text = text;
    }

    /// The last check of the text.
    #[must_use]
    pub const fn checked(&self) -> &Checked {
        &self.checked
    }

    /// The inline hints, each with its line from 0 (FS-220).
    #[must_use]
    pub fn hints(&self) -> &[(usize, String)] {
        &self.hints
    }

    /// Writes the text again, indented (UX-216); a text the model cannot read stays as it is
    /// and the problem is shown.
    pub fn format(&mut self) {
        match format_text(&self.text) {
            Ok(text) => {
                self.text = text;
                self.format_problem = None;
            }
            Err(problem) => self.format_problem = Some(problem),
        }
    }

    /// Inserts `snippet` at character `at`, and puts the cursor after it.
    pub fn insert(&mut self, at: usize, snippet: &str) {
        let byte = self
            .text
            .char_indices()
            .nth(at)
            .map_or(self.text.len(), |(index, _)| index);
        self.text.insert_str(byte, snippet);
        let after = at.saturating_add(snippet.chars().count());
        self.place_cursor = Some((after, after));
    }

    /// Checks the text again when it changed, with what goes with a check: the outline, the
    /// hints and the matches of Find.
    fn refresh(&mut self, input: &JsonEditorInput<'_>) {
        if self.checked_text.as_deref() == Some(self.text.as_str()) {
            return;
        }
        let cx = EditContext {
            edition: input.edition,
            this: input.this,
            path: input.path,
            opened: input.opened,
        };
        self.checked = check(&self.text, &cx);
        self.outline = Outline::of(&self.text, false);
        let markers = self.markers.get_or_insert_with(|| Markers::new(input.this));
        let show = ShowContext {
            settings: input.settings,
            this: input.this,
            system: input.system,
        };
        self.hints = hints(&self.text, &self.outline, markers, &show);
        self.find_matches();
        self.checked_text = Some(self.text.clone());
        self.format_problem = None;
    }

    fn find_matches(&mut self) {
        self.matches.clear();
        self.found_for = (self.find.query.clone(), self.find.match_case);
        if self.find.query.is_empty() {
            return;
        }
        for line in 0..self.outline.len() {
            let start = self.outline.starts.get(line).copied().unwrap_or(0);
            let content = self.outline.line(&self.text, line);
            for range in find_in(content, &self.find.query, self.find.match_case) {
                self.matches
                    .push(start.saturating_add(range.start)..start.saturating_add(range.end));
            }
        }
    }

    /// Selects the current match, which scrolls it into view.
    fn reveal_match(&mut self) {
        if let Some(range) = self.matches.get(self.find.current).cloned() {
            let start = char_index(&self.text, range.start);
            let end = char_index(&self.text, range.end);
            self.place_cursor = Some((start, end));
        }
    }

    /// What saving would hand back, or why it cannot be saved.
    ///
    /// # Errors
    ///
    /// The reason, in words.
    pub fn edited(&self, opened: &Map) -> Result<Edited, String> {
        if !self.checked.is_valid() {
            return Err(tr!("Fix the problems in the text first."));
        }
        let fields = self.checked.fields.clone().unwrap_or_default();
        Edited::of(opened, fields).ok_or_else(|| tr!("Nothing has changed."))
    }
}

/// The character index of byte `offset` of `text`.
fn char_index(text: &str, offset: usize) -> usize {
    text.get(..offset)
        .map_or(0, |before| before.chars().count())
}

/// Draws the editor.
pub fn json_editor(
    ui: &mut Ui,
    id_salt: impl Hash + std::fmt::Debug,
    state: &mut JsonEditorState,
    input: &JsonEditorInput<'_>,
) -> Vec<JsonEditorAction> {
    let id = ui.make_persistent_id(id_salt);
    let edit_id = id.with(ident!("text"));
    let mut actions = Vec::new();
    state.refresh(input);
    let palette = *Palette::of(ui.visuals().dark_mode);

    document_header(
        ui,
        input.path,
        input.create_time,
        input.update_time,
        input.this,
    );
    if let Some(size) = state.checked.size {
        size_line(ui, &size_report(size, input.edition));
    }
    let cursor = TextEditState::load(ui.ctx(), edit_id)
        .and_then(|edit| edit.cursor.char_range())
        .map(|range| range.primary.index.0);
    toolbar(ui, state, input, cursor, &mut actions);
    let events = find::find_bar(ui, &mut state.find, state.matches.len());
    // A query set by the caller is found as one typed would be.
    let stale = state.found_for.0 != state.find.query || state.found_for.1 != state.find.match_case;
    if events.changed || stale {
        state.find_matches();
        state.reveal_match();
    }
    if events.moved {
        state.reveal_match();
    }

    let output = text_area(ui, edit_id, state, input, &palette);
    paint_hints(ui, state, &output, input, &palette);
    problems(ui, state, &output.response.response, &palette);

    // Mod+S saves from the text (section 10); Enter is a line break there.
    let save_key = output.response.response.has_focus()
        && ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::S));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::S;
        let edited = state.edited(input.opened);
        let save = Button::primary(tr!("Save"))
            .disabled_if(edited.as_ref().err().cloned())
            .show(ui);
        if (save.clicked() || save_key)
            && let Ok(edited) = edited
        {
            actions.push(JsonEditorAction::Save(edited));
        }
        if Button::new(tr!("Cancel")).show(ui).clicked() {
            actions.push(JsonEditorAction::Cancel);
        }
    });
    actions
}

fn toolbar(
    ui: &mut Ui,
    state: &mut JsonEditorState,
    input: &JsonEditorInput<'_>,
    cursor: Option<usize>,
    actions: &mut Vec<JsonEditorAction>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = space::S;
        if Button::quiet(tr!("Format")).show(ui).clicked() {
            state.format();
        }
        choice::checkbox(ui, &mut state.wrap, &tr!("Wrap lines"), false, None);
        let markers = state
            .markers
            .get_or_insert_with(|| Markers::new(input.this))
            .clone();
        let at = cursor.unwrap_or_else(|| state.text.chars().count());
        menu_button(ui, &tr!("Insert"), Some(Icon::Plus), |ui| {
            for snippet in markers.snippets() {
                let shown = tr!(
                    "{marker}: {snippet}",
                    marker = snippet.marker.as_str(),
                    snippet = snippet.text.as_str()
                );
                if MenuItem::new(shown).show(ui).clicked() {
                    state.insert(at, &snippet.text);
                    ui.close();
                }
            }
        });
        let offset = cursor.map(|at| {
            state
                .text
                .char_indices()
                .nth(at)
                .map_or(state.text.len(), |(index, _)| index)
        });
        let link = offset.and_then(|offset| link_at(&state.text, &state.outline, offset));
        let open = Button::quiet(tr!("Open link"))
            .icon(Icon::ExternalLink)
            .disabled_if(
                link.is_none()
                    .then(|| tr!("Put the cursor in a string that is a web address.")),
            )
            .show(ui);
        if open.clicked()
            && let Some(link) = link
        {
            actions.push(JsonEditorAction::OpenLink(link));
        }
        if Button::quiet(tr!("Find"))
            .icon(Icon::Search)
            .show(ui)
            .clicked()
        {
            state.find.open();
        }
    });
}

/// The text, laid out with its colors, its marks and its matches.
#[allow(
    clippy::too_many_lines,
    reason = "the text area and its layouter, read together"
)]
fn text_area(
    ui: &mut Ui,
    edit_id: egui::Id,
    state: &mut JsonEditorState,
    input: &JsonEditorInput<'_>,
    palette: &Palette,
) -> egui::text_edit::TextEditOutput {
    let label = ui.label(
        egui::RichText::new(input.label)
            .text_style(Type::Small.style())
            .color(JSON_MUTED.color(palette)),
    );
    let font = input.settings.data_font_id();
    let first_problem = state
        .format_problem
        .as_ref()
        .or_else(|| state.checked.problems.first())
        .and_then(|problem| problem.at)
        .map(|at| at.offset);
    let markers = state
        .markers
        .get_or_insert_with(|| Markers::new(input.this))
        .clone();
    let current = state.matches.get(state.find.current).cloned();
    let matches = state.matches.clone();
    let wrap = state.wrap;
    let JsonEditorState {
        text,
        laid,
        place_cursor,
        ..
    } = state;
    let dark = ui.visuals().dark_mode;
    let mut layouter = |ui: &Ui, buffer: &dyn egui::TextBuffer, wrap_width: f32| {
        let source = buffer.as_str();
        let width = if wrap { wrap_width } else { f32::INFINITY };
        let key = (
            source.to_owned(),
            width.to_bits(),
            first_problem,
            dark,
            matches.clone(),
        );
        if laid.key.as_ref() == Some(&key)
            && let Some(galley) = &laid.galley
        {
            return Arc::clone(galley);
        }
        let mut job = LayoutJob::default();
        let mut start = 0_usize;
        for (index, line) in source.split('\n').enumerate() {
            if index > 0 {
                job.append(
                    "\n",
                    0.0,
                    TextFormat::simple(font.clone(), JSON_MUTED.color(palette)),
                );
            }
            let end = start.saturating_add(line.len());
            // Characters that would not be drawn as themselves are drawn as the mark, one for
            // one, so the cursor stays where the text is.
            let shown = line
                .chars()
                .map(|character| {
                    if character != '\t' && must_escape(character) {
                        MARK
                    } else {
                        character
                    }
                })
                .collect::<String>();
            let line_matches = matches
                .iter()
                .filter(|range| range.start >= start && range.end <= end)
                .map(|range| {
                    (
                        range.start.saturating_sub(start)..range.end.saturating_sub(start),
                        Some(range) == current.as_ref(),
                    )
                })
                .collect::<Vec<_>>();
            // A mark is longer in bytes than what it stands for: such a line is drawn plain.
            let same = shown.len() == line.len();
            let underline = first_problem
                .filter(|offset| (start..=end).contains(offset))
                .map(|offset| {
                    let within = offset.saturating_sub(start);
                    let within = if same {
                        within
                    } else {
                        // The same character, counted in the line as drawn.
                        let characters = line
                            .get(..within)
                            .map_or(0, |before| before.chars().count());
                        shown
                            .char_indices()
                            .nth(characters)
                            .map_or(shown.len(), |(byte, _)| byte)
                    };
                    (within, PROBLEM_MARK.color(palette))
                });
            let empty: &[(std::ops::Range<usize>, bool)] = &[];
            append_line(
                &mut job,
                &LineLook {
                    ctx: ui.ctx(),
                    markers: &markers,
                    colored: same,
                    matches: if same { &line_matches } else { empty },
                    underline,
                    font: &font,
                    palette,
                },
                &shown,
            );
            start = end.saturating_add(1);
        }
        job.wrap.max_width = width;
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        laid.key = Some(key);
        laid.galley = Some(Arc::clone(&galley));
        galley
    };
    let look = Look::of(ui.ctx());
    let rows = JSON_EDITOR_ROWS;
    let palette_copy = *palette;
    let output = crate::components::styled(ui, |ui| {
        if first_problem.is_some() {
            crate::components::field::invalid_edges(ui, &palette_copy);
        }
        let mut edit = TextEdit::multiline(text)
            .id(edit_id)
            .code_editor()
            .lock_focus(true)
            .font(font.clone())
            .desired_rows(rows)
            .desired_width(ui.available_width())
            .min_size(egui::vec2(look.min_target(), look.control_height()))
            .layouter(&mut layouter);
        if !wrap {
            edit = edit.clip_text(true);
        }
        egui::ScrollArea::both()
            .id_salt(edit_id.with(ident!("scroll")))
            .max_height(look.row_height() * rows as f32)
            .auto_shrink([false, true])
            .show(ui, |ui| edit.show(ui))
            .inner
    });
    if let Some((start, end)) = place_cursor.take()
        && let Some(mut edit_state) = TextEditState::load(ui.ctx(), edit_id)
    {
        edit_state.cursor.set_char_range(Some(CCursorRange::two(
            CCursor::new(start),
            CCursor::new(end),
        )));
        edit_state.store(ui.ctx(), edit_id);
        let rect = output.galley.pos_from_cursor(CCursor::new(start));
        ui.scroll_to_rect(rect.translate(output.galley_pos.to_vec2()), None);
    }
    crate::focus::keep_tab(ui.ctx(), output.response.response.id);
    let _ = output.response.response.clone().labelled_by(label.id);
    // Tab indents in the text, so it says how to leave it (UX-121).
    let hint = tr!("Tab indents. Press Escape, then Tab, to move on.");
    ui.label(
        Type::Caption
            .wrapped(hint.as_str())
            .color(JSON_MUTED.color(palette)),
    );
    a11y::describe(&output.response.response, &hint);
    output
}

/// The hints of FS-220, at the end of their lines.
fn paint_hints(
    ui: &Ui,
    state: &JsonEditorState,
    output: &egui::text_edit::TextEditOutput,
    input: &JsonEditorInput<'_>,
    palette: &Palette,
) {
    if state.hints.is_empty() {
        return;
    }
    let font = FontId::new(
        Type::Caption.font().size,
        input.settings.data_font_id().family,
    );
    let painter = ui.painter().with_clip_rect(output.text_clip_rect);
    for (line, hint) in &state.hints {
        let end = state
            .outline
            .starts
            .get(line.saturating_add(1))
            .map_or(state.text.len(), |next| next.saturating_sub(1));
        let at = output
            .galley
            .pos_from_cursor(CCursor::new(char_index(&state.text, end)));
        let galley =
            painter.layout_no_wrap(format!("  {hint}"), font.clone(), HINT_TEXT.color(palette));
        let pos = Pos2::new(
            output.galley_pos.x + at.max.x,
            output.galley_pos.y + at.min.y,
        );
        painter.galley(pos, galley, HINT_TEXT.color(palette));
    }
}

/// The problems under the text: the first said with its place, the others listed, the count of
/// the rest (FS-093); and the text marked invalid with the first as its description (UX-129).
fn problems(ui: &mut Ui, state: &JsonEditorState, response: &egui::Response, palette: &Palette) {
    let listed = state
        .format_problem
        .iter()
        .chain(state.checked.problems.iter())
        .collect::<Vec<_>>();
    if listed.is_empty() && state.checked.unlisted == 0 {
        return;
    }
    let first = listed
        .first()
        .map(|problem| problem.said())
        .unwrap_or_default();
    a11y::node(response, |node| {
        node.set_invalid(Invalid::True);
        node.set_description(first.as_str());
    });
    for problem in listed {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = space::XS;
            a11y::icon_label(
                ui,
                Icon::CircleAlert,
                tokens::icon::XS,
                PROBLEM_TEXT.color(palette),
            );
            let said = ui.label(
                Type::Caption
                    .wrapped(problem.said())
                    .color(PROBLEM_TEXT.color(palette)),
            );
            a11y::node(&said, |node| {
                node.set_role(Role::Status);
                node.set_live(Live::Polite);
            });
        });
    }
    if state.checked.unlisted > 0 {
        ui.label(
            Type::Caption
                .wrapped(tr!(
                    one: "and {count} more problem",
                    other: "and {count} more problems",
                    count = state.checked.unlisted,
                ))
                .color(PROBLEM_TEXT.color(palette)),
        );
    }
}

/// A web address is the project's data (SEC-091): the `Debug` form shows its size only.
impl std::fmt::Debug for JsonEditorAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut tuple = f.debug_tuple(std::any::type_name::<Self>());
        match self {
            Self::Save(edited) => tuple.field(edited),
            Self::Cancel => &mut tuple,
            Self::OpenLink(address) => tuple.field(&address.len()),
        };
        tuple.finish()
    }
}
