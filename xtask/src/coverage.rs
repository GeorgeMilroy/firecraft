//! `cargo xtask coverage [--report <file>]`: line and branch coverage, measured and reported
//! (QA-069, ADR-0015).
//!
//! The measurement is `cargo-llvm-cov`'s, over the tests of nextest's `ci` profile (run with the
//! `coverage` profile, which has the same filter and a longer limit), written as an
//! LCOV report to [`REPORT`]. The `coverage` job of the `main` workflow installs the tool (pinned,
//! its archive checked against a recorded SHA-256, by `.github/actions/install-tools`) and runs
//! `cargo xtask coverage`; on a machine without the tool the command says so and does not run
//! (exit code 3). `--report <file>` reads a report made elsewhere instead of measuring.
//!
//! The figures are computed for each area of [`AREAS`], a table of the layers L0 to L4 (lines,
//! floor 85%) and of the parts QA-069 names (branches, floor 95%): the safety policy, the codecs,
//! `auth` and the encryption envelope. Each figure is compared with its floor and with the
//! figure recorded in [`BASELINE`]: a drop of more than one point is a problem unless the
//! baseline states a reason for it (`drop <area> <kind>: <reason>`). An area of the table with no
//! file in the report is a problem too, so that a moved module cannot leave its floor unwatched.
//!
//! Every figure is repeated in a public notice. Which kinds of figure are enforced is written in
//! the baseline (`enforce: lines branches`); a kind not listed there is reported, not enforced.
//! The baseline started with nothing enforced and no figure, because the first real figures come
//! from a run in continuous integration; the notice of each run prints the lines to record. Lines
//! are recorded and enforced since that first run; branches wait for a report that holds them.
//!
//! Branch coverage: whether the report holds branch data depends on the toolchain
//! ([`branch_option`]). A report without it reports the branch areas as not measured, with the
//! reason, and never as passed.
//!
//! A damaged profile, which a process ended while it wrote it leaves behind, fails the command,
//! which says how many there are and names them ([`explain`]). The measurement does not go on with
//! the rest (`--failure-mode all`): what a lost profile covered is not known, so a figure without
//! it could fall below its floor, drop from the baseline or be recorded there for no fault of the
//! code, and nothing in the figure would show it. An empty profile, left by a process that was ended
//! before its first byte, is lost as well, but the merge passes over it without a word (KC-413), so
//! the command looks for those itself ([`none_empty`]).

use std::collections::BTreeMap;
use std::path::Path;

use crate::ci::Ran;
use crate::{annotations, process, repo};

/// The folder of cargo's target directory in which `cargo llvm-cov` builds and the profiles are
/// written. The variable that names another one does not reach the tool
/// ([`process::REMOVED_PREFIXES`]).
const PROFILES: &str = "llvm-cov-target";

/// Where `cargo llvm-cov` writes the report.
pub const REPORT: &str = "target/coverage/lcov.info";
/// The recorded figures, the stated reasons for drops, and what is enforced.
pub const BASELINE: &str = "xtask/coverage-baseline.txt";
/// The most a figure may fall below its baseline without a stated reason, in tenths of a point.
const ALLOWED_DROP: u64 = 10;

/// What a figure counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Lines,
    Branches,
}

impl Kind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Lines => "lines",
            Self::Branches => "branches",
        }
    }

    fn parse(word: &str) -> Option<Self> {
        match word {
            "lines" => Some(Self::Lines),
            "branches" => Some(Self::Branches),
            _ => None,
        }
    }
}

/// One area of the table: a name, what is counted, the floor in tenths of a percent, and the
/// folders or files (from the repository root) whose figures it adds up.
pub struct Area {
    pub name: &'static str,
    pub kind: Kind,
    pub floor: u64,
    pub paths: &'static [&'static str],
}

