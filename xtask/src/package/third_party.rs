//! The third-party license bundle (REL-010, UX-166): the full license texts of every Rust
//! library an artifact links and of every bundled asset, generated, never written by hand.
//!
//! Each artifact carries the bundle of exactly what it contains, as `THIRD-PARTY-LICENSES.txt`:
//! the Windows artifacts the desktop app and CLI for `x86_64-pc-windows-msvc`, the disk image
//! both for the two macOS targets, the web archive the browser app. The release also carries the
//! bundle of all three, as `FireCraft-<version>-third-party-licenses.txt`, which `package
//! licenses` writes. The packages come from [`crate::licenses::resolve`], the same resolution as
//! the list About shows.
//!
//! For each package the bundle holds the license files of its source in the local Cargo registry:
//! every top-level file named `LICENSE*`, `LICENCE*`, `COPYING*`, `NOTICE*` or `UNLICENSE`, and the
//! file its manifest names as `license-file`. A package that ships none gets the standard text of
//! each license of its expression from `xtask/licenses/`, which holds a text for exactly the
//! licenses `deny.toml` allows, with the authors its manifest names; a license without a text there
//! fails the bundle, as does a package whose source cannot be found. Identical texts are printed
//! once, with the packages that use them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::{Names, OUT_DIR, PRODUCT};
use crate::licenses::{self, Entry, LICENSE_FILE_PREFIX, Source};
use crate::repo;

/// The standard license texts, one file per license `deny.toml` allows.
pub const TEXTS_DIR: &str = "xtask/licenses";

/// The bundled fonts and icons: name, version, license, and the file of its license text.
pub const ASSETS: &[(&str, &str, &str, &str)] = &[
    (
        "Inter",
        "4.001",
        "SIL Open Font License 1.1",
        "crates/ui/assets/fonts/Inter-OFL.txt",
    ),
    (
        "JetBrains Mono",
        "2.211",
        "SIL Open Font License 1.1",
        "crates/ui/assets/fonts/JetBrainsMono-OFL.txt",
    ),
    (
        "Lucide (icons, as a font)",
        "1.94.0",
        "ISC License",
        "crates/ui/assets/fonts/Lucide-LICENSE.txt",
    ),
];

/// What a bundle covers: its title, and the apps and targets whose packages it lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Windows,
    MacOs,
    Web,
    /// Everything the release contains: the three above.
    Release,
}

const DESKTOP_APPS: &[&str] = &[super::DESKTOP_APP, super::CLI_APP];

impl Scope {
    fn builds(self) -> Vec<(&'static [&'static str], &'static str)> {
        match self {
            Self::Windows => vec![(DESKTOP_APPS, "x86_64-pc-windows-msvc")],
            Self::MacOs => vec![
                (DESKTOP_APPS, "x86_64-apple-darwin"),
                (DESKTOP_APPS, "aarch64-apple-darwin"),
            ],
            Self::Web => vec![(&["firecraft-web"], "wasm32-unknown-unknown")],
            Self::Release => [Self::Windows, Self::MacOs, Self::Web]
                .into_iter()
                .flat_map(Self::builds)
                .collect(),
        }
    }

    fn describe(self) -> &'static str {
        match self {
            Self::Windows => "the Windows x64 desktop app and command-line interface",
            Self::MacOs => {
                "the macOS desktop app and command-line interface (Intel and Apple silicon)"
            }
            Self::Web => "the web app",
            Self::Release => {
                "every artifact of this release: the Windows and macOS desktop apps and \
                 command-line interfaces and the web app"
            }
        }
    }
}

/// `package licenses`: the release's bundle, in the output directory.
pub fn run(names: &Names) -> Result<(), String> {
    let text = bundle(names, Scope::Release)?;
    let path = super::out_dir()?.join(names.licenses());
    super::write(&path, text.as_bytes(), &names.licenses())?;
    println!(
        "wrote {OUT_DIR}/{} ({} bytes)",
        names.licenses(),
        text.len()
    );
    Ok(())
}

