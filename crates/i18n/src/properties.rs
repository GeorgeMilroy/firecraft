//! Property tests of ARC-004 for the translation layer.
//!
//! What reaches it from outside: the language tag the operating system or the browser reports,
//! which `resolve` turns into a language; the values put into placeholders, which can be any text
//! (a command-line argument, a document's name) and any count (a number of documents). The
//! message patterns themselves are compiled in, but the renderer must stay total on any pattern,
//! since a faulty translation is shown rather than refused.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: positions in a pattern of a few dozen bytes"
)]

use std::fmt::Display;

use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, hostile_text};

use crate::language::{Language, languages, resolve_in};
use crate::placeholder::render;
use crate::plural::{Category, Count, categories, category};
use crate::test_catalogs;

/// Every language the tests can see: the compiled ones and the test catalogs.
fn every_language() -> Vec<Language> {
    languages()
        .iter()
        .chain(test_catalogs::LANGUAGES.iter())
        .copied()
        .collect()
}

/// The renderer as the module documentation describes it, written separately: `{{` and `}}` are
/// braces; `{name}`, with a name of ASCII letters, digits and `_` that does not start with a
/// digit, is the first argument of that name, or itself when there is none; any other brace is
/// shown as it is.
fn reference_render(pattern: &str, args: &[(&str, String)]) -> String {
    let bytes = pattern.as_bytes();
    let mut out: Vec<u8> = Vec::new();
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let next = bytes.get(at + 1).copied();
        match (byte, next) {
            (b'{', Some(b'{')) | (b'}', Some(b'}')) => {
                out.push(byte);
                at += 2;
            }
            (b'{', _) => {
                let start = at + 1;
                let mut end = start;
                while bytes
                    .get(end)
                    .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
                {
                    end += 1;
                }
                let name = &bytes[start..end];
                let closed = bytes.get(end) == Some(&b'}');
                let identifier = name
                    .first()
                    .is_some_and(|first| first.is_ascii_alphabetic() || *first == b'_');
                if closed && identifier {
                    match args.iter().find(|(arg, _)| arg.as_bytes() == name) {
                        Some((_, value)) => out.extend_from_slice(value.as_bytes()),
                        None => out.extend_from_slice(&bytes[at..=end]),
                    }
                    at = end + 1;
                } else {
                    out.push(b'{');
                    at += 1;
                }
            }
            _ => {
                out.push(byte);
                at += 1;
            }
        }
    }
    String::from_utf8(out).unwrap()
}

/// Message text built from the pieces that matter to the tokenizer, and any other text.
fn pattern() -> impl Strategy<Value = String> {
    prop::collection::vec(
        prop_oneof![
            3 => hostile_text(6),
            1 => prop::sample::select(&[
                "{", "}", "{{", "}}", "{name}", "{count}", "{project}", "{_x}", "{x1}", "{1}",
                "{}", "{ name}", "{name }", "{é}", "{{name}}", "{{{name}}}", "{name", "name}",
            ][..])
            .prop_map(String::from),
        ],
        0..8,
    )
    .prop_map(|pieces| pieces.concat())
}

/// Arguments: names a pattern may use, given once or twice, with any text as value.
fn arguments() -> impl Strategy<Value = Vec<(&'static str, String)>> {
    prop::collection::vec(
        (
            prop::sample::select(&["name", "count", "project", "_x", "x1", "missing"][..]),
            hostile_text(8),
        ),
        0..5,
    )
}

/// A tag the system may report: the tag of an available language (in any case, with `-` or `_`)
/// with up to three subtags more, so that every step of the fallback is reached.
fn tag_near_a_language() -> impl Strategy<Value = String> {
    let tags: Vec<&'static str> = every_language()
        .iter()
        .map(|language| language.tag())
        .collect();
    (
        prop::sample::select(tags),
        prop::collection::vec("[a-zA-Z0-9]{1,8}", 0..4),
        prop::sample::select(&["-", "_"][..]),
        any::<bool>(),
    )
        .prop_map(|(tag, extra, separator, upper)| {
            let mut text = tag.replace('-', separator);
            for subtag in extra {
                text.push_str(separator);
                text.push_str(&subtag);
            }
            if upper {
                text.to_ascii_uppercase()
            } else {
                text
            }
        })
}

