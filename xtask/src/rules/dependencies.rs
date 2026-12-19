//! ARC-005: every dependency comes from crates.io, at a released version.
//!
//! - `Cargo.lock`: every package that is not a workspace member has crates.io as its source; a
//!   package without a source that is not a member is a path dependency outside the workspace.
//!   A pre-release version (`-alpha`, `-beta`, `-rc`, anything after a `-`) is refused unless
//!   [`PRE_RELEASE_EXCEPTIONS`] names the crate with the reason it was accepted.
//! - Every manifest (the root and each member): no `git` or `registry` dependency, no `path`
//!   that leaves the workspace, no version requirement with `*`, and no `[patch]` or `[replace]`
//!   section, in every dependency table, target-specific ones and `[workspace.dependencies]`
//!   included.
//! - `deny.toml` keeps `cargo deny` enforcing the same: `unknown-registry` and `unknown-git` at
//!   `deny`, no registry but crates.io, no allowed Git source or organization, `wildcards` at
//!   `deny`, and the license policy an allow list (a non-empty `allow` and none of the old keys
//!   that widened it).
//!
//! What it cannot show: that a license is the one the crate really carries, and that the pull
//! request that added a dependency justified it. `cargo deny` reads the licenses; the review
//! reads the justification (the R part of ARC-005).

use std::collections::BTreeSet;

use super::{Finding, Manifest, finding, key_line, line_of, manifests};
use crate::repo;

pub const LOCK: &str = "Cargo.lock";
pub const DENY: &str = "deny.toml";
const ID: &str = "ARC-005";

/// The source strings Cargo writes for crates.io: the Git index and the sparse index.
pub const CRATES_IO: &[&str] = &[
    "registry+https://github.com/rust-lang/crates.io-index",
    "sparse+https://index.crates.io/",
];

/// The crates.io index as `deny.toml` names it in `allow-registry`.
const CRATES_IO_INDEX: &str = "https://github.com/rust-lang/crates.io-index";

/// A pre-release version that was reviewed and accepted.
pub struct PreRelease {
    pub name: &'static str,
    pub reason: &'static str,
}

/// The crates that may be in `Cargo.lock` at a pre-release version, each with the reason. Empty:
/// no dependency needs one. Adding an entry is a reviewed change to this table.
pub const PRE_RELEASE_EXCEPTIONS: &[PreRelease] = &[];

/// The tables of a manifest that declare dependencies, by their keys. Cargo accepts the
/// underscore spellings too.
const DEPENDENCY_TABLES: &[&str] = &[
    "dependencies",
    "dev-dependencies",
    "dev_dependencies",
    "build-dependencies",
    "build_dependencies",
];

/// The `[licenses]` keys of older `cargo deny` releases that admitted licenses beyond the
/// `allow` list.
const WIDENING_LICENSE_KEYS: &[&str] = &[
    "deny",
    "copyleft",
    "allow-osi-fsf-free",
    "default",
    "unlicensed",
];

fn parse(path: &str, text: &str, out: &mut Vec<Finding>) -> Option<toml::Table> {
    match text.parse::<toml::Table>() {
        Ok(table) => Some(table),
        Err(error) => {
            out.push(finding(path, 1, ID, format!("not valid TOML: {error}")));
            None
        }
    }
}

/// The line of the `[[package]]` entry for `name` at `version`.
fn package_line(lock: &str, name: &str, version: &str) -> usize {
    let name_line = format!("name = \"{name}\"");
    let version_line = format!("version = \"{version}\"");
    let lines: Vec<&str> = lock.lines().collect();
    lines
        .windows(2)
        .position(|pair| matches!(pair, [first, second] if first.trim() == name_line && second.trim() == version_line))
        .map_or_else(
            || line_of(lock, &name_line),
            |index| index.saturating_add(1),
        )
}

