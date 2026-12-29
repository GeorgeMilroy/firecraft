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
//! each license it is taken under from `xtask/licenses/`, which holds a text for exactly the
//! licenses `deny.toml` allows and those of its per-crate exceptions whose crates ship no license
//! file, with the authors its manifest names; a license without a text there
//! fails the bundle, as does a package whose source cannot be found. Identical texts are printed
//! once, with the packages that use them.
//!
//! ## Choices, exceptions and the standard library
//!
//! - Where an expression offers a choice (`A OR B`, or the older `A/B`), the bundle names the
//!   license FireCraft takes the package under ("used under") and gives only that license's text.
//!   The first alternative in [`PREFERENCE`] is taken: FireCraft's own licenses first, then the
//!   rest of what `deny.toml` allows, so that a license `deny.toml` does not allow is never chosen.
//!   An alternative of several licenses (`A AND B`) ranks as its least preferred one. An expression
//!   with no allowed alternative, or one that cannot be read, fails the bundle. A file of the
//!   package that holds the text of a license not taken (the GPL text of `Apache-2.0 OR
//!   GPL-2.0-only`) is left out; which license a file holds is told by phrases of its text
//!   ([`MARKERS`]), and a license not taken that has no phrases there fails the bundle rather than
//!   risk printing it.
//! - Every license taken must have its text in the bundle: when no file left holds it, the standard
//!   text is added. For `X WITH Y` that means the exception's text too, whatever files the package
//!   ships.
//! - The Rust standard library is compiled into every Rust program and has no package in the
//!   dependency graph, so its entry is fixed here ([`STD_EXPRESSION`], [`STD_COPYRIGHTS`]), at the
//!   version `rust-toolchain.toml` pins. Its facts are those of the notice every Rust toolchain
//!   installs (`share/doc/rust/COPYRIGHT-library.html`, part of the `rustc` component of the
//!   minimal profile), which a test compares with the installed toolchain's, so that raising the
//!   toolchain cannot leave the entry stale. The crates the standard library is built from are
//!   not resolved here; the entry points to that notice for theirs.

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
        "Space Grotesk",
        "2.000",
        "SIL Open Font License 1.1",
        "crates/ui-core/assets/licenses/SpaceGrotesk-OFL.txt",
    ),
    (
        "Inter",
        "4.001",
        "SIL Open Font License 1.1",
        "crates/ui-core/assets/licenses/Inter-OFL.txt",
    ),
    (
        "DM Mono",
        "1.000",
        "SIL Open Font License 1.1",
        "crates/ui-core/assets/licenses/DMMono-OFL.txt",
    ),
    (
        "Lucide (icons, as a font)",
        "1.94.0",
        "ISC License",
        "crates/ui-core/assets/licenses/Lucide-LICENSE.txt",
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
    let rust = toolchain_version(&repo::read(TOOLCHAIN)?)?;
    render(&names.version, &rust, scope, &assets, &collected, &standard)
}

/// The file that pins the toolchain, and so the version of the standard library compiled in.
const TOOLCHAIN: &str = "rust-toolchain.toml";

/// `channel` of `[toolchain]` in `rust-toolchain.toml`: the Rust release, and so the version of
/// the standard library, every artifact is built with.
pub fn toolchain_version(text: &str) -> Result<String, String> {
    let table: toml::Table = text
        .parse()
        .map_err(|error| format!("{TOOLCHAIN} is not valid TOML: {error}"))?;
    table
        .get("toolchain")
        .and_then(|toolchain| toolchain.get("channel"))
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("{TOOLCHAIN} names no `[toolchain] channel`"))
}

/// The licenses FireCraft takes a library under when its expression offers a choice, most
/// preferred first: FireCraft's own two licenses, then the rest of what `deny.toml` allows, in its
/// order. It holds exactly the licenses `deny.toml` allows (a test keeps them equal), so a choice
/// never falls on one it does not allow.
pub const PREFERENCE: &[&str] = &[
    "MIT",
    "Apache-2.0",
    "Apache-2.0 WITH LLVM-exception",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "Unicode-3.0",
    "Zlib",
    "0BSD",
    "CC0-1.0",
];

/// One license of an expression, with the exception it is taken with (`Apache-2.0 WITH
/// LLVM-exception`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Term {
    pub license: String,
    pub exception: Option<String>,
}

impl Term {
    /// The term as SPDX writes it, which is also how [`PREFERENCE`] and the standard texts name it.
    pub fn id(&self) -> String {
        match &self.exception {
            Some(exception) => format!("{} WITH {exception}", self.license),
            None => self.license.clone(),
        }
    }
}

/// An SPDX license expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expression {
    Term(Term),
    And(Vec<Expression>),
    Or(Vec<Expression>),
}

/// Reads an SPDX expression: `WITH` binds tighter than `AND`, `AND` tighter than `OR`, and
/// parentheses group. `/` is read as `OR`, as Cargo reads the manifests that still use it.
pub fn expression(text: &str) -> Result<Expression, String> {
    let spaced = text
        .replace('/', " OR ")
        .replace('(', " ( ")
        .replace(')', " ) ");
    let tokens: Vec<&str> = spaced.split_whitespace().collect();
    let mut at = 0_usize;
    let parsed = any_of(&tokens, &mut at)?;
    match tokens.get(at) {
        None => Ok(parsed),
        Some(token) => Err(format!("`{text}`: unexpected `{token}`")),
    }
}

const OPERATORS: &[&str] = &["AND", "OR", "WITH", "(", ")"];

