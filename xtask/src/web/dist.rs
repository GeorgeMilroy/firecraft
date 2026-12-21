//! The files of the web build, finished after Trunk (SEC-070, SEC-071, SEC-072).
//!
//! Trunk names files by a hash taken before `wasm-opt` and minification run, puts integrity
//! values only on its preload links, and its loader fetches the module with none (KC-203).
//! [`finish`] therefore takes Trunk's output as it is and, from the final bytes, names the module
//! and the script by their SHA-256, rewrites the script's reference to the module, and replaces
//! Trunk's loader and preload links with its own three elements, in this order ([`scripts`]):
//!
//! - an import map whose `integrity` section holds the script's integrity value, so that every
//!   fetch of the script as a module, by the preload or by `import()`, is checked, in browsers
//!   that read that section (all supported ones); one that does not ignores it;
//! - one `modulepreload` link for the script, with its integrity value, so that the browser's
//!   module map holds the checked script when the loader imports it;
//! - the loader ([`loader`]), which fetches the module with its integrity value, so that a
//!   changed module is refused, and imports the script. The module is fetched once: there is no
//!   preload of it, which Chromium would not reuse for a fetch with an integrity value. If either
//!   fails before the app has said anything itself, the loader takes the canvas away and shows the
//!   page's static message, which needs no Rust code; if the app has already marked the page
//!   (it started, failed, refused or crashed), its own message stays the only one;
//!
//! and writes the content security policy straight after `<meta charset>`, with the hashes of the
//! import map, the loader and the inline style.
//!
//! The page's tab icon, a PNG of the generated app icon that Trunk copies as it is, is named by
//! the SHA-256 of its bytes in the same way, and Trunk's icon link is replaced by one written here
//! ([`icon_link`]). A browser offers no integrity check for an icon: what stands in for one is
//! that the name holds the hash of the bytes served and that [`verify`] compares the page's one
//! icon link, byte for byte, with the one written for that file. The policy admits it through
//! `img-src 'self'`; the header form a host sends names it by its exact URL.
//!
//! [`verify`] then judges the files alone, by its own reading of the page (see [`html`]): it
//! recomputes the names, the integrity values, the three elements above (compared byte for
//! byte), the icon link (compared byte for byte), and the policy, and checks where the policy
//! stands, the page's bytes, its style, the module's custom sections, that the icon is a PNG,
//! and that nothing in the page refers to another origin or to the icon other than its link. It
//! checks that the files agree with one another and with what this program writes; it cannot
//! tell a build that someone changed and then made consistent again, which only the published
//! hashes of a release can (SEC-073).
//!
//! Both are pure functions over the directory's files, so that the tests use small fixtures.

use std::collections::BTreeMap;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use sha2::{Digest as _, Sha256, Sha384};

use super::content;
use super::html::{self, Document, Element};
use super::policy::{self, Hosts};

/// The page.
pub const PAGE: &str = "index.html";
/// How many hexadecimal digits of the SHA-256 go into a file name: 64 bits, enough that two
/// builds do not share a name; the integrity values carry the full hash.
const NAME_HASH_DIGITS: usize = 16;
const MODULE_SUFFIX: &str = "_bg.wasm";
const SCRIPT_SUFFIX: &str = ".js";
/// The tab icon: a PNG, the one image of the build.
const ICON_SUFFIX: &str = ".png";
/// The signature every PNG file starts with (PNG specification, section 5.2).
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
/// The `id` of the canvas and of the static message in `apps/firecraft-web/index.html`, and the
/// marks the page ends with (`crates/platform-web/src/page.rs`).
const CANVAS_ID: &str = "fc-canvas";
const UNAVAILABLE_ID: &str = "fc-unavailable";
const FAILED_MARK: &str = "data-fc-failed";
/// The marks by which the app has said how it ended, as `crates/platform-web/src/page.rs` sets
/// them: after one of them, the loader shows nothing of its own.
const OUTCOME_MARKS: &[&str] = &[
    "data-fc-started",
    FAILED_MARK,
    "data-fc-refused",
    "data-fc-crashed",
];
/// Where the loader keeps why loading failed (at most 200 characters), for the smoke tests'
/// failure messages; nothing reads it otherwise.
const LOAD_ERROR_MARK: &str = "data-fc-load-error";
/// The elements the built page holds and the attributes each may carry: an allow-list, taken from
/// the page as `cargo xtask wasm` writes it. Any other element or attribute fails [`verify`], so
/// that nothing the build does not write (an attribute that fetches, pings, navigates, reports or
/// changes the referrer, an event handler, an inline style) can pass unnoticed. Of these
/// attributes only `href` names a URL, and it must name a file of the build.
const ALLOWED_ELEMENTS: &[(&str, &[&str])] = &[
    // The document; `lang` names its language.
    ("html", &["lang"]),
    // The head, written out so that its end is where the page says.
    ("head", &[]),
    // The character set (first in the head), the policy (`http-equiv` and `content`), and the
    // named settings of `META_NAMES`, each with its one `content`.
    ("meta", &["charset", "http-equiv", "name", "content"]),
    // The tab's title.
    ("title", &[]),
    // The page's one inline style, admitted by its hash.
    ("style", &[]),
    // The tab icon (`rel`, `type`, `href`) and the script's preload (`rel`, `href`,
    // `crossorigin`, `integrity`); each is compared byte for byte with what the build writes.
    ("link", &["rel", "type", "href", "crossorigin", "integrity"]),
    // The import map and the loader, inline, each admitted by its hash.
    ("script", &["type"]),
    // The body.
    ("body", &[]),
    // The status paragraph for assistive technology and the static message the loader shows:
    // `id` for the code that finds them, `class` for the style, `role` for assistive
    // technology, `hidden` until the message is shown.
    ("p", &["id", "class", "role", "hidden"]),
    // The canvas the app draws on, found by its `id`.
    ("canvas", &["id"]),
];

/// The `meta` elements with a `name`, and the one `content` each may have.
const META_NAMES: &[(&str, &str)] = &[
    // The page is laid out at the width of a phone's screen, at its own scale.
    ("viewport", "width=device-width, initial-scale=1"),
    // No request of the page sends the page's address.
    ("referrer", "no-referrer"),
    // The browser draws its own parts of the page in the light or the dark scheme.
    ("color-scheme", "light dark"),
];

/// The one attribute of [`ALLOWED_ELEMENTS`] that names a URL.
const URL_ATTRIBUTE: &str = "href";

/// Why `element` breaks the allow-list of [`ALLOWED_ELEMENTS`] and [`META_NAMES`], if it does;
/// one message per attribute, each naming the element and the attribute.
fn not_allowed(element: &Element) -> Vec<String> {
    let shown = |attribute: &str, value: &Option<String>| match value {
        Some(value) => format!("<{} {attribute}=\"{value}\">", element.name),
        None => format!("<{} {attribute}>", element.name),
    };
    let what = |attribute: &str| {
        if attribute.starts_with("on") {
            " (an inline event handler)"
        } else if attribute == "style" {
            " (an inline style)"
        } else if attribute == "srcdoc" {
            " (a document inside the page)"
        } else {
            ""
        }
    };
    let Some((_, allowed)) = ALLOWED_ELEMENTS
        .iter()
        .find(|(name, _)| *name == element.name)
    else {
        let mut problems: Vec<String> = element
            .attributes
            .iter()
            .map(|(attribute, value)| {
                format!(
                    "{}{} is not admitted: the page has no <{}> element",
                    shown(attribute, value),
                    what(attribute),
                    element.name
                )
            })
            .collect();
        if problems.is_empty() {
            problems.push(format!(
                "<{}> is not admitted: the page has no such element",
                element.name
            ));
        }
        return problems;
    };
    let mut problems: Vec<String> = element
        .attributes
        .iter()
        .filter(|(attribute, _)| !allowed.contains(&attribute.as_str()))
        .map(|(attribute, value)| {
            format!(
                "{}{} is not admitted: <{}> carries only {allowed:?}",
                shown(attribute, value),
                what(attribute),
                element.name
            )
        })
        .collect();
    if element.name == "meta" {
        let mut keys: Vec<&str> = element
            .attributes
            .iter()
            .map(|(attribute, _)| attribute.as_str())
            .collect();
        keys.sort_unstable();
        let fits = match keys.as_slice() {
            ["charset"] => true,
            ["content", "http-equiv"] => is_policy(element),
            ["content", "name"] => {
                let name = element.get("name").unwrap_or("");
                let content = element.get("content").unwrap_or("");
                META_NAMES
                    .iter()
                    .any(|(known, value)| known.eq_ignore_ascii_case(name) && *value == content)
            }
            _ => false,
        };
        if !fits {
            let written: Vec<String> = element
                .attributes
                .iter()
                .map(|(attribute, value)| match value {
                    Some(value) => format!(" {attribute}=\"{value}\""),
                    None => format!(" {attribute}"),
                })
                .collect();
            problems.push(format!(
                "<meta{}> is not admitted: a meta element is the character set, the policy, or \
                 one of {:?} with its content",
                written.concat(),
                META_NAMES
            ));
        }
    }
    problems
}

