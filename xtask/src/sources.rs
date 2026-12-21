//! Two scans of the repository's files.
//!
//! - `cargo xtask rust-only` (ARC-001): no file with a JavaScript or TypeScript extension outside
//!   `companion/`, the browser companion's own directory (EXT-001), no webview crate anywhere
//!   in the dependency graph, and no JavaScript bound into or evaluated from Rust code outside the
//!   test kit ([`bound_scripts`]: `inline_js`, `module` and `raw_module` in `#[wasm_bindgen]`,
//!   `link_to!`, `js_sys::eval` and the `Function` constructors that take JavaScript text).
//! - `cargo xtask target-cfg` (ARC-013): the sources of layers L0 to L4 contain no platform
//!   condition in `cfg`, `cfg_attr` or `cfg!`, except in the one module of `ports` that defines
//!   the `Send` marker of ARC-041. Code that differs between platforms belongs in an adapter
//!   behind a port. A platform condition is any `target_*` predicate (`target_arch`,
//!   `target_os`, `target_family`, `target_pointer_width`, `target_env`, `target_vendor`,
//!   `target_abi`, `target_feature`, `target_has_atomic`, `target_endian`) or the bare `unix`,
//!   `windows` and `wasm`, also written as raw identifiers (`r#unix`), which rustc accepts.
//!
//!   Code can reach a crate by other ways than its own `.rs` files, and each is covered: a
//!   `#[path]` attribute that leaves the crate's directory is refused, and a file it names inside
//!   the directory is scanned whatever its extension; a file `include!` names is scanned, and
//!   one written by the build script into `OUT_DIR` is scanned after building the crate; an
//!   `include!` whose path the check cannot work out is refused. A build script that sets a
//!   `cfg` (`cargo:rustc-cfg`, `cargo::rustc-cfg`) is refused, since `#[cfg(web)]` would then
//!   branch on the platform under another name, and so are `[target.'cfg(…)'.*]` tables in the
//!   manifests, which give a crate platform-specific dependencies.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use serde_json::Value;

use crate::catalog::Problem;
use crate::layers::{self, Kind};
use crate::markers::{string_literal, unraw};
use crate::{process, repo, specs};

/// Extensions of JavaScript and TypeScript sources.
const SCRIPT_EXTENSIONS: [&str; 6] = ["js", "mjs", "cjs", "jsx", "ts", "tsx"];

/// The browser companion's directory, the only place for its entry-point scripts (ARC-001,
/// EXT-001). It does not exist yet.
pub const COMPANION_DIR: &str = "companion/";

/// The module of `ports` that defines the `Send` marker trait, the one place in layers L0 to L4
/// that may name a platform (ARC-013, ARC-041).
pub const SEND_MARKER_MODULE: &str = "crates/ports/src/maybe_send.rs";

/// Words that name a platform inside a `cfg`.
const PLATFORM_KEYS: [&str; 13] = [
    "target_arch",
    "target_os",
    "target_family",
    "target_pointer_width",
    "target_env",
    "target_vendor",
    "target_abi",
    "target_feature",
    "target_has_atomic",
    "target_endian",
    "unix",
    "windows",
    "wasm",
];

/// The script files outside the companion's directory.
pub fn script_files(files: &[String]) -> Vec<Problem> {
    files
        .iter()
        .filter(|path| !path.starts_with(COMPANION_DIR))
        .filter(|path| {
            Path::new(path.as_str())
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| {
                    SCRIPT_EXTENSIONS
                        .iter()
                        .any(|script| extension.eq_ignore_ascii_case(script))
                })
        })
        .map(|path| {
            Problem::new(
                path,
                0,
                "JavaScript or TypeScript outside companion/: the repository holds Rust only \
                 (ARC-001)",
            )
        })
        .collect()
}

pub fn run_rust_only() -> Result<(), String> {
    let files = repo::files()?;
    let mut problems = script_files(&files);
    let graph = layers::metadata()?;
    problems.extend(webview_crates(graph.package_names()));
    let mut read = 0_usize;
    for path in bound_script_sources(&files) {
        problems.extend(bound_scripts(path, &repo::read(path)?));
        read = read.saturating_add(1);
    }
    println!(
        "rust-only: {} files, {} packages in the dependency graph, {read} Rust files read for \
         bound JavaScript",
        files.len(),
        graph.names.len()
    );
    repo::report("rust-only", &problems)?;
    println!("rust-only: passed");
    Ok(())
}

/// A problem for every crate of `names` that embeds or binds a web-page renderer (ARC-001).
fn webview_crates<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<Problem> {
    names
        .into_iter()
        .filter(|name| layers::WEBVIEWS.contains(name))
        .map(|name| {
            Problem::new(
                "Cargo.lock",
                0,
                format!("the dependency graph contains the webview crate `{name}` (ARC-001)"),
            )
        })
        .collect()
}

