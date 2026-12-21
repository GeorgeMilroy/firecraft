//! LOC-008 and LOC-010: on the web FireCraft keeps its data in IndexedDB alone. No crate that the web app
//! compiles in ([`crate::layers::wasm_packages`]) may reach `localStorage`, `sessionStorage` or
//! `document.cookie`, and no manifest may turn on `eframe`'s `persistence` feature, through which
//! the toolkit itself would write egui's memory to `localStorage`.
//!
//! Every `.rs` file under the `src/` folder of those crates is read as Rust tokens, so comments
//! and doc comments never count. The check refuses:
//!
//! - the `web-sys` methods `local_storage`, `session_storage`, `cookie` and `set_cookie`, called
//!   with a `.` or a path (`Window::local_storage`);
//! - a string literal that names `localStorage`, `sessionStorage` or `document.cookie`, as a
//!   call through `js_sys::Reflect` or `eval` would.
//!
//! No place is allowed today: the app needs no interface state before the store opens. A token
//! scan does not see code that a build script or a procedural macro writes; nor a name put
//! together at run time. The browser test of LOC-008 lists the origin's storage after a session
//! for that.

use std::str::FromStr;

use proc_macro2::{TokenStream, TokenTree};

use super::{Finding, Manifest, finding, key_line, manifests};
use crate::markers::unraw;
use crate::repo;

const ID: &str = "LOC-008";

/// The `web-sys` methods that reach the storage LOC-008 forbids.
const METHODS: &[&str] = &["local_storage", "session_storage", "cookie", "set_cookie"];

/// What a string literal may not name.
const NAMES: &[&str] = &["localStorage", "sessionStorage", "document.cookie"];

/// The findings of one Rust source file: every forbidden method called and every literal naming
/// forbidden storage, by line.
pub fn scan_source(path: &str, text: &str) -> Vec<Finding> {
    let Ok(stream) = TokenStream::from_str(text) else {
        return vec![finding(
            path,
            1,
            ID,
            "cannot be read as Rust tokens, so it cannot be checked for browser storage",
        )];
    };
    let mut found = Vec::new();
    scan(path, &stream.into_iter().collect::<Vec<_>>(), &mut found);
    found
}

fn scan(path: &str, tokens: &[TokenTree], found: &mut Vec<Finding>) {
    for (index, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Group(group) => {
                scan(path, &group.stream().into_iter().collect::<Vec<_>>(), found);
            }
            TokenTree::Ident(ident) => {
                let name = unraw(ident);
                // A method call (`.local_storage(`) or a path (`::local_storage`), not a binding
                // of the same name.
                let called = index
                    .checked_sub(1)
                    .and_then(|before| tokens.get(before))
                    .is_some_and(|before| {
                        matches!(before, TokenTree::Punct(punct) if matches!(punct.as_char(), '.' | ':'))
                    });
                if called && METHODS.contains(&name.as_str()) {
                    found.push(finding(
                        path,
                        ident.span().start().line,
                        ID,
                        format!(
                            "`{name}` reaches browser storage other than IndexedDB, which the web \
                             build must not use"
                        ),
                    ));
                }
            }
            TokenTree::Literal(literal) => {
                let text = literal.to_string();
                if let Some(name) = NAMES.iter().find(|name| text.contains(**name)) {
                    found.push(finding(
                        path,
                        literal.span().start().line,
                        ID,
                        format!(
                            "a string names `{name}`, browser storage other than IndexedDB, which \
                             the web build must not use"
                        ),
                    ));
                }
            }
            TokenTree::Punct(_) => {}
        }
    }
}

/// The findings of one manifest: `eframe` with its `persistence` feature, in the workspace's
/// declaration or a member's.
pub fn scan_manifest(manifest: &Manifest) -> Vec<Finding> {
    let Ok(table) = manifest.text.parse::<toml::Table>() else {
        return Vec::new();
    };
    let tables = [
        table
            .get("workspace")
            .and_then(|workspace| workspace.get("dependencies")),
        table.get("dependencies"),
    ];
    let mut entries: Vec<&toml::Value> = tables
        .iter()
        .flatten()
        .filter_map(|dependencies| dependencies.get("eframe"))
        .collect();
    // Dependencies of a target (`[target.'cfg(…)'.dependencies]`).
    if let Some(targets) = table.get("target").and_then(toml::Value::as_table) {
        entries.extend(
            targets
                .values()
                .filter_map(|target| target.get("dependencies"))
                .filter_map(|dependencies| dependencies.get("eframe")),
        );
    }
    let persistent = entries.iter().any(|entry| {
        entry
            .get("features")
            .and_then(toml::Value::as_array)
            .is_some_and(|features| {
                features
                    .iter()
                    .any(|feature| feature.as_str() == Some("persistence"))
            })
    });
    if persistent {
        vec![finding(
            &manifest.path,
            key_line(&manifest.text, "eframe"),
            ID,
            "`eframe`'s `persistence` feature writes egui's memory to `localStorage` in the web \
             build",
        )]
    } else {
        Vec::new()
    }
}

