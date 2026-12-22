//! Rules on the sources of the interface, `ui` and `ui-core`: no hard-coded interface text
//! (ARC-070, ARC-074), no design literal outside the tokens (UX-062), and no foreground color
//! drawn without a declared contrast pair (UX-064).
//!
//! The rules read every `.rs` file under `src/` of both crates as a token stream, the way the
//! compiler reads it, and skip what is not production code or not a literal of interest:
//!
//! - attributes, which include doc comments (`#[doc = "..."]`), `#[allow(reason = "...")]` and
//!   `#[cfg(...)]`;
//! - items marked `#[cfg(test)]` or `#[test]`;
//! - the arguments of the macros in [`SKIPPED_MACROS`]: `tr!` (the translation call itself),
//!   `key!` (a translation key, translated where it is shown), `ident!` (identifiers never
//!   shown), `wire!` (names of the engine's and the ports' interface, such as an error code or
//!   the name of a fact, which the interface compares and never shows), `error_code!` (the code
//!   of an error the interface makes, shown only as a code), `web_page!` (a web address
//!   FireCraft holds as a constant, which only an `https://` address passes), `data!` (sample
//!   data shown as data), `include_bytes!` and `include_str!` (file paths), and the bodies of
//!   `macro_rules!` definitions.
//!
//! The two exempt macros are held to their purpose. `ident!` accepts lower-case kebab-case only
//! (the compiler checks that), and its value is not text: only [`IDENT_TEXT_FILES`] may turn one
//! into a `&str`, for font family names, debug names, token names and snapshot file names.
//! `data!` takes a string literal only (a number does not compile) and only the gallery may use
//! it, since only the gallery shows sample data.
//!
//! Inside every other macro call, such as `format!` or `vec!`, the tokens are read like any
//! other code.
//!
//! **ARC-070** flags a string literal, or a character literal, that contains a letter once
//! `{...}` placeholders are removed: such a literal is text a person could read, and must go
//! through `tr!`. The rule does not try to decide whether a literal reaches an interface text
//! API: every such literal is flagged, which covers the narrower rule of ARC-074.
//!
//! **UX-062** flags, outside `src/tokens/`, a numeric literal other than 0 and 1 (in any type or
//! suffix: `0`, `1_usize`, `0.0`, `1.0`) except an array length or repeat count (`[T; 4]`,
//! `[0.0; 4]`), and any use of a color constructor or constant:
//! `Color::`, the design system's own, `Color32::` followed by anything but `PLACEHOLDER` (a marker, not a color), and `Rgba::`,
//! `Hsva::` and `HsvaGamma::`. That is stricter than spec 006 asks in two ways: the component
//! modules are scanned too, and every number counts, not only sizes, spacings, radii and
//! durations, because a scan cannot tell those apart from other numbers reliably.
//!
//! **UX-064** (the ink rule) flags, outside `src/tokens/`, a foreground color read other than
//! through a declared `Ink`: a palette field that is a foreground (`palette.text`,
//! `palette.accent`, …) and a foreground `Token::` variant anywhere but in the arguments of
//! `Ink::text(…)` or `Ink::graphic(…)`. Every foreground a component draws is then in a list the
//! contrast test checks (`components::INKS`).

#![allow(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    reason = "a test scanner: an unreadable file or an overflow fails the test, which is the report"
)]

use std::path::{Path, PathBuf};
use std::str::FromStr as _;

use firecraft_i18n::checker::proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use firecraft_i18n::checker::{find_calls, syn};
use firecraft_testkit::covers;

/// Macros whose arguments are not scanned.
const SKIPPED_MACROS: [&str; 9] = [
    "tr",
    "key",
    "ident",
    "wire",
    "error_code",
    "web_page",
    "data",
    "include_bytes",
    "include_str",
];

/// The files that may turn an `ident!` into a `&str`: font family names (`fonts.rs`), debug
/// names (`focus.rs`), token names (`tokens/`) and snapshot file names (`gallery/`). Nothing in
/// them reaches a reader as interface text.
const IDENT_TEXT_FILES: [&str; 5] = [
    "ui/src/fonts.rs",
    "ui/src/focus.rs",
    "ui/src/tokens/",
    "ui-core/src/tokens/",
    "ui/src/gallery/",
];