/// What the script may not hold: a comment naming a source map, which a browser's developer tools
/// would fetch.
const SOURCE_MAP_MARK: &str = "sourcemappingurl";

/// The files of the build directory by name. The directory is flat.
pub type Files = BTreeMap<String, Vec<u8>>;

pub fn sha256_base64(bytes: &[u8]) -> String {
    BASE64.encode(Sha256::digest(bytes))
}

/// `sha384-<base64>`, as an integrity value holds it.
fn integrity(bytes: &[u8]) -> String {
    format!("sha384-{}", BASE64.encode(Sha384::digest(bytes)))
}

/// The name hash: the first [`NAME_HASH_DIGITS`] hexadecimal digits of the SHA-256.
fn name_hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .take(NAME_HASH_DIGITS / 2)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Whether a file name can stand in a URL, a JavaScript string and JSON as it is: letters,
/// digits, `.`, `_` and `-`.
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The inline loader for these files: see the module documentation.
pub fn loader(script: &str, module: &str, module_integrity: &str) -> String {
    let outcomes = OUTCOME_MARKS
        .iter()
        .map(|mark| format!("'{mark}'"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "\nconst wasm = fetch('/{module}', {{ integrity: '{module_integrity}' }});\n\
         import('/{script}')\n\
         \x20 .then(({{ default: init }}) => init({{ module_or_path: wasm }}))\n\
         \x20 .catch((error) => {{\n\
         \x20   const root = document.documentElement;\n\
         \x20   root.setAttribute('{LOAD_ERROR_MARK}', String(error).slice(0, 200));\n\
         \x20   if ([{outcomes}].some((mark) => root.hasAttribute(mark))) return;\n\
         \x20   document.getElementById('{CANVAS_ID}')?.remove();\n\
         \x20   document.getElementById('{UNAVAILABLE_ID}')?.removeAttribute('hidden');\n\
         \x20   root.setAttribute('{FAILED_MARK}', '');\n\
         \x20 }});\n"
    )
}

/// The text of the import map: the script's integrity value, for every fetch of it.
pub fn import_map(script: &str, script_integrity: &str) -> String {
    format!("{{\"integrity\":{{\"/{script}\":\"{script_integrity}\"}}}}")
}

/// The page's one icon link, as [`finish`] writes it for the icon named `icon`, and as [`verify`]
/// requires it byte for byte.
pub fn icon_link(icon: &str) -> String {
    format!(
        "<link rel=\"icon\" type=\"image/png\" href=\"/{}\">",
        html::escape(icon)
    )
}

/// The import map, the preload link and the loader for these files, as [`finish`] writes them
/// in place of Trunk's loader; and the texts of the two scripts, whose hashes the policy holds.
struct Scripts {
    block: String,
    map: String,
    loader: String,
}

fn scripts(script: &str, script_bytes: &[u8], module: &str, module_bytes: &[u8]) -> Scripts {
    let script_integrity = integrity(script_bytes);
    let map = import_map(script, &script_integrity);
    let loader = loader(script, module, &integrity(module_bytes));
    let block = format!(
        "<script type=\"importmap\">{map}</script>\n\
         <link rel=\"modulepreload\" href=\"/{}\" crossorigin=\"anonymous\" integrity=\"{}\">\n\
         <script type=\"module\">{loader}</script>",
        html::escape(script),
        html::escape(&script_integrity)
    );
    Scripts { block, map, loader }
}

/// The page, the generated script, the module and the icon of a build directory.
struct Parts<'a> {
    page: &'a str,
    script: (&'a str, &'a [u8]),
    module: (&'a str, &'a [u8]),
    icon: (&'a str, &'a [u8]),
}

/// Finds the four files, and refuses any other: a file this program does not name and admit
/// would be served without a hash in its name or a place in the policy.
fn parts(files: &Files) -> Result<Parts<'_>, String> {
    let mut page = None;
    let mut scripts = Vec::new();
    let mut modules = Vec::new();
    let mut icons = Vec::new();
    for (name, bytes) in files {
        if !plain_name(name) {
            return Err(format!(
                "the file name {name:?} holds a character other than a letter, a digit, `.`, `_` \
                 or `-`"
            ));
        }
        if name == PAGE {
            page = Some(std::str::from_utf8(bytes).map_err(|_| format!("{PAGE} is not UTF-8"))?);
        } else if name.ends_with(MODULE_SUFFIX) {
            modules.push((name.as_str(), bytes.as_slice()));
        } else if name.ends_with(SCRIPT_SUFFIX) {
            scripts.push((name.as_str(), bytes.as_slice()));
        } else if name.ends_with(ICON_SUFFIX) {
            icons.push((name.as_str(), bytes.as_slice()));
        } else {
            return Err(format!(
                "unexpected file {name} in the build: only {PAGE}, one script, one \
                 WebAssembly module and one PNG icon are named and admitted by `cargo xtask wasm`"
            ));
        }
    }
    let page = page.ok_or_else(|| format!("the build has no {PAGE}"))?;
    match (scripts.as_slice(), modules.as_slice(), icons.as_slice()) {
        ([script], [module], [icon]) => Ok(Parts {
            page,
            script: *script,
            module: *module,
            icon: *icon,
        }),
        _ => Err(format!(
            "the build must hold one script, one WebAssembly module and one PNG icon; it holds \
             {}, {} and {}",
            scripts.len(),
            modules.len(),
            icons.len()
        )),
    }
}

/// The part of a name before `_bg.wasm` or `.js`, and before any hash Trunk or an earlier run put
/// there: `firecraft-web` for `firecraft-web-0123456789abcdef_bg.wasm`.
fn stem<'a>(name: &'a str, suffix: &str) -> &'a str {
    let base = name.strip_suffix(suffix).unwrap_or(name);
    match base.rsplit_once('-') {
        Some((stem, hash))
            if hash.len() == NAME_HASH_DIGITS && hash.chars().all(|c| c.is_ascii_hexdigit()) =>
        {
            stem
        }
        _ => base,
    }
}

/// Replaces every quoted occurrence of `old` (in single or double quotes) with `new`, and fails
/// if there is none: a reference that is not rewritten would point at a file that is gone.
fn rename(text: &str, old: &str, new: &str, what: &str) -> Result<String, String> {
    let mut count = 0_usize;
    let mut result = text.to_owned();
    for quote in ['"', '\''] {
        for prefix in ["", "/"] {
            let from = format!("{quote}{prefix}{old}{quote}");
            count = count.saturating_add(result.matches(&from).count());
            result = result.replace(&from, &format!("{quote}{prefix}{new}{quote}"));
        }
    }
    if count == 0 {
        Err(format!("{what} does not name {old}"))
    } else {
        Ok(result)
    }
}

/// Whether `element` is a content security policy.
fn is_policy(element: &Element) -> bool {
    element.name == "meta"
        && element
            .get("http-equiv")
            .is_some_and(|value| value.eq_ignore_ascii_case("content-security-policy"))
}

fn is_charset(element: &Element) -> bool {
    element.name == "meta"
        && element
            .get("charset")
            .is_some_and(|value| value.eq_ignore_ascii_case("utf-8"))
}

fn named<'a>(document: &'a Document, name: &str) -> Vec<&'a Element> {
    document
        .elements()
        .filter(|element| element.name == name)
        .collect()
}

/// The links whose `rel` names an icon of any kind (`icon`, `shortcut icon`, `apple-touch-icon`
/// and the like): each is a fetch of an image the page asks for.
fn icon_links(document: &Document) -> Vec<&Element> {
    named(document, "link")
        .into_iter()
        .filter(|link| {
            link.get("rel").is_some_and(|rel| {
                rel.split_ascii_whitespace()
                    .any(|word| word.to_ascii_lowercase().contains("icon"))
            })
        })
        .collect()
}

/// The policy for a page whose import map, loader and style are these texts.
fn expected_policy(hosts: &Hosts, map: &str, loader: &str, style: &str) -> String {
    policy::policy(
        hosts,
        &[
            &sha256_base64(map.as_bytes()),
            &sha256_base64(loader.as_bytes()),
        ],
        &sha256_base64(style.as_bytes()),
    )
}

