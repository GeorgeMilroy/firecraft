//! Every color, size, spacing, radius and duration comes from the theme (UX-062): no source file
//! but `theme.rs` holds one as a literal. And every text for assistive technology goes through
//! `semantics.rs` (SEC-128). Every word comes from the translation layer (ARC-070, ARC-074).
//!
//! The rule on words reads each source as a token stream, the way the compiler does. It skips
//! attributes (so documentation too), test modules and the arguments of [`SKIPPED_MACROS`], and
//! flags every other literal with a letter in it, wherever it goes. One form passes: a plain
//! identifier in small letters without a space, such as `"switcher-list"`, because the toolkit names its
//! elements and keys with bare strings. Interface text starts with a capital letter, so it
//! cannot hide in that form.
#![allow(clippy::unwrap_used, reason = "tests")]

use std::path::{Path, PathBuf};
use std::str::FromStr as _;

use firecraft_i18n::checker::proc_macro2::{Delimiter, TokenStream, TokenTree};
use firecraft_i18n::checker::{find_calls, syn};
use firecraft_testkit::covers;

/// Macros whose arguments no reader sees, or that translate them.
const SKIPPED_MACROS: [&str; 10] = [
    "tr",
    "key",
    "ident",
    "wire",
    "error_code",
    "web_page",
    "include_bytes",
    "include_str",
    "actions",
    "macro_rules",
];

/// The gallery shows samples and is no part of an app.
const SAMPLES: [&str; 1] = ["gallery.rs"];

/// The family names of the embedded fonts, the key contexts of the toolkit and the name of a key
/// as the accessibility tree writes it.
const NAMES: [&str; 10] = [
    "Inter",
    "Space Grotesk",
    "DM Mono",
    "TextField",
    "TextField && os == macos",
    "TextField && os != macos",
    "CodeField",
    "CodeField && os == macos",
    "CodeField && os != macos",
    "Delete",
];

/// Whether `text` could be read by a person: it has a letter outside its placeholders and is
/// not an identifier.
fn has_words(text: &str) -> bool {
    let mut depth = 0_u32;
    let plain: String = text
        .chars()
        .filter(|c| {
            match c {
                '{' => depth = depth.saturating_add(1),
                '}' => {
                    depth = depth.saturating_sub(1);
                    return false;
                }
                _ => {}
            }
            depth == 0
        })
        .collect();
    let identifier = plain
        .chars()
        .all(|c| c.is_ascii_graphic() && !c.is_ascii_uppercase());
    plain.chars().any(char::is_alphabetic) && !identifier && !NAMES.contains(&text)
}

/// The literals with words in `tokens`, with their lines.
fn words(tokens: TokenStream, found: &mut Vec<(usize, String)>) {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let punct =
        |at: usize, c: char| matches!(trees.get(at), Some(TokenTree::Punct(p)) if p.as_char() == c);
    let mut at = 0_usize;
    while let Some(tree) = trees.get(at) {
        let next = at.saturating_add(1);
        let after = at.saturating_add(2);
        match tree {
            TokenTree::Punct(pound) if pound.as_char() == '#' => {
                let group = if punct(next, '!') { after } else { next };
                if let Some(TokenTree::Group(attribute)) = trees.get(group)
                    && attribute.delimiter() == Delimiter::Bracket
                {
                    at = group.saturating_add(1);
                    if attribute.stream().to_string().replace(' ', "") == "cfg(test)" {
                        // The item it marks ends with its body or its semicolon.
                        while let Some(tree) = trees.get(at) {
                            at = at.saturating_add(1);
                            let body = matches!(tree, TokenTree::Group(g) if g.delimiter() == Delimiter::Brace);
                            if body || matches!(tree, TokenTree::Punct(p) if p.as_char() == ';') {
                                break;
                            }
                        }
                    }
                    continue;
                }
            }
            TokenTree::Ident(name)
                if punct(next, '!') && SKIPPED_MACROS.iter().any(|skip| name == skip) =>
            {
                at = after;
                while let Some(tree) = trees.get(at) {
                    at = at.saturating_add(1);
                    if matches!(tree, TokenTree::Group(_)) {
                        break;
                    }
                }
                continue;
            }
            TokenTree::Group(group) => words(group.stream(), found),
            TokenTree::Literal(literal) => {
                let text = match syn::Lit::new(literal.clone()) {
                    syn::Lit::Str(text) => text.value(),
                    syn::Lit::Char(c) => c.value().to_string(),
                    _ => String::new(),
                };
                if has_words(&text) {
                    found.push((literal.span().start().line, text));
                }
            }
            _ => {}
        }
        at = next;
    }
}

/// Every source of the crate.
fn sources(folder: &Path, found: &mut Vec<(PathBuf, String)>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else {
            let text = std::fs::read_to_string(&path).unwrap();
            found.push((path, text));
        }
    }
}

fn all_sources() -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    );
    assert!(!found.is_empty());
    found
}

#[test]
fn no_hard_coded_interface_text() {
    covers!("ARC-070", "ARC-074");
    let mut faults = Vec::new();
    for (file, source) in all_sources() {
        if SAMPLES.iter().any(|sample| file.ends_with(sample)) {
            continue;
        }
        let mut found = Vec::new();
        words(TokenStream::from_str(&source).unwrap(), &mut found);
        for (line, text) in found {
            faults.push(format!("{}:{line}: {text:?}", file.display()));
        }
    }
    assert!(
        faults.is_empty(),
        "text outside tr!:\n{}",
        faults.join("\n")
    );
}