/// The bundle of `scope`, collected from the registry sources.
pub fn bundle(names: &Names, scope: Scope) -> Result<String, String> {
    let workspace = licenses::workspace_names()?;
    let sources = licenses::sources()?;
    let mut packages = BTreeSet::new();
    for (apps, target) in scope.builds() {
        packages.extend(licenses::resolve(apps, target, &workspace, &sources)?);
    }
    let standard = standard_texts()?;
    let mut collected = Vec::new();
    for entry in &packages {
        let source = sources
            .get(&(entry.name.clone(), entry.version.clone()))
            .ok_or_else(|| {
                format!(
                    "{} {} is not in `cargo metadata`, so its license files cannot be found",
                    entry.name, entry.version
                )
            })?;
        let files = license_files(&source.dir, source.license_file.as_deref())?;
        collected.push((entry.clone(), source.clone(), files));
    }
    let mut assets = Vec::new();
    for (name, version, license, file) in ASSETS {
        assets.push((*name, *version, *license, repo::read(file)?));
    }
    render(&names.version, scope, &assets, &collected, &standard)
}

/// The standard texts in `xtask/licenses/`, by license identifier (`Apache-2.0 WITH
/// LLVM-exception` is in `Apache-2.0-WITH-LLVM-exception.txt`).
pub fn standard_texts() -> Result<BTreeMap<String, String>, String> {
    let dir = repo::path(TEXTS_DIR)?;
    let entries =
        std::fs::read_dir(&dir).map_err(|error| format!("cannot read {TEXTS_DIR}: {error}"))?;
    let mut texts = BTreeMap::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("cannot read {TEXTS_DIR}: {error}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(id) = name.strip_suffix(".txt") else {
            return Err(format!(
                "{TEXTS_DIR}/{name} is not a license text (`<id>.txt`)"
            ));
        };
        let text = std::fs::read_to_string(entry.path())
            .map_err(|error| format!("cannot read {TEXTS_DIR}/{name}: {error}"))?;
        texts.insert(id.replace("-WITH-", " WITH "), text);
    }
    Ok(texts)
}

/// Whether a top-level file name is a license or notice file.
pub fn is_license_file(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    ["LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE"]
        .iter()
        .any(|prefix| upper.starts_with(prefix))
}

/// The license files of a package's source directory, by name, sorted.
fn license_files(dir: &Path, license_file: Option<&str>) -> Result<Vec<(String, String)>, String> {
    let shown = dir.file_name().map_or_else(
        || String::from("a package"),
        |name| name.to_string_lossy().into_owned(),
    );
    let entries = std::fs::read_dir(dir).map_err(|error| {
        format!("cannot read the source of {shown} ({error}); run `cargo fetch --locked`")
    })?;
    let mut names: BTreeSet<String> = BTreeSet::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("cannot read the source of {shown}: {error}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_file() && is_license_file(&name) {
            names.insert(name);
        }
    }
    if let Some(file) = license_file {
        names.insert(file.replace('\\', "/"));
    }
    let mut files = Vec::new();
    for name in names {
        let mut path = dir.to_path_buf();
        path.extend(name.split('/'));
        let bytes = std::fs::read(&path)
            .map_err(|error| format!("cannot read {name} of {shown}: {error}"))?;
        let text =
            String::from_utf8(bytes).map_err(|_| format!("{name} of {shown} is not UTF-8 text"))?;
        files.push((name, text));
    }
    Ok(files)
}

/// The license identifiers of an SPDX expression, with `WITH` exceptions kept with their
/// license.
pub fn identifiers(expression: &str) -> Vec<String> {
    let spaced = expression.replace(['(', ')'], " ");
    let words: Vec<&str> = spaced.split_whitespace().collect();
    let mut ids: Vec<String> = Vec::new();
    let mut index = 0_usize;
    while let Some(word) = words.get(index) {
        index = index.saturating_add(1);
        if matches!(*word, "AND" | "OR") {
            continue;
        }
        if words.get(index) == Some(&"WITH")
            && let Some(exception) = words.get(index.saturating_add(1))
        {
            ids.push(format!("{word} WITH {exception}"));
            index = index.saturating_add(2);
            continue;
        }
        if !ids.iter().any(|id| id == word) {
            ids.push((*word).to_owned());
        }
    }
    ids
}

/// A text as it is compared and printed: Unix line ends, no trailing spaces, no blank lines at
/// either end.
fn normalized(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(|line| line.trim_end_matches(['\r', ' ', '\t']))
        .collect();
    lines.join("\n").trim_matches('\n').to_owned()
}

