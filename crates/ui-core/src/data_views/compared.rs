//! Versions of one value side by side (UX-114, FS-084): each is shown around the first place
//! where any two of them differ, with what is left out said in words and more of it on request,
//! so that two texts never look equal while the values are not. How many places differ outside
//! of what is shown is said too, and each can be gone to.
//!
//! What cannot be told apart by looking is named: a character that is hidden, a space, a line
//! break, a letter of another script, the end of the text, and the type.

use std::ops::Range;

use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, Kind, Value};
use firecraft_model::must_escape;
use firecraft_model::typed_json::text as editor;

use super::glyphs::type_name;
use super::json::value_text;
use super::places::{Place, common, places};
use super::value::exact_double;
use crate::tokens::data::{COMPARED_AFTER, COMPARED_BEFORE, COMPARED_WHOLE, UNICODE_ESCAPE_DIGITS};

/// What is shown of one version.
#[derive(Clone, PartialEq, Eq)]
pub struct Excerpt {
    /// The parts that are shown, each after how many characters that are not. Every hidden
    /// character but the line break is written as its number.
    pub parts: Vec<(usize, String)>,
    /// How many characters after the last part are left out.
    pub after: usize,
    pub kind: String,
    /// The value is a text without a character.
    pub empty: bool,
}

/// Its length, never its text (SEC-091).
impl std::fmt::Debug for Excerpt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(crate::wire!("excerpt"))
            .field(crate::wire!("parts"), &self.parts.len())
            .field(crate::wire!("after"), &self.after)
            .finish_non_exhaustive()
    }
}

impl Excerpt {
    /// What is left out before the part at `at`, in words.
    #[must_use]
    pub fn left_before(&self, at: usize) -> Option<String> {
        let (before, _) = self.parts.get(at).filter(|(before, _)| *before > 0)?;
        Some(if at == 0 {
            tr!(
                one: "{count} character before this is not shown",
                other: "{count} characters before this are not shown",
                count = *before
            )
        } else {
            tr!(
                one: "{count} character between these is not shown",
                other: "{count} characters between these are not shown",
                count = *before
            )
        })
    }

    #[must_use]
    pub fn left_after(&self) -> Option<String> {
        (self.after > 0).then(|| {
            tr!(
                one: "{count} character after this is not shown",
                other: "{count} characters after this are not shown",
                count = self.after
            )
        })
    }

    /// All of it in one text, for assistive technology.
    #[must_use]
    pub fn said(&self) -> String {
        let mut said = Vec::new();
        let last = self.parts.len().saturating_sub(1);
        for (at, (_, text)) in self.parts.iter().enumerate() {
            said.extend(self.left_before(at));
            let text = if self.empty {
                tr!("an empty text")
            } else {
                text.clone()
            };
            said.push(if at == last {
                tr!("{value}, {kind}", value = text, kind = self.kind.as_str())
            } else {
                text
            });
        }
        said.extend(self.left_after());
        said.join(". ")
    }
}

/// A value as it is written: a value that holds others as Typed JSON, any other in one line as it
/// is read, exactly, with its type beside it.
struct Written {
    text: Vec<char>,
    kind: String,
    /// Nothing in the text can be taken for something else: it is no text of the user's.
    plain: bool,
}

/// `value` as [`Written`] has it. Two values of one type are never written alike.
fn written(value: &Value, this: &DatabaseName) -> String {
    match value {
        Value::Null | Value::Array(_) | Value::Map(_) | Value::Vector(_) => value_text(value, this),
        Value::Boolean(truth) => editor::format_boolean(*truth),
        Value::Integer(number) => editor::format_integer(*number),
        Value::Double(number) => exact_double(*number),
        Value::Timestamp(time) => editor::format_timestamp(*time),
        Value::String(text) => text.clone(),
        Value::Bytes(bytes) => editor::format_bytes(bytes),
        Value::Reference(reference) => editor::format_reference(reference, this),
        Value::GeoPoint(point) => format!(
            "{}, {}",
            exact_double(point.latitude),
            exact_double(point.longitude)
        ),
    }
}

/// What more is to be shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum More {
    Before,
    After,
    /// The next place that differs and is not shown.
    Place,
}

/// Where the versions at `a` and `b` differ.
struct Pair {
    a: usize,
    b: usize,
    places: Vec<Place>,
}

