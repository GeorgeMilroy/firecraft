//! Property tests of ARC-004 for the translation layer.
//!
//! What reaches it from outside: the language tag the operating system or the browser reports,
//! which `resolve` turns into a language; the values put into placeholders, which can be any text
//! (a command-line argument, a document's name) and any count (a number of documents). The
//! message patterns themselves are compiled in, but the renderer must stay total on any pattern,
//! since a faulty translation is shown rather than refused.
//!
//! Each property compares the code with a rule written here from the documentation, not from the
//! code: the resolution rules of `resolve`, the placeholder syntax of the module documentation,
//! and the CLDR plural rules of English, French and Polish, the languages the compiled and test
//! catalogs hold.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: positions in a pattern of a few dozen bytes"
)]

use std::collections::BTreeMap;
use std::fmt::Display;

use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, draw, hostile_text};

use crate::catalog::Catalog;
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

/// The placeholders of `pattern`, in order, as the module documentation defines them: `{name}`
/// with a name of ASCII letters, digits and `_` that does not start with a digit, outside a
/// `{{` or `}}` escape.
fn placeholders(pattern: &str) -> Vec<String> {
    let bytes = pattern.as_bytes();
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        match (byte, bytes.get(at + 1).copied()) {
            (b'{', Some(b'{')) | (b'}', Some(b'}')) => at += 2,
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
                let identifier = name
                    .first()
                    .is_some_and(|first| first.is_ascii_alphabetic() || *first == b'_');
                if bytes.get(end) == Some(&b'}') && identifier {
                    found.push(String::from_utf8(name.to_vec()).unwrap());
                    at = end + 1;
                } else {
                    at += 1;
                }
            }
            _ => at += 1,
        }
    }
    found
}

/// Stand-in catalogs, so that every rule of `resolve` has languages to choose between: two
/// scripts of Chinese, two Portuguese catalogs of which one is the default, a bare and a regional
/// Spanish, one French, two German without a default, and a pseudo-language.
const fn stand_in(tag: &'static str, default_for_language: bool, pseudo: bool) -> Catalog {
    Catalog {
        tag,
        name: tag,
        complete: false,
        reviewed: false,
        pseudo,
        default_for_language,
        entries: &[],
    }
}

static STAND_INS: [Catalog; 11] = [
    stand_in("zh-Hans", false, false),
    stand_in("zh-Hant", false, false),
    stand_in("pt-BR", true, false),
    stand_in("pt-PT", false, false),
    stand_in("es", false, false),
    stand_in("es-419", false, false),
    stand_in("fr-CA", false, false),
    stand_in("de-AT", false, false),
    stand_in("de-CH", false, false),
    stand_in("de-CH-1996", false, false),
    stand_in("en-XB", false, true),
];

/// English, the stand-ins, the compiled languages and the test catalogs.
fn pool() -> Vec<Language> {
    let mut pool: Vec<Language> = every_language();
    pool.extend(STAND_INS.iter().map(|catalog| Language { catalog }));
    pool
}