/// The one file that converts a color of the design system to egui's and back, and so calls the
/// constructors of both; a number in it is flagged like anywhere else.
const CONVERSION_FILE: &str = "ui/src/toolkit.rs";

/// The only place sample data is shown.
const DATA_FILES: [&str; 1] = ["ui/src/gallery/"];

/// The palette fields that are foregrounds: text, marks, edges and inks.
const FOREGROUND_FIELDS: [&str; 11] = [
    "text",
    "text_secondary",
    "text_muted",
    "accent",
    "accent_fill_ink",
    "danger",
    "danger_ink",
    "warning",
    "success",
    "info",
    "border_strong",
];

/// The same foregrounds as `Token` variants.
const FOREGROUND_TOKENS: [&str; 11] = [
    "Text",
    "TextSecondary",
    "TextMuted",
    "Accent",
    "AccentFillInk",
    "Danger",
    "DangerInk",
    "Warning",
    "Success",
    "Info",
    "BorderStrong",
];

/// Color types whose constructors and constants are color literals.
const COLOR_TYPES: [&str; 5] = ["Color", "Color32", "Rgba", "Hsva", "HsvaGamma"];

/// What a rule found, at a place in a file.
#[derive(Debug)]
struct Finding {
    line: usize,
    column: usize,
    what: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Rule {
    /// ARC-070: no hard-coded interface text.
    Text,
    /// UX-062: no design literal outside the tokens.
    Tokens,
    /// UX-064: no foreground color outside a declared ink.
    Inks,
}

/// What a file may do with the exempt macros.
#[derive(Clone, Copy)]
struct Allowed {
    ident_text: bool,
    data: bool,
}

impl Allowed {
    fn for_file(file: &Path) -> Self {
        let path = file.display().to_string().replace('\\', "/");
        Self {
            ident_text: IDENT_TEXT_FILES
                .iter()
                .any(|prefix| path.starts_with(prefix)),
            data: DATA_FILES.iter().any(|prefix| path.starts_with(prefix)),
        }
    }

    const NOTHING: Self = Self {
        ident_text: false,
        data: false,
    };
}

/// The crates that make the interface, by their folder in `crates/`.
const CRATES: [&str; 2] = ["ui", "ui-core"];

/// Every Rust source of the interface's crates, with its path relative to `crates/`.
fn sources() -> Vec<(PathBuf, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut found = Vec::new();
    let mut pending: Vec<PathBuf> = CRATES
        .iter()
        .map(|name| root.join(name).join("src"))
        .collect();
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                found.push((path.strip_prefix(root).unwrap().to_path_buf(), text));
            }
        }
    }
    found.sort();
    for name in CRATES {
        assert!(
            found.iter().any(|(path, _)| path.starts_with(name)),
            "no source of {name} was read"
        );
    }
    found
}

/// Whether `file` declares design tokens, where their literals belong.
fn declares_tokens(file: &Path) -> bool {
    CRATES
        .iter()
        .any(|name| file.starts_with(Path::new(name).join("src").join("tokens")))
}

/// The line ranges of items marked `#[cfg(test)]` or `#[test]`, at any depth of inline modules.
fn test_ranges(source: &str) -> Vec<(usize, usize)> {
    let file = syn::parse_file(source).unwrap();
    let mut ranges = Vec::new();
    collect_test_ranges(&file.items, &mut ranges);
    ranges
}

fn collect_test_ranges(items: &[syn::Item], ranges: &mut Vec<(usize, usize)>) {
    for item in items {
        let (attrs, end) = match item {
            syn::Item::Mod(module) => match &module.content {
                Some((brace, inner)) => {
                    collect_test_ranges(inner, ranges);
                    (&module.attrs, Some(brace.span.close()))
                }
                None => (&module.attrs, module.semi.as_ref().map(|semi| semi.span)),
            },
            syn::Item::Fn(function) => (
                &function.attrs,
                Some(function.block.brace_token.span.close()),
            ),
            syn::Item::Impl(block) => (&block.attrs, Some(block.brace_token.span.close())),
            syn::Item::Const(constant) => (&constant.attrs, Some(constant.semi_token.span)),
            syn::Item::Use(import) => (&import.attrs, Some(import.semi_token.span)),
            _ => continue,
        };
        let is_test = attrs.iter().any(|attr| {
            attr.path().is_ident("test")
                || (attr.path().is_ident("cfg")
                    && attr
                        .parse_args::<syn::Ident>()
                        .is_ok_and(|ident| ident == "test"))
        });
        if let (true, Some(first), Some(end)) = (is_test, attrs.first(), end) {
            ranges.push((first.pound_token.span.start().line, end.end().line));
        }
    }
}

