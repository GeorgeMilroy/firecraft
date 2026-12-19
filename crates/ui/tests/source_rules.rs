//! Rules on the `ui` crate's own sources: no hard-coded interface text (ARC-070, ARC-074) and no
//! design literal outside the tokens (UX-062).
//!
//! Both rules read every `.rs` file under `src/` as a token stream, the way the compiler reads
//! it, and skip what is not production code or not a literal of interest:
//!
//! - attributes, which include doc comments (`#[doc = "..."]`), `#[allow(reason = "...")]` and
//!   `#[cfg(...)]`;
//! - items marked `#[cfg(test)]` or `#[test]`;
//! - the arguments of the macros in [`SKIPPED_MACROS`]: `tr!` (the translation call itself),
//!   `key!` (identifiers never shown), `data!` (sample data shown as data), `include_bytes!` and
//!   `include_str!` (file paths), and the bodies of `macro_rules!` definitions.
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
//! `Color32::` followed by anything but `PLACEHOLDER` (a marker, not a color), and `Rgba::`,
//! `Hsva::` and `HsvaGamma::`. That is stricter than spec 006 asks in two ways: the component
//! modules are scanned too, and every number counts, not only sizes, spacings, radii and
//! durations, because a scan cannot tell those apart from other numbers reliably.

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
const SKIPPED_MACROS: [&str; 5] = ["tr", "key", "data", "include_bytes", "include_str"];

/// Color types whose constructors and constants are color literals.
const COLOR_TYPES: [&str; 4] = ["Color32", "Rgba", "Hsva", "HsvaGamma"];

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
}

/// Every Rust source of the crate, with its path relative to the crate.
fn sources() -> Vec<(PathBuf, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = Vec::new();
    let mut pending = vec![root.join("src")];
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
    found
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
fn scan(source: &str, rule: Rule) -> Vec<Finding> {
    let tokens = TokenStream::from_str(source).unwrap();
    let mut found = Vec::new();
    walk(tokens, rule, &mut found);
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

fn walk(tokens: TokenStream, rule: Rule, found: &mut Vec<Finding>) {
    walk_in(tokens, Delimiter::None, rule, found);
}

fn walk_in(tokens: TokenStream, delimiter: Delimiter, rule: Rule, found: &mut Vec<Finding>) {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut index = 0;
    while let Some(tree) = trees.get(index) {
        let next = trees.get(index + 1);
        let after = trees.get(index + 2);
        match (tree, next, after) {
            // An attribute: `#[...]` or `#![...]`. Doc comments arrive in this form.
            (TokenTree::Punct(pound), Some(TokenTree::Group(group)), _)
                if pound.as_char() == '#' && group.delimiter() == Delimiter::Bracket =>
            {
                index += 2;
                continue;
            }
            (TokenTree::Punct(pound), Some(TokenTree::Punct(bang)), Some(TokenTree::Group(_)))
                if pound.as_char() == '#' && bang.as_char() == '!' =>
            {
                index += 3;
                continue;
            }
            // `macro_rules! name { ... }`: patterns, not code.
            (TokenTree::Ident(name), Some(TokenTree::Punct(bang)), Some(TokenTree::Ident(_)))
                if name == "macro_rules" && bang.as_char() == '!' =>
            {
                index += 4;
                continue;
            }
            // A macro call whose arguments are exempt.
            (TokenTree::Ident(name), Some(TokenTree::Punct(bang)), Some(TokenTree::Group(_)))
                if bang.as_char() == '!' && SKIPPED_MACROS.iter().any(|skip| name == skip) =>
            {
                index += 3;
                continue;
            }
            (TokenTree::Ident(name), Some(TokenTree::Punct(colon)), Some(TokenTree::Punct(_)))
                if rule == Rule::Tokens
                    && colon.as_char() == ':'
                    && COLOR_TYPES.iter().any(|color| name == color) =>
            {
                let constant = trees.get(index + 3);
                let is_placeholder =
                    matches!(constant, Some(TokenTree::Ident(c)) if c == "PLACEHOLDER");
                if !is_placeholder {
                    found.push(at(name.span(), format!("color literal `{name}::…`")));
                }
            }
            (TokenTree::Group(group), _, _) => {
                walk_in(group.stream(), group.delimiter(), rule, found);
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
                    found.push(at(literal.span(), what));
                }
            }
            _ => {}
        }
        index += 1;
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
                "crates/ui/{}:{}:{}: {}",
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
        for finding in scan(&source, Rule::Text) {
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
        if file.starts_with(Path::new("src").join("tokens")) {
            continue;
        }
        for finding in scan(&source, Rule::Tokens) {
            findings.push((file.clone(), finding));
        }
    }
    assert!(
        findings.is_empty(),
        "use a token from src/tokens instead:\n{}",
        report(&findings)
    );
}

/// The scanner itself, on a sample of what it must and must not flag.
#[test]
fn the_scanner_flags_what_it_should_and_nothing_else() {
    covers!("ARC-070", "UX-062");
    let source = r##"
        //! Docs with "quotes" are attributes.
        fn draw(ui: &mut Ui) {
            ui.label("Hard-coded");
            ui.label(tr!("Translated {name}", name = "fine"));
            ui.label(format!("{}: {}", key!("id"), data!("value")));
            ui.label(format!("Also hard-coded {}", 1));
            ui.add_space(12.0);
            ui.add_space(0.0);
            let _ = Color32::from_rgb(1, 2, 3);
            let _ = Color32::PLACEHOLDER;
            let _ = 'x';
            let _: [u8; 4] = [0; 4];
        }
        #[cfg(test)]
        mod tests {
            fn test() { assert_eq!(label(), "Allowed in tests"); let _ = 42; }
        }
    "##;
    let text = scan(source, Rule::Text)
        .into_iter()
        .map(|finding| finding.line)
        .collect::<Vec<_>>();
    assert_eq!(text, [4, 7, 12]);
    let tokens = scan(source, Rule::Tokens)
        .into_iter()
        .map(|finding| (finding.line, finding.what))
        .collect::<Vec<_>>();
    let lines = tokens.iter().map(|(line, _)| *line).collect::<Vec<_>>();
    assert_eq!(lines, [8, 10, 10, 10], "{tokens:#?}");
}