/// A count of any integer type, through the `Count` trait that `tr!` uses.
fn any_count() -> impl Strategy<Value = (String, icu_plurals::PluralOperands)> {
    prop_oneof![
        any::<u64>().prop_map(|n| (n.to_string(), n.operands())),
        any::<i64>().prop_map(|n| (n.to_string(), n.operands())),
        any::<u128>().prop_map(|n| (n.to_string(), n.operands())),
        any::<i128>().prop_map(|n| (n.to_string(), n.operands())),
        (0_u32..1_000_000).prop_map(|n| (n.to_string(), n.operands())),
        Just(i128::MIN).prop_map(|n| (n.to_string(), n.operands())),
        Just(u128::MAX).prop_map(|n| (n.to_string(), n.operands())),
    ]
}

proptest! {
    #![proptest_config(config(1_000))]

    /// Any requested tag, whatever text the system reports, resolves to a compiled language, and
    /// to the pseudo-language only when the tag names it exactly.
    #[test]
    fn any_requested_tag_resolves_to_an_available_language(
        tag in prop_oneof![
            hostile_text(24),
            tag_near_a_language(),
            "[a-zA-Z]{1,3}([-_][a-zA-Z0-9]{1,8}){0,4}",
            prop::sample::select(&["zh", "zh-TW", "zh_Hant_HK", "pt", "en-XA", " en-xa ",
                                     "pl", "PL-pl", "fr-CA", "-", "_", "", "  "][..])
                .prop_map(String::from),
        ],
    ) {
        covers!(P: "ARC-004");
        for available in [languages(), test_catalogs::LANGUAGES] {
            let found = resolve_in(available, &tag);
            prop_assert!(
                available.contains(&found) || found == Language::ENGLISH,
                "{tag:?} resolved to {}", found.tag()
            );
            if found.is_pseudo() {
                let normalized = tag.trim().replace('_', "-");
                prop_assert!(normalized.eq_ignore_ascii_case(found.tag()), "{tag:?}");
            }
        }
        if let Some(exact) = crate::language(&tag) {
            prop_assert!(exact.tag().eq_ignore_ascii_case(&tag));
        }
    }

    /// Any pattern with any arguments renders as documented: a value goes in exactly as it is,
    /// and is never read for placeholders of its own; a faulty brace is shown, not refused.
    #[test]
    fn rendering_fills_placeholders_exactly_as_documented(
        pattern in pattern(),
        args in arguments(),
    ) {
        covers!(P: "ARC-004");
        let dynamic: Vec<(&str, &dyn Display)> = args
            .iter()
            .map(|(name, value)| (*name, value as &dyn Display))
            .collect();
        let rendered = render(&pattern, &dynamic);
        prop_assert_eq!(rendered, reference_render(&pattern, &args));
        // The pseudo-language's pattern is total too, and keeps every placeholder fillable.
        let pseudo = crate::pseudo::pattern(&pattern);
        prop_assert!(pseudo.starts_with('[') && pseudo.ends_with(']'));
        let _ = render(&pseudo, &dynamic);
    }

    /// Any count, of any integer type and size, selects a category the language has, in every
    /// language, and a plural message renders it in full.
    #[test]
    fn any_count_selects_a_category_the_language_has(
        (digits, count) in any_count(),
        thing in hostile_text(6),
        tag in prop_oneof![hostile_text(8), tag_near_a_language()],
    ) {
        covers!(P: "ARC-004");
        // A tag without plural rules selects `other`, the one category every language has.
        let found = category(&tag, count);
        let known = categories(&tag).unwrap_or_else(|| vec![Category::Other]);
        prop_assert!(known.contains(&found), "{tag:?} {digits}: {found:?}");
        for language in every_language() {
            let found = category(language.tag(), count);
            let known = categories(language.tag()).unwrap_or_else(|| vec![Category::Other]);
            prop_assert!(known.contains(&found), "{} {digits}: {found:?}", language.tag());
            let text = crate::__private::plural_in(
                language,
                "selection",
                "{count} document selected",
                "{count} documents selected",
                count,
                &[("count", &digits as &dyn Display), ("thing", &thing as &dyn Display)],
            );
            prop_assert!(text.contains(&digits), "{} {digits}: {text}", language.tag());
        }
    }
}
