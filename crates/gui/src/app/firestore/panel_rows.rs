//! What one panel of the panel view lists, as the rows of a table (UX-214): the documents of a
//! collection, the collections and fields of a document, or what is in a map or an array.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use firecraft_model::firestore::{DatabaseName, FieldPath, Value};
use firecraft_ui_core::app::front::firestore::collection::{Item, Panel, PanelItem, PanelOf};
use firecraft_ui_core::app::front::firestore::spot::Spot;
use firecraft_ui_core::data_views::picked::{Pick, Picked, picked_text};
use firecraft_ui_core::data_views::previews::one_line;
use firecraft_ui_core::data_views::rows::DataRow;
use firecraft_ui_core::data_views::search::mark_of;
use firecraft_ui_core::data_views::tree_nodes::Step;
use firecraft_ui_core::data_views::value::{display_text, show, show_id};

use super::show::{Showing, cell_of, id_cell, went};
use crate::components::table::{Cell, Rows};
use crate::icons::Icon;

/// The lines of a panel.
pub(super) struct Items {
    pub panel: Panel,
    /// What was chosen to come here, or the collection of the tab.
    pub name: String,
    show: Showing,
}

fn is_called(item: &PanelItem, name: &Item) -> bool {
    match (item, name) {
        (PanelItem::Document { row, .. }, Item::Document(id)) => row.id == *id,
        (PanelItem::Collection(name), Item::Collection(other))
        | (PanelItem::Field(name), Item::Field(other)) => name == other,
        (PanelItem::Index(at), Item::Index(other)) => at == other,
        _ => false,
    }
}

/// The name of `item` as the tree writes it.
pub(super) fn name_of(item: &Item) -> String {
    match item {
        Item::Index(at) => format!("[{at}]"),
        Item::Document(name) | Item::Collection(name) | Item::Field(name) => one_line(name),
    }
}

impl Items {
    pub(super) const fn new(panel: Panel, name: String, show: Showing) -> Self {
        Self { panel, name, show }
    }

    /// Whether both are of the same place, whatever was read of it since.
    pub(super) fn is_of(&self, other: &Self) -> bool {
        match (&self.panel.of, &other.panel.of) {
            (PanelOf::Documents(one), PanelOf::Documents(other))
            | (PanelOf::Document { spot: one, .. }, PanelOf::Document { spot: other, .. }) => {
                one == other
            }
            (
                PanelOf::Value { spot, steps, .. },
                PanelOf::Value {
                    spot: other,
                    steps: there,
                    ..
                },
            ) => spot == other && steps == there,
            (PanelOf::Absent, PanelOf::Absent) => self.name == other.name,
            _ => false,
        }
    }

    fn at(&self, row: usize) -> Option<&PanelItem> {
        self.panel.items.get(row)
    }

    pub(super) fn item(&self, row: usize) -> Option<Item> {
        self.at(row).map(PanelItem::item)
    }

    pub(super) fn place(&self, item: &Item) -> Option<usize> {
        self.panel.items.iter().position(|it| is_called(it, item))
    }

    /// Where the field at `path` of the document at `spot` is; none where the panel is of something
    /// else, or does not list it now.
    pub(super) fn place_of_field(&self, spot: &Spot, path: &FieldPath) -> Option<usize> {
        let (last, above) = path.segments().split_last()?;
        let (of, steps): (_, &[Item]) = match &self.panel.of {
            PanelOf::Document { spot, .. } => (spot, &[]),
            PanelOf::Value { spot, steps, .. } => (spot, steps),
            PanelOf::Documents(_) | PanelOf::Absent => return None,
        };
        let is_step =
            |(step, name): (&Item, &String)| matches!(step, Item::Field(it) if it == name);
        let is_there =
            of == spot && steps.len() == above.len() && steps.iter().zip(above).all(is_step);
        is_there.then(|| self.place(&Item::Field(last.clone())))?
    }

