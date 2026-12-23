//! That the parts together are the whole, and that nothing passes for want of a report.

use std::cell::RefCell;
use std::collections::BTreeMap;

use super::{
    JOBS, Job, Judged, NOT_APPLICABLE, PASSED, Part, RECORD, Record, coverage, judge, os_of,
    planned, reports,
};
use crate::catalog::Milestone;
use crate::ci::{REPORTS, not_applicable, rows};
use crate::trace::junit_path;
use crate::workflows::CHECKS_MATRIX;
use firecraft_testkit::covers;

#[test]
fn the_jobs_of_each_system_run_every_check_exactly_once() {
    covers!("QA-091", "QA-093");
    assert_eq!(
        coverage(&planned(JOBS), &rows(), CHECKS_MATRIX),
        Vec::<String>::new()
    );
    // The trace runs on one system for all of them, so no other check may hide in its part.
    let last: Vec<&str> = rows()
        .iter()
        .filter(|(_, part)| *part == Part::Trace)
        .map(|(row, _)| *row)
        .collect();
    assert_eq!(last, ["trace"]);
    // Every image names a system the trace can judge.
    for job in JOBS {
        assert!(os_of(job.image).is_some(), "{}", job.image);
    }
    assert_eq!(os_of("solaris-11"), None);
}

#[test]
fn a_check_that_no_job_or_two_jobs_run_is_named() {
    covers!("QA-091", "QA-093");
    // Each job taken away leaves the checks of its parts without a job on its system.
    for (at, job) in JOBS.iter().enumerate() {
        let mut jobs = planned(JOBS);
        jobs.remove(at);
        let lost = coverage(&jobs, &rows(), CHECKS_MATRIX);
        let wanted = rows()
            .iter()
            .filter(|(_, part)| job.parts.contains(part))
            .count();
        assert_eq!(lost.len(), wanted, "{job:?}: {lost:#?}");
        assert!(
            lost.iter()
                .all(|problem| problem.contains(&format!("is run by 0 jobs on {}", job.image)))
        );
    }
    let mut twice = planned(JOBS);
    twice.push(("macos-15", vec![Part::Desktop]));
    assert_eq!(
        coverage(&twice, &rows(), CHECKS_MATRIX),
        ["the check `desktop` (part `desktop`) is run by 2 jobs on macos-15, not by one"]
    );
    // A new check whose part no job runs.
    let jobs = [("macos-15", vec![Part::Tests])];
    let new = [("tests", Part::Tests), ("benchmarks", Part::Desktop)];
    assert_eq!(
        coverage(&jobs, &new, &["macos-15"]),
        ["the check `benchmarks` (part `desktop`) is run by 0 jobs on macos-15, not by one"]
    );
    // The trace beside what it reads, and a system the checks do not know.
    let jobs = [("macos-26", vec![Part::Trace])];
    assert_eq!(coverage(&jobs, &[], &["macos-15"]).len(), 2);
}

#[test]
fn each_report_is_read_from_the_job_that_wrote_it() {
    covers!("QA-030");
    let mut found = reports("windows-2025");
    found.sort_unstable();
    let at = |job: &str, profile: &str| {
        format!("target/parts/ci-report-windows-2025-{job}/target/nextest/{profile}/junit.xml")
    };
    assert_eq!(
        found,
        [
            ("ci", at("tests", "ci")),
            ("desktop", at("desktop", "desktop")),
            ("e2e", at("static+contracts", "e2e")),
            ("keychain", at("static+contracts", "keychain")),
            ("web", at("browser", "web")),
        ]
    );
}

const COMMIT: &str = "3e9f4c252c829a3eee70f1cda374c71c0043077b";

/// What the jobs on `image` upload when every check passes.
fn uploaded(image: &str) -> BTreeMap<String, String> {
    let os = os_of(image).unwrap();
    let mut files = BTreeMap::new();
    for job in JOBS.iter().filter(|job| job.image == image) {
        let mut checks = Vec::new();
        for (row, _) in rows().iter().filter(|(_, part)| job.parts.contains(part)) {
            let bound = not_applicable(row, os, &[]).is_some();
            checks.push((
                (*row).to_owned(),
                String::from(if bound { NOT_APPLICABLE } else { PASSED }),
            ));
            if let Some((_, profile)) = REPORTS.iter().find(|(writes, _)| writes == row)
                && !bound
            {
                files.insert(
                    job.file(&junit_path(profile)),
                    String::from("<testsuites/>"),
                );
            }
        }
        let record = Record {
            commit: COMMIT.to_owned(),
            os: os.to_owned(),
            strict: true,
            checks,
        };
        files.insert(job.file(RECORD), record.to_json().to_string());
    }
    files
}