/// The areas of QA-069. The layers are those of spec 002; the codecs are the modules that turn
/// outside bytes into values and back (base64, JSON, Typed JSON, PKCS #8, the store's
/// records); the encryption envelope is the store's layout of a sealed record and the vault's
/// sealing.
pub const AREAS: &[Area] = &[
    Area {
        name: "L0",
        kind: Kind::Lines,
        floor: 850,
        paths: &["crates/model/src/", "crates/i18n/src/"],
    },
    Area {
        name: "L1",
        kind: Kind::Lines,
        floor: 850,
        paths: &["crates/ports/src/"],
    },
    Area {
        name: "L2",
        kind: Kind::Lines,
        floor: 850,
        paths: &["crates/auth/src/", "crates/clients/src/"],
    },
    Area {
        name: "L3",
        kind: Kind::Lines,
        floor: 850,
        paths: &["crates/store/src/"],
    },
    Area {
        name: "L4",
        kind: Kind::Lines,
        floor: 850,
        paths: &["crates/engine/src/"],
    },
    Area {
        name: "safety-policy",
        kind: Kind::Branches,
        floor: 950,
        paths: &["crates/engine/src/safety.rs"],
    },
    Area {
        name: "codecs",
        kind: Kind::Branches,
        floor: 950,
        paths: &[
            "crates/auth/src/base64.rs",
            "crates/auth/src/json.rs",
            "crates/auth/src/pkcs8.rs",
            "crates/model/src/json.rs",
            "crates/model/src/json/",
            "crates/model/src/typed_json.rs",
            "crates/model/src/typed_json/",
            "crates/store/src/records.rs",
        ],
    },
    Area {
        name: "auth",
        kind: Kind::Branches,
        floor: 950,
        paths: &["crates/auth/src/"],
    },
    Area {
        name: "envelope",
        kind: Kind::Branches,
        floor: 950,
        paths: &[
            "crates/store/src/layout.rs",
            "crates/platform-native/src/vault/crypto.rs",
        ],
    },
];

/// The counts of one source file of the report.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileCounts {
    /// The path as the report names it, with `/` separators.
    pub path: String,
    pub lines: (u64, u64),
    pub branches: (u64, u64),
}

fn number(value: &str, line: usize) -> Result<u64, String> {
    value
        .trim()
        .parse()
        .map_err(|_| format!("line {line} of the report holds `{value}`, not a count"))
}

/// The files of an LCOV report with their line and branch counts (`(covered, found)`). The
/// summary lines (`LF`, `LH`, `BRF`, `BRH`) are taken when present; otherwise the counts are
/// made from the `DA` and `BRDA` lines.
pub fn parse(text: &str) -> Result<Vec<FileCounts>, String> {
    let mut files = Vec::new();
    let mut current: Option<FileCounts> = None;
    let mut summary: [Option<u64>; 4] = [None; 4];
    let mut counted = [0_u64; 4];
    for (index, raw) in text.lines().enumerate() {
        let line_number = index.saturating_add(1);
        let line = raw.trim();
        if let Some(path) = line.strip_prefix("SF:") {
            if current.is_some() {
                return Err(format!(
                    "line {line_number} of the report starts a file inside another"
                ));
            }
            current = Some(FileCounts {
                path: path.replace('\\', "/"),
                ..FileCounts::default()
            });
            summary = [None; 4];
            counted = [0; 4];
            continue;
        }
        if line == "end_of_record" {
            let Some(mut file) = current.take() else {
                return Err(format!(
                    "line {line_number} of the report ends a file that was not started"
                ));
            };
            let [lf, lh, brf, brh] = summary;
            file.lines = (lh.unwrap_or(counted[1]), lf.unwrap_or(counted[0]));
            file.branches = (brh.unwrap_or(counted[3]), brf.unwrap_or(counted[2]));
            if file.lines.0 > file.lines.1 || file.branches.0 > file.branches.1 {
                return Err(format!(
                    "the report counts more covered than found in {}",
                    file.path
                ));
            }
            files.push(file);
            continue;
        }
        if current.is_none() {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        match key {
            "LF" => summary[0] = Some(number(value, line_number)?),
            "LH" => summary[1] = Some(number(value, line_number)?),
            "BRF" => summary[2] = Some(number(value, line_number)?),
            "BRH" => summary[3] = Some(number(value, line_number)?),
            "DA" => {
                let hits = value.split(',').nth(1).unwrap_or("0");
                counted[0] = counted[0].saturating_add(1);
                if number(hits, line_number)? > 0 {
                    counted[1] = counted[1].saturating_add(1);
                }
            }
            "BRDA" => {
                let taken = value.split(',').nth(3).unwrap_or("-");
                counted[2] = counted[2].saturating_add(1);
                if taken != "-" && number(taken, line_number)? > 0 {
                    counted[3] = counted[3].saturating_add(1);
                }
            }
            _ => {}
        }
    }
    if current.is_some() {
        return Err(String::from("the report ends inside a file"));
    }
    Ok(files)
}

/// `path` from the repository root when it lies under `root`, otherwise as given; both with `/`.
fn relative<'a>(path: &'a str, root: &str) -> &'a str {
    let root = root.trim_end_matches('/');
    if root.is_empty() {
        return path;
    }
    path.strip_prefix(root)
        .and_then(|rest| rest.strip_prefix('/'))
        .unwrap_or(path)
}

/// One area's figure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Figure {
    pub area: &'static str,
    pub kind: Kind,
    pub floor: u64,
    pub covered: u64,
    pub found: u64,
    /// How many files of the report the area holds.
    pub files: usize,
}

