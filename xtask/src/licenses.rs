//! `cargo xtask licenses`: the list of Rust libraries compiled into the shipped apps, which
//! About shows with their licenses (UX-166), and from which the release's third-party license
//! bundle is collected (`cargo xtask package licenses`, REL-010).
//!
//! ## What the list holds, and why it is exact
//!
//! The list holds every package whose code a shipped app links, for each target it is built for,
//! resolved the way that app's release build resolves it:
//!
//! - The desktop apps (`firecraft` and `firecraft-cli`) are released from one build of the two
//!   together, for each desktop target; the browser app (`firecraft-web`) alone for
//!   `wasm32-unknown-unknown`. Each is resolved with `cargo tree -p <apps> --target <target>
//!   -e normal`. `cargo tree` resolves features with the feature resolver of the workspace
//!   (resolver 3) for exactly the packages it is given, and without dev-dependencies when the
//!   edge kinds leave them out, as a release build does. `cargo metadata`, which this check used
//!   before, unifies the features of every workspace member, dev-dependencies included, and so
//!   listed packages that no release build compiles (a test's dev-dependency turned on an
//!   optional `rand_core`, for one).
//! - Build dependencies are left out (`-e normal` does not follow them): they run on the build
//!   machine and put no code of theirs into the binary. What a build script compiles into the
//!   binary (the C sources of a `-sys` crate, for example) belongs to the package whose build
//!   script it is, which is a normal dependency and listed.
//! - A procedural macro is listed, because the code it writes into the binary is its own; what
//!   only a procedural macro uses (its parser, for example) is not, because it runs inside the
//!   compiler and none of its code reaches the binary. The tree is read without de-duplication,
//!   so that a package that a macro and a linked crate both use is still found through the
//!   linked one.
//! - The workspace's own crates are FireCraft itself, and are not listed.
//!
//! Each line is the package's name, version and license expression, separated by tabs, sorted.
//! `--write` writes the list; without it the command fails when the checked-in list differs from
//! what the dependency graph gives, so a dependency cannot change unlisted.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::{process, repo};

/// The checked-in list, embedded by `firecraft-ui-core`.
pub const LIST: &str = "crates/ui-core/assets/rust-libraries.tsv";

/// A release build: the apps built together, and the targets it is made for.
pub struct Build {
    pub apps: &'static [&'static str],
    pub targets: &'static [&'static str],
}

/// The release builds of the shipped apps.
pub const BUILDS: &[Build] = &[
    Build {
        apps: &["firecraft", "firecraft-cli"],
        targets: DESKTOP,
    },
    Build {
        apps: &["firecraft-web"],
        targets: &["wasm32-unknown-unknown"],
    },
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
pub const NO_EXPRESSION: &str = "see the package's license file";

/// Separates the package from its license in each line of `cargo tree --format`.
const FIELD_SEPARATOR: char = '\t';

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

/// The names of the workspace's own packages.
pub fn workspace_names() -> Result<BTreeSet<String>, String> {
    let output = process::cargo_output(&["metadata", "--format-version", "1", "--no-deps"])?;
    let json: Value = serde_json::from_slice(&output)
        .map_err(|error| format!("cannot parse the output of `cargo metadata`: {error}"))?;
    let names: BTreeSet<String> = json
        .get("packages")
        .and_then(Value::as_array)
        .ok_or("malformed `cargo metadata` output: no packages")?
        .iter()
        .filter_map(|package| package.get("name").and_then(Value::as_str))
        .map(str::to_owned)
        .collect();
    if names.is_empty() {
        return Err(String::from("`cargo metadata` lists no workspace package"));
    }
    Ok(names)
}

/// Every package the shipped apps compile in, over all their builds and targets.
pub fn gather() -> Result<BTreeSet<Entry>, String> {
    let workspace = workspace_names()?;
    let sources = sources()?;
    let mut all = BTreeSet::new();
    for build in BUILDS {
        for target in build.targets {
            all.extend(resolve(build.apps, target, &workspace, &sources)?);
        }
    }
    Ok(all)
}

/// The packages that the release build of `apps` for `target` links (see the module
/// documentation), with the license file named for a package without a license expression.
pub fn resolve(
    apps: &[&str],
    target: &str,
    workspace: &BTreeSet<String>,
    sources: &Sources,
) -> Result<BTreeSet<Entry>, String> {
    let format = format!("{{p}}{FIELD_SEPARATOR}{{l}}");
    let mut args = vec!["tree", "--locked"];
    for app in apps {
        args.extend(["--package", app]);
    }
    args.extend([
        "--target",
        target,
        "--edges",
        "normal",
        "--prefix",
        "depth",
        "--no-dedupe",
        "--charset",
        "ascii",
        "--format",
        &format,
    ]);
    let output = process::cargo_output(&args)?;
    let text = String::from_utf8(output)
        .map_err(|_| String::from("`cargo tree` printed text that is not UTF-8"))?;
    let found =
        linked(&text, workspace).map_err(|error| format!("`cargo tree` for {target}: {error}"))?;
    found
        .into_iter()
        .map(|entry| name_license_file(entry, sources))
        .collect()
}

/// A package without a license expression is listed with the file its manifest names
/// (`license-file`); without either it cannot be accounted for.
fn name_license_file(mut entry: Entry, sources: &Sources) -> Result<Entry, String> {
    if entry.license != NO_EXPRESSION {
        return Ok(entry);
    }
    let file = sources
        .get(&(entry.name.clone(), entry.version.clone()))
        .and_then(|source| source.license_file.as_deref())
        .ok_or_else(|| {
            format!(
                "{} {} has neither a license expression nor a license file",
                entry.name, entry.version
            )
        })?;
    entry.license = format!("{LICENSE_FILE_PREFIX}{}", clean(file));
    Ok(entry)
}

/// How the list names the license of a package that has only a license file.
pub const LICENSE_FILE_PREFIX: &str = "see its license file ";

/// Where a package's source is, from `cargo metadata`: its directory, the license file its
/// manifest names, and its authors.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Source {
    pub dir: std::path::PathBuf,
    pub license_file: Option<String>,
    pub authors: Vec<String>,
}

