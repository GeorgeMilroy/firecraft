//! What binds a release to what was built and checked (SEC-084, REL-010).
//!
//! No workflow uses this today: `package.yml` and the release workflow were removed with ADR-0020,
//! and no release is made until the owner has decided how releases are built. The text below
//! describes them as they were; the commands and their tests are kept for that decision.
//!
//! Each job of `package.yml` builds its artifacts, checks them, and then records the SHA-256 of
//! every file it uploads as an output of the job (`package digests <job>`). A job's outputs can be
//! written only by that job's own steps, so no other job of the run can change them, whatever it
//! uploads. Before `SHA256SUMS` is written, the release run compares the files it downloaded with
//! those outputs (`package verify digests`): exactly the files of [`Job::files`], each with the
//! SHA-256 its job recorded. The job that publishes compares them again with plain tools, since it
//! runs no code of the repository.
//!
//! Nothing here can catch a build that is not honest: code that runs while an artifact is built is
//! the code that is shipped. What it guarantees is that no job other than the one that built an
//! artifact can replace it.

use std::io::Write as _;

use super::sums::sha256_hex;
use super::{Names, OUT_DIR};
use crate::repo;

/// The output of a packaging job that holds its digests, in the form `sha256sum` writes.
pub const OUTPUT: &str = "sha256";
/// The line that ends the output's value in `$GITHUB_OUTPUT`. A value line is a hash, two spaces
/// and a file name of [`Job::files`], so it can never be this line.
const DELIMITER: &str = "FIRECRAFT_SHA256_END";

/// A job of `package.yml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Job {
    Web,
    Windows,
    Macos,
}

impl Job {
    pub const ALL: [Self; 3] = [Self::Web, Self::Windows, Self::Macos];

    /// The job's id in `package.yml`.
    pub fn id(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::Windows => "windows",
            Self::Macos => "macos",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|job| job.id() == id)
    }

    /// The environment variable through which the release run passes the job's digests to the
    /// check.
    pub fn variable(self) -> String {
        format!("PACKAGE_{}_SHA256", self.id().to_ascii_uppercase())
    }

    /// The files the job uploads, by name: the one place the release's set of files is defined.
    pub fn files(self, names: &Names) -> Vec<String> {
        match self {
            Self::Web => vec![names.licenses(), names.web()],
            Self::Windows => vec![names.portable(), names.setup()],
            Self::Macos => vec![names.dmg()],
        }
    }
}

/// `sha256sum`'s lines for `files` (name and bytes), in their order.
fn lines(files: &[(String, Vec<u8>)]) -> String {
    files
        .iter()
        .map(|(name, bytes)| format!("{}  {name}\n", sha256_hex(bytes)))
        .collect()
}

/// The files of the output directory, which must be exactly `expected`, read in that order.
fn read_exactly(expected: &[String]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let dir = repo::path(OUT_DIR)?;
    let present: Vec<String> = super::artifacts(&dir)?
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    let problems = set_problems(expected, &present);
    if !problems.is_empty() {
        return Err(format!(
            "{OUT_DIR} does not hold exactly the expected files:\n  {}",
            problems.join("\n  ")
        ));
    }
    let mut files = Vec::new();
    for name in expected {
        files.push((name.clone(), super::read(&dir.join(name), name)?));
    }
    Ok(files)
}

/// What differs between the files `expected` and those `present`.
fn set_problems(expected: &[String], present: &[String]) -> Vec<String> {
    let mut problems = Vec::new();
    for name in expected {
        if !present.contains(name) {
            problems.push(format!("{name} is missing"));
        }
    }
    for name in present {
        if !expected.contains(name) {
            problems.push(format!("{name} is not a file this job uploads"));
        }
    }
    problems
}

/// `package digests <job>`: the SHA-256 of each file the job uploads, printed, and in a workflow
/// written to the job's output [`OUTPUT`]. The output directory must hold exactly the job's files.
pub fn record(names: &Names, job: &str) -> Result<(), String> {
    let job = Job::from_id(job)
        .ok_or_else(|| format!("`{job}` is not a packaging job; one of web, windows or macos"))?;
    let files = read_exactly(&job.files(names))?;
    let text = lines(&files);
    print!("{text}");
    if let Some(path) = std::env::var_os("GITHUB_OUTPUT") {
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .map_err(|error| format!("cannot open $GITHUB_OUTPUT: {error}"))?;
        write!(file, "{OUTPUT}<<{DELIMITER}\n{text}{DELIMITER}\n")
            .map_err(|error| format!("cannot write $GITHUB_OUTPUT: {error}"))?;
        println!(
            "recorded the SHA-256 of {} file(s) as the output `{OUTPUT}` of the job `{}`",
            files.len(),
            job.id()
        );
    }
    Ok(())
}

