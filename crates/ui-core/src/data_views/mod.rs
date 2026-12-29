//! The shared data views of spec 006, section 8, without their drawing: what the rows hold, how a
//! value reads, and what each view keeps and says between frames.
//!
//! - [`rows`]: the rows handed to a view, a cell's value and words, the local sort (UX-202), the
//!   selection (UX-104) and what a view asks of its caller.
//! - [`value`], [`settings`] and [`glyphs`]: a value's text by type (FS-023 to FS-026), the
//!   display settings (UX-212) and the types' names and icons.
//! - [`layout`]: the columns found in the rows and the column layout (UX-101).
//! - [`copy`], [`paste`] and [`find`]: what a copy writes, how a paste is read, and Find
//!   (UX-105, UX-108, UX-206, UX-217).
//! - [`tree_nodes`] and [`previews`]: the nodes of the tree, and the one-line preview of a
//!   collapsed record with its template language (UX-110, UX-208 to UX-211).
//! - [`json`] and [`json_state`]: the JSON text, its folds and checks (UX-111, UX-112).
//! - [`listed_json`]: the JSON of many documents, written as they come, and [`list`]: what holds
//!   them, shared by the state and the views.
//! - [`editors`] and [`editor_ops`]: the drafts of the typed editors, and the changes made to
//!   them (UX-113, FS-081 to FS-085).
//! - [`diff`] and [`diff_state`]: the comparison of two versions, and its rows (UX-114).
//! - [`compared`]: the versions of one value around the place where they differ.

pub mod by_line;
pub mod compared;
pub mod copy;
pub mod diff;
pub mod diff_state;
pub mod editor_ops;
pub mod editors;
pub mod find;
pub mod glyphs;
pub mod json;
pub mod json_state;
pub mod layout;
pub mod line_marks;
pub mod list;
pub mod listed_json;
pub mod paste;
pub mod picked;
mod places;
pub mod previews;
pub mod rows;
pub mod search;
pub mod settings;
pub mod tree_nodes;
pub mod value;
