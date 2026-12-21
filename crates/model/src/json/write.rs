//! The JSON writer: compact, indented by two spaces, or canonical (RFC 8785).

use std::cmp::Ordering;
use std::fmt::Write as _;

use super::Value;

/// How [`write`] lays out a document.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Style {
    /// No white space at all, members in the order the value holds them.
    Compact,
    /// One member or item per line, indented by two spaces per level, a space after each colon;
    /// an empty array or object is written `[]` or `{}`.
    Indented,
    /// The layout of the JSON Canonicalization Scheme (RFC 8785, section 3.2): no white space,
    /// and the members of every object sorted by their names' UTF-16 code units
    /// ([`compare_utf16`]). Numbers are written as their tokens, so a canonical text needs
    /// numbers built with [`Number::from_f64`](super::Number::from_f64) or, for integers within
    /// ±2⁵³, [`Number::from_i64`](super::Number::from_i64), which write the same digits.
    Canonical,
}

/// `value` as JSON text in `style`.
#[must_use]
pub fn write(value: &Value, style: Style) -> String {
    let mut out = String::new();
    write_into(value, style, &mut out);
    out
}

/// Appends `value` as JSON text in `style` to `out`.
pub fn write_into(value: &Value, style: Style, out: &mut String) {
    write_at(value, style, 0, out);
}

fn newline(depth: usize, out: &mut String) {
    out.push('\n');
    for _ in 0..depth {
        out.push_str("  ");
    }
}

fn write_at(value: &Value, style: Style, depth: usize, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::Number(number) => out.push_str(number.as_text()),
        Value::String(text) => write_string(text, out),
        Value::Array(items) => {
            out.push('[');
            let inner = depth.saturating_add(1);
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                if style == Style::Indented {
                    newline(inner, out);
                }
                write_at(item, style, inner, out);
            }
            if style == Style::Indented && !items.is_empty() {
                newline(depth, out);
            }
            out.push(']');
        }
        Value::Object(members) => {
            let mut ordered: Vec<&(String, Value)> = members.iter().collect();
            if style == Style::Canonical {
                ordered.sort_by(|left, right| compare_utf16(&left.0, &right.0));
            }
            out.push('{');
            let inner = depth.saturating_add(1);
            for (index, (name, member)) in ordered.iter().map(|pair| (&pair.0, &pair.1)).enumerate()
            {
                if index > 0 {
                    out.push(',');
                }
                if style == Style::Indented {
                    newline(inner, out);
                }
                write_string(name, out);
                out.push(':');
                if style == Style::Indented {
                    out.push(' ');
                }
                write_at(member, style, inner, out);
            }
            if style == Style::Indented && !members.is_empty() {
                newline(depth, out);
            }
            out.push('}');
        }
    }
}

/// Appends `text` as a JSON string to `out`, escaped exactly as RFC 8785, section 3.2.2.2,
/// prescribes: `\b`, `\t`, `\n`, `\f` and `\r` in their short forms, every other character
/// below U+0020 as `\u00xx` in lower-case hexadecimal, `\"` and `\\`, and every other character
/// as itself. The one string writer of FireCraft's JSON.
pub fn write_string(text: &str, out: &mut String) {
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            control if u32::from(control) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(control));
            }
            other => out.push(other),
        }
    }
    out.push('"');
}

/// The order of RFC 8785, section 3.2.3: by the UTF-16 code units of the names, compared as
/// unsigned numbers. It differs from the order of the UTF-8 bytes where a character beyond
/// U+FFFF meets one between U+E000 and U+FFFF.
#[must_use]
pub fn compare_utf16(left: &str, right: &str) -> Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}
