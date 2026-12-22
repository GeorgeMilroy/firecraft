//! The section **Index this query may need** of a refused query (FS-051), derived from the query
//! alone.
//!
//! Google's rule for composing an index from a query is not yet recorded (KC-606), so the list is
//! FireCraft's own, in the order FS-051 gives: the collection or the collection group with its
//! scope; each field with an equality condition (`==`, `in`), in the order of the conditions,
//! ascending; the field of an `array-contains` or `array-contains-any` condition, marked as an
//! array; then the fields of the order FireCraft sends (FS-209), each with its direction, the
//! document name left out when it is last and ascending. A field already listed is not listed
//! again.
//!
//! This is a pure function of the query model's types; it lives beside the engine's other
//! Firestore rules until the query model carries it.

use firecraft_model::firestore::FieldPath;
use firecraft_model::firestore::query::{
    Condition, Direction, FieldOperator, Query, is_document_name, written_order,
};
use schemars::JsonSchema;
use serde::Serialize;

/// Where an index applies: one collection, or every collection with the ID (KC-496).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IndexScope {
    /// The collection the query reads.
    Collection,
    /// Every collection with the query's collection ID (a collection-group query).
    CollectionGroup,
}

/// How one field is indexed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IndexMode {
    /// Smallest first.
    Ascending,
    /// Largest first.
    Descending,
    /// An array, for `array-contains` and `array-contains-any`.
    ArrayContains,
}

impl From<Direction> for IndexMode {
    fn from(direction: Direction) -> Self {
        match direction {
            Direction::Ascending => Self::Ascending,
            Direction::Descending => Self::Descending,
        }
    }
}

/// One field of the index, its path as the query JSON writes it (backticks where a segment needs
/// them).
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct IndexField {
    /// The field path.
    pub field: String,
    /// How it is indexed.
    pub mode: IndexMode,
}

/// A field name is the project's data: not in a `Debug` form (SEC-091).
impl std::fmt::Debug for IndexField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IndexField")
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

/// The index a query may need (FS-051).
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct IndexNeeded {
    /// The collection ID.
    pub collection_id: String,
    /// The scope.
    pub scope: IndexScope,
    /// The fields, in the order of FS-051.
    pub fields: Vec<IndexField>,
}

impl std::fmt::Debug for IndexNeeded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IndexNeeded")
            .field("scope", &self.scope)
            .field("fields", &self.fields)
            .finish_non_exhaustive()
    }
}

/// The index `query` may need, as FS-051 composes it.
#[must_use]
pub fn index_needed(query: &Query) -> IndexNeeded {
    let mut fields: Vec<(FieldPath, IndexMode)> = Vec::new();
    let mut push = |field: &FieldPath, mode: IndexMode| {
        if !fields.iter().any(|(listed, _)| listed == field) {
            fields.push((field.clone(), mode));
        }
    };
    let conditions = query.conditions();
    for condition in &conditions {
        if let Condition::Field {
            field,
            op: FieldOperator::Equal | FieldOperator::In,
            ..
        } = condition
        {
            push(field, IndexMode::Ascending);
        }
    }
    for condition in &conditions {
        if let Condition::Field {
            field,
            op: FieldOperator::ArrayContains | FieldOperator::ArrayContainsAny,
            ..
        } = condition
        {
            push(field, IndexMode::ArrayContains);
        }
    }
    let orders = written_order(query);
    let last = orders.len().saturating_sub(1);
    for (index, order) in orders.iter().enumerate() {
        if index == last
            && is_document_name(&order.field)
            && order.direction == Direction::Ascending
        {
            continue;
        }
        push(&order.field, order.direction.into());
    }
    IndexNeeded {
        collection_id: query.target.collection_id.clone(),
        scope: if query.target.all_descendants {
            IndexScope::CollectionGroup
        } else {
            IndexScope::Collection
        },
        fields: fields
            .into_iter()
            .map(|(field, mode)| IndexField {
                field: field.format(),
                mode,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests;
