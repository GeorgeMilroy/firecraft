//! The JSON Schema of the query JSON (FS-303), generated from the query model's own names and
//! limits, and kept at [`FILE_SCHEMA_PATH`] as a format users rely on (REL-005).
//!
//! It states the shape: every member, its type, the names a member may hold and the limits of a
//! number or a list. What JSON Schema cannot say is in the descriptions and is refused by the
//! reader ([`firecraft_model::firestore::query::read_query`]) all the same: a text above 1 MiB or
//! nested deeper than 64, a parameter used and not declared or declared twice, a cursor longer
//! than its orders, and what a field path, an ID, a time or a document name may be.

use firecraft_model::firestore::Kind;
use firecraft_model::firestore::query::{
    Direction, FieldOperator, GroupOperator, MAX_AGGREGATIONS, MAX_LIMIT, MAX_QUERY_BYTES,
    MAX_QUERY_DEPTH, QUERY_FORMAT_VERSION, UnaryOperator, WhenEmpty, kind_rest_name,
};
use serde_json::{Map, Value, json};

/// Where the JSON Schema of the query JSON is kept, from the repository's root (FS-303).
pub const FILE_SCHEMA_PATH: &str = "docs/formats/query-v1.schema.json";

/// The types of a value, in the order of the REST documentation.
const KINDS: [Kind; 11] = [
    Kind::Null,
    Kind::Boolean,
    Kind::Integer,
    Kind::Double,
    Kind::Timestamp,
    Kind::String,
    Kind::Bytes,
    Kind::Reference,
    Kind::GeoPoint,
    Kind::Array,
    Kind::Map,
];

/// An object of exactly the members `properties`, of which `required` must be there.
fn object(description: &str, required: &[&str], properties: Value) -> Value {
    let mut schema = json!({
        "type": "object",
        "description": description,
        "additionalProperties": false,
        "properties": properties,
    });
    if !required.is_empty()
        && let Value::Object(members) = &mut schema
    {
        members.insert(String::from("required"), json!(required));
    }
    schema
}

fn reference(name: &str) -> Value {
    json!({ "$ref": format!("#/$defs/{name}") })
}

fn list(item: &str) -> Value {
    json!({ "type": "array", "items": reference(item) })
}

/// The content of a value of the type `kind`, as the REST form writes it (KC-483).
fn content(kind: Kind) -> Value {
    match kind {
        Kind::Null => json!({ "enum": [null, "NULL_VALUE"] }),
        Kind::Boolean => json!({ "type": "boolean" }),
        Kind::Integer => json!({
            "description": "A signed 64-bit integer, as text or as a number. Text keeps every digit.",
            "anyOf": [
                { "type": "string", "pattern": "^-?[0-9]+$" },
                { "type": "integer" },
            ],
        }),
        Kind::Double => reference("double"),
        Kind::Timestamp => json!({
            "type": "string",
            "description": "A time in the form of RFC 3339, such as 2026-01-31T12:00:00Z.",
        }),
        Kind::String => json!({ "type": "string" }),
        Kind::Bytes => json!({ "type": "string", "description": "Bytes in base64." }),
        Kind::Reference => json!({
            "type": "string",
            "description": "A document's full name, projects/<project>/databases/<database>/documents/<path>.",
        }),
        Kind::GeoPoint => object(
            "A point; a member left out is zero.",
            &[],
            json!({ "latitude": reference("double"), "longitude": reference("double") }),
        ),
        Kind::Array => object("A list.", &[], json!({ "values": list("value") })),
        Kind::Map | Kind::Vector => object(
            "A map.",
            &[],
            json!({
                "fields": { "type": "object", "additionalProperties": reference("value") },
            }),
        ),
    }
}

/// The value: an object of one member, named by its type.
fn value() -> Value {
    let members: Map<String, Value> = KINDS
        .iter()
        .filter_map(|kind| kind_rest_name(*kind).map(|name| (name.to_owned(), content(*kind))))
        .collect();
    let mut schema = object(
        "A value in the REST form of Cloud Firestore: one member, named by its type.",
        &[],
        Value::Object(members),
    );
    one_member(&mut schema);
    schema
}

/// Says that the object `schema` has exactly one member.
fn one_member(schema: &mut Value) {
    if let Value::Object(schema) = schema {
        schema.insert(String::from("minProperties"), json!(1));
        schema.insert(String::from("maxProperties"), json!(1));
    }
}

/// The condition or the group of conditions of `where`.
fn filter() -> Value {
    let field: Vec<&str> = FieldOperator::ALL.iter().map(|op| op.rest_name()).collect();
    let unary: Vec<&str> = UnaryOperator::ALL.iter().map(|op| op.rest_name()).collect();
    let group = [GroupOperator::And, GroupOperator::Or].map(GroupOperator::rest_name);
    let mut schema = object(
        "A condition, or conditions joined by AND or OR.",
        &[],
        json!({
            "compositeFilter": object(
                "Conditions joined by AND or OR.",
                &["op", "filters"],
                json!({
                    "op": { "enum": group },
                    "filters": { "type": "array", "minItems": 1, "items": reference("filter") },
                }),
            ),
            "fieldFilter": object(
                "A field compared with a value.",
                &["field", "op", "value"],
                json!({
                    "field": reference("field"),
                    "op": { "enum": field },
                    "value": reference("operand"),
                }),
            ),
            "unaryFilter": object(
                "A field that is null or not a number, or is not.",
                &["field", "op"],
                json!({ "field": reference("field"), "op": { "enum": unary } }),
            ),
        }),
    );
    one_member(&mut schema);
    schema
}

