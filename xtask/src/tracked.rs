//! That the rows of the gate left the files of the working tree as they were (QA-065, QA-093): a test that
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

/// The files of a working tree, each with what it holds: the tracked ones, and the untracked ones
/// that git does not ignore. Every one is read at each look, and none is left to what git thinks of
/// it: git takes a file whose line ends alone changed for the same, and passes over one it was told
/// not to look at. What is committed meanwhile hides nothing then, and is no change by itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Files(BTreeMap<String, Held>);

impl Files {
    /// Those of the workspace now, at the start of the run. Fails when git does, when a file cannot
    /// be read, since nothing could be compared with it later, and when git was told to pass over a
    /// file: what the run proves is then not what a commit would hold.
    pub fn now() -> Result<Self, String> {
        Self::begin(&process::workspace_root()?)
    }

    fn begin(root: &Path) -> Result<Self, String> {
        for (mark, name) in listed(&listing(root)?) {
            let told = match mark {
                'S' | 's' => "--no-skip-worktree",
                mark if mark.is_ascii_lowercase() => "--no-assume-unchanged",
                _ => continue,
            };
            return Err(format!(
                "git was told to pass over changes of {name}; undo that with `git update-index \
                 {told}`"
            ));
        }
        let files = Self::read(root)?;
        for (name, held) in &files.0 {
            if let Held::Unknown(why) = held {
                return Err(format!("cannot read {name}: {why}"));
            }
        }
        Ok(files)
    }