/// One package with its source and license files.
pub type Collected = (Entry, Source, Vec<(String, String)>);

/// The bundle's text.
pub fn render(
    version: &str,
    scope: Scope,
    assets: &[(&str, &str, &str, String)],
    packages: &[Collected],
    standard: &BTreeMap<String, String>,
) -> Result<String, String> {
    // Each distinct text, with who uses it under which file name.
    let mut texts: Vec<(String, Vec<String>)> = Vec::new();
    let mut cite = |text: &str, user: String| -> usize {
        let text = normalized(text);
        let at = match texts.iter().position(|(known, _)| *known == text) {
            Some(at) => at,
            None => {
                texts.push((text, Vec::new()));
                texts.len().saturating_sub(1)
            }
        };
        if let Some((_, users)) = texts.get_mut(at) {
            users.push(user);
        }
        at.saturating_add(1)
    };

    let mut out = format!(
        "{PRODUCT} {version}: third-party licenses\n\n\
         This file lists the third-party works in {}, and gives the full text of every license \
         they are under.\nFireCraft itself is licensed under either of the Apache License, \
         Version 2.0 (LICENSE-APACHE) or the MIT license (LICENSE-MIT), at your option; see \
         NOTICE.\nGenerated by `cargo xtask package licenses` from the dependency graph and the \
         sources of the packages; do not edit.\n",
        scope.describe()
    );
    out.push_str("\n\n1. Fonts and icons\n\n");
    for (name, asset_version, license, text) in assets {
        let number = cite(text, format!("{name} {asset_version}"));
        out.push_str(&format!(
            "{name} {asset_version}, under the {license}: text [{number}]\n"
        ));
    }
    out.push_str(
        "\nFireCraft's own icon is original work of the FireCraft contributors, under \
         FireCraft's license.\n",
    );

    out.push_str(&format!("\n\n2. Rust libraries ({})\n\n", packages.len()));
    for (entry, source, files) in packages {
        let mut numbers = Vec::new();
        if files.is_empty() {
            let expression = entry
                .license
                .strip_prefix(LICENSE_FILE_PREFIX)
                .map_or(entry.license.as_str(), |_| "");
            let ids = identifiers(expression);
            if ids.is_empty() {
                return Err(format!(
                    "{} {} ships no license file and has no license expression",
                    entry.name, entry.version
                ));
            }
            for id in ids {
                let text = standard.get(&id).ok_or_else(|| {
                    format!(
                        "{} {} ships no license file, and {TEXTS_DIR} has no standard text of \
                         {id}",
                        entry.name, entry.version
                    )
                })?;
                numbers.push(cite(
                    text,
                    format!("{} {} ({id})", entry.name, entry.version),
                ));
            }
            out.push_str(&format!(
                "{} {}, {}: the package ships no license file, so the standard text of each \
                 license is given; its manifest names as authors: {}. Texts {}\n",
                entry.name,
                entry.version,
                entry.license,
                if source.authors.is_empty() {
                    String::from("nobody")
                } else {
                    source.authors.join(", ")
                },
                list(&numbers)
            ));
        } else {
            for (file, text) in files {
                numbers.push(cite(
                    text,
                    format!("{} {} ({file})", entry.name, entry.version),
                ));
            }
            out.push_str(&format!(
                "{} {}, {}: {}\n",
                entry.name,
                entry.version,
                entry.license,
                list(&numbers)
            ));
        }
    }

    out.push_str(&format!("\n\n3. License texts ({})\n", texts.len()));
    for (index, (text, users)) in texts.iter().enumerate() {
        out.push_str(&format!(
            "\n\n==== [{}] ====\nUsed by: {}\n\n{text}\n",
            index.saturating_add(1),
            users.join(", ")
        ));
    }
    Ok(out)
}