/// See the module documentation.
pub struct Compared {
    versions: Vec<Option<Written>>,
    /// Each two of them, when one of them is too long to be shown whole.
    pairs: Vec<Pair>,
    /// The places that are shown: for each a character of every version.
    places: Vec<Vec<usize>>,
    /// How much is shown before and after that.
    around: (usize, usize),
    shown: Vec<Option<Excerpt>>,
}

impl std::fmt::Debug for Compared {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(crate::wire!("compared"))
            .field(crate::wire!("shown"), &self.shown)
            .finish_non_exhaustive()
    }
}

/// The number of `character` as Unicode writes it.
fn code_point(character: char) -> String {
    let number = u32::from(character);
    let digits = format!("{number:0width$X}", width = UNICODE_ESCAPE_DIGITS);
    tr!("U+{digits}", digits = digits)
}

/// `character` as it can be seen.
fn visible(character: char, out: &mut String) {
    if character != '\n' && must_escape(character) {
        out.push('⟨');
        out.push_str(&code_point(character));
        out.push('⟩');
    } else {
        out.push(character);
    }
}

/// `character` in words: itself where it can be seen, and its number.
fn named(character: Option<char>) -> String {
    let Some(character) = character else {
        return tr!("the end");
    };
    let number = code_point(character);
    match character {
        '\n' => tr!("a line break ({number})", number = number),
        ' ' => tr!("a space ({number})", number = number),
        '\t' => tr!("a tab ({number})", number = number),
        it if it.is_alphanumeric() || it.is_ascii_graphic() => {
            tr!(
                "“{character}” ({number})",
                character = it.to_string(),
                number = number
            )
        }
        _ => number,
    }
}

/// `ranges` in order, with those that meet put together.
fn joined(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_by_key(|range| range.start);
    let mut all: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        match all.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => all.push(range),
        }
    }
    all
}

/// Where the character `at` of one text is in the other, by the places where they differ.
fn across(places: &[Place], at: usize, forward: bool) -> usize {
    let mut moved = at;
    for place in places {
        let (from, to) = if forward {
            (&place.a, &place.b)
        } else {
            (&place.b, &place.a)
        };
        if at < from.start {
            break;
        }
        moved = if at < from.end {
            to.start
        } else {
            to.end.saturating_add(at.saturating_sub(from.end))
        };
    }
    moved
}

impl Compared {
    /// `versions` of one value, each none where there is no such value.
    #[must_use]
    pub fn new(versions: &[Option<&Value>], this: &DatabaseName) -> Self {
        let versions = versions.iter().map(|value| {
            value.map(|value| Written {
                text: written(value, this).chars().collect(),
                kind: type_name(value.kind()),
                plain: matches!(
                    value.kind(),
                    Kind::Null
                        | Kind::Boolean
                        | Kind::Integer
                        | Kind::Double
                        | Kind::Timestamp
                        | Kind::Bytes
                        | Kind::GeoPoint
                ),
            })
        });
        let versions: Vec<_> = versions.collect();
        let mut compared = Self {
            versions,
            pairs: Vec::new(),
            places: Vec::new(),
            around: (COMPARED_BEFORE, COMPARED_AFTER),
            shown: Vec::new(),
        };
        if compared.is_long() {
            for (a, b) in compared.two() {
                if let (Some(in_a), Some(in_b)) = (compared.written(a), compared.written(b)) {
                    let places = places(&in_a.text, &in_b.text);
                    compared.pairs.push(Pair { a, b, places });
                }
            }
            // Any two that differ look different: the first place of each two is shown.
            let first = compared.pairs.iter().filter_map(|pair| {
                let place = pair.places.first()?;
                Some(compared.everywhere(pair, place.a.start, place.b.start))
            });
            compared.places = first.collect();
        }
        if compared.places.is_empty() {
            // Nothing to compare it with, or nothing that differs: it is shown from its start.
            compared.places.push(vec![0; compared.versions.len()]);
        }
        compared.cut();
        compared
    }

    fn written(&self, which: usize) -> Option<&Written> {
        self.versions.get(which)?.as_ref()
    }

    /// Whether one of them is too long to be shown whole at once.
    fn is_long(&self) -> bool {
        let mut there = self.versions.iter().flatten();
        there.any(|it| it.text.len() > COMPARED_WHOLE)
    }