fn any_of(tokens: &[&str], at: &mut usize) -> Result<Expression, String> {
    let mut alternatives = vec![all_of(tokens, at)?];
    while tokens.get(*at) == Some(&"OR") {
        *at = at.saturating_add(1);
        alternatives.push(all_of(tokens, at)?);
    }
    Ok(match <[Expression; 1]>::try_from(alternatives) {
        Ok([only]) => only,
        Err(alternatives) => Expression::Or(alternatives),
    })
}

fn all_of(tokens: &[&str], at: &mut usize) -> Result<Expression, String> {
    let mut parts = vec![one(tokens, at)?];
    while tokens.get(*at) == Some(&"AND") {
        *at = at.saturating_add(1);
        parts.push(one(tokens, at)?);
    }
    Ok(match <[Expression; 1]>::try_from(parts) {
        Ok([only]) => only,
        Err(parts) => Expression::And(parts),
    })
}

fn one(tokens: &[&str], at: &mut usize) -> Result<Expression, String> {
    let token = tokens.get(*at).copied();
    *at = at.saturating_add(1);
    match token {
        Some("(") => {
            let inner = any_of(tokens, at)?;
            if tokens.get(*at) != Some(&")") {
                return Err(String::from("a `(` without its `)`"));
            }
            *at = at.saturating_add(1);
            Ok(inner)
        }
        Some(license) if !OPERATORS.contains(&license) => {
            let mut exception = None;
            if tokens.get(*at) == Some(&"WITH") {
                match tokens.get(at.saturating_add(1)) {
                    Some(name) if !OPERATORS.contains(name) => {
                        exception = Some((*name).to_owned());
                        *at = at.saturating_add(2);
                    }
                    _ => return Err(format!("`{license} WITH` names no exception")),
                }
            }
            Ok(Expression::Term(Term {
                license: license.to_owned(),
                exception,
            }))
        }
        Some(other) => Err(format!("`{other}` where a license was expected")),
        None => Err(String::from("a license is missing")),
    }
}

/// The terms a package is taken under: every term an `AND` requires, and of each `OR` the
/// alternative [`PREFERENCE`] ranks first. An alternative ranks as its least preferred term; of two
/// that rank the same the one with fewer terms, then the one written first, is taken. An
/// alternative with a term outside [`PREFERENCE`] is never taken; an `OR` with none left is an
/// error. A term outside any `OR` is required, not chosen, and is kept as it is (`deny.toml`
/// judges it).
pub fn chosen(expression: &Expression) -> Result<Vec<Term>, String> {
    match expression {
        Expression::Term(term) => Ok(vec![term.clone()]),
        Expression::And(parts) => {
            let mut terms: Vec<Term> = Vec::new();
            for part in parts {
                for term in chosen(part)? {
                    if !terms.contains(&term) {
                        terms.push(term);
                    }
                }
            }
            Ok(terms)
        }
        Expression::Or(alternatives) => {
            let mut best: Option<((usize, usize), Vec<Term>)> = None;
            for alternative in alternatives {
                let terms = chosen(alternative)?;
                let ranks: Option<Vec<usize>> = terms
                    .iter()
                    .map(|term| PREFERENCE.iter().position(|id| *id == term.id()))
                    .collect();
                let Some(worst) = ranks.and_then(|ranks| ranks.into_iter().max()) else {
                    continue;
                };
                let key = (worst, terms.len());
                if best.as_ref().is_none_or(|(known, _)| key < *known) {
                    best = Some((key, terms));
                }
            }
            best.map(|(_, terms)| terms).ok_or_else(|| {
                let offered: Vec<String> = alternatives
                    .iter()
                    .flat_map(every_term)
                    .map(|term| term.id())
                    .collect();
                format!(
                    "none of the licenses offered ({}) is one deny.toml allows",
                    offered.join(", ")
                )
            })
        }
    }
}

/// Whether the expression has an `OR` anywhere.
fn offers_choice(expression: &Expression) -> bool {
    match expression {
        Expression::Term(_) => false,
        Expression::Or(_) => true,
        Expression::And(parts) => parts.iter().any(offers_choice),
    }
}

/// Every term the expression names, chosen or not.
fn every_term(expression: &Expression) -> Vec<Term> {
    match expression {
        Expression::Term(term) => vec![term.clone()],
        Expression::And(parts) | Expression::Or(parts) => {
            parts.iter().flat_map(every_term).collect()
        }
    }
}

