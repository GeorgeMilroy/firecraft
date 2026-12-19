//! Records which commit the program was built from, and that commit's date, for `app.info`
//! (ARC-083).
//!
//! Both are reproducible: the same sources give the same values on any machine and at any time.
//! The date is the commit's own date, or `SOURCE_DATE_EPOCH` when the environment sets it (the
//! convention of reproducible builds), and never the time of the build. Sources that are not a
//! Git checkout, such as a release archive, get `unknown` for whatever cannot be found.
//!
//! The values reach the crate as the compile-time variables `FIRECRAFT_BUILD_COMMIT` and
//! `FIRECRAFT_BUILD_DATE`, which `BuildInfo::this_build` reads.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use firecraft_model::UtcTime;

/// What `app.info` shows for a value the build could not find.
const UNKNOWN: &str = "unknown";

fn main() -> io::Result<()> {
    let manifest_dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    let mut out = io::stdout().lock();
    writeln!(out, "cargo::rerun-if-changed=build.rs")?;
    writeln!(out, "cargo::rerun-if-env-changed=SOURCE_DATE_EPOCH")?;
    // Rebuild when the checked-out commit changes: HEAD itself, the branch it points to, and the
    // packed references where Git may keep that branch instead.
    for path in git_files_to_watch(&manifest_dir) {
        writeln!(out, "cargo::rerun-if-changed={}", path.display())?;
    }

    let commit = git(&manifest_dir, &["rev-parse", "HEAD"])
        .filter(|hash| hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .unwrap_or_else(|| String::from(UNKNOWN));
    let seconds = std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|text| text.trim().parse::<i64>().ok())
        .or_else(|| {
            git(&manifest_dir, &["show", "-s", "--format=%ct", "HEAD"])
                .and_then(|text| text.parse::<i64>().ok())
        });
    let date = seconds
        .and_then(|seconds| seconds.checked_mul(1_000))
        .map_or_else(
            || String::from(UNKNOWN),
            |millis| {
                UtcTime::from_millis_since_epoch(millis)
                    .to_civil()
                    .date()
                    .to_string()
            },
        );
    writeln!(out, "cargo::rustc-env=FIRECRAFT_BUILD_COMMIT={commit}")?;
    writeln!(out, "cargo::rustc-env=FIRECRAFT_BUILD_DATE={date}")?;
    Ok(())
}

/// The trimmed standard output of `git args…` run in `dir`, or `None` if Git is missing, fails or
/// prints nothing.
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// The files whose change means another commit is checked out. Only files that exist are
/// returned: Cargo treats a missing file as always changed and would rebuild every time.
fn git_files_to_watch(dir: &Path) -> Vec<PathBuf> {
    let absolute = |args: &[&str]| git(dir, args).map(PathBuf::from);
    let mut files = Vec::new();
    if let Some(git_dir) = absolute(&["rev-parse", "--path-format=absolute", "--git-dir"]) {
        files.push(git_dir.join("HEAD"));
    }
    if let Some(common) = absolute(&["rev-parse", "--path-format=absolute", "--git-common-dir"]) {
        files.push(common.join("packed-refs"));
        if let Some(branch) = git(dir, &["symbolic-ref", "-q", "HEAD"]) {
            files.push(common.join(branch));
        }
    }
    files.retain(|path| path.is_file());
    files
}