    /// Each two of the versions, the last two first: of three these are the ones to choose from.
    fn two(&self) -> Vec<(usize, usize)> {
        let count = self.versions.len();
        let two = (0..count)
            .rev()
            .flat_map(|b| (0..b).rev().map(move |a| (a, b)));
        two.filter(|(a, b)| self.written(*a).is_some() && self.written(*b).is_some())
            .collect()
    }

    /// The place that begins at `in_a` and `in_b` of the two versions of `pair`, in every
    /// version.
    fn everywhere(&self, pair: &Pair, in_a: usize, in_b: usize) -> Vec<usize> {
        let of = |which: usize| {
            if which == pair.a {
                return in_a;
            }
            if which == pair.b {
                return in_b;
            }
            let other = |it: &&Pair| (it.a, it.b) == (pair.a.min(which), pair.a.max(which));
            self.pairs
                .iter()
                .find(other)
                .map_or(in_a, |it| across(&it.places, in_a, it.a == pair.a))
        };
        (0..self.versions.len()).map(of).collect()
    }

    /// The characters that are shown of the version at `which`.
    fn ranges(&self, which: usize) -> Vec<Range<usize>> {
        let length = self.written(which).map_or(0, |it| it.text.len());
        if length <= COMPARED_WHOLE {
            return std::iter::once(0..length).collect();
        }
        let places = self.places.iter().filter_map(|place| place.get(which));
        let ranges = places.map(|at| {
            let start = at.saturating_sub(self.around.0).min(length);
            start..at.saturating_add(self.around.1).min(length)
        });
        joined(ranges.collect())
    }

    fn cut(&mut self) {
        let shown = (0..self.versions.len()).map(|which| {
            let it = self.written(which)?;
            let mut end = 0;
            let mut parts = Vec::new();
            for range in self.ranges(which) {
                let mut text = String::new();
                for character in it.text.get(range.clone()).unwrap_or_default() {
                    visible(*character, &mut text);
                }
                parts.push((range.start.saturating_sub(end), text));
                end = range.end;
            }
            Some(Excerpt {
                parts,
                after: it.text.len().saturating_sub(end),
                kind: it.kind.clone(),
                empty: it.text.is_empty(),
            })
        });
        self.shown = shown.collect();
    }

    /// The places where two versions differ and that are not shown whole: each with what is not
    /// shown of it in the two, and the pair it is of.
    fn unseen(&self) -> Vec<(&Pair, usize, usize)> {
        let ranges: Vec<_> = (0..self.versions.len()).map(|it| self.ranges(it)).collect();
        // The first character of `place` that is not shown, or where it begins when all is.
        let left = |which: usize, place: &Range<usize>| {
            let ranges = ranges.get(which).map(Vec::as_slice).unwrap_or_default();
            let around = ranges.iter().find(|it| {
                it.start <= place.start
                    && (place.start < it.end || place.is_empty() && place.start <= it.end)
            });
            match around {
                Some(around) if place.end <= around.end => (place.start, false),
                Some(around) => (around.end, true),
                None => (place.start, true),
            }
        };
        let mut unseen = Vec::new();
        for pair in &self.pairs {
            for place in &pair.places {
                let (a, b) = (left(pair.a, &place.a), left(pair.b, &place.b));
                if a.1 || b.1 {
                    unseen.push((pair, a.0, b.0));
                }
            }
        }
        unseen
    }

    /// Whether the versions differ outside of what is shown too.
    #[must_use]
    pub fn differs_further(&self) -> bool {
        !self.unseen().is_empty()
    }

    /// How many places those are; none when they cannot be counted: while a part of one is shown,
    /// as it is of the one place for all where the comparison gave up telling them apart, and
    /// among three versions, in which one place can be another for each two.
    fn further(&self) -> Option<usize> {
        let [pair] = self.pairs.as_slice() else {
            return None;
        };
        let unseen = self.unseen();
        let mut whole = unseen.iter().map(|(_, a, b)| {
            let mut places = pair.places.iter();
            places.any(|place| (place.a.start, place.b.start) == (*a, *b))
        });
        whole.all(|whole| whole).then_some(unseen.len())
    }

    /// What is shown of the version at `which`.
    #[must_use]
    pub fn version(&self, which: usize) -> Option<&Excerpt> {
        self.shown.get(which)?.as_ref()
    }

    /// Whether there is more to show before, and after, what is shown.
    #[must_use]
    pub fn has_more(&self) -> (bool, bool) {
        let mut shown = self.shown.iter().flatten();
        let before = shown.clone().any(|it| it.left_before(0).is_some());
        let after = shown.any(|it| it.after > 0 || it.parts.iter().skip(1).any(|it| it.0 > 0));
        (before, after)
    }

