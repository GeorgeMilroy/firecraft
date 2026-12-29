//! What the keys copy from a tree (UX-105): what is shown of the selected items, or Typed JSON that
//! can be read back; and the Typed JSON of the active line of a list of a panel (UX-214).

use std::rc::Rc;

use firecraft_i18n::tr;
use firecraft_model::firestore::Value;
use firecraft_ui_core::app::workspace::model::TabId;
use firecraft_ui_core::data_views::picked::picked_text;
use gpui::{Context, Window};

use super::super::AppView;
use super::super::parts::short;
use super::panes::{Held, Way};
use super::show::{NAME, Nodes, copied};
use crate::clipboard;
use crate::components::table::Rows as _;

/// Why documents are not copied of which only some fields were read.
pub(super) fn in_part_words(count: usize) -> String {
    tr!(
        one: "Only some fields of the document were read, so it was not copied. Open the \
              document, and copy it from there.",
        other: "Only some fields of the {count} documents were read, so they were not copied. \
                Open a document, and copy it from there.",
        count = count
    )
}

/// Why a field is not copied of which only a part was read.
pub(super) fn value_in_part_words() -> String {
    tr!(
        "Only a part of the field was read, so nothing was copied. Open the document, and copy it \
         from there."
    )
}

/// Why a collection, and a path without a document, are not copied as Typed JSON.
fn no_value_words() -> String {
    tr!("It holds no value, so nothing was copied.")
}

/// Why the cells of a table are not copied when only a part was read of the field `name`.
pub(super) fn column_in_part_words(name: &str) -> String {
    tr!(
        "Only a part of the field {field} was read, so nothing is copied as Typed JSON. Open the \
         document, and copy it from there.",
        field = short(name)
    )
}

impl AppView {
    /// Whether only a part was read of the field that the line at `row` of `held` shows.
    pub(super) fn is_value_in_part(&self, tab: TabId, way: Way, held: &Held, row: usize) -> bool {
        let field = self.document_at(tab, way, row).zip(held.field_of(row));
        let state = &self.front.firestore;
        field.is_some_and(|(spot, path)| state.is_field_in_part(tab, &spot, &path))
    }

    /// Whether what `tab` holds of the document at `row` is only some of its fields (FS-045).
    pub(super) fn is_in_part(&self, tab: TabId, way: Way, row: usize) -> bool {
        let spot = self.document_at(tab, way, row);
        spot.is_some_and(|spot| self.front.firestore.is_in_part(tab, &spot))
    }

    /// Copies the line at `row` of a list as Typed JSON: a document as its fields, as its menu does,
    /// and a value under its name in what holds it.
    pub(super) fn copy_line_typed(
        &self,
        (tab, way): (TabId, Way),
        held: &Held,
        row: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let said = if held.value_of(row).is_some() {
            let in_part = self.is_value_in_part(tab, way, held, row);
            in_part.then(value_in_part_words)
        } else {
            let in_part = held.document(row).is_some() && self.is_in_part(tab, way, row);
            in_part.then(|| in_part_words(1))
        };
        if let Some(said) = said {
            self.say_briefly(said, window, cx);
            return;
        }
        let text = self.this_of(tab).and_then(|it| held.typed_text(row, &it));
        if let Some(text) = text {
            clipboard::write(text, cx).detach();
        } else {
            self.say_briefly(no_value_words(), window, cx);
        }
    }

    /// Copies the `rows` of a tree, of which the active cell is in `column`.
    #[allow(clippy::too_many_arguments, reason = "what is copied, and where it is")]
    pub(super) fn copy_nodes(
        &self,
        (tab, way): (TabId, Way),
        nodes: &Rc<Nodes>,
        rows: &[usize],
        column: &str,
        typed: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(this) = self.this_of(tab) else {
            return;
        };
        // What says that something is not loaded is nothing of the data.
        let rows: Vec<usize> = rows
            .iter()
            .copied()
            .filter(|row| !nodes.is_status(*row))
            .collect();
        let (text, without) = if typed {
            // All at the top are known alike, and what is below a document is whole.
            let mut documents = rows
                .iter()
                .filter(|row| nodes.level(**row) == 0 && nodes.is_document(**row));
            if let Some(first) = documents.next()
                && self.is_in_part(tab, way, *first)
            {
                let count = documents.count().saturating_add(1);
                self.say_briefly(in_part_words(count), window, cx);
                return;
            }
            let held = Held::Nodes(nodes.clone());
            let in_part = |row: &usize| self.is_value_in_part(tab, way, &held, *row);
            if rows.iter().any(in_part) {
                self.say_briefly(value_in_part_words(), window, cx);
                return;
            }
            let (picked, without) = nodes.picked(&rows);
            let text = (!picked.is_empty()).then(|| picked_text(&picked, &this));
            (text, without)
        } else {
            let show = self.showing(&this);
            let lines = rows.iter().map(|row| match nodes.value(*row) {
                Some(value) if rows.len() > 1 => {
                    let name = Value::String(nodes.raw_name(*row));
                    let name = copied(Some(&name), &show);
                    format!("{name}\t{}", copied(Some(value), &show))
                }
                Some(value) if column != NAME => copied(Some(value), &show),
                _ => nodes.raw_name(*row),
            });
            let lines: Vec<String> = lines.collect();
            ((!lines.is_empty()).then(|| lines.join("\n")), 0)
        };
        let Some(text) = text else {
            self.say_briefly(no_value_words(), window, cx);
            return;
        };
        clipboard::write(text, cx).detach();
        let first = rows.first().copied().unwrap_or_default();
        let across = rows.iter().any(|row| !nodes.are_siblings(first, *row));
        let count = rows.len().saturating_sub(without);
        let mut said = Vec::new();
        if across || without > 0 {
            said.push(if typed {
                tr!(
                    one: "Copied {count} selected item as Typed JSON.",
                    other: "Copied each of the {count} selected items as Typed JSON.",
                    count = count
                )
            } else {
                tr!(
                    one: "Copied {count} selected item.",
                    other: "Copied each of the {count} selected items.",
                    count = count
                )
            });
        }
        if without > 0 {
            said.push(tr!(
                one: "{count} selected item holds no value and was left out.",
                other: "{count} selected items hold no value and were left out.",
                count = without
            ));
        }
        if !said.is_empty() {
            self.say_briefly(said.join(" "), window, cx);
        }
    }
}
