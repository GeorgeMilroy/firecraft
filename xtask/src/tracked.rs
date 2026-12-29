//! That the rows of the gate left the tracked files as they were (QA-065, QA-093): a test that
//! writes over the picture or the list it is compared with passes whatever it saw.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::ci::Ran;
use crate::process;

/// What a file holds.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Held {
    /// The hash of it.
    Bytes(Vec<u8>),
    /// The file is gone.
    Nothing,
    /// It cannot be read, for the reason given: another program may keep it to itself.
    Unknown(String),
}

/// The files of a working tree that are not as a commit has them, each with what it holds: the
/// tracked ones, and the untracked ones that git does not ignore.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changed {
    /// The last commit when the run began. Both looks compare with it, so that a commit made
    /// meanwhile hides nothing, and is no change by itself.
    base: String,
    files: BTreeMap<String, Held>,
}

impl Changed {
    /// Those of the workspace now, at the start of the run. Fails when git does, or when one of them
    /// cannot be read: nothing could be compared with it later.
    pub fn now() -> Result<Self, String> {
        Self::begin(&process::workspace_root()?)
    }

    fn begin(root: &Path) -> Result<Self, String> {
        let base = git(root, &["rev-parse", "--verify", "HEAD"])?;
        let changed = Self::since(root, base.trim())?;
        for (name, held) in &changed.files {
            if let Held::Unknown(why) = held {
                return Err(format!("cannot read {name}: {why}"));
            }
        }
        Ok(changed)
    }