fn structured_query() -> Value {
    let directions = [Direction::Ascending, Direction::Descending].map(Direction::rest_name);
    object(
        "The query in the REST form of Cloud Firestore, as the user built it.",
        &["from"],
        json!({
            "select": object(
                "The fields returned; every field when it names none.",
                &[],
                json!({ "fields": list("field") }),
            ),
            "from": {
                "type": "array",
                "minItems": 1,
                "maxItems": 1,
                "items": object(
                    "The collection, or with allDescendants every collection of that ID below the parent.",
                    &["collectionId"],
                    json!({
                        "collectionId": { "type": "string", "minLength": 1 },
                        "allDescendants": { "type": "boolean" },
                    }),
                ),
            },
            "where": reference("filter"),
            "orderBy": {
                "type": "array",
                "items": object(
                    "A field to order by, ascending when it has no direction.",
                    &["field"],
                    json!({ "field": reference("field"), "direction": { "enum": directions } }),
                ),
            },
            "startAt": reference("cursor"),
            "endAt": reference("cursor"),
            "offset": { "type": "integer", "minimum": 0, "maximum": i32::MAX },
            "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIMIT },
        }),
    )
}

fn parameter() -> Value {
    let kinds: Vec<&str> = KINDS
        .iter()
        .filter_map(|kind| kind_rest_name(*kind))
        .collect();
    let when_empty = [WhenEmpty::Error, WhenEmpty::DropCondition].map(WhenEmpty::json_name);
    object(
        "A value asked for when the query runs. A name is declared once.",
        &["name", "type"],
        json!({
            "name": reference("parameterName"),
            "type": { "enum": kinds },
            "whenEmpty": {
                "description": "What an empty answer does; error when it is left out.",
                "enum": when_empty,
            },
        }),
    )
}

fn aggregation() -> Value {
    let of_field = |description: &str| {
        object(
            description,
            &["field"],
            json!({ "field": reference("field") }),
        )
    };
    let mut schema = object(
        "One aggregation, with the name of its result.",
        &[],
        json!({
            "alias": { "type": "string" },
            "count": object(
                "How many documents the query finds.",
                &[],
                json!({
                    "upTo": {
                        "description": "Where to stop counting: a whole number from 1, as text or as a number.",
                        "anyOf": [
                            { "type": "string", "pattern": "^\\+?0*[1-9][0-9]*$" },
                            { "type": "integer", "minimum": 1 },
                        ],
                    },
                }),
            ),
            "sum": of_field("The sum of a field."),
            "avg": of_field("The average of a field."),
        }),
    );
    if let Value::Object(schema) = &mut schema {
        schema.insert(
            String::from("oneOf"),
            json!([
                { "required": ["count"] },
                { "required": ["sum"] },
                { "required": ["avg"] },
            ]),
        );
    }
    schema
}

/// The JSON Schema of the query JSON (FS-303), kept at [`FILE_SCHEMA_PATH`], where a test holds it
/// equal to what this function gives.
#[must_use]
pub fn file_schema() -> Value {
    let description = format!(
        "A Cloud Firestore query as FireCraft keeps it in a file, on the clipboard, in the query \
         history and in saved queries (FS-303). At most {MAX_QUERY_BYTES} bytes, nested at most \
         {MAX_QUERY_DEPTH} deep. Generated from the code; a test fails when this file differs \
         from what the code generates."
    );
    let mut schema = object(
        &description,
        &["firecraft", "formatVersion", "parent", "structuredQuery"],
        json!({
            "firecraft": { "const": "query" },
            "formatVersion": { "const": QUERY_FORMAT_VERSION },
            "database": {
                "type": "string",
                "description": "The database ID; left out for the database the query is used in.",
            },
            "parent": {
                "type": "string",
                "description": "The path of the document under which the query runs, empty for the database's root. A segment in braces, {name}, stands for one document ID, asked for when the query runs; an ID that begins with { and ends with } is written with one more brace at each end.",
            },
            "structuredQuery": structured_query(),
            "parameters": { "type": "array", "items": parameter() },
            "aggregations": {
                "type": "array",
                "minItems": 1,
                "maxItems": MAX_AGGREGATIONS,
                "items": aggregation(),
            },
        }),
    );
    let defs = json!({
        "cursor": object(
            "Where the result starts or ends, in the order of orderBy: never more values than it has entries.",
            &[],
            json!({ "values": list("operand"), "before": { "type": "boolean" } }),
        ),
        "double": {
            "description": "A number, or one that JSON has no number for.",
            "anyOf": [{ "type": "number" }, { "enum": ["NaN", "Infinity", "-Infinity"] }],
        },
        "field": object(
            "A field, by its path.",
            &["fieldPath"],
            json!({ "fieldPath": { "type": "string", "minLength": 1 } }),
        ),
        "filter": filter(),
        "operand": {
            "description": "A value, or a parameter in its place.",
            "anyOf": [
                reference("value"),
                object(
                    "A declared parameter, by its name.",
                    &["$parameter"],
                    json!({ "$parameter": reference("parameterName") }),
                ),
            ],
        },
        "parameterName": {
            "type": "string",
            "maxLength": 64,
            "pattern": "^[A-Za-z_][A-Za-z0-9_]*$",
        },
        "value": value(),
    });
    if let Value::Object(schema) = &mut schema {
        schema.insert(
            String::from("$schema"),
            json!("https://json-schema.org/draft/2020-12/schema"),
        );
        schema.insert(String::from("title"), json!("FireCraft query"));
        schema.insert(String::from("$defs"), defs);
    }
    // The same text whether or not the build makes `serde_json` keep insertion order.
    schema.sort_all_objects();
    schema
}
