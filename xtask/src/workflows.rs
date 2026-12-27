//! `cargo xtask workflows`: nothing in the repository runs on GitHub's machines (QA-095).
//!
//! The owner switched GitHub Actions off completely on 2026-12-27 (ADR-0020): the checks run on
//! the machine that pushes, with `cargo xtask ci`. This check keeps a workflow, a composite action
//! or a Dependabot configuration (whose updates run on Actions as well) from coming back unnoticed,
//! with a merge, a revert or a copied template. The files that were there are in the history, up to
//! the commit that ADR-0020 names; they come back by a new decision, together with the checks of
//! them that went with them.
//!
//! What it cannot show: whether Actions, Dependabot and code scanning are switched off in the
//! repository's settings on GitHub, which are not in the repository.

use crate::repo;
use crate::rules::{Finding, printable};

/// Folders below which GitHub Actions reads files, in lower case.
const FOLDERS: &[&str] = &[".github/workflows/", ".github/actions/"];
/// The names of the file that makes a folder an action, wherever the folder is.
const ACTION_FILES: &[&str] = &["action.yml", "action.yaml"];
/// The configuration of Dependabot, whose updates run on Actions.
const DEPENDABOT_FILES: &[&str] = &[".github/dependabot.yml", ".github/dependabot.yaml"];

/// What `path` would run on GitHub, if anything. The case of a name is ignored: a file system that
/// ignores it would hide the difference.
fn runs_on_github(path: &str) -> Option<&'static str> {
    let path = path.to_ascii_lowercase();
    let name = path.rsplit('/').next().unwrap_or_default();
    if DEPENDABOT_FILES.contains(&path.as_str()) {
        Some("a Dependabot configuration, whose updates run on GitHub Actions")
    } else if ACTION_FILES.contains(&name) {
        Some("an action")
    } else if FOLDERS.iter().any(|folder| path.starts_with(folder)) {
        Some("a file of GitHub Actions")
    } else {
        None
    }
}

fn check(files: &[String]) -> Vec<Finding> {
    files
        .iter()
        .filter_map(|path| {
            let what = runs_on_github(path)?;
            Some(Finding {
                file: printable(path),
                line: 1,
                requirement: "QA-095",
                message: format!(
                    "this is {what}; the owner decided on 2026-12-27 that nothing runs there \
                     (docs/decisions/0020-no-github-actions.md). Remove it, or change that \
                     decision first"
                ),
            })
        })
        .collect()
}

pub fn run() -> Result<(), String> {
    let findings = check(&repo::files()?);
    if findings.is_empty() {
        println!(
            "workflows: no workflow, no action and no Dependabot configuration (QA-095, ADR-0020); \
             whether Actions is switched off in the repository's settings is not seen here"
        );
        return Ok(());
    }
    for found in &findings {
        eprintln!("{found}");
    }
    Err(format!(
        "workflows: {} file(s) that would run on GitHub's machines",
        findings.len()
    ))
}

#[cfg(test)]
mod tests {
    use super::{check, run};
    use firecraft_testkit::covers;

    fn refused(path: &str) -> bool {
        let found = check(&[path.to_owned()]);
        for finding in &found {
            assert!(finding.message.contains("0020"), "{finding}");
        }
        !found.is_empty()
    }

    #[test]
    fn a_workflow_an_action_and_a_dependabot_file_are_refused() {
        covers!("QA-095");
        for path in [
            ".github/workflows/pr.yml",
            ".github/workflows/nightly.yaml",
            ".github/workflows/notes.md",
            ".github/actions/install-tools/action.yml",
            ".github/actions/install-tools/install.sh",
            "tools/setup/action.yaml",
            "action.yml",
            ".github/dependabot.yml",
            ".github/dependabot.yaml",
            ".GitHub/Workflows/PR.yml",
            ".github/Dependabot.yml",
        ] {
            assert!(refused(path), "{path}");
        }
        for path in [
            ".github/CODEOWNERS",
            ".github/PULL_REQUEST_TEMPLATE.md",
            ".github/ISSUE_TEMPLATE/bug.yml",
            "docs/workflows/pr.yml",
            "crates/model/src/action.rs",
            "docs/transaction.yml",
        ] {
            assert!(!refused(path), "{path}");
        }
    }

    #[test]
    fn a_name_that_holds_a_line_break_stays_on_one_line() {
        covers!("QA-095");
        let found = check(&[String::from(".github/workflows/a\nb.yml")]);
        assert_eq!(found.len(), 1);
        assert!(!found[0].to_string().contains('\n'), "{found:?}");
    }

    #[test]
    fn the_repository_has_none_of_them() {
        covers!("QA-095");
        assert_eq!(run(), Ok(()));
    }
}
