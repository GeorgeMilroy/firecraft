//! The screens of Firestore, reading only (spec 007, sections 1 to 3): the databases and
//! collections in the sidebar, the tabs of a database, a collection and a document, the question
//! before a large read and the count of what was read.
//!
//! What was read and what the user asked for is `firecraft_ui_core::app::front::firestore`'s.
//! Here are the tables, trees and lists over it, which the view brings in line with that state
//! in `AppView::settle` and never while it draws, and the words around them.

mod collection;
pub(super) mod columns;
pub(super) mod columns_copied;
mod copy;
pub(super) mod copying;
mod database;
mod document;
pub(super) mod expanded;
pub(super) mod finding;
mod gathering;
pub(super) mod going;
mod inspector;
pub(super) mod library;
mod marking;
mod meant;
mod meter;
pub(super) mod navigator;
mod panel_rows;
mod panels;
pub(super) mod panes;
mod pasting;
pub(super) mod path;
pub(super) mod peek;
pub(super) mod picker;
mod placed;
pub(super) mod pressing;
pub(super) mod previewing;
mod query;
pub(super) mod several;
mod show;
pub(super) mod tab;
mod tree;
mod tree_copied;
pub(super) mod views;
pub(super) mod writing;