/// The language `resolve` must choose among `available` for `requested`, written from its
/// documentation, and the number of the rule that chooses it:
///
/// 1. the language whose tag is the requested one, ignoring ASCII case, `_` read as `-`;
/// 2. the requested tag with subtags removed from the end one at a time, down to two subtags;
/// 3. for a Chinese tag without a script, the script its region implies: `TW`, `HK` and `MO`
///    give `zh-Hant`, `CN`, `SG`, `MY` and no region give `zh-Hans`;
/// 4. the bare base language;
/// 5. the only language with the same base language, or among several the one marked default;
/// 6. English.
///
/// A pseudo-language is chosen only by rule 1.
fn reference_resolve(available: &[Language], requested: &str) -> (Language, u8) {
    let wanted: Vec<String> = requested
        .trim()
        .split(['-', '_'])
        .map(str::to_ascii_lowercase)
        .collect();
    let subtags_of = |language: &Language| -> Vec<String> {
        language
            .tag()
            .split('-')
            .map(str::to_ascii_lowercase)
            .collect()
    };
    let real: Vec<Language> = available
        .iter()
        .copied()
        .filter(|language| !language.is_pseudo())
        .collect();
    let find_in = |languages: &[Language], subtags: &[String]| {
        languages
            .iter()
            .copied()
            .find(|language| subtags_of(language) == subtags)
    };
    if let Some(found) = find_in(available, &wanted) {
        return (found, 1);
    }
    for length in (2..wanted.len()).rev() {
        if let Some(found) = find_in(&real, &wanted[..length]) {
            return (found, 2);
        }
    }
    let base = wanted[0].clone();
    if base == "zh" {
        let second = wanted.get(1).map(String::as_str);
        let is_script = second.is_some_and(|second| {
            second.len() == 4 && second.bytes().all(|b| b.is_ascii_alphabetic())
        });
        let is_region = second.is_some_and(|second| {
            (second.len() == 2 && second.bytes().all(|b| b.is_ascii_alphabetic()))
                || (second.len() == 3 && second.bytes().all(|b| b.is_ascii_digit()))
        });
        let script = match second {
            _ if is_script => None,
            Some("tw" | "hk" | "mo") => Some("hant"),
            Some("cn" | "sg" | "my") => Some("hans"),
            Some(_) if is_region => None,
            // No region at all, or a subtag that is not one.
            _ => Some("hans"),
        };
        if let Some(script) = script
            && let Some(found) = find_in(&real, &[base.clone(), String::from(script)])
        {
            return (found, 3);
        }
    }
    if let Some(found) = find_in(&real, std::slice::from_ref(&base)) {
        return (found, 4);
    }
    let same_base: Vec<Language> = real
        .iter()
        .copied()
        .filter(|language| subtags_of(language)[0] == base)
        .collect();
    match same_base.as_slice() {
        [only] => return (*only, 5),
        [_, _, ..] => {
            if let Some(default) = same_base
                .iter()
                .find(|language| language.catalog.default_for_language)
            {
                return (*default, 5);
            }
        }
        [] => {}
    }
    (Language::ENGLISH, 6)
}

/// The CLDR cardinal plural category of the whole number `n` (or `-n`) in English, French and
/// Polish, restated from the CLDR plural rules (`plurals.xml`); `None` for another language.
///
/// - English: one for 1; other otherwise.
/// - French: one for 0 and 1; many for a non-zero multiple of 1 000 000; other otherwise.
/// - Polish: one for 1; few when the last digit is 2 to 4 and the last two are not 12 to 14;
///   many for every other whole number.
fn cldr_category(language: &str, n: u128) -> Option<Category> {
    Some(match language {
        "en" => {
            if n == 1 {
                Category::One
            } else {
                Category::Other
            }
        }
        "fr" => {
            if n <= 1 {
                Category::One
            } else if n.is_multiple_of(1_000_000) {
                Category::Many
            } else {
                Category::Other
            }
        }
        "pl" => {
            if n == 1 {
                Category::One
            } else if (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100)) {
                Category::Few
            } else {
                Category::Many
            }
        }
        _ => return None,
    })
}

/// A tag that `reference_resolve` reads to the base language of its plural rules, or `None`
/// where this test restates none: `en`, `en-XA` and English regional tags; `fr`, `pl`.
fn plural_language(tag: &str) -> Option<&'static str> {
    let base = tag.split(['-', '_']).next()?.to_ascii_lowercase();
    let well_formed = icu_locale_core::LanguageIdentifier::try_from_str(tag).is_ok();
    match base.as_str() {
        "en" if well_formed => Some("en"),
        "fr" if well_formed => Some("fr"),
        "pl" if well_formed => Some("pl"),
        _ => None,
    }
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
    let tags: Vec<&'static str> = pool().iter().map(|language| language.tag()).collect();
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

