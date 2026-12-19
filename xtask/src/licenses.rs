//! `cargo xtask licenses`: the list of Rust libraries compiled into the shipped apps, which
//! About shows with their licenses (UX-166).
//!
//! The list holds every package that a shipped app (`firecraft`, `firecraft-cli` and
//! `firecraft-web`) reaches through normal dependencies, for each target it is built for, as
//! `cargo metadata --filter-platform` resolves them. Dev and build dependencies are not compiled
//! into the app and are left out, and so are the workspace's own crates, which are FireCraft
//! itself. Each line is the package's name, version and license expression, separated by tabs,
//! sorted. `--write` writes the list; without it the command fails when the checked-in list
//! differs from what the dependency graph gives, so a dependency cannot change unlisted.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::{process, repo};

/// The checked-in list, embedded by `firecraft-ui`.
pub const LIST: &str = "crates/ui/assets/rust-libraries.tsv";

/// The shipped apps and the targets each is built for.
const BUILDS: &[(&str, &[&str])] = &[
    ("firecraft", DESKTOP),
    ("firecraft-cli", DESKTOP),
    ("firecraft-web", &["wasm32-unknown-unknown"]),
];

/// The desktop targets: Windows, macOS and Linux on the processors the releases cover.
const DESKTOP: &[&str] = &[
    "x86_64-pc-windows-msvc",
    "aarch64-pc-windows-msvc",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
];

/// What a package without a license expression is listed with.
const NO_EXPRESSION: &str = "see the package's license file";

/// One listed package.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Entry {
    pub name: String,
    pub version: String,
    pub license: String,
}

/// Checks the list, or writes it with `write`.
pub fn run(write: bool) -> Result<(), String> {
    let generated = render(&gather()?);
    if write {
        let path = repo::path(LIST)?;
        std::fs::write(&path, &generated)
            .map_err(|error| format!("cannot write {LIST}: {error}"))?;
        println!("wrote {LIST}");
        return Ok(());
    }
    let current = repo::read(LIST)?;
    if is_current(&current, &generated) {
        println!("{LIST} lists every Rust library the shipped apps compile in");
        Ok(())
    } else {
        Err(format!(
            "{LIST} is stale: the shipped apps' dependencies changed; run `cargo xtask licenses \
             --write` and commit the result"
        ))
    }
}

/// Every package the shipped apps compile in, over all their targets.
fn gather() -> Result<BTreeSet<Entry>, String> {
    let mut targets: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (app, app_targets) in BUILDS {
        for target in *app_targets {
            targets.entry(target).or_default().push(app);
        }
    }
    let mut all = BTreeSet::new();
    for (target, apps) in targets {
        let output = process::cargo_output(&[
            "metadata",
            "--format-version",
            "1",
            "--locked",
            "--filter-platform",
            target,
        ])?;
        let json: Value = serde_json::from_slice(&output)
            .map_err(|error| format!("cannot parse the output of `cargo metadata`: {error}"))?;
        all.extend(shipped(&json, &apps)?);
    }
    Ok(all)
}

/// The packages that `roots` reach through normal dependencies in the metadata `json`, apart
/// from the workspace's own.
pub fn shipped(json: &Value, roots: &[&str]) -> Result<BTreeSet<Entry>, String> {
    let malformed = |what: &str| format!("malformed `cargo metadata` output: {what}");
    let packages = json
        .get("packages")
        .and_then(Value::as_array)
        .ok_or_else(|| malformed("no packages"))?;
    let mut by_id: BTreeMap<&str, &Value> = BTreeMap::new();
    for package in packages {
        let id = package
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| malformed("a package without an id"))?;
        by_id.insert(id, package);
    }
    let workspace: BTreeSet<&str> = json
        .get("workspace_members")
        .and_then(Value::as_array)
        .ok_or_else(|| malformed("no workspace members"))?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let nodes = json
        .get("resolve")
        .and_then(|resolve| resolve.get("nodes"))
        .and_then(Value::as_array)
        .ok_or_else(|| malformed("no resolve graph"))?;
    let mut normal_deps: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for node in nodes {
        let id = node
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| malformed("a node without an id"))?;
        let deps = node
            .get("deps")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let normal = deps
            .iter()
            .filter(|dep| {
                dep.get("dep_kinds")
                    .and_then(Value::as_array)
                    .is_some_and(|kinds| {
                        kinds
                            .iter()
                            .any(|kind| kind.get("kind").is_none_or(Value::is_null))
                    })
            })
            .filter_map(|dep| dep.get("pkg").and_then(Value::as_str))
            .collect();
        normal_deps.insert(id, normal);
    }
    let mut queue: Vec<&str> = Vec::new();
    for root in roots {
        let id = workspace
            .iter()
            .find(|id| {
                by_id
                    .get(*id)
                    .is_some_and(|package| field(package, "name") == Some(*root))
            })
            .ok_or_else(|| malformed(&format!("no workspace member named {root}")))?;
        queue.push(id);
    }
    let mut seen: BTreeSet<&str> = queue.iter().copied().collect();
    while let Some(id) = queue.pop() {
        for dep in normal_deps.get(id).map(Vec::as_slice).unwrap_or_default() {
            if seen.insert(dep) {
                queue.push(dep);
            }
        }
    }
    let mut entries = BTreeSet::new();
    for id in seen {
        if workspace.contains(id) {
            continue;
        }
        let package = by_id
            .get(id)
            .ok_or_else(|| malformed(&format!("the package {id} is not listed")))?;
        let name = field(package, "name").ok_or_else(|| malformed("a package without a name"))?;
        let version =
            field(package, "version").ok_or_else(|| malformed("a package without a version"))?;
        let license = field(package, "license")
            .map(str::trim)
            .filter(|license| !license.is_empty())
            .unwrap_or(NO_EXPRESSION);
        entries.insert(Entry {
            name: clean(name),
            version: clean(version),
            license: clean(license),
        });
    }
    Ok(entries)
}

