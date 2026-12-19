//! Placeholders in message text: `{name}` is filled from the argument `name`, and `{{` and `}}`
//! stand for literal braces.
//!
//! One tokenizer serves three users, so that they cannot disagree about what a placeholder is:
//! the compile-time check of `tr!` (hence `const fn`, and no indexing or arithmetic that could
//! panic), the renderer, and the catalog checker.

use core::fmt::{Display, Write as _};

/// One piece of message text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Piece<'a> {
    /// Text without braces, shown as written.
    Text(&'a [u8]),
    /// `{{` or `}}`: one literal brace.
    Brace(u8),
    /// `{name}`, with the name between the braces.
    Placeholder(&'a [u8]),
    /// A brace that starts no placeholder and is not doubled. The renderer shows it as written;
    /// the checks report it.
    Stray(u8),
}

/// Splits the next piece off `text`, or returns `None` at the end.
pub(crate) const fn next_piece(text: &[u8]) -> Option<(Piece<'_>, &[u8])> {
    match text {
        [] => None,
        [b'{', b'{', rest @ ..] => Some((Piece::Brace(b'{'), rest)),
        [b'}', b'}', rest @ ..] => Some((Piece::Brace(b'}'), rest)),
        [b'}', rest @ ..] => Some((Piece::Stray(b'}'), rest)),
        [b'{', rest @ ..] => match placeholder_name(rest) {
            Some((name, after)) => Some((Piece::Placeholder(name), after)),
            None => Some((Piece::Stray(b'{'), rest)),
        },
        _ => {
            let length = text_length(text);
            match text.split_at_checked(length) {
                Some((run, rest)) => Some((Piece::Text(run), rest)),
                // Unreachable, since the length counts bytes of `text`; ending the walk is the
                // harmless answer.
                None => None,
            }
        }
    }
}

/// The number of bytes before the first brace.
const fn text_length(text: &[u8]) -> usize {
    let mut rest = text;
    let mut length: usize = 0;
    while let [first, tail @ ..] = rest {
        if *first == b'{' || *first == b'}' {
            break;
        }
        length = length.saturating_add(1);
        rest = tail;
    }
    length
}

/// After a `{`: the identifier up to the closing `}`, and the text after it.
const fn placeholder_name(after_brace: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut rest = after_brace;
    let mut length: usize = 0;
    loop {
        match rest {
            [b'}', tail @ ..] => {
                return match after_brace.split_at_checked(length) {
                    Some((name, _)) if is_identifier(name) => Some((name, tail)),
                    _ => None,
                };
            }
            [byte, tail @ ..] if byte.is_ascii_alphanumeric() || *byte == b'_' => {
                length = length.saturating_add(1);
                rest = tail;
            }
            _ => return None,
        }
    }
}

/// An ASCII identifier: a letter or underscore, then letters, digits or underscores. The names
/// of `tr!` arguments are Rust identifiers, so nothing wider is needed.
const fn is_identifier(name: &[u8]) -> bool {
    match name {
        [first, ..] => first.is_ascii_alphabetic() || *first == b'_',
        [] => false,
    }
}

pub(crate) const fn bytes_equal(a: &[u8], b: &[u8]) -> bool {
    let (mut a, mut b) = (a, b);
    loop {
        match (a, b) {
            ([], []) => return true,
            ([x, a_rest @ ..], [y, b_rest @ ..]) if *x == *y => {
                a = a_rest;
                b = b_rest;
            }
            _ => return false,
        }
    }
}

/// Whether `text` contains the placeholder `{name}`.
const fn has_placeholder(text: &[u8], name: &[u8]) -> bool {
    let mut rest = text;
    while let Some((piece, tail)) = next_piece(rest) {
        if let Piece::Placeholder(found) = piece
            && bytes_equal(found, name)
        {
            return true;
        }
        rest = tail;
    }
    false
}

const fn is_listed(names: &[&str], name: &[u8]) -> bool {
    let mut rest = names;
    while let [first, tail @ ..] = rest {
        if bytes_equal(first.as_bytes(), name) {
            return true;
        }
        rest = tail;
    }
    false
}

/// What is wrong with a `tr!` call, found while compiling it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem<'a> {
    /// A brace that is neither doubled nor part of a `{name}` placeholder.
    Malformed,
    /// `{...}` whose name is not an ASCII identifier, such as `{größe}`, `{1}` or `{}`.
    BadName,
    /// A placeholder without an argument of its name.
    NoArgument(&'a [u8]),
    /// An argument whose name appears in no placeholder.
    NoPlaceholder(&'a [u8]),
    /// An argument given twice.
    DuplicateArgument(&'a [u8]),
    /// A placeholder of the `other` form that the `one` form lacks (only `{count}` may be left
    /// out of it).
    OneLacks(&'a [u8]),
    /// `context: ""`.
    EmptyContext,
    /// An argument named `count` in a text message. `count` is the plural operand, so a message
    /// that has one must be written in the plural form, or it would never get plural rules.
    CountNeedsPlural,
}

/// The result of checking a `tr!` call while compiling it. `tr!` turns a problem into a compile
/// error through a failing `const` assertion whose message is [`Diagnosis::message`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Diagnosis<'a>(Option<Problem<'a>>);

impl<'a> Diagnosis<'a> {
    #[must_use]
    pub const fn is_ok(&self) -> bool {
        self.0.is_none()
    }

    #[must_use]
    pub const fn problem(&self) -> Option<Problem<'a>> {
        self.0
    }

    /// The compiler error text, naming the placeholder or argument concerned.
    #[must_use]
    pub const fn message(&self) -> Message {
        let mut message = Message::new();
        match self.0 {
            None => {}
            Some(Problem::Malformed) => message.push(
                b"tr!: malformed placeholder; write {name} with a letter or underscore first, \
                  and {{ or }} for a literal brace",
            ),
            Some(Problem::BadName) => message.push(
                b"tr!: a placeholder name may contain only ASCII letters, digits and `_`, and \
                  starts with a letter or `_`; write {{ or }} for a literal brace",
            ),
            Some(Problem::NoArgument(name)) => {
                message.push(b"tr!: the placeholder {");
                message.push(name);
                message.push(b"} has no argument; add `");
                message.push(name);
                message.push(b" = ...`");
            }
            Some(Problem::NoPlaceholder(name)) => {
                message.push(b"tr!: the argument `");
                message.push(name);
                message.push(b"` has no placeholder {");
                message.push(name);
                message.push(b"} in the text");
            }
            Some(Problem::DuplicateArgument(name)) => {
                message.push(b"tr!: the argument `");
                message.push(name);
                message.push(b"` is given more than once");
            }
            Some(Problem::OneLacks(name)) => {
                message.push(b"tr!: the `one` form lacks the placeholder {");
                message.push(name);
                message.push(b"} of the `other` form; only {count} may be left out");
            }
            Some(Problem::EmptyContext) => {
                message.push(b"tr!: the context is empty; leave it out instead");
            }
            Some(Problem::CountNeedsPlural) => message.push(
                b"tr!: `count` selects a plural form; write tr!(one: \"...\", other: \"...\", \
                  count = ...)",
            ),
        }
        message
    }
}

/// A short ASCII message built while compiling, since a `const` assertion can show one `&str`
/// but cannot format several.
#[derive(Clone, Copy, Debug)]
pub struct Message {
    bytes: [u8; 192],
    length: usize,
}

impl Message {
    const fn new() -> Self {
        Self {
            bytes: [0; 192],
            length: 0,
        }
    }

    /// Appends ASCII bytes, dropping what does not fit. Every piece is ASCII (fixed text and
    /// identifiers), so the result stays valid UTF-8.
    const fn push(&mut self, text: &[u8]) {
        let mut rest = text;
        while let [byte, tail @ ..] = rest {
            let (_, free) = self.bytes.split_at_mut(self.length);
            match free.first_mut() {
                Some(slot) if byte.is_ascii() => *slot = *byte,
                _ => return,
            }
            self.length = self.length.saturating_add(1);
            rest = tail;
        }
    }

    #[must_use]
    pub const fn as_str(&self) -> &str {
        let (used, _) = self.bytes.split_at(self.length);
        match core::str::from_utf8(used) {
            Ok(text) => text,
            Err(_) => "tr!: invalid call",
        }
    }
}

/// Checks a text message: every placeholder has an argument, every argument has a placeholder,
/// no argument is given twice, no argument is named `count`, and every brace is well formed.
#[must_use]
pub const fn check_text<'a>(text: &'a str, names: &[&'a str]) -> Diagnosis<'a> {
    if is_listed(names, b"count") {
        return Diagnosis(Some(Problem::CountNeedsPlural));
    }
    if let Some(problem) = form_problem(text.as_bytes(), names) {
        return Diagnosis(Some(problem));
    }
    if let Some(problem) = argument_problem(text.as_bytes(), names, &[]) {
        return Diagnosis(Some(problem));
    }
    Diagnosis(None)
}

/// Checks a plural message. `names` includes `count`. The `other` form must use every argument
/// except possibly `count`; the `one` form must use the same placeholders, except that it may
/// leave out `{count}` (as in "Delete this document").
#[must_use]
pub const fn check_plural<'a>(one: &'a str, other: &'a str, names: &[&'a str]) -> Diagnosis<'a> {
    if let Some(problem) = form_problem(other.as_bytes(), names) {
        return Diagnosis(Some(problem));
    }
    if let Some(problem) = form_problem(one.as_bytes(), names) {
        return Diagnosis(Some(problem));
    }
    if let Some(problem) = argument_problem(other.as_bytes(), names, &["count"]) {
        return Diagnosis(Some(problem));
    }
    // The `one` form against the `other` form.
    let mut rest = other.as_bytes();
    while let Some((piece, tail)) = next_piece(rest) {
        if let Piece::Placeholder(name) = piece
            && !bytes_equal(name, b"count")
            && !has_placeholder(one.as_bytes(), name)
        {
            return Diagnosis(Some(Problem::OneLacks(name)));
        }
        rest = tail;
    }
    Diagnosis(None)
}

/// Checks the literal of an explicit `context:`.
#[must_use]
pub const fn check_context(context: &str) -> Diagnosis<'static> {
    if context.is_empty() {
        Diagnosis(Some(Problem::EmptyContext))
    } else {
        Diagnosis(None)
    }
}

