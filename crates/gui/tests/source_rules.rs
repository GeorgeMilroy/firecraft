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
//!
//! `firecraft-ui-core` holds the words, the tokens and the numbers of every interface and names no
//! element, so it is held to more: no letter in a literal outside the macros, no number but 0 and
//! 1 and no color outside `tokens/`, and none of the ways out that an older interface had
//! ([`strict`]).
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

/// The part of `text` outside its `{...}` placeholders.
fn plain(text: &str) -> String {
    let mut depth = 0_u32;
    text.chars()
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
        .collect()
}

/// Whether `text` could be read by a person: it has a letter outside its placeholders and is
/// not an identifier.
fn has_words(text: &str) -> bool {
    let plain = plain(text);
    let identifier = plain
        .chars()
        .all(|c| c.is_ascii_graphic() && !c.is_ascii_uppercase());
    plain.chars().any(char::is_alphabetic) && !identifier && !NAMES.contains(&text)
}

fn is_punct(tree: Option<&TokenTree>, c: char) -> bool {
    matches!(tree, Some(TokenTree::Punct(p)) if p.as_char() == c)
}

/// Where the tokens go on after what is not read at `at`: an attribute, with the item it marks as
/// a test, or a call of one of [`SKIPPED_MACROS`]. None when what is there is read.
fn past(trees: &[TokenTree], at: usize) -> Option<usize> {
    let next = at.saturating_add(1);
    let after = at.saturating_add(2);
    // Up to the end of the first group that `ends` accepts, or to a semicolon.
    let through = |mut at: usize, ends: fn(Delimiter) -> bool| {
        while let Some(tree) = trees.get(at) {
            at = at.saturating_add(1);
            let body = matches!(tree, TokenTree::Group(g) if ends(g.delimiter()));
            if body || is_punct(Some(tree), ';') {
                break;
            }
        }
        at
    };
    match trees.get(at)? {
        TokenTree::Punct(pound) if pound.as_char() == '#' => {
            let group = if is_punct(trees.get(next), '!') {
                after
            } else {
                next
            };
            let Some(TokenTree::Group(attribute)) = trees.get(group) else {
                return None;
            };
            if attribute.delimiter() != Delimiter::Bracket {
                return None;
            }
            let at = group.saturating_add(1);
            let marks_a_test = attribute.stream().to_string().replace(' ', "") == "cfg(test)";
            Some(if marks_a_test {
                through(at, |delimiter| delimiter == Delimiter::Brace)
            } else {
                at
            })
        }
        TokenTree::Ident(name)
            if is_punct(trees.get(next), '!') && SKIPPED_MACROS.iter().any(|skip| name == skip) =>
        {
            Some(through(after, |_| true))
        }
        _ => None,
    }
}

/// The literals with words in `tokens`, with their lines.
fn words(tokens: TokenStream, found: &mut Vec<(usize, String)>) {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut at = 0_usize;
    while let Some(tree) = trees.get(at) {
        if let Some(on) = past(&trees, at) {
            at = on;
            continue;
        }
        match tree {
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
        at = at.saturating_add(1);
    }
}

/// The types whose constructors and constants are colors.
const COLORS: [&str; 5] = ["Color", "Color32", "Rgba", "Hsla", "Hsva"];

/// What the interface core may not hold, with the lines. `within` is what the tokens are enclosed
/// in, and `declares` says that the file declares design tokens, where their literals belong and
/// where an `ident!` may become a text, which is the name of a token.
fn strict(
    tokens: TokenStream,
    within: Delimiter,
    declares: bool,
    found: &mut Vec<(usize, String)>,
) {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let mut at = 0_usize;
    while let Some(tree) = trees.get(at) {
        let ahead = |by: usize| trees.get(at.saturating_add(by));
        if let TokenTree::Ident(name) = tree {
            let line = name.span().start().line;
            let calls = is_punct(ahead(1), '!');
            if calls && name == "data" {
                found.push((line, String::from("data!")));
            }
            let as_text = is_punct(ahead(3), '.')
                && matches!(ahead(4), Some(TokenTree::Ident(method)) if method == "as_str");
            if calls && name == "ident" && as_text && !declares {
                found.push((line, String::from("ident! as a text")));
            }
            let path = is_punct(ahead(1), ':') && is_punct(ahead(2), ':');
            if path && !declares && COLORS.iter().any(|color| name == color) {
                found.push((line, format!("{name}::")));
            }
        }
        if let Some(on) = past(&trees, at) {
            at = on;
            continue;
        }
        match tree {
            TokenTree::Group(group) => strict(group.stream(), group.delimiter(), declares, found),
            TokenTree::Literal(literal) => {
                // The length of an array or how often a value is repeated is no size.
                let before = at.checked_sub(1).and_then(|at| trees.get(at));
                let counts = within == Delimiter::Bracket && is_punct(before, ';');
                let is_token = |digits: &str| {
                    let value = digits.parse::<f64>().unwrap_or(f64::NAN);
                    !declares && !counts && value != 0.0 && value != 1.0
                };
                let has_letters = |text: &str| plain(text).chars().any(char::is_alphabetic);
                let is_fault = match syn::Lit::new(literal.clone()) {
                    syn::Lit::Str(text) => has_letters(&text.value()),
                    syn::Lit::Char(c) => c.value().is_alphabetic(),
                    syn::Lit::Int(number) => is_token(number.base10_digits()),
                    syn::Lit::Float(number) => is_token(number.base10_digits()),
                    _ => false,
                };
                if is_fault {
                    found.push((literal.span().start().line, literal.to_string()));
                }
            }
            _ => {}
        }
        at = at.saturating_add(1);
    }
}

/// Every source in `folder`.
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

/// Every source of the crate in `crates/name`.
fn sources_of(name: &str) -> Vec<(PathBuf, String)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut found = Vec::new();
    sources(&crates.join(name).join("src"), &mut found);
    assert!(!found.is_empty(), "no source of {name} was read");
    found
}

