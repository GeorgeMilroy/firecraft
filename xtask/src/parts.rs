//! The parts of `cargo xtask ci`, and which job of `checks.yml` runs which of them (QA-092,
//! QA-093).
//!
//! Every row of `cargo xtask ci` belongs to one [`Part`], which it states where it is defined
//! (`CHECKS` in `ci.rs`), so that a row without one does not compile. `cargo xtask ci` runs every
//! part, one row after another; `cargo xtask ci --part <names>` runs the rows of the parts named,
//! in the same order. Continuous integration runs the parts in jobs side by side, as [`JOBS`]
//! gives them, and then, once for each system, the part `trace`.
//!
//! What shows that the jobs together are the whole of `cargo xtask ci`:
//!
//! - [`coverage`]: on every system, the part of every row is run by exactly one job. A test and
//!   `cargo xtask workflows` hold [`JOBS`] to it, and the latter holds the matrix of `checks.yml`
//!   to [`JOBS`].
//! - [`judge`], which runs as the row `parts` before the trace: every job of the system left a
//!   record ([`Record`]) of this commit, made with `--strict`, that gives every row of its parts
//!   as passed, or as not applicable where `trace::PLATFORM_BOUND` says so, and every test report
//!   those rows write is there. A job that failed, was cancelled, was ended at its time limit or
//!   got no machine left no such record, so the row fails and names it. One exception is meant:
//!   when jobs of a run are run again, a job that uploads nothing this time is judged by what it
//!   uploaded in an earlier attempt of the same run, on the same commit. Running only the failed
//!   jobs again needs that. The run does not pass by it: the job itself did not succeed, and
//!   `Required checks` needs it.

use std::path::Path;

use serde_json::{Value, json};

use crate::ci::Ran;
use crate::yaml::printable;
use crate::{ci, process, repo, trace};

/// A part of `cargo xtask ci`: rows that run in one job, because one uses what another built or
/// because together they are short.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// What reads the sources, the documents and the dependency graph, and the lints.
    Static,
    /// The ordinary tests, the documentation tests, and the look for the files they may leave.
    Tests,
    /// The contract tests against the emulators and against the machine itself.
    Contracts,
    /// The release builds that are measured and searched, and the web smoke tests.
    Browser,
    /// The desktop programs' self-tests against their release builds.
    Desktop,
    /// The trace, which reads the reports of every other part.
    Trace,
}

impl Part {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Static => "static",
            Self::Tests => "tests",
            Self::Contracts => "contracts",
            Self::Browser => "browser",
            Self::Desktop => "desktop",
            Self::Trace => "trace",
        }
    }
}

/// What stands between the names of parts, in `--part`, in the matrix of `checks.yml` and in the
/// name of an uploaded artifact, where a comma would read as another matrix value.
const SEPARATOR: &str = "+";

/// The names of `parts`, as `--part` takes them.
pub fn label(parts: &[Part]) -> String {
    let names: Vec<&str> = parts.iter().map(|part| part.name()).collect();
    names.join(SEPARATOR)
}

/// The parts `text` names. A name that no row has, a name given twice and an empty text are
/// errors: each would run less than was asked for.
pub fn parse(text: &str, rows: &[(&str, Part)]) -> Result<Vec<Part>, String> {
    let mut parts = Vec::new();
    for name in text.split(SEPARATOR) {
        let Some((_, part)) = rows.iter().find(|(_, part)| part.name() == name) else {
            let mut known: Vec<&str> = Vec::new();
            for (_, part) in rows {
                if !known.contains(&part.name()) {
                    known.push(part.name());
                }
            }
            return Err(format!(
                "`{name}` is not a part of `cargo xtask ci`; the parts are {}, joined by \
                 `{SEPARATOR}`",
                known.join(", ")
            ));
        };
        if parts.contains(part) {
            return Err(format!("the part `{name}` is named twice"));
        }
        parts.push(*part);
    }
    Ok(parts)
}

/// One job of the matrix of `checks.yml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Job {
    /// The runner image.
    pub image: &'static str,
    pub parts: &'static [Part],
}

impl Job {
    /// The artifact the job uploads, and the folder it is downloaded into when there are several.
    pub fn artifact(&self) -> String {
        format!("ci-report-{}-{}", self.image, label(self.parts))
    }
}

