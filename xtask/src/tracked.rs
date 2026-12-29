//! That the rows of the gate left the tracked files as they were (QA-065, QA-093): a test that
//! writes over the picture or the list it is compared with passes whatever it saw.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::ci::Ran;
use crate::process;

/// The files of a working tree that are not as a commit has them, each with the hash of what it
/// holds, or none where it is gone: the tracked ones, and the untracked ones that git does not
/// ignore.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changed {
    /// The last commit when the run began. Both looks compare with it, so that a commit made
    /// meanwhile hides nothing, and is no change by itself.
    base: String,
    files: BTreeMap<String, Option<Vec<u8>>>,
}

impl Changed {
    /// Those of the workspace now, at the start of the run.
    pub fn now() -> Result<Self, String> {
        Self::begin(&process::workspace_root()?)
    }

    fn begin(root: &Path) -> Result<Self, String> {
        let base = git(root, &["rev-parse", "--verify", "HEAD"])?;
        Self::since(root, base.trim())
    }

    fn since(root: &Path, base: &str) -> Result<Self, String> {
        let tracked = git(
            root,
            &["diff", "--name-only", "--no-renames", "-z", base, "--"],
        )?;
        let untracked = git(
            root,
            &["ls-files", "--others", "--exclude-standard", "-z", "--"],
        )?;
        let mut files = BTreeMap::new();
        for name in tracked.split('\0').chain(untracked.split('\0')) {
            // Another repository inside this one is named as a folder, and is not looked into.
            if name.is_empty() || name.ends_with('/') {
                continue;
            }
            let held = match std::fs::read(root.join(name)) {
                Ok(bytes) => Some(Sha256::digest(&bytes).to_vec()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(format!("cannot read {name}: {error}")),
            };
            files.insert(name.to_owned(), held);
        }
        Ok(Self {
            base: base.to_owned(),
            files,
        })
    }

    /// The files that are not in `after` as they are here.
    fn differing<'a>(&'a self, after: &'a Self) -> Vec<&'a str> {
        let names: BTreeSet<&String> = self.files.keys().chain(after.files.keys()).collect();
        names
            .into_iter()
            .filter(|name| self.files.get(*name) != after.files.get(*name))
            .map(String::as_str)
            .collect()
    }
}

/// What `git <args>` prints in `root`. A monitor of the file system that says nothing would hide a
/// change, so none is asked, and nothing is written to the index while others may use it. A
/// failure is one line: git may add its whole usage text.
fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let mut all = vec!["--no-optional-locks", "-c", "core.fsmonitor=false"];
    all.extend(args);
    let captured = process::git_capture_in(root, &all)?;
    if captured.success {
        return Ok(captured.stdout);
    }
    let why = captured
        .stderr
        .lines()
        .next()
        .unwrap_or("it gave no reason");
    let what = args.first().copied().unwrap_or_default();
    Err(format!("`git {what}` failed: {why}"))
}

/// The row `tracked files`: nothing changed since `before` was read, at the start of the run.
pub fn row(before: &Result<Changed, String>) -> Result<Ran, String> {
    look(before, &process::workspace_root()?)
}