/// The one directory whose Rust code may bind or evaluate JavaScript: the test kit, which sends
/// the WebDriver scripts ARC-001 names. The loader and import map of `cargo xtask wasm` are text
/// that xtask writes to files, not bound code, so they never meet the forms below.
pub const BOUND_SCRIPTS_ALLOWED: &str = "crates/testkit/";

/// The Rust files `rust-only` reads for bound JavaScript: every one outside the test kit.
fn bound_script_sources(files: &[String]) -> impl Iterator<Item = &String> {
    files
        .iter()
        .filter(|path| path.ends_with(".rs") && !path.starts_with(BOUND_SCRIPTS_ALLOWED))
}

/// The arguments of `#[wasm_bindgen(…)]` that bind a JavaScript file or snippet into Rust.
const BINDING_ARGUMENTS: [&str; 3] = ["inline_js", "module", "raw_module"];

/// The `js_sys::Function` constructors that make a function from JavaScript text.
const FUNCTION_CONSTRUCTORS: [&str; 4] = [
    "new_with_args",
    "new_no_args",
    "new_with_args_typed",
    "new_no_args_typed",
];

/// A problem for every place in one Rust source that binds JavaScript into Rust or evaluates
/// JavaScript text (ARC-001): `#[wasm_bindgen(inline_js = …)]`, `module = …` and `raw_module =
/// …` (also inside `cfg_attr` and by a path such as `wasm_bindgen::prelude::wasm_bindgen`),
/// `wasm_bindgen::link_to!`, `js_sys::eval` (called, or imported in a `use` list), and the
/// `Function` constructors `new_with_args` and `new_no_args` with their `_typed` forms, by any
/// path. The file is read as Rust tokens, so the same words in a comment or a string literal are
/// not counted. What it cannot see: `eval` reached through a glob import of `js_sys`, or looked up
/// at run time by name (`Reflect::get(&global, "eval")`), and JavaScript held as text that some
/// other code hands to the page; the content security policy (SEC-070) forbids evaluation in the
/// page all the same.
pub fn bound_scripts(path: &str, text: &str) -> Vec<Problem> {
    let tokens = match TokenStream::from_str(text) {
        Ok(tokens) => tokens,
        Err(error) => {
            return vec![Problem::new(
                path,
                0,
                format!(
                    "cannot tokenize this file as Rust, so it cannot be read for JavaScript bound \
                     into Rust: {error} (ARC-001)"
                ),
            )];
        }
    };
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let mut found = Vec::new();
    find_bound_scripts(&tokens, &mut found);
    found
        .into_iter()
        .map(|(line, form)| {
            Problem::new(
                path,
                line,
                format!(
                    "`{form}` binds JavaScript into Rust or evaluates JavaScript text; only the \
                     test kit (crates/testkit/) may (ARC-001)"
                ),
            )
        })
        .collect()
}

/// Whether `tokens[index]` and `tokens[index + 1]` are the two colons of `::`.
fn is_path_separator(tokens: &[TokenTree], index: usize) -> bool {
    matches!(
        (tokens.get(index), tokens.get(index.saturating_add(1))),
        (Some(TokenTree::Punct(first)), Some(TokenTree::Punct(second)))
            if first.as_char() == ':' && second.as_char() == ':'
    )
}

/// The identifier just before `::` that ends at `tokens[index - 1]`, if any.
fn segment_before(tokens: &[TokenTree], index: usize) -> Option<String> {
    let separator = index.checked_sub(2)?;
    if !is_path_separator(tokens, separator) {
        return None;
    }
    match tokens.get(separator.checked_sub(1)?) {
        Some(TokenTree::Ident(ident)) => Some(unraw(ident)),
        _ => None,
    }
}

/// `eval` anywhere in the `use` list that follows `js_sys::`.
fn eval_in_use_list(stream: TokenStream, found: &mut Vec<(usize, String)>) {
    for token in stream {
        match token {
            TokenTree::Ident(ident) if unraw(&ident) == "eval" => {
                found.push((ident.span().start().line, String::from("js_sys::eval")));
            }
            TokenTree::Group(group) => eval_in_use_list(group.stream(), found),
            _ => {}
        }
    }
}

