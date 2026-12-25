//! Firestore queries as pure data and pure functions (spec 007, section 5): the query the
//! builder edits and FS-303 stores, its JSON, the checks before sending, the builder's logic,
//! the wire form and the conversion that decides what is sent, and the local filter and sort.
//!
//! - [`Query`] holds a target, conditions in AND and OR groups, orders, cursors, offset, limit,
//!   projection, parameters and aggregations, as the user built them.
//! - [`read_query`], [`write_query`] and [`read_pasted`] are FireCraft's query JSON (FS-303) and
//!   the pasted forms (FS-210).
//! - [`check_query`] is FS-048 (with FS-047 and FS-305), counting in the disjunctive normal form
//!   of [`disjunctive_normal_form`] (FS-049).
//! - [`starts_with`], [`between`], [`written_order`], [`start_after_document`], [`set_orders`],
//!   [`document_name_value`], [`resolve`] and [`same_run`] are the builder's rules (FS-206,
//!   FS-044, FS-209, FS-207, FS-305, FS-057, FS-208, FS-055).
//! - [`prepare_page`] and [`prepare_aggregation`] build the wire tree of [`wire`], which mirrors
//!   the REST messages one to one; turning it into JSON is the client's.
//! - [`compare_values`], [`filter_matches`] and [`sort_documents`] are the local filter and
//!   sort (FS-053, UX-202).
//!
//! A value of a query is a project's data (SEC-091): no error, fact or `Debug` form here shows
//! one, nor a field path, a collection ID, a parameter's name or an alias.

mod builder;
mod checks;
mod json;
mod local;
mod model;
pub mod wire;

pub use builder::{
    Answers, CursorChange, CursorChanges, added_orders, between, cursor_values,
    document_name_value, fields_that_must_exist, names_documents, prefix_successor,
    projection_additions, rebase_document_names, resolve, same_run, set_orders,
    start_after_document, starts_with, written_order,
};
pub use checks::{
    MAX_AGGREGATIONS, MAX_ARRAY_CONTAINS_ANY_VALUES, MAX_DISJUNCTIONS, MAX_FILTERS_AND_ORDERS,
    MAX_IN_VALUES, MAX_INEQUALITY_FIELDS, MAX_NOT_IN_VALUES, QueryRule, QueryViolation,
    check_query, disjunction_count, disjunctive_normal_form, dnf_condition_count, query_violations,
};
pub use json::{
    MAX_LIMIT, MAX_PLACE_CHARACTERS, MAX_QUERY_BYTES, MAX_QUERY_DEPTH, MAX_REFUSED_PARTS, Part,
    PartRule, QUERY_FORMAT_VERSION, QUERY_LIMITS, QueryTextError, query_json, read_pasted,
    read_query, structured_query_json, write_query,
};
pub use local::{
    SortColumn, SortKey, compare_documents, compare_ids, compare_values, condition_matches,
    field_value, filter_documents, filter_matches, query_finds, sort_documents, type_order,
    values_equal,
};
pub use model::{
    Aggregation, AggregationFunction, Condition, Cursor, DOCUMENT_NAME, Direction, FieldOperator,
    Filter, GroupOperator, Operand, Order, Parameter, ParentSegment, Query, Target, UnaryOperator,
    WhenEmpty, document_name_field, is_document_name, is_parameter_name, kind_from_rest_name,
    kind_rest_name,
};
pub use wire::{
    MAX_PAGE_SIZE, MIN_PAGE_SIZE, Page, PreparedPage, prepare_aggregation, prepare_page,
    request_parent,
};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod properties;