/// A malformed brace, or a placeholder without an argument.
const fn form_problem<'a>(text: &'a [u8], names: &[&str]) -> Option<Problem<'a>> {
    let mut rest = text;
    while let Some((piece, tail)) = next_piece(rest) {
        match piece {
            // A `{` closed before the next `{` was meant as a placeholder, so its name is what
            // is wrong; any other stray brace is malformed text.
            Piece::Stray(b'{') if closes_before_opening(tail) => return Some(Problem::BadName),
            Piece::Stray(_) => return Some(Problem::Malformed),
            Piece::Placeholder(name) if !is_listed(names, name) => {
                return Some(Problem::NoArgument(name));
            }
            _ => {}
        }
        rest = tail;
    }
    None
}

/// Whether `text` has a `}` before any `{`.
const fn closes_before_opening(text: &[u8]) -> bool {
    let mut rest = text;
    while let [byte, tail @ ..] = rest {
        match *byte {
            b'}' => return true,
            b'{' => return false,
            _ => rest = tail,
        }
    }
    false
}

/// An argument given twice, or an argument without a placeholder (unless it is listed in
/// `optional`).
const fn argument_problem<'a>(
    text: &[u8],
    names: &[&'a str],
    optional: &[&str],
) -> Option<Problem<'a>> {
    let mut rest = names;
    while let [name, tail @ ..] = rest {
        if is_listed(tail, name.as_bytes()) {
            return Some(Problem::DuplicateArgument(name.as_bytes()));
        }
        if !has_placeholder(text, name.as_bytes()) && !is_listed(optional, name.as_bytes()) {
            return Some(Problem::NoPlaceholder(name.as_bytes()));
        }
        rest = tail;
    }
    None
}