impl Figure {
    /// The figure in tenths of a percent, rounded down; `None` when nothing was found.
    pub fn tenths(&self) -> Option<u64> {
        self.covered
            .checked_mul(1000)
            .and_then(|scaled| scaled.checked_div(self.found))
    }
}

/// `tenths` of a percent as `X.Y`.
pub fn percent(tenths: u64) -> String {
    format!("{}.{}", tenths / 10, tenths % 10)
}

/// The figures of `areas` over the report's `files`, whose paths are taken from under `root`.
pub fn figures(files: &[FileCounts], areas: &'static [Area], root: &str) -> Vec<Figure> {
    areas
        .iter()
        .map(|area| {
            let mut figure = Figure {
                area: area.name,
                kind: area.kind,
                floor: area.floor,
                covered: 0,
                found: 0,
                files: 0,
            };
            for file in files {
                let path = relative(&file.path, root);
                let inside = area.paths.iter().any(|prefix| {
                    if prefix.ends_with('/') {
                        path.starts_with(prefix)
                    } else {
                        path == *prefix
                    }
                });
                if !inside {
                    continue;
                }
                let (covered, found) = match area.kind {
                    Kind::Lines => file.lines,
                    Kind::Branches => file.branches,
                };
                figure.covered = figure.covered.saturating_add(covered);
                figure.found = figure.found.saturating_add(found);
                figure.files = figure.files.saturating_add(1);
            }
            figure
        })
        .collect()
}

/// What the baseline file records.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Baseline {
    /// The kinds whose floors and drops fail the command.
    pub enforced: Vec<Kind>,
    /// The recorded figure of each area and kind, in tenths of a percent.
    pub figures: BTreeMap<(String, Kind), u64>,
    /// The stated reason for a drop of an area and kind.
    pub reasons: BTreeMap<(String, Kind), String>,
}

fn tenths_of(text: &str) -> Option<u64> {
    let (whole, tenth) = text.split_once('.').unwrap_or((text, "0"));
    let plain = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    if !plain(whole) || !plain(tenth) || tenth.len() != 1 {
        return None;
    }
    let value = whole
        .parse::<u64>()
        .ok()?
        .checked_mul(10)?
        .checked_add(tenth.parse().ok()?)?;
    (value <= 1000).then_some(value)
}

/// The baseline file: `#` comments, `enforce: <kinds>`, `<area> <kind> <percent>` and
/// `drop <area> <kind>: <reason>` lines.
pub fn parse_baseline(text: &str) -> Result<Baseline, String> {
    let mut baseline = Baseline::default();
    let mut enforce_seen = false;
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        let at = format!("{BASELINE}:{}", index.saturating_add(1));
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(kinds) = line.strip_prefix("enforce:") {
            if enforce_seen {
                return Err(format!("{at}: a second `enforce:` line"));
            }
            enforce_seen = true;
            for word in kinds.split_whitespace() {
                let kind = Kind::parse(word)
                    .ok_or_else(|| format!("{at}: `{word}` is not `lines` or `branches`"))?;
                baseline.enforced.push(kind);
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("drop ") {
            let (what, reason) = rest
                .split_once(':')
                .ok_or_else(|| format!("{at}: a drop is `drop <area> <kind>: <reason>`"))?;
            let mut words = what.split_whitespace();
            let (Some(area), Some(kind), None) = (words.next(), words.next(), words.next()) else {
                return Err(format!("{at}: a drop is `drop <area> <kind>: <reason>`"));
            };
            let kind = Kind::parse(kind).ok_or_else(|| format!("{at}: unknown kind `{kind}`"))?;
            known_area(area, kind, &at)?;
            let reason = reason.trim();
            if reason.is_empty() {
                return Err(format!(
                    "{at}: the drop of {area} {} states no reason",
                    kind.name()
                ));
            }
            baseline
                .reasons
                .insert((area.to_owned(), kind), reason.to_owned());
            continue;
        }
        let mut words = line.split_whitespace();
        let (Some(area), Some(kind), Some(value), None) =
            (words.next(), words.next(), words.next(), words.next())
        else {
            return Err(format!("{at}: `{line}` is not `<area> <kind> <percent>`"));
        };
        let kind = Kind::parse(kind).ok_or_else(|| format!("{at}: unknown kind `{kind}`"))?;
        known_area(area, kind, &at)?;
        let value =
            tenths_of(value).ok_or_else(|| format!("{at}: `{value}` is not a percent `X.Y`"))?;
        if baseline
            .figures
            .insert((area.to_owned(), kind), value)
            .is_some()
        {
            return Err(format!("{at}: {area} {} is recorded twice", kind.name()));
        }
    }
    Ok(baseline)
}

fn known_area(area: &str, kind: Kind, at: &str) -> Result<(), String> {
    if AREAS
        .iter()
        .any(|known| known.name == area && known.kind == kind)
    {
        Ok(())
    } else {
        Err(format!(
            "{at}: {area} {} is not an area of the table in xtask/src/coverage.rs",
            kind.name()
        ))
    }
}

/// The report and its verdict.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Judgement {
    /// One line per figure, then what to record.
    pub lines: Vec<String>,
    /// Problems in a kind that is enforced: these fail the command.
    pub failures: Vec<String>,
    /// Problems in a kind that is only reported.
    pub reported: Vec<String>,
}

