//! A query as text (FS-050, FS-210): FireCraft's query JSON, a `structuredQuery` alone or a
//! `runQuery` body, read on this machine, with each part that cannot be read at its place.

use firecraft_i18n::tr;
use firecraft_model::firestore::DatabaseName;
use firecraft_model::firestore::query::{Part, PartRule, Query, QueryTextError, read_pasted};
use firecraft_model::json::{Limits, ReadError, Value as Json, read};
use firecraft_model::typed_json::Step;

use crate::data_views::json::{Outline, TextPlace};
use crate::data_views::value::inert;

/// A part of a text that cannot be read, and where it is, when it is anywhere.
#[derive(Clone, PartialEq, Eq)]
pub struct Unread {
    pub at: Option<TextPlace>,
    pub message: String,
}

impl Unread {
    /// The message with its place (UX-112).
    #[must_use]
    pub fn said(&self) -> String {
        match self.at {
            Some(at) => tr!(
                "Line {line}, column {column}: {message}",
                line = at.line.to_string(),
                column = at.column.to_string(),
                message = self.message
            ),
            None => self.message.clone(),
        }
    }
}

/// A part of a refused text may name what the text holds (SEC-091).
impl std::fmt::Debug for Unread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple(crate::wire!("unread"))
            .field(&self.at)
            .finish()
    }
}

/// The query that `text` writes, or each part of it that cannot be read.
pub fn read_text(text: &str, this: &DatabaseName) -> Result<Query, Vec<Unread>> {
    read_pasted(text.as_bytes(), this).map_err(|error| unread(text, &error))
}

/// Why `text` is no query, each part of it that cannot be read.
pub(in super::super) fn unread(text: &str, error: &QueryTextError) -> Vec<Unread> {
    let whole = |message: String| vec![Unread { at: None, message }];
    match error {
        QueryTextError::Read(error) => {
            let message = match error {
                ReadError::TooLarge => tr!("The text is larger than 1 MiB."),
                ReadError::TooDeep(_) => tr!("The text is nested deeper than 64 levels."),
                ReadError::NotJson(_) if text.trim().is_empty() => {
                    tr!("Enter a query as JSON.")
                }
                ReadError::NotJson(_) => tr!("This is not JSON from here on."),
                ReadError::RepeatedName(_) => tr!("This name is there twice."),
            };
            let at = error.location().map(|at| {
                let outline = Outline::of(text, false);
                let number = |it: u64| usize::try_from(it).unwrap_or(usize::MAX);
                let (line, column) = (number(at.line), number(at.column));
                TextPlace {
                    line,
                    column,
                    offset: outline.offset(text, line, column),
                }
            });
            vec![Unread { at, message }]
        }
        QueryTextError::NewerVersion { .. } => whole(tr!(
            "A newer version of FireCraft wrote this query. Update FireCraft to open it."
        )),
        QueryTextError::OtherProject { project } => whole(tr!(
            "This query is of the project {project}. Open it in a connection to that project.",
            project = inert(project).0
        )),
        QueryTextError::ConsoleAddress => whole(tr!(
            "The address of a console page cannot be read yet. Copy the query as JSON or as code \
             of the REST API instead."
        )),
        QueryTextError::Parts { parts, more } => {
            let outline = Outline::of(text, false);
            let mut all: Vec<Unread> = parts
                .iter()
                .map(|part| Unread {
                    at: offset_of(text, &part.place).map(|at| outline.place(text, at)),
                    message: part_words(part),
                })
                .collect();
            if *more > 0 {
                let more = u64::try_from(*more).unwrap_or(u64::MAX);
                all.extend(whole(tr!(
                    one: "{count} more part cannot be read.",
                    other: "{count} more parts cannot be read.",
                    count = more
                )));
            }
            all
        }
    }
}

fn part_words(part: &Part) -> String {
    let name = part.place.iter().rev().find_map(|step| match step {
        Step::Member(name) => Some(inert(name).0),
        Step::Index(_) => None,
    });
    let name = name.unwrap_or_else(|| tr!("The query"));
    match part.rule {
        PartRule::NotObject => tr!("{name} is not an object.", name = name),
        PartRule::Unsupported => {
            tr!(
                "{name} is not something that FireCraft can read here.",
                name = name
            )
        }
        PartRule::Missing => tr!("{name} is missing.", name = name),
        PartRule::WrongType => tr!("{name} is of the wrong type.", name = name),
        PartRule::NotQuery => tr!("This is not a query of FireCraft."),
        PartRule::VersionInvalid => tr!("{name} is not a version number.", name = name),
        PartRule::DatabaseInvalid => tr!("{name} names no valid database ID.", name = name),
        PartRule::ParentInvalid => tr!("{name} is not the path of a document.", name = name),
        PartRule::FromInvalid => tr!("{name} must name exactly one collection.", name = name),
        PartRule::FieldPathInvalid => tr!("{name} is not a field path.", name = name),
        PartRule::OperatorInvalid => {
            tr!(
                "{name} is not an operator or a direction that Firestore has.",
                name = name
            )
        }
        PartRule::ValueInvalid => tr!("{name} is not a value of Firestore.", name = name),
        PartRule::ParameterUnknown => {
            tr!("{name} names a parameter that is not there.", name = name)
        }
        PartRule::ParameterInvalid => tr!("{name} is not a valid parameter.", name = name),
        PartRule::ParameterNested => {
            tr!(
                "{name}: a parameter can only stand for a whole value.",
                name = name
            )
        }
        PartRule::GroupEmpty => tr!("{name}: a group needs a condition.", name = name),
        PartRule::LimitRange => tr!("{name} is not a number from 1 to 1,000,000.", name = name),
        PartRule::OffsetRange => tr!("{name} is not a whole number in range.", name = name),
        PartRule::CursorTooLong => {
            tr!("{name} has more values than there are orders.", name = name)
        }
        PartRule::AggregationInvalid => {
            tr!(
                "{name} must hold one to five counts, sums or averages.",
                name = name
            )
        }
    }
}