/// Runs `rule` over one source and returns what it finds outside test code.
fn scan(source: &str, rule: Rule, allowed: Allowed) -> Vec<Finding> {
    let tokens = TokenStream::from_str(source).unwrap();
    let mut found = Vec::new();
    let mut walker = Walker {
        rule,
        allowed,
        found: &mut found,
    };
    walker.walk_in(tokens, Delimiter::None, false);
    let tests = test_ranges(source);
    found.retain(|finding| {
        !tests
            .iter()
            .any(|(first, last)| (*first..=*last).contains(&finding.line))
    });
    found
}

fn at(span: Span, what: String) -> Finding {
    let start = span.start();
    Finding {
        line: start.line,
        column: start.column.saturating_add(1),
        what,
    }
}

fn is_punct(tree: Option<&TokenTree>, c: char) -> bool {
    matches!(tree, Some(TokenTree::Punct(p)) if p.as_char() == c)
}

fn ident_is(tree: Option<&TokenTree>, test: impl Fn(&str) -> bool) -> bool {
    matches!(tree, Some(TokenTree::Ident(ident)) if test(&ident.to_string()))
}

struct Walker<'a> {
    rule: Rule,
    allowed: Allowed,
    found: &'a mut Vec<Finding>,
}

impl Walker<'_> {
    fn walk_in(&mut self, tokens: TokenStream, delimiter: Delimiter, in_ink: bool) {
        let rule = self.rule;
        let trees: Vec<TokenTree> = tokens.into_iter().collect();
        let mut index = 0;
        while let Some(tree) = trees.get(index) {
            let next = trees.get(index + 1);
            let after = trees.get(index + 2);
            // `Ink::text(…)` or `Ink::graphic(…)`: the one place a foreground token is named.
            if rule == Rule::Inks
                && ident_is(Some(tree), |name| name == "Ink")
                && is_punct(next, ':')
                && is_punct(after, ':')
                && ident_is(trees.get(index + 3), |name| {
                    name == "text" || name == "graphic"
                })
                && let Some(TokenTree::Group(group)) = trees.get(index + 4)
            {
                self.walk_in(group.stream(), group.delimiter(), true);
                index += 5;
                continue;
            }
            if rule == Rule::Inks
                && !in_ink
                && ident_is(Some(tree), |name| name == "Token")
                && is_punct(next, ':')
                && is_punct(after, ':')
                && let Some(TokenTree::Ident(variant)) = trees.get(index + 3)
                && FOREGROUND_TOKENS.iter().any(|name| variant == name)
            {
                self.found.push(at(
                    variant.span(),
                    format!("foreground `Token::{variant}` outside an `Ink`"),
                ));
            }
            // `palette.text`, `palette(ui).accent`: a foreground read from the palette directly.
            if rule == Rule::Inks
                && is_punct(Some(tree), '.')
                && let Some(TokenTree::Ident(field)) = next
                && FOREGROUND_FIELDS.iter().any(|name| field == name)
                && !matches!(after, Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis)
            {
                let previous = index.checked_sub(1).and_then(|at| trees.get(at));
                let before = index.checked_sub(2).and_then(|at| trees.get(at));
                let from_palette = ident_is(previous, |name| name.ends_with("palette"))
                    || (matches!(previous, Some(TokenTree::Group(_)))
                        && ident_is(before, |name| name.ends_with("palette")));
                if from_palette {
                    self.found.push(at(
                        field.span(),
                        format!("foreground `palette.{field}` outside an `Ink`"),
                    ));
                }
            }
            match (tree, next, after) {
                // An attribute: `#[...]` or `#![...]`. Doc comments arrive in this form.
                (TokenTree::Punct(pound), Some(TokenTree::Group(group)), _)
                    if pound.as_char() == '#' && group.delimiter() == Delimiter::Bracket =>
                {
                    index += 2;
                    continue;
                }
                (
                    TokenTree::Punct(pound),
                    Some(TokenTree::Punct(bang)),
                    Some(TokenTree::Group(_)),
                ) if pound.as_char() == '#' && bang.as_char() == '!' => {
                    index += 3;
                    continue;
                }
                // `macro_rules! name { ... }`: patterns, not code.
                (
                    TokenTree::Ident(name),
                    Some(TokenTree::Punct(bang)),
                    Some(TokenTree::Ident(_)),
                ) if name == "macro_rules" && bang.as_char() == '!' => {
                    index += 4;
                    continue;
                }
                // A macro call whose arguments are exempt.
                (
                    TokenTree::Ident(name),
                    Some(TokenTree::Punct(bang)),
                    Some(TokenTree::Group(_)),
                ) if bang.as_char() == '!' && SKIPPED_MACROS.iter().any(|skip| name == skip) => {
                    if rule == Rule::Text && name == "data" && !self.allowed.data {
                        self.found
                            .push(at(name.span(), String::from("data! outside the gallery")));
                    }
                    if rule == Rule::Text
                        && name == "ident"
                        && !self.allowed.ident_text
                        && is_punct(trees.get(index + 3), '.')
                        && ident_is(trees.get(index + 4), |method| method == "as_str")
                    {
                        self.found.push(at(
                            name.span(),
                            String::from("ident! used as text outside the files allowed to"),
                        ));
                    }
                    index += 3;
                    continue;
                }
                (
                    TokenTree::Ident(name),
                    Some(TokenTree::Punct(colon)),
                    Some(TokenTree::Punct(_)),
                ) if rule == Rule::Tokens
                    && colon.as_char() == ':'
                    && COLOR_TYPES.iter().any(|color| name == color) =>
                {
                    let constant = trees.get(index + 3);
                    let is_placeholder =
                        matches!(constant, Some(TokenTree::Ident(c)) if c == "PLACEHOLDER");
                    if !is_placeholder {
                        self.found
                            .push(at(name.span(), format!("color literal `{name}::…`")));
                    }
                }
                (TokenTree::Group(group), _, _) => {
                    self.walk_in(group.stream(), group.delimiter(), in_ink);
                }
                // The length of an array type or the count of an array repeat, `[T; 4]`: a count,
                // not a size.
                (TokenTree::Literal(_), _, _)
                    if delimiter == Delimiter::Bracket
                        && index > 0
                        && matches!(trees.get(index - 1), Some(TokenTree::Punct(p)) if p.as_char() == ';') =>
                    {}
                (TokenTree::Literal(literal), _, _) => {
                    if let Some(what) = judge(literal, rule) {
                        self.found.push(at(literal.span(), what));
                    }
                }
                _ => {}
            }
            index += 1;
        }
    }
}