    /// Where the lines that `before` has at `rows` are now. A document that was deleted since is
    /// not there any more, though its line still is.
    pub(super) fn places_from(
        &self,
        before: &Self,
        rows: &BTreeSet<usize>,
    ) -> HashMap<usize, usize> {
        if !self.is_of(before) {
            return HashMap::new();
        }
        let now = |row: usize| {
            let was = before.at(row)?;
            let at = self.place(&was.item())?;
            match (was, self.at(at)?) {
                (PanelItem::Document { row: was, .. }, PanelItem::Document { row: now, .. })
                    if went(was, now) =>
                {
                    None
                }
                _ => Some((row, at)),
            }
        };
        rows.iter().filter_map(|row| now(*row)).collect()
    }

    /// The document that `row` is, or whose field it is, and whether there is one at its path.
    pub(super) fn document(&self, row: usize) -> Option<(&DataRow, bool)> {
        match (self.at(row)?, &self.panel.of) {
            (PanelItem::Document { row, there }, _) => Some((&**row, *there)),
            // A collection below a document is no part of it.
            (PanelItem::Collection(_), _) => None,
            (_, PanelOf::Document { row, there, .. }) => Some((&**row, *there)),
            (_, PanelOf::Value { row, .. }) => Some((&**row, !row.is_deleted())),
            _ => None,
        }
    }

    pub(super) fn is_document(&self, row: usize) -> bool {
        matches!(self.at(row), Some(PanelItem::Document { .. }))
    }

    /// The collection that `row` is.
    pub(super) fn collection(&self, row: usize) -> Option<Spot> {
        match (self.at(row)?, &self.panel.of) {
            (PanelItem::Collection(name), PanelOf::Document { spot, .. }) => Some(spot.below(name)),
            _ => None,
        }
    }

    pub(super) fn value(&self, row: usize) -> Option<&Value> {
        let item = self.at(row)?;
        if let (PanelOf::Document { row, .. }, PanelItem::Field(name)) = (&self.panel.of, item) {
            return row.fields.get(name);
        }
        match (self.panel.of.value()?, item) {
            (Value::Map(map), PanelItem::Field(name)) => map.get(name),
            (Value::Array(items), PanelItem::Index(at)) => items.get(*at),
            _ => None,
        }
    }

    /// Whether choosing `row` leads to a panel.
    pub(super) fn leads(&self, row: usize) -> bool {
        match self.at(row) {
            Some(PanelItem::Document { .. } | PanelItem::Collection(_)) => true,
            Some(_) => matches!(self.value(row), Some(Value::Map(_) | Value::Array(_))),
            None => false,
        }
    }

    /// What the panel after this one shows, with its row; none while there is no such panel or the
    /// filter hides it.
    pub(super) fn leading(&self) -> Option<(usize, Item)> {
        let item = self.panel.chosen.clone()?;
        let row = self.place(&item).filter(|row| self.leads(*row))?;
        Some((row, item))
    }

    /// The name of `row`, uncut.
    pub(super) fn raw_name(&self, row: usize) -> String {
        self.item(row).map(|item| item.name()).unwrap_or_default()
    }

    /// What Find reads of `row`: its name and the value it holds itself. No text is in both.
    pub(super) fn searched(&self, row: usize) -> String {
        let name = match self.at(row) {
            None => return String::new(),
            Some(PanelItem::Document { row, .. }) => show_id(&row.id, &self.show.settings).text,
            Some(PanelItem::Collection(name)) => one_line(name),
            Some(item) => name_of(&item.item()),
        };
        match self.value(row) {
            None | Some(Value::Map(_) | Value::Array(_)) => name,
            value => [name, display_text(value, &self.show.context())].join("\n"),
        }
    }

    /// What tells `row` from the others: a collection and a field can have the same name.
    pub(super) fn mark(&self, row: usize) -> u64 {
        let is_group = matches!(self.at(row), Some(PanelItem::Collection(_)));
        mark_of(&(is_group, self.raw_name(row)))
    }

