//! What the files of the web build may hold besides their structure (SEC-070, SEC-071): the
//! page's bytes, the grammar of its style, and the custom sections of the module.
//!
//! Each is a rule the page or the module meets today and that keeps a way of loading or
//! decoding something out: an encoding a browser could sniff differently, a URL named in CSS, a
//! source map named in the module.

/// How far into the page a browser looks for `<meta charset>` before it guesses (WHATWG HTML,
/// "prescan a byte stream to determine its encoding": the first 1024 bytes).
pub const CHARSET_WINDOW: usize = 1024;

/// What is wrong with the page's bytes, if anything: they must be ASCII, with no control
/// character other than tab and line feed. A byte above ASCII would be read according to an
/// encoding the browser chooses; ESC (0x1B) starts the escape sequences by which a browser could
/// take the page for ISO-2022-JP; the other controls have no place in it.
pub fn page_bytes(page: &[u8]) -> Option<String> {
    let (offset, byte) = page
        .iter()
        .enumerate()
        .find(|(_, byte)| !(matches!(byte, b'\t' | b'\n') || (0x20..0x7f).contains(*byte)))?;
    Some(match byte {
        0x1b => format!("the page holds ESC (0x1B) at byte {offset}"),
        0x80.. => format!("the page holds a byte above ASCII (0x{byte:02X}) at byte {offset}"),
        _ => format!("the page holds the control character 0x{byte:02X} at byte {offset}"),
    })
}

/// The CSS functions the style may call. Every other function is refused, and with it each way
/// CSS has to name a URL (`url(`, `src(`, `image-set(`, `image(`, `cross-fade(`, …).
const STYLE_FUNCTIONS: &[&str] = &["inset"];

/// What is wrong with the page's style, if anything. It is accepted only in the small form the
/// page uses: rules of the form `selector, selector { name: value; … }`, where a selector is a
/// lower-case name, `#id` or `.class` (letters, digits, `-`), a property name is lower-case
/// letters and `-`, and a value is lower-case letters, digits, space, `.`, `,`, `%`, `/`, `-` and
/// `#`, with calls only to [`STYLE_FUNCTIONS`] and no nesting. No at-rule (`@import`,
/// `@font-face`), no escape (`\`), no string, no comment and no other character can occur, so
/// nothing in it can name a URL or be read in two ways.
pub fn style(css: &str) -> Option<String> {
    let space = |c: char| matches!(c, ' ' | '\n');
    let mut rest = css.trim_matches(space);
    while !rest.is_empty() {
        let Some((selectors, after)) = rest.split_once('{') else {
            return Some(format!("a rule without `{{`: {rest:?}"));
        };
        for selector in selectors.split(',') {
            let selector = selector.trim_matches(space);
            let name = selector.strip_prefix(['#', '.']).unwrap_or(selector);
            let valid = name.starts_with(|c: char| c.is_ascii_lowercase())
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
            if !valid {
                return Some(format!("the selector {selector:?}"));
            }
        }
        let Some((body, after)) = after.split_once('}') else {
            return Some(format!("a rule without `}}`: {after:?}"));
        };
        for declaration in body.split(';') {
            let declaration = declaration.trim_matches(space);
            if declaration.is_empty() {
                continue;
            }
            let Some((name, value)) = declaration.split_once(':') else {
                return Some(format!("the declaration {declaration:?}"));
            };
            let name = name.trim_matches(space);
            let valid =
                !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c == '-');
            if !valid {
                return Some(format!("the property {name:?}"));
            }
            if let Some(problem) = style_value(value.trim_matches(space)) {
                return Some(format!("the value of {name}: {problem}"));
            }
        }
        rest = after.trim_matches(space);
    }
    None
}

fn style_value(value: &str) -> Option<String> {
    let mut word = String::new();
    let mut open = false;
    for c in value.chars() {
        match c {
            '(' => {
                if open || !STYLE_FUNCTIONS.contains(&word.as_str()) {
                    return Some(format!("the call `{word}(` in {value:?}"));
                }
                open = true;
            }
            ')' if open => open = false,
            c if c.is_ascii_lowercase() || c == '-' => {
                word.push(c);
                continue;
            }
            c if c.is_ascii_digit() || matches!(c, ' ' | '.' | ',' | '%' | '/' | '#') => {}
            other => return Some(format!("the character {other:?} in {value:?}")),
        }
        word.clear();
    }
    open.then(|| format!("an unclosed call in {value:?}"))
}

/// The custom sections a module may carry: the names of functions, the tools that made it, and
/// the features it was built with. Any other (`sourceMappingURL`, `external_debug_info`, one a
/// tool adds later) is refused: a source map would make a browser's developer tools fetch a URL,
/// and debug information names paths.
pub const ALLOWED_SECTIONS: &[&str] = &["name", "producers", "target_features"];