/// The binding arguments of every `wasm_bindgen(…)` inside one attribute.
fn binding_arguments(tokens: &[TokenTree], found: &mut Vec<(usize, String)>) {
    for (index, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Ident(ident) if unraw(ident) == "wasm_bindgen" => {
                if let Some(TokenTree::Group(group)) = tokens.get(index.saturating_add(1))
                    && group.delimiter() == Delimiter::Parenthesis
                {
                    let arguments: Vec<TokenTree> = group.stream().into_iter().collect();
                    for (position, argument) in arguments.iter().enumerate() {
                        if let TokenTree::Ident(name) = argument
                            && BINDING_ARGUMENTS.contains(&unraw(name).as_str())
                            && matches!(
                                arguments.get(position.saturating_add(1)),
                                Some(TokenTree::Punct(p)) if p.as_char() == '='
                            )
                        {
                            found.push((
                                name.span().start().line,
                                format!("#[wasm_bindgen({} = …)]", unraw(name)),
                            ));
                        }
                    }
                }
            }
            TokenTree::Group(group) => {
                let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                binding_arguments(&inner, found);
            }
            _ => {}
        }
    }
}

fn find_bound_scripts(tokens: &[TokenTree], found: &mut Vec<(usize, String)>) {
    for (index, token) in tokens.iter().enumerate() {
        let next = index.saturating_add(1);
        match token {
            TokenTree::Punct(punct) if punct.as_char() == '#' => {
                let group = match (tokens.get(next), tokens.get(next.saturating_add(1))) {
                    (Some(TokenTree::Group(group)), _) => Some(group),
                    (Some(TokenTree::Punct(bang)), Some(TokenTree::Group(group)))
                        if bang.as_char() == '!' =>
                    {
                        Some(group)
                    }
                    _ => None,
                };
                if let Some(group) = group.filter(|group| group.delimiter() == Delimiter::Bracket) {
                    let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                    binding_arguments(&inner, found);
                }
            }
            TokenTree::Ident(ident) => {
                let name = unraw(ident);
                let line = ident.span().start().line;
                let before = segment_before(tokens, index);
                if name == "eval" && before.as_deref() == Some("js_sys") {
                    found.push((line, String::from("js_sys::eval")));
                } else if FUNCTION_CONSTRUCTORS.contains(&name.as_str())
                    && index
                        .checked_sub(2)
                        .is_some_and(|at| is_path_separator(tokens, at))
                {
                    found.push((line, format!("Function::{name}")));
                } else if name == "link_to"
                    && matches!(tokens.get(next), Some(TokenTree::Punct(p)) if p.as_char() == '!')
                {
                    found.push((line, String::from("wasm_bindgen::link_to!")));
                } else if name == "js_sys"
                    && is_path_separator(tokens, next)
                    && let Some(TokenTree::Group(group)) = tokens.get(next.saturating_add(2))
                    && group.delimiter() == Delimiter::Brace
                {
                    eval_in_use_list(group.stream(), found);
                }
            }
            TokenTree::Group(group) => {
                let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                find_bound_scripts(&inner, found);
            }
            _ => {}
        }
    }
}

/// A way a source file brings another file into the crate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reference {
    /// `#[path = "…"]`.
    Path(String),
    /// `include!("…")`.
    Include(String),
    /// `include!(concat!(env!("OUT_DIR"), "…"))`: a file the build script writes.
    IncludeOutDir(String),
    /// An `include!` whose path is not a literal the check can read.
    IncludeUnknown,
}

/// Platform conditions in one source file.
#[cfg(test)]
pub fn platform_conditions(path: &str, text: &str) -> Vec<Problem> {
    scan_source(path, text).0
}

/// Platform conditions in one source file, and the files it brings in, with their lines.
pub fn scan_source(path: &str, text: &str) -> (Vec<Problem>, Vec<(usize, Reference)>) {
    let tokens = match TokenStream::from_str(text) {
        Ok(tokens) => tokens,
        Err(error) => {
            return (
                vec![Problem::new(
                    path,
                    0,
                    format!("cannot tokenize this file as Rust: {error}"),
                )],
                Vec::new(),
            );
        }
    };
    let mut problems = Vec::new();
    let mut references = Vec::new();
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    find_conditions(&tokens, path, &mut problems, &mut references);
    (problems, references)
}

/// `"…"` in a token, as a string.
fn literal_text(token: Option<&TokenTree>) -> Option<String> {
    match token {
        Some(TokenTree::Literal(literal)) => string_literal(&literal.to_string()),
        _ => None,
    }
}

/// `path = "…"` anywhere in an attribute, `cfg_attr` included.
fn path_attributes(tokens: &[TokenTree], line: usize, references: &mut Vec<(usize, Reference)>) {
    for (index, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Ident(ident)
                if unraw(ident) == "path"
                    && matches!(tokens.get(index.saturating_add(1)), Some(TokenTree::Punct(p)) if p.as_char() == '=') =>
            {
                if let Some(target) = literal_text(tokens.get(index.saturating_add(2))) {
                    references.push((line, Reference::Path(target)));
                }
            }
            TokenTree::Group(group) => {
                let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                path_attributes(&inner, line, references);
            }
            _ => {}
        }
    }
}

