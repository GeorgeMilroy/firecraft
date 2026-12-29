//! That the rows of the gate left the tracked files as they were (QA-065, QA-093): a test that
//! writes over the picture or the list it is compared with passes whatever it saw.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::ci::Ran;
use crate::process;

/// The tracked files of a working tree that differ from its last commit, each with the hash of
/// what it holds, or none where it is gone.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changed(BTreeMap<String, Option<Vec<u8>>>);

impl Changed {
    /// Those of the workspace now.
    pub fn now() -> Result<Self, String> {
        Self::of(&process::workspace_root()?)
    }

    fn of(root: &Path) -> Result<Self, String> {
        let names = process::git_in(
            root,
            &["diff", "--name-only", "--no-renames", "-z", "HEAD", "--"],
        )?;
        let mut files = BTreeMap::new();
        for name in names.split('\0').filter(|name| !name.is_empty()) {
            let held = match std::fs::read(root.join(name)) {
                Ok(bytes) => Some(Sha256::digest(&bytes).to_vec()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(format!("cannot read {name}: {error}")),
            };
            files.insert(name.to_owned(), held);
        }
        Ok(Self(files))
    }

    /// The files that are not in `after` as they are here.
    fn differing<'a>(&'a self, after: &'a Self) -> Vec<&'a str> {
        let names: BTreeSet<&String> = self.0.keys().chain(after.0.keys()).collect();
        names
            .into_iter()
            .filter(|name| self.0.get(*name) != after.0.get(*name))
            .map(String::as_str)
            .collect()
    }
}

/// The row `tracked files`: nothing changed since `before` was read, at the start of the run.
pub fn row(before: &Result<Changed, String>) -> Result<Ran, String> {
    compare(before, Changed::now())
}

fn compare(
    before: &Result<Changed, String>,
    after: Result<Changed, String>,
) -> Result<Ran, String> {
    let (before, after) = match (before, after) {
        (Ok(before), Ok(after)) => (before, after),
        (Err(reason), _) => return Ok(Ran::NotRun(reason.clone())),
        (_, Err(reason)) => return Ok(Ran::NotRun(reason)),
    };
    let names = before.differing(&after);
    if names.is_empty() {
        println!("tracked files: as they were when the run began");
        return Ok(Ran::Passed);
    }
    Err(format!(
        "{} tracked file(s) changed while the checks ran, so what they proved is not this tree: {}",
        names.len(),
        names.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::{Changed, compare};
    use crate::ci::Ran;
    use crate::scratch_repository::Repository;
    use firecraft_testkit::covers;

    #[test]
    fn a_tracked_file_that_is_not_as_it_was_fails_the_row() {
        covers!("QA-065", "QA-093");
        let repository = Repository::new("tracked");
        let write = |name: &str, text: &str| {
            std::fs::write(repository.path().join(name), text).unwrap();
        };
        write("picture.png", "committed");
        write("notes.md", "committed");
        repository.git(&["add", "--all"]);
        repository.git(&["commit", "--quiet", "--message=first"]);
        let now = || Changed::of(repository.path());
        let failure = |before: &Result<Changed, String>| compare(before, now()).unwrap_err();

        // A clean tree, and one with a change that was there before, stay as they are.
        let clean = now();
        assert_eq!(compare(&clean, now()), Ok(Ran::Passed));
        write("notes.md", "edited");
        write("untracked.new.png", "drawn");
        let edited = now();
        assert_eq!(compare(&edited, now()), Ok(Ran::Passed));

        // Written over, removed, edited again, or put back.
        write("picture.png", "drawn");
        let said = failure(&edited);
        assert!(said.starts_with("1 tracked file(s) changed"), "{said}");
        assert!(said.ends_with(": picture.png"), "{said}");
        std::fs::remove_file(repository.path().join("picture.png")).unwrap();
        assert!(failure(&edited).ends_with(": picture.png"));
        write("picture.png", "committed");
        assert_eq!(compare(&edited, now()), Ok(Ran::Passed));
        write("notes.md", "edited again");
        assert!(failure(&edited).ends_with(": notes.md"));
        write("notes.md", "committed");
        assert!(failure(&edited).ends_with(": notes.md"));

        // Without git nothing is known, which is no pass.
        let unknown = || Err(String::from("no git"));
        for (before, after) in [(unknown(), now()), (now(), unknown())] {
            assert_eq!(
                compare(&before, after),
                Ok(Ran::NotRun(String::from("no git")))
            );
        }
    }
}