/// Every package of the lock file, by name and version.
pub type Sources = std::collections::BTreeMap<(String, String), Source>;

/// The sources of every package of the lock file.
pub fn sources() -> Result<Sources, String> {
    let output = process::cargo_output(&["metadata", "--format-version", "1", "--locked"])?;
    let json: Value = serde_json::from_slice(&output)
        .map_err(|error| format!("cannot parse the output of `cargo metadata`: {error}"))?;
    sources_of(&json)
}

fn sources_of(json: &Value) -> Result<Sources, String> {
    let mut sources = Sources::new();
    for package in json
        .get("packages")
        .and_then(Value::as_array)
        .ok_or("malformed `cargo metadata` output: no packages")?
    {
        let text = |key: &str| package.get(key).and_then(Value::as_str);
        let (Some(name), Some(version), Some(manifest)) =
            (text("name"), text("version"), text("manifest_path"))
        else {
            return Err(String::from(
                "malformed `cargo metadata` output: a package without a name, version or manifest",
            ));
        };
        let dir = std::path::Path::new(manifest)
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_default();
        let authors = package
            .get("authors")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        sources.insert(
            (name.to_owned(), version.to_owned()),
            Source {
                dir,
                license_file: text("license_file").map(str::to_owned),
                authors,
            },
        );
    }
    Ok(sources)
}

/// One line of `cargo tree --prefix depth --format "{p}<tab>{l}"`.
#[derive(Debug, PartialEq, Eq)]
struct Line<'a> {
    depth: usize,
    name: &'a str,
    version: &'a str,
    proc_macro: bool,
    license: &'a str,
}

/// Reads one line: the depth in digits, `name vVERSION`, then optional ` (proc-macro)`, a
/// source path in parentheses and ` (*)`, then the separator and the license expression.
fn line(text: &str) -> Result<Line<'_>, String> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let (depth, rest) = text.split_at_checked(digits).unwrap_or(("", text));
    let depth: usize = depth
        .parse()
        .map_err(|_| format!("a line without a depth: {text}"))?;
    let (package, license) = rest
        .split_once(FIELD_SEPARATOR)
        .ok_or_else(|| format!("a line without a license field: {text}"))?;
    let mut words = package.split(' ');
    let name = words.next().unwrap_or_default();
    let version = words
        .next()
        .and_then(|version| version.strip_prefix('v'))
        .ok_or_else(|| format!("a line without a version: {text}"))?;
    if name.is_empty() || version.is_empty() {
        return Err(format!("a line without a package: {text}"));
    }
    let proc_macro = package.contains(" (proc-macro)");
    Ok(Line {
        depth,
        name,
        version,
        proc_macro,
        license: license.trim(),
    })
}