/// What `include!(…)` names, from the tokens inside its parentheses.
fn include_target(arguments: &[TokenTree]) -> Reference {
    if let [only] = arguments
        && let Some(target) = literal_text(Some(only))
    {
        return Reference::Include(target);
    }
    // `concat!(env!("OUT_DIR"), "/file.rs")`.
    if let [
        TokenTree::Ident(concat),
        TokenTree::Punct(bang),
        TokenTree::Group(group),
    ] = arguments
        && unraw(concat) == "concat"
        && bang.as_char() == '!'
    {
        let parts: Vec<TokenTree> = group.stream().into_iter().collect();
        if let [
            TokenTree::Ident(env),
            TokenTree::Punct(env_bang),
            TokenTree::Group(variable),
            TokenTree::Punct(comma),
            file,
            rest @ ..,
        ] = parts.as_slice()
            && unraw(env) == "env"
            && env_bang.as_char() == '!'
            && comma.as_char() == ','
            && rest
                .iter()
                .all(|token| matches!(token, TokenTree::Punct(p) if p.as_char() == ','))
            && literal_text(variable.stream().into_iter().next().as_ref()).as_deref()
                == Some("OUT_DIR")
            && let Some(file) = literal_text(Some(file))
        {
            return Reference::IncludeOutDir(file);
        }
    }
    Reference::IncludeUnknown
}

fn find_conditions(
    tokens: &[TokenTree],
    path: &str,
    problems: &mut Vec<Problem>,
    references: &mut Vec<(usize, Reference)>,
) {
    for (index, token) in tokens.iter().enumerate() {
        let next = index.saturating_add(1);
        match token {
            // An attribute: look for `path = "…"` in it, then for cfgs as everywhere else.
            TokenTree::Punct(punct) if punct.as_char() == '#' => {
                let group = match (tokens.get(next), tokens.get(next.saturating_add(1))) {
                    (Some(TokenTree::Group(group)), _) => Some(group),
                    (Some(TokenTree::Punct(bang)), Some(TokenTree::Group(group)))
                        if bang.as_char() == '!' =>
                    {
                        Some(group)
                    }
                    _ => None,
                };
                if let Some(group) = group.filter(|group| group.delimiter() == Delimiter::Bracket) {
                    let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                    path_attributes(&inner, punct.span().start().line, references);
                }
            }
            TokenTree::Ident(ident)
                if unraw(ident) == "include"
                    && matches!(tokens.get(next), Some(TokenTree::Punct(p)) if p.as_char() == '!') =>
            {
                if let Some(TokenTree::Group(group)) = tokens.get(next.saturating_add(1)) {
                    let arguments: Vec<TokenTree> = group.stream().into_iter().collect();
                    references.push((ident.span().start().line, include_target(&arguments)));
                }
            }
            TokenTree::Ident(ident) if matches!(unraw(ident).as_str(), "cfg" | "cfg_attr") => {
                // `cfg(…)`, `cfg_attr(…)` or `cfg!(…)`.
                let mut next = index.saturating_add(1);
                if matches!(tokens.get(next), Some(TokenTree::Punct(p)) if p.as_char() == '!') {
                    next = next.saturating_add(1);
                }
                if let Some(TokenTree::Group(group)) = tokens.get(next)
                    && group.delimiter() == Delimiter::Parenthesis
                {
                    let mut found = Vec::new();
                    platform_words(group.stream(), &mut found);
                    for (word, line) in found {
                        problems.push(Problem::new(
                            path,
                            line,
                            format!(
                                "`{word}` in a cfg: layers L0 to L4 may not branch on the \
                                 platform; put the difference in an adapter behind a port \
                                 (ARC-013)"
                            ),
                        ));
                    }
                }
            }
            TokenTree::Group(group) => {
                let inner: Vec<TokenTree> = group.stream().into_iter().collect();
                find_conditions(&inner, path, problems, references);
            }
            _ => {}
        }
    }
}

fn platform_words(stream: TokenStream, found: &mut Vec<(String, usize)>) {
    for token in stream {
        match token {
            TokenTree::Ident(ident) if PLATFORM_KEYS.contains(&unraw(&ident).as_str()) => {
                found.push((ident.to_string(), ident.span().start().line));
            }
            TokenTree::Group(group) => platform_words(group.stream(), found),
            _ => {}
        }
    }
}

/// One crate of layers L0 to L4, as the check sees it.
pub struct Crate<'a> {
    pub name: &'a str,
    /// Its directory, as a repository path ending in `/`.
    pub dir: &'a str,
    /// Its manifest's path and text.
    pub manifest: (&'a str, &'a str),
    /// Its tracked Rust sources, as repository paths.
    pub sources: &'a [String],
    /// Its build scripts, as repository paths.
    pub build_scripts: &'a [String],
}