#[test]
fn no_hard_coded_interface_text() {
    covers!("ARC-070", "ARC-074");
    let mut faults = Vec::new();
    for (file, source) in sources_of("gui") {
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
    covers!("ARC-070", "ARC-071");
    for name in ["gui", "ui-core"] {
        let mut calls = 0_usize;
        for (file, source) in sources_of(name) {
            let (found, problems) = find_calls(&file.display().to_string(), &source).unwrap();
            assert!(problems.is_empty(), "{problems:#?}");
            calls = calls.saturating_add(found.len());
        }
        assert!(calls > 100, "only {calls} calls of tr! in {name}");
    }
}

/// The words and the numbers of the interface core come from the translation layer and from its
/// tokens.
#[test]
fn the_interface_core_holds_no_text_and_no_design_literal() {
    covers!("ARC-070", "ARC-074", "PRD-018", "UX-062");
    let mut faults = Vec::new();
    let mut declaring = 0_usize;
    for (file, source) in sources_of("ui-core") {
        // A module of tests in a folder or a file of its own.
        let mut parts = file.components().map(|part| part.as_os_str());
        if parts.any(|part| part == "tests" || part == "tests.rs") {
            continue;
        }
        let declares = file.components().any(|part| part.as_os_str() == "tokens");
        declaring = declaring.saturating_add(usize::from(declares));
        let tokens = TokenStream::from_str(&source).unwrap();
        let mut found = Vec::new();
        strict(tokens, Delimiter::None, declares, &mut found);
        for (line, what) in found {
            faults.push(format!("{}:{line}: {what}", file.display()));
        }
    }
    assert!(declaring > 0, "the tokens were not read");
    assert!(
        faults.is_empty(),
        "use tr! or a token from src/tokens instead:\n{}",
        faults.join("\n")
    );
}

#[test]
fn the_strict_rules_find_what_they_should_and_nothing_else() {
    covers!("ARC-070", "UX-062");
    let source = r#"
        //! "Documentation" of 12 things
        fn made() {
            let _ = "lower-case";
            let _ = tr!("Translated {n}", n = 12);
            let _ = format!("{name}: {}", ident!("id").as_str());
            let _ = ident!("fine");
            let _ = data!("Ada");
            let _ = 'x';
            let _ = 12.5;
            let _ = (0, 1_usize, 0.0, 1.0);
            let _: [u8; 4] = [0; 4];
            let _ = [0, 4];
            let _ = Color::BLACK;
            fn takes(_: Color) {}
        }
        #[cfg(test)]
        mod tests { const TEXT: &str = "Allowed in tests"; const N: u8 = 42; }
        const AFTER: u8 = 2;
    "#;
    let lines = |declares: bool| {
        let mut found = Vec::new();
        let tokens = TokenStream::from_str(source).unwrap();
        strict(tokens, Delimiter::None, declares, &mut found);
        found.iter().map(|(line, _)| *line).collect::<Vec<_>>()
    };
    assert_eq!(lines(false), [4, 6, 8, 8, 9, 10, 13, 14, 19]);
    assert_eq!(lines(true), [4, 8, 8, 9]);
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

/// The color types of the toolkit.
const TYPES: [&str; 2] = ["Hsla", "Rgba"];

/// The calls that change a color, or how strong something is drawn.
const MIXES: [&str; 7] = [
    "alpha",
    "blend",
    "fade_out",
    "grayscale",
    "mix",
    "opacity",
    "with_alpha",
];

/// The parts of a color.
const CHANNELS: [&str; 7] = ["a", "b", "g", "h", "l", "r", "s"];

/// What may fade, and in which file, since it is as strong as the theme has it once it stands
/// still: a dialog and a toast that open, and the dots of the spinner, one after the other.
const FADES: [(&str, &str); 3] = [
    ("dialog.rs", "el.opacity(shown)"),
    ("toast.rs", "el.opacity(shown)"),
    ("spinner.rs", "dot.opacity(FAINT+(1.0-FAINT)*lit)"),
];

/// The toolkit's own colors.
const TOOLKIT: [&str; 11] = [
    "black",
    "blue",
    "checkerboard",
    "green",
    "linear_gradient",
    "opaque_grey",
    "pattern_slash",
    "red",
    "transparent_white",
    "white",
    "yellow",
];

/// Where `tokens` make a color that is not one of the theme's as it is: a color type that is built,
/// a call that changes one, or a part of one that is set, however the code is laid out; one of the
/// toolkit's own colors, a color type under another name, and a color that something else is
/// converted to where it is named. `fades` are the calls that may fade in this file. A picture
/// is checked for its contrast (UX-064), and a color that is mixed on the way is easily one that
/// no picture shows.
fn mixed(tokens: TokenStream, fades: &[&str], found: &mut Vec<(usize, String)>) {
    let trees: Vec<TokenTree> = tokens.into_iter().collect();
    let text = |from: usize, to: usize| {
        let part = trees.get(from..to.min(trees.len())).unwrap_or_default();
        let part = part.iter().map(ToString::to_string).collect::<String>();
        part.replace(char::is_whitespace, "")
    };
    let mut at = 0_usize;
    while let Some(tree) = trees.get(at) {
        if let Some(on) = past(&trees, at) {
            at = on;
            continue;
        }
        let ahead = |by: usize| trees.get(at.saturating_add(by));
        let behind = |by: usize| at.checked_sub(by).and_then(|at| trees.get(at));
        let is_group = |tree: Option<&TokenTree>, delimiter: Delimiter| matches!(tree, Some(TokenTree::Group(group)) if group.delimiter() == delimiter);
        if let TokenTree::Group(group) = tree {
            mixed(group.stream(), fades, found);
        }
        if let TokenTree::Ident(name) = tree {
            let name_is = |names: &[&str]| names.iter().any(|it| name == it);
            let path = is_punct(ahead(1), ':') && is_punct(ahead(2), ':');
            let call = is_group(ahead(1), Delimiter::Parenthesis);
            let declared = matches!(behind(1), Some(TokenTree::Ident(word)) if word == "fn");
            let whole = text(at.saturating_sub(2), at.saturating_add(2));
            // A color that a function returns stands before the body of the function.
            let mut start = at;
            while start >= 3 && is_punct(trees.get(start.saturating_sub(1)), ':') {
                start = start.saturating_sub(3);
            }
            let before = |by: usize| start.checked_sub(by).and_then(|at| trees.get(at));
            let returned = is_punct(before(1), '>') && is_punct(before(2), '-');
            let built = is_group(ahead(1), Delimiter::Brace) && !returned;
            let sets = {
                let by = if is_punct(ahead(1), '=') { 1_usize } else { 2 };
                let is_operator = by == 1
                    || ['+', '-', '*', '/']
                        .iter()
                        .any(|it| is_punct(ahead(1), *it));
                let is_equal = is_punct(ahead(by.saturating_add(1)), '=');
                is_punct(behind(1), '.') && is_operator && is_punct(ahead(by), '=') && !is_equal
            };
            let is_word = |tree: Option<&TokenTree>, word: &str| matches!(tree, Some(TokenTree::Ident(name)) if name == word);
            let renamed =
                is_word(ahead(1), "as") || (is_punct(before(1), '=') && is_punct(ahead(1), ';'));
            // `let ink: Rgba = other.into();`
            let converted = is_punct(ahead(1), '=')
                && trees
                    .iter()
                    .skip(at)
                    .take_while(|tree| !is_punct(Some(*tree), ';'))
                    .any(|tree| is_word(Some(tree), "into") || is_word(Some(tree), "try_into"));
            let own = !declared && !is_punct(behind(1), '.') && (call || is_word(ahead(1), "as"));
            let is_fault = (name_is(&TYPES) && (path || built || renamed || converted))
                || (name_is(&MIXES) && call && !declared && !fades.contains(&whole.as_str()))
                || (name_is(&CHANNELS) && sets)
                || (name == "opacity" && sets)
                || (name_is(&TOOLKIT) && own);
            if is_fault {
                found.push((name.span().start().line, whole));
            }
        }
        at = at.saturating_add(1);
    }
}

/// The motion that a line of code begins and spec 006 does not know, if any. What moves lasts as
/// long as the theme says, 200 milliseconds at the most. The check of the contrast passes over what
/// is still fading (UX-064), so a fade must end. Only the spinner turns for longer, and it asks for
/// its frames itself, so that it asks for none out of view (ARC-043).
fn lasting(line: &str) -> Option<String> {
    if line.contains("request_animation_frame(") {
        return Some(line.trim().to_owned());
    }
    let (_, begun) = line.split_once("Animation::new(")?;
    let known = ["theme.motion)", "theme.motion_panel)"];
    let is_known = known.iter().any(|it| {
        let rest = begun.strip_prefix(it);
        rest.is_some_and(|rest| !rest.contains("repeat"))
    });
    (!is_known).then(|| line.trim().to_owned())
}

#[test]
fn what_moves_is_no_longer_than_the_motion_of_the_theme() {
    covers!("UX-062", "UX-064");
    let mut found = Vec::new();
    let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    scan(&sources, "spinner.rs", lasting, &mut found);
    assert!(found.is_empty(), "{}", found.join("\n"));
    let most = std::time::Duration::from_millis(200);
    assert!(firecraft_ui_core::tokens::motion::STANDARD <= most);
    assert!(firecraft_ui_core::tokens::motion::PANEL <= most);
    for bad in [
        "Animation::new(Duration::from_secs(5)),",
        "Animation::new(theme.toast_stays),",
        "Animation::new(theme.motion_panel).repeat(),",
        "Animation::new(theme.spinner_turn).repeat(),",
        "window.request_animation_frame();",
    ] {
        assert!(lasting(bad).is_some(), "{bad}");
    }
    assert_eq!(lasting("Animation::new(theme.motion_panel),"), None);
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

#[test]
fn a_component_takes_its_colors_from_the_theme_as_they_are() {
    covers!("UX-062", "UX-064");
    let in_file = |file: &Path, source: &str| {
        let fades = FADES.iter().filter(|(name, _)| file.ends_with(name));
        let fades: Vec<&str> = fades.map(|(_, fade)| *fade).collect();
        let mut found = Vec::new();
        mixed(TokenStream::from_str(source).unwrap(), &fades, &mut found);
        found
    };
    let in_code = |source: &str| in_file(Path::new("table.rs"), source);
    let mut faults = Vec::new();
    for (file, source) in sources_of("gui") {
        if file.ends_with("theme.rs") {
            continue;
        }
        for (line, what) in in_file(&file, &source) {
            faults.push(format!("{}:{line}: {what}", file.display()));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
    for bad in [
        "el.text_color(c.text.opacity(0.5))",
        "let ink = c.accent.blend(c.wash);",
        "let ink = c\n.accent\n.blend\n(c.wash);",
        "let ink = Rgba { a: 0.5, ..c.text };",
        "let ink = Rgba\n{\na: 0.5,\n..c.text\n};",
        "let ink = gpui::Hsla { a: 0.5, ..ink };",
        "el.bg(Hsla::from(c.text))",
        "el.bg(gpui::Hsla::from(c.text))",
        "div().opacity(shown)",
        "div()\n.opacity(\nshown,\n)",
        "bar.muted.a = 0.9;",
        "bar.muted\n.a\n*= 0.9;",
        "let ink = color::mix(c.text, c.canvas, 0.5);",
        "let ink = mix(\nc.text,\nc.canvas,\n0.5);",
        "fn ink() -> Rgba { Rgba { a: 0.5, ..c.text } }",
        "el.bg(gpui::red())",
        "el.bg(opaque_grey(0.5, 1.0))",
        "use gpui::{div, black as ink};",
        "use gpui::Rgba as Paint;",
        "type Paint = gpui::Rgba;",
        "let ink: Rgba = raw.into();",
        "let shown = 0.3; el.opacity(shown)",
        "el.style().opacity = Some(0.3);",
    ] {
        assert_eq!(in_code(bad).len(), 1, "{bad}: {:?}", in_code(bad));
    }
    for good in [
        "fn ink(&self, theme: &Theme) -> Rgba { theme.colors.text }",
        "fn ink(&self, theme: &Theme) -> gpui::Rgba { theme.colors.text }",
        "let is_clear = ink.a == 0.0;",
        "el.text_color(c.text)",
        "let ink: Rgba = c.text;",
        "#[cfg(test)] mod tests { fn ink() { c.text.opacity(0.5); } }",
    ] {
        assert_eq!(in_code(good), [], "{good}");
    }
    let fade = "el\n.opacity(shown)";
    assert_eq!(in_file(Path::new("dialog.rs"), fade), []);
    assert_eq!(in_file(Path::new("spinner.rs"), fade).len(), 1);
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