fn judged(image: &str, files: &BTreeMap<String, String>) -> Vec<String> {
    let os = os_of(image).unwrap();
    let mut folders: Vec<String> = files
        .keys()
        .filter_map(|path| path.split('/').nth(2).map(str::to_owned))
        .collect();
    folders.dedup();
    judge(&Judged {
        image,
        jobs: JOBS,
        rows: &rows(),
        reports: REPORTS,
        commit: COMMIT,
        folders: &folders,
        bound: &|row| not_applicable(row, os, &[]).is_some(),
        read: &|path| files.get(path).cloned(),
    })
}

#[test]
fn the_records_of_every_job_together_pass() {
    covers!("QA-093", "QA-030");
    for image in CHECKS_MATRIX {
        assert_eq!(judged(image, &uploaded(image)), Vec::<String>::new());
    }
}

#[test]
fn a_job_that_left_nothing_or_any_file_that_is_missing_fails() {
    covers!("QA-093", "QA-030");
    // As when no runner took the job, it was cancelled, or it was ended at its time limit.
    for job in JOBS {
        let mut files = uploaded(job.image);
        files.retain(|path, _| !path.contains(&format!("/{}/", job.artifact())));
        let found = judged(job.image, &files);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(
            found[0].contains("left no record of its checks"),
            "{found:?}"
        );
    }
    let empty = judged("macos-15", &BTreeMap::new());
    assert_eq!(empty.len(), 2, "{empty:#?}");
    // Every file counts: the record, and each report, on each system.
    for image in CHECKS_MATRIX {
        let all = uploaded(image);
        for path in all.keys() {
            let mut files = all.clone();
            files.remove(path);
            assert!(!judged(image, &files).is_empty(), "{image}: {path}");
        }
    }
}

/// The findings when the record of `job` is changed by `change`.
fn with_record(job: &Job, change: &dyn Fn(&mut Record)) -> Vec<String> {
    let mut files = uploaded(job.image);
    let path = job.file(RECORD);
    let mut record = Record::parse(&files[&path]).unwrap();
    change(&mut record);
    files.insert(path, record.to_json().to_string());
    judged(job.image, &files)
}

#[test]
fn a_check_that_did_not_pass_in_its_job_is_named() {
    covers!("QA-093");
    for job in JOBS {
        let count = with_record(job, &|_| {}).len();
        assert_eq!(count, 0);
        let checks = RefCell::new(0);
        with_record(job, &|record| *checks.borrow_mut() = record.checks.len());
        for at in 0..*checks.borrow() {
            for result in ["FAILED", "not run", "", "Passed"] {
                let found = with_record(job, &|record| record.checks[at].1 = result.to_owned());
                assert_eq!(found.len(), 1, "{found:#?}");
                assert!(found[0].contains(&format!("ended as {result}, not as")));
            }
            let lost = with_record(job, &|record| {
                record.checks.remove(at);
            });
            assert!(lost[0].contains("did not run its check"), "{lost:#?}");
            let twice = with_record(job, &|record| {
                let again = record.checks[at].clone();
                record.checks.push(again);
            });
            assert!(twice[0].contains("more than once"), "{twice:#?}");
        }
    }
    // "Not applicable" passes only where the one table of such proofs says so.
    let windows = with_record(&JOBS[3], &|record| {
        record.checks[0].1 = NOT_APPLICABLE.to_owned();
    });
    assert!(windows[0].contains("`desktop`") && windows[0].contains("not as passed"));
    assert!(not_applicable("desktop", "linux", &[Milestone::Stage(0)]).is_some());
}

#[test]
fn a_record_of_another_commit_system_or_run_does_not_count() {
    covers!("QA-093");
    let job = &JOBS[0];
    let change = |change: &dyn Fn(&mut Record), reason: &str| {
        let found = with_record(job, change);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].contains(reason), "{found:?}");
    };
    change(&|record| record.commit.push('0'), "another commit");
    change(&|record| record.os = String::from("linux"), "the system of");
    change(&|record| record.strict = false, "without --strict");
    change(
        &|record| {
            record
                .checks
                .push((String::from("clippy"), PASSED.to_owned()));
        },
        "not of its parts",
    );
    // A record that cannot be read, and an artifact of no job on the system.
    let mut files = uploaded("ubuntu-24.04");
    files.insert(JOBS[6].file(RECORD), String::from("{}"));
    files.insert(JOBS[0].file(RECORD), String::from("{}"));
    let found = judged("ubuntu-24.04", &files);
    assert_eq!(found.len(), 2, "{found:#?}");
    assert!(found[0].contains("is of no job on ubuntu-24.04"));
    assert!(found[1].contains("cannot be read"));
}