/// The figures judged against their floors and the baseline. `branch_note` says why the report
/// holds no branch data, when it holds none.
pub fn judge(figures: &[Figure], baseline: &Baseline, branch_note: Option<&str>) -> Judgement {
    let mut judgement = Judgement::default();
    let mut record = Vec::new();
    for figure in figures {
        let enforced = baseline.enforced.contains(&figure.kind);
        let key = (figure.area.to_owned(), figure.kind);
        let recorded = baseline.figures.get(&key).copied();
        let mut problems = Vec::new();
        let shown = match figure.tenths() {
            _ if figure.files == 0 => {
                problems.push(format!(
                    "{} {}: no file of the area is in the report",
                    figure.area,
                    figure.kind.name()
                ));
                String::from("no file in the report")
            }
            None => {
                let why = match figure.kind {
                    Kind::Branches => branch_note.unwrap_or("the report counts no branch there"),
                    Kind::Lines => "the report counts no line there",
                };
                problems.push(format!(
                    "{} {}: not measured ({why})",
                    figure.area,
                    figure.kind.name()
                ));
                format!("not measured ({why})")
            }
            Some(tenths) => {
                if tenths < figure.floor {
                    problems.push(format!(
                        "{} {}: {}% is below the floor of {}%",
                        figure.area,
                        figure.kind.name(),
                        percent(tenths),
                        percent(figure.floor)
                    ));
                }
                if let Some(before) = recorded
                    && before.saturating_sub(tenths) > ALLOWED_DROP
                {
                    match baseline.reasons.get(&key) {
                        Some(reason) => judgement.lines.push(format!(
                            "{} {}: the drop from {}% is accepted: {reason}",
                            figure.area,
                            figure.kind.name(),
                            percent(before)
                        )),
                        None => problems.push(format!(
                            "{} {}: {}% is more than one point below the recorded {}%, and \
                             {BASELINE} states no reason (`drop {} {}: <reason>`)",
                            figure.area,
                            figure.kind.name(),
                            percent(tenths),
                            percent(before),
                            figure.area,
                            figure.kind.name()
                        )),
                    }
                }
                record.push(format!(
                    "{} {} {}",
                    figure.area,
                    figure.kind.name(),
                    percent(tenths)
                ));
                format!(
                    "{}% ({} of {})",
                    percent(tenths),
                    figure.covered,
                    figure.found
                )
            }
        };
        judgement.lines.push(format!(
            "{} {}: {shown}; floor {}%; recorded {}; {}",
            figure.area,
            figure.kind.name(),
            percent(figure.floor),
            recorded.map_or_else(|| String::from("nothing"), |r| format!("{}%", percent(r))),
            if enforced {
                "enforced"
            } else {
                "reported, not enforced"
            }
        ));
        if enforced {
            judgement.failures.extend(problems);
        } else {
            judgement.reported.extend(problems);
        }
    }
    if !record.is_empty() {
        judgement
            .lines
            .push(format!("to record in {BASELINE}: {}", record.join("; ")));
    }
    judgement
}

/// The outcome: a problem in an enforced kind fails; the rest passes, having been reported.
pub fn outcome(judgement: &Judgement) -> Result<Ran, String> {
    if judgement.failures.is_empty() {
        Ok(Ran::Passed)
    } else {
        Err(format!(
            "coverage below what QA-069 asks: {}",
            judgement.failures.join("; ")
        ))
    }
}

/// The option of `cargo llvm-cov` that adds branch counts to the report, if this toolchain has
/// one. cargo-llvm-cov marks its `--branch` option unstable (KC-413), and whether it gives branch
/// counts with the stable toolchain of `rust-toolchain.toml` is not known, so no option is passed
/// and the branch areas are reported as not measured.
pub const fn branch_option() -> Option<&'static str> {
    None
}

/// Why a report has no branch data, under [`branch_option`].
pub const NO_BRANCH_DATA: &str = "the report holds no branch counts: the tool's branch option \
                                  is unstable and is not passed (KC-413)";

/// The nextest profile the measurement runs: the tests of the `ci` profile, with the longer
/// limit that instrumented code needs (`.config/nextest.toml`).
pub const PROFILE: &str = "coverage";