    /// Shows more of every version: each time twice as much before or after each place, or the
    /// next place that differs.
    pub fn show_more(&mut self, more: More) {
        let side = match more {
            More::Place => {
                let unseen = self.unseen().into_iter();
                let unseen = unseen.map(|(pair, a, b)| self.everywhere(pair, a, b));
                let next = unseen.min();
                self.places.extend(next);
                self.cut();
                return;
            }
            More::Before => &mut self.around.0,
            More::After => &mut self.around.1,
        };
        *side = side.saturating_add(*side).max(COMPARED_AFTER);
        self.cut();
    }

    /// Where the versions differ and in what, when that cannot be seen at a glance. `names` are
    /// what the versions are called.
    #[must_use]
    pub fn note(&self, names: &[&str]) -> Option<String> {
        let two = self.two();
        let several = two.len() > 1;
        let notes = two.into_iter().filter_map(|(a, b)| {
            let of = |which: usize| Some((*names.get(which)?, self.written(which)?));
            Self::note_of(of(a)?, of(b)?, several)
        });
        let mut notes: Vec<String> = notes.collect();
        match self.further() {
            _ if !self.differs_further() => {}
            Some(count) => notes.push(tr!(
                one: "They differ in {count} further place that is not shown.",
                other: "They differ in {count} further places that are not shown.",
                count = count
            )),
            None => notes.push(tr!("They differ in more places that are not shown.")),
        }
        (!notes.is_empty()).then(|| notes.join(" "))
    }