fn look(before: &Result<Changed, String>, root: &Path) -> Result<Ran, String> {
    let before = match before {
        Ok(before) => before,
        Err(reason) => return Ok(Ran::NotRun(reason.clone())),
    };
    let after = match Changed::since(root, &before.base) {
        Ok(after) => after,
        Err(reason) => return Ok(Ran::NotRun(reason)),
    };
    let names = before.differing(&after);
    if names.is_empty() {
        println!("tracked files: as they were when the run began, and no file is new");
        return Ok(Ran::Passed);
    }
    Err(format!(
        "{} file(s) of the working tree changed while the checks ran, so what they proved is not \
         this tree: {}",
        names.len(),
        names.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::{Changed, look};
    use crate::ci::Ran;
    use crate::scratch_repository::Repository;
    use firecraft_testkit::covers;

    /// A repository with two files and one that git ignores.
    fn repository() -> Repository {
        let repository = Repository::new("tracked");
        write(&repository, "picture.png", "committed");
        write(&repository, "notes.md", "committed");
        write(&repository, ".gitignore", "*.new.png\n");
        commit(&repository);
        repository
    }

    fn write(repository: &Repository, name: &str, text: &str) {
        std::fs::write(repository.path().join(name), text).unwrap();
    }

    fn commit(repository: &Repository) {
        repository.git(&["add", "--all"]);
        repository.git(&["commit", "--quiet", "--message=change"]);
    }

    #[test]
    fn a_tracked_file_that_is_not_as_it_was_fails_the_row() {
        covers!("QA-065", "QA-093");
        let repository = repository();
        let begin = || Changed::begin(repository.path());
        let failure = |before: &_| look(before, repository.path()).unwrap_err();
        let passes = |before: &_| look(before, repository.path()) == Ok(Ran::Passed);

        // A clean tree, and one with changes that were there before, stay as they are.
        assert!(passes(&begin()));
        write(&repository, "notes.md", "edited");
        write(&repository, "draft.md", "never added");
        let edited = begin();
        assert!(passes(&edited));

        // Written over, removed, edited again, or put back.
        write(&repository, "picture.png", "drawn");
        let said = failure(&edited);
        assert!(said.starts_with("1 file(s) of the working tree"), "{said}");
        assert!(said.ends_with(": picture.png"), "{said}");
        std::fs::remove_file(repository.path().join("picture.png")).unwrap();
        assert!(failure(&edited).ends_with(": picture.png"));
        write(&repository, "picture.png", "committed");
        assert!(passes(&edited));
        write(&repository, "notes.md", "edited again");
        assert!(failure(&edited).ends_with(": notes.md"));
        write(&repository, "notes.md", "committed");
        assert!(failure(&edited).ends_with(": notes.md"));
    }

    #[test]
    fn a_commit_made_meanwhile_hides_no_change_and_is_none_by_itself() {
        covers!("QA-065", "QA-093");
        let repository = repository();
        let begin = || Changed::begin(repository.path());
        write(&repository, "notes.md", "edited");
        write(&repository, "draft.md", "added later");
        let edited = begin();
        commit(&repository);
        assert_eq!(look(&edited, repository.path()), Ok(Ran::Passed));

        write(&repository, "picture.png", "drawn");
        commit(&repository);
        let said = look(&edited, repository.path()).unwrap_err();
        assert!(said.ends_with(": picture.png"), "{said}");
        assert_eq!(look(&begin(), repository.path()), Ok(Ran::Passed));
    }

    #[test]
    fn a_new_file_that_git_does_not_ignore_fails_the_row() {
        covers!("QA-065", "QA-093");
        let repository = repository();
        let clean = Changed::begin(repository.path());
        write(&repository, "drawn.new.png", "what a failed test draws");
        assert_eq!(look(&clean, repository.path()), Ok(Ran::Passed));
        // A picture that was missing, written by its own test.
        write(&repository, "missing.png", "drawn");
        let said = look(&clean, repository.path()).unwrap_err();
        assert!(said.ends_with(": missing.png"), "{said}");
    }

    #[test]
    fn without_git_nothing_is_known_which_is_no_pass() {
        covers!("QA-093");
        let unknown = Err(String::from("no git"));
        let repository = repository();
        assert_eq!(
            look(&unknown, repository.path()),
            Ok(Ran::NotRun(String::from("no git")))
        );
        // A folder that is no repository, and a base that is not there: one line each.
        let before = Changed::begin(repository.path());
        std::fs::remove_dir_all(repository.path().join(".git")).unwrap();
        let Ok(Ran::NotRun(gone)) = look(&before, repository.path()) else {
            panic!("the repository is gone");
        };
        for said in [gone, Changed::begin(repository.path()).unwrap_err()] {
            assert!(said.starts_with("`git "), "{said}");
            assert_eq!(said.lines().count(), 1, "{said}");
        }
    }
}