/// A text field of a package.
fn field<'a>(package: &'a Value, name: &str) -> Option<&'a str> {
    package.get(name).and_then(Value::as_str)
}

/// A field with no tab or line break, which would break the list's format.
fn clean(text: &str) -> String {
    text.split(['\t', '\n', '\r']).collect::<Vec<_>>().join(" ")
}

/// The list's text.
pub fn render(entries: &BTreeSet<Entry>) -> String {
    let mut text = String::from(
        "# The Rust libraries compiled into FireCraft's shipped apps: name, version and license,\n\
         # separated by tabs. Generated by `cargo xtask licenses --write`; do not edit.\n",
    );
    for entry in entries {
        text.push_str(&format!(
            "{}\t{}\t{}\n",
            entry.name, entry.version, entry.license
        ));
    }
    text
}

/// Whether the checked-in list says the same as the generated one, whatever line endings a
/// checkout gave it.
pub fn is_current(checked_in: &str, generated: &str) -> bool {
    checked_in.replace("\r\n", "\n") == generated
}

#[cfg(test)]
mod tests {
    use super::{Entry, is_current, render, shipped};
    use firecraft_testkit::covers;
    use serde_json::json;

    fn package(id: &str, name: &str, license: Option<&str>) -> serde_json::Value {
        json!({ "id": id, "name": name, "version": "1.0.0", "license": license })
    }

    fn dep(pkg: &str, kind: Option<&str>) -> serde_json::Value {
        json!({ "pkg": pkg, "dep_kinds": [{ "kind": kind, "target": null }] })
    }

    fn metadata() -> serde_json::Value {
        json!({
            "packages": [
                package("app", "firecraft", Some("MIT OR Apache-2.0")),
                package("own", "firecraft-ui", Some("MIT OR Apache-2.0")),
                package("a", "alpha", Some("MIT")),
                package("b", "beta", Some("Apache-2.0")),
                package("c", "gamma", Some("ISC")),
                package("d", "delta", None),
                package("e", "epsilon", Some("BSD-3-Clause")),
            ],
            "workspace_members": ["app", "own"],
            "resolve": { "nodes": [
                { "id": "app", "deps": [dep("own", None), dep("b", Some("dev")), dep("c", Some("build"))] },
                { "id": "own", "deps": [dep("a", None)] },
                { "id": "a", "deps": [dep("d", None)] },
                { "id": "b", "deps": [dep("e", None)] },
                { "id": "c", "deps": [] },
                { "id": "d", "deps": [] },
                { "id": "e", "deps": [] },
            ] }
        })
    }

    #[test]
    fn only_normal_dependencies_of_the_apps_are_listed() {
        covers!("UX-166");
        let entries = shipped(&metadata(), &["firecraft"]).unwrap();
        let names: Vec<&str> = entries.iter().map(|entry| entry.name.as_str()).collect();
        // Through the workspace crate, normal dependencies only; not the dev dependency (and
        // what it pulls in), not the build dependency, not the workspace's own crates.
        assert_eq!(names, ["alpha", "delta"]);
        let delta = entries.iter().find(|entry| entry.name == "delta").unwrap();
        assert_eq!(delta.license, super::NO_EXPRESSION);
    }

    #[test]
    fn an_unknown_app_or_malformed_metadata_is_an_error() {
        covers!("UX-166");
        assert!(shipped(&metadata(), &["firecraft-nothing"]).is_err());
        assert!(shipped(&json!({ "packages": [] }), &["firecraft"]).is_err());
    }

    #[test]
    fn the_list_is_one_tab_separated_line_per_library_and_stale_when_it_differs() {
        covers!("UX-166");
        let entries = [Entry {
            name: String::from("alpha"),
            version: String::from("1.0.0"),
            license: String::from("MIT"),
        }]
        .into_iter()
        .collect();
        let text = render(&entries);
        assert!(
            text.lines()
                .all(|line| line.starts_with('#') || line.split('\t').count() == 3)
        );
        assert!(text.ends_with("alpha\t1.0.0\tMIT\n"));
        assert!(is_current(&text, &text));
        assert!(is_current(&text.replace('\n', "\r\n"), &text));
        assert!(!is_current(&text.replace("1.0.0", "1.0.1"), &text));
    }
}