/// What is wrong with the files downloaded (`files`, name and bytes) against the digests each
/// job recorded (`recorded`, the value of its output, or `None` when it is not given).
pub fn check(
    names: &Names,
    recorded: &[(Job, Option<String>)],
    files: &[(String, Vec<u8>)],
) -> Vec<String> {
    let mut problems = Vec::new();
    let mut expected: Vec<String> = Vec::new();
    for job in Job::ALL {
        let job_files = job.files(names);
        expected.extend(job_files.iter().cloned());
        let Some((_, value)) = recorded.iter().find(|(found, _)| *found == job) else {
            problems.push(format!(
                "the digests of the job `{}` are not given",
                job.id()
            ));
            continue;
        };
        let Some(value) = value.as_deref().filter(|value| !value.trim().is_empty()) else {
            problems.push(format!(
                "{} is empty: the job `{}` recorded no digests",
                job.variable(),
                job.id()
            ));
            continue;
        };
        let mut listed: Vec<&str> = Vec::new();
        for line in value.lines() {
            let Some((hash, name)) = line.split_once("  ") else {
                problems.push(format!(
                    "{}: `{line}` is not `<hash>  <name>`",
                    job.variable()
                ));
                continue;
            };
            if !job_files.iter().any(|file| file == name) {
                problems.push(format!(
                    "{}: {name} is not a file the job `{}` uploads",
                    job.variable(),
                    job.id()
                ));
                continue;
            }
            if listed.contains(&name) {
                problems.push(format!("{}: {name} is listed twice", job.variable()));
                continue;
            }
            listed.push(name);
            match files.iter().find(|(file, _)| file == name) {
                None => problems.push(format!("{name} was not downloaded")),
                Some((_, bytes)) if sha256_hex(bytes) != hash => problems.push(format!(
                    "{name} is not the file the job `{}` built and checked: its SHA-256 differs",
                    job.id()
                )),
                Some(_) => {}
            }
        }
        for file in &job_files {
            if !listed.contains(&file.as_str()) {
                problems.push(format!(
                    "{}: the job `{}` recorded no digest of {file}",
                    job.variable(),
                    job.id()
                ));
            }
        }
    }
    let present: Vec<String> = files.iter().map(|(name, _)| name.clone()).collect();
    for name in &present {
        if !expected.contains(name) {
            problems.push(format!("{name} is not one of the release's files"));
        }
    }
    problems
}