    /// The note about two versions. `several` says that there are others beside them, so that it
    /// says which two it is about, and that they are equal when they are.
    fn note_of(a: (&str, &Written), b: (&str, &Written), several: bool) -> Option<String> {
        let ((name_a, in_a), (name_b, in_b)) = (a, b);
        if in_a.text == in_b.text {
            if in_a.kind == in_b.kind {
                return several.then(|| {
                    tr!(
                        "{first} and {second} are equal.",
                        first = name_a,
                        second = name_b
                    )
                });
            }
            let kinds = [a, b].map(|(name, it)| {
                tr!(
                    "{version}: {what}.",
                    version = name,
                    what = it.kind.as_str()
                )
            });
            let kinds = kinds.join(" ");
            return Some(if several {
                tr!(
                    "{first} and {second} are written alike, and are of different types. {versions}",
                    first = name_a,
                    second = name_b,
                    versions = kinds
                )
            } else {
                tr!(
                    "They are written alike, and are of different types. {versions}",
                    versions = kinds
                )
            });
        }
        let at = common(&in_a.text, &in_b.text);
        let characters = [in_a, in_b].map(|it| it.text.get(at).copied());
        let mut each = characters.iter();
        let plain =
            (in_a.plain && in_b.plain) || each.all(|it| it.is_some_and(|it| it.is_ascii_graphic()));
        let cut = in_a.text.len().max(in_b.text.len()) > COMPARED_WHOLE;
        if plain && !cut {
            return None;
        }
        let versions = [name_a, name_b].into_iter().zip(characters);
        let versions = versions.map(|(name, character)| {
            tr!(
                "{version}: {what}.",
                version = name,
                what = named(character)
            )
        });
        let versions = versions.collect::<Vec<_>>().join(" ");
        let place = at.saturating_add(1).to_string();
        Some(if several {
            tr!(
                "{first} and {second} first differ at character {place}. {versions}",
                first = name_a,
                second = name_b,
                place = place,
                versions = versions
            )
        } else {
            tr!(
                "The first difference is at character {place}. {versions}",
                place = place,
                versions = versions
            )
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failed unwrap is the report")]

    use firecraft_model::firestore::{
        DatabaseName, DocumentPath, GeoPoint, Reference, Timestamp, Value,
    };
    use firecraft_testkit::covers;

    use super::{Compared, Excerpt, More};

    const NAMES: [&str; 2] = ["Old", "New"];

    fn compared(a: &Value, b: &Value) -> Compared {
        let this = DatabaseName::new("demo-project", "(default)").unwrap();
        Compared::new(&[Some(a), Some(b)], &this)
    }

    /// What is shown of one part.
    fn only(excerpt: &Excerpt) -> &str {
        assert_eq!(excerpt.parts.len(), 1);
        &excerpt.parts[0].1
    }

    fn text(text: &str) -> Value {
        Value::String(text.into())
    }

    /// What is shown and said of both, which must differ.
    fn both(a: &Value, b: &Value) -> (Excerpt, Excerpt, String) {
        let compared = compared(a, b);
        let of = |which| compared.version(which).unwrap().clone();
        let note = compared.note(&NAMES).unwrap_or_default();
        let (a, b) = (of(0), of(1));
        assert!(a != b || !note.is_empty(), "nothing tells them apart");
        (a, b, note)
    }

    #[test]
    fn shows_the_place_of_the_first_difference_and_says_what_is_left_out() {
        covers!("UX-114", "FS-086", "SEC-052");
        let long = "x".repeat(700);
        let (old, new, note) = both(&text(&format!("{long}a")), &text(&format!("{long}b")));
        assert!(only(&old).ends_with('a') && only(&new).ends_with('b'));
        assert_eq!(old.parts[0].0, 600);
        assert_eq!(old.left_after(), None);
        assert!(old.left_before(0).unwrap().starts_with("600 characters"));
        assert!(note.contains("character 701"), "{note}");
        // Both ends of a long text are left out around a change in the middle.
        let around = |middle: &str| text(&format!("{long}{middle}{long}"));
        let (old, new, _) = both(&around("a"), &around("bc"));
        assert_eq!((old.parts[0].0, old.after), (600, 401));
        assert_eq!((new.parts[0].0, new.after), (600, 402));
    }

    #[test]
    fn shows_all_of_it_when_it_is_asked_for() {
        covers!("UX-114");
        let long = "x".repeat(5_000);
        let around = |middle: &str| text(&format!("{long}{middle}{long}"));
        let mut compared = compared(&around("a"), &around("b"));
        for more in [More::Before, More::After] {
            for _ in 0..9 {
                compared.show_more(more);
            }
        }
        assert_eq!(compared.has_more(), (false, false));
        assert_eq!(only(compared.version(0).unwrap()), format!("{long}a{long}"));
    }

    #[test]
    fn names_what_cannot_be_seen() {
        covers!("UX-114", "SEC-128");
        for (a, b, said) in [
            ("ab", "a\u{200b}b", "U+200B"),
            ("a", "a ", "a space (U+0020)"),
            ("a", "a\n", "a line break (U+000A)"),
            ("a b", "a\u{a0}b", "U+00A0"),
            ("a", "\u{430}", "“\u{430}” (U+0430)"),
            ("\u{e9}", "e\u{301}", "U+00E9"),
            ("a", "a\u{202e}", "U+202E"),
        ] {
            let (_, new, note) = both(&text(a), &text(b));
            assert!(note.contains(said), "{said}: {note}");
            assert!(!only(&new).contains(['\u{200b}', '\u{202e}']));
        }
        // What is written as a hidden character is shown is not one.
        let (old, new, note) = both(&text("⟨U+200B⟩"), &text("\u{200b}"));
        assert_eq!(old.parts, new.parts);
        assert!(
            note.contains("U+27E8") && note.contains("New: U+200B"),
            "{note}"
        );
        let (_, new, note) = both(&text("a"), &text(""));
        assert!(new.empty && note.contains("the end"));
    }

    #[test]
    fn tells_types_and_numbers_apart() {
        covers!("UX-114", "FS-082");
        let (old, new, note) = both(&text("1"), &Value::Integer(1));
        assert_eq!(old.parts, new.parts);
        assert_ne!(old.kind, new.kind);
        assert!(note.contains("different types"));
        let _ = both(&Value::Integer(1), &Value::Double(1.0));
        let _ = both(&Value::Double(0.0), &Value::Double(-0.0));
        let _ = both(&text("null"), &Value::Null);
        let one = |value| Value::Array(vec![value]);
        let _ = both(&one(Value::Integer(1)), &one(Value::Double(1.0)));
        let _ = both(&one(text("a")), &one(text("a\u{200b}")));
        let at = |text: &str| Value::Timestamp(Timestamp::parse_rfc3339(text).unwrap());
        let (old, new, _) = both(
            &at("2026-05-04T03:02:01.123456Z"),
            &at("2026-05-04T03:02:01.123457Z"),
        );
        assert_ne!(old.parts, new.parts);
    }

    #[test]
    fn writes_a_value_that_holds_no_other_in_one_line_with_its_type() {
        covers!("UX-114", "FS-082");
        let this = DatabaseName::new("demo-project", "(default)").unwrap();
        let time = Timestamp::parse_rfc3339("2026-05-04T03:02:01.123456Z").unwrap();
        let point = |latitude, longitude| {
            Value::GeoPoint(GeoPoint {
                latitude,
                longitude,
            })
        };
        let reference = |database: &str| {
            Value::Reference(Reference {
                database: DatabaseName::new("demo-project", database).unwrap(),
                path: DocumentPath::parse("users/ada").unwrap(),
            })
        };
        for (value, shown, kind) in [
            (Value::Integer(36), "36", "Integer"),
            (Value::Integer(i64::MAX), "9223372036854775807", "Integer"),
            (Value::Double(36.0), "36.0", "Double"),
            (Value::Double(0.1), "0.1", "Double"),
            (Value::Double(1e21), "1e+21", "Double"),
            (Value::Double(-0.0), "-0.0", "Double"),
            (Value::Double(f64::NAN), "NaN", "Double"),
            (Value::Double(f64::NEG_INFINITY), "-Infinity", "Double"),
            (Value::Null, "null", "Null"),
            (Value::Boolean(true), "true", "Boolean"),
            (
                Value::Timestamp(time),
                "2026-05-04T03:02:01.123456Z",
                "Timestamp",
            ),
            (Value::Bytes(vec![1, 2, 255]), "AQL/", "Bytes"),
            (reference("(default)"), "users/ada", "Reference"),
            (reference("other"), "other/users/ada", "Reference"),
            (point(1.0, -0.0), "1.0, -0.0", "Geopoint"),
        ] {
            let compared = Compared::new(&[Some(&value)], &this);
            let version = compared.version(0).unwrap();
            assert_eq!((only(version), &*version.kind), (shown, kind));
        }
        // What is inside of another value is written as JSON, which has no place for a type.
        let list = Value::Array(vec![Value::Double(36.0)]);
        let compared = Compared::new(&[Some(&list)], &this);
        assert!(only(compared.version(0).unwrap()).contains("$double"));
        // The types are what differs, and nothing is hidden.
        let (.., note) = both(&Value::Integer(36), &Value::Double(36.0));
        assert_eq!(note, "");
        let (.., note) = both(&text("36.0"), &Value::Double(36.0));
        assert!(note.contains("different types"), "{note}");
    }

    #[test]
    fn shows_one_version_from_its_start_and_no_data_in_its_debug_form() {
        covers!("UX-114", "SEC-091");
        let this = DatabaseName::new("demo-project", "(default)").unwrap();
        let long = text(&format!("start{}", "x".repeat(900)));
        let compared = Compared::new(&[None, Some(&long)], &this);
        assert!(compared.version(0).is_none());
        assert!(only(compared.version(1).unwrap()).starts_with("start"));
        assert_eq!(compared.note(&NAMES), None);
        assert!(!format!("{compared:?}").contains("start"));
    }

    /// Three versions, and what is said of them.
    fn three(versions: [&str; 3]) -> (Compared, String) {
        let this = DatabaseName::new("demo-project", "(default)").unwrap();
        let versions = versions.map(text);
        let compared = Compared::new(&versions.each_ref().map(Some), &this);
        let note = compared.note(&["As it was read", "Yours", "Now"]).unwrap();
        (compared, note)
    }

    #[test]
    fn of_three_versions_any_two_that_differ_look_different() {
        covers!("UX-114", "SEC-052");
        let long = "x".repeat(700);
        let of = |start: &str, end: &str| format!("{start}{long}{end}");
        let shown = |compared: &Compared, which: usize| -> Vec<String> {
            let parts = &compared.version(which).unwrap().parts;
            parts.iter().map(|(_, text)| text.clone()).collect()
        };
        // Yours and Now differ only far behind the place where both differ from what was read.
        let (compared, note) = three([&of("a", "0"), &of("b", "1"), &of("b", "2")]);
        let all = [0, 1, 2].map(|which| shown(&compared, which));
        assert!(all[1] != all[2] && all[0] != all[1] && all[0] != all[2]);
        assert!(all[1][1].ends_with("x1") && all[2][1].ends_with("x2"));
        assert!(
            note.contains("Yours and Now first differ at character 702. Yours: “1”"),
            "{note}"
        );
        assert!(note.contains("As it was read and Yours first differ at character 1."));
        assert!(!compared.differs_further());
        // What was read and yours differ at the start only, and yours and now at the end only.
        let (compared, _) = three([&of("a", "1"), &of("b", "1"), &of("b", "2")]);
        let all = [0, 1, 2].map(|which| shown(&compared, which));
        assert!(all[1] != all[2] && all[0] != all[1] && all[0] != all[2]);
        // Two that are equal are said to be.
        let (compared, note) = three([&of("a", "0"), &of("b", "1"), &of("b", "1")]);
        assert_eq!(shown(&compared, 1), shown(&compared, 2));
        assert!(note.contains("Yours and Now are equal."), "{note}");
        let (_, note) = three(["read", "same", "same"]);
        assert_eq!(note, "Yours and Now are equal.");
        // What was put in before the place is not taken for the place itself.
        let (compared, _) = three([&of("", "0"), &of("much more ", "1"), &of("", "2")]);
        let ends = [0, 1, 2].map(|which| shown(&compared, which).pop().unwrap());
        assert!(ends[0].ends_with("x0") && ends[1].ends_with("x1") && ends[2].ends_with("x2"));
    }

    #[test]
    fn says_no_number_of_places_that_were_not_counted() {
        covers!("UX-114");
        let this = DatabaseName::new("demo-project", "(default)").unwrap();
        let gap = "equal characters ".repeat(2);
        let of = |mark: &str, count: usize| text(&format!("{gap}{mark}").repeat(count));
        let counted = compared(&of("abc", 60), &of("xyz", 60));
        let note = counted.note(&NAMES).unwrap();
        // Sixty of three edits for each side are more than are looked for, twenty are not.
        assert!(note.contains("in more places that are not shown"), "{note}");
        assert!(!note.contains("further place"), "{note}");
        let counted = compared(&of("abc", 20), &of("xyz", 20));
        let note = counted.note(&NAMES).unwrap();
        let shown = counted.version(0).unwrap().parts[0]
            .1
            .matches("abc")
            .count();
        let said = format!("in {} further places", 20_usize.saturating_sub(shown));
        assert!(note.contains(&said), "{said}: {note}");
        // Of three versions one place can be another for each two.
        let three = [of("abc", 20), of("xyz", 20), of("uvw", 20)];
        let three = Compared::new(&three.each_ref().map(Some), &this);
        let note = three.note(&["One", "Two", "Three"]).unwrap();
        assert!(note.contains("in more places that are not shown"), "{note}");
    }

    #[test]
    fn says_how_many_places_more_differ_and_leads_to_them() {
        covers!("UX-114", "SEC-052");
        let numbers = |changed: &[i64]| {
            let all = (1_000..1_200).map(|number| {
                let changed = changed.contains(&number);
                Value::Integer(if changed { 9_999 } else { number })
            });
            Value::Array(all.collect())
        };
        let mut compared = compared(&numbers(&[]), &numbers(&[1_000, 1_100, 1_199]));
        let note = compared.note(&NAMES).unwrap();
        assert!(
            note.contains("differ in 2 further places that are not shown"),
            "{note}"
        );
        let shows = |compared: &Compared, number: &str| {
            let parts = &compared.version(0).unwrap().parts;
            parts.iter().any(|(_, text)| text.contains(number))
        };
        assert!(shows(&compared, "1000") && !shows(&compared, "1100"));
        compared.show_more(More::Place);
        assert!(shows(&compared, "1100") && !shows(&compared, "1199"));
        assert!(compared.note(&NAMES).unwrap().contains("1 further place"));
        compared.show_more(More::Place);
        assert!(shows(&compared, "1199"));
        assert!(!compared.differs_further());
        assert!(!compared.note(&NAMES).unwrap().contains("further"));
        let said = compared.version(1).unwrap().said();
        assert!(
            said.contains("characters between these are not shown"),
            "{said}"
        );
        // A place that is longer than what is shown at once is not taken for shown.
        let (a, b) = ("a".repeat(5_000), "b".repeat(5_000));
        let mut long = super::Compared::new(
            &[Some(&text(&a)), Some(&text(&b))],
            &DatabaseName::new("demo-project", "(default)").unwrap(),
        );
        assert!(long.differs_further());
        assert!(long.note(&NAMES).unwrap().contains("in more places"));
        for _ in 0..20 {
            long.show_more(More::Place);
        }
        assert!(!long.differs_further());
        assert_eq!(only(long.version(1).unwrap()), b);
    }
}