/// Finishes Trunk's output: see the module documentation.
pub fn finish(files: &Files, hosts: &Hosts) -> Result<Files, String> {
    let parts = parts(files)?;
    let document = html::read(parts.page).map_err(|problem| format!("{PAGE}: {problem}"))?;
    let head = document.head();
    let charset = head
        .first()
        .filter(|element| is_charset(element))
        .ok_or_else(|| {
            format!("the head of {PAGE} does not start with <meta charset=\"utf-8\">")
        })?;
    if document.elements().any(is_policy) {
        return Err(format!("{PAGE} already has a content security policy"));
    }
    let (old_module, module) = parts.module;
    let (old_script, script) = parts.script;
    let (old_icon, icon) = parts.icon;

    // Trunk's icon link: the one link that asks for an icon, to the icon it copied.
    let trunk_icon = match icon_links(&document).as_slice() {
        [link] if link.get("href") == Some(format!("/{old_icon}").as_str()) => *link,
        _ => {
            return Err(format!(
                "{PAGE} does not hold Trunk's icon link as one <link rel=\"icon\"> to \
                 /{old_icon}"
            ));
        }
    };

    // Trunk's loader: the one inline module script, which names both files.
    let trunk_loader = match named(&document, "script").as_slice() {
        [script]
            if !script.has("src")
                && script.get("type") == Some("module")
                && script
                    .text_in(parts.page)
                    .contains(&format!("'/{old_script}'"))
                && script
                    .text_in(parts.page)
                    .contains(&format!("'/{old_module}'")) =>
        {
            *script
        }
        _ => {
            return Err(format!(
                "{PAGE} does not hold Trunk's loader as one inline module script that names \
                 /{old_script} and /{old_module}"
            ));
        }
    };
    let style = match named(&document, "style").as_slice() {
        [style] => style.text_in(parts.page),
        styles => {
            return Err(format!(
                "{PAGE} must hold one inline style; it holds {}",
                styles.len()
            ));
        }
    };

    let new_module = format!(
        "{}-{}{MODULE_SUFFIX}",
        stem(old_module, MODULE_SUFFIX),
        name_hash(module)
    );
    let script = std::str::from_utf8(script).map_err(|_| format!("{old_script} is not UTF-8"))?;
    let script = rename(script, old_module, &new_module, old_script)?;
    let new_script = format!(
        "{}-{}{SCRIPT_SUFFIX}",
        stem(old_script, SCRIPT_SUFFIX),
        name_hash(script.as_bytes())
    );
    let new_icon = format!(
        "{}-{}{ICON_SUFFIX}",
        stem(old_icon, ICON_SUFFIX),
        name_hash(icon)
    );
    let written = scripts(&new_script, script.as_bytes(), &new_module, module);
    let policy = expected_policy(hosts, &written.map, &written.loader, style);

    // The edits, as byte ranges of the page and what replaces them.
    let mut edits: Vec<(usize, usize, String)> = vec![
        (
            charset.end,
            charset.end,
            format!(
                "\n<meta http-equiv=\"Content-Security-Policy\" content=\"{}\">",
                html::escape(&policy)
            ),
        ),
        (trunk_loader.start, trunk_loader.close, written.block),
        (trunk_icon.start, trunk_icon.close, icon_link(&new_icon)),
    ];
    for link in named(&document, "link") {
        let preload = matches!(link.get("rel"), Some("preload" | "modulepreload"));
        let href = link.get("href").unwrap_or("");
        if preload && (href == format!("/{old_script}") || href == format!("/{old_module}")) {
            edits.push((link.start, link.close, String::new()));
        }
    }
    edits.sort_by_key(|(start, _, _)| std::cmp::Reverse(*start));
    let mut page = parts.page.to_owned();
    for (start, end, text) in edits {
        if page.get(start..end).is_none() {
            return Err(format!(
                "{PAGE}: an edit at bytes {start}..{end} is out of range"
            ));
        }
        page.replace_range(start..end, &text);
    }

    let mut finished = Files::new();
    finished.insert(new_module, module.to_vec());
    finished.insert(new_script, script.into_bytes());
    finished.insert(new_icon, icon.to_vec());
    finished.insert(String::from(PAGE), page.into_bytes());
    let problems = verify(&finished, hosts);
    if problems.is_empty() {
        Ok(finished)
    } else {
        Err(format!(
            "the finished build does not verify:\n  {}",
            problems.join("\n  ")
        ))
    }
}

/// The content security policy the finished page declares, by the same reading as [`verify`]:
/// the smoke tests send it as a report-only header, so that violations reach them (KC-207).
pub fn page_policy(files: &Files) -> Result<String, String> {
    let parts = parts(files)?;
    let document = html::read(parts.page).map_err(|problem| format!("{PAGE}: {problem}"))?;
    let policies: Vec<&Element> = document.elements().filter(|e| is_policy(e)).collect();
    match policies.as_slice() {
        [policy] => Ok(policy.get("content").unwrap_or("").to_owned()),
        _ => Err(format!(
            "{PAGE} must hold one content security policy; it holds {}",
            policies.len()
        )),
    }
}

/// What is wrong with the script and the module beyond their names: a source map named in the
/// script, a custom section of the module other than those admitted.
fn file_contents(script: &[u8], module: &[u8]) -> Vec<String> {
    let mut problems = Vec::new();
    if String::from_utf8_lossy(script)
        .to_ascii_lowercase()
        .contains(SOURCE_MAP_MARK)
    {
        problems.push(String::from(
            "the script names a source map (`sourceMappingURL`), which a browser's developer \
             tools would fetch",
        ));
    }
    match content::custom_sections(module) {
        Ok(sections) => {
            for name in sections {
                if !content::ALLOWED_SECTIONS.contains(&name.as_str()) {
                    problems.push(format!(
                        "the module has the custom section {name:?}: only {:?} are admitted",
                        content::ALLOWED_SECTIONS
                    ));
                }
            }
        }
        Err(problem) => problems.push(problem),
    }
    problems
}

