//! What is picked in a tree of documents as Typed JSON (UX-105): of one document its fields, and of
//! anything else a list with one map for each document. What is picked in a document stands there
//! under its own name, inside the maps and lists that hold it, so that no value is without its name
//! and the text can be read back (JOB-040).

use std::collections::BTreeMap;

use firecraft_model::firestore::{DatabaseName, Map, Value};
use firecraft_model::json::{self, Style};
use firecraft_model::typed_json::encode;

use super::copy::id_name;
use super::json::{fields_text, inert_json};
use super::rows::DataRow;
use super::tree_nodes::Step;

/// What is picked of one document.
#[derive(Clone, Copy)]
pub enum Pick<'a> {
    /// The document itself.
    Document,
    /// The value that these steps lead to from the document.
    Value(&'a [Step]),
}

/// One document and what is picked of it.
pub struct Picked<'a> {
    pub row: &'a DataRow,
    pub picks: Vec<Pick<'a>>,
}

/// What is picked and what is not hold remote data, so that this says only how much it is
/// (SEC-091).
impl std::fmt::Debug for Picked<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct(crate::wire!("picked"))
            .field(crate::wire!("picks"), &self.picks.len())
            .finish_non_exhaustive()
    }
}

impl Picked<'_> {
    fn is_whole(&self) -> bool {
        self.picks.iter().any(|pick| matches!(pick, Pick::Document))
    }

    /// The fields that are picked; all of them, with the ID, where the document is.
    fn fields(&self) -> Map {
        if self.is_whole() {
            let mut fields = self.row.fields.clone();
            fields.insert(id_name(), Value::String(self.row.id.clone()));
            return fields;
        }
        let picks = self.picks.iter().filter_map(|pick| match pick {
            Pick::Value(steps) => Some(*steps),
            Pick::Document => None,
        });
        fields_of(&self.row.fields, picks)
    }
}

/// The fields of `map` that `picks` lead to or into.
fn fields_of<'a>(map: &Map, picks: impl Iterator<Item = &'a [Step]>) -> Map {
    let mut by_name: BTreeMap<&str, Vec<&[Step]>> = BTreeMap::new();
    for pick in picks {
        if let Some((Step::Field(name), below)) = pick.split_first() {
            by_name.entry(name).or_default().push(below);
        }
    }
    let mut fields = Map::new();
    for (name, below) in by_name {
        if let Some(value) = map.get(name).and_then(|value| part_of(value, &below)) {
            fields.insert(name.to_owned(), value);
        }
    }
    fields
}

/// What `picks` lead to in `value`: all of it where one of them ends here.
fn part_of(value: &Value, picks: &[&[Step]]) -> Option<Value> {
    if picks.iter().any(|pick| pick.is_empty()) {
        return Some(value.clone());
    }
    match value {
        Value::Map(map) => Some(Value::Map(fields_of(map, picks.iter().copied()))),
        Value::Array(items) => {
            let mut by_place: BTreeMap<usize, Vec<&[Step]>> = BTreeMap::new();
            for pick in picks {
                if let Some((Step::Index(at), below)) = pick.split_first() {
                    by_place.entry(*at).or_default().push(below);
                }
            }
            let parts = by_place
                .iter()
                .filter_map(|(at, below)| part_of(items.get(*at)?, below));
            Some(Value::Array(parts.collect()))
        }
        _ => None,
    }
}

/// What is `picked`, of rows of the database `this`.
#[must_use]
pub fn picked_text(picked: &[Picked<'_>], this: &DatabaseName) -> String {
    if let [one] = picked
        && one.is_whole()
    {
        return fields_text(&one.row.fields, this);
    }
    let rows = picked
        .iter()
        .map(|picked| encode(&Value::Map(picked.fields()), this))
        .collect();
    inert_json(&json::write(&json::Value::Array(rows), Style::Indented))
}

#[cfg(test)]
mod tests {
    use firecraft_model::typed_json::decode;
    use firecraft_testkit::covers;

    use super::*;

    fn map(fields: Vec<(&str, Value)>) -> Map {
        let mut map = Map::new();
        for (name, value) in fields {
            map.insert(name.to_owned(), value);
        }
        map
    }

    fn row() -> DataRow {
        let box_of = |size: i64| Value::Map(map(vec![("size", Value::Integer(size))]));
        DataRow {
            id: String::from("ada"),
            fields: map(vec![
                ("a.b", Value::Double(1.0)),
                ("boxes", Value::Array(vec![box_of(1), box_of(2), box_of(3)])),
                (
                    "home",
                    Value::Map(map(vec![
                        ("city", Value::String(String::from("Lisbon"))),
                        ("floor", Value::Integer(2)),
                    ])),
                ),
            ]),
            metadata: Vec::new(),
            mark: None,
            gone: None,
        }
    }

    fn field(name: &str) -> Step {
        Step::Field(name.to_owned())
    }

    /// What is read back of the copy of `picks`, whose text is a list.
    fn read(picks: Vec<Pick<'_>>) -> Vec<Value> {
        let this = DatabaseName::new("demo-project", "(default)").unwrap();
        let row = row();
        let text = picked_text(&[Picked { row: &row, picks }], &this);
        let limits = json::Limits {
            max_bytes: 4_096,
            max_depth: 20,
        };
        let json = json::read(text.as_bytes(), limits).unwrap();
        match decode(&json, &this).unwrap() {
            Value::Array(items) => items,
            other => vec![other],
        }
    }

    #[test]
    fn a_value_stands_under_its_name_in_what_holds_it() {
        covers!("JOB-040");
        let dotted = [field("a.b")];
        assert_eq!(
            read(vec![Pick::Value(&dotted)]),
            [Value::Map(map(vec![("a.b", Value::Double(1.0))]))]
        );
        let floor = [field("home"), field("floor")];
        let sizes = [2, 0].map(|at| [field("boxes"), Step::Index(at), field("size")]);
        let picks = vec![
            Pick::Value(&sizes[0]),
            Pick::Value(&floor),
            Pick::Value(&sizes[1]),
        ];
        let box_of = |size: i64| Value::Map(map(vec![("size", Value::Integer(size))]));
        assert_eq!(
            read(picks),
            [Value::Map(map(vec![
                // The items keep their order, and one that is not picked leaves no gap.
                ("boxes", Value::Array(vec![box_of(1), box_of(3)])),
                ("home", Value::Map(map(vec![("floor", Value::Integer(2))]))),
            ]))]
        );
    }

    #[test]
    fn what_is_picked_with_what_holds_it_is_there_once_and_whole() {
        covers!("JOB-040");
        let (home, city) = ([field("home")], [field("home"), field("city")]);
        let whole = map(vec![("home", row().fields.get("home").unwrap().clone())]);
        for picks in [
            vec![Pick::Value(&home), Pick::Value(&city)],
            vec![Pick::Value(&city), Pick::Value(&home)],
        ] {
            assert_eq!(read(picks), [Value::Map(whole.clone())]);
        }
        // The document alone is its fields, also when one of them is picked beside it.
        for picks in [
            vec![Pick::Document],
            vec![Pick::Document, Pick::Value(&city)],
        ] {
            assert_eq!(read(picks), [Value::Map(row().fields)]);
        }
    }

    #[test]
    fn the_debug_form_holds_no_value() {
        covers!("SEC-091");
        let row = row();
        let picked = Picked {
            row: &row,
            picks: vec![Pick::Document],
        };
        let shown = format!("{picked:?}");
        assert!(
            !shown.contains("Lisbon") && !shown.contains("ada"),
            "{shown}"
        );
    }
}