/// Whether a literal breaks `rule`, and how.
fn judge(literal: &firecraft_i18n::checker::proc_macro2::Literal, rule: Rule) -> Option<String> {
    match (syn::Lit::new(literal.clone()), rule) {
        (syn::Lit::Str(text), Rule::Text) => {
            has_words(&text.value()).then(|| format!("text outside tr!: {:?}", text.value()))
        }
        (syn::Lit::Char(c), Rule::Text) => c
            .value()
            .is_alphabetic()
            .then(|| format!("text outside tr!: {:?}", c.value())),
        (syn::Lit::Int(number), Rule::Tokens) => (!matches!(number.base10_digits(), "0" | "1"))
            .then(|| format!("number outside the tokens: {literal}")),
        (syn::Lit::Float(number), Rule::Tokens) => {
            let value = number.base10_digits().parse::<f64>().unwrap_or(f64::NAN);
            (value != 0.0 && value != 1.0).then(|| format!("number outside the tokens: {literal}"))
        }
        _ => None,
    }
}

/// Whether `text` has a letter outside its `{...}` placeholders.
fn has_words(text: &str) -> bool {
    let mut depth = 0_u32;
    for c in text.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            c if depth == 0 && c.is_alphabetic() => return true,
            _ => {}
        }
    }
    false
}