/// The arguments of the measurement, after `cargo`.
pub fn measure_args() -> Vec<&'static str> {
    let mut args = vec![
        "llvm-cov",
        "nextest",
        "--workspace",
        "--all-features",
        "--locked",
        "--profile",
        PROFILE,
        "--lcov",
        "--output-path",
        REPORT,
    ];
    args.extend(branch_option());
    args
}

/// The counts come from the instrumented code and its own maps. Debug information adds nothing to
/// them, and with it the build of the whole workspace fills the disk of a hosted runner.
const NO_DEBUG_INFO: (&str, &str) = ("CARGO_PROFILE_DEV_DEBUG", "0");

/// `error`, why the measurement failed, behind the number and the names of the damaged profiles
/// when it holds any ([`annotations::damaged_profile`]). In a workflow the error holds the tool's
/// lines; elsewhere they are on the terminal already.
pub fn explain(error: String) -> String {
    let (damaged, rest): (Vec<_>, Vec<_>) = error
        .lines()
        .partition(|line| annotations::damaged_profile(line).is_some());
    if damaged.is_empty() {
        return error;
    }
    let at_least = if error.contains(annotations::LEFT_OUT) {
        "at least "
    } else {
        ""
    };
    format!(
        "no figure is given, because {at_least}{} coverage profile(s) are damaged and what they \
         counted is lost:\n{}\n{}",
        damaged.len(),
        damaged.join("\n"),
        rest.join("\n")
    )
}

/// Fails, with their number and names, when `folder` holds empty profiles after a measurement. No
/// program leaves one in the ordinary course: the file is made as the program exits, and what is
/// written to it always begins with a header, so one that aborts, still runs or is
/// ended by a signal before it exits has no file at all (KC-413). A folder without any profile is not the one that was measured
/// in, and fails too.
fn none_empty(folder: &Path) -> Result<(), String> {
    let unread = |error| format!("cannot look for empty coverage profiles: {error}");
    let (mut found, mut empty) = (false, Vec::new());
    for entry in std::fs::read_dir(folder).map_err(unread)? {
        let entry = entry.map_err(unread)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".profraw") {
            continue;
        }
        found = true;
        if entry.metadata().map_err(unread)?.len() == 0 {
            empty.push(name);
        }
    }
    if !found {
        return Err(format!(
            "cannot look for empty coverage profiles: {} holds no profile",
            folder.display()
        ));
    }
    if empty.is_empty() {
        return Ok(());
    }
    empty.sort();
    Err(format!(
        "no figure is given, because {} coverage profile(s) are empty and what they counted is \
         lost:\n{}",
        empty.len(),
        empty.join("\n")
    ))
}

/// Why the command does not run where `cargo-llvm-cov` is missing.
pub const NOT_INSTALLED: &str = "cargo-llvm-cov is not installed here, so coverage was not \
                                 measured and this row did not run; the `coverage` job of the \
                                 `main` workflow installs it at its pinned version (QA-069)";

/// `cargo xtask coverage [--report <file>]`.
pub fn run(args: &[&str]) -> Result<Ran, String> {
    let report_path = match args {
        [] => {
            if !process::cargo_subcommand_installed("llvm-cov") {
                return Ok(Ran::NotRun(String::from(NOT_INSTALLED)));
            }
            // `cargo llvm-cov` writes the report where it is told and does not make the folder.
            let report = repo::path(REPORT)?;
            if let Some(folder) = report.parent() {
                std::fs::create_dir_all(folder).map_err(|error| {
                    format!("cannot make the folder of the coverage report: {error}")
                })?;
            }
            let (name, value) = NO_DEBUG_INFO;
            process::cargo_with_env(&measure_args(), &[(name, value.as_ref())]).map_err(explain)?;
            none_empty(&process::target_directory()?.join(PROFILES))?;
            report
        }
        ["--report", file] => std::path::PathBuf::from(file),
        _ => {
            return Err(String::from(
                "usage: cargo xtask coverage [--report <lcov file>]",
            ));
        }
    };
    let text = std::fs::read_to_string(&report_path)
        .map_err(|error| format!("cannot read the coverage report: {error}"))?;
    let files = parse(&text)?;
    let root = process::workspace_root()?
        .display()
        .to_string()
        .replace('\\', "/");
    let figures = figures(&files, AREAS, &root);
    let has_branches = files.iter().any(|file| file.branches.1 > 0);
    let baseline = parse_baseline(&repo::read(BASELINE)?)?;
    let judgement = judge(
        &figures,
        &baseline,
        (!has_branches).then_some(NO_BRANCH_DATA),
    );
    let mut text = judgement.lines.join("\n");
    if !judgement.reported.is_empty() {
        text.push_str("\nreported, not enforced: ");
        text.push_str(&judgement.reported.join("; "));
    }
    println!("{text}");
    annotations::defer_notice("coverage (QA-069)", &text);
    outcome(&judgement)
}

