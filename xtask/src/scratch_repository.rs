//! A Git repository of its own for the tests of the checks that read the history through git.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::process;

/// A Git repository under the system's temporary directory, removed when dropped.
pub struct Repository(PathBuf);

/// A directory name no other test of this process, and no other process, uses.
fn new_dir(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "xtask-{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

impl Repository {
    pub fn new(name: &str) -> Self {
        let dir = new_dir(name);
        std::fs::create_dir_all(&dir).unwrap();
        let repository = Self(dir);
        repository.git(&["init", "--quiet", "--initial-branch=main"]);
        repository
    }

    /// A clone of this repository that holds its last commit only.
    pub fn shallow_clone(&self) -> Self {
        let clone = Self(new_dir("shallow"));
        let source = format!("file://{}", self.0.display()).replace('\\', "/");
        self.git(&[
            "clone",
            "--quiet",
            "--depth=1",
            &source,
            &clone.0.to_string_lossy(),
        ]);
        clone
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Runs git with an identity and settings of its own, whatever the user's configuration.
    pub fn git(&self, args: &[&str]) -> String {
        let mut all = vec![
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=.no-hooks",
        ];
        all.extend_from_slice(args);
        process::git_in(&self.0, &all).unwrap()
    }

    pub fn write(&self, path: &str, text: &str) {
        let file = self.0.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    /// Commits everything in the working tree and returns the commit's full hash.
    pub fn commit(&self, message: &str) -> String {
        self.git(&["add", "--all"]);
        self.git(&["commit", "--quiet", "--allow-empty", "-m", message]);
        self.git(&["rev-parse", "HEAD"]).trim().to_owned()
    }

    /// The files of the working tree, as the trace lists them.
    pub fn files(&self) -> Vec<String> {
        let listed = self.git(&[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ]);
        listed
            .split('\0')
            .filter(|name| !name.is_empty() && self.0.join(name).is_file())
            .map(String::from)
            .collect()
    }
}

impl Drop for Repository {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
