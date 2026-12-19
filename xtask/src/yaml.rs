//! A strict reader for the YAML of the workflow files (SEC-083).
//!
//! The workflows check judges what a file says, so the file must not be able to say one thing to
//! the check and another to the service that runs it. YAML has several features that make a value
//! appear somewhere other than where it is written, or that two readers may resolve differently:
//! anchors and aliases (a step defined once and repeated elsewhere), merge keys (`<<`, which copy a
//! mapping into another), tags (`!!str`, or a custom tag that changes how a value is typed), more
//! than one document in a file, and a key given twice (one reader keeps the first, another the
//! last). None of these is needed to write a workflow, so this reader refuses each of them outright
//! rather than resolving it.
//!
//! It is built on the event stream of `saphyr-parser`, which reports anchors, aliases and tags as
//! they are written instead of resolving them, and records the line of every node, so that a
//! finding names the line to fix.

use saphyr_parser::{Event, Parser, ScalarStyle, Span, StrInput};

/// How a scalar was written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Plain,
    Quoted,
    /// A literal block, `|`.
    Literal,
    /// A folded block, `>`.
    Folded,
}

/// A value of the document, with the line it starts on (from 1).
#[derive(Clone, Debug)]
pub struct Node {
    pub line: usize,
    pub value: Value,
}

#[derive(Clone, Debug)]
pub enum Value {
    Scalar(String, Style),
    Sequence(Vec<Node>),
    /// Keys in the order written; no key appears twice.
    Mapping(Vec<(Key, Node)>),
}

/// A mapping key. Only scalar keys are accepted.
#[derive(Clone, Debug)]
pub struct Key {
    pub text: String,
    pub line: usize,
}

/// Why a file was refused, and where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub line: usize,
    pub message: String,
}

/// How deep a document may nest. A workflow needs fewer than ten levels; the limit only keeps a
/// hostile file from exhausting the stack.
const MAX_DEPTH: usize = 64;

impl Node {
    /// The value under `key`, when this node is a mapping that has it.
    pub fn get(&self, key: &str) -> Option<&Node> {
        self.entries()
            .iter()
            .find(|(candidate, _)| candidate.text == key)
            .map(|(_, node)| node)
    }

    /// The key itself, for its line.
    pub fn key(&self, key: &str) -> Option<&Key> {
        self.entries()
            .iter()
            .find(|(candidate, _)| candidate.text == key)
            .map(|(key, _)| key)
    }

    /// The entries of a mapping; none for any other node.
    pub fn entries(&self) -> &[(Key, Node)] {
        match &self.value {
            Value::Mapping(entries) => entries,
            _ => &[],
        }
    }

    /// The items of a sequence; none for any other node.
    pub fn items(&self) -> &[Node] {
        match &self.value {
            Value::Sequence(items) => items,
            _ => &[],
        }
    }

    /// The text of a scalar.
    pub fn text(&self) -> Option<&str> {
        match &self.value {
            Value::Scalar(text, _) => Some(text),
            _ => None,
        }
    }

    /// The text of a scalar written without quotes, so that it is not a string that looks like
    /// a number or a boolean.
    pub fn plain(&self) -> Option<&str> {
        match &self.value {
            Value::Scalar(text, Style::Plain) => Some(text),
            _ => None,
        }
    }

    pub fn is_mapping(&self) -> bool {
        matches!(self.value, Value::Mapping(_))
    }

    pub fn is_sequence(&self) -> bool {
        matches!(self.value, Value::Sequence(_))
    }

    /// An empty plain scalar, `~` or `null`: a key given without a value.
    pub fn is_null(&self) -> bool {
        matches!(self.plain(), Some("" | "~" | "null" | "Null" | "NULL"))
    }

    /// The texts of a sequence of scalars, or of a single scalar; `None` for anything else.
    pub fn scalar_list(&self) -> Option<Vec<&str>> {
        match &self.value {
            Value::Scalar(text, _) => Some(vec![text.as_str()]),
            Value::Sequence(items) => items.iter().map(Node::text).collect(),
            Value::Mapping(_) => None,
        }
    }
}