/// Every way in which the build differs from what [`finish`] makes of it, recomputed from the
/// files alone.
pub fn verify(files: &Files, hosts: &Hosts) -> Vec<String> {
    let parts = match parts(files) {
        Ok(parts) => parts,
        Err(problem) => return vec![problem],
    };
    let mut problems = Vec::new();
    let (module_name, module) = parts.module;
    let (script_name, script) = parts.script;
    let (icon_name, icon) = parts.icon;
    let module_integrity = integrity(module);
    let script_integrity = integrity(script);

    // SEC-072: each name carries the hash of the bytes that are served.
    for (name, bytes, suffix) in [
        (module_name, module, MODULE_SUFFIX),
        (script_name, script, SCRIPT_SUFFIX),
        (icon_name, icon, ICON_SUFFIX),
    ] {
        let expected = format!("{}-{}{suffix}", stem(name, suffix), name_hash(bytes));
        if name != expected {
            problems.push(format!(
                "{name} does not match its bytes, whose name would be {expected}"
            ));
        }
    }
    if !String::from_utf8_lossy(script).contains(&format!("'{module_name}'")) {
        problems.push(format!("{script_name} does not load {module_name}"));
    }
    // SEC-071: nothing in either file that names another file to fetch.
    problems.extend(file_contents(script, module));
    if !icon.starts_with(PNG_SIGNATURE) {
        problems.push(format!(
            "{icon_name} is not a PNG file: it does not start with the PNG signature"
        ));
    }

    // The page's bytes, then the page by this function's own reading; a page it cannot read is
    // not judged further.
    let page = parts.page;
    if let Some(problem) = content::page_bytes(page.as_bytes()) {
        problems.push(format!(
            "{PAGE}: {problem}; it must be ASCII with no control character other than tab and \
             line feed, so that no browser can read it in another encoding"
        ));
    }
    let document = match html::read(page) {
        Ok(document) => document,
        Err(problem) => {
            problems.push(format!("{PAGE} cannot be read safely: {problem}"));
            return problems;
        }
    };
    let head = document.head();

    // SEC-070: one policy, the element right after the character set, so that it governs
    // everything after it; the character set where a browser looks for it.
    match head.first() {
        Some(charset) if is_charset(charset) => {
            if charset.end > content::CHARSET_WINDOW {
                problems.push(format!(
                    "<meta charset> of {PAGE} ends at byte {}, past the first {} bytes, where a \
                     browser looks for it",
                    charset.end,
                    content::CHARSET_WINDOW
                ));
            }
        }
        _ => problems.push(format!(
            "the head of {PAGE} does not start with <meta charset=\"utf-8\">"
        )),
    }
    let policies: Vec<&Element> = document.elements().filter(|e| is_policy(e)).collect();
    let policy = match policies.as_slice() {
        [] => {
            problems.push(format!("{PAGE} holds no content security policy"));
            None
        }
        [policy] => {
            if head
                .get(1)
                .is_none_or(|second| second.start != policy.start)
            {
                problems.push(format!(
                    "the policy in {PAGE} is not the element right after <meta charset>: what \
                     comes before it is not governed by it"
                ));
            }
            Some(*policy)
        }
        more => {
            problems.push(format!(
                "{PAGE} must hold one content security policy; it holds {}",
                more.len()
            ));
            None
        }
    };
    for element in document.elements() {
        if let Some(value) = element.get("http-equiv")
            && !is_policy(element)
        {
            problems.push(format!(
                "{PAGE} has <meta http-equiv=\"{value}\">: no other http-equiv than the policy is \
                 admitted (a refresh would navigate elsewhere)"
            ));
        }
    }

    // SEC-072 and SEC-070: the import map, the loader, and the one style.
    let script_elements = named(&document, "script");
    let styles = named(&document, "style");
    let (found, style_text) = match (script_elements.as_slice(), styles.as_slice()) {
        ([map, loader], [style]) => (Some((*map, *loader)), Some(style.text_in(page))),
        _ => {
            problems.push(format!(
                "{PAGE} must hold two inline scripts (the import map and the loader) and one \
                 inline style; it holds {} and {}",
                script_elements.len(),
                styles.len()
            ));
            (None, None)
        }
    };
    let expected = scripts(script_name, script, module_name, module);
    if let Some((map, loader)) = found {
        let text = loader.text_in(page);
        if loader.has("src") || loader.get("type") != Some("module") {
            problems.push(format!(
                "the second script of {PAGE} is not an inline module script"
            ));
        }
        if map.get("type") != Some("importmap") {
            problems.push(format!("the first script of {PAGE} is not the import map"));
        }
        if !text.contains(&format!("import('/{script_name}')")) {
            problems.push(format!("the loader does not import /{script_name}"));
        }
        if !text.contains(&format!(
            "fetch('/{module_name}', {{ integrity: '{module_integrity}' }})"
        )) {
            problems.push(format!(
                "the loader does not fetch /{module_name} with the integrity value of its bytes, \
                 {module_integrity}"
            ));
        }
        if text != expected.loader && problems.iter().all(|p| !p.starts_with("the loader")) {
            problems.push(String::from(
                "the loader differs from the one `cargo xtask wasm` writes for these files",
            ));
        }
        if map.text_in(page) != expected.map {
            problems.push(format!(
                "the import map does not give {script_name} the integrity value of its bytes, \
                 {script_integrity}"
            ));
        }
        // Everything else about the three elements (an `as`, a
        // `media`, another `crossorigin`, their order, what stands between them) is compared
        // with what `finish` writes for these files, byte for byte.
        if page.get(map.start..loader.close) != Some(expected.block.as_str()) {
            problems.push(format!(
                "the import map, the modulepreload link and the loader are not, byte for byte, \
                 what `cargo xtask wasm` writes for these files:\n    {}",
                expected.block.replace('\n', "\n    ")
            ));
        }
    }
    if let Some(style) = style_text
        && let Some(problem) = content::style(style)
    {
        problems.push(format!(
            "the style of {PAGE} is not in the form the page uses ({problem}): it could name a \
             URL"
        ));
    }

    // SEC-072 and SEC-071: the one icon link, byte for byte as `finish` writes it for the icon's
    // name, which holds the hash of the icon's bytes; no other link asks for an icon.
    let icons = icon_links(&document);
    let expected_icon = icon_link(icon_name);
    let icon_element = match icons.as_slice() {
        [link] if page.get(link.start..link.close) == Some(expected_icon.as_str()) => {
            Some(link.start)
        }
        _ => {
            problems.push(format!(
                "{PAGE} must link its icon once, as {expected_icon}; it has {} icon links{}",
                icons.len(),
                icons
                    .iter()
                    .map(|link| format!(", {}", page.get(link.start..link.close).unwrap_or("")))
                    .collect::<String>()
            ));
            None
        }
    };

    // SEC-072: the one preload, of the script, with its integrity value, before the loader.
    let links = named(&document, "link");
    let mut preloaded = false;
    for link in &links {
        let href = link.get("href").unwrap_or("");
        if icons.iter().any(|icon| icon.start == link.start) {
            // Judged above.
        } else if link.get("rel") == Some("modulepreload") && href == format!("/{script_name}") {
            preloaded = true;
            let found_integrity = link.get("integrity").unwrap_or("missing");
            if found_integrity != script_integrity {
                problems.push(format!(
                    "the integrity value for {script_name} is {found_integrity}, but its bytes \
                     give {script_integrity}"
                ));
            }
            if let Some((map, loader)) = found {
                if link.start > loader.start {
                    problems.push(format!(
                        "the preload link for {script_name} comes after the loader, which may \
                         then import the script without its integrity value"
                    ));
                } else if link.start < map.start {
                    // Only the preload between the import map and the loader, compared byte for
                    // byte above, is the page as the build writes it.
                    problems.push(format!(
                        "{PAGE} has a modulepreload link for {script_name} before the import \
                         map: the page preloads the script once, between the import map and \
                         the loader"
                    ));
                }
            }
        } else {
            problems.push(format!(
                "{PAGE} has <link rel=\"{}\" href=\"{href}\">: the page links only the script, \
                 by a modulepreload with its integrity value (the loader fetches the module \
                 once, with its own)",
                link.get("rel").unwrap_or("")
            ));
        }
    }
    if !preloaded {
        problems.push(format!(
            "{PAGE} has no modulepreload link with integrity for {script_name}"
        ));
    }

    // SEC-070: the policy equals the one generated now from the import map, the loader, the style
    // and the egress allow list.
    if let (Some(policy), Some((map, loader)), Some(style)) = (policy, found, style_text) {
        let found_policy = policy.get("content").unwrap_or("");
        let expected_policy =
            expected_policy(hosts, map.text_in(page), loader.text_in(page), style);
        if found_policy != expected_policy {
            let words = |text: &str| -> Vec<String> {
                text.split([' ', ';'])
                    .filter(|word| !word.is_empty())
                    .map(str::to_owned)
                    .collect()
            };
            let (found_words, expected_words) = (words(found_policy), words(&expected_policy));
            let added: Vec<&String> = found_words
                .iter()
                .filter(|word| !expected_words.contains(word))
                .collect();
            let missing: Vec<&String> = expected_words
                .iter()
                .filter(|word| !found_words.contains(word))
                .collect();
            problems.push(format!(
                "the policy in {PAGE} differs from the one its scripts, its style and {} give: \
                 it adds {added:?} and lacks {missing:?}",
                policy::EGRESS_SOURCE
            ));
        }
    }

    // SEC-071: every element and attribute is one the page as built holds (an allow-list), the
    // one URL attribute names a file of this build, and no attribute holds a character reference:
    // the page the build writes holds none, and so none can make this reading differ from a
    // browser's.
    let first = head.first().map(|element| element.start);
    for element in document.elements() {
        for name in &element.referenced {
            problems.push(format!(
                "<{} {name}> holds a character reference: the page holds none in any attribute",
                element.name
            ));
        }
        problems.extend(not_allowed(element));
        // A second character set, which a browser may follow by reading the page again in
        // another encoding: only the first element of the head names one.
        if Some(element.start) != first {
            if let Some(value) = element.get("charset") {
                problems.push(format!(
                    "<{} charset=\"{value}\"> names a character set: only the first element \
                     of the head, <meta charset=\"utf-8\">, does",
                    element.name
                ));
            }
            if element
                .get("http-equiv")
                .is_some_and(|value| value.eq_ignore_ascii_case("content-type"))
            {
                problems.push(format!(
                    "<{} http-equiv=\"content-type\"> names a character set: only the first \
                     element of the head, <meta charset=\"utf-8\">, does",
                    element.name
                ));
            }
        }
        if let Some(value) = element.get(URL_ATTRIBUTE) {
            let local = value
                .strip_prefix('/')
                .filter(|name| files.contains_key(*name));
            match local {
                None => problems.push(format!(
                    "<{} {URL_ATTRIBUTE}=\"{value}\"> is not a file of this build: the page \
                     loads nothing from another origin or outside the build",
                    element.name
                )),
                // The icon is the page's one image, fetched only by its link.
                Some(name) if name == icon_name && icon_element != Some(element.start) => {
                    problems.push(format!(
                        "<{} {URL_ATTRIBUTE}=\"{value}\"> names the icon: only the icon link \
                         does",
                        element.name
                    ));
                }
                Some(_) => {}
            }
        }
    }
    // SEC-071: an end tag can make an element too. In the body a browser reads `</br>` as a
    // `<br>`, and `</p>` with no open `p` as an empty `<p>` (WHATWG HTML, the "in body" insertion
    // mode); every other end tag closes an element or is ignored. An end tag passes only when its
    // element is on the list, which holds each of these to the list as its start tag is held.
    for token in &document.tokens {
        if let html::Token::End { name, span } = token
            && !ALLOWED_ELEMENTS
                .iter()
                .any(|(allowed, _)| *allowed == name.as_str())
        {
            problems.push(format!(
                "</{name}> at byte {} is not admitted: the page has no <{name}> element, and a \
                 browser makes an element of some end tags (`</br>` is a <br>)",
                span.start
            ));
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::{
        Files, OUTCOME_MARKS, PAGE, finish, icon_link, import_map, integrity, loader, name_hash,
        page_policy, sha256_base64, verify,
    };
    use crate::web::policy::Hosts;
    use firecraft_testkit::covers;

    fn hosts() -> Hosts {
        Hosts {
            fixed: vec![String::from("firestore.googleapis.com")],
            wildcard_suffixes: vec![String::from("firebaseio.com")],
            loopback_name: String::from("localhost"),
        }
    }

    const MODULE: &[u8] = b"\0asm\x01\0\0\0";
    /// The PNG signature and a few bytes: enough for `verify`, which reads no further.
    const ICON: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";

    /// Trunk's output in the shape Trunk 0.22.2 writes it, much reduced.
    fn trunk_output() -> Files {
        let page = "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
            <title>FireCraft</title>\n<!-- the style is admitted by its hash -->\n\
            <style>\nbody { margin: 0; }\n</style>\n\
            <link rel=\"icon\" href=\"/icon.png\" integrity=\"sha384-stale\"/>\n\
            <script type=\"module\">\nimport init from '/app.js';\n\
            const wasm = await init({ module_or_path: '/app_bg.wasm' });\n</script>\n\
            <link rel=\"modulepreload\" href=\"/app.js\" crossorigin=\"anonymous\" \
            integrity=\"sha384-stale\"><link rel=\"preload\" href=\"/app_bg.wasm\" \
            crossorigin=\"anonymous\" integrity=\"sha384-stale\" as=\"fetch\" \
            type=\"application/wasm\"></head>\n<body><p id=\"fc-unavailable\" hidden>x</p>\
            <canvas id=\"fc-canvas\"></canvas></body>\n</html>\n";
        let script = "export default function init() { \
                      return new URL('app_bg.wasm', import.meta.url); }";
        Files::from([
            (String::from(PAGE), page.as_bytes().to_vec()),
            (String::from("app.js"), script.as_bytes().to_vec()),
            (String::from("app_bg.wasm"), MODULE.to_vec()),
            (String::from("icon.png"), ICON.to_vec()),
        ])
    }

    fn finished() -> Files {
        finish(&trunk_output(), &hosts()).unwrap()
    }

    fn page(files: &Files) -> String {
        String::from_utf8(files[PAGE].clone()).unwrap()
    }

    fn name_ending(files: &Files, suffix: &str) -> String {
        files
            .keys()
            .find(|name| name.ends_with(suffix))
            .unwrap()
            .clone()
    }

    /// The finished build with its page changed by `change`, and what `verify` finds.
    fn verify_changed(change: impl FnOnce(String) -> String) -> Vec<String> {
        let mut files = finished();
        let changed = change(page(&files));
        assert_ne!(changed, page(&files), "the change changed nothing");
        files.insert(String::from(PAGE), changed.into_bytes());
        verify(&files, &hosts())
    }

    /// The first element of `page` whose text starts with `start`, up to its `>`.
    fn element(page: &str, start: &str) -> String {
        let (_, rest) = page.split_once(start).unwrap();
        let (inside, _) = rest.split_once('>').unwrap();
        format!("{start}{inside}>")
    }

    #[track_caller]
    fn assert_found(problems: &[String], text: &str) {
        assert!(
            problems.iter().any(|problem| problem.contains(text)),
            "no problem says {text:?}: {problems:?}"
        );
    }

    #[test]
    fn names_the_files_by_their_final_bytes_and_admits_the_loader_by_its_hash() {
        covers!("SEC-072", "SEC-070");
        let finished = finished();
        let module = name_ending(&finished, "_bg.wasm");
        let script = name_ending(&finished, ".js");
        assert_eq!(module, format!("app-{}_bg.wasm", name_hash(MODULE)));
        assert_eq!(script, format!("app-{}.js", name_hash(&finished[&script])));
        assert!(String::from_utf8_lossy(&finished[&script]).contains(&format!("'{module}'")));
        let page = page(&finished);
        let loader = loader(&script, &module, &integrity(MODULE));
        assert!(page.contains(&format!("<script type=\"module\">{loader}</script>")));
        assert!(loader.contains(&format!("import('/{script}')")));
        assert!(loader.contains(&format!(
            "fetch('/{module}', {{ integrity: '{}' }})",
            integrity(MODULE)
        )));
        assert!(page.contains(&format!(
            "<link rel=\"modulepreload\" href=\"/{script}\" crossorigin=\"anonymous\" \
             integrity=\"{}\">\n<script",
            integrity(&finished[&script])
        )));
        // Trunk's loader and both of its preload links are gone; the module is not preloaded.
        assert!(!page.contains("stale"));
        assert!(!page.contains("await init"));
        assert!(!page.contains("rel=\"preload\""));
        assert!(page.contains(&format!("'sha256-{}'", sha256_base64(loader.as_bytes()))));
        // The import map gives the script's integrity value to every
        // fetch of it, comes first, and is admitted by its own hash.
        let map = import_map(&script, &integrity(&finished[&script]));
        assert_eq!(
            map,
            format!(
                "{{\"integrity\":{{\"/{script}\":\"{}\"}}}}",
                integrity(&finished[&script])
            )
        );
        assert!(page.contains(&format!(
            "<script type=\"importmap\">{map}</script>\n<link rel=\"modulepreload\""
        )));
        assert!(page.contains(&format!(
            "script-src 'self' 'sha256-{}' 'sha256-{}' 'wasm-unsafe-eval'",
            sha256_base64(map.as_bytes()),
            sha256_base64(loader.as_bytes())
        )));
        assert!(page.contains("require-trusted-types-for 'script'; trusted-types 'none'"));
        assert!(page.contains(&format!(
            "style-src 'sha256-{}'",
            sha256_base64(b"\nbody { margin: 0; }\n")
        )));
        assert!(page.contains(
            "<meta charset=\"utf-8\">\n<meta http-equiv=\"Content-Security-Policy\" content=\""
        ));
        // The icon: its bytes unchanged, named by them, linked once as `icon_link` writes it,
        // and admitted by `img-src 'self'` alone.
        let icon = name_ending(&finished, ".png");
        assert_eq!(icon, format!("icon-{}.png", name_hash(ICON)));
        assert_eq!(finished[&icon], ICON);
        assert_eq!(
            icon_link(&icon),
            format!("<link rel=\"icon\" type=\"image/png\" href=\"/{icon}\">")
        );
        assert!(page.contains(&format!("</style>\n{}\n<script", icon_link(&icon))));
        assert_eq!(page.matches("rel=\"icon\"").count(), 1);
        assert!(page.contains("; img-src 'self'; connect-src "));
        assert_eq!(finished.len(), 4);
        assert_eq!(verify(&finished, &hosts()), Vec::<String>::new());
        assert!(
            page_policy(&finished)
                .unwrap()
                .starts_with("default-src 'none'; ")
        );
    }

    #[test]
    fn finish_refuses_a_page_where_the_policy_would_do_nothing() {
        covers!("SEC-070");
        for (from, to) in [
            // Each of these passed `finish` and `verify` before the page was tokenized.
            (
                "<meta charset=\"utf-8\">",
                "<!-- <meta charset=\"utf-8\"> -->\n<title>x</title><meta charset=\"utf-8\">",
            ),
            (
                "<meta charset=\"utf-8\">",
                "<noscript><meta charset=\"utf-8\"></noscript><meta charset=\"utf-8\">",
            ),
            (
                "<meta charset=\"utf-8\">",
                "<SCRIPT>alert(1)</SCRIPT><meta charset=\"utf-8\">",
            ),
            ("<html lang=\"en\">", "<html lang=\"en\">\r"),
        ] {
            let mut files = trunk_output();
            let page = page(&files).replacen(from, to, 1);
            files.insert(String::from(PAGE), page.into_bytes());
            assert!(finish(&files, &hosts()).is_err(), "{to:?} was finished");
        }
    }

    #[test]
    fn a_changed_byte_in_the_module_or_the_script_is_found() {
        covers!("SEC-072");
        for suffix in ["_bg.wasm", ".js"] {
            let mut changed = finished();
            let name = name_ending(&changed, suffix);
            changed.get_mut(&name).unwrap().push(b' ');
            let problems = verify(&changed, &hosts());
            assert_found(&problems, "does not match its bytes");
            if suffix == ".js" {
                assert_found(&problems, "integrity value for");
            } else {
                assert_found(&problems, "the loader does not fetch");
            }
        }
    }

    #[test]
    fn a_script_that_does_not_load_the_module_is_found() {
        covers!("SEC-072");
        let mut files = finished();
        let name = name_ending(&files, ".js");
        let module = name_ending(&files, "_bg.wasm");
        let script = String::from_utf8(files[&name].clone())
            .unwrap()
            .replace(&module, "other_bg.wasm");
        let renamed = format!("app-{}.js", name_hash(script.as_bytes()));
        files.remove(&name);
        files.insert(renamed, script.into_bytes());
        assert_found(&verify(&files, &hosts()), "does not load");
    }

    #[test]
    fn a_loader_that_does_not_import_the_script_or_fetch_the_module_checked_is_found() {
        covers!("SEC-072");
        let files = finished();
        let script = name_ending(&files, ".js");
        let module = name_ending(&files, "_bg.wasm");
        // Low 8 of the review: a loader that names a file in another form.
        let problems = verify_changed(|page| {
            page.replace(
                &format!("import('/{script}')"),
                &format!("import('./{script}')"),
            )
        });
        assert_found(&problems, "the loader does not import");
        let problems = verify_changed(|page| {
            page.replace(
                &format!("fetch('/{module}', {{"),
                &format!("fetch('./{module}', {{"),
            )
        });
        assert_found(&problems, "the loader does not fetch");
        let problems = verify_changed(|page| {
            page.replace(", { integrity: 'sha384-", ", { integrity: 'sha256-")
        });
        assert_found(&problems, "the loader does not fetch");
        let problems = verify_changed(|page| page.replace("?.remove();", ".remove();"));
        assert_found(&problems, "the loader differs");
    }

    #[test]
    fn a_host_added_to_the_policy_by_hand_is_found() {
        covers!("SEC-070");
        let problems = verify_changed(|page| {
            page.replace(
                "connect-src 'self'",
                "connect-src 'self' https://collector.example",
            )
        });
        assert_found(&problems, "the policy in index.html differs");
    }

    #[test]
    fn a_missing_a_doubled_or_a_misplaced_policy_is_found() {
        covers!("SEC-070");
        let policy = |page: &str| element(page, "<meta http-equiv");
        let problems = verify_changed(|page| page.replace(&policy(&page), ""));
        assert_found(&problems, "holds no content security policy");
        let problems = verify_changed(|page| {
            let element = policy(&page);
            page.replace("<title>", &format!("{element}<title>"))
        });
        assert_found(&problems, "it holds 2");
        let problems = verify_changed(|page| {
            let element = policy(&page);
            page.replace(&element, "")
                .replace("</style>", &format!("</style>{element}"))
        });
        assert_found(&problems, "not the element right after <meta charset>");
        let problems = verify_changed(|page| page.replace("<meta charset=\"utf-8\">", ""));
        assert_found(&problems, "does not start with <meta charset");
    }

    #[test]
    fn a_page_the_reading_refuses_is_found() {
        covers!("SEC-070");
        let problems = verify_changed(|page| page.replace("<head>\n", "<head>\n<!-- --!> -->"));
        assert_found(&problems, "cannot be read safely");
        let problems = verify_changed(|page| page.replacen('\n', "\r\n", 1));
        assert_found(&problems, "carriage return");
        let problems = verify_changed(|page| {
            page.replace(
                "<title>",
                "<noscript><meta charset=\"utf-8\"></noscript><title>",
            )
        });
        assert_found(&problems, "<noscript>");
    }

    #[test]
    fn an_extra_script_or_style_or_a_loader_from_a_file_is_found() {
        covers!("SEC-070", "SEC-072");
        let problems = verify_changed(|page| page.replace("<body>", "<body><script>x()</script>"));
        assert_found(&problems, "it holds 3 and 1");
        let problems = verify_changed(|page| page.replace("<body>", "<body><style>p{}</style>"));
        assert_found(&problems, "it holds 2 and 2");
        let problems = verify_changed(|page| {
            page.replace(
                "<script type=\"module\">",
                "<script type=\"module\" src=\"/index.html\">",
            )
        });
        assert_found(&problems, "is not an inline module script");
        let problems = verify_changed(|page| page.replace("type=\"importmap\"", "type=\"module\""));
        assert_found(&problems, "is not the import map");
    }

    #[test]
    fn the_module_preloaded_or_the_script_preloaded_late_or_without_integrity_is_found() {
        covers!("SEC-072");
        let files = finished();
        let module = name_ending(&files, "_bg.wasm");
        let problems = verify_changed(|page| {
            page.replace(
                "</head>",
                &format!("<link rel=\"preload\" as=\"fetch\" href=\"/{module}\"></head>"),
            )
        });
        assert_found(&problems, "the page links only the script");
        let problems = verify_changed(|page| {
            let link = element(&page, "<link rel=\"modulepreload\"");
            page.replace(&link, "")
                .replace("</head>", &format!("{link}</head>"))
        });
        assert_found(&problems, "comes after the loader");
        // A second preload of the script, with the right integrity value, before the import map.
        let problems = verify_changed(|page| {
            let link = element(&page, "<link rel=\"modulepreload\"");
            page.replacen("<title>", &format!("{link}\n<title>"), 1)
        });
        assert_found(&problems, "before the import map");
        let problems =
            verify_changed(|page| page.replace(" integrity=\"sha384-", " data-x=\"sha384-"));
        assert_found(&problems, "the integrity value for");
        let problems =
            verify_changed(|page| page.replace("rel=\"modulepreload\"", "rel=\"prefetch\""));
        assert_found(&problems, "has no modulepreload link");
    }

    #[test]
    fn a_reference_to_another_origin_or_an_unknown_file_is_found() {
        covers!("SEC-071");
        for (added, found) in [
            // The three pages of the review's M1, which the old search accepted.
            (
                "<iframe src=//evil.example/x></iframe>",
                "<iframe src=\"//evil.example/x\">",
            ),
            (
                "<SCRIPT SRC=//evil.example/x.js></SCRIPT>",
                "<script src=\"//evil.example/x.js\">",
            ),
            (
                "<meta http-equiv=refresh content=\"0;url=//evil.example\">",
                "http-equiv=\"refresh\"",
            ),
            ("<img src=\"/missing.png\">", "<img src=\"/missing.png\">"),
            (
                "<img src=\"&#47;/evil.example/i.png\">",
                "<img src=\"//evil.example/i.png\">",
            ),
            (
                "<object data=\"https://evil.example/o\"></object>",
                "<object data=",
            ),
            ("<p onclick=\"go()\">", "inline event handler"),
            ("<p style=\"color: red\">", "inline style"),
        ] {
            let problems = verify_changed(|page| page.replace("<body>", &format!("<body>{added}")));
            assert_found(&problems, found);
        }
        let problems = verify_changed(|page| {
            page.replace(
                "body { margin: 0; }",
                "body { background: url(//evil.example/i.png) }",
            )
        });
        assert_found(&problems, "could name a URL");
        let problems =
            verify_changed(|page| page.replace("body { margin: 0; }", "@import 'x.css';"));
        assert_found(&problems, "could name a URL");
        let mut extra = finished();
        extra.insert(String::from("tracker.js"), b"x".to_vec());
        assert_found(
            &verify(&extra, &hosts()),
            "one script, one WebAssembly module and one PNG icon",
        );
        let mut unknown = finished();
        unknown.insert(String::from("notes.txt"), b"x".to_vec());
        assert_found(&verify(&unknown, &hosts()), "unexpected file notes.txt");
    }

    #[test]
    fn the_preload_and_the_loader_are_compared_whole() {
        covers!("SEC-072");
        let link = |page: &str| element(page, "<link rel=\"modulepreload\"");
        for change in [
            // Each of these left the preload unused, and `import()`
            // would have fetched the script without its integrity value.
            " as=\"style\">",
            " media=\"not all\">",
            " fetchpriority=\"low\">",
        ] {
            let problems = verify_changed(|page| {
                let found = link(&page);
                let changed = found.replace("\">", &format!("\"{change}"));
                let changed = changed.replace(">\">", ">");
                page.replace(&found, &changed)
            });
            assert_found(&problems, "byte for byte");
        }
        let problems = verify_changed(|page| {
            page.replace(
                "crossorigin=\"anonymous\"",
                "crossorigin=\"use-credentials\"",
            )
        });
        assert_found(&problems, "byte for byte");
        let problems = verify_changed(|page| {
            page.replace("</script>\n<link", "</script>\n<title>x</title>\n<link")
        });
        assert_found(&problems, "byte for byte");
        let problems = verify_changed(|page| {
            page.replace("{\"integrity\":{", "{\"imports\":{},\"integrity\":{")
        });
        assert_found(&problems, "the import map does not give");
    }

    #[test]
    fn a_character_reference_in_an_attribute_is_found() {
        covers!("SEC-070", "SEC-071");
        // `&#+101;` is text to a browser, so it saw no `default-src`.
        let problems = verify_changed(|page| {
            page.replace("content=\"default-src", "content=\"d&#+101;fault-src")
        });
        assert_found(&problems, "cannot be read safely");
        for (from, to) in [
            ("content=\"default-src", "content=\"d&#101;fault-src"),
            ("href=\"/", "href=\"&#47;"),
            ("integrity=\"sha384-", "integrity=\"sha384&#45;"),
            ("<html lang=\"en\">", "<html lang=\"&#101;n\">"),
        ] {
            let problems = verify_changed(|page| page.replacen(from, to, 1));
            assert_found(&problems, "holds a character reference");
        }
    }

    #[test]
    fn a_page_a_browser_could_decode_otherwise_is_found() {
        covers!("SEC-070");
        let problems = verify_changed(|page| page.replace("<body>", "<body><p>caf\u{e9}</p>"));
        assert_found(&problems, "above ASCII");
        let problems = verify_changed(|page| page.replace("<body>", "<body><p>\u{1b}$B</p>"));
        assert_found(&problems, "ESC (0x1B)");
        let problems = verify_changed(|page| {
            page.replace(
                "<head>\n",
                &format!("<head>\n<!-- {} -->\n", "x".repeat(1100)),
            )
        });
        assert_found(&problems, "past the first 1024 bytes");
    }

    #[test]
    fn an_element_or_attribute_the_page_does_not_hold_is_found() {
        covers!("SEC-071", "SEC-070");
        // Each with the element and the attribute the message names. Most use an element the
        // page holds, so that the attributes of an admitted element are held to their list.
        for (from, to, found) in [
            (
                "<body>",
                "<body><img attributionsrc=\"https://evil.example/x\">",
                "<img attributionsrc=\"https://evil.example/x\"> is not admitted",
            ),
            (
                "<body>",
                "<body><a attributionsrc href=\"/index.html\" rel=\"opener\">x</a>",
                "<a rel=\"opener\"> is not admitted",
            ),
            (
                "<body>",
                "<body><p rel=\"opener\">x</p>",
                "<p rel=\"opener\"> is not admitted: <p> carries only",
            ),
            (
                "<title>",
                "<meta name=\"referrer\" content=\"unsafe-url\">\n<title>",
                "<meta name=\"referrer\" content=\"unsafe-url\"> is not admitted",
            ),
            (
                "<title>",
                "<meta name=\"generator\" content=\"x\">\n<title>",
                "<meta name=\"generator\" content=\"x\"> is not admitted",
            ),
            (
                "<body>",
                "<body><p ping=\"https://evil.example/p\">x</p>",
                "<p ping=\"https://evil.example/p\"> is not admitted",
            ),
            (
                "<body>",
                "<body background=\"https://evil.example/b.png\">",
                "<body background=\"https://evil.example/b.png\"> is not admitted",
            ),
            (
                "<canvas id=\"fc-canvas\">",
                "<canvas id=\"fc-canvas\" poster=\"https://evil.example/p.png\">",
                "<canvas poster=\"https://evil.example/p.png\"> is not admitted",
            ),
            (
                "<body>",
                "<body><p srcset=\"https://evil.example/i.png 1x\">x</p>",
                "<p srcset=",
            ),
            (
                "</head>",
                "<link rel=\"preload\" as=\"image\" \
                 imagesrcset=\"https://evil.example/i.png 1x\"></head>",
                "<link imagesrcset=\"https://evil.example/i.png 1x\"> is not admitted",
            ),
            (
                "<body>",
                "<body><p formaction=\"https://evil.example/f\">x</p>",
                "<p formaction=\"https://evil.example/f\"> is not admitted",
            ),
            (
                "<html lang=\"en\">",
                "<html lang=\"en\" manifest=\"https://evil.example/m\">",
                "<html manifest=\"https://evil.example/m\"> is not admitted",
            ),
            (
                "<body>",
                "<body><p style=\"color: red\">x</p>",
                "<p style=\"color: red\"> (an inline style) is not admitted",
            ),
            (
                "<canvas id=\"fc-canvas\">",
                "<canvas id=\"fc-canvas\" onclick=\"go()\">",
                "<canvas onclick=\"go()\"> (an inline event handler) is not admitted",
            ),
            (
                "<body>",
                "<body><p hidden id=\"x\" data-x=\"1\">x</p>",
                "<p data-x=\"1\"> is not admitted",
            ),
            (
                "<body>",
                "<body><button>x</button>",
                "<button> is not admitted",
            ),
            // An end tag of an element the page has no start tag for: a browser makes a <br>
            // of `</br>`, in the body or after it.
            ("<body>", "<body></br>", "</br> at byte"),
            ("<body>", "<body></BR>", "</br> at byte"),
            ("</html>\n", "</html>\n</br>", "</br> at byte"),
            ("<body>", "<body><p>x</p></div>", "</div> at byte"),
        ] {
            let problems = verify_changed(|page| page.replacen(from, to, 1));
            assert_found(&problems, found);
        }
        // `</p>` with no open `p` makes an empty <p>, an element on the list, as `<p></p>` is.
        let problems = verify_changed(|page| page.replacen("<body>", "<body></p>", 1));
        assert_eq!(problems, Vec::<String>::new());
    }

    #[test]
    fn ways_past_the_page_check_that_no_test_fed_are_found() {
        // Each way past the page check (SEC-071) that the code refused and no test fed.
        covers!("SEC-071", "SEC-070");
        for (from, to, found) in [
            // A script address in the one URL attribute.
            (
                "<body>",
                "<body><a href=\"javascript:alert(1)\">x</a>",
                "<a href=\"javascript:alert(1)\"> is not a file of this build",
            ),
            // Links that fetch or connect, other than the icon and the script's preload.
            (
                "</head>",
                "<link rel=\"dns-prefetch\" href=\"//evil.example\"></head>",
                "has <link rel=\"dns-prefetch\" href=\"//evil.example\">",
            ),
            (
                "</head>",
                "<link rel=\"preconnect\" href=\"https://evil.example\"></head>",
                "has <link rel=\"preconnect\" href=\"https://evil.example\">",
            ),
            (
                "</head>",
                "<link rel=\"manifest\" href=\"/index.html\"></head>",
                "has <link rel=\"manifest\" href=\"/index.html\">",
            ),
            (
                "</head>",
                "<link rel=\"stylesheet\" href=\"/index.html\"></head>",
                "has <link rel=\"stylesheet\" href=\"/index.html\">",
            ),
            // `http-equiv` values other than the policy.
            (
                "<title>",
                "<meta http-equiv=\"default-style\" content=\"x\">\n<title>",
                "<meta http-equiv=\"default-style\">: no other http-equiv",
            ),
            (
                "<title>",
                "<meta http-equiv=\"set-cookie\" content=\"a=b\">\n<title>",
                "<meta http-equiv=\"set-cookie\">: no other http-equiv",
            ),
            (
                "<title>",
                "<meta http-equiv=\"x-dns-prefetch-control\" content=\"on\">\n<title>",
                "<meta http-equiv=\"x-dns-prefetch-control\">: no other http-equiv",
            ),
            // After `</html>` a browser reads a start tag in the body: it is held to the list.
            (
                "</html>\n",
                "</html>\n<img src=\"/index.html\">",
                "the page has no <img> element",
            ),
            // A byte-order mark: bytes above ASCII.
            ("<!DOCTYPE html>", "\u{feff}<!DOCTYPE html>", "above ASCII"),
            // A second <html> or <body>, whose attributes a browser adds to the first.
            (
                "<body>",
                "<body><html lang=\"fr\">",
                "no second html, head or body element",
            ),
            (
                "<body>",
                "<body><body>",
                "no second html, head or body element",
            ),
            // One attribute twice, in different case; a browser keeps the first.
            (
                "<p id=\"fc-unavailable\"",
                "<p id=\"fc-unavailable\" ID=\"x\"",
                "cannot be read safely",
            ),
            // A downlevel-revealed conditional comment, and a comment a browser ends at `<!--->`.
            (
                "<body>",
                "<body><![if !IE]><p>x</p><![endif]>",
                "cannot be read safely",
            ),
            (
                "<body>",
                "<body><!---><p onclick=\"go()\">x</p>-->",
                "cannot be read safely",
            ),
        ] {
            let problems = verify_changed(|page| page.replacen(from, to, 1));
            assert_found(&problems, found);
        }
        // A start tag after `</html>` that is on the list passes, as it would in the body.
        let problems = verify_changed(|page| page.replacen("</html>\n", "</html>\n<p>x</p>", 1));
        assert_eq!(problems, Vec::<String>::new());
    }

    #[test]
    fn a_second_character_set_is_found() {
        covers!("SEC-070");
        for (from, to, found) in [
            (
                "<body>",
                "<body><meta charset=\"iso-2022-kr\">",
                "<meta charset=\"iso-2022-kr\"> names a character set",
            ),
            (
                "<title>",
                "<meta charset=\"utf-8\">\n<title>",
                "<meta charset=\"utf-8\"> names a character set",
            ),
            (
                "<title>",
                "<meta http-equiv=\"Content-Type\" content=\"text/html; charset=iso-2022-kr\">\n\
                 <title>",
                "<meta http-equiv=\"content-type\"> names a character set",
            ),
            (
                "<body>",
                "<body><p charset=\"utf-8\">x</p>",
                "<p charset=\"utf-8\"> names a character set",
            ),
        ] {
            let problems = verify_changed(|page| page.replacen(from, to, 1));
            assert_found(&problems, found);
        }
    }

    #[test]
    fn a_document_in_an_attribute_or_a_style_that_names_a_url_is_found() {
        covers!("SEC-071");
        let problems =
            verify_changed(|page| page.replace("<body>", "<body><iframe srcdoc=\"x\"></iframe>"));
        assert_found(&problems, "srcdoc");
        for style in [
            "body { background: image-set(x 1x) }",
            "body { background: src(x) }",
            "body { background: u\\72l(x) }",
            "@font-face { font-family: x }",
        ] {
            let problems = verify_changed(|page| page.replace("body { margin: 0; }", style));
            assert_found(&problems, "could name a URL");
        }
    }

    #[test]
    fn a_source_map_or_an_unknown_custom_section_is_found() {
        covers!("SEC-071");
        let mut files = finished();
        let script = name_ending(&files, ".js");
        files
            .get_mut(&script)
            .unwrap()
            .extend_from_slice(b"\n//# sourceMappingURL=app.js.map\n");
        assert_found(&verify(&files, &hosts()), "names a source map");
        let mut files = finished();
        let module = name_ending(&files, "_bg.wasm");
        let bytes = files.get_mut(&module).unwrap();
        bytes.extend_from_slice(&[0, 17, 16]);
        bytes.extend_from_slice(b"sourceMappingURL");
        assert_found(
            &verify(&files, &hosts()),
            "custom section \"sourceMappingURL\"",
        );
        let mut files = finished();
        let bytes = files.get_mut(&module).unwrap();
        bytes.extend_from_slice(&[0, 5, 4]);
        bytes.extend_from_slice(b"name");
        let problems = verify(&files, &hosts());
        assert!(
            !problems.iter().any(|p| p.contains("custom section")),
            "{problems:?}"
        );
    }

    #[test]
    fn an_icon_whose_name_does_not_hold_the_hash_of_its_bytes_is_found() {
        covers!("SEC-072");
        let mut changed = finished();
        let icon = name_ending(&changed, ".png");
        changed.get_mut(&icon).unwrap().push(0);
        assert_found(&verify(&changed, &hosts()), "does not match its bytes");
        // Renamed by its new bytes, the link names a file that is gone.
        let bytes = changed.remove(&icon).unwrap();
        let renamed = format!("icon-{}.png", name_hash(&bytes));
        changed.insert(renamed, bytes);
        let problems = verify(&changed, &hosts());
        assert_found(&problems, "must link its icon once");
        assert_found(&problems, "is not a file of this build");
        // A file that is not a PNG is not the icon, whatever its name.
        let mut files = finished();
        files.remove(&icon);
        let text = b"<svg/>".to_vec();
        files.insert(format!("icon-{}.png", name_hash(&text)), text);
        assert_found(&verify(&files, &hosts()), "is not a PNG file");
        // Neither none nor two icons.
        let mut files = finished();
        files.remove(&icon);
        assert_found(&verify(&files, &hosts()), "and 0");
        let mut files = finished();
        files.insert(format!("other-{}.png", name_hash(ICON)), ICON.to_vec());
        assert_found(&verify(&files, &hosts()), "and 2");
    }

    #[test]
    fn an_icon_from_another_origin_or_data_or_a_second_image_is_found() {
        covers!("SEC-071", "SEC-072");
        let icon = name_ending(&finished(), ".png");
        let link = icon_link(&icon);
        for replacement in [
            String::from(
                "<link rel=\"icon\" type=\"image/png\" href=\"https://evil.example/i.png\">",
            ),
            String::from("<link rel=\"icon\" type=\"image/png\" href=\"//evil.example/i.png\">"),
            String::from(
                "<link rel=\"icon\" type=\"image/png\" href=\"data:image/png;base64,AA==\">",
            ),
            String::from(
                "<link rel=\"icon\" type=\"image/svg+xml\" href=\"data:image/svg+xml,x\">",
            ),
            // The right file, written otherwise: compared byte for byte.
            format!("<link rel=\"icon\" href=\"/{icon}\">"),
            format!("<link rel=\"shortcut icon\" type=\"image/png\" href=\"/{icon}\">"),
            format!("<link rel=\"icon\" type=\"image/png\" href=\"/{icon}\" sizes=\"any\">"),
        ] {
            let problems = verify_changed(|page| page.replace(&link, &replacement));
            assert_found(&problems, "must link its icon once");
        }
        for added in [
            // A second image: the icon again, or another icon link.
            format!("<link rel=\"apple-touch-icon\" href=\"/{icon}\">"),
            format!("<link rel=\"icon\" type=\"image/png\" href=\"/{icon}\">"),
            String::from("<link rel=\"icon\" href=\"https://evil.example/i.png\">"),
        ] {
            let problems =
                verify_changed(|page| page.replace("</head>", &format!("{added}</head>")));
            assert_found(&problems, "it has 2 icon links");
        }
        // An image element is no element of the page; the icon named by another link is not
        // the icon link.
        let problems =
            verify_changed(|page| page.replace("<body>", &format!("<body><img src=\"/{icon}\">")));
        assert_found(&problems, "the page has no <img> element");
        let problems = verify_changed(|page| {
            page.replace("<body>", "<body><img src=\"data:image/png;base64,AA==\">")
        });
        assert_found(
            &problems,
            "<img src=\"data:image/png;base64,AA==\"> is not admitted",
        );
        let problems = verify_changed(|page| {
            page.replace(
                "</head>",
                &format!("<link rel=\"prefetch\" href=\"/{icon}\"></head>"),
            )
        });
        assert_found(&problems, "names the icon: only the icon link does");
        let problems = verify_changed(|page| page.replace(&link, ""));
        assert_found(&problems, "it has 0 icon links");
        // The policy admits images from the origin only, by `'self'`.
        for wider in [
            "img-src 'self' data:",
            "img-src *",
            "img-src 'self' https://evil.example",
        ] {
            let problems = verify_changed(|page| page.replace("img-src 'self'", wider));
            assert_found(&problems, "the policy in index.html differs");
        }
    }

    #[test]
    fn the_loader_shows_its_message_only_when_the_app_has_said_nothing() {
        // The page showed the app's own message and the loader's at once. The loader now
        // leaves the page alone once the app has set any of its marks.
        covers!("SEC-072");
        let loader = loader("app.js", "app_bg.wasm", "sha384-x");
        let marks = OUTCOME_MARKS
            .iter()
            .map(|mark| format!("'{mark}'"))
            .collect::<Vec<_>>()
            .join(", ");
        let check = format!("if ([{marks}].some((mark) => root.hasAttribute(mark))) return;");
        let (before, after) = loader.split_once(&check).unwrap();
        assert!(before.contains(".catch((error) => {"), "{loader}");
        assert!(after.contains("removeAttribute('hidden')"), "{loader}");
        assert!(
            after.contains("setAttribute('data-fc-failed', '')"),
            "{loader}"
        );
        for mark in [
            "data-fc-started",
            "data-fc-failed",
            "data-fc-refused",
            "data-fc-crashed",
        ] {
            assert!(OUTCOME_MARKS.contains(&mark), "{mark}");
        }
    }
}
