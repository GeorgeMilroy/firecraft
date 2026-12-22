//! Every color, size, spacing, radius and duration comes from the theme (UX-062): no source file
//! but `theme.rs` holds one as a literal. And every text for assistive technology goes through
//! `semantics.rs` (SEC-128).
#![allow(clippy::unwrap_used, reason = "tests")]

use std::path::Path;

use firecraft_testkit::covers;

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
