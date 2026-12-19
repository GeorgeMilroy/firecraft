//! The files of the web build, finished after Trunk (SEC-070, SEC-071, SEC-072).
//!
//! Trunk names files by a hash taken before `wasm-opt` and minification run, puts integrity
//! values only on its preload links, and its loader fetches the module with none (KC-203).
//! [`finish`] therefore takes Trunk's output as it is and, from the final bytes, names the module
//! and the script by their SHA-256, rewrites the script's reference to the module, and replaces
//! Trunk's loader and preload links with its own:
//!
//! - one `modulepreload` link for the script, with its integrity value, placed before the loader
//!   so that the browser's module map holds the checked script when the loader imports it;
//! - the loader ([`loader`]), which fetches the module with its integrity value, so that a
//!   changed module is refused, and imports the script. The module is fetched once: there is no
//!   preload of it, which Chromium would not reuse for a fetch with an integrity value. If either
//!   fails, the loader takes the canvas away and shows the page's static message, which needs no
//!   Rust code;
//! - the content security policy, straight after `<meta charset>`, with the hashes of the loader
//!   and of the inline style.
//!
//! [`verify`] then judges the files alone, by its own reading of the page (see [`html`]): it
//! recomputes the names, the integrity values, the loader and the policy, and checks where the
//! policy stands and that nothing in the page refers to another origin. It also catches a file
//! changed after the build.
//!
//! Both are pure functions over the directory's files, so that the tests use small fixtures.

use std::collections::BTreeMap;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use sha2::{Digest as _, Sha256, Sha384};

use super::html::{self, Document, Element};
use super::policy::{self, Hosts};

/// The page.
pub const PAGE: &str = "index.html";
/// How many hexadecimal digits of the SHA-256 go into a file name: 64 bits, enough that two
/// builds do not share a name; the integrity values carry the full hash.
const NAME_HASH_DIGITS: usize = 16;
const MODULE_SUFFIX: &str = "_bg.wasm";
const SCRIPT_SUFFIX: &str = ".js";
/// The `id` of the canvas and of the static message in `apps/firecraft-web/index.html`, and the
/// mark of a page that did not start (`crates/platform-web/src/page.rs`).
const CANVAS_ID: &str = "fc-canvas";
const UNAVAILABLE_ID: &str = "fc-unavailable";
const FAILED_MARK: &str = "data-fc-failed";
/// The attributes that make a browser load or navigate to a URL.
const URL_ATTRIBUTES: &[&str] = &[
    "href",
    "src",
    "srcset",
    "imagesrcset",
    "data",
    "action",
    "formaction",
    "poster",
    "background",
    "cite",
    "codebase",
    "longdesc",
    "manifest",
    "ping",
    "lowsrc",
    "dynsrc",
    "archive",
    "classid",
    "usemap",
    "profile",
    "icon",
    "xlink:href",
];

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

/// The inline loader for these files: see the module documentation.
pub fn loader(script: &str, module: &str, module_integrity: &str) -> String {
    format!(
        "\nconst wasm = fetch('/{module}', {{ integrity: '{module_integrity}' }});\n\
         import('/{script}')\n\
         \x20 .then(({{ default: init }}) => init({{ module_or_path: wasm }}))\n\
         \x20 .catch(() => {{\n\
         \x20   document.getElementById('{CANVAS_ID}')?.remove();\n\
         \x20   document.getElementById('{UNAVAILABLE_ID}')?.removeAttribute('hidden');\n\
         \x20   document.documentElement.setAttribute('{FAILED_MARK}', '');\n\
         \x20 }});\n"
    )
}

/// The page, the generated script and the module of a build directory.
struct Parts<'a> {
    page: &'a str,
    script: (&'a str, &'a [u8]),
    module: (&'a str, &'a [u8]),
}