/// Which jobs run the parts on each system, cut by the times of the runs on `main` of 2026-12-23
/// so that each stays under about 45 minutes. Windows, the slowest, takes four jobs. macOS takes
/// two, because its runners are few, a job that gets none fails, and the Safari job of `checks.yml`
/// asks for a third at the same time; Linux needs no more.
pub const JOBS: &[Job] = &[
    Job {
        image: "windows-2025",
        parts: &[Part::Tests],
    },
    Job {
        image: "windows-2025",
        parts: &[Part::Static, Part::Contracts],
    },
    Job {
        image: "windows-2025",
        parts: &[Part::Browser],
    },
    Job {
        image: "windows-2025",
        parts: &[Part::Desktop],
    },
    Job {
        image: "macos-15",
        parts: &[Part::Static, Part::Tests, Part::Contracts],
    },
    Job {
        image: "macos-15",
        parts: &[Part::Browser, Part::Desktop],
    },
    Job {
        image: "ubuntu-24.04",
        parts: &[Part::Static, Part::Tests, Part::Contracts],
    },
    Job {
        image: "ubuntu-24.04",
        parts: &[Part::Browser, Part::Desktop],
    },
];

/// The system of a runner image, as `std::env::consts::OS` names it.
pub fn os_of(image: &str) -> Option<&'static str> {
    [
        ("windows-", "windows"),
        ("macos-", "macos"),
        ("ubuntu-", "linux"),
    ]
    .into_iter()
    .find(|(prefix, _)| image.starts_with(prefix))
    .map(|(_, os)| os)
}

/// Why the jobs `jobs` (image, parts) do not run every row of `rows` exactly once on each of
/// `images`, the trace aside, which a job of its own runs after them. Empty when they do.
pub fn coverage(jobs: &[(&str, Vec<Part>)], rows: &[(&str, Part)], images: &[&str]) -> Vec<String> {
    let mut problems = Vec::new();
    for (image, parts) in jobs {
        if !images.contains(image) {
            problems.push(format!(
                "a job runs on `{image}`, which is not a system of the checks"
            ));
        }
        if parts.contains(&Part::Trace) {
            problems.push(format!(
                "a job on {image} runs the part `trace` beside the parts whose reports it reads"
            ));
        }
    }
    for image in images {
        for (row, part) in rows.iter().filter(|(_, part)| *part != Part::Trace) {
            let runs = jobs
                .iter()
                .filter(|(at, _)| at == image)
                .flat_map(|(_, parts)| parts)
                .filter(|run| *run == part)
                .count();
            if runs != 1 {
                problems.push(format!(
                    "the check `{row}` (part `{}`) is run by {runs} jobs on {image}, not by one",
                    part.name()
                ));
            }
        }
    }
    problems
}

/// `jobs` as [`coverage`] takes them.
pub fn planned(jobs: &[Job]) -> Vec<(&'static str, Vec<Part>)> {
    jobs.iter()
        .map(|job| (job.image, job.parts.to_vec()))
        .collect()
}

/// Where a run of parts leaves its [`Record`].
pub const RECORD: &str = "target/ci/part.json";

/// Where the artifacts of the jobs are downloaded. The download action puts several each into a
/// folder of its own name, but the files of a single one straight here ([`Layout`]).
pub const DOWNLOADS: &str = "target/parts";

/// The folders in [`DOWNLOADS`] when the files of a single artifact lie straight in it: the first
/// folders of the paths that `checks.yml` uploads. Every record and report is under `target`.
const SINGLE: &[&str] = &["target", "crates"];

/// How the end of a check is called in a record, as in the table `cargo xtask ci` prints.
pub const PASSED: &str = "passed";
pub const FAILED: &str = "FAILED";
pub const NOT_RUN: &str = "not run";
pub const NOT_APPLICABLE: &str = "not applicable";

/// Every result a record may give; any other text makes the record unreadable.
const RESULTS: &[&str] = &[PASSED, FAILED, NOT_RUN, NOT_APPLICABLE];