#[cfg(test)]
mod tests {
    use super::{
        AREAS, Area, BASELINE, Baseline, Kind, NOT_INSTALLED, PROFILE, explain, figures, judge,
        measure_args, none_empty, outcome, parse, parse_baseline, percent,
    };
    use crate::annotations::Kept;
    use crate::ci::Ran;
    use firecraft_testkit::{TempDir, covers};

    const ROOT: &str = "/work/firecraft";

    /// One file of a test report: its path under the root, lines (hit, found), branches.
    type Counted<'a> = (&'a str, (u64, u64), (u64, u64));

    /// A report of the given files.
    fn lcov(files: &[Counted<'_>]) -> String {
        files
            .iter()
            .map(|(path, (lh, lf), (brh, brf))| {
                format!(
                    "TN:\nSF:{ROOT}/{path}\nDA:1,1\nLF:{lf}\nLH:{lh}\nBRF:{brf}\nBRH:{brh}\n\
                     end_of_record\n"
                )
            })
            .collect()
    }

    const TWO_AREAS: &[Area] = &[
        Area {
            name: "L3",
            kind: Kind::Lines,
            floor: 850,
            paths: &["crates/store/src/"],
        },
        Area {
            name: "envelope",
            kind: Kind::Branches,
            floor: 950,
            paths: &["crates/store/src/layout.rs"],
        },
    ];

    fn enforced(kinds: &[Kind]) -> Baseline {
        Baseline {
            enforced: kinds.to_vec(),
            ..Baseline::default()
        }
    }

    #[test]
    fn the_report_is_read_and_added_up_per_area() {
        covers!("QA-069");
        let text = lcov(&[
            ("crates/store/src/layout.rs", (90, 100), (19, 20)),
            ("crates/store/src/lib.rs", (80, 100), (0, 0)),
            ("crates/engine/src/lib.rs", (1, 100), (0, 0)),
        ]);
        let files = parse(&text).unwrap();
        assert_eq!(files.len(), 3);
        let found = figures(&files, TWO_AREAS, ROOT);
        assert_eq!(
            found
                .iter()
                .map(|figure| (figure.area, figure.covered, figure.found, figure.files))
                .collect::<Vec<_>>(),
            [("L3", 170, 200, 2), ("envelope", 19, 20, 1)]
        );
        assert_eq!(found[0].tenths(), Some(850));
        assert_eq!(percent(850), "85.0");
        // Without the summary lines the counts come from DA and BRDA, on Windows paths too.
        let detailed = parse(
            "SF:C:\\work\\firecraft\\crates\\store\\src\\lib.rs\nDA:1,3\nDA:2,0\nBRDA:1,0,0,1\n\
             BRDA:1,0,1,-\nBRDA:1,0,2,0\nend_of_record\n",
        )
        .unwrap();
        assert_eq!(
            detailed[0].path,
            "C:/work/firecraft/crates/store/src/lib.rs"
        );
        assert_eq!(detailed[0].lines, (1, 2));
        assert_eq!(detailed[0].branches, (1, 3));
        let found = figures(&detailed, TWO_AREAS, "C:/work/firecraft/");
        assert_eq!(found[0].files, 1);
        // A malformed report is refused rather than read as empty.
        for broken in [
            "SF:a\n",
            "end_of_record\n",
            "SF:a\nSF:b\nend_of_record\n",
            "SF:a\nLF:x\nend_of_record\n",
            "SF:a\nLF:1\nLH:2\nend_of_record\n",
        ] {
            assert!(parse(broken).is_err(), "{broken:?}");
        }
    }

    #[test]
    fn a_figure_below_its_floor_fails_only_where_that_kind_is_enforced() {
        covers!("QA-069");
        let files = parse(&lcov(&[(
            "crates/store/src/layout.rs",
            (80, 100),
            (90, 100),
        )]))
        .unwrap();
        let found = figures(&files, TWO_AREAS, ROOT);
        let reported = judge(&found, &Baseline::default(), None);
        assert!(reported.failures.is_empty());
        assert_eq!(
            reported.reported,
            [
                "L3 lines: 80.0% is below the floor of 85.0%",
                "envelope branches: 90.0% is below the floor of 95.0%",
            ]
        );
        assert_eq!(
            reported.lines[0],
            "L3 lines: 80.0% (80 of 100); floor 85.0%; recorded nothing; reported, not enforced"
        );
        assert_eq!(
            reported.lines.last().map(String::as_str),
            Some("to record in xtask/coverage-baseline.txt: L3 lines 80.0; envelope branches 90.0")
        );
        assert_eq!(outcome(&reported), Ok(Ran::Passed));
        let lines_only = judge(&found, &enforced(&[Kind::Lines]), None);
        assert_eq!(
            lines_only.failures,
            ["L3 lines: 80.0% is below the floor of 85.0%"]
        );
        assert_eq!(lines_only.reported.len(), 1);
        let failed = outcome(&lines_only).unwrap_err();
        assert!(failed.contains("L3 lines: 80.0%"), "{failed}");
        // At the floor passes.
        let at_floor = parse(&lcov(&[(
            "crates/store/src/layout.rs",
            (85, 100),
            (95, 100),
        )]))
        .unwrap();
        let both = enforced(&[Kind::Lines, Kind::Branches]);
        let judged = judge(&figures(&at_floor, TWO_AREAS, ROOT), &both, None);
        assert_eq!(outcome(&judged), Ok(Ran::Passed), "{judged:?}");
    }

    #[test]
    fn a_drop_of_more_than_one_point_needs_a_stated_reason() {
        covers!("QA-069");
        let files = parse(&lcov(&[(
            "crates/store/src/layout.rs",
            (900, 1000),
            (980, 1000),
        )]))
        .unwrap();
        let found = figures(&files, TWO_AREAS, ROOT);
        let mut baseline =
            parse_baseline("enforce: lines branches\nL3 lines 91.1\nenvelope branches 99.0\n")
                .unwrap();
        // 90.0 against 91.1 is a drop of 1.1 points; 98.0 against 99.0 is one point exactly.
        let judged = judge(&found, &baseline, None);
        assert_eq!(judged.failures.len(), 1, "{judged:?}");
        assert!(judged.failures[0].contains(
            "L3 lines: 90.0% is more than one point below the recorded 91.1%, and \
             xtask/coverage-baseline.txt states no reason (`drop L3 lines: <reason>`)"
        ));
        assert!(outcome(&judged).is_err());
        baseline = parse_baseline(
            "enforce: lines branches\nL3 lines 91.1\nenvelope branches 99.0\n\
             drop L3 lines: the generated tables moved into this crate\n",
        )
        .unwrap();
        let judged = judge(&found, &baseline, None);
        assert!(judged.failures.is_empty(), "{judged:?}");
        assert!(judged.lines.contains(&String::from(
            "L3 lines: the drop from 91.1% is accepted: the generated tables moved into this crate"
        )));
        assert_eq!(outcome(&judged), Ok(Ran::Passed));
        // A baseline that cannot be read is refused, never taken as empty.
        for broken in [
            "L3 lines ninety\n",
            "L3 lines 90.12\n",
            "L3 lines 101.0\n",
            "L9 lines 90.0\n",
            "L3 branches 90.0\n",
            "L3 lines 90.0\nL3 lines 91.0\n",
            "drop L3 lines:\n",
            "drop L3: reason\n",
            "enforce: lines\nenforce: branches\n",
            "enforce: everything\n",
        ] {
            assert!(parse_baseline(broken).is_err(), "{broken:?}");
        }
    }

    #[test]
    fn an_area_missing_from_the_report_or_without_branch_data_is_said() {
        covers!("QA-069");
        let files = parse(&lcov(&[("crates/store/src/lib.rs", (90, 100), (0, 0))])).unwrap();
        let found = figures(&files, TWO_AREAS, ROOT);
        let judged = judge(
            &found,
            &enforced(&[Kind::Branches]),
            Some("the report holds no branch counts"),
        );
        assert_eq!(
            judged.failures,
            ["envelope branches: no file of the area is in the report"]
        );
        let no_branches =
            parse(&lcov(&[("crates/store/src/layout.rs", (90, 100), (0, 0))])).unwrap();
        let judged = judge(
            &figures(&no_branches, TWO_AREAS, ROOT),
            &Baseline::default(),
            Some("the report holds no branch counts"),
        );
        assert_eq!(
            judged.reported,
            ["envelope branches: not measured (the report holds no branch counts)"]
        );
        assert_eq!(outcome(&judged), Ok(Ran::Passed));
    }

    /// The error that `cargo llvm-cov` ends with when `damaged` profiles cannot be merged, made as
    /// the output of a command in a workflow is.
    fn failed_merge(damaged: usize) -> String {
        let mut kept = Kept::default();
        kept.offer("warning: unused variable: `x`");
        for number in 0..damaged {
            kept.offer(&format!(
                "\u{1b}[0;1;35mwarning: \u{1b}[0m/work/target/llvm-cov-target/\
                 firecraft-{number}-77_0.profraw: invalid instrumentation profile data (file \
                 header is corrupt)\n"
            ));
        }
        kept.offer("error: no profile can be merged\n");
        kept.offer("error: failed to merge profile data: process didn't exit successfully\n");
        kept.lines().join("\n")
    }

    #[test]
    fn a_damaged_profile_is_counted_and_named_and_gives_no_figure() {
        covers!("QA-069");
        let said = explain(failed_merge(2));
        assert_eq!(
            said.lines().take(3).collect::<Vec<_>>(),
            [
                "no figure is given, because 2 coverage profile(s) are damaged and what they \
                 counted is lost:",
                "warning: /work/target/llvm-cov-target/firecraft-0-77_0.profraw: invalid instrumentation \
                 profile data (file header is corrupt)",
                "warning: /work/target/llvm-cov-target/firecraft-1-77_0.profraw: invalid instrumentation \
                 profile data (file header is corrupt)",
            ]
        );
        assert!(said.contains("error: no profile can be merged"), "{said}");
        assert!(!said.contains("unused variable"), "{said}");
        // Where lines were left out, the number is only the least there can be.
        let many = explain(failed_merge(80));
        assert!(many.contains("because at least 48 coverage"), "{many}");
        // Another failure is told as it is.
        let other = "`cargo llvm-cov` failed (exit code: 101)\nFAIL [1s] a::test";
        assert_eq!(explain(other.to_owned()), other);
        // The tool is not told to go on without the profiles that it cannot read.
        assert!(
            !measure_args()
                .iter()
                .any(|arg| arg.contains("failure-mode"))
        );
    }

    #[test]
    fn empty_profiles_are_counted_and_named_and_give_no_figure() {
        covers!("QA-069");
        let folder = TempDir::new("profiles").unwrap();
        let write = |name: &str, bytes: &[u8]| {
            std::fs::write(folder.path().join(name), bytes).unwrap();
        };
        // Only a profile counts, and a folder without one proves nothing.
        write("firecraft-profraw-list", b"");
        let none = none_empty(folder.path()).unwrap_err();
        assert!(none.ends_with("holds no profile"), "{none}");
        write("firecraft-1-77_0.profraw", b"whole");
        assert_eq!(none_empty(folder.path()), Ok(()));
        write("firecraft-3-77_0.profraw", b"");
        write("firecraft-2-77_0.profraw", b"");
        assert_eq!(
            none_empty(folder.path()).unwrap_err(),
            "no figure is given, because 2 coverage profile(s) are empty and what they counted is \
             lost:\nfirecraft-2-77_0.profraw\nfirecraft-3-77_0.profraw"
        );
        assert!(none_empty(&folder.path().join("missing")).is_err());
    }

    #[test]
    fn the_table_and_the_recorded_baseline_agree_with_the_row() {
        covers!("QA-069");
        for layer in ["L0", "L1", "L2", "L3", "L4"] {
            let area = AREAS.iter().find(|area| area.name == layer).unwrap();
            assert_eq!((area.kind, area.floor), (Kind::Lines, 850), "{layer}");
        }
        for part in ["safety-policy", "codecs", "auth", "envelope"] {
            let area = AREAS.iter().find(|area| area.name == part).unwrap();
            assert_eq!((area.kind, area.floor), (Kind::Branches, 950), "{part}");
        }
        // Every path of the table exists, so that no area waits on a file that is not there.
        for area in AREAS {
            for path in area.paths {
                assert!(
                    crate::repo::path(path.trim_end_matches('/'))
                        .unwrap()
                        .exists(),
                    "{} names {path}, which does not exist",
                    area.name
                );
            }
        }
        // Lines are enforced, with a figure recorded for every layer at or above its floor.
        // Branches are neither: no report has held branch counts yet (KC-413).
        let recorded = parse_baseline(&crate::repo::read(BASELINE).unwrap()).unwrap();
        assert_eq!(recorded.enforced, [Kind::Lines]);
        for area in AREAS {
            let figure = recorded.figures.get(&(area.name.to_owned(), area.kind));
            match area.kind {
                Kind::Lines => assert!(
                    figure.is_some_and(|figure| *figure >= area.floor),
                    "{} has no recorded figure at or above its floor",
                    area.name
                ),
                Kind::Branches => assert_eq!(figure, None, "{}", area.name),
            }
        }
        assert_eq!(
            recorded.figures.len(),
            AREAS.iter().filter(|area| area.kind == Kind::Lines).count()
        );
        assert_eq!(
            measure_args(),
            [
                "llvm-cov",
                "nextest",
                "--workspace",
                "--all-features",
                "--locked",
                "--profile",
                "coverage",
                "--lcov",
                "--output-path",
                "target/coverage/lcov.info"
            ]
        );
        assert!(NOT_INSTALLED.contains("did not run"));
        // The profile the measurement names is in the repository's nextest configuration.
        assert!(
            include_str!("../../.config/nextest.toml")
                .contains(&format!("\n[profile.{PROFILE}]\n"))
        );
    }
}
