//! Reading the repository: the thin shell around the checks, which themselves only see values.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::catalog::{Catalog, Doc, Milestone, Problem, parse_completed};
use crate::process;
use crate::specs::{self, Input};

pub const MILESTONES: &str = "docs/specs/milestones.toml";

/// The absolute path of a repository path written with `/`.
pub fn path(relative: &str) -> Result<PathBuf, String> {
    let mut path = process::workspace_root()?;
    path.extend(relative.split('/'));
    Ok(path)
}

/// The repository path, with `/`, of an absolute path inside the repository. Both sides are
/// canonicalized first, since paths from cargo and from the build can differ in form (on Windows,
/// the case of the drive letter or a `\\?\` prefix).
pub fn relative(absolute: &Path) -> Option<String> {
    let root = std::fs::canonicalize(process::workspace_root().ok()?).ok()?;
    let absolute = std::fs::canonicalize(absolute).ok()?;
    let relative = absolute.strip_prefix(&root).ok()?;
    let parts: Vec<String> = relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect();
    Some(parts.join("/"))
}

pub fn read(relative: &str) -> Result<String, String> {
    let path = path(relative)?;
    std::fs::read_to_string(&path).map_err(|error| format!("cannot read {relative}: {error}"))
}

/// Every file Git tracks, plus new files it does not ignore, that exists on disk, as repository
/// paths with `/`. New files count so that a check sees a change before it is committed.
pub fn files() -> Result<Vec<String>, String> {
    let output = process::git(&[
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
    ])?;
    let root = process::workspace_root()?;
    let mut files: BTreeSet<String> = BTreeSet::new();
    for name in output.split('\0').filter(|name| !name.is_empty()) {
        let mut absolute = root.clone();
        absolute.extend(name.split('/'));
        if absolute.is_file() {
            files.insert(name.to_owned());
        }
    }
    Ok(files.into_iter().collect())
}

/// Every Markdown file with its text, and every file and directory path, for the document
/// checks.
pub fn load_markdown() -> Result<Input, String> {
    let files = files()?;
    let mut markdown = BTreeMap::new();
    let mut paths = BTreeSet::new();
    for file in &files {
        if Path::new(file)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
        {
            markdown.insert(file.clone(), read(file)?);
        }
        paths.insert(file.clone());
        let mut parent = file.as_str();
        while let Some((dir, _)) = parent.rsplit_once('/') {
            paths.insert(dir.to_owned());
            parent = dir;
        }
    }
    Ok(Input { markdown, paths })
}

/// The documents under `docs/` and what they define. Fails when a definition is broken, since
/// the other checks cannot trust the catalog then; `cargo xtask specs` names the problems.
pub fn catalog() -> Result<(Vec<Doc>, Catalog), String> {
    let input = load_markdown()?;
    let docs = specs::docs(&input);
    let (catalog, problems) = Catalog::build(&docs);
    if let Some(problem) = problems.first() {
        return Err(format!(
            "the documents define IDs inconsistently ({problem}{}); run `cargo xtask specs`",
            if problems.len() > 1 { ", and more" } else { "" }
        ));
    }
    Ok((docs, catalog))
}

/// The completed milestones (QA-037).
pub fn completed() -> Result<Vec<Milestone>, String> {
    parse_completed(&read(MILESTONES)?).map_err(|error| format!("{MILESTONES}: {error}"))
}

/// Prints problems and turns them into the result of a check.
pub fn report(check: &str, problems: &[Problem]) -> Result<(), String> {
    for problem in problems {
        println!("{check}: {problem}");
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(format!("{check}: {} problem(s)", problems.len()))
    }
}

/// The Rust files of `xtask/src`, each named as often as `text` stands in it: for the tests that
/// hold a call to the places it is meant for. Such a test writes `text` so that it
/// does not find itself.
#[cfg(test)]
pub fn places_in_xtask(text: &str) -> Vec<String> {
    let mut places = Vec::new();
    for file in files().unwrap() {
        if file.starts_with("xtask/src/") && file.ends_with(".rs") {
            let count = read(&file).unwrap().matches(text).count();
            places.extend(std::iter::repeat_n(file, count));
        }
    }
    places
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use firecraft_testkit::covers;

    use super::{Problem, report};

    /// Set for the run of the test below that prints.
    const PRINTS: &str = "XTASK_TEST_PRINTS_PROBLEMS";

    #[test]
    fn problems_are_printed_on_standard_output() {
        covers!("QA-093");
        if std::env::var_os(PRINTS).is_some() {
            let problem = Problem::new("somewhere", 0, "found by the test");
            assert_eq!(
                report("check", &[problem]).unwrap_err(),
                "check: 1 problem(s)"
            );
            return;
        }
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "repo::tests::problems_are_printed_on_standard_output",
                "--nocapture",
            ])
            .env(PRINTS, "1")
            .output()
            .unwrap();
        assert!(output.status.success());
        let line = "check: somewhere: found by the test";
        assert!(String::from_utf8_lossy(&output.stdout).contains(line));
        assert!(!String::from_utf8_lossy(&output.stderr).contains(line));
    }
}