/// Any tag a system may report: near an available or stand-in language, Chinese with every kind
/// of second subtag, well-formed tags of no known language, and any text.
fn requested_tag() -> impl Strategy<Value = String> {
    prop_oneof![
        3 => tag_near_a_language(),
        2 => (
            prop::sample::select(&["zh", "ZH", "Zh"][..]),
            prop::sample::select(&[
                "", "-TW", "_hk", "-MO", "-CN", "-sg", "-MY", "-US", "-419", "-Hant", "-hans",
                "-Latn", "-Hant-TW", "-Hans-TW", "-Hant-CN", "-x", "-abc", "-1234", "-TW-x",
            ][..]),
        )
            .prop_map(|(zh, rest)| format!("{zh}{rest}")),
        2 => "[a-zA-Z]{1,3}([-_][a-zA-Z0-9]{1,8}){0,4}",
        1 => hostile_text(24),
        1 => prop::sample::select(&["pt", "pt-AO", "de", "de-DE", "es-MX", "fr", "fr-FR", " en-xa ",
                                     "en-XB", "en-XB-x", "-", "_", "", "  ", "x-en"][..])
            .prop_map(String::from),
    ]
}

/// Some of the languages of the pool, in their order: which ones a build or a test offers.
fn available() -> impl Strategy<Value = Vec<Language>> {
    let pool = pool();
    let size = pool.len();
    prop_oneof![
        1 => Just(pool.clone()),
        3 => prop::sample::subsequence(pool, 0..=size),
    ]
}

/// A count of any integer type, through the `Count` trait that `tr!` uses, with its magnitude.
fn any_count() -> impl Strategy<Value = (String, u128, icu_plurals::PluralOperands)> {
    fn of<T: Count + Into<i128> + Copy>(n: T) -> (String, u128, icu_plurals::PluralOperands) {
        (n.to_string(), n.into().unsigned_abs(), n.operands())
    }
    prop_oneof![
        any::<u64>().prop_map(of),
        any::<i64>().prop_map(of),
        any::<u128>().prop_map(|n| (n.to_string(), n, n.operands())),
        any::<i128>().prop_map(of),
        (0_u32..1_000_000).prop_map(of),
        (0_u64..30).prop_map(of),
        (-30_i64..0).prop_map(of),
        prop::sample::select(&[0_u64, 1, 2, 5, 12, 22, 101, 112, 1_000_000, 2_000_000][..])
            .prop_map(of),
        Just(i128::MIN).prop_map(of),
        Just(u128::MAX).prop_map(|n| (n.to_string(), n, n.operands())),
    ]
}

