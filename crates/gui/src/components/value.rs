//! How data values are set: in the monospace face and the color of their type. The type is always
//! said in words beside them, so the color is never the only sign of it (UX-080).

use std::ops::Range;

use gpui::{HighlightStyle, Rgba, StyledText};

use crate::text::{Led, cleaned_lines};
use crate::theme::{Colors, Theme};

/// The type of a value, as far as its color goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    Text,
    Number,
    Truth,
    Time,
    Reference,
    /// `null`, which is set in italics too.
    Null,
}

impl Value {
    #[must_use]
    pub const fn ink(self, colors: &Colors) -> Rgba {
        match self {
            Self::Text => colors.data.string,
            Self::Number => colors.data.number,
            Self::Truth => colors.data.boolean,
            Self::Time => colors.data.time,
            Self::Reference => colors.data.reference,
            Self::Null => colors.text_muted,
        }
    }
}

/// JSON with its values in the colors of their types. Text that is not JSON is drawn too.
pub(crate) fn json(text: &str, theme: &Theme) -> StyledText {
    let (drawn, values) = placed(text);
    let marks: Vec<_> = values
        .into_iter()
        .map(|(range, value)| {
            let style = HighlightStyle {
                color: Some(value.ink(&theme.colors).into()),
                ..HighlightStyle::default()
            };
            (range, style)
        })
        .collect();
    StyledText::new(drawn.text).with_highlights(marks)
}

/// A JSON text as it is drawn, and where its values are in that.
fn placed(text: &str) -> (Led, Vec<(Range<usize>, Value)>) {
    let shown = cleaned_lines(text);
    let drawn = Led::new(&shown);
    let values = values(&shown).into_iter();
    let values = values.map(|(range, value)| (drawn.range(&range), value));
    let values = values.collect();
    (drawn, values)
}

/// Where the values of a JSON text are. The names of an object's fields are not among them.
fn values(text: &str) -> Vec<(Range<usize>, Value)> {
    let mut found = Vec::new();
    let mut letters = text.char_indices().peekable();
    while let Some((from, first)) = letters.next() {
        let mut to = from.saturating_add(first.len_utf8());
        if first == '"' {
            let mut escaped = false;
            for (at, letter) in letters.by_ref() {
                to = at.saturating_add(letter.len_utf8());
                if letter == '"' && !escaped {
                    break;
                }
                escaped = letter == '\\' && !escaped;
            }
            let named = text
                .get(to..)
                .is_some_and(|rest| rest.trim_start().starts_with(':'));
            if !named {
                found.push((from..to, Value::Text));
            }
        } else if first.is_ascii_alphanumeric() || first == '-' {
            while let Some((at, letter)) = letters.next_if(|(_, next)| {
                next.is_ascii_alphanumeric() || matches!(next, '.' | '+' | '-')
            }) {
                to = at.saturating_add(letter.len_utf8());
            }
            let value = match text.get(from..to) {
                Some("true" | "false") => Value::Truth,
                Some("null") => Value::Null,
                Some(word) if word.parse::<f64>().is_ok() => Value::Number,
                _ => continue,
            };
            found.push((from..to, value));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::{Value, placed, values};
    use firecraft_testkit::covers;

    #[test]
    fn the_values_of_json_are_found_and_its_names_are_not() {
        covers!(UI: "UX-111");
        let text = r#"{"a \" b": -1.5e3, "é": ["x: y", true], "n": null}"#;
        let found: Vec<_> = values(text)
            .into_iter()
            .map(|(range, value)| (text.get(range).unwrap_or_default(), value))
            .collect();
        assert_eq!(
            found,
            [
                ("-1.5e3", Value::Number),
                ("\"x: y\"", Value::Text),
                ("true", Value::Truth),
                ("null", Value::Null),
            ]
        );
    }

    /// What leads a line with letters from the right is drawn too, and no value loses its place to it
    /// (SEC-128).
    #[test]
    fn the_values_of_json_from_the_right_are_colored_where_they_are_drawn() {
        covers!(UI: "UX-111", "SEC-128");
        let text = "{\n  \"שם\": \"אבג דה\",\n  \"n\": 12,\n  \"ב\": [true, \"مرحبا\", null]\n}";
        let (drawn, found) = placed(text);
        let leads = drawn.text.matches('\u{200e}').count();
        assert_eq!(leads, 2, "both lines are led");
        let found: Vec<_> = found
            .into_iter()
            .map(|(range, value)| (drawn.text.get(range).unwrap(), value))
            .collect();
        assert_eq!(
            found,
            [
                ("\"אבג דה\"", Value::Text),
                ("12", Value::Number),
                ("true", Value::Truth),
                ("\"مرحبا\"", Value::Text),
                ("null", Value::Null),
            ]
        );
    }

    #[test]
    fn a_text_that_ends_early_or_is_no_json_is_no_fault() {
        covers!("ARC-004");
        assert_eq!(values("\"cut…"), [(0..7, Value::Text)]);
        assert_eq!(values("plain words"), []);
        assert_eq!(values(""), []);
    }
}