/// Finds the three files, and refuses any other: a file this program does not name and admit
/// would be served without a hash in its name or a place in the policy.
fn parts(files: &Files) -> Result<Parts<'_>, String> {
    let mut page = None;
    let mut scripts = Vec::new();
    let mut modules = Vec::new();
    for (name, bytes) in files {
        if name == PAGE {
            page = Some(std::str::from_utf8(bytes).map_err(|_| format!("{PAGE} is not UTF-8"))?);
        } else if name.ends_with(MODULE_SUFFIX) {
            modules.push((name.as_str(), bytes.as_slice()));
        } else if name.ends_with(SCRIPT_SUFFIX) {
            scripts.push((name.as_str(), bytes.as_slice()));
        } else {
            return Err(format!(
                "unexpected file {name} in the build: only {PAGE}, one script and one \
                 WebAssembly module are named and admitted by `cargo xtask wasm`"
            ));
        }
    }
    let page = page.ok_or_else(|| format!("the build has no {PAGE}"))?;
    match (scripts.as_slice(), modules.as_slice()) {
        ([script], [module]) => Ok(Parts {
            page,
            script: *script,
            module: *module,
        }),
        _ => Err(format!(
            "the build must hold one script and one WebAssembly module; it holds {} and {}",
            scripts.len(),
            modules.len()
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

/// The policy element for a page whose loader and style are these texts.
fn policy_element(hosts: &Hosts, loader: &str, style: &str) -> String {
    let policy = policy::policy(
        hosts,
        &sha256_base64(loader.as_bytes()),
        &sha256_base64(style.as_bytes()),
    );
    format!(
        "<meta http-equiv=\"Content-Security-Policy\" content=\"{}\">",
        html::escape(&policy)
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
    let loader = loader(&new_script, &new_module, &integrity(module));

    // The edits, as byte ranges of the page and what replaces them.
    let mut edits: Vec<(usize, usize, String)> = vec![
        (
            charset.end,
            charset.end,
            format!("\n{}", policy_element(hosts, &loader, style)),
        ),
        (
            trunk_loader.start,
            trunk_loader.close,
            format!(
                "<link rel=\"modulepreload\" href=\"/{}\" crossorigin=\"anonymous\" \
                 integrity=\"{}\">\n<script type=\"module\">{loader}</script>",
                html::escape(&new_script),
                html::escape(&integrity(script.as_bytes()))
            ),
        ),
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
    let module_integrity = integrity(module);
    let script_integrity = integrity(script);

    // SEC-072: each name carries the hash of the bytes that are served.
    for (name, bytes, suffix) in [
        (module_name, module, MODULE_SUFFIX),
        (script_name, script, SCRIPT_SUFFIX),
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

    // The page, by this function's own reading; a page it cannot read is not judged further.
    let document = match html::read(parts.page) {
        Ok(document) => document,
        Err(problem) => {
            problems.push(format!("{PAGE} cannot be read safely: {problem}"));
            return problems;
        }
    };
    let page = parts.page;
    let head = document.head();

    // SEC-070: one policy, the element right after the character set, so that it governs
    // everything after it.
    if !head.first().is_some_and(|element| is_charset(element)) {
        problems.push(format!(
            "the head of {PAGE} does not start with <meta charset=\"utf-8\">"
        ));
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

    // SEC-072 and SEC-070: the loader, the one script, and the one style.
    let scripts = named(&document, "script");
    let styles = named(&document, "style");
    let (loader_text, style_text) = match (scripts.as_slice(), styles.as_slice()) {
        ([script], [style]) => (
            Some((*script, script.text_in(page))),
            Some(style.text_in(page)),
        ),
        _ => {
            problems.push(format!(
                "{PAGE} must hold one inline script (the loader) and one inline style; it holds \
                 {} and {}",
                scripts.len(),
                styles.len()
            ));
            (None, None)
        }
    };
    if let Some((element, text)) = loader_text {
        if element.has("src") || element.get("type") != Some("module") {
            problems.push(format!(
                "the script of {PAGE} is not an inline module script"
            ));
        }
        let expected = loader(script_name, module_name, &module_integrity);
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
        if text != expected && problems.iter().all(|p| !p.starts_with("the loader")) {
            problems.push(String::from(
                "the loader differs from the one `cargo xtask wasm` writes for these files",
            ));
        }
    }
    if let Some(style) = style_text {
        let lower = style.to_ascii_lowercase();
        if lower.contains("url(") || lower.contains("@import") {
            problems.push(format!(
                "the style of {PAGE} has `url(` or `@import`: it may load a file"
            ));
        }
    }

    // SEC-072: the one preload, of the script, with its integrity value, before the loader.
    let links = named(&document, "link");
    let mut preloaded = false;
    for link in &links {
        let href = link.get("href").unwrap_or("");
        if link.get("rel") == Some("modulepreload") && href == format!("/{script_name}") {
            preloaded = true;
            let found = link.get("integrity").unwrap_or("missing");
            if found != script_integrity {
                problems.push(format!(
                    "the integrity value for {script_name} is {found}, but its bytes give \
                     {script_integrity}"
                ));
            }
            if let Some((loader, _)) = loader_text
                && link.start > loader.start
            {
                problems.push(format!(
                    "the preload link for {script_name} comes after the loader, which may then \
                     import the script without its integrity value"
                ));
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

    // SEC-070: the policy equals the one generated now from the loader, the style and the egress
    // allow list.
    if let (Some(policy), Some((_, loader)), Some(style)) = (policy, loader_text, style_text) {
        let found = policy.get("content").unwrap_or("");
        let expected = policy::policy(
            hosts,
            &sha256_base64(loader.as_bytes()),
            &sha256_base64(style.as_bytes()),
        );
        if found != expected {
            let words = |text: &str| -> Vec<String> {
                text.split([' ', ';'])
                    .filter(|word| !word.is_empty())
                    .map(str::to_owned)
                    .collect()
            };
            let (found_words, expected_words) = (words(found), words(&expected));
            let added: Vec<&String> = found_words
                .iter()
                .filter(|word| !expected_words.contains(word))
                .collect();
            let missing: Vec<&String> = expected_words
                .iter()
                .filter(|word| !found_words.contains(word))
                .collect();
            problems.push(format!(
                "the policy in {PAGE} differs from the one its loader, its style and {} give: it \
                 adds {added:?} and lacks {missing:?}",
                policy::EGRESS_SOURCE
            ));
        }
    }

    // SEC-071: no attribute of any element refers to anything but a file of this build, and no
    // inline handler or style attribute (the policy refuses both; the page must not need them).
    for element in document.elements() {
        for (attribute, value) in &element.attributes {
            let value = value.as_deref().unwrap_or("");
            if attribute.starts_with("on") {
                problems.push(format!(
                    "<{} {attribute}> is an inline event handler",
                    element.name
                ));
            } else if attribute == "style" {
                problems.push(format!("<{} style> is an inline style", element.name));
            } else if URL_ATTRIBUTES.contains(&attribute.as_str()) {
                let local = value
                    .strip_prefix('/')
                    .is_some_and(|name| files.contains_key(name));
                if !local {
                    problems.push(format!(
                        "<{} {attribute}=\"{value}\"> is not a file of this build: the page \
                         loads nothing from another origin or outside the build",
                        element.name
                    ));
                }
            }
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::{
        Files, PAGE, finish, integrity, loader, name_hash, page_policy, sha256_base64, verify,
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

    /// Trunk's output in the shape Trunk 0.22.2 writes it, much reduced.
    fn trunk_output() -> Files {
        let page = "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
            <title>FireCraft</title>\n<!-- the style is admitted by its hash -->\n\
            <style>\nbody { margin: 0; }\n</style>\n\n\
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
        assert!(page.contains(&format!(
            "style-src 'sha256-{}'",
            sha256_base64(b"\nbody { margin: 0; }\n")
        )));
        assert!(page.contains(
            "<meta charset=\"utf-8\">\n<meta http-equiv=\"Content-Security-Policy\" content=\""
        ));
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
        assert_found(&problems, "it holds 2 and 1");
        let problems = verify_changed(|page| page.replace("<body>", "<body><style>p{}</style>"));
        assert_found(&problems, "it holds 1 and 2");
        let problems = verify_changed(|page| {
            page.replace(
                "<script type=\"module\">",
                "<script type=\"module\" src=\"/index.html\">",
            )
        });
        assert_found(&problems, "is not an inline module script");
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
        assert_found(&problems, "`url(` or `@import`");
        let problems =
            verify_changed(|page| page.replace("body { margin: 0; }", "@import 'x.css';"));
        assert_found(&problems, "`url(` or `@import`");
        let mut extra = finished();
        extra.insert(String::from("tracker.js"), b"x".to_vec());
        assert_found(
            &verify(&extra, &hosts()),
            "one script and one WebAssembly module",
        );
        let mut unknown = finished();
        unknown.insert(String::from("notes.txt"), b"x".to_vec());
        assert_found(&verify(&unknown, &hosts()), "unexpected file notes.txt");
    }
}