/// What a run of parts did: which rows it ran, and how each ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    /// The runner image and the parts of the job, as [`JOBS`] and [`label`] name them: which job
    /// the record is of, whatever folder it is found in.
    pub image: String,
    pub parts: String,
    /// The commit that was checked out.
    pub commit: String,
    /// The system, as `std::env::consts::OS` names it.
    pub os: String,
    pub strict: bool,
    /// Every row that belongs to the parts, in order, with its result.
    pub checks: Vec<(String, &'static str)>,
}

impl Record {
    fn to_json(&self) -> Value {
        json!({
            "image": self.image,
            "parts": self.parts,
            "commit": self.commit,
            "os": self.os,
            "strict": self.strict,
            "checks": self
                .checks
                .iter()
                .map(|(name, result)| json!({ "name": name, "result": result }))
                .collect::<Vec<Value>>(),
        })
    }

    /// Whether the record says that it is of `job`.
    fn is_of(&self, job: &Job) -> bool {
        self.image == job.image && self.parts == label(job.parts)
    }

    /// The job the record says it is of, safe to print.
    fn job(&self) -> String {
        format!("`{}` on {}", printable(&self.parts), printable(&self.image))
    }

    fn parse(text: &str) -> Result<Self, String> {
        let json: Value =
            serde_json::from_str(text).map_err(|error| format!("it is not JSON: {error}"))?;
        let text = |value: &Value, key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| format!("it has no `{key}`"))
        };
        Ok(Self {
            image: text(&json, "image")?,
            parts: text(&json, "parts")?,
            commit: text(&json, "commit")?,
            os: text(&json, "os")?,
            strict: json
                .get("strict")
                .and_then(Value::as_bool)
                .ok_or("it has no `strict`")?,
            checks: json
                .get("checks")
                .and_then(Value::as_array)
                .ok_or("it has no `checks`")?
                .iter()
                .map(|check| {
                    let (name, result) = (text(check, "name")?, text(check, "result")?);
                    let known = RESULTS.iter().find(|known| **known == result);
                    let known = known.ok_or_else(|| {
                        format!(
                            "it gives the check `{}` the unknown result `{}`",
                            printable(&name),
                            printable(&result)
                        )
                    })?;
                    Ok((name, *known))
                })
                .collect::<Result<_, String>>()?,
        })
    }
}

/// The commit that is checked out.
fn commit() -> Result<String, String> {
    Ok(process::git(&["rev-parse", "HEAD"])?.trim().to_owned())
}

/// Removes the record of an earlier run, so that it cannot stand in for this one.
pub fn remove_record() -> Result<(), String> {
    let path = repo::path(RECORD)?;
    if path.exists() {
        std::fs::remove_file(&path).map_err(|error| format!("cannot remove {RECORD}: {error}"))?;
    }
    Ok(())
}

/// The image of the jobs on the system `os`; each system of the checks has one.
fn image_of(os: &str) -> Option<&'static str> {
    JOBS.iter()
        .map(|job| job.image)
        .find(|image| os_of(image) == Some(os))
}

/// Writes the record of a run of `parts` whose rows ended as `checks` says.
pub fn write_record(
    strict: bool,
    parts: &[Part],
    checks: Vec<(String, &'static str)>,
) -> Result<(), String> {
    let os = std::env::consts::OS;
    let record = Record {
        image: image_of(os)
            .ok_or_else(|| format!("no job runs the checks on {os}, so {RECORD} is not written"))?
            .to_owned(),
        parts: label(parts),
        commit: commit()?,
        os: os.to_owned(),
        strict,
        checks,
    };
    let path = repo::path(RECORD)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|error| format!("cannot create the folder of {RECORD}: {error}"))?;
    }
    std::fs::write(&path, format!("{:#}\n", record.to_json()))
        .map_err(|error| format!("cannot write {RECORD}: {error}"))
}

/// How the downloaded artifacts lie in [`DOWNLOADS`].
enum Layout<'a> {
    /// Each in a folder of its name, as the download action puts several.
    Folders,
    /// The files of one straight there, as the action puts a single one: the artifact of the job
    /// that its record names.
    Single(&'a Job),
    /// The files of one straight there, and no record that says of which job on the image; why.
    Unknown(String),
}