    fn read(root: &Path) -> Result<Self, String> {
        let mut files = BTreeMap::new();
        for (_, name) in listed(&listing(root)?) {
            // Another repository inside this one is named as a folder, and is not looked into.
            if name.ends_with('/') {
                continue;
            }
            let held = match std::fs::read(root.join(name)) {
                Ok(bytes) => Held::Bytes(Sha256::digest(&bytes).to_vec()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Held::Nothing,
                Err(error) => Held::Unknown(error.to_string()),
            };
            files.insert(name.to_owned(), held);
        }
        Ok(Self(files))
    }

    /// The files that are not in `after` as they are here, those that cannot be read there among
    /// them.
    fn differing<'a>(&'a self, after: &'a Self) -> Vec<&'a str> {
        // One that was gone is not listed any more once that is committed.
        let held = |files: &'a Self, name| files.0.get(name).unwrap_or(&Held::Nothing);
        let names: BTreeSet<&String> = self.0.keys().chain(after.0.keys()).collect();
        names
            .into_iter()
            .filter(|name| held(self, *name) != held(after, *name))
            .map(String::as_str)
            .collect()
    }
}

/// The files as git lists them, each after a mark and a space, and with a zero byte after it.
fn listing(root: &Path) -> Result<String, String> {
    let every = ["--cached", "--others", "--exclude-standard"];
    git(root, &[&["ls-files", "-v", "-z"][..], &every].concat())
}

fn listed(listing: &str) -> impl Iterator<Item = (char, &str)> {
    listing.split('\0').filter_map(|line| {
        let (mark, name) = line.split_once(' ')?;
        Some((mark.chars().next()?, name))
    })
}

/// What `git <args>` prints in `root`. A monitor of the file system that says nothing could hide a
/// new file, so none is asked. A failure is one line: git may add its whole usage text.
fn git(root: &Path, args: &[&str]) -> Result<String, String> {
    let all = [&["-c", "core.fsmonitor=false"][..], args].concat();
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
pub fn row(before: &Files) -> Result<Ran, String> {
    look(before, &process::workspace_root()?)
}

fn look(before: &Files, root: &Path) -> Result<Ran, String> {
    let after = match Files::read(root) {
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
        .map(|name| match after.0.get(*name) {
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
    use super::{Files, look};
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
        let begin = || Files::begin(repository.path()).unwrap();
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
        let begin = || Files::begin(repository.path()).unwrap();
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
        let clean = Files::begin(repository.path()).unwrap();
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
        let clean = Files::begin(repository.path()).unwrap();
        write(&repository, "picture.png", "drawn");
        // A folder in the place of a file: no system reads it as one.
        let notes = repository.path().join("notes.md");
        std::fs::remove_file(&notes).unwrap();
        std::fs::create_dir(&notes).unwrap();
        let said = look(&clean, repository.path()).unwrap_err();
        assert!(said.contains(": notes.md (cannot be read: "), "{said}");
        assert!(said.ends_with("), picture.png"), "{said}");
        let refused = Files::begin(repository.path()).unwrap_err();
        assert!(refused.starts_with("cannot read notes.md: "), "{refused}");

        // A file that another program holds.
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
            assert!(Files::begin(repository.path()).is_err());
            drop(held);
            assert!(Files::begin(repository.path()).is_ok());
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
        let clean = Files::begin(repository.path()).unwrap();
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
        // The same bytes at another time: git would read the file and note the time.
        let notes = repository.path().join("notes.md");
        let notes = std::fs::File::options().write(true).open(notes).unwrap();
        notes.set_modified(std::time::UNIX_EPOCH).unwrap();
        drop(notes);
        let before = index();
        let clean = Files::begin(repository.path()).unwrap();
        assert_eq!(look(&clean, repository.path()), Ok(Ran::Passed));
        assert_eq!(index(), before);
        repository.git(&["diff", "--name-only", "HEAD"]);
        assert_ne!(index(), before, "git writes it when it may");
    }

    #[test]
    fn a_change_that_git_takes_for_none_fails_the_row() {
        covers!("QA-065", "QA-093");
        let repository = repository();
        repository.git(&["config", "core.autocrlf", "true"]);
        write(&repository, "notes.md", "one\ntwo\n");
        commit(&repository);
        let clean = Files::begin(repository.path()).unwrap();
        write(&repository, "notes.md", "one\r\ntwo\r\n");
        assert_eq!(repository.git(&["diff", "--name-only", "HEAD"]), "");
        let said = look(&clean, repository.path()).unwrap_err();
        assert!(said.ends_with(": notes.md"), "{said}");
    }

    #[test]
    fn a_file_that_git_was_told_to_pass_over_stops_the_start() {
        covers!("QA-093");
        let repository = repository();
        for (told, undone) in [
            ("--assume-unchanged", "--no-assume-unchanged"),
            ("--skip-worktree", "--no-skip-worktree"),
        ] {
            let clean = Files::begin(repository.path()).unwrap();
            repository.git(&["update-index", told, "notes.md"]);
            let refused = Files::begin(repository.path()).unwrap_err();
            assert!(refused.contains("changes of notes.md;"), "{refused}");
            assert!(refused.contains(undone), "{refused}");
            // Told so during the run, it is looked at all the same.
            write(&repository, "notes.md", "edited");
            let said = look(&clean, repository.path()).unwrap_err();
            assert!(said.ends_with(": notes.md"), "{said}");
            write(&repository, "notes.md", "committed");
            repository.git(&["update-index", undone, "notes.md"]);
        }
        assert!(Files::begin(repository.path()).is_ok());
    }

    #[test]
    fn a_file_that_was_gone_may_be_committed_as_gone() {
        covers!("QA-093");
        let repository = repository();
        std::fs::remove_file(repository.path().join("notes.md")).unwrap();
        let gone = Files::begin(repository.path()).unwrap();
        commit(&repository);
        assert_eq!(look(&gone, repository.path()), Ok(Ran::Passed));
        write(&repository, "notes.md", "back");
        let said = look(&gone, repository.path()).unwrap_err();
        assert!(said.ends_with(": notes.md"), "{said}");
    }

    #[test]
    fn another_repository_inside_is_not_looked_into() {
        covers!("QA-093");
        let repository = repository();
        let clean = Files::begin(repository.path()).unwrap();
        repository.git(&["init", "--quiet", "nested"]);
        write(&repository, "nested/file.txt", "its own");
        let listed = repository.git(&["ls-files", "--others", "--exclude-standard"]);
        assert_eq!(listed.trim(), "nested/");
        assert_eq!(look(&clean, repository.path()), Ok(Ran::Passed));
        assert!(Files::begin(repository.path()).is_ok());
    }

    #[test]
    fn without_git_nothing_is_known_which_is_no_pass() {
        covers!("QA-093");
        let repository = repository();
        // One line each time.
        let before = Files::begin(repository.path()).unwrap();
        std::fs::remove_dir_all(repository.path().join(".git")).unwrap();
        let Ok(Ran::NotRun(gone)) = look(&before, repository.path()) else {
            panic!("the repository is gone");
        };
        for said in [gone, Files::begin(repository.path()).unwrap_err()] {
            assert!(said.starts_with("`git "), "{said}");
            assert_eq!(said.lines().count(), 1, "{said}");
        }
    }
}