/// Checks the lock file. `members` are the names of the workspace's own packages.
pub fn check_lock(
    lock: &str,
    members: &BTreeSet<String>,
    exceptions: &[PreRelease],
) -> Vec<Finding> {
    let mut out = Vec::new();
    let Some(table) = parse(LOCK, lock, &mut out) else {
        return out;
    };
    let packages = table
        .get("package")
        .and_then(toml::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for package in packages {
        let text = |key: &str| package.get(key).and_then(toml::Value::as_str);
        let name = text("name").unwrap_or_default();
        let version = text("version").unwrap_or_default();
        let line = package_line(lock, name, version);
        match text("source") {
            None if members.contains(name) => continue,
            None => out.push(finding(
                LOCK,
                line,
                ID,
                format!(
                    "{name} {version} has no source and is not a workspace member: a path \
                     dependency outside the workspace"
                ),
            )),
            Some(source) if !CRATES_IO.contains(&source) => {
                let kind = if source.starts_with("git+") {
                    "a Git repository"
                } else {
                    "a source other than crates.io"
                };
                out.push(finding(
                    LOCK,
                    line,
                    ID,
                    format!(
                        "{name} {version} comes from {kind} (`{source}`); a Git dependency or a \
                         fork needs a decision record"
                    ),
                ));
            }
            Some(_) => {}
        }
        // An exception without a reason is no review, so it does not count.
        let excepted = exceptions
            .iter()
            .any(|exception| exception.name == name && !exception.reason.trim().is_empty());
        // A pre-release is marked by `-` before any build metadata (`+…`), which says nothing
        // about the release: `1.2.3+spec-1.1.0` is a release.
        let release_part = version.split('+').next().unwrap_or_default();
        if release_part.contains('-') && !excepted {
            out.push(finding(
                LOCK,
                line,
                ID,
                format!(
                    "{name} {version} is a pre-release, not a released version; add it to \
                     PRE_RELEASE_EXCEPTIONS in xtask/src/rules/dependencies.rs with the reason \
                     only after review"
                ),
            ));
        }
    }
    out
}

/// Whether `path`, relative to the directory `dir` (repository path components), stays inside
/// the repository.
fn inside_workspace(dir: &[&str], path: &str) -> bool {
    let path = path.replace('\\', "/");
    let absolute =
        path.starts_with('/') || path.as_bytes().get(1) == Some(&b':') || path.starts_with("//");
    if absolute {
        return false;
    }
    let mut depth = dir.len();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => match depth.checked_sub(1) {
                Some(up) => depth = up,
                None => return false,
            },
            _ => depth = depth.saturating_add(1),
        }
    }
    true
}

/// Checks one dependency declaration of a manifest.
fn check_dependency(
    manifest: &Manifest,
    table: &str,
    name: &str,
    value: &toml::Value,
    out: &mut Vec<Finding>,
) {
    let line = key_line(&manifest.text, name);
    let mut report = |message: String| {
        out.push(finding(
            &manifest.path,
            line,
            ID,
            format!("{table}: {name} {message}"),
        ));
    };
    let version = match value {
        toml::Value::String(version) => Some(version.as_str()),
        toml::Value::Table(spec) => {
            if spec.contains_key("git") {
                report(String::from(
                    "is a Git dependency; a Git dependency or a fork needs a decision record",
                ));
            }
            for key in ["registry", "registry-index"] {
                if spec.contains_key(key) {
                    report(format!(
                        "names a registry (`{key}`); only crates.io is allowed"
                    ));
                }
            }
            if let Some(path) = spec.get("path").and_then(toml::Value::as_str)
                && !inside_workspace(&manifest.dir(), path)
            {
                report(format!(
                    "is a path dependency outside the workspace (`{path}`); vendored code needs \
                     a decision record"
                ));
            }
            spec.get("version").and_then(toml::Value::as_str)
        }
        _ => None,
    };
    if let Some(version) = version
        && version.contains('*')
    {
        report(format!(
            "has the version requirement `{version}`; a wildcard accepts any release"
        ));
    }
}

/// Every dependency table of a manifest: top level, per target, and the workspace's.
fn dependency_tables(table: &toml::Table) -> Vec<(String, &toml::Table)> {
    let mut tables = Vec::new();
    for key in DEPENDENCY_TABLES {
        if let Some(found) = table.get(*key).and_then(toml::Value::as_table) {
            tables.push(((*key).to_owned(), found));
        }
    }
    for (target, spec) in table
        .get("target")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flatten()
    {
        for key in DEPENDENCY_TABLES {
            if let Some(found) = spec.get(*key).and_then(toml::Value::as_table) {
                tables.push((format!("target.{target}.{key}"), found));
            }
        }
    }
    if let Some(found) = table
        .get("workspace")
        .and_then(|workspace| workspace.get("dependencies"))
        .and_then(toml::Value::as_table)
    {
        tables.push((String::from("workspace.dependencies"), found));
    }
    tables
}