/// An unsigned LEB128 number of at most 32 bits at `*at`, which is moved past it.
fn leb128(bytes: &[u8], at: &mut usize) -> Option<u32> {
    let mut value = 0_u32;
    for shift in [0_u32, 7, 14, 21, 28] {
        let byte = *bytes.get(*at)?;
        *at = at.checked_add(1)?;
        let bits = u32::from(byte & 0x7f);
        if shift == 28 && bits > 0x0f {
            return None;
        }
        value |= bits.checked_shl(shift)?;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// The names of the custom sections of a WebAssembly module, read from its section headers.
pub fn custom_sections(module: &[u8]) -> Result<Vec<String>, String> {
    let malformed = |what: &str| format!("the module is malformed: {what}");
    if module.get(..8) != Some(b"\0asm\x01\0\0\0".as_slice()) {
        return Err(malformed(
            "it does not start with the magic number and version 1",
        ));
    }
    let mut names = Vec::new();
    let mut at = 8_usize;
    while at < module.len() {
        let id = module
            .get(at)
            .copied()
            .ok_or_else(|| malformed("no section id"))?;
        at = at.saturating_add(1);
        let size = leb128(module, &mut at).ok_or_else(|| malformed("a section size"))?;
        let size = usize::try_from(size).map_err(|_| malformed("a section size"))?;
        let end = at
            .checked_add(size)
            .filter(|end| *end <= module.len())
            .ok_or_else(|| malformed("a section runs past the end"))?;
        if id == 0 {
            let mut name_at = at;
            let length = leb128(module, &mut name_at).ok_or_else(|| malformed("a name"))?;
            let length = usize::try_from(length).map_err(|_| malformed("a name"))?;
            let name = name_at
                .checked_add(length)
                .filter(|name_end| *name_end <= end)
                .and_then(|name_end| module.get(name_at..name_end))
                .ok_or_else(|| malformed("a custom section's name runs past it"))?;
            names.push(String::from_utf8_lossy(name).into_owned());
        }
        at = end;
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::{custom_sections, page_bytes, style};
    use firecraft_testkit::covers;

    #[test]
    fn the_page_is_ascii_without_controls_or_escape() {
        covers!("SEC-070");
        assert_eq!(page_bytes(b"<p>\tA\n</p>"), None);
        for (bad, says) in [
            (b"<p>\x1b$B</p>".as_slice(), "ESC (0x1B) at byte 3"),
            ("<p>caf\u{e9}</p>".as_bytes(), "above ASCII (0xC3)"),
            (b"<p>\x0c</p>".as_slice(), "control character 0x0C"),
            (b"<p>\x0b</p>".as_slice(), "control character 0x0B"),
            (b"<p>\x7f</p>".as_slice(), "control character 0x7F"),
        ] {
            let problem = page_bytes(bad).unwrap_or_default();
            assert!(problem.contains(says), "{problem:?} for {bad:?}");
        }
    }

    #[test]
    fn the_style_is_read_only_in_the_form_the_page_uses() {
        covers!("SEC-071");
        let page_style = "\nhtml, body { margin: 0; width: 100%; height: 100%; overflow: hidden; }\n\
                          #fc-canvas { position: absolute; inset: 0; display: block; }\n\
                          .fc-assistive { clip-path: inset(50%); white-space: nowrap; border: 0; }\n\
                          .fc-message { margin: 2rem; font: 1rem/1.5 system-ui, sans-serif; }\n";
        assert_eq!(style(page_style), None);
        for bad in [
            "p { background: url(//evil.example/i.png) }",
            "p { background: URL(x) }",
            "p { background: image-set(\"x.png\" 1x) }",
            "p { background: src(x) }",
            "p { background: u\\72l(x) }",
            "p { background: inset(inset(1px)) }",
            "@import 'x.css';",
            "@font-face { src: x }",
            "p { color: red } /* x */",
            "p { content: 'x' }",
            "p::before { color: red }",
            "p[a] { color: red }",
            "p { color: red",
            "p { Color: red }",
            "p { color: red !important }",
            "p\t{ color: red }",
        ] {
            assert!(style(bad).is_some(), "{bad:?} was accepted");
        }
    }

    #[test]
    fn reads_the_names_of_the_custom_sections() {
        covers!("SEC-071");
        let mut module = b"\0asm\x01\0\0\0".to_vec();
        // A type section, then the custom sections `name` and `sourceMappingURL`.
        module.extend_from_slice(&[1, 1, 0]);
        module.extend_from_slice(&[0, 5, 4]);
        module.extend_from_slice(b"name");
        module.extend_from_slice(&[0, 0x92, 0x00, 16]);
        module.extend_from_slice(b"sourceMappingURL");
        module.extend_from_slice(&[4]);
        assert_eq!(
            custom_sections(&module).unwrap(),
            ["name", "sourceMappingURL"]
        );
        for bad in [
            b"\0asm\x02\0\0\0".to_vec(),
            [b"\0asm\x01\0\0\0".as_slice(), &[0, 9, 4]].concat(),
            [b"\0asm\x01\0\0\0".as_slice(), &[0, 2, 9, b'x']].concat(),
            [
                b"\0asm\x01\0\0\0".as_slice(),
                &[1, 0xff, 0xff, 0xff, 0xff, 0x7f],
            ]
            .concat(),
        ] {
            assert!(custom_sections(&bad).is_err(), "{bad:?}");
        }
    }
}
