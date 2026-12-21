//! The shared data views of spec 006, section 8, as components that know no service and send
//! no request: what they show is handed to them, and what the user asks for comes back as
//! actions for the caller to carry out.
//!
//! - [`value`]: a value on screen, its exact text by type, its type's icon and name, the mark
//!   **Shown approximately**, absent against null against the empty string, cutting and
//!   previews, strings always inert (UX-066, UX-102, UX-107, UX-204, FS-023 to FS-026).
//! - [`settings`]: the display settings, one plain value (UX-212, UX-346).
//! - [`table`]: the virtualized table with its columns, selection, keyboard, copy, local sort,
//!   header menus, paste and accessibility, and in the Compact class the card list
//!   ([`cards`]).
//! - [`find`]: the one find bar of every view (UX-108).
//! - [`layout`]: the columns found in the rows and the column layout, a value (UX-101).
//! - [`copy`] and [`paste`]: the pure parts: what a copy writes (UX-105, UX-217), and how a
//!   paste is read (UX-206). The order of the local sort is the model's
//!   (`firecraft_model::firestore::query`, UX-202).
//! - [`tree`]: the tree view of the same rows, its children loaded on request, and
//!   [`previews`], the one-line preview of a collapsed record and its template language
//!   (UX-110, UX-208 to UX-211, UX-218).
//! - [`json_view`] and [`json_editor`], over [`json`]: the JSON view and the Typed JSON editor
//!   (UX-111, UX-112, UX-216, FS-086, FS-220); [`editors_view`], over [`editors`]: the typed
//!   editors and the change of a type (UX-113, FS-081 to FS-085); [`diff_view`], over [`diff`]:
//!   the comparison of two versions (UX-114).
//!
//! They work on the value model of `firecraft_model::firestore` and `firecraft_model::
//! typed_json`; Realtime Database and Storage rows, whose values are a subset, will use them
//! as they are.

pub mod cards;
pub mod copy;
pub mod find;
// The JSON view and editor, the typed editors and the difference view.
pub mod diff;
pub mod diff_view;
pub mod editors;
pub mod editors_view;
pub mod glyphs;
pub mod json;
pub mod json_editor;
pub mod json_view;
pub mod layout;
pub mod paste;
pub mod settings;
pub mod table;
pub mod value;

// The tree view and the record previews (UX-110, UX-208 to UX-211, UX-218).
pub mod previews;
pub mod tree;

use crate::tokens::color::Token;
use crate::tokens::contrast::{Ink, SURFACES};

pub use find::{FindEvents, FindState, find_bar};
pub use layout::{ColumnKey, ColumnLayout, LayoutColumn};
pub use settings::DisplaySettings;
pub use table::{
    DataRow, FieldAction, MetaValue, MetadataColumn, More, PastePlan, SortKey, TableAction,
    TableInput, TableState, table,
};
pub use value::{Approximation, ShowContext, Shown, show};
// The JSON view and editor, the typed editors and the difference view.
pub use diff_view::{DiffInput, DiffLayout, DiffState, diff_view};
pub use editors::{Draft, Edited};
pub use editors_view::{
    EditorContext, FieldsEditorAction, FieldsEditorInput, FieldsEditorState, ValueEditorAction,
    ValueEditorInput, ValueEditorState, fields_editor, value_editor,
};
pub use json_editor::{JsonEditorAction, JsonEditorInput, JsonEditorState, json_editor};
pub use json_view::{
    EditOffer, JsonForm, JsonSource, JsonViewAction, JsonViewInput, JsonViewState, json_view,
};

pub use previews::{RecordPreview, SystemField, Template, TemplateError};
pub use tree::{Lazy, LoadedChildren, NodePath, Step, TreeAction, TreeInput, TreeState, tree};

/// The colors the data views draw (UX-064): on the rows' surfaces (plain, hovered, selected)
/// and on the header's and the cards' raised surface.
pub const INKS: &[Ink] = &[
    CELL_TEXT,
    STAND_IN_TEXT,
    TYPE_ICON,
    APPROXIMATE_MARK,
    HEADER_TEXT,
    SORT_MARK,
    MATCH_FRAME,
    CURRENT_MATCH,
    SELECTED_EDGE_INK,
    CARD_LABEL,
    // The JSON view and editor, the typed editors and the difference view.
    json_view::JSON_KEY,
    json_view::JSON_ACCENT,
    json_view::JSON_TEXT,
    json_view::JSON_MUTED,
    json_view::JSON_FRAME,
    json_editor::PROBLEM_MARK,
    json_editor::PROBLEM_TEXT,
    json_editor::HINT_TEXT,
    editors_view::EDITOR_TYPE,
    editors_view::EDITOR_PROBLEM,
    diff_view::DIFF_TEXT,
    diff_view::DIFF_NUMBER,
    diff_view::DIFF_CURRENT,
];

/// A value's text.
const CELL_TEXT: Ink = Ink::text(Token::Text, SURFACES);
/// A stand-in for a value: the label of the empty string, a container's count, "not known".
const STAND_IN_TEXT: Ink = Ink::text(Token::TextSecondary, SURFACES);
/// A value's type icon (FS-023).
const TYPE_ICON: Ink = Ink::graphic(Token::TextSecondary, SURFACES);
/// The mark **Shown approximately** (UX-066).
const APPROXIMATE_MARK: Ink = Ink::graphic(Token::Accent, SURFACES);
/// A column's name in the header.
const HEADER_TEXT: Ink = Ink::text(Token::Text, &[Token::Raised]);
/// A column's sort direction, position and pin.
const SORT_MARK: Ink = Ink::graphic(Token::Accent, &[Token::Raised]);
/// The frame of a cell that matches the find bar's text (UX-108).
const MATCH_FRAME: Ink = Ink::graphic(Token::Accent, SURFACES);
/// The frame of the current match, drawn wider.
const CURRENT_MATCH: Ink = Ink::graphic(Token::Accent, SURFACES);
/// The edge of a selected row and of the cell being edited (UX-080).
const SELECTED_EDGE_INK: Ink = Ink::graphic(Token::Accent, SURFACES);
/// A field's name on a card.
const CARD_LABEL: Ink = Ink::text(Token::TextSecondary, &[Token::Raised, Token::Selected]);
