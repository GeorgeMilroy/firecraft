//! Versions of one value side by side (UX-114, FS-084): each is shown around the first place
//! where they differ, with what is left out said in words and more of it on request, so that two
//! texts never look equal while the values are not.
//!
//! What cannot be told apart by looking is named: a character that is hidden, a space, a line
//! break, a letter of another script, the end of the text, and the type.

use firecraft_i18n::tr;
use firecraft_model::firestore::{DatabaseName, Value};
use firecraft_model::must_escape;

use super::glyphs::type_name;
use super::json::value_text;

/// How many characters a text can have and still be shown whole.
const WHOLE: usize = 600;
/// How much is shown before and after the first difference in a longer one.
const BEFORE: usize = 100;
const AFTER: usize = 300;

/// What is shown of one version.
#[derive(Clone, PartialEq, Eq)]
pub struct Excerpt {
    /// With every hidden character but the line break written as its number.
    pub text: String,
    /// How many characters before and after are left out.
    pub before: usize,
    pub after: usize,
    pub kind: String,
    /// The value is a text without a character.
    pub empty: bool,
}

/// Its length, never its text (SEC-091).
impl std::fmt::Debug for Excerpt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct(crate::wire!("excerpt"))
            .field(crate::wire!("before"), &self.before)
            .field(crate::wire!("after"), &self.after)
            .finish_non_exhaustive()
    }
}