/// The packages whose code the tree `text` links, apart from the workspace's own: see the module
/// documentation for what is left out and why.
pub fn linked(text: &str, workspace: &BTreeSet<String>) -> Result<BTreeSet<Entry>, String> {
    let mut entries = BTreeSet::new();
    // While inside a procedural macro's dependencies: the depth of the macro.
    let mut inside_macro: Option<usize> = None;
    let mut roots = 0_usize;
    for text in text.lines().filter(|line| !line.trim().is_empty()) {
        let line = line(text)?;
        if let Some(depth) = inside_macro {
            if line.depth > depth {
                continue;
            }
            inside_macro = None;
        }
        if line.depth == 0 {
            roots = roots.saturating_add(1);
        }
        if line.proc_macro {
            inside_macro = Some(line.depth);
        }
        if workspace.contains(line.name) {
            continue;
        }
        if line.depth == 0 {
            return Err(format!("the tree starts at {}, not at an app", line.name));
        }
        let license = if line.license.is_empty() {
            NO_EXPRESSION
        } else {
            line.license
        };
        entries.insert(Entry {
            name: clean(line.name),
            version: clean(line.version),
            license: clean(license),
        });
    }
    if roots == 0 {
        return Err(String::from("the tree is empty"));
    }
    Ok(entries)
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

/// The entries of a list written by [`render`].
#[cfg(test)]
pub fn parse(text: &str) -> Result<BTreeSet<Entry>, String> {
    let mut entries = BTreeSet::new();
    for line in text.lines().map(|line| line.trim_end_matches('\r')) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        let [name, version, license] = fields.as_slice() else {
            return Err(format!("{LIST}: `{line}` is not three fields"));
        };
        entries.insert(Entry {
            name: (*name).to_owned(),
            version: (*version).to_owned(),
            license: (*license).to_owned(),
        });
    }
    Ok(entries)
}

/// Whether the checked-in list says the same as the generated one, whatever line endings a
/// checkout gave it.
pub fn is_current(checked_in: &str, generated: &str) -> bool {
    checked_in.replace("\r\n", "\n") == generated
}

#[cfg(test)]
mod tests {
    use super::{
        Entry, LICENSE_FILE_PREFIX, NO_EXPRESSION, Source, Sources, is_current, linked,
        name_license_file, parse, render, sources_of,
    };
    use firecraft_testkit::covers;
    use std::collections::BTreeSet;

    fn workspace() -> BTreeSet<String> {
        ["firecraft", "firecraft-ui", "firecraft-cli"]
            .into_iter()
            .map(String::from)
            .collect()
    }

    /// A tree as `cargo tree --prefix depth --no-dedupe --format "{p}\t{l}"` prints it.
    const TREE: &str = "\
0firecraft v0.0.1 (/w/apps/firecraft)\tMIT OR Apache-2.0
1firecraft-ui v0.0.1 (/w/crates/ui)\tMIT OR Apache-2.0
2alpha v1.0.0\tMIT
3delta v2.1.0\t
2serde v1.0.230\tMIT OR Apache-2.0
3serde_derive v1.0.230 (proc-macro)\tMIT OR Apache-2.0
4syn v3.0.10\tMIT OR Apache-2.0
5proc-macro2 v1.0.107\tMIT OR Apache-2.0
4quote v1.0.40\tMIT OR Apache-2.0
2gamma v0.3.0\tISC
3proc-macro2 v1.0.107\tMIT OR Apache-2.0
0firecraft-cli v0.0.1 (/w/apps/firecraft-cli)\tMIT OR Apache-2.0
1alpha v1.0.0\tMIT
";

    #[test]
    fn lists_linked_packages_and_macros_but_not_what_only_a_macro_uses() {
        covers!("UX-166", "REL-010");
        let entries = linked(TREE, &workspace()).unwrap();
        let names: Vec<(&str, &str)> = entries
            .iter()
            .map(|entry| (entry.name.as_str(), entry.version.as_str()))
            .collect();
        // `syn` and `quote` are used only by the macro; `proc-macro2` is also linked through
        // `gamma`, so it is listed. The workspace's own crates are not.
        assert_eq!(
            names,
            [
                ("alpha", "1.0.0"),
                ("delta", "2.1.0"),
                ("gamma", "0.3.0"),
                ("proc-macro2", "1.0.107"),
                ("serde", "1.0.230"),
                ("serde_derive", "1.0.230"),
            ]
        );
        let delta = entries.iter().find(|entry| entry.name == "delta").unwrap();
        assert_eq!(delta.license, NO_EXPRESSION);
    }

    #[test]
    fn a_tree_that_cannot_be_read_is_an_error() {
        covers!("UX-166");
        assert!(linked("", &workspace()).is_err());
        assert!(linked("0other v1.0.0\tMIT\n", &workspace()).is_err());
        assert!(linked("firecraft v0.0.1\tMIT\n", &workspace()).is_err());
        assert!(linked("0firecraft v0.0.1\n", &workspace()).is_err());
        assert!(linked("0firecraft 0.0.1\tMIT\n", &workspace()).is_err());
    }