proptest! {
    #![proptest_config(config(1_000))]

    /// Any requested tag, whatever text the system reports, resolves among any set of available
    /// languages to the language the documented rules choose (see `reference_resolve`), and the
    /// exact lookup `language` finds only a language whose tag is the requested one.
    #[test]
    fn any_requested_tag_resolves_as_the_documented_rules_say(
        tag in requested_tag(),
        available in available(),
    ) {
        covers!(P: "ARC-004");
        let (expected, rule) = reference_resolve(&available, &tag);
        let found = resolve_in(&available, &tag);
        prop_assert_eq!(found, expected, "{:?} among {:?}: rule {}", tag, available, rule);
        for compiled in [languages(), test_catalogs::LANGUAGES] {
            prop_assert_eq!(resolve_in(compiled, &tag), reference_resolve(compiled, &tag).0, "{:?}", tag);
        }
        if let Some(exact) = crate::language(&tag) {
            prop_assert!(exact.tag().eq_ignore_ascii_case(&tag));
        }
    }

    /// Any pattern with any arguments renders as documented: a value goes in exactly as it is,
    /// and is never read for placeholders of its own; a faulty brace is shown, not refused. The
    /// pseudo-language's pattern is bracketed and keeps every placeholder, in order, and every
    /// brace the pattern shows.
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
        let pseudo = crate::pseudo::pattern(&pattern);
        prop_assert!(pseudo.starts_with('[') && pseudo.ends_with(']'));
        prop_assert_eq!(placeholders(&pseudo), placeholders(&pattern), "{:?} -> {:?}", pattern, pseudo);
        let braces = |text: &str| text.chars().filter(|c| matches!(c, '{' | '}')).count();
        prop_assert_eq!(
            braces(&reference_render(&pseudo, &[])),
            braces(&reference_render(&pattern, &[])),
            "{:?} -> {:?}", pattern, pseudo
        );
        prop_assert_eq!(render(&pseudo, &dynamic), reference_render(&pseudo, &args));
    }

    /// Any count, of any integer type and size, selects the category the CLDR rules give it in
    /// English, French and Polish (see `cldr_category`), whatever the tag's case and region; in
    /// any other tag a category the language has, `other` without rules; and a plural message
    /// renders it in full in every language.
    #[test]
    fn any_count_selects_the_category_cldr_gives_it(
        (digits, magnitude, count) in any_count(),
        thing in hostile_text(6),
        tag in prop_oneof![hostile_text(8), tag_near_a_language()],
    ) {
        covers!(P: "ARC-004");
        let found = category(&tag, count);
        match plural_language(&tag).and_then(|base| cldr_category(base, magnitude)) {
            Some(expected) => prop_assert_eq!(found, expected, "{:?} {}", tag, digits),
            None => {
                let known = categories(&tag).unwrap_or_else(|| vec![Category::Other]);
                prop_assert!(known.contains(&found), "{tag:?} {digits}: {found:?}");
            }
        }
        for language in every_language() {
            let found = category(language.tag(), count);
            if let Some(expected) = plural_language(language.tag())
                .and_then(|base| cldr_category(base, magnitude))
            {
                prop_assert_eq!(found, expected, "{} {}", language.tag(), digits);
            }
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

/// The properties above are only as strong as the cases they reach: over their own cases (the
/// same seed and count), every rule of `resolve` must decide some tags, and every category of
/// English, French and Polish must be selected.
#[test]
fn the_generated_tags_and_counts_reach_every_outcome() {
    covers!("ARC-004");
    let mut rules: BTreeMap<u8, usize> = BTreeMap::new();
    for (tag, available) in draw(&(requested_tag(), available()), 1_000) {
        *rules
            .entry(reference_resolve(&available, &tag).1)
            .or_default() += 1;
    }
    for rule in 1..=6 {
        assert!(
            rules.get(&rule).copied().unwrap_or(0) >= 15,
            "rule {rule}: {rules:?}"
        );
    }
    let mut categories: BTreeMap<(&str, Category), usize> = BTreeMap::new();
    for (_, magnitude, _) in draw(&any_count(), 1_000) {
        for language in ["en", "fr", "pl"] {
            if let Some(category) = cldr_category(language, magnitude) {
                *categories.entry((language, category)).or_default() += 1;
            }
        }
    }
    for expected in [
        ("en", Category::One),
        ("en", Category::Other),
        ("fr", Category::One),
        ("fr", Category::Many),
        ("fr", Category::Other),
        ("pl", Category::One),
        ("pl", Category::Few),
        ("pl", Category::Many),
    ] {
        assert!(
            categories.get(&expected).copied().unwrap_or(0) >= 10,
            "{expected:?}: {categories:?}"
        );
    }
}

/// The CLDR rules restated above agree with the anchors any reader of `plurals.xml` can check
/// by hand, so that a slip in the restatement cannot make the property agree with a wrong rule.
#[test]
fn the_restated_plural_rules_match_their_anchors() {
    covers!("ARC-004");
    use Category::{Few, Many, One, Other};
    for (language, n, expected) in [
        ("en", 0, Other),
        ("en", 1, One),
        ("en", 2, Other),
        ("fr", 0, One),
        ("fr", 1, One),
        ("fr", 2, Other),
        ("fr", 1_000_000, Many),
        ("fr", 1_000_001, Other),
        ("pl", 1, One),
        ("pl", 2, Few),
        ("pl", 5, Many),
        ("pl", 12, Many),
        ("pl", 22, Few),
        ("pl", 0, Many),
        ("pl", 112, Many),
        ("pl", 1_000_003, Few),
    ] {
        assert_eq!(cldr_category(language, n), Some(expected), "{language} {n}");
    }
}