impl<'a> Layout<'a> {
    fn of(
        image: &str,
        jobs: &'a [Job],
        folders: &[String],
        read: &dyn Fn(&str) -> Option<String>,
    ) -> Self {
        if !folders
            .iter()
            .any(|folder| SINGLE.contains(&folder.as_str()))
        {
            return Self::Folders;
        }
        let Some(text) = read(&format!("{DOWNLOADS}/{RECORD}")) else {
            return Self::Unknown(String::from(
                "the only artifact holds no record of its checks, so nothing says which job it is \
                 of",
            ));
        };
        let record = match Record::parse(&text) {
            Ok(record) => record,
            Err(error) => {
                return Self::Unknown(format!(
                    "the record in the only artifact cannot be read: {error}"
                ));
            }
        };
        jobs.iter()
            .find(|job| job.image == image && record.is_of(job))
            .map_or_else(
                || {
                    Self::Unknown(format!(
                        "the only artifact is of the job {}, which is no job on {image}",
                        record.job()
                    ))
                },
                Self::Single,
            )
    }

    /// Whether `folder` may lie in [`DOWNLOADS`], where `jobs` are those on the image.
    fn holds(&self, folder: &str, jobs: &[&Job]) -> bool {
        match self {
            Self::Folders => jobs.iter().any(|job| job.artifact() == folder),
            Self::Single(_) | Self::Unknown(_) => SINGLE.contains(&folder),
        }
    }

    /// Where a file of `job`'s artifact is, by its place in the job's checkout; `None` when the
    /// artifact is not there.
    fn file(&self, job: &Job, path: &str) -> Option<String> {
        match self {
            Self::Folders => Some(format!("{DOWNLOADS}/{}/{path}", job.artifact())),
            Self::Single(only) if *only == job => Some(format!("{DOWNLOADS}/{path}")),
            Self::Single(_) | Self::Unknown(_) => None,
        }
    }
}

/// What [`judge`] looks at, all as values.
pub struct Judged<'a> {
    pub image: &'a str,
    pub jobs: &'a [Job],
    /// Every row of `cargo xtask ci`, with its part.
    pub rows: &'a [(&'a str, Part)],
    /// The rows that write a test report, each with the nextest profile it is of.
    pub reports: &'a [(&'a str, &'a str)],
    pub commit: &'a str,
    /// The folders in [`DOWNLOADS`].
    pub folders: &'a [String],
    /// Whether a row is not applicable on the system.
    pub bound: &'a dyn Fn(&str) -> bool,
    /// The text of a downloaded file, by its path in the repository; `None` when there is none.
    pub read: &'a dyn Fn(&str) -> Option<String>,
}