/// Whether a manifest line starts a table or key of platform-specific settings:
/// `[target.'cfg(…)'.dependencies]` and its dotted and array forms.
fn is_target_table(line: &str) -> bool {
    let line = line.trim_start().trim_start_matches('[').trim_start();
    line.starts_with("target.") || line.starts_with("target ") || line.starts_with("target=")
}

/// Reads a file the build script wrote into `OUT_DIR`: its name to show and its text.
pub type Generated<'a> = dyn Fn(&str) -> Result<(String, String), String> + 'a;

/// Every problem of one crate. `read` returns a repository file's text; `generated` returns a
/// file that the crate's build script wrote into `OUT_DIR`, as the name to show and its text.
pub fn check_crate(
    krate: &Crate<'_>,
    read: &dyn Fn(&str) -> Option<String>,
    generated: &Generated<'_>,
) -> (Vec<Problem>, usize) {
    let mut problems = Vec::new();
    let (manifest_path, manifest) = krate.manifest;
    for (index, line) in crate::layers::code_lines(manifest) {
        if is_target_table(line) {
            problems.push(Problem::new(
                manifest_path,
                index,
                "platform-specific settings (`[target.'cfg(…)'.…]`): layers L0 to L4 may not \
                 depend on the platform; put the difference in an adapter behind a port \
                 (ARC-013)",
            ));
        }
    }
    for script in krate.build_scripts {
        match read(script) {
            Some(text) if text.contains("rustc-cfg") => problems.push(Problem::new(
                script,
                0,
                "the build script sets a cfg (`cargo:rustc-cfg`), which would let the crate \
                 branch on the platform under another name (ARC-013)",
            )),
            Some(_) => {}
            None => problems.push(Problem::new(script, 0, "cannot read this build script")),
        }
    }
    let mut queue: Vec<String> = krate
        .sources
        .iter()
        .filter(|path| path.as_str() != SEND_MARKER_MODULE)
        .cloned()
        .collect();
    let mut seen: BTreeSet<String> = queue.iter().cloned().collect();
    let mut scanned = 0_usize;
    while let Some(path) = queue.pop() {
        let Some(text) = read(&path) else {
            problems.push(Problem::new(&path, 0, "cannot read this file"));
            continue;
        };
        scanned = scanned.saturating_add(1);
        let (found, references) = scan_source(&path, &text);
        problems.extend(found);
        for (line, reference) in references {
            let (target, what) = match &reference {
                Reference::Path(target) => (target, "#[path]"),
                Reference::Include(target) => (target, "include!"),
                Reference::IncludeOutDir(file) => {
                    match generated(file) {
                        Ok((shown, text)) => {
                            scanned = scanned.saturating_add(1);
                            let (found, _) = scan_source(&shown, &text);
                            problems.extend(found);
                        }
                        Err(message) => problems.push(Problem::new(
                            &path,
                            line,
                            format!(
                                "include! of {file} from OUT_DIR, which cannot be scanned: \
                                 {message} (ARC-013)"
                            ),
                        )),
                    }
                    continue;
                }
                Reference::IncludeUnknown => {
                    problems.push(Problem::new(
                        &path,
                        line,
                        "include! of a path the check cannot work out, so the file cannot be \
                         scanned for platform conditions; name it with a string literal \
                         (ARC-013)",
                    ));
                    continue;
                }
            };
            let absolute = target.starts_with(['/', '\\']) || target.contains(':');
            let resolved = (!absolute)
                .then(|| specs::resolve(&path, &target.replace('\\', "/")))
                .flatten()
                .filter(|resolved| resolved.starts_with(krate.dir));
            match resolved {
                Some(resolved) => {
                    if seen.insert(resolved.clone()) && resolved != SEND_MARKER_MODULE {
                        queue.push(resolved);
                    }
                }
                None => problems.push(Problem::new(
                    &path,
                    line,
                    format!(
                        "{what} names {target}, outside the directory of {}, where the check \
                         does not look for platform conditions (ARC-013)",
                        krate.name
                    ),
                )),
            }
        }
    }
    problems.sort();
    (problems, scanned)
}

/// The build scripts of the workspace crates, by crate name, from `cargo metadata`.
fn build_scripts() -> Result<BTreeMap<String, Vec<PathBuf>>, String> {
    let output =
        process::cargo_output(&["metadata", "--format-version", "1", "--no-deps", "--locked"])?;
    let json: Value = serde_json::from_slice(&output)
        .map_err(|error| format!("cannot parse the output of `cargo metadata`: {error}"))?;
    let mut scripts: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for package in json
        .get("packages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let name = package
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default();
        for target in package
            .get("targets")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let is_build = target
                .get("kind")
                .and_then(Value::as_array)
                .is_some_and(|kinds| kinds.iter().any(|kind| kind == "custom-build"));
            if let (true, Some(path)) = (is_build, target.get("src_path").and_then(Value::as_str)) {
                scripts
                    .entry(name.to_owned())
                    .or_default()
                    .push(path.into());
            }
        }
    }
    Ok(scripts)
}