/// `package verify digests`: the output directory holds exactly the files of every job, each with
/// the SHA-256 that job recorded, as the variables of [`Job::variable`] give them.
pub fn verify(names: &Names) -> Result<(), String> {
    let dir = repo::path(OUT_DIR)?;
    let mut files = Vec::new();
    for (name, path) in super::artifacts(&dir)? {
        let bytes = super::read(&path, &name)?;
        files.push((name, bytes));
    }
    let recorded: Vec<(Job, Option<String>)> = Job::ALL
        .into_iter()
        .map(|job| (job, std::env::var(job.variable()).ok()))
        .collect();
    let problems = check(names, &recorded, &files);
    if problems.is_empty() {
        println!(
            "{OUT_DIR} holds exactly the {} files the packaging jobs built, each with the SHA-256 \
             its job recorded",
            files.len()
        );
        Ok(())
    } else {
        Err(format!(
            "verify digests: the downloaded artifacts are not the ones the packaging jobs built \
             and checked:\n  {}",
            problems.join("\n  ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{Job, check, lines, set_problems};
    use crate::package::Names;
    use firecraft_testkit::covers;

    fn names() -> Names {
        Names {
            version: String::from("1.2.3"),
        }
    }

    fn built() -> Vec<(String, Vec<u8>)> {
        Job::ALL
            .into_iter()
            .flat_map(|job| job.files(&names()))
            .map(|name| {
                let bytes = name.as_bytes().to_vec();
                (name, bytes)
            })
            .collect()
    }

    fn recorded(files: &[(String, Vec<u8>)]) -> Vec<(Job, Option<String>)> {
        Job::ALL
            .into_iter()
            .map(|job| {
                let own: Vec<(String, Vec<u8>)> = files
                    .iter()
                    .filter(|(name, _)| job.files(&names()).contains(name))
                    .cloned()
                    .collect();
                (job, Some(lines(&own)))
            })
            .collect()
    }

    #[test]
    fn every_job_uploads_its_named_files_under_its_own_artifact() {
        covers!("REL-010", "SEC-084");
        let all: Vec<String> = Job::ALL
            .into_iter()
            .flat_map(|job| job.files(&names()))
            .collect();
        assert_eq!(
            all,
            [
                "FireCraft-1.2.3-third-party-licenses.txt",
                "FireCraft-1.2.3-web.zip",
                "FireCraft-1.2.3-windows-x64.zip",
                "FireCraft-1.2.3-windows-x64-setup.exe",
                "FireCraft-1.2.3-macos-universal.dmg",
            ]
        );
        assert_eq!(Job::Macos.variable(), "PACKAGE_MACOS_SHA256");
        assert_eq!(Job::from_id("web"), Some(Job::Web));
        assert_eq!(Job::from_id("linux"), None);
    }

    #[test]
    fn the_downloaded_files_must_be_exactly_those_built_with_their_recorded_digests() {
        covers!("REL-010", "SEC-084");
        let files = built();
        let digests = recorded(&files);
        assert_eq!(check(&names(), &digests, &files), Vec::<String>::new());

        // A file replaced after its job recorded it, by any other job.
        let mut replaced = files.clone();
        replaced[2].1.push(b'!');
        assert_eq!(
            check(&names(), &digests, &replaced),
            [
                "FireCraft-1.2.3-windows-x64.zip is not the file the job `windows` built and \
                 checked: its SHA-256 differs"
            ]
        );
        // A file added, or one missing.
        let mut added = files.clone();
        added.push((String::from("FireCraft-x"), Vec::new()));
        assert_eq!(
            check(&names(), &digests, &added),
            ["FireCraft-x is not one of the release's files"]
        );
        let missing = files.get(1..).unwrap_or_default().to_vec();
        assert_eq!(
            check(&names(), &digests, &missing),
            ["FireCraft-1.2.3-third-party-licenses.txt was not downloaded"]
        );
        // Digests that are missing, empty, extended or malformed.
        let mut none = digests.clone();
        none[0].1 = None;
        assert!(check(&names(), &none, &files)[0].contains("PACKAGE_WEB_SHA256 is empty"));
        let mut extended = digests.clone();
        extended[2].1 = extended[2]
            .1
            .clone()
            .map(|value| format!("{value}{}  FireCraft-x\n", "0".repeat(64)));
        assert!(
            check(&names(), &extended, &files)
                .iter()
                .any(|problem| problem.contains("FireCraft-x is not a file the job `macos`"))
        );
        let mut short = digests.clone();
        short[1].1 = short[1]
            .1
            .clone()
            .map(|value| value.lines().next().unwrap_or_default().to_owned());
        assert!(
            check(&names(), &short, &files)
                .iter()
                .any(|problem| problem.contains("recorded no digest of"))
        );
        // An output that arrives with CR LF line ends (written on Windows) reads the same: a
        // carriage return is never part of a hash or of a release file's name.
        let crlf: Vec<(Job, Option<String>)> = digests
            .iter()
            .map(|(job, value)| {
                (
                    *job,
                    value.as_ref().map(|value| value.replace('\n', "\r\n")),
                )
            })
            .collect();
        assert_eq!(check(&names(), &crlf, &files), Vec::<String>::new());
        let mut bad = digests;
        bad[0].1 = Some(String::from("nonsense"));
        assert!(
            check(&names(), &bad, &files)
                .iter()
                .any(|problem| problem.contains("is not `<hash>  <name>`"))
        );
    }

    #[test]
    fn a_job_records_digests_only_of_exactly_its_own_files() {
        covers!("REL-010", "SEC-084");
        let expected = Job::Windows.files(&names());
        assert!(set_problems(&expected, &expected).is_empty());
        let mut more = expected.clone();
        more.push(String::from("FireCraft-1.2.3-extra.exe"));
        assert_eq!(
            set_problems(&expected, &more),
            ["FireCraft-1.2.3-extra.exe is not a file this job uploads"]
        );
        assert_eq!(
            set_problems(&expected, &more[..1]),
            ["FireCraft-1.2.3-windows-x64-setup.exe is missing"]
        );
    }
}