/// Reads one YAML document, refusing what [the module documentation](self) lists.
pub fn parse(text: &str) -> Result<Node, Error> {
    let mut reader = Reader {
        parser: Parser::new_from_str(text),
        last_line: 1,
    };
    match reader.next()? {
        (Event::StreamStart, _) => {}
        (_, span) => return Err(error(&span, "the file does not start a YAML stream")),
    }
    match reader.next()? {
        (Event::DocumentStart(_), _) => {}
        (Event::StreamEnd, span) => return Err(error(&span, "the file holds no YAML document")),
        (_, span) => return Err(error(&span, "the file does not start a YAML document")),
    }
    let (event, span) = reader.next()?;
    let root = reader.node(event, &span, 0)?;
    match reader.next()? {
        (Event::DocumentEnd, _) => {}
        (_, span) => return Err(error(&span, "the document does not end where expected")),
    }
    match reader.next()? {
        (Event::StreamEnd, _) => Ok(root),
        (_, span) => Err(error(
            &span,
            "a second YAML document follows the first; a workflow file holds exactly one, so \
             that nothing is read by one tool and missed by another",
        )),
    }
}

struct Reader<'input> {
    parser: Parser<'input, StrInput<'input>>,
    /// The line of the last event read, for an error at the end of the input.
    last_line: usize,
}

fn error(span: &Span, message: &str) -> Error {
    Error {
        line: span.start.line(),
        message: message.to_owned(),
    }
}

/// Refuses an anchor or a tag on a node.
fn plain_node<T>(span: &Span, anchor: usize, tag: Option<&T>) -> Result<(), Error> {
    if anchor != 0 {
        return Err(error(
            span,
            "an anchor (`&name`) is refused: with aliases and merge keys it lets content appear \
             where it is not written",
        ));
    }
    if tag.is_some() {
        return Err(error(
            span,
            "a tag (`!name` or `!!type`) is refused: it changes how a value is read",
        ));
    }
    Ok(())
}

impl<'input> Reader<'input> {
    fn next(&mut self) -> Result<(Event<'input>, Span), Error> {
        match self.parser.next_event() {
            Some(Ok((event, span))) => {
                self.last_line = span.start.line();
                Ok((event, span))
            }
            Some(Err(scan)) => Err(Error {
                line: scan.marker().line(),
                message: format!("not valid YAML: {}", scan.info()),
            }),
            None => Err(Error {
                line: self.last_line,
                message: String::from("the YAML stream ends early"),
            }),
        }
    }

    fn node(&mut self, event: Event<'input>, span: &Span, depth: usize) -> Result<Node, Error> {
        if depth > MAX_DEPTH {
            return Err(error(span, "the document nests too deeply"));
        }
        let line = span.start.line();
        let deeper = depth.saturating_add(1);
        match event {
            Event::Alias(_) => Err(error(
                span,
                "an alias (`*name`) is refused: it repeats content written elsewhere",
            )),
            Event::Scalar(text, style, anchor, tag) => {
                plain_node(span, anchor, tag.as_ref())?;
                let style = match style {
                    ScalarStyle::Plain => Style::Plain,
                    ScalarStyle::SingleQuoted | ScalarStyle::DoubleQuoted => Style::Quoted,
                    ScalarStyle::Literal => Style::Literal,
                    ScalarStyle::Folded => Style::Folded,
                };
                Ok(Node {
                    line,
                    value: Value::Scalar(text.into_owned(), style),
                })
            }
            Event::SequenceStart(anchor, tag) => {
                plain_node(span, anchor, tag.as_ref())?;
                let mut items = Vec::new();
                loop {
                    let (event, span) = self.next()?;
                    if matches!(event, Event::SequenceEnd) {
                        break;
                    }
                    items.push(self.node(event, &span, deeper)?);
                }
                Ok(Node {
                    line,
                    value: Value::Sequence(items),
                })
            }
            Event::MappingStart(anchor, tag) => {
                plain_node(span, anchor, tag.as_ref())?;
                let mut entries: Vec<(Key, Node)> = Vec::new();
                loop {
                    let (event, key_span) = self.next()?;
                    let key = match event {
                        Event::MappingEnd => break,
                        Event::Scalar(text, style, anchor, tag) => {
                            plain_node(&key_span, anchor, tag.as_ref())?;
                            if text == "<<" && style == ScalarStyle::Plain {
                                return Err(error(
                                    &key_span,
                                    "a merge key (`<<`) is refused: it copies a mapping written \
                                     elsewhere into this one",
                                ));
                            }
                            Key {
                                text: text.into_owned(),
                                line: key_span.start.line(),
                            }
                        }
                        Event::Alias(_) => {
                            return Err(error(
                                &key_span,
                                "an alias (`*name`) is refused: it repeats content written \
                                 elsewhere",
                            ));
                        }
                        _ => {
                            return Err(error(
                                &key_span,
                                "a key that is not a plain value (a sequence or mapping used as \
                                 a key) is refused",
                            ));
                        }
                    };
                    if let Some((first, _)) = entries.iter().find(|(seen, _)| seen.text == key.text)
                    {
                        return Err(Error {
                            line: key.line,
                            message: format!(
                                "the key `{}` is given twice in one mapping (first on line {}); \
                                 readers disagree on which one counts",
                                printable(&key.text),
                                first.line
                            ),
                        });
                    }
                    let (event, span) = self.next()?;
                    let value = self.node(event, &span, deeper)?;
                    entries.push((key, value));
                }
                Ok(Node {
                    line,
                    value: Value::Mapping(entries),
                })
            }
            _ => Err(error(span, "unexpected YAML structure")),
        }
    }
}