/// Reads over JSON that is known to be JSON.
struct Scan<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Scan<'_> {
    fn peek(&mut self) -> Option<u8> {
        while matches!(self.bytes.get(self.at), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.at = self.at.saturating_add(1);
        }
        self.bytes.get(self.at).copied()
    }

    fn step(&mut self) {
        self.at = self.at.saturating_add(1);
    }

    /// Passes the string that begins here.
    fn string(&mut self) {
        self.step();
        while let Some(&byte) = self.bytes.get(self.at) {
            self.step();
            match byte {
                b'\\' => self.step(),
                b'"' => return,
                _ => {}
            }
        }
    }

    /// Passes the value that begins here.
    fn value(&mut self) {
        let mut depth = 0_usize;
        while let Some(byte) = self.peek() {
            match byte {
                b'"' => self.string(),
                b'{' | b'[' => {
                    depth = depth.saturating_add(1);
                    self.step();
                    continue;
                }
                b'}' | b']' => {
                    depth = depth.saturating_sub(1);
                    self.step();
                }
                b',' | b':' => {
                    self.step();
                    continue;
                }
                _ => {
                    while self.bytes.get(self.at).is_some_and(|byte| {
                        !matches!(
                            byte,
                            b',' | b':' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n'
                        )
                    }) {
                        self.step();
                    }
                }
            }
            if depth == 0 {
                return;
            }
        }
    }
}

/// Where in `text`, which is JSON, the part at `place` begins; the nearest part around it when
/// the text has none there.
fn offset_of(text: &str, place: &[Step]) -> Option<usize> {
    let mut scan = Scan {
        bytes: text.as_bytes(),
        at: 0,
    };
    scan.peek()?;
    let mut found = scan.at;
    for step in place {
        let mut index = 0_usize;
        scan.step();
        loop {
            match scan.peek() {
                None | Some(b'}' | b']') => return Some(found),
                Some(b',') => {
                    scan.step();
                    continue;
                }
                Some(_) => {}
            }
            let here = match step {
                Step::Member(name) => {
                    let start = scan.at;
                    scan.string();
                    let same = text
                        .get(start..scan.at)
                        .is_some_and(|written| is_text(written, name));
                    // The colon.
                    scan.peek()?;
                    scan.step();
                    scan.peek()?;
                    same
                }
                Step::Index(wanted) => *wanted == index,
            };
            if here {
                found = scan.at;
                break;
            }
            index = index.saturating_add(1);
            scan.value();
        }
    }
    Some(found)
}

/// Whether the JSON string `written` is `name`.
fn is_text(written: &str, name: &str) -> bool {
    let limits = Limits {
        max_bytes: usize::MAX,
        max_depth: 1,
    };
    matches!(read(written.as_bytes(), limits), Ok(Json::String(read)) if read == name)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        reason = "test code: a failed unwrap is the report"
    )]

    use firecraft_model::firestore::DatabaseName;
    use firecraft_testkit::covers;

    use super::read_text;

    fn refused(text: &str) -> Vec<String> {
        let this = DatabaseName::new("demo-project", "(default)").unwrap();
        let unread = read_text(text, &this).unwrap_err();
        unread.iter().map(super::Unread::said).collect()
    }

    #[test]
    fn a_part_that_cannot_be_read_is_named_at_its_place() {
        covers!("FS-210");
        let text = "{\"structuredQuery\": {\n  \"from\": [{\"collectionId\": \"a\"}],\n  \"wh\\u0065re\": {\"fieldFilter\": {\"field\": {\"fieldPath\": \"a\"},\n    \"op\": \"LIKE\", \"value\": {\"nullValue\": null}}},\n  \"limit\": 0}}";
        let said = refused(text);
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(
            said[0].starts_with("Line 4, column 11: op is not"),
            "{said:?}"
        );
        assert!(said[1].starts_with("Line 5, column 12: limit"), "{said:?}");
    }

    #[test]
    fn a_text_that_is_no_query_says_why() {
        covers!("FS-210");
        assert_eq!(
            refused("{\n\"a\": tru}"),
            ["Line 2, column 9: This is not JSON from here on."]
        );
        assert!(refused("{\"a\":1,\"a\":2}")[0].contains("twice"));
        assert_eq!(refused(" "), ["Line 1, column 2: Enter a query as JSON."]);
        let address = "https://console.firebase.google.com/project/x/firestore";
        assert!(refused(address)[0].contains("console page"));
        let other = "{\"structuredQuery\": {\"from\": [{\"collectionId\": \"a\"}]}, \"parent\": \"projects/other/databases/(default)/documents\"}";
        assert!(refused(other)[0].contains("project other"));
    }
}
