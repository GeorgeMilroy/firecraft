//! The files of the web build, finished after Trunk (SEC-070, SEC-071, SEC-072).
//!
//! Trunk names files by a hash taken before `wasm-opt` and minification run, and puts integrity
//! values only on its preload links (KC-203). [`finish`] therefore takes Trunk's output as it is
//! and, from the final bytes, names the module and the script by their SHA-256, rewrites every
//! reference to them, recomputes the integrity values, and writes the content security policy
//! with the hashes of the inline loader and style. [`verify`] then recomputes all of it from the
//! files alone, so that it also catches a file changed after the build.
//!
//! Both are pure functions over the directory's files, so that the tests use small fixtures.

use std::collections::BTreeMap;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use sha2::{Digest as _, Sha256, Sha384};

use super::html::{self, Tag};
use super::policy::{self, Hosts};

/// The page.
pub const PAGE: &str = "index.html";
/// The policy element, as the page carries it.
const POLICY_ELEMENT: &str = "<meta http-equiv=\"Content-Security-Policy\" content=\"";
/// Where the policy goes: straight after the character set, ahead of every script and style it
/// governs (a policy in a `meta` element applies only to what follows it).
const CHARSET: &str = "<meta charset=\"utf-8\">";
/// How many hexadecimal digits of the SHA-256 go into a file name: 64 bits, enough that two
/// builds do not share a name; the integrity values carry the full hash.
const NAME_HASH_DIGITS: usize = 16;
const MODULE_SUFFIX: &str = "_bg.wasm";
const SCRIPT_SUFFIX: &str = ".js";

/// The files of the build directory by name. The directory is flat.
pub type Files = BTreeMap<String, Vec<u8>>;

pub fn sha256_base64(bytes: &[u8]) -> String {
    BASE64.encode(Sha256::digest(bytes))
}

fn sha384_base64(bytes: &[u8]) -> String {
    BASE64.encode(Sha384::digest(bytes))
}

/// The name hash: the first [`NAME_HASH_DIGITS`] hexadecimal digits of the SHA-256.
fn name_hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .take(NAME_HASH_DIGITS / 2)
        .map(|byte| format!("{byte:02x}"))
        .collect()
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

/// The inline loader and the inline style of the page.
struct Inline<'a> {
    loader: &'a str,
    style: &'a str,
}

/// The page must have one inline script (the loader, which Trunk writes) and one inline style,
/// and no script that loads a file itself.
fn inline(page: &str) -> Result<Inline<'_>, String> {
    let scripts = html::tags(page, "script")?;
    let styles = html::tags(page, "style")?;
    match (scripts.as_slice(), styles.as_slice()) {
        ([script], [style]) => {
            if script.has("src") || script.get("type") != Some("module") {
                return Err(String::from(
                    "the page's script must be Trunk's inline module loader",
                ));
            }
            Ok(Inline {
                loader: html::text(page, script, "script")?,
                style: html::text(page, style, "style")?,
            })
        }
        _ => Err(format!(
            "the page must hold one inline script (the loader) and one inline style; it holds \
             {} and {}",
            scripts.len(),
            styles.len()
        )),
    }
}

/// The policy element for `page` with `hosts`.
fn policy_element(page: &str, hosts: &Hosts) -> Result<String, String> {
    let inline = inline(page)?;
    let policy = policy::policy(
        hosts,
        &sha256_base64(inline.loader.as_bytes()),
        &sha256_base64(inline.style.as_bytes()),
    );
    Ok(format!("{POLICY_ELEMENT}{policy}\">"))
}

/// A preload link, the name of the file it names, and that file's bytes.
type Preload<'a> = (Tag, &'a str, &'a [u8]);