/// The `src/` folders of the crates the web app compiles in, as repository paths.
fn web_sources(members: &[Manifest]) -> Vec<String> {
    let web = crate::layers::wasm_packages();
    members
        .iter()
        .filter(|manifest| {
            manifest
                .text
                .parse::<toml::Table>()
                .ok()
                .and_then(|table| {
                    table
                        .get("package")
                        .and_then(|package| package.get("name"))
                        .and_then(toml::Value::as_str)
                        .map(|name| web.contains(&name))
                })
                .unwrap_or(false)
        })
        .map(|manifest| {
            let dir = manifest.path.trim_end_matches("Cargo.toml");
            format!("{dir}src/")
        })
        .collect()
}

/// Runs the check on the repository.
pub fn run() -> Result<Vec<Finding>, String> {
    let (root, members) = manifests()?;
    let roots = web_sources(&members);
    if roots.len() != crate::layers::wasm_packages().len() {
        return Err(format!(
            "the web build's crates were not all found among the members: {roots:?}"
        ));
    }
    let mut found = Vec::new();
    for path in repo::files()?
        .into_iter()
        .filter(|path| path.ends_with(".rs"))
        .filter(|path| roots.iter().any(|root| path.starts_with(root.as_str())))
    {
        let text = repo::read(&path)?;
        found.extend(scan_source(&path, &text));
    }
    for manifest in std::iter::once(&root).chain(&members) {
        found.extend(scan_manifest(manifest));
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::{Manifest, run, scan_manifest, scan_source};
    use firecraft_testkit::covers;

    fn lines(path: &str, text: &str) -> Vec<usize> {
        scan_source(path, text)
            .iter()
            .map(|found| found.line)
            .collect()
    }

    #[test]
    fn browser_storage_other_than_indexeddb_is_found() {
        // LOC-008's Verify cell names no unit test; LOC-010 lists every place FireCraft writes
        // outside the store, and browser storage is none of them.
        covers!("LOC-008", "LOC-010");
        let text = "\
// localStorage in a comment does not count.
fn a(window: &web_sys::Window) {
    let _ = window.local_storage();
    let _ = window.session_storage();
}
fn b(document: &web_sys::HtmlDocument) {
    let _ = document.cookie();
    document.set_cookie(\"x=1\");
    let _ = web_sys::Window::local_storage;
}
fn c(window: &JsValue) {
    let _ = js_sys::Reflect::get(window, &\"localStorage\".into());
    let _ = js_sys::eval(\"document.cookie\");
}
fn d(cookie: u8, local_storage: u8) -> u8 {
    // Bindings and header names are not storage.
    let _ = \"cookie\";
    cookie + local_storage
}
";
        assert_eq!(lines("crates/x/src/lib.rs", text), [3, 4, 7, 8, 9, 12, 13]);
        let persistent = Manifest {
            path: String::from("Cargo.toml"),
            text: String::from(
                "[workspace.dependencies]\neframe = { version = \"1\", features = [\"wgpu\", \
                 \"persistence\"] }\n",
            ),
        };
        assert_eq!(scan_manifest(&persistent).len(), 1);
        let plain = Manifest {
            path: String::from("apps/x/Cargo.toml"),
            text: String::from(
                "[dependencies]\neframe = { workspace = true, features = [\"wgpu\"] }\n",
            ),
        };
        assert!(scan_manifest(&plain).is_empty());
    }

    #[test]
    fn the_web_build_uses_no_browser_storage_but_indexeddb() {
        // LOC-008's Verify cell names no unit test; LOC-010 lists every place FireCraft writes
        // outside the store, and browser storage is none of them.
        covers!("LOC-008", "LOC-010");
        let found = run().unwrap();
        assert!(found.is_empty(), "{found:#?}");
    }
}