/// The `OUT_DIR` of a crate's build script, from building the crate.
fn out_dir(name: &str, package_id: &str) -> Result<PathBuf, String> {
    let output = process::cargo_output(&[
        "check",
        "--locked",
        "--all-features",
        "--message-format=json",
        "--package",
        name,
    ])?;
    String::from_utf8_lossy(&output)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|message| {
            message.get("reason").and_then(Value::as_str) == Some("build-script-executed")
                && message.get("package_id").and_then(Value::as_str) == Some(package_id)
        })
        .and_then(|message| message.get("out_dir")?.as_str().map(PathBuf::from))
        .ok_or_else(|| format!("building {name} reported no OUT_DIR"))
}

pub fn run_target_cfg() -> Result<(), String> {
    let graph = layers::metadata()?;
    let scripts = build_scripts()?;
    let files = repo::files()?;
    let mut problems = Vec::new();
    let mut scanned = 0_usize;
    let mut crates = 0_usize;
    for (name, kind) in layers::CRATES {
        if !matches!(kind, Kind::Layer(layer) if *layer <= 4) {
            continue;
        }
        crates = crates.saturating_add(1);
        let manifest = graph
            .manifests
            .get(*name)
            .ok_or_else(|| format!("`cargo metadata` does not list {name}"))?;
        let manifest_path = repo::relative(Path::new(manifest))
            .ok_or_else(|| format!("{name} lies outside the workspace"))?;
        let dir = Path::new(manifest)
            .parent()
            .and_then(repo::relative)
            .ok_or_else(|| format!("{name} lies outside the workspace"))?;
        let dir = format!("{dir}/");
        let sources: Vec<String> = files
            .iter()
            .filter(|path| path.starts_with(dir.as_str()) && path.ends_with(".rs"))
            .cloned()
            .collect();
        let build: Vec<String> = scripts
            .get(*name)
            .into_iter()
            .flatten()
            .map(|path| {
                repo::relative(path)
                    .ok_or_else(|| format!("{} lies outside the workspace", path.display()))
            })
            .collect::<Result<_, _>>()?;
        let manifest_text = repo::read(&manifest_path)?;
        let package_id = graph.member_ids.get(*name).cloned().unwrap_or_default();
        // Built at most once, and only when a source includes a generated file.
        let built: RefCell<Option<Result<PathBuf, String>>> = RefCell::new(None);
        let generated = |file: &str| -> Result<(String, String), String> {
            let dir = built
                .borrow_mut()
                .get_or_insert_with(|| out_dir(name, &package_id))
                .clone()?;
            let path = dir.join(file.trim_start_matches(['/', '\\']));
            let text = std::fs::read_to_string(&path)
                .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
            Ok((
                format!("{name} OUT_DIR/{}", file.trim_start_matches('/')),
                text,
            ))
        };
        let krate = Crate {
            name,
            dir: &dir,
            manifest: (&manifest_path, &manifest_text),
            sources: &sources,
            build_scripts: &build,
        };
        let (found, count) = check_crate(&krate, &|path| repo::read(path).ok(), &generated);
        problems.extend(found);
        scanned = scanned.saturating_add(count);
    }
    println!("target-cfg: {scanned} source files in {crates} crates of layers L0 to L4");
    repo::report("target-cfg", &problems)?;
    println!("target-cfg: passed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        Crate, bound_script_sources, bound_scripts, check_crate, platform_conditions, script_files,
        webview_crates,
    };
    use firecraft_testkit::covers;
    use std::collections::BTreeMap;

    fn bound(source: &str) -> Vec<String> {
        bound_scripts("crates/platform-web/src/lib.rs", source)
            .iter()
            .map(|problem| {
                assert_eq!(problem.path, "crates/platform-web/src/lib.rs");
                format!(
                    "{}:{}",
                    problem.line,
                    problem.message.split('`').nth(1).unwrap()
                )
            })
            .collect()
    }

    #[test]
    fn each_form_of_bound_javascript_is_refused() {
        covers!("ARC-001");
        let cases = [
            (
                "#[wasm_bindgen(inline_js = \"export function f() {}\")]\nextern \"C\" { fn f(); }\n",
                "1:#[wasm_bindgen(inline_js = …)]",
            ),
            (
                "#[wasm_bindgen(module = \"/js/f.js\")]\nextern \"C\" { fn f(); }\n",
                "1:#[wasm_bindgen(module = …)]",
            ),
            (
                "#[wasm_bindgen(raw_module = \"./f.js\")]\nextern \"C\" { fn f(); }\n",
                "1:#[wasm_bindgen(raw_module = …)]",
            ),
            (
                "#[cfg_attr(target_arch = \"wasm32\",\n  wasm_bindgen::prelude::wasm_bindgen(js_name = g, r#module = \"/f.js\"))]\nextern \"C\" {}\n",
                "2:#[wasm_bindgen(module = …)]",
            ),
            (
                "fn f() { let _ = js_sys::eval(\"1\"); }\n",
                "1:js_sys::eval",
            ),
            (
                "use js_sys::{Array, eval as run};\nfn f() { run(\"1\"); }\n",
                "1:js_sys::eval",
            ),
            (
                "fn f() {\n    let _ = js_sys::Function::new_with_args(\"a\", \"return a\");\n}\n",
                "2:Function::new_with_args",
            ),
            (
                "use js_sys::Function as F;\nfn f() { F::new_no_args(\"return 1\"); }\n",
                "2:Function::new_no_args",
            ),
            (
                "fn f() { js_sys::Function::new_no_args_typed::<fn()>(\"\"); }\n",
                "1:Function::new_no_args_typed",
            ),
            (
                "fn f() { let _ = wasm_bindgen::link_to!(inline_js = \"x\"); }\n",
                "1:wasm_bindgen::link_to!",
            ),
        ];
        for (source, expected) in cases {
            assert_eq!(bound(source), [expected], "{source}");
        }
    }

    #[test]
    fn bound_javascript_in_comments_and_strings_and_the_test_kit_is_accepted() {
        covers!("ARC-001");
        let source = r##"
// #[wasm_bindgen(inline_js = "export function f() {}")]
/// `js_sys::eval("1")` and `js_sys::Function::new_no_args("")` are refused elsewhere.
/* #[wasm_bindgen(module = "/f.js")] */
const LOADER: &str = "#[wasm_bindgen(inline_js = \"x\")] js_sys::eval(\"1\")";
const RAW: &str = r#"js_sys::Function::new_with_args("a", "b"); wasm_bindgen::link_to!(module = "/f.js")"#;
#[wasm_bindgen(js_namespace = console, js_name = log)]
extern "C" { fn log(text: &str); }
fn eval() {}
fn g() { eval(); other::eval(); js_sys::Reflect::get(&x, &y); }
"##;
        assert_eq!(bound(source), Vec::<String>::new());
        // The test kit sends the WebDriver scripts of ARC-001: the scan never reads it.
        let files = [
            String::from("crates/testkit/src/web.rs"),
            String::from("crates/testkit/tests/web/page.rs"),
            String::from("crates/platform-web/src/lib.rs"),
            String::from("xtask/src/web/dist.rs"),
            String::from("apps/firecraft-web/index.html"),
        ];
        let read: Vec<&String> = bound_script_sources(&files).collect();
        assert_eq!(read, [&files[2], &files[3]]);
        // A file that cannot be read as Rust is a problem, not a pass.
        let broken = bound_scripts("crates/ui/src/x.rs", "fn f() { \"unterminated }\n");
        assert_eq!(broken.len(), 1);
        assert!(broken[0].message.contains("cannot tokenize"), "{broken:?}");
    }

    fn words(path: &str, source: &str) -> Vec<String> {
        platform_conditions(path, source)
            .iter()
            .map(|problem| {
                format!(
                    "{}:{}",
                    problem.line,
                    problem.message.split('`').nth(1).unwrap()
                )
            })
            .collect()
    }

    #[test]
    fn finds_every_platform_predicate_and_raw_identifiers() {
        covers!("ARC-013");
        let source = "\
#[cfg(r#unix)]
fn a() {}
#[cfg(target_pointer_width = \"32\")]
fn b() {}
#[cfg(any(target_env = \"msvc\", target_vendor = \"apple\", target_feature = \"simd128\"))]
fn c() {}
#[cfg(all(target_abi = \"x\", target_has_atomic = \"64\", target_endian = \"little\"))]
fn d() {}
#[cfg(r#windows)]
fn e() {}
#[cfg(wasm)]
fn f() {}
";
        assert_eq!(
            words("crates/model/src/lib.rs", source),
            [
                "1:r#unix",
                "3:target_pointer_width",
                "5:target_env",
                "5:target_vendor",
                "5:target_feature",
                "7:target_abi",
                "7:target_has_atomic",
                "7:target_endian",
                "9:r#windows",
                "11:wasm",
            ]
        );
    }

    #[test]
    fn follows_every_way_code_enters_a_crate() {
        covers!("ARC-013");
        // The reviewer's probes: a build script that sets a cfg, a #[path] out of the crate, an
        // include! of a file that is not `.rs`, a generated file, and a target table.
        let files: BTreeMap<&str, &str> = [
            (
                "crates/model/src/lib.rs",
                "#[path = \"../../platform-native/src/probe.rs\"] mod probe;\n\
                 #[cfg_attr(test, path = \"inner.txt\")] mod inner;\n\
                 include!(\"probe.inc\");\n\
                 include!(concat!(env!(\"OUT_DIR\"), \"/gen.rs\"));\n\
                 include!(some_macro!());\n\
                 #[cfg(web)] fn web() {}\n",
            ),
            ("crates/model/src/probe.inc", "#[cfg(windows)] fn x() {}\n"),
            ("crates/model/src/inner.txt", "#[cfg(unix)] fn y() {}\n"),
            (
                "crates/model/build.rs",
                "fn main() { println!(\"cargo::rustc-cfg=web\"); }\n",
            ),
        ]
        .into_iter()
        .collect();
        let sources = [String::from("crates/model/src/lib.rs")];
        let scripts = [String::from("crates/model/build.rs")];
        let krate = Crate {
            name: "firecraft-model",
            dir: "crates/model/",
            manifest: (
                "crates/model/Cargo.toml",
                "[package]\nname = \"m\"\ndescription = \"\"\"\n[target.x]\n\"\"\"\n\
                 [target.'cfg(target_arch = \"wasm32\")'.dependencies]\nx = \"1\"\n",
            ),
            sources: &sources,
            build_scripts: &scripts,
        };
        let read = |path: &str| files.get(path).map(|text| (*text).to_owned());
        let generated = |file: &str| {
            assert_eq!(file, "/gen.rs");
            Ok((
                String::from("firecraft-model OUT_DIR/gen.rs"),
                String::from("\n#[cfg(target_os = \"linux\")] fn z() {}\n"),
            ))
        };
        let (problems, scanned) = check_crate(&krate, &read, &generated);
        let found: Vec<String> = problems
            .iter()
            .map(|problem| format!("{}:{}", problem.path, problem.line))
            .collect();
        assert_eq!(
            found,
            [
                "crates/model/Cargo.toml:6",
                "crates/model/build.rs:0",
                "crates/model/src/inner.txt:1",
                "crates/model/src/lib.rs:1",
                "crates/model/src/lib.rs:5",
                "crates/model/src/probe.inc:1",
                "firecraft-model OUT_DIR/gen.rs:2",
            ],
            "{problems:#?}"
        );
        assert!(
            problems[3]
                .message
                .contains("outside the directory of firecraft-model")
        );
        assert!(problems[4].message.contains("cannot work out"));
        assert_eq!(scanned, 4);
        // A generated file that cannot be read is a problem, not a pass.
        let (problems, _) = check_crate(&krate, &read, &|_| Err(String::from("no build")));
        assert!(problems.iter().any(|problem| {
            problem
                .message
                .contains("from OUT_DIR, which cannot be scanned: no build")
        }));
    }

    #[test]
    fn every_listed_webview_crate_is_refused_and_no_other() {
        covers!("ARC-001");
        let listed = crate::layers::WEBVIEWS.iter().copied();
        let refused = webview_crates(listed.clone().chain(["egui", "eframe", "webpki-roots"]));
        let named: Vec<String> = refused
            .iter()
            .map(|problem| problem.message.split('`').nth(1).unwrap().to_owned())
            .collect();
        assert_eq!(named, listed.map(str::to_owned).collect::<Vec<_>>());
    }

    #[test]
    fn finds_scripts_outside_the_companion() {
        covers!("ARC-001");
        let files: Vec<String> = [
            "src/lib.rs",
            "tools/check.mjs",
            "web/app.TS",
            "companion/background.js",
            "docs/a.md",
            "x.jsx",
            "notes.json",
        ]
        .iter()
        .map(|path| (*path).to_owned())
        .collect();
        let found: Vec<String> = script_files(&files)
            .iter()
            .map(|problem| problem.path.clone())
            .collect();
        assert_eq!(found, ["tools/check.mjs", "web/app.TS", "x.jsx"]);
    }

    #[test]
    fn finds_platform_conditions_in_every_cfg_form() {
        covers!("ARC-013");
        let source = r#"
// cfg(target_arch = "wasm32") in a comment is fine.
const NOTE: &str = "cfg(windows)";
#[cfg(target_arch = "wasm32")]
fn a() {}
#[cfg_attr(all(test, target_os = "macos"), allow(dead_code))]
fn b() {
    if cfg!(any(unix, windows)) {}
}
#[cfg(not(target_family = "wasm"))]
mod c {}
#[cfg(test)]
mod tests {}
#[cfg(feature = "testkit")]
fn d() {}
"#;
        let found: Vec<String> = platform_conditions("crates/engine/src/lib.rs", source)
            .iter()
            .map(|problem| {
                format!(
                    "{}:{}",
                    problem.line,
                    problem.message.split('`').nth(1).unwrap()
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                "4:target_arch",
                "6:target_os",
                "8:unix",
                "8:windows",
                "10:target_family"
            ]
        );
    }
}