#[test]
fn every_translation_call_is_well_formed() {
    covers!("ARC-070");
    for (file, source) in all_sources() {
        let (_, problems) = find_calls(&file.display().to_string(), &source).unwrap();
        assert!(problems.is_empty(), "{problems:#?}");
    }
}

#[test]
fn the_rule_on_words_finds_what_it_should_and_nothing_else() {
    covers!("ARC-070", "ARC-074");
    let source = r#"
        //! "Documentation"
        fn draw() {
            label("Hard-coded");
            label(tr!("Translated"));
            label(format!("{Name}-{at}"));
            label(format!("{} rows", 1));
            id("switcher-list");
            only('x');
            only('X');
        }
        #[cfg(test)]
        mod tests { const TEXT: &str = "Allowed in tests"; }
        const AFTER: &str = "two words";
    "#;
    let mut found = Vec::new();
    words(TokenStream::from_str(source).unwrap(), &mut found);
    let lines: Vec<usize> = found.iter().map(|(line, _)| *line).collect();
    assert_eq!(lines, [4, 7, 10, 14]);
}

/// The toolkit's style methods that come in numbered steps, such as `p_4`, which are its own
/// scale and not the design system's.
const STEPPED: [&str; 34] = [
    "p", "px", "py", "pt", "pb", "pl", "pr", "m", "mx", "my", "mt", "mb", "ml", "mr", "gap",
    "gap_x", "gap_y", "w", "h", "size", "min_w", "min_h", "max_w", "max_h", "top", "bottom",
    "left", "right", "inset", "border", "border_t", "border_b", "border_l", "border_r",
];

/// Its named steps, and its colors.
const NAMED: [&str; 19] = [
    ".rounded_sm(",
    ".rounded_md(",
    ".rounded_lg(",
    ".rounded_xl(",
    ".text_xs(",
    ".text_sm(",
    ".text_base(",
    ".text_lg(",
    ".text_xl(",
    ".shadow_sm(",
    ".shadow_md(",
    ".shadow_lg(",
    "rgb(",
    "rgba(",
    "hsla(",
    "gpui::white(",
    "gpui::black(",
    "Duration::from_millis(",
    "rems(",
];

/// What is wrong with a line of code, if anything.
fn fault(line: &str) -> Option<String> {
    if let Some(name) = NAMED.iter().find(|name| line.contains(**name)) {
        return Some((*name).to_owned());
    }
    if line.contains("0x") {
        return Some("0x".into());
    }
    for after in line.split("px(").skip(1) {
        let number: String = after
            .chars()
            .take_while(|c| c.is_ascii_digit() || matches!(c, '.' | '_'))
            .collect();
        if number.parse::<f32>().is_ok_and(|number| number != 0.0) {
            return Some(format!("px({number}"));
        }
    }
    line.split('.').skip(1).find_map(|call| {
        let (name, _) = call.split_once('(')?;
        let (stem, step) = name.rsplit_once('_')?;
        let stepped = STEPPED.contains(&stem) && step != "0" && step.parse::<u32>().is_ok();
        stepped.then(|| name.to_owned())
    })
}

/// The toolkit's builders that give assistive technology a text.
const TOLD: [&str; 5] = [
    "aria_label(",
    "aria_description(",
    "aria_keyshortcuts(",
    "aria_value(",
    "aria_placeholder(",
];

/// The builder in a line of code that would give assistive technology a text as it is.
fn untold(line: &str) -> Option<String> {
    let found = TOLD.iter().find(|name| line.contains(**name))?;
    Some((*found).to_owned())
}

/// Looks for what `fault` finds in the source files of `folder` but `without`.
fn scan(folder: &Path, without: &str, fault: fn(&str) -> Option<String>, found: &mut Vec<String>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            scan(&path, without, fault, found);
            continue;
        }
        if path.ends_with(without) {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let code = text
            .split("#[cfg(test)]\nmod tests")
            .next()
            .unwrap_or_default();
        for (number, line) in code.lines().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            if let Some(fault) = fault(line) {
                found.push(format!(
                    "{}:{}: {fault}",
                    path.display(),
                    number.saturating_add(1)
                ));
            }
        }
    }
}

#[test]
fn design_literals_only_in_the_theme() {
    covers!("UX-062");
    let mut found = Vec::new();
    scan(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        "theme.rs",
        fault,
        &mut found,
    );
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// Every text for assistive technology passes `semantics.rs`, which marks the characters that
/// would misrepresent it: no component can forget to.
#[test]
fn texts_reach_assistive_technology_through_one_file() {
    covers!("SEC-128");
    let mut found = Vec::new();
    scan(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        "semantics.rs",
        untold,
        &mut found,
    );
    assert!(found.is_empty(), "{}", found.join("\n"));
    assert!(untold(".when(on, |el| el.aria_description(text))").is_some());
    assert_eq!(untold(".aria_selected(on).described(text)"), None);
}

#[test]
fn the_scanner_finds_what_it_should_and_nothing_else() {
    covers!("UX-062");
    for bad in [
        ".p_4()",
        ".bg(rgb(1))",
        "px(12.0)",
        ".border_1()",
        "0xFF",
        ".rounded_md()",
        ".w(px(3.))",
    ] {
        assert!(fault(bad).is_some(), "{bad}");
    }
    for good in [
        ".top_0()",
        ".flex_1()",
        "px(0.0)",
        "px(width)",
        ".px(theme.space.s)",
        ".inset_0()",
        ".rounded_full()",
        "relative(1.0)",
    ] {
        assert_eq!(fault(good), None, "{good}");
    }
}