pub fn check_manifest(manifest: &Manifest) -> Vec<Finding> {
    let mut out = Vec::new();
    let Some(table) = parse(&manifest.path, &manifest.text, &mut out) else {
        return out;
    };
    for section in ["patch", "replace"] {
        if table.contains_key(section) {
            out.push(finding(
                &manifest.path,
                line_of(&manifest.text, &format!("[{section}")),
                ID,
                format!(
                    "a `[{section}]` section replaces a crates.io release with other code; that \
                     needs a decision record"
                ),
            ));
        }
    }
    for (name, dependencies) in dependency_tables(&table) {
        for (dependency, value) in dependencies {
            check_dependency(manifest, &name, dependency, value, &mut out);
        }
    }
    out
}

pub fn check_deny(text: &str) -> Vec<Finding> {
    let mut out = Vec::new();
    let Some(table) = parse(DENY, text, &mut out) else {
        return out;
    };
    let get = |section: &str, key: &str| table.get(section).and_then(|value| value.get(key));
    let mut require = |section: &str, key: &str, why: &str| {
        if get(section, key).and_then(toml::Value::as_str) != Some("deny") {
            out.push(finding(
                DENY,
                line_of(text, key),
                ID,
                format!("`[{section}] {key}` must be \"deny\": {why}"),
            ));
        }
    };
    require(
        "sources",
        "unknown-registry",
        "a crate from any registry but crates.io must fail",
    );
    require(
        "sources",
        "unknown-git",
        "a crate from a Git repository must fail",
    );
    require(
        "bans",
        "wildcards",
        "a `*` version requirement accepts any release",
    );
    let registries: Vec<&str> = get("sources", "allow-registry")
        .and_then(toml::Value::as_array)
        .map(|list| list.iter().filter_map(toml::Value::as_str).collect())
        .unwrap_or_default();
    if registries
        .iter()
        .any(|registry| *registry != CRATES_IO_INDEX)
    {
        out.push(finding(
            DENY,
            line_of(text, "allow-registry"),
            ID,
            format!("`allow-registry` may name crates.io only (`{CRATES_IO_INDEX}`)"),
        ));
    }
    for key in ["allow-git", "allow-org"] {
        let allowed = get("sources", key).is_some_and(|value| match value {
            toml::Value::Array(list) => !list.is_empty(),
            toml::Value::Table(orgs) => orgs
                .values()
                .any(|value| value.as_array().is_none_or(|list| !list.is_empty())),
            _ => true,
        });
        if allowed {
            out.push(finding(
                DENY,
                line_of(text, key),
                ID,
                format!("`{key}` admits Git sources; a Git dependency needs a decision record"),
            ));
        }
    }
    let licenses = table.get("licenses");
    let allow = licenses
        .and_then(|licenses| licenses.get("allow"))
        .and_then(toml::Value::as_array);
    if !allow.is_some_and(|list| !list.is_empty() && list.iter().all(toml::Value::is_str)) {
        out.push(finding(
            DENY,
            line_of(text, "[licenses]"),
            ID,
            "`[licenses] allow` must be a non-empty list of licenses: the license policy is an \
             allow list",
        ));
    }
    for key in WIDENING_LICENSE_KEYS {
        if licenses.is_some_and(|licenses| licenses.get(*key).is_some()) {
            out.push(finding(
                DENY,
                line_of(text, key),
                ID,
                format!("`[licenses] {key}` admits licenses beyond the allow list"),
            ));
        }
    }
    out
}

/// The package names of the workspace members.
fn member_names(members: &[Manifest]) -> BTreeSet<String> {
    members
        .iter()
        .filter_map(|member| {
            let table: toml::Table = member.text.parse().ok()?;
            table
                .get("package")?
                .get("name")?
                .as_str()
                .map(str::to_owned)
        })
        .collect()
}