    /// How many lines from the first on are as they were in `before`.
    pub(super) fn same_as(&self, before: &Self) -> usize {
        let same = match (&self.panel.of, &before.panel.of) {
            (PanelOf::Document { row, .. }, PanelOf::Document { row: was, .. })
            | (PanelOf::Value { row, .. }, PanelOf::Value { row: was, .. }) => {
                Arc::ptr_eq(row, was)
            }
            (PanelOf::Documents(_), PanelOf::Documents(_)) => true,
            _ => false,
        };
        if !same || !self.is_of(before) {
            return 0;
        }
        let both = self.panel.items.iter().zip(&before.panel.items);
        let is_same = |(now, was): &(&PanelItem, &PanelItem)| match (now, was) {
            (
                PanelItem::Document { row, there },
                PanelItem::Document {
                    row: was,
                    there: then,
                },
            ) => Arc::ptr_eq(row, was) && there == then,
            (now, was) => now.item() == was.item(),
        };
        both.take_while(is_same).count()
    }

    /// What `row` holds as Typed JSON, as the same item of a tree is copied: of a document its
    /// fields, and a value under its name in what holds it. None for a collection and for a path
    /// without a document.
    pub(super) fn typed_text(&self, row: usize, this: &DatabaseName) -> Option<String> {
        let (document, there) = self.document(row)?;
        if self.is_document(row) && !there {
            return None;
        }
        let step = |item: &Item| match item {
            Item::Index(at) => Step::Index(*at),
            Item::Document(name) | Item::Collection(name) | Item::Field(name) => {
                Step::Field(name.clone())
            }
        };
        let steps: Vec<Step> = match &self.panel.of {
            PanelOf::Documents(_) | PanelOf::Absent => Vec::new(),
            PanelOf::Document { .. } => vec![step(&self.item(row)?)],
            PanelOf::Value { steps, .. } => {
                steps.iter().chain([&self.item(row)?]).map(step).collect()
            }
        };
        let pick = if self.is_document(row) {
            Pick::Document
        } else {
            Pick::Value(&steps)
        };
        let picked = Picked {
            row: document,
            picks: vec![pick],
        };
        Some(picked_text(&[picked], this))
    }

    /// The path of the field that `row` is; none for what is in an array.
    pub(super) fn path(&self, row: usize) -> Option<FieldPath> {
        let steps: &[Item] = match &self.panel.of {
            PanelOf::Value { steps, .. } => steps,
            PanelOf::Document { .. } => &[],
            _ => return None,
        };
        let last = self.item(row)?;
        let names = steps.iter().chain([&last]).map(|step| match step {
            Item::Field(name) => Some(name.clone()),
            _ => None,
        });
        FieldPath::new(names.collect::<Option<_>>()?)
    }
}

impl Rows for Items {
    fn count(&self) -> usize {
        self.panel.items.len()
    }

    fn cell(&self, row: usize, _: &str) -> Cell {
        let name = match self.at(row) {
            None => return Cell::default(),
            Some(PanelItem::Document { row, there }) => {
                let cell = id_cell(row, !there, &self.show);
                return if row.mark.is_some() || !there {
                    cell
                } else {
                    cell.icon(Icon::FileText)
                };
            }
            Some(PanelItem::Collection(name)) => {
                return Cell::new(one_line(name)).icon(Icon::Folder);
            }
            Some(item) => name_of(&item.item()),
        };
        let shown = show(self.value(row), &self.show.context());
        cell_of(&shown, true).led_by(&name)
    }