/// Phrases that together show a text is that of a license or exception, compared without case and
/// with runs of white space as one space. They are written so that no license's phrases occur in
/// another's text: MIT's notice condition is not in MIT-0, ISC's is not in 0BSD, and Unicode's
/// grant is of "data files", not "this software".
pub const MARKERS: &[(&str, &[&str])] = &[
    (
        "MIT",
        &[
            "permission is hereby granted, free of charge, to any person obtaining a copy of this \
             software",
            "the above copyright notice and this permission notice",
        ],
    ),
    (
        "MIT-0",
        &[
            "permission is hereby granted, free of charge, to any person obtaining a copy of this \
             software",
            "furnished to do so. the software is provided",
        ],
    ),
    (
        "Apache-2.0",
        &[
            "apache license",
            "terms and conditions for use, reproduction, and distribution",
        ],
    ),
    (
        "LLVM-exception",
        &[
            "as a result of your compiling your source code, portions of this software are \
           embedded into an object form",
        ],
    ),
    (
        "BSD-2-Clause",
        &[
            "redistribution and use in source and binary forms, with or without modification, are \
           permitted",
        ],
    ),
    (
        "BSD-3-Clause",
        &[
            "redistribution and use in source and binary forms, with or without modification, are \
             permitted",
            "neither the name of",
        ],
    ),
    (
        "ISC",
        &[
            "distribute this software for any purpose with or without fee is hereby granted, \
           provided that the above copyright notice and this permission notice appear in all \
           copies",
        ],
    ),
    (
        "0BSD",
        &[
            "distribute this software for any purpose with or without fee is hereby granted. the \
           software is provided",
        ],
    ),
    (
        "Zlib",
        &[
            "altered source versions must be plainly marked as such",
            "this notice may not be removed or altered from any source distribution",
        ],
    ),
    (
        "Unicode-3.0",
        &[
            "permission is hereby granted, free of charge, to any person obtaining a copy of data \
           files",
        ],
    ),
    ("CC0-1.0", &["cc0 1.0 universal"]),
    (
        "Unlicense",
        &["this is free and unencumbered software released into the public domain"],
    ),
    ("MPL-2.0", &["mozilla public license version 2.0"]),
    ("BSL-1.0", &["boost software license - version 1.0"]),
];

/// The preamble line of every GNU license (GPL, LGPL, AGPL, of any version).
const GNU_MARKER: &[&str] =
    &["everyone is permitted to copy and distribute verbatim copies of this license document"];

/// Whether a license is copyleft: the GNU licenses and the Mozilla Public License.
fn is_copyleft(id: &str) -> bool {
    ["GPL-", "LGPL-", "AGPL-", "MPL-"]
        .iter()
        .any(|family| id.starts_with(family))
}

/// The phrases of a license or exception, if it has any.
fn marker(id: &str) -> Option<&'static [&'static str]> {
    if ["GPL-", "LGPL-", "AGPL-"]
        .iter()
        .any(|family| id.starts_with(family))
    {
        return Some(GNU_MARKER);
    }
    MARKERS
        .iter()
        .find(|(known, _)| *known == id)
        .map(|(_, phrases)| *phrases)
}

/// A text as markers are looked for in it: lower case, every run of white space one space, and
/// without the comment marks (`//`, `#`, `*`) of a license written as a source comment.
fn folded(text: &str) -> String {
    text.split_whitespace()
        .filter(|word| !word.chars().all(|mark| matches!(mark, '/' | '*' | '#')))
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Whether a folded text holds every phrase of `phrases`.
fn holds(folded_text: &str, phrases: &[&str]) -> bool {
    phrases.iter().all(|phrase| folded_text.contains(phrase))
}

/// What the bundle gives for one package: the files it keeps, the terms whose standard text it
/// adds because no kept file holds them, and the terms taken when the expression offers a choice.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub files: Vec<(String, String)>,
    pub standard: Vec<String>,
    pub used_under: Option<Vec<String>>,
}

/// The texts the bundle gives for a package with license expression (or license file)
/// `license` that ships `files` (see the module documentation).
pub fn select(license: &str, files: &[(String, String)]) -> Result<Selection, String> {
    if license.starts_with(LICENSE_FILE_PREFIX) {
        // No expression: the package's own files are all there is to give.
        return Ok(Selection {
            files: files.to_vec(),
            ..Selection::default()
        });
    }
    let parsed = expression(license)?;
    let terms = chosen(&parsed)?;
    let taken_licenses: BTreeSet<&str> = terms.iter().map(|term| term.license.as_str()).collect();
    let taken_exceptions: BTreeSet<&str> = terms
        .iter()
        .filter_map(|term| term.exception.as_deref())
        .collect();
    // The licenses and exceptions offered but not taken, whose texts must not be given.
    let mut refused: BTreeSet<String> = BTreeSet::new();
    for term in every_term(&parsed) {
        if !taken_licenses.contains(term.license.as_str()) {
            refused.insert(term.license.clone());
        }
        if let Some(exception) = &term.exception
            && !taken_exceptions.contains(exception.as_str())
        {
            refused.insert(exception.clone());
        }
    }
    let folded_files: Vec<String> = files.iter().map(|(_, text)| folded(text)).collect();
    let mut refused_markers = Vec::new();
    for id in &refused {
        match marker(id) {
            Some(phrases) => refused_markers.push((id.as_str(), phrases)),
            None if files.is_empty() => {}
            None => {
                return Err(format!(
                    "is not taken under {id}, but there is no way to tell which of its files hold \
                     the text of {id}; add its phrases to MARKERS"
                ));
            }
        }
    }
    let taken_markers: Vec<&[&str]> = taken_licenses
        .iter()
        .chain(&taken_exceptions)
        .filter_map(|id| marker(id))
        .collect();
    // A file that holds only licenses not taken is left out. One that also holds a license taken
    // is the package's notice for that license too (several licenses in one file), and is kept;
    // if it holds the text of a copyleft license not taken, the bundle fails, because that text
    // can neither be printed (a reader would take the app to be under it) nor left out.
    let mut kept = Vec::new();
    for (at, text) in folded_files.iter().enumerate() {
        let refused_here: Vec<&str> = refused_markers
            .iter()
            .filter(|(_, phrases)| holds(text, phrases))
            .map(|(id, _)| *id)
            .collect();
        if refused_here.is_empty() {
            kept.push(at);
            continue;
        }
        if !taken_markers.iter().any(|phrases| holds(text, phrases)) {
            continue;
        }
        if let Some(copyleft) = refused_here.iter().find(|id| is_copyleft(id)) {
            let name = files.get(at).map_or("a file", |(name, _)| name.as_str());
            return Err(format!(
                "{name} holds the text of {copyleft}, which it is not taken under, together with \
                 the text of a license it is taken under; the file cannot be split, so the \
                 bundle cannot be made"
            ));
        }
        kept.push(at);
    }
    let kept_hold = |id: &str| -> Option<bool> {
        marker(id).map(|phrases| {
            kept.iter().any(|at| {
                folded_files
                    .get(*at)
                    .is_some_and(|text| holds(text, phrases))
            })
        })
    };
    let mut standard = Vec::new();
    for term in &terms {
        // A license without phrases is trusted to be in the package's own files, if it ships any.
        let license_given = kept_hold(&term.license).unwrap_or(!kept.is_empty());
        let exception_given = match &term.exception {
            None => true,
            Some(exception) => kept_hold(exception).ok_or_else(|| {
                format!(
                    "is taken under {}, but there is no way to tell whether its files hold the \
                     text of {exception}; add its phrases to MARKERS",
                    term.id()
                )
            })?,
        };
        if !(license_given && exception_given) {
            standard.push(term.id());
        }
    }
    Ok(Selection {
        files: kept
            .iter()
            .filter_map(|at| files.get(*at).cloned())
            .collect(),
        standard,
        used_under: offers_choice(&parsed).then(|| terms.iter().map(Term::id).collect()),
    })
}