/// The preload links, each with the file it names. Trunk writes one for the script and one for
/// the module; both must carry an integrity value.
fn preloads<'a>(page: &str, files: &'a Files) -> Result<Vec<Preload<'a>>, String> {
    let mut found = Vec::new();
    for tag in html::tags(page, "link")? {
        if !matches!(tag.get("rel"), Some("preload" | "modulepreload")) {
            continue;
        }
        let href = tag.get("href").unwrap_or("");
        let name = href
            .strip_prefix('/')
            .filter(|name| !name.starts_with('/'))
            .ok_or_else(|| format!("the preload link to {href} is not a path on this origin"))?;
        let (name, bytes) = files
            .get_key_value(name)
            .ok_or_else(|| format!("the preload link names {href}, which the build lacks"))?;
        found.push((tag, name.as_str(), bytes.as_slice()));
    }
    Ok(found)
}

/// Finishes Trunk's output: see the module documentation.
pub fn finish(files: &Files, hosts: &Hosts) -> Result<Files, String> {
    let parts = parts(files)?;
    if parts.page.contains(POLICY_ELEMENT) {
        return Err(format!("{PAGE} already has a content security policy"));
    }
    let (old_module, module) = parts.module;
    let (old_script, script) = parts.script;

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

    let page = rename(parts.page, old_module, &new_module, PAGE)?;
    let page = rename(&page, old_script, &new_script, PAGE)?;

    let mut finished = Files::new();
    finished.insert(new_module, module.to_vec());
    finished.insert(new_script, script.into_bytes());

    // Integrity values from the final bytes, rewritten from the last link backwards so that the
    // offsets of the earlier ones stay valid.
    let mut page = page;
    let links = preloads(&page, &finished)?;
    for (tag, _, bytes) in links.iter().rev() {
        let mut attributes = tag.attributes.clone();
        attributes.retain(|(name, _)| name != "integrity");
        attributes.push((
            String::from("integrity"),
            Some(format!("sha384-{}", sha384_base64(bytes))),
        ));
        let written: String = attributes
            .iter()
            .map(|(name, value)| match value {
                Some(value) => format!(" {name}=\"{value}\""),
                None => format!(" {name}"),
            })
            .collect();
        page.replace_range(tag.start..tag.end, &format!("<link{written}>"));
    }

    let element = policy_element(&page, hosts)?;
    let at = page
        .find(CHARSET)
        .ok_or_else(|| format!("{PAGE} has no {CHARSET}"))?
        .saturating_add(CHARSET.len());
    page.insert_str(at, &format!("\n{element}"));
    finished.insert(String::from(PAGE), page.into_bytes());
    Ok(finished)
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
    let quoted = format!("'{module_name}'");
    if !String::from_utf8_lossy(script).contains(&quoted) {
        problems.push(format!("{script_name} does not load {module_name}"));
    }

    // SEC-072: integrity values on both preload links, matching the bytes.
    match preloads(parts.page, files) {
        Ok(links) => {
            for name in [script_name, module_name] {
                if !links.iter().any(|(_, linked, _)| *linked == name) {
                    problems.push(format!(
                        "{PAGE} has no preload link with integrity for {name}"
                    ));
                }
            }
            for (tag, name, bytes) in links {
                let expected = format!("sha384-{}", sha384_base64(bytes));
                if tag.get("integrity") != Some(expected.as_str()) {
                    problems.push(format!(
                        "the integrity value for {name} is {}, but its bytes give {expected}",
                        tag.get("integrity").unwrap_or("missing")
                    ));
                }
            }
        }
        Err(problem) => problems.push(problem),
    }

    // SEC-070: one policy, ahead of every script and style, equal to the one generated now.
    let count = parts.page.matches(POLICY_ELEMENT).count();
    let first_script_or_style = ["<script", "<style"]
        .iter()
        .filter_map(|tag| parts.page.find(tag))
        .min()
        .unwrap_or(parts.page.len());
    match (count, parts.page.find(POLICY_ELEMENT)) {
        (1, Some(at)) if at < first_script_or_style => match policy_element(parts.page, hosts) {
            Ok(expected) => {
                let found = parts
                    .page
                    .get(at..)
                    .and_then(|rest| rest.find('>').and_then(|end| rest.get(..=end)))
                    .unwrap_or("");
                if found != expected {
                    let words = |text: &str| -> Vec<String> {
                        text.split([' ', ';', '"'])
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
                        "the policy in {PAGE} differs from the one its loader, its style and {} \
                         give: it adds {added:?} and lacks {missing:?}",
                        policy::EGRESS_SOURCE
                    ));
                }
            }
            Err(problem) => problems.push(problem),
        },
        (1, _) => problems.push(format!(
            "the policy in {PAGE} comes after a script or style, which it then does not govern"
        )),
        (count, _) => problems.push(format!(
            "{PAGE} must hold one content security policy; it holds {count}"
        )),
    }

    // SEC-071: the page references nothing on another origin. The policy itself names the allow
    // list, so it is left out of this search.
    let policy_text = parts.page.find(POLICY_ELEMENT).and_then(|at| {
        let rest = parts.page.get(at..)?;
        rest.get(..=rest.find('>')?)
    });
    let without_policy = match policy_text {
        Some(text) => parts.page.replacen(text, "", 1),
        None => parts.page.to_owned(),
    };
    for marker in ["://", "\"//", "'//", "url("] {
        if without_policy.contains(marker) {
            problems.push(format!(
                "{PAGE} contains `{marker}`: it may reference another origin"
            ));
        }
    }
    for (tag_name, attribute) in [("link", "href"), ("script", "src"), ("img", "src")] {
        for tag in html::tags(&without_policy, tag_name).unwrap_or_default() {
            if let Some(target) = tag.get(attribute) {
                let local = target
                    .strip_prefix('/')
                    .is_some_and(|name| files.contains_key(name));
                if !local {
                    problems.push(format!(
                        "<{tag_name} {attribute}=\"{target}\"> is not a file of this build"
                    ));
                }
            }
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::{Files, PAGE, finish, name_hash, sha256_base64, verify};
    use crate::web::policy::Hosts;
    use firecraft_testkit::covers;

    fn hosts() -> Hosts {
        Hosts {
            fixed: vec![String::from("firestore.googleapis.com")],
            wildcard_suffixes: vec![String::from("firebaseio.com")],
            loopback_name: String::from("localhost"),
        }
    }

    /// Trunk's output in the shape Trunk 0.22.2 writes it, much reduced.
    fn trunk_output() -> Files {
        let page = "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
            <title>FireCraft</title>\n<style>\nbody { margin: 0; }\n</style>\n\n\
            <script type=\"module\">\nimport init from '/app.js';\n\
            const wasm = await init({ module_or_path: '/app_bg.wasm' });\n</script>\n\
            <link rel=\"modulepreload\" href=\"/app.js\" crossorigin=\"anonymous\" \
            integrity=\"sha384-stale\"><link rel=\"preload\" href=\"/app_bg.wasm\" \
            crossorigin=\"anonymous\" integrity=\"sha384-stale\" as=\"fetch\" \
            type=\"application/wasm\"></head>\n<body><canvas id=\"c\"></canvas></body>\n</html>\n";
        let script = "export default function init() { \
                      return new URL('app_bg.wasm', import.meta.url); }";
        Files::from([
            (String::from(PAGE), page.as_bytes().to_vec()),
            (String::from("app.js"), script.as_bytes().to_vec()),
            (String::from("app_bg.wasm"), b"\0asm\x01\0\0\0".to_vec()),
        ])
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

    #[test]
    fn names_the_files_by_their_final_bytes_and_admits_the_loader_by_its_hash() {
        covers!("SEC-072", "SEC-070");
        let finished = finish(&trunk_output(), &hosts()).unwrap();
        let module = name_ending(&finished, "_bg.wasm");
        let script = name_ending(&finished, ".js");
        assert_eq!(
            module,
            format!("app-{}_bg.wasm", name_hash(b"\0asm\x01\0\0\0"))
        );
        assert_eq!(script, format!("app-{}.js", name_hash(&finished[&script])));
        assert!(String::from_utf8_lossy(&finished[&script]).contains(&format!("'{module}'")));
        let page = page(&finished);
        assert!(page.contains(&format!("from '/{script}'")));
        assert!(page.contains(&format!("module_or_path: '/{module}'")));
        assert!(!page.contains("stale"));
        let loader = "\nimport init from '/app.js';\n\
            const wasm = await init({ module_or_path: '/app_bg.wasm' });\n"
            .replace("/app.js", &format!("/{script}"))
            .replace("/app_bg.wasm", &format!("/{module}"));
        assert!(page.contains(&format!("'sha256-{}'", sha256_base64(loader.as_bytes()))));
        assert!(page.contains(&format!(
            "style-src 'sha256-{}'",
            sha256_base64(b"\nbody { margin: 0; }\n")
        )));
        // The policy comes before the style and the loader it governs.
        assert!(page.find("Content-Security-Policy").unwrap() < page.find("<style").unwrap());
        assert_eq!(verify(&finished, &hosts()), Vec::<String>::new());
    }

    #[test]
    fn a_changed_byte_in_the_module_or_the_script_is_found() {
        covers!("SEC-072");
        let finished = finish(&trunk_output(), &hosts()).unwrap();
        for suffix in ["_bg.wasm", ".js"] {
            let mut changed = finished.clone();
            let name = name_ending(&changed, suffix);
            changed.get_mut(&name).unwrap().push(b' ');
            let problems = verify(&changed, &hosts());
            assert!(
                problems
                    .iter()
                    .any(|p| p.contains("does not match its bytes")),
                "{problems:?}"
            );
            assert!(
                problems.iter().any(|p| p.contains("integrity value for")),
                "{problems:?}"
            );
        }
    }

    #[test]
    fn a_host_added_to_the_policy_by_hand_is_found() {
        covers!("SEC-070");
        let mut finished = finish(&trunk_output(), &hosts()).unwrap();
        let page = page(&finished).replace(
            "connect-src 'self'",
            "connect-src 'self' https://collector.example",
        );
        finished.insert(String::from(PAGE), page.into_bytes());
        let problems = verify(&finished, &hosts());
        assert!(
            problems
                .iter()
                .any(|p| p.contains("the policy in index.html differs")),
            "{problems:?}"
        );
    }

    #[test]
    fn a_changed_loader_or_a_missing_policy_is_found() {
        covers!("SEC-070");
        let finished = finish(&trunk_output(), &hosts()).unwrap();
        let mut changed = finished.clone();
        let page = page(&finished).replace("const wasm", "let wasm");
        changed.insert(String::from(PAGE), page.into_bytes());
        assert!(!verify(&changed, &hosts()).is_empty());
        assert!(!verify(&trunk_output(), &hosts()).is_empty());
    }

    #[test]
    fn a_reference_to_another_origin_or_an_unknown_file_is_found() {
        covers!("SEC-071");
        let finished = finish(&trunk_output(), &hosts()).unwrap();
        for added in [
            "<script src=\"https://cdn.example/x.js\"></script>",
            "<link rel=\"stylesheet\" href=\"//fonts.example/f.css\">",
            "<img src=\"/missing.png\">",
        ] {
            let mut changed = finished.clone();
            let page = page(&finished).replace("<body>", &format!("<body>{added}"));
            changed.insert(String::from(PAGE), page.into_bytes());
            assert!(
                !verify(&changed, &hosts()).is_empty(),
                "{added} was accepted"
            );
        }
        let mut extra = finished.clone();
        extra.insert(String::from("tracker.js"), b"x".to_vec());
        assert!(!verify(&extra, &hosts()).is_empty());
    }
}