/// The placeholder names of `text`, in order of appearance and without repeats, or `Err` when a
/// brace is malformed.
#[cfg(any(test, feature = "checker"))]
pub(crate) fn placeholders(text: &str) -> Result<Vec<&str>, ()> {
    let mut names: Vec<&str> = Vec::new();
    let mut rest = text.as_bytes();
    while let Some((piece, tail)) = next_piece(rest) {
        match piece {
            Piece::Stray(_) => return Err(()),
            Piece::Placeholder(name) => {
                let name = core::str::from_utf8(name).map_err(|_| ())?;
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            Piece::Text(_) | Piece::Brace(_) => {}
        }
        rest = tail;
    }
    Ok(names)
}

/// Fills the placeholders of `pattern` from `args`. A placeholder without an argument and a
/// stray brace are shown as written, so that a faulty translation stays readable; the catalog
/// checker reports both.
pub(crate) fn render(pattern: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut rest = pattern.as_bytes();
    while let Some((piece, tail)) = next_piece(rest) {
        match piece {
            // Pieces end only before an ASCII brace, so every run is whole UTF-8.
            Piece::Text(run) => out.push_str(core::str::from_utf8(run).unwrap_or_default()),
            Piece::Brace(brace) | Piece::Stray(brace) => out.push(char::from(brace)),
            Piece::Placeholder(name) => {
                match args
                    .iter()
                    .find(|(arg, _)| bytes_equal(arg.as_bytes(), name))
                {
                    // Writing to a `String` fails only if the value's `Display` fails; the text
                    // written so far stays.
                    Some((_, value)) => {
                        let _ = write!(out, "{value}");
                    }
                    None => {
                        out.push('{');
                        out.push_str(core::str::from_utf8(name).unwrap_or_default());
                        out.push('}');
                    }
                }
            }
        }
        rest = tail;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{Piece, Problem, check_context, check_plural, check_text, next_piece};
    use super::{placeholders, render};
    use firecraft_testkit::covers;

    fn pieces(text: &str) -> Vec<Piece<'_>> {
        let mut found = Vec::new();
        let mut rest = text.as_bytes();
        while let Some((piece, tail)) = next_piece(rest) {
            found.push(piece);
            rest = tail;
        }
        found
    }

    #[test]
    fn text_is_split_into_runs_braces_and_placeholders() {
        covers!("ARC-071");
        assert_eq!(
            pieces("Copy {{id}} to {project}, then {"),
            [
                Piece::Text(b"Copy "),
                Piece::Brace(b'{'),
                Piece::Text(b"id"),
                Piece::Brace(b'}'),
                Piece::Text(b" to "),
                Piece::Placeholder(b"project"),
                Piece::Text(b", then "),
                Piece::Stray(b'{'),
            ]
        );
        assert_eq!(pieces("{1} {} {a b} {é}")[0], Piece::Stray(b'{'));
        assert!(
            pieces("{1} {} {a b} {é}")
                .iter()
                .all(|piece| !matches!(piece, Piece::Placeholder(_)))
        );
        assert_eq!(pieces("Größe: {size_2}")[1], Piece::Placeholder(b"size_2"));
    }

    #[test]
    fn the_compile_time_check_finds_each_kind_of_problem() {
        covers!("ARC-071");
        let ok = check_text("Connected to {project}", &["project"]);
        assert!(ok.is_ok());
        assert_eq!(ok.message().as_str(), "");
        let cases: [(super::Diagnosis<'_>, Problem<'_>, &str); 9] = [
            (
                check_text("Delete {count} documents", &["count"]),
                Problem::CountNeedsPlural,
                "tr!: `count` selects a plural form; write tr!(one: \"...\", other: \"...\", \
                 count = ...)",
            ),
            (
                check_text("Connected to {project}", &[]),
                Problem::NoArgument(b"project"),
                "tr!: the placeholder {project} has no argument; add `project = ...`",
            ),
            (
                check_text("Connected", &["project"]),
                Problem::NoPlaceholder(b"project"),
                "tr!: the argument `project` has no placeholder {project} in the text",
            ),
            (
                check_text("{a}", &["a", "a"]),
                Problem::DuplicateArgument(b"a"),
                "tr!: the argument `a` is given more than once",
            ),
            (
                check_text("Connected to {project", &["project"]),
                Problem::Malformed,
                "tr!: malformed placeholder; write {name} with a letter or underscore first, \
                 and {{ or }} for a literal brace",
            ),
            (
                check_text("Größe {größe}", &["größe"]),
                Problem::BadName,
                "tr!: a placeholder name may contain only ASCII letters, digits and `_`, and \
                 starts with a letter or `_`; write {{ or }} for a literal brace",
            ),
            (
                check_text("Row {1}", &[]),
                Problem::BadName,
                "tr!: a placeholder name may contain only ASCII letters, digits and `_`, and \
                 starts with a letter or `_`; write {{ or }} for a literal brace",
            ),
            (
                check_text("Empty {} here", &[]),
                Problem::BadName,
                "tr!: a placeholder name may contain only ASCII letters, digits and `_`, and \
                 starts with a letter or `_`; write {{ or }} for a literal brace",
            ),
            (
                check_context(""),
                Problem::EmptyContext,
                "tr!: the context is empty; leave it out instead",
            ),
        ];
        for (diagnosis, problem, message) in cases {
            assert_eq!(diagnosis.problem(), Some(problem));
            assert_eq!(diagnosis.message().as_str(), message);
        }
    }

    #[test]
    fn plural_forms_are_checked_against_each_other() {
        covers!("ARC-071");
        let names = ["count", "folder"];
        assert!(
            check_plural(
                "Moved {count} document to {folder}",
                "Moved {count} documents to {folder}",
                &names
            )
            .is_ok()
        );
        // `one` may leave out the count, and `other` may too.
        assert!(
            check_plural(
                "Move this document to {folder}",
                "Move these documents to {folder}",
                &names
            )
            .is_ok()
        );
        assert_eq!(
            check_plural(
                "Moved one document",
                "Moved {count} documents to {folder}",
                &names
            )
            .problem(),
            Some(Problem::OneLacks(b"folder"))
        );
        assert_eq!(
            check_plural("{count} {folder}", "{count}", &names).problem(),
            Some(Problem::NoPlaceholder(b"folder"))
        );
        assert_eq!(
            check_plural("{count} {colour}", "{count} {folder}", &names).problem(),
            Some(Problem::NoArgument(b"colour"))
        );
    }

    #[test]
    fn a_long_name_is_cut_without_breaking_the_message() {
        covers!("ARC-071");
        let long = "a".repeat(400);
        let text = format!("{{{long}}}");
        let diagnosis = check_text(&text, &[]);
        assert_eq!(diagnosis.message().as_str().len(), 192);
    }

    #[test]
    fn placeholders_are_filled_and_unknown_ones_kept() {
        covers!("ARC-071");
        let project = "shop-prod";
        let count = 3;
        assert_eq!(
            render(
                "Copied {count} documents to {project}. {{braces}} stay. {missing} too. }",
                &[("project", &project), ("count", &count)]
            ),
            "Copied 3 documents to shop-prod. {braces} stay. {missing} too. }"
        );
        assert_eq!(render("Ünïcödé {x} ✓", &[("x", &"→")]), "Ünïcödé → ✓");
    }

    #[test]
    fn placeholder_names_are_listed_once() {
        covers!("UX-348");
        assert_eq!(
            placeholders("{a} and {b} and {a} {{c}}"),
            Ok(vec!["a", "b"])
        );
        assert_eq!(placeholders("{a"), Err(()));
    }
}