    fn since(root: &Path, base: &str) -> Result<Self, String> {
        let diff = |form| git(root, &["diff", form, "--no-renames", "-z", base, "--"]);
        let tracked = diff("--name-only")?;
        // Without a refreshed index that names files of which only the time changed too. Those are
        // not counted: each line has the lines added, the lines removed and the name, with a tab
        // between them. Git counts nothing when it cannot read one file, and then all stay.
        let counted = diff("--numstat").ok();
        let counted: Option<BTreeSet<&str>> = counted.as_ref().map(|lines| {
            let names = lines.split('\0').map(|line| line.splitn(3, '\t').nth(2));
            names.flatten().collect()
        });
        let tracked = tracked.split('\0').filter(|name| {
            counted
                .as_ref()
                .is_none_or(|counted| counted.contains(name))
        });
        let untracked = git(
            root,
            &["ls-files", "--others", "--exclude-standard", "-z", "--"],
        )?;
        let mut files = BTreeMap::new();
        for name in tracked.chain(untracked.split('\0')) {
            // Another repository inside this one is named as a folder, and is not looked into.
            if name.is_empty() || name.ends_with('/') {
                continue;
            }
            let held = match std::fs::read(root.join(name)) {
                Ok(bytes) => Held::Bytes(Sha256::digest(&bytes).to_vec()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Held::Nothing,
                Err(error) => Held::Unknown(error.to_string()),
            };
            files.insert(name.to_owned(), held);
        }
        Ok(Self {
            base: base.to_owned(),
            files,
        })
    }

    /// The files that are not in `after` as they are here, those that cannot be read there among
    /// them.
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
/// change, so none is asked, and nothing is written to the index while others may use it: `diff`
/// would, whatever `--no-optional-locks` says. A failure is one line: git may add its whole usage
/// text.
fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let mut all = vec![
        "-c",
        "core.fsmonitor=false",
        "-c",
        "diff.autoRefreshIndex=false",
    ];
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
pub fn row(before: &Changed) -> Result<Ran, String> {
    look(before, &process::workspace_root()?)
}

fn look(before: &Changed, root: &Path) -> Result<Ran, String> {
    let after = match Changed::since(root, &before.base) {
        Ok(after) => after,
        Err(reason) => return Ok(Ran::NotRun(reason)),
    };
    let names = before.differing(&after);
    if names.is_empty() {
        println!("tracked files: as they were when the run began, and no file is new");
        return Ok(Ran::Passed);
    }
    // One that cannot be read may be as it was; that is for the reader to find out.
    let said: Vec<String> = names
        .iter()
        .map(|name| match after.files.get(*name) {
            Some(Held::Unknown(why)) => format!("{name} (cannot be read: {why})"),
            _ => String::from(*name),
        })
        .collect();
    Err(format!(
        "{} file(s) of the working tree changed while the checks ran, so what they proved is not \
         this tree: {}",
        names.len(),
        said.join(", ")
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
        let begin = || Changed::begin(repository.path()).unwrap();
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
        let begin = || Changed::begin(repository.path()).unwrap();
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
        let clean = Changed::begin(repository.path()).unwrap();
        write(&repository, "drawn.new.png", "what a failed test draws");
        assert_eq!(look(&clean, repository.path()), Ok(Ran::Passed));
        // A picture that was missing, written by its own test.
        write(&repository, "missing.png", "drawn");
        let said = look(&clean, repository.path()).unwrap_err();
        assert!(said.ends_with(": missing.png"), "{said}");
    }

    #[test]
    fn a_file_that_cannot_be_read_stops_the_start_and_hides_no_change_later() {
        covers!("QA-065", "QA-093");
        let repository = repository();
        let clean = Changed::begin(repository.path()).unwrap();
        write(&repository, "picture.png", "drawn");
        // A folder in the place of a file: no system reads it as one.
        let notes = repository.path().join("notes.md");
        std::fs::remove_file(&notes).unwrap();
        std::fs::create_dir(&notes).unwrap();
        let said = look(&clean, repository.path()).unwrap_err();
        assert!(said.contains(": notes.md (cannot be read: "), "{said}");
        assert!(said.ends_with("), picture.png"), "{said}");
        let refused = Changed::begin(repository.path()).unwrap_err();
        assert!(refused.starts_with("cannot read notes.md: "), "{refused}");

        // A file that another program holds: git itself fails to compare it.
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt as _;
            std::fs::remove_dir(&notes).unwrap();
            write(&repository, "notes.md", "edited");
            let mut alone = std::fs::File::options();
            let held = alone.read(true).share_mode(0).open(&notes).unwrap();
            let said = look(&clean, repository.path()).unwrap_err();
            assert!(said.contains(": notes.md (cannot be read: "), "{said}");
            assert!(said.ends_with("), picture.png"), "{said}");
            assert!(Changed::begin(repository.path()).is_err());
            drop(held);
            assert!(Changed::begin(repository.path()).is_ok());
        }
    }

    #[test]
    fn a_monitor_of_the_file_system_that_says_nothing_hides_no_change() {
        covers!("QA-065", "QA-093");
        let repository = repository();
        let hook = repository.path().join(".git").join("quiet");
        std::fs::write(&hook, "#!/bin/sh\nprintf 'token\\0'\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let runs = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(&hook, runs).unwrap();
        }
        repository.git(&["config", "core.fsmonitor", ".git/quiet"]);
        repository.git(&["update-index", "--fsmonitor"]);
        repository.git(&["status", "--porcelain"]);
        let clean = Changed::begin(repository.path()).unwrap();
        write(&repository, "picture.png", "drawn");
        // Git itself believes the monitor.
        assert_eq!(repository.git(&["diff", "--name-only", "HEAD"]), "");
        let said = look(&clean, repository.path()).unwrap_err();
        assert!(said.ends_with(": picture.png"), "{said}");
    }

    #[test]
    fn a_look_writes_nothing_to_the_index() {
        covers!("QA-093");
        let repository = repository();
        let index = || std::fs::read(repository.path().join(".git").join("index")).unwrap();
        // The same bytes at another time: git reads the file, and would note the time.
        write(&repository, "notes.md", "committed");
        let notes = repository.path().join("notes.md");
        let notes = std::fs::File::options().write(true).open(notes).unwrap();
        notes.set_modified(std::time::UNIX_EPOCH).unwrap();
        drop(notes);
        let before = index();
        let clean = Changed::begin(repository.path()).unwrap();
        assert!(clean.files.is_empty(), "{clean:?}");
        assert_eq!(look(&clean, repository.path()), Ok(Ran::Passed));
        assert_eq!(index(), before);
        repository.git(&["diff", "--name-only", "HEAD"]);
        assert_ne!(index(), before, "git writes it when it may");
    }

    #[test]
    fn another_repository_inside_is_not_looked_into() {
        covers!("QA-093");
        let repository = repository();
        let clean = Changed::begin(repository.path()).unwrap();
        repository.git(&["init", "--quiet", "nested"]);
        write(&repository, "nested/file.txt", "its own");
        let listed = repository.git(&["ls-files", "--others", "--exclude-standard"]);
        assert_eq!(listed.trim(), "nested/");
        assert_eq!(look(&clean, repository.path()), Ok(Ran::Passed));
        assert!(Changed::begin(repository.path()).is_ok());
    }

    #[test]
    fn without_git_nothing_is_known_which_is_no_pass() {
        covers!("QA-093");
        let repository = repository();
        // A folder that is no repository, and a base that is not there: one line each.
        let before = Changed::begin(repository.path()).unwrap();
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