fn report(findings: &[(PathBuf, Finding)]) -> String {
    findings
        .iter()
        .map(|(file, finding)| {
            format!(
                "crates/{}:{}:{}: {}",
                file.display().to_string().replace('\\', "/"),
                finding.line,
                finding.column,
                finding.what
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn no_hard_coded_interface_text() {
    covers!("ARC-070", "ARC-074", "PRD-018");
    let mut findings = Vec::new();
    for (file, source) in sources() {
        for finding in scan(&source, Rule::Text, Allowed::for_file(&file)) {
            findings.push((file.clone(), finding));
        }
    }
    assert!(
        findings.is_empty(),
        "interface text must go through tr!:\n{}",
        report(&findings)
    );
}

#[test]
fn every_translation_call_is_well_formed() {
    covers!("ARC-070", "ARC-071");
    let mut calls = 0;
    for (file, source) in sources() {
        let (found, problems) = find_calls(&file.display().to_string(), &source).unwrap();
        assert!(problems.is_empty(), "{problems:#?}");
        calls += found.len();
    }
    assert!(calls > 100, "only {calls} tr! calls found");
}

#[test]
fn design_literals_only_in_the_tokens() {
    covers!("UX-062");
    let mut findings = Vec::new();
    for (file, source) in sources() {
        if declares_tokens(&file) {
            continue;
        }
        for finding in scan(&source, Rule::Tokens, Allowed::for_file(&file)) {
            if file == Path::new(CONVERSION_FILE) && finding.what.starts_with("color literal") {
                continue;
            }
            findings.push((file.clone(), finding));
        }
    }
    assert!(
        findings.is_empty(),
        "use a token from src/tokens instead:\n{}",
        report(&findings)
    );
}

#[test]
fn every_foreground_is_drawn_through_a_declared_ink() {
    covers!("UX-064");
    let mut findings = Vec::new();
    for (file, source) in sources() {
        if declares_tokens(&file) {
            continue;
        }
        for finding in scan(&source, Rule::Inks, Allowed::for_file(&file)) {
            findings.push((file.clone(), finding));
        }
    }
    assert!(
        findings.is_empty(),
        "take the color from a declared Ink (and list it in the module's INKS):\n{}",
        report(&findings)
    );
}

/// The scanner itself, on a sample of what it must and must not flag.
#[test]
fn the_scanner_flags_what_it_should_and_nothing_else() {
    covers!("ARC-070", "UX-062", "UX-064");
    let source = r##"
        //! Docs with "quotes" are attributes.
        fn draw(ui: &mut Ui) {
            ui.label("Hard-coded");
            ui.label(tr!("Translated {name}", name = "fine"));
            ui.label(format!("{}: {}", ident!("id").as_str(), data!("value")));
            ui.label(format!("Also hard-coded {}", 1));
            ui.add_space(12.0);
            ui.add_space(0.0);
            let _ = Color32::from_rgb(1, 2, 3);
            let _ = Color32::PLACEHOLDER;
            let _ = 'x';
            let _: [u8; 4] = [0; 4];
            let _ = palette.text;
            let _ = palette(ui).accent;
            let _ = palette.surface;
            let _ = palette.get(Token::Danger);
            const LABEL: Ink = Ink::text(Token::Text, &[Token::Surface]);
            let _ = ui.id().with(ident!("fine"));
            let _ = Color::BLACK;
        }
        #[cfg(test)]
        mod tests {
            fn test() { assert_eq!(label(), "Allowed in tests"); let _ = 42; }
        }
    "##;
    let lines = |rule, allowed| {
        scan(source, rule, allowed)
            .into_iter()
            .map(|finding| finding.line)
            .collect::<Vec<_>>()
    };
    // Outside the gallery, `data!` and `ident!(…).as_str()` are flagged as well (line 6).
    assert_eq!(lines(Rule::Text, Allowed::NOTHING), [4, 6, 6, 7, 12]);
    let gallery = Allowed {
        ident_text: true,
        data: true,
    };
    assert_eq!(lines(Rule::Text, gallery), [4, 7, 12]);
    let tokens = scan(source, Rule::Tokens, gallery)
        .into_iter()
        .map(|finding| (finding.line, finding.what))
        .collect::<Vec<_>>();
    let token_lines = tokens.iter().map(|(line, _)| *line).collect::<Vec<_>>();
    assert_eq!(token_lines, [8, 10, 10, 10, 20], "{tokens:#?}");
    assert_eq!(lines(Rule::Inks, gallery), [14, 15, 17]);
}