impl Excerpt {
    /// What is left out before it, in words.
    #[must_use]
    pub fn left_before(&self) -> Option<String> {
        (self.before > 0).then(|| {
            tr!(
                one: "{count} character before this is not shown",
                other: "{count} characters before this are not shown",
                count = self.before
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
        let text = if self.empty {
            tr!("an empty text")
        } else {
            self.text.clone()
        };
        let text = tr!("{value}, {kind}", value = text, kind = self.kind.as_str());
        let parts = [self.left_before(), Some(text), self.left_after()];
        parts.into_iter().flatten().collect::<Vec<_>>().join(". ")
    }
}

/// A value as it is written: a text as it is, any other as Typed JSON, which keeps −0 from 0 and
/// a whole double from an integer.
struct Written {
    text: String,
    length: usize,
    kind: String,
    empty: bool,
}

/// See the module documentation.
pub struct Compared {
    versions: Vec<Option<Written>>,
    /// The first place where they differ, in characters; the end of all when they do not.
    at: usize,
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

/// `character` as it can be seen.
fn visible(character: char, out: &mut String) {
    if character != '\n' && must_escape(character) {
        out.push_str(&format!("⟨U+{:04X}⟩", u32::from(character)));
    } else {
        out.push(character);
    }
}

/// `character` in words: itself where it can be seen, and its number.
fn named(character: Option<char>) -> String {
    let Some(character) = character else {
        return tr!("the end");
    };
    let number = format!("U+{:04X}", u32::from(character));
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

impl Compared {
    /// `versions` of one value, each none where there is no such value.
    #[must_use]
    pub fn new(versions: &[Option<&Value>], this: &DatabaseName) -> Self {
        let versions = versions.iter().map(|value| {
            value.map(|value| {
                let text = match value {
                    Value::String(text) => text.clone(),
                    other => value_text(other, this),
                };
                Written {
                    length: text.chars().count(),
                    kind: type_name(value.kind()),
                    empty: text.is_empty(),
                    text,
                }
            })
        });
        let versions: Vec<_> = versions.collect();
        let mut there = versions.iter().flatten();
        let first = there.next();
        let common = |a: &str, b: &str| {
            let both = a.chars().zip(b.chars());
            both.take_while(|(a, b)| a == b).count()
        };
        let at = first.map_or(0, |first| {
            there
                .filter(|other| other.text != first.text)
                .map(|other| common(&first.text, &other.text))
                .min()
                // Nothing to compare it with, or nothing that differs: it is shown from its start.
                .unwrap_or(0)
        });
        let mut compared = Self {
            versions,
            at,
            around: (BEFORE, AFTER),
            shown: Vec::new(),
        };
        compared.cut();
        compared
    }

    fn cut(&mut self) {
        let start = self.at.saturating_sub(self.around.0);
        let end = self.at.saturating_add(self.around.1);
        let shown = self.versions.iter().map(|version| {
            version.as_ref().map(|it| {
                let (start, end) = if it.length <= WHOLE {
                    (0, it.length)
                } else {
                    (start.min(it.length), end.min(it.length))
                };
                let mut text = String::new();
                let part = it.text.chars().skip(start);
                for character in part.take(end.saturating_sub(start)) {
                    visible(character, &mut text);
                }
                Excerpt {
                    text,
                    before: start,
                    after: it.length.saturating_sub(end),
                    kind: it.kind.clone(),
                    empty: it.empty,
                }
            })
        });
        self.shown = shown.collect();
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
        let before = shown.clone().any(|it| it.before > 0);
        (before, shown.any(|it| it.after > 0))
    }

    /// Shows more of every version, `before` what is shown or after it: each time twice as much.
    pub fn show_more(&mut self, before: bool) {
        let side = if before {
            &mut self.around.0
        } else {
            &mut self.around.1
        };
        *side = side.saturating_mul(2).max(AFTER);
        self.cut();
    }

    /// Where the versions differ and in what, when that cannot be seen at a glance. `names` are
    /// what the versions are called.
    #[must_use]
    pub fn note(&self, names: &[&str]) -> Option<String> {
        let there: Vec<(&str, &Written)> = names
            .iter()
            .zip(&self.versions)
            .filter_map(|(name, version)| Some((*name, version.as_ref()?)))
            .collect();
        let (_, first) = there.first().filter(|_| there.len() > 1)?;
        if there.iter().all(|(_, it)| it.text == first.text) {
            if there.iter().all(|(_, it)| it.kind == first.kind) {
                return None;
            }
            let kinds = there
                .iter()
                .map(|(name, it)| tr!("{version}: {what}.", version = *name, what = it.kind));
            let kinds: Vec<String> = kinds.collect();
            return Some(tr!(
                "They are written alike, and are of different types. {versions}",
                versions = kinds.join(" ")
            ));
        }
        let characters: Vec<Option<char>> = there
            .iter()
            .map(|(_, it)| it.text.chars().nth(self.at))
            .collect();
        let plain = characters
            .iter()
            .all(|it| it.is_some_and(|it| it.is_ascii_graphic()));
        let cut = there.iter().any(|(_, it)| it.length > WHOLE);
        if plain && !cut {
            return None;
        }
        let versions = there.iter().zip(characters).map(|((name, _), character)| {
            tr!(
                "{version}: {what}.",
                version = *name,
                what = named(character)
            )
        });
        let versions: Vec<String> = versions.collect();
        Some(tr!(
            "The first difference is at character {place}. {versions}",
            place = self.at.saturating_add(1).to_string(),
            versions = versions.join(" ")
        ))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failed unwrap is the report")]

    use firecraft_model::firestore::{DatabaseName, Timestamp, Value};
    use firecraft_testkit::covers;

    use super::{Compared, Excerpt};

    const NAMES: [&str; 2] = ["Old", "New"];

    fn compared(a: &Value, b: &Value) -> Compared {
        let this = DatabaseName::new("demo-project", "(default)").unwrap();
        Compared::new(&[Some(a), Some(b)], &this)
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
        covers!("FS-086", "FS-084", "SEC-052");
        let long = "x".repeat(700);
        let (old, new, note) = both(&text(&format!("{long}a")), &text(&format!("{long}b")));
        assert!(old.text.ends_with('a') && new.text.ends_with('b'));
        assert_eq!(old.before, 600);
        assert_eq!(old.left_after(), None);
        assert!(old.left_before().unwrap().starts_with("600 characters"));
        assert!(note.contains("character 701"), "{note}");
        // Both ends of a long text are left out around a change in the middle.
        let around = |middle: &str| text(&format!("{long}{middle}{long}"));
        let (old, new, _) = both(&around("a"), &around("bc"));
        assert_eq!((old.before, old.after), (600, 401));
        assert_eq!((new.before, new.after), (600, 402));
    }

    #[test]
    fn shows_all_of_it_when_it_is_asked_for() {
        covers!("FS-086");
        let long = "x".repeat(5_000);
        let around = |middle: &str| text(&format!("{long}{middle}{long}"));
        let mut compared = compared(&around("a"), &around("b"));
        for before in [true, false] {
            for _ in 0..9 {
                compared.show_more(before);
            }
        }
        assert_eq!(compared.has_more(), (false, false));
        assert_eq!(compared.version(0).unwrap().text, format!("{long}a{long}"));
    }

    #[test]
    fn names_what_cannot_be_seen() {
        covers!("FS-086", "SEC-128");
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
            assert!(!new.text.contains(['\u{200b}', '\u{202e}']));
        }
        // What is written as a hidden character is shown is not one.
        let (old, new, note) = both(&text("⟨U+200B⟩"), &text("\u{200b}"));
        assert_eq!(old.text, new.text);
        assert!(
            note.contains("U+27E8") && note.contains("New: U+200B"),
            "{note}"
        );
        let (_, new, note) = both(&text("a"), &text(""));
        assert!(new.empty && note.contains("the end"));
    }

    #[test]
    fn tells_types_and_numbers_apart() {
        covers!("FS-086", "FS-082");
        let (old, new, note) = both(&text("1"), &Value::Integer(1));
        assert_eq!(old.text, new.text);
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
        assert_ne!(old.text, new.text);
    }

    #[test]
    fn shows_one_version_from_its_start_and_no_data_in_its_debug_form() {
        covers!("FS-086", "SEC-091");
        let this = DatabaseName::new("demo-project", "(default)").unwrap();
        let long = text(&format!("start{}", "x".repeat(900)));
        let compared = Compared::new(&[None, Some(&long)], &this);
        assert!(compared.version(0).is_none());
        assert!(compared.version(1).unwrap().text.starts_with("start"));
        assert_eq!(compared.note(&NAMES), None);
        assert!(!format!("{compared:?}").contains("start"));
    }
}