fn list(numbers: &[usize]) -> String {
    numbers
        .iter()
        .map(|number| format!("[{number}]"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::{
        Scope, TEXTS_DIR, identifiers, is_license_file, normalized, render, standard_texts,
    };
    use crate::licenses::{Entry, Source};
    use firecraft_testkit::covers;
    use std::collections::{BTreeMap, BTreeSet};

    fn entry(name: &str, license: &str) -> Entry {
        Entry {
            name: name.to_owned(),
            version: String::from("1.0.0"),
            license: license.to_owned(),
        }
    }

    #[test]
    fn reads_the_licenses_of_an_expression() {
        covers!("REL-010");
        assert_eq!(identifiers("MIT OR Apache-2.0"), ["MIT", "Apache-2.0"]);
        assert_eq!(
            identifiers("(MIT OR Apache-2.0) AND Unicode-3.0"),
            ["MIT", "Apache-2.0", "Unicode-3.0"]
        );
        assert_eq!(
            identifiers("Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT"),
            ["Apache-2.0 WITH LLVM-exception", "Apache-2.0", "MIT"]
        );
        assert!(identifiers("").is_empty());
        for name in [
            "LICENSE",
            "LICENSE-MIT",
            "license.md",
            "COPYING",
            "NOTICE.txt",
            "UNLICENSE",
        ] {
            assert!(is_license_file(name), "{name}");
        }
        assert!(!is_license_file("README.md"));
    }

    #[test]
    fn there_is_a_standard_text_for_exactly_the_licenses_deny_toml_allows() {
        covers!("REL-010", "SEC-080");
        let deny: toml::Table = toml::from_str(&crate::repo::read("deny.toml").unwrap()).unwrap();
        let allowed: BTreeSet<String> = deny["licenses"]["allow"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| id.as_str().unwrap().to_owned())
            .collect();
        let texts = standard_texts().unwrap();
        let have: BTreeSet<String> = texts.keys().cloned().collect();
        assert_eq!(have, allowed, "{TEXTS_DIR} must hold exactly these");
        assert!(texts["MIT"].contains("Permission is hereby granted, free of charge"));
        assert!(texts["Apache-2.0"].contains("TERMS AND CONDITIONS FOR USE"));
        assert!(texts["Apache-2.0 WITH LLVM-exception"].contains("LLVM Exceptions"));
    }

    #[test]
    fn groups_identical_texts_falls_back_to_standard_texts_and_refuses_what_it_cannot_cover() {
        covers!("REL-010", "UX-166");
        let standard = BTreeMap::from([
            (String::from("MIT"), String::from("MIT text\n")),
            (String::from("Zlib"), String::from("Zlib text")),
        ]);
        let assets = [("Font", "1.0", "OFL", String::from("font license\r\n"))];
        let author = Source {
            authors: vec![String::from("Synthetic Author")],
            ..Source::default()
        };
        let packages = vec![
            (
                entry("alpha", "MIT"),
                Source::default(),
                vec![(String::from("LICENSE"), String::from("MIT text  \r\n\r\n"))],
            ),
            (entry("beta", "MIT OR Zlib"), author.clone(), Vec::new()),
        ];
        let text = render("0.0.1", Scope::Web, &assets, &packages, &standard).unwrap();
        assert!(text.starts_with("FireCraft 0.0.1: third-party licenses\n"));
        assert!(text.contains("in the web app,"));
        assert!(text.contains("Font 1.0, under the OFL: text [1]\n"));
        assert!(text.contains("alpha 1.0.0, MIT: [2]\n"));
        // The same MIT text, once, used by both.
        assert!(text.contains("beta 1.0.0, MIT OR Zlib: the package ships no license file"));
        assert!(text.contains("Synthetic Author. Texts [2] [3]\n"));
        assert_eq!(text.matches("MIT text").count(), 1);
        assert!(text.contains(
            "==== [2] ====\nUsed by: alpha 1.0.0 (LICENSE), beta 1.0.0 (MIT)\n\nMIT text\n"
        ));
        assert!(text.contains("3. License texts (3)"));
        // A license without a standard text, or nothing at all, cannot be accounted for.
        for license in ["ISC", ""] {
            let unknown = vec![(entry("gamma", license), author.clone(), Vec::new())];
            let error = render("0.0.1", Scope::Web, &assets, &unknown, &standard).unwrap_err();
            assert!(
                error.starts_with("gamma 1.0.0 ships no license file"),
                "{error}"
            );
        }
        assert_eq!(normalized("\n a \r\nb  \n\n"), " a\nb");
    }
}
