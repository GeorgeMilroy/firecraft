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
    // Rebuild when the checked-out commit changes (see `git_files_to_watch`).
    for path in git_files_to_watch(&manifest_dir) {
        writeln!(out, "cargo::rerun-if-changed={}", path.display())?;
    }

    // A SHA-1 object name has 40 hexadecimal digits, a SHA-256 one 64.
    let commit = git(&manifest_dir, &["rev-parse", "HEAD"])
        .filter(|hash| {
            (hash.len() == 40 || hash.len() == 64)
                && hash
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .unwrap_or_else(|| String::from(UNKNOWN));
    // `SOURCE_DATE_EPOCH`, when set, is the date, even if it cannot be read: falling back to
    // the commit would give a value the builder did not ask for.
    let seconds = match std::env::var_os("SOURCE_DATE_EPOCH") {
        Some(text) => text
            .to_str()
            .and_then(|text| text.trim().parse::<i64>().ok()),
        None => git(&manifest_dir, &["show", "-s", "--format=%ct", "HEAD"])
            .and_then(|text| text.parse::<i64>().ok()),
    };
    let date = seconds
        .and_then(|seconds| seconds.checked_mul(1_000))
        .map(|millis| {
            UtcTime::from_millis_since_epoch(millis)
                .to_civil()
                .date()
                .to_string()
        })
        .filter(|date| is_iso_date(date))
        .unwrap_or_else(|| String::from(UNKNOWN));
    writeln!(out, "cargo::rustc-env=FIRECRAFT_BUILD_COMMIT={commit}")?;
    writeln!(out, "cargo::rustc-env=FIRECRAFT_BUILD_DATE={date}")?;
    Ok(())
}

/// The trimmed standard output of `git args…` run in `dir`, or `None` if Git is missing, fails or
/// prints nothing.
fn git(dir: &Path, args: &[&str]) -> Option<String> {
    #[expect(
        clippy::disallowed_methods,
        reason = "the build script asks Git for the commit and its date at build time; it is no \
                  part of a program FireCraft runs (SEC-011)"
    )]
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

/// `YYYY-MM-DD` with a four-digit year: a `SOURCE_DATE_EPOCH` beyond year 9999 or before year 0
/// gives something else, which is reported as unknown.
fn is_iso_date(date: &str) -> bool {
    let bytes = date.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        })
}

/// The files whose change means another commit is checked out.
///
/// The one file that changes on every commit, checkout, reset, merge and rebase in a worktree is
/// its HEAD reflog, `<git-dir>/logs/HEAD` (Git keeps it by default in a non-bare repository,
/// `core.logAllRefUpdates`). It covers a branch whose reference lives only in `packed-refs`,
/// where the next commit writes a loose reference file that did not exist before. With the
/// reftable format, every reference update rewrites `<common-dir>/reftable/tables.list`. HEAD,
/// `packed-refs` and the branch's loose reference are watched as well.
///
/// Cargo treats a watched file that does not exist as always changed. So only files that exist
/// are returned, except that when neither the reflog nor the reftable list exists, the branch's
/// loose reference is returned anyway: the build script then runs on every build, which is
/// slower but never shows an old commit.
fn git_files_to_watch(dir: &Path) -> Vec<PathBuf> {
    let absolute = |args: &[&str]| git(dir, args).map(PathBuf::from);
    let mut files = Vec::new();
    let mut fallback = None;
    let git_dir = absolute(&["rev-parse", "--path-format=absolute", "--git-dir"]);
    if let Some(git_dir) = &git_dir {
        files.push(git_dir.join("HEAD"));
        files.push(git_dir.join("logs").join("HEAD"));
    }
    if let Some(common) = absolute(&["rev-parse", "--path-format=absolute", "--git-common-dir"]) {
        files.push(common.join("packed-refs"));
        files.push(common.join("reftable").join("tables.list"));
        if let Some(branch) = git(dir, &["symbolic-ref", "-q", "HEAD"]) {
            fallback = Some(common.join(branch));
        }
    }
    let tracks_every_commit = files.iter().any(|path| {
        (path.ends_with("logs/HEAD") || path.ends_with("tables.list")) && path.is_file()
    });
    files.retain(|path| path.is_file());
    if let Some(branch) = fallback
        && (branch.is_file() || (git_dir.is_some() && !tracks_every_commit))
    {
        files.push(branch);
    }
    files
}
