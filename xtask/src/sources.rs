//! Two scans of the repository's files.
//!
//! - `cargo xtask rust-only` (ARC-001): no file with a JavaScript or TypeScript extension outside
//!   `companion/`, the browser companion's own directory (EXT-001), and no webview crate anywhere
//!   in the dependency graph.
//! - `cargo xtask target-cfg` (ARC-013): the sources of layers L0 to L4 contain no platform
//!   condition (`target_arch`, `target_os`, `target_family`, `unix`, `windows`) in `cfg`,
//!   `cfg_attr` or `cfg!`, except in the one module of `ports` that defines the `Send` marker of
//!   ARC-041. Code that differs between platforms belongs in an adapter behind a port.

use std::path::Path;
use std::str::FromStr;

use proc_macro2::{Delimiter, TokenStream, TokenTree};

use crate::catalog::Problem;
use crate::layers::{self, Kind};
use crate::repo;

/// Extensions of JavaScript and TypeScript sources.
const SCRIPT_EXTENSIONS: [&str; 6] = ["js", "mjs", "cjs", "jsx", "ts", "tsx"];

/// The browser companion's directory, the only place for its entry-point scripts (ARC-001,
/// EXT-001). It does not exist yet.
pub const COMPANION_DIR: &str = "companion/";

/// The module of `ports` that defines the `Send` marker trait, the one place in layers L0 to L4
/// that may name a platform (ARC-013, ARC-041).
pub const SEND_MARKER_MODULE: &str = "crates/ports/src/maybe_send.rs";

/// Words that name a platform inside a `cfg`.
const PLATFORM_KEYS: [&str; 5] = [
    "target_arch",
    "target_os",
    "target_family",
    "unix",
    "windows",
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
    for name in graph.package_names() {
        if layers::WEBVIEWS.contains(&name) {
            problems.push(Problem::new(
                "Cargo.lock",
                0,
                format!("the dependency graph contains the webview crate `{name}` (ARC-001)"),
            ));
        }
    }
    println!(
        "rust-only: {} files, {} packages in the dependency graph",
        files.len(),
        graph.names.len()
    );
    repo::report("rust-only", &problems)?;
    println!("rust-only: passed");
    Ok(())
}

/// Platform conditions in one source file.
pub fn platform_conditions(path: &str, text: &str) -> Vec<Problem> {
    let tokens = match TokenStream::from_str(text) {
        Ok(tokens) => tokens,
        Err(error) => {
            return vec![Problem::new(
                path,
                0,
                format!("cannot tokenize this file as Rust: {error}"),
            )];
        }
    };
    let mut problems = Vec::new();
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    find_conditions(&tokens, path, &mut problems);
    problems
}

fn find_conditions(tokens: &[TokenTree], path: &str, problems: &mut Vec<Problem>) {
    for (index, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Ident(ident) if ident == "cfg" || ident == "cfg_attr" => {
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
                find_conditions(&inner, path, problems);
            }
            _ => {}
        }
    }
}

fn platform_words(stream: TokenStream, found: &mut Vec<(String, usize)>) {
    for token in stream {
        match token {
            TokenTree::Ident(ident) if PLATFORM_KEYS.iter().any(|key| ident == key) => {
                found.push((ident.to_string(), ident.span().start().line));
            }
            TokenTree::Group(group) => platform_words(group.stream(), found),
            _ => {}
        }
    }
}

pub fn run_target_cfg() -> Result<(), String> {
    let graph = layers::metadata()?;
    let mut dirs: Vec<String> = Vec::new();
    for (name, kind) in layers::CRATES {
        if !matches!(kind, Kind::Layer(layer) if *layer <= 4) {
            continue;
        }
        let manifest = graph
            .manifests
            .get(*name)
            .ok_or_else(|| format!("`cargo metadata` does not list {name}"))?;
        let dir = Path::new(manifest)
            .parent()
            .and_then(repo::relative)
            .ok_or_else(|| format!("{name} lies outside the workspace"))?;
        dirs.push(format!("{dir}/"));
    }
    let mut problems = Vec::new();
    let mut scanned = 0_usize;
    for path in repo::files()? {
        let in_layer = dirs.iter().any(|dir| path.starts_with(dir.as_str()));
        if !in_layer || !path.ends_with(".rs") || path == SEND_MARKER_MODULE {
            continue;
        }
        scanned = scanned.saturating_add(1);
        problems.extend(platform_conditions(&path, &repo::read(&path)?));
    }
    println!(
        "target-cfg: {scanned} source files in {} crates of layers L0 to L4",
        dirs.len()
    );
    repo::report("target-cfg", &problems)?;
    println!("target-cfg: passed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{platform_conditions, script_files};
    use firecraft_testkit::covers;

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