/// Why the downloaded artifacts do not show that every row passed on the system of `image`, the
/// trace aside. Empty when they do.
pub fn judge(input: &Judged<'_>) -> Vec<String> {
    let mut problems = Vec::new();
    let jobs: Vec<&Job> = input
        .jobs
        .iter()
        .filter(|job| job.image == input.image)
        .collect();
    let mut here = planned(input.jobs);
    here.retain(|(image, _)| *image == input.image);
    problems.extend(coverage(&here, input.rows, &[input.image]));
    let layout = Layout::of(input.image, input.jobs, input.folders, input.read);
    if let Layout::Unknown(reason) = &layout {
        problems.push(reason.clone());
    }
    for folder in input.folders {
        if !layout.holds(folder, &jobs) {
            problems.push(format!(
                "the artifact {} is of no job on {}",
                printable(folder),
                input.image
            ));
        }
    }
    let read = |job: &Job, path: &str| (input.read)(&layout.file(job, path)?);
    for job in jobs {
        let name = label(job.parts);
        let Some(text) = read(job, RECORD) else {
            problems.push(format!(
                "the job `{name}` on {} left no record of its checks: it did not finish, was \
                 cancelled or got no machine",
                input.image
            ));
            continue;
        };
        let record = match Record::parse(&text) {
            Ok(record) => record,
            Err(error) => {
                problems.push(format!(
                    "the record of the job `{name}` cannot be read: {error}"
                ));
                continue;
            }
        };
        if !record.is_of(job) {
            problems.push(format!(
                "the artifact {} holds the record of another job, {}",
                job.artifact(),
                record.job()
            ));
            continue;
        }
        if record.commit != input.commit {
            problems.push(format!("the job `{name}` checked another commit"));
        }
        if Some(record.os.as_str()) != os_of(input.image) {
            problems.push(format!(
                "the job `{name}` did not run on the system of {}",
                input.image
            ));
        }
        if !record.strict {
            problems.push(format!("the job `{name}` ran without --strict"));
        }
        let wanted: Vec<&str> = input
            .rows
            .iter()
            .filter(|(_, part)| job.parts.contains(part))
            .map(|(row, _)| *row)
            .collect();
        for row in &wanted {
            let results: Vec<&str> = record
                .checks
                .iter()
                .filter(|(name, _)| name == row)
                .map(|(_, result)| *result)
                .collect();
            let bound = (input.bound)(row);
            let expected = if bound { NOT_APPLICABLE } else { PASSED };
            match results.as_slice() {
                [result] if *result == expected => {}
                [result] => problems.push(format!(
                    "the check `{row}` of the job `{name}` ended as {result}, not as {expected}"
                )),
                [] => problems.push(format!(
                    "the job `{name}` did not run its check `{row}` at all"
                )),
                _ => problems.push(format!(
                    "the record of the job `{name}` names the check `{row}` more than once"
                )),
            }
            let profile = input.reports.iter().find(|(writes, _)| writes == row);
            if let Some((_, profile)) = profile.filter(|_| !bound) {
                let path = trace::junit_path(profile);
                if read(job, &path).is_none() {
                    problems.push(format!("the job `{name}` uploaded no {path}"));
                }
            }
        }
        for (check, _) in &record.checks {
            if !wanted.contains(&check.as_str()) {
                problems.push(format!(
                    "the job `{name}` ran the check `{}`, which is not of its parts",
                    printable(check)
                ));
            }
        }
    }
    problems
}

/// Where the report of every profile on `image` was downloaded to, for the jobs whose artifact is
/// there.
pub fn reports(image: &str) -> Result<Vec<(&'static str, String)>, String> {
    let folders = folders(&repo::path(DOWNLOADS)?)?;
    Ok(reports_in(image, &folders, &|path| repo::read(path).ok()))
}

/// [`reports`], with the folders in [`DOWNLOADS`] and the reader of a file as values.
fn reports_in(
    image: &str,
    folders: &[String],
    read: &dyn Fn(&str) -> Option<String>,
) -> Vec<(&'static str, String)> {
    let rows = ci::rows();
    let layout = Layout::of(image, JOBS, folders, read);
    ci::REPORTS
        .iter()
        .filter_map(|(row, profile)| {
            let (_, part) = rows.iter().find(|(name, _)| name == row)?;
            let job = JOBS
                .iter()
                .find(|job| job.image == image && job.parts.contains(part))?;
            Some((*profile, layout.file(job, &trace::junit_path(profile))?))
        })
        .collect()
}

/// The names of the folders in `dir`; none when it does not exist.
fn folders(dir: &Path) -> Result<Vec<String>, String> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let error = |error: std::io::Error| format!("cannot read {DOWNLOADS}: {error}");
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(error)? {
        names.push(
            entry
                .map_err(error)?
                .file_name()
                .to_string_lossy()
                .into_owned(),
        );
    }
    names.sort();
    Ok(names)
}

/// The row `parts`, before the trace of `image`: [`judge`] on what was downloaded.
pub fn run(image: &str) -> Result<Ran, String> {
    let os = os_of(image).ok_or_else(|| format!("`{image}` is no runner image"))?;
    let completed = repo::completed()?;
    let problems = judge(&Judged {
        image,
        jobs: JOBS,
        rows: &ci::rows(),
        reports: ci::REPORTS,
        commit: &commit()?,
        folders: &folders(&repo::path(DOWNLOADS)?)?,
        bound: &|row| ci::not_applicable(row, os, &completed).is_some(),
        read: &|path| repo::read(path).ok(),
    });
    if problems.is_empty() {
        println!("parts: every check of `cargo xtask ci` passed on {image}, the trace aside");
        return Ok(Ran::Passed);
    }
    for problem in &problems {
        println!("parts: {problem}");
    }
    Err(format!(
        "the jobs on {image} do not show that every check passed:\n{}",
        problems.join("\n")
    ))
}

#[cfg(test)]
mod tests;