    fn refers(&self, row: usize, _: &str) -> bool {
        matches!(self.value(row), Some(Value::Reference(_)))
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use firecraft_ports::UnknownTimeFormat;
    use firecraft_testkit::covers;
    use firecraft_ui_core::app::front::firestore::collection::PanelView;
    use firecraft_ui_core::data_views::rows::Mark;
    use firecraft_ui_core::data_views::settings::DisplaySettings;
    use firecraft_ui_core::dates::SystemTime;

    use super::super::panes::Held;
    use super::*;

    fn row(id: &str) -> DataRow {
        DataRow {
            id: id.to_owned(),
            fields: [("n".to_owned(), Value::Integer(1))].into_iter().collect(),
            metadata: Vec::new(),
            mark: None,
            gone: None,
        }
    }

    fn deleted(id: &str) -> DataRow {
        DataRow {
            mark: Some(Mark::Deleted),
            ..row(id)
        }
    }

    fn items(of: PanelOf, items: Vec<PanelItem>) -> Items {
        let panel = Panel {
            of,
            chosen: None,
            view: PanelView::default(),
            filter: String::new(),
            passing: items.len(),
            loaded: items.len(),
            items,
            unread: 0,
            read: true,
            ending: None,
            waits: false,
        };
        let show = Showing {
            settings: DisplaySettings::default(),
            this: DatabaseName::new("demo-project", "(default)").unwrap(),
            system: Rc::new(SystemTime::new(Arc::new(UnknownTimeFormat))),
        };
        Items::new(panel, "c".to_owned(), show)
    }

    fn documents(rows: Vec<DataRow>) -> Items {
        let spot = Spot::database("one", "(default)").at("c");
        let lines = rows.into_iter().map(|row| PanelItem::Document {
            there: !row.is_deleted(),
            row: Arc::new(row),
        });
        items(PanelOf::Documents(spot), lines.collect())
    }

    #[test]
    fn a_document_that_was_deleted_is_no_line_to_go_back_to_and_none_to_act_on() {
        covers!(UI: "UX-207", "FS-205");
        let before = documents(vec![row("ada"), row("bo"), row("cy")]);
        let now = documents(vec![row("aa"), row("ada"), deleted("bo"), row("cy")]);
        let rows = BTreeSet::from([0, 1, 2]);
        let places = now.places_from(&before, &rows);
        assert_eq!(places, HashMap::from([(0, 1), (2, 3)]));
        // One that was gone before is found where it stands.
        let places = now.places_from(&now, &BTreeSet::from([2]));
        assert_eq!(places, HashMap::from([(2, 2)]));
        let held = Held::Items(Rc::new(now));
        let there = held.documents_among(&BTreeSet::from([1, 2, 3]));
        let there: Vec<_> = there.iter().map(|row| &*row.id).collect();
        assert_eq!(there, ["ada", "cy"]);
    }

    #[test]
    fn what_is_in_an_array_has_no_path() {
        covers!(UI: "FS-301");
        let field = |name: &str| Item::Field(name.to_owned());
        let of = |steps: Vec<Item>, item: PanelItem| {
            let spot = Spot::database("one", "(default)").at("c/ada");
            let row = Arc::new(row("ada"));
            let panel = items(PanelOf::Value { spot, row, steps }, vec![item]);
            panel.path(0).map(|path| path.format())
        };
        let name = || PanelItem::Field("in".to_owned());
        let path = of(vec![field("map"), field("deep")], name());
        assert_eq!(path.as_deref(), Some("map.deep.in"));
        assert_eq!(of(vec![field("list")], PanelItem::Index(0)), None);
        assert_eq!(of(vec![field("list"), Item::Index(0)], name()), None);
    }

    #[test]
    fn a_field_is_found_only_where_its_own_document_and_map_are_listed() {
        covers!(UI: "UX-105");
        let field = |name: &str| Item::Field(name.to_owned());
        let spot = |id: &str| Spot::database("one", "(default)").at(format!("c/{id}"));
        let names = || ["a", "b"].map(|name| PanelItem::Field(name.to_owned()));
        let of = |steps: Vec<Item>| {
            let (spot, row) = (spot("ada"), Arc::new(row("ada")));
            items(PanelOf::Value { spot, row, steps }, names().into())
        };
        let at = |items: &Items, id: &str, path: &[&str]| {
            let path = FieldPath::new(path.iter().map(ToString::to_string).collect()).unwrap();
            items.place_of_field(&spot(id), &path)
        };
        let map = of(vec![field("map")]);
        assert_eq!(at(&map, "ada", &["map", "b"]), Some(1));
        assert_eq!(at(&map, "ada", &["map", "c"]), None, "not listed");
        assert_eq!(at(&map, "bo", &["map", "b"]), None, "another document");
        assert_eq!(at(&map, "ada", &["other", "b"]), None, "another map");
        assert_eq!(at(&map, "ada", &["b"]), None, "the document itself");
        assert_eq!(at(&map, "ada", &["map", "map", "b"]), None, "deeper");
        let list = of(vec![Item::Index(0)]);
        assert_eq!(at(&list, "ada", &["0", "b"]), None, "an array");
        assert_eq!(at(&documents(vec![row("b")]), "ada", &["b"]), None);
    }
}
