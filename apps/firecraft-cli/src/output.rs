//! Everything the CLI prints goes through here.
//!
//! The workspace denies `println!` and `eprintln!` (output belongs to the log facility), and they
//! panic when the reader has gone away, as with `firecraft-cli commands list | head -1`. This
//! module writes to the standard streams directly instead and ignores a closed stream: there is
//! nobody left to tell. It writes no colour or other terminal codes at all, so nothing changes
//! when the output is a file or a pipe.

use std::io::{self, Write};

use firecraft_model::{Error, FactValue};
use serde_json::{Map, Value};

/// Writes `text` and a line break to standard output.
pub fn out(text: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{text}");
    let _ = stdout.flush();
}

/// Writes `text` and a line break to standard error.
pub fn err(text: &str) {
    let mut stderr = io::stderr().lock();
    let _ = writeln!(stderr, "{text}");
}

/// Writes `value` to standard output as indented JSON.
pub fn out_json(value: &Value) {
    out(&pretty(value));
}

/// Writes `error` to standard error as JSON (see [`error_json`]).
pub fn err_error(error: &Error) {
    err(&pretty(&error_json(error)));
}

/// An error as JSON: its category, its code and its facts, in order. A fact name can occur more
/// than once (a parameter path has one `path` fact per step), so the facts are a list.
///
/// ```json
/// {"error": {"category": "invalid_input", "code": "command.params.invalid",
///            "facts": [{"name": "problem", "value": "invalid_type"},
///                      {"name": "path", "value": "to"}]}}
/// ```
pub fn error_json(error: &Error) -> Value {
    let facts = error
        .facts()
        .iter()
        .map(|fact| {
            let value = match fact.value {
                FactValue::Static(text) => Value::from(text),
                FactValue::Unsigned(number) => Value::from(number),
                FactValue::Signed(number) => Value::from(number),
                FactValue::Flag(flag) => Value::from(flag),
            };
            let mut object = Map::new();
            object.insert(String::from("name"), Value::from(fact.name));
            object.insert(String::from("value"), value);
            Value::Object(object)
        })
        .collect();
    let mut inner = Map::new();
    inner.insert(
        String::from("category"),
        Value::from(error.category().as_str()),
    );
    inner.insert(String::from("code"), Value::from(error.code().as_str()));
    inner.insert(String::from("facts"), Value::Array(facts));
    let mut outer = Map::new();
    outer.insert(String::from("error"), Value::Object(inner));
    Value::Object(outer)
}

fn pretty(value: &Value) -> String {
    // Serializing a `Value` to a string cannot fail: its keys are strings and the writer is
    // memory. The fallback keeps the program total anyway.
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}