/// Text from a file, made safe to print on a terminal: control characters are shown escaped.
pub fn printable(text: &str) -> String {
    text.chars().flat_map(char::escape_debug).collect()
}

#[cfg(test)]
mod tests {
    use super::{Style, Value, parse};
    use firecraft_testkit::covers;

    fn refused(text: &str) -> String {
        match parse(text) {
            Ok(node) => panic!("accepted: {node:?}"),
            Err(error) => format!("{}: {}", error.line, error.message),
        }
    }

    #[test]
    fn reads_mappings_sequences_and_scalars_with_their_lines() {
        covers!("SEC-083");
        let root = parse("a: 1\nb:\n  - x\n  - 'y'\nc: |\n  run\n  this\nd:\n").unwrap();
        assert_eq!(root.get("a").unwrap().plain(), Some("1"));
        let b = root.get("b").unwrap();
        assert_eq!(b.line, 3);
        assert_eq!(b.scalar_list(), Some(vec!["x", "y"]));
        assert!(matches!(
            root.get("c").unwrap().value,
            Value::Scalar(ref text, Style::Literal) if text == "run\nthis\n"
        ));
        assert!(root.get("d").unwrap().is_null());
        assert_eq!(root.key("d").unwrap().line, 8);
    }

    #[test]
    fn refuses_anchors_aliases_and_merge_keys() {
        covers!("SEC-083");
        assert!(refused("a: &x 1\nb: *x\n").contains("anchor"));
        let merge = "base: &base\n  run: echo hi\nstep:\n  <<: *base\n";
        assert!(refused(merge).starts_with("1: an anchor"));
        // A merge key is refused for itself, even without an anchor to merge.
        assert!(refused("step:\n  <<: {run: x}\n").starts_with("2: a merge key"));
        // An alias with no anchor before it is refused too, by the parser or by this reader.
        let alias = refused("a: *x\n");
        assert!(alias.contains("alias") || alias.contains("YAML"), "{alias}");
    }

    #[test]
    fn refuses_tags_duplicate_keys_and_second_documents() {
        covers!("SEC-083");
        assert!(refused("a: !!str 1\n").contains("a tag"));
        assert!(refused("a: !custom x\n").contains("a tag"));
        let twice = refused("jobs:\n  a: 1\n  b: 2\n  a: 3\n");
        assert!(
            twice.starts_with("4: the key `a` is given twice"),
            "{twice}"
        );
        assert!(twice.contains("first on line 2"));
        assert!(refused("a: 1\n---\nb: 2\n").contains("second YAML document"));
        assert!(refused("").contains("no YAML document"));
        assert!(refused("? [a, b]\n: c\n").contains("not a plain value"));
    }

    #[test]
    fn reports_a_syntax_error_with_its_line() {
        covers!("SEC-083");
        let message = refused("a: 1\nb: [x\n");
        assert!(message.contains("not valid YAML"), "{message}");
    }
}