pub fn run() -> Result<Vec<Finding>, String> {
    let (root, members) = manifests()?;
    let mut out = check_lock(
        &repo::read(LOCK)?,
        &member_names(&members),
        PRE_RELEASE_EXCEPTIONS,
    );
    for manifest in std::iter::once(&root).chain(&members) {
        out.extend(check_manifest(manifest));
    }
    out.extend(check_deny(&repo::read(DENY)?));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{
        Manifest, PreRelease, check_deny, check_lock, check_manifest, inside_workspace, run,
    };
    use firecraft_testkit::covers;
    use std::collections::BTreeSet;

    const LOCK: &str = "version = 4\n\n\
        [[package]]\nname = \"a\"\nversion = \"0.0.1\"\ndependencies = [\"serde\"]\n\n\
        [[package]]\nname = \"serde\"\nversion = \"1.0.230\"\n\
        source = \"registry+https://github.com/rust-lang/crates.io-index\"\n\
        checksum = \"00\"\n";

    fn members() -> BTreeSet<String> {
        BTreeSet::from([String::from("a")])
    }

    fn strings(found: &[super::Finding]) -> Vec<String> {
        found.iter().map(ToString::to_string).collect()
    }

    fn lock_with(package: &str) -> String {
        format!("{LOCK}\n[[package]]\n{package}")
    }

    #[test]
    fn crates_io_packages_and_members_pass() {
        covers!("ARC-005");
        assert_eq!(
            strings(&check_lock(LOCK, &members(), &[])),
            Vec::<String>::new()
        );
        let sparse = lock_with(
            "name = \"b\"\nversion = \"1.0.0\"\nsource = \"sparse+https://index.crates.io/\"\n",
        );
        assert_eq!(
            strings(&check_lock(&sparse, &members(), &[])),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_lock_entry_from_elsewhere_is_refused() {
        covers!("ARC-005");
        let git = lock_with(
            "name = \"b\"\nversion = \"1.0.0\"\nsource = \"git+https://github.com/o/b?rev=1#1\"\n",
        );
        assert_eq!(
            strings(&check_lock(&git, &members(), &[])),
            ["Cargo.lock:15: b 1.0.0 comes from a Git repository \
                 (`git+https://github.com/o/b?rev=1#1`); a Git dependency or a fork needs a \
                 decision record [ARC-005]"]
        );
        let other = lock_with(
            "name = \"b\"\nversion = \"1.0.0\"\nsource = \"registry+https://example.com/index\"\n",
        );
        assert_eq!(check_lock(&other, &members(), &[]).len(), 1);
        let path = lock_with("name = \"vendored\"\nversion = \"1.0.0\"\n");
        assert_eq!(
            strings(&check_lock(&path, &members(), &[])),
            [
                "Cargo.lock:15: vendored 1.0.0 has no source and is not a workspace member: a \
                 path dependency outside the workspace [ARC-005]"
            ]
        );
    }

    #[test]
    fn a_pre_release_needs_a_reviewed_exception() {
        covers!("ARC-005");
        let metadata = lock_with(
            "name = \"b\"\nversion = \"1.2.3+spec-1.1.0\"\n\
             source = \"registry+https://github.com/rust-lang/crates.io-index\"\n",
        );
        assert_eq!(
            strings(&check_lock(&metadata, &members(), &[])),
            Vec::<String>::new()
        );
        for version in ["2.0.0-alpha.1", "2.0.0-beta", "2.0.0-rc.3"] {
            let lock = lock_with(&format!(
                "name = \"b\"\nversion = \"{version}\"\n\
                 source = \"registry+https://github.com/rust-lang/crates.io-index\"\n"
            ));
            let found = strings(&check_lock(&lock, &members(), &[]));
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(found[0].contains("is a pre-release"), "{found:?}");
            let excepted = [PreRelease {
                name: "b",
                reason: "a fixture",
            }];
            assert_eq!(
                strings(&check_lock(&lock, &members(), &excepted)),
                Vec::<String>::new()
            );
            let unexplained = [PreRelease {
                name: "b",
                reason: " ",
            }];
            assert_eq!(check_lock(&lock, &members(), &unexplained).len(), 1);
        }
    }

    fn manifest(path: &str, text: &str) -> Manifest {
        Manifest {
            path: path.to_owned(),
            text: text.to_owned(),
        }
    }

    #[test]
    fn manifests_name_crates_io_releases_only() {
        covers!("ARC-005");
        let good = manifest(
            "crates/a/Cargo.toml",
            "[package]\nname = \"a\"\n\n[dependencies]\nserde = \"1.0\"\n\
             b = { path = \"../b\" }\nc = { workspace = true }\n",
        );
        assert_eq!(strings(&check_manifest(&good)), Vec::<String>::new());
        let cases = [
            (
                "[dependencies]\nx = { git = \"https://github.com/o/x\" }\n",
                "is a Git dependency",
            ),
            (
                "[dev-dependencies]\nx = { version = \"1\", registry = \"corp\" }\n",
                "names a registry",
            ),
            (
                "[build-dependencies]\nx = { path = \"../../../x\" }\n",
                "outside the workspace",
            ),
            (
                "[dependencies]\nx = { path = \"C:/x\" }\n",
                "outside the workspace",
            ),
            (
                "[dependencies]\nx = \"*\"\n",
                "has the version requirement `*`",
            ),
            (
                "[dependencies]\nx = { version = \"1.*\" }\n",
                "has the version requirement `1.*`",
            ),
            (
                "[target.'cfg(windows)'.dependencies]\nx = { git = \"https://example.com/x\" }\n",
                "target.cfg(windows).dependencies: x is a Git dependency",
            ),
            (
                "[patch.crates-io]\nx = { path = \"x\" }\n",
                "a `[patch]` section",
            ),
            (
                "[replace]\n\"x:1.0.0\" = { path = \"x\" }\n",
                "a `[replace]` section",
            ),
        ];
        for (table, expected) in cases {
            let bad = manifest(
                "crates/a/Cargo.toml",
                &format!("[package]\nname = \"a\"\n{table}"),
            );
            let found = strings(&check_manifest(&bad));
            assert_eq!(found.len(), 1, "{table}: {found:?}");
            assert!(found[0].contains(expected), "{found:?}");
            assert!(found[0].starts_with("crates/a/Cargo.toml:"), "{found:?}");
        }
        let root = manifest(
            "Cargo.toml",
            "[workspace.dependencies]\nx = { git = \"https://example.com/x\" }\n\
             y = { path = \"crates/y\" }\nz = { path = \"../z\" }\n",
        );
        assert_eq!(
            strings(&check_manifest(&root)),
            [
                "Cargo.toml:2: workspace.dependencies: x is a Git dependency; a Git dependency or \
                 a fork needs a decision record [ARC-005]",
                "Cargo.toml:4: workspace.dependencies: z is a path dependency outside the \
                 workspace (`../z`); vendored code needs a decision record [ARC-005]",
            ]
        );
    }

    #[test]
    fn paths_are_judged_from_the_manifest_directory() {
        covers!("ARC-005");
        assert!(inside_workspace(&["crates", "a"], "../b"));
        assert!(inside_workspace(&["crates", "a"], "../../xtask"));
        assert!(!inside_workspace(&["crates", "a"], "../../../x"));
        assert!(!inside_workspace(&[], "../x"));
        assert!(inside_workspace(&[], "crates/./x/../y"));
        assert!(!inside_workspace(&[], "/opt/x"));
        assert!(!inside_workspace(&[], "D:\\x"));
        assert!(!inside_workspace(&["a"], "x/../../../y"));
    }

    const DENY: &str = "[licenses]\nallow = [\"MIT\"]\n\n[bans]\nwildcards = \"deny\"\n\n\
        [sources]\nunknown-registry = \"deny\"\nunknown-git = \"deny\"\n\
        allow-registry = [\"https://github.com/rust-lang/crates.io-index\"]\nallow-git = []\n";

    #[test]
    fn deny_toml_keeps_the_source_wildcard_and_license_policy() {
        covers!("ARC-005");
        assert_eq!(strings(&check_deny(DENY)), Vec::<String>::new());
        let cases = [
            (
                "unknown-registry = \"deny\"",
                "unknown-registry = \"warn\"",
                "unknown-registry",
            ),
            ("unknown-git = \"deny\"\n", "", "unknown-git"),
            ("wildcards = \"deny\"", "wildcards = \"allow\"", "wildcards"),
            (
                "allow-git = []",
                "allow-git = [\"https://github.com/o/x\"]",
                "allow-git",
            ),
            (
                "allow-git = []",
                "allow-org = { github = [\"o\"] }",
                "allow-org",
            ),
            (
                "crates.io-index\"]",
                "crates.io-index\", \"https://example.com/index\"]",
                "allow-registry",
            ),
            ("allow = [\"MIT\"]", "allow = []", "allow list"),
            ("allow = [\"MIT\"]", "copyleft = \"allow\"", "allow list"),
            (
                "allow = [\"MIT\"]",
                "allow = [\"MIT\"]\nallow-osi-fsf-free = \"both\"",
                "allow-osi-fsf-free",
            ),
        ];
        for (from, to, expected) in cases {
            let text = DENY.replace(from, to);
            assert_ne!(text, DENY, "{from}");
            let found = strings(&check_deny(&text));
            assert!(!found.is_empty(), "{to}: nothing found");
            assert!(
                found.iter().all(|f| f.starts_with("deny.toml:")),
                "{found:?}"
            );
            assert!(
                found.iter().any(|f| f.contains(expected)),
                "{expected}: {found:?}"
            );
        }
    }

    #[test]
    fn the_repository_takes_every_dependency_from_crates_io() {
        covers!("ARC-005");
        let found: Vec<String> = run().unwrap().iter().map(ToString::to_string).collect();
        assert_eq!(found, Vec::<String>::new());
    }
}