    #[test]
    fn the_list_is_one_tab_separated_line_per_library_and_stale_when_it_differs() {
        covers!("UX-166");
        let entries: BTreeSet<Entry> = [Entry {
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
        assert_eq!(parse(&text).unwrap(), entries);
        assert!(parse("alpha\t1.0.0\n").is_err());
        assert!(is_current(&text, &text));
        assert!(is_current(&text.replace('\n', "\r\n"), &text));
        assert!(!is_current(&text.replace("1.0.0", "1.0.1"), &text));
    }

    #[test]
    fn a_package_with_only_a_license_file_is_listed_with_it_and_one_with_neither_is_refused() {
        covers!("UX-166", "REL-010");
        let entry = |name: &str| Entry {
            name: name.to_owned(),
            version: String::from("1.0.0"),
            license: String::from(NO_EXPRESSION),
        };
        let mut sources = Sources::new();
        sources.insert(
            (String::from("filed"), String::from("1.0.0")),
            Source {
                license_file: Some(String::from("LICENSE.txt")),
                ..Source::default()
            },
        );
        let filed = name_license_file(entry("filed"), &sources).unwrap();
        assert_eq!(filed.license, format!("{LICENSE_FILE_PREFIX}LICENSE.txt"));
        assert!(name_license_file(entry("bare"), &sources).is_err());
        let expressed = Entry {
            license: String::from("MIT"),
            ..entry("bare")
        };
        assert_eq!(
            name_license_file(expressed.clone(), &sources).unwrap(),
            expressed
        );
    }

    #[test]
    fn reads_where_each_package_comes_from() {
        covers!("REL-010");
        let json = serde_json::json!({ "packages": [{
            "name": "alpha", "version": "1.0.0", "license_file": null,
            "manifest_path": "/registry/alpha-1.0.0/Cargo.toml", "authors": ["A Person"],
        }] });
        let sources = sources_of(&json).unwrap();
        let alpha = &sources[&(String::from("alpha"), String::from("1.0.0"))];
        assert_eq!(alpha.dir, std::path::Path::new("/registry/alpha-1.0.0"));
        assert_eq!(alpha.authors, ["A Person"]);
        assert!(sources_of(&serde_json::json!({ "packages": [{ "name": "x" }] })).is_err());
    }

    /// The generator against `cargo tree` itself, on the real workspace for this machine's
    /// target, so that the rule of the module documentation cannot drift from what cargo
    /// resolves: every package the release build links (`-e normal,no-proc-macro`) is listed,
    /// what is listed besides is a procedural macro, and the checked-in list holds all of it.
    #[test]
    fn the_list_for_this_machine_matches_what_cargo_tree_resolves() {
        covers!("UX-166", "REL-010");
        let rustc = std::process::Command::new(std::env::var_os("RUSTC").unwrap_or("rustc".into()))
            .arg("-vV")
            .output()
            .unwrap();
        let rustc = String::from_utf8(rustc.stdout).unwrap();
        let host = rustc
            .lines()
            .find_map(|line| line.strip_prefix("host: "))
            .unwrap()
            .trim()
            .to_owned();
        let workspace = super::workspace_names().unwrap();
        let listed = super::resolve(
            &["firecraft", "firecraft-cli"],
            &host,
            &workspace,
            &super::sources().unwrap(),
        )
        .unwrap();
        let tree = |edges: &str| -> std::collections::BTreeSet<(String, String, bool)> {
            let output = crate::process::cargo_output(&[
                "tree",
                "--locked",
                "--offline",
                "--package",
                "firecraft",
                "--package",
                "firecraft-cli",
                "--target",
                &host,
                "--edges",
                edges,
                "--prefix",
                "none",
                "--format",
                "{p}",
            ])
            .unwrap();
            String::from_utf8(output)
                .unwrap()
                .lines()
                .filter_map(|line| {
                    let mut words = line.split(' ');
                    let name = words.next()?.to_owned();
                    let version = words.next()?.strip_prefix('v')?.to_owned();
                    Some((name, version, line.contains("(proc-macro)")))
                })
                .filter(|(name, _, _)| !workspace.contains(name))
                .collect()
        };
        let linked = tree("normal,no-proc-macro");
        let macros: std::collections::BTreeSet<(String, String)> = tree("normal")
            .into_iter()
            .filter(|(_, _, proc_macro)| *proc_macro)
            .map(|(name, version, _)| (name, version))
            .collect();
        let names: std::collections::BTreeSet<(String, String)> = listed
            .iter()
            .map(|entry| (entry.name.clone(), entry.version.clone()))
            .collect();
        assert!(!linked.is_empty());
        for (name, version, _) in &linked {
            assert!(
                names.contains(&(name.clone(), version.clone())),
                "{name} {version} is linked but not listed"
            );
        }
        for (name, version) in &names {
            let is_linked = linked.iter().any(|(n, v, _)| n == name && v == version);
            assert!(
                is_linked || macros.contains(&(name.clone(), version.clone())),
                "{name} {version} is listed but neither linked nor a procedural macro"
            );
        }
        let checked_in = parse(&crate::repo::read(super::LIST).unwrap()).unwrap();
        for entry in &listed {
            assert!(
                checked_in.contains(entry),
                "{} {} is missing from {}",
                entry.name,
                entry.version,
                super::LIST
            );
        }
    }
}