/// What the bundle gives for the Rust standard library: its license expression as the notice of
/// the toolchain states it for the code compiled into an app (the library itself under `MIT OR
/// Apache-2.0`, the Unicode data of `core` under `Unicode-3.0`, and `compiler-builtins`, which
/// holds code from LLVM, under `Apache-2.0 WITH LLVM-exception AND (Apache-2.0 OR MIT)`).
pub const STD_EXPRESSION: &str =
    "(MIT OR Apache-2.0) AND Unicode-3.0 AND Apache-2.0 WITH LLVM-exception";

/// The copyright holders that the toolchain's notice names for the standard library's own
/// sources, as it writes them. It also names the Fuchsia Authors, for a file compiled only for
/// Fuchsia, which FireCraft is not built for.
pub const STD_COPYRIGHTS: &[&str] = &[
    "The Rust Project Developers (see https://thanks.rust-lang.org)",
    "1991-2024 Unicode, Inc",
    "2003-2019 University of Illinois at Urbana-Champaign",
    "2014 Alex Crichton",
    "2019 The Crossbeam Project Developers",
];

/// Where every Rust toolchain installs the standard library's full notice, under its own
/// directory.
pub const STD_NOTICE: &str = "share/doc/rust/COPYRIGHT-library.html";

/// The header's statement of what is listed and how a choice of licenses is made.
fn rules_statement() -> String {
    format!(
        "A procedural macro is listed too: it runs while the app is compiled, and the code it \
         writes is compiled into the app.\nWhere a library offers a choice of licenses (`A OR B`), \
         FireCraft uses it under the license named after \"used under\", and only that license's \
         text is given for it. The first of these that the choice offers is taken, an alternative \
         of several licenses ranking as its last: {}.\n",
        PREFERENCE.join(", ")
    )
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
    rust: &str,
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
         sources of the packages; do not edit.\n{}",
        scope.describe(),
        rules_statement()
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

    out.push_str(&format!(
        "\n\n2. Rust libraries ({})\n\n",
        packages.len().saturating_add(1)
    ));
    let used_under = |selection: &Selection| {
        selection
            .used_under
            .as_ref()
            .map_or_else(String::new, |terms| {
                format!(", used under {}", terms.join(" AND "))
            })
    };
    // The standard library first: every artifact compiles it in.
    let std = select(STD_EXPRESSION, &[]).map_err(|error| {
        format!("the standard library's expression `{STD_EXPRESSION}`: {error}")
    })?;
    let mut numbers = Vec::new();
    for id in &std.standard {
        let text = standard.get(id).ok_or_else(|| {
            format!("{TEXTS_DIR} has no standard text of {id}, a license of the standard library")
        })?;
        numbers.push(cite(text, format!("Rust standard library {rust} ({id})")));
    }
    out.push_str(&format!(
        "Rust standard library {rust} (std, core and alloc, compiled into every Rust program), \
         {STD_EXPRESSION}{}: the Unicode data of core is under Unicode-3.0, and \
         compiler-builtins, which holds code from LLVM, under Apache-2.0 WITH LLVM-exception; \
         copyright {}. The crates the standard library is built from, with their licenses and \
         notices, are listed in the notice installed with every Rust {rust} toolchain, \
         {STD_NOTICE} in the toolchain's directory. Texts {}\n",
        used_under(&std),
        STD_COPYRIGHTS.join("; "),
        list(&numbers)
    ));
    for (entry, source, files) in packages {
        let who = format!("{} {}", entry.name, entry.version);
        let selection = select(&entry.license, files)
            .map_err(|error| format!("{who} ({}): {error}", entry.license))?;
        if selection.files.is_empty() && selection.standard.is_empty() {
            return Err(format!(
                "{who} ships no license file and has no license expression"
            ));
        }
        let mut numbers = Vec::new();
        for (file, text) in &selection.files {
            numbers.push(cite(text, format!("{who} ({file})")));
        }
        let mut added = Vec::new();
        for id in &selection.standard {
            let text = standard.get(id).ok_or_else(|| {
                format!(
                    "{who} ships no license file of {id}, and {TEXTS_DIR} has no standard text \
                     of it"
                )
            })?;
            added.push(cite(text, format!("{who} ({id})")));
        }
        let authors = if source.authors.is_empty() {
            String::from("nobody")
        } else {
            source.authors.join(", ")
        };
        let texts_given = if selection.files.is_empty() {
            format!(
                "the package ships no license file, so the standard text of each license is \
                 given; its manifest names as authors: {authors}. Texts {}",
                list(&added)
            )
        } else if added.is_empty() {
            list(&numbers)
        } else {
            format!(
                "{}; its files hold no text of {}, so the standard text is given; its manifest \
                 names as authors: {authors}. Texts {}",
                list(&numbers),
                selection.standard.join(", "),
                list(&added)
            )
        };
        out.push_str(&format!(
            "{who}, {}{}: {texts_given}\n",
            entry.license,
            used_under(&selection)
        ));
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
        Expression, PREFERENCE, STD_COPYRIGHTS, STD_EXPRESSION, STD_NOTICE, Scope, TEXTS_DIR, Term,
        chosen, expression, folded, holds, is_license_file, marker, normalized, render, select,
        standard_texts, toolchain_version,
    };
    use crate::licenses::{Entry, LICENSE_FILE_PREFIX, Source};
    use firecraft_testkit::covers;
    use std::collections::{BTreeMap, BTreeSet};

    fn entry(name: &str, license: &str) -> Entry {
        Entry {
            name: name.to_owned(),
            version: String::from("1.0.0"),
            license: license.to_owned(),
        }
    }

    fn file(name: &str, text: &str) -> (String, String) {
        (name.to_owned(), text.to_owned())
    }

    /// Short stand-ins for license texts: each holds the phrases that identify its license.
    const MIT: &str = "Copyright (c) A Person\n\nPermission is hereby granted, free of charge, to \
        any person obtaining a copy\nof this software ... subject to the following conditions:\n\
        The above copyright notice and this permission notice shall be included ...";
    const APACHE: &str = "Apache License\nVersion 2.0\n\nTERMS AND CONDITIONS FOR USE, REPRODUCTION, AND DISTRIBUTION";
    const LLVM: &str = "---- LLVM Exceptions to the Apache 2.0 License ----\nAs an exception, if, \
        as a result of your compiling\nyour source code, portions of this Software are embedded \
        into an Object form ...";
    const GPL: &str = "GNU GENERAL PUBLIC LICENSE\nVersion 2, June 1991\n\nEveryone is permitted \
        to copy and distribute verbatim copies\nof this license document, but changing it is not \
        allowed.";

    fn taken(text: &str) -> Vec<String> {
        chosen(&expression(text).unwrap())
            .unwrap()
            .iter()
            .map(Term::id)
            .collect()
    }

    #[test]
    fn reads_expressions_with_their_precedence_and_refuses_what_it_cannot_read() {
        covers!("REL-010");
        let term = |license: &str, exception: Option<&str>| {
            Expression::Term(Term {
                license: license.to_owned(),
                exception: exception.map(str::to_owned),
            })
        };
        assert_eq!(expression("MIT").unwrap(), term("MIT", None));
        assert_eq!(
            expression("MIT/Apache-2.0").unwrap(),
            Expression::Or(vec![term("MIT", None), term("Apache-2.0", None)])
        );
        // AND binds tighter than OR, WITH tighter than AND, parentheses group.
        assert_eq!(
            expression("Apache-2.0 WITH LLVM-exception AND MIT OR ISC").unwrap(),
            Expression::Or(vec![
                Expression::And(vec![
                    term("Apache-2.0", Some("LLVM-exception")),
                    term("MIT", None)
                ]),
                term("ISC", None),
            ])
        );
        assert_eq!(
            expression("(MIT OR Apache-2.0) AND Unicode-3.0").unwrap(),
            Expression::And(vec![
                Expression::Or(vec![term("MIT", None), term("Apache-2.0", None)]),
                term("Unicode-3.0", None),
            ])
        );
        for broken in [
            "",
            "MIT OR",
            "(MIT OR Apache-2.0",
            "MIT Apache-2.0",
            "MIT or Apache-2.0",
            "MIT WITH",
            "MIT WITH AND",
            "MIT)",
        ] {
            assert!(expression(broken).is_err(), "`{broken}` was read");
        }
    }

    #[test]
    fn a_choice_takes_the_first_license_of_the_order_and_never_one_deny_toml_does_not_allow() {
        covers!("REL-010", "SEC-080");
        assert_eq!(taken("Apache-2.0 OR GPL-2.0-only"), ["Apache-2.0"]);
        assert_eq!(taken("GPL-2.0-only OR Apache-2.0"), ["Apache-2.0"]);
        assert_eq!(taken("Zlib OR Apache-2.0 OR MIT"), ["MIT"]);
        assert_eq!(taken("Unlicense OR MIT"), ["MIT"]);
        assert_eq!(taken("BSD-3-Clause OR Apache-2.0"), ["Apache-2.0"]);
        assert_eq!(
            taken("Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT"),
            ["MIT"]
        );
        assert_eq!(
            taken("(MIT OR Apache-2.0) AND Unicode-3.0"),
            ["MIT", "Unicode-3.0"]
        );
        assert_eq!(
            taken("ISC AND (Apache-2.0 OR ISC) AND MIT AND (Apache-2.0 OR ISC OR MIT-0)"),
            ["ISC", "Apache-2.0", "MIT"]
        );
        // An alternative of several licenses ranks as its least preferred one.
        assert_eq!(taken("(MIT AND Zlib) OR ISC"), ["ISC"]);
        assert_eq!(taken("(MIT AND ISC) OR Zlib"), ["MIT", "ISC"]);
        // A license outside any choice is required, not chosen, and is kept.
        assert_eq!(taken("CDLA-Permissive-2.0"), ["CDLA-Permissive-2.0"]);
        let error = chosen(&expression("GPL-2.0-only OR MPL-2.0").unwrap()).unwrap_err();
        assert!(error.contains("GPL-2.0-only, MPL-2.0"), "{error}");
        assert!(chosen(&expression("MIT AND (LGPL-2.1-or-later OR MIT-0)").unwrap()).is_err());
    }

    #[test]
    fn the_order_holds_exactly_what_deny_toml_allows_and_starts_with_firecrafts_own_licenses() {
        covers!("REL-010", "SEC-080");
        let deny: toml::Table = toml::from_str(&crate::repo::read("deny.toml").unwrap()).unwrap();
        let allowed: BTreeSet<&str> = deny["licenses"]["allow"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| id.as_str().unwrap())
            .collect();
        let order: BTreeSet<&str> = PREFERENCE.iter().copied().collect();
        assert_eq!(order, allowed);
        assert_eq!(order.len(), PREFERENCE.len(), "a license is ranked twice");
        assert_eq!(PREFERENCE.get(..2), Some(["MIT", "Apache-2.0"].as_slice()));
    }

    #[test]
    fn each_standard_text_is_told_by_its_own_phrases_and_by_no_other_licenses() {
        covers!("REL-010");
        let texts = standard_texts().unwrap();
        for (id, text) in &texts {
            let text = folded(text);
            for other in PREFERENCE
                .iter()
                .chain(&["MIT-0", "Unlicense", "GPL-2.0-only"])
            {
                let parts: Vec<&str> = other.split(" WITH ").collect();
                let found = parts.iter().all(|part| holds(&text, marker(part).unwrap()));
                // The three-clause BSD license holds the two-clause one's grant, and the text
                // with the LLVM exception holds the Apache License.
                let contained = matches!(
                    (id.as_str(), *other),
                    ("BSD-3-Clause", "BSD-2-Clause")
                        | ("Apache-2.0 WITH LLVM-exception", "Apache-2.0")
                );
                assert_eq!(
                    found,
                    id == other || contained,
                    "{other} in the text of {id}"
                );
            }
        }
    }

    #[test]
    fn only_the_files_of_the_license_taken_are_given() {
        covers!("REL-010", "UX-166");
        // Apache-2.0 OR GPL-2.0-only: the GPL's file is left out.
        let files = [file("LICENSE-APACHE", APACHE), file("LICENSE-GPLv2", GPL)];
        let selection = select("Apache-2.0 OR GPL-2.0-only", &files).unwrap();
        assert_eq!(selection.files, [file("LICENSE-APACHE", APACHE)]);
        assert!(selection.standard.is_empty());
        assert_eq!(selection.used_under, Some(vec![String::from("Apache-2.0")]));
        // A notice that names no license is kept; a choice taken from a file that is missing is
        // given as the standard text.
        let files = [
            file("COPYING", "Dual-licensed."),
            file(
                "UNLICENSE",
                "This is free and \
            unencumbered software released into the public domain.",
            ),
        ];
        let selection = select("Unlicense OR MIT", &files).unwrap();
        assert_eq!(selection.files, [file("COPYING", "Dual-licensed.")]);
        assert_eq!(selection.standard, ["MIT"]);
        // No choice: nothing is said about one, and every file is kept.
        let selection = select("MIT", &[file("LICENSE", MIT)]).unwrap();
        assert_eq!(selection.used_under, None);
        assert_eq!(selection.files.len(), 1);
        let only_file = format!("{LICENSE_FILE_PREFIX}LICENSE");
        let selection = select(&only_file, &[file("LICENSE", GPL)]).unwrap();
        assert_eq!(selection.files.len(), 1);
        // One file with the texts of a license taken and a permissive one not taken is the
        // package's notice for both, and is kept; with a copyleft one it cannot be given.
        let mixed = format!(
            "{MIT}\n\nMIT No Attribution\nPermission is hereby granted, free of \
            charge, to any person obtaining a copy of this software ... furnished to do so.\n\n\
            THE SOFTWARE IS PROVIDED"
        );
        let selection = select("MIT AND (ISC OR MIT-0)", &[file("LICENSE", &mixed)]).unwrap();
        assert_eq!(selection.files.len(), 1);
        let mixed = format!("{APACHE}\n\n{GPL}");
        let error = select("Apache-2.0 OR GPL-2.0-only", &[file("LICENSE", &mixed)]).unwrap_err();
        assert!(
            error.starts_with("LICENSE holds the text of GPL-2.0-only"),
            "{error}"
        );
        // A license not taken whose text cannot be told apart fails, unless there are no files.
        let error = select("Foo-1.0 OR MIT", &[file("LICENSE-MIT", MIT)]).unwrap_err();
        assert!(error.contains("Foo-1.0"), "{error}");
        assert_eq!(select("Foo-1.0 OR MIT", &[]).unwrap().standard, ["MIT"]);
    }

    #[test]
    fn a_license_with_an_exception_brings_the_exceptions_text() {
        covers!("REL-010");
        let id = "Apache-2.0 WITH LLVM-exception";
        // The package's Apache License alone lacks the exception: the standard text is added.
        let selection = select(id, &[file("LICENSE-APACHE", APACHE)]).unwrap();
        assert_eq!(selection.standard, [id]);
        assert_eq!(selection.files.len(), 1);
        // A file with both needs nothing more.
        let both = format!("{APACHE}\n\n{LLVM}");
        assert!(
            select(id, &[file("LICENSE", &both)])
                .unwrap()
                .standard
                .is_empty()
        );
        assert_eq!(select(id, &[]).unwrap().standard, [id]);
        // An exception whose text cannot be recognised fails.
        let error =
            select("Apache-2.0 WITH Foo-exception", &[file("LICENSE", APACHE)]).unwrap_err();
        assert!(error.contains("Foo-exception"), "{error}");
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
        // A license admitted for one crate only, whose text the bundle needs because a shipped
        // crate under it has no license file of its own (`clipboard-win`).
        let excepted: BTreeSet<String> = deny["licenses"]["exceptions"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|exception| exception["allow"].as_array().unwrap().iter())
            .map(|id| id.as_str().unwrap().to_owned())
            .collect();
        let texts = standard_texts().unwrap();
        let have: BTreeSet<String> = texts.keys().cloned().collect();
        let beyond: BTreeSet<String> = have.difference(&allowed).cloned().collect();
        assert!(
            allowed.is_subset(&have),
            "{TEXTS_DIR} lacks {:?}",
            allowed.difference(&have).collect::<Vec<_>>()
        );
        assert!(
            beyond.is_subset(&excepted),
            "{TEXTS_DIR} holds a text of a license deny.toml admits nowhere: {beyond:?}"
        );
        assert_eq!(
            beyond,
            BTreeSet::from(["BSL-1.0".to_owned()]),
            "{TEXTS_DIR} must hold exactly these beyond the allowed ones"
        );
        assert!(texts["BSL-1.0"].contains("Boost Software License - Version 1.0"));
        assert!(texts["MIT"].contains("Permission is hereby granted, free of charge"));
        assert!(texts["Apache-2.0"].contains("TERMS AND CONDITIONS FOR USE"));
        assert!(texts["Apache-2.0 WITH LLVM-exception"].contains("LLVM Exceptions"));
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

    fn standard() -> BTreeMap<String, String> {
        BTreeMap::from([
            (String::from("MIT"), format!("{MIT}\n")),
            (String::from("Zlib"), String::from("Zlib text")),
            (String::from("Unicode-3.0"), String::from("Unicode text")),
            (
                String::from("Apache-2.0 WITH LLVM-exception"),
                format!("{APACHE}\n{LLVM}"),
            ),
        ])
    }

    #[test]
    fn groups_identical_texts_falls_back_to_standard_texts_and_refuses_what_it_cannot_cover() {
        covers!("REL-010", "UX-166");
        let standard = standard();
        let assets = [("Font", "1.0", "OFL", String::from("font license\r\n"))];
        let author = Source {
            authors: vec![String::from("Synthetic Author")],
            ..Source::default()
        };
        let packages = vec![
            (
                entry("alpha", "MIT"),
                Source::default(),
                vec![(String::from("LICENSE"), format!("{MIT}  \r\n\r\n"))],
            ),
            (entry("beta", "MIT OR Zlib"), author.clone(), Vec::new()),
            (
                entry("self_cell", "Apache-2.0 OR GPL-2.0-only"),
                Source::default(),
                vec![file("LICENSE-APACHE", APACHE), file("LICENSE-GPLv2", GPL)],
            ),
        ];
        let text = render("0.0.1", "1.2.3", Scope::Web, &assets, &packages, &standard).unwrap();
        assert!(text.starts_with("FireCraft 0.0.1: third-party licenses\n"));
        assert!(text.contains("in the web app,"));
        assert!(text.contains("Font 1.0, under the OFL: text [1]\n"));
        assert!(text.contains("2. Rust libraries (4)\n"));
        // The same MIT text, once, used by the standard library and both packages.
        assert!(text.contains("alpha 1.0.0, MIT: [2]\n"));
        assert!(text.contains(
            "beta 1.0.0, MIT OR Zlib, used under MIT: the package ships no license file"
        ));
        assert!(text.contains("Synthetic Author. Texts [2]\n"));
        assert_eq!(text.matches("free of charge").count(), 1);
        assert!(text.contains(
            "==== [2] ====\nUsed by: Rust standard library 1.2.3 (MIT), alpha 1.0.0 (LICENSE), \
             beta 1.0.0 (MIT)\n"
        ));
        assert!(!text.contains("Zlib text"));
        assert!(
            text.contains(
                "self_cell 1.0.0, Apache-2.0 OR GPL-2.0-only, used under Apache-2.0: [5]\n"
            )
        );
        assert!(!text.contains("GNU GENERAL PUBLIC LICENSE"));
        assert!(text.contains("3. License texts (5)"));
        // A license without a standard text, or nothing at all, cannot be accounted for.
        for license in ["ISC", "", "MIT OR"] {
            let unknown = vec![(entry("gamma", license), author.clone(), Vec::new())];
            let error =
                render("0.0.1", "1.2.3", Scope::Web, &assets, &unknown, &standard).unwrap_err();
            assert!(error.starts_with("gamma 1.0.0"), "{error}");
        }
        let unresolved = vec![(
            entry("gamma", "GPL-3.0-only OR MPL-2.0"),
            author,
            Vec::new(),
        )];
        let error = render(
            "0.0.1",
            "1.2.3",
            Scope::Web,
            &assets,
            &unresolved,
            &standard,
        )
        .unwrap_err();
        assert!(error.contains("deny.toml allows"), "{error}");
        assert_eq!(normalized("\n a \r\nb  \n\n"), " a\nb");
    }

    #[test]
    fn the_header_says_procedural_macros_are_listed_and_how_a_choice_is_made() {
        covers!("UX-166", "REL-010");
        let text = render("0.0.1", "1.2.3", Scope::Web, &[], &[], &standard()).unwrap();
        let header = text.split("\n\n1. ").next().unwrap();
        assert!(header.contains(
            "A procedural macro is listed too: it runs while the app is compiled, and the code it \
             writes is compiled into the app."
        ));
        assert!(header.contains("FireCraft uses it under the license named after \"used under\""));
        assert!(header.contains(&PREFERENCE.join(", ")));
    }

    #[test]
    fn the_standard_library_is_listed_first_with_the_texts_of_what_it_is_taken_under() {
        covers!("REL-010", "UX-166");
        let packages = vec![(
            entry("alpha", "MIT"),
            Source::default(),
            vec![file("L", MIT)],
        )];
        let text = render(
            "0.0.1",
            "1.2.3",
            Scope::Windows,
            &[],
            &packages,
            &standard(),
        )
        .unwrap();
        let section = text.split("2. Rust libraries (2)\n\n").nth(1).unwrap();
        let first = section.lines().next().unwrap();
        assert!(first.starts_with(
            "Rust standard library 1.2.3 (std, core and alloc, compiled into every Rust program), \
             (MIT OR Apache-2.0) AND Unicode-3.0 AND Apache-2.0 WITH LLVM-exception, used under \
             MIT AND Unicode-3.0 AND Apache-2.0 WITH LLVM-exception: "
        ));
        for copyright in STD_COPYRIGHTS {
            assert!(first.contains(copyright), "{copyright}");
        }
        assert!(first.contains(STD_NOTICE));
        assert!(first.ends_with("Texts [1] [2] [3]"));
        assert!(text.contains("Used by: Rust standard library 1.2.3 (Unicode-3.0)\n"));
        assert!(
            text.contains(
                "Used by: Rust standard library 1.2.3 (Apache-2.0 WITH LLVM-exception)\n"
            )
        );
        // Without a standard text of what the library is taken under, there is no bundle.
        let mut missing = standard();
        missing.remove("Unicode-3.0");
        assert!(render("0.0.1", "1.2.3", Scope::Web, &[], &[], &missing).is_err());
        assert_eq!(
            toolchain_version("[toolchain]\nchannel = \"1.2.3\"\n").unwrap(),
            "1.2.3"
        );
        assert!(toolchain_version("[toolchain]\n").is_err());
        let pinned = crate::repo::read("rust-toolchain.toml").unwrap();
        assert!(toolchain_version(&pinned).is_ok());
    }

    /// The fixed entry against the notice the installed toolchain ships with the `rustc`
    /// component, which every profile installs: when a new Rust release changes what the
    /// standard library's own sources are under, or who holds their copyright, this fails until
    /// the entry is brought in line.
    #[test]
    fn the_standard_library_entry_matches_the_notice_of_the_installed_toolchain() {
        covers!("REL-010");
        let rustc = std::env::var_os("RUSTC").unwrap_or("rustc".into());
        let output = std::process::Command::new(rustc)
            .args(["--print", "sysroot"])
            .output()
            .unwrap();
        let mut path = std::path::PathBuf::from(String::from_utf8(output.stdout).unwrap().trim());
        path.extend(STD_NOTICE.split('/'));
        let notice = std::fs::read_to_string(&path).unwrap();
        assert!(notice.contains(
            "The Rust Standard Library is dual-licensed under Apache 2.0 and MIT terms."
        ));
        // The section on the library's own sources, before the crates it is built from.
        let own = notice
            .split("id=\"in-tree-files\"")
            .nth(1)
            .and_then(|rest| rest.split("id=\"out-of-tree-dependencies\"").next())
            .unwrap();
        let field = |name: &str| -> BTreeSet<String> {
            let tag = format!("<b>{name}:</b> ");
            own.split(&tag)
                .skip(1)
                .filter_map(|rest| rest.split('<').next())
                .map(|value| value.trim().to_owned())
                .collect()
        };
        // Fuchsia's file is compiled only for Fuchsia, which FireCraft is not built for.
        let fuchsia_license = "BSD-2-Clause AND (Apache-2.0 OR MIT)";
        let fuchsia_copyright = "2016 The Fuchsia Authors";
        assert_eq!(
            field("License"),
            BTreeSet::from(
                [
                    "Apache-2.0 OR MIT",
                    "Unicode-3.0",
                    "Apache-2.0 WITH LLVM-exception AND (Apache-2.0 OR MIT)",
                    fuchsia_license,
                ]
                .map(String::from)
            )
        );
        let mut copyrights: BTreeSet<String> = STD_COPYRIGHTS
            .iter()
            .map(|text| (*text).to_owned())
            .collect();
        copyrights.insert(String::from(fuchsia_copyright));
        assert_eq!(field("Copyright"), copyrights);
        // Each license above is covered by what the entry is taken under.
        let entry = taken(STD_EXPRESSION);
        for license in [
            "Apache-2.0 OR MIT",
            "Unicode-3.0",
            "Apache-2.0 WITH LLVM-exception AND (Apache-2.0 OR MIT)",
        ] {
            for id in taken(license) {
                assert!(entry.contains(&id), "{license}: {id}");
            }
        }
    }
}
