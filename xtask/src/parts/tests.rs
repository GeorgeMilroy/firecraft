//! That the parts together are the whole, and that nothing passes for want of a report.

use std::cell::RefCell;
use std::collections::BTreeMap;

use super::{
    DOWNLOADS, FAILED, JOBS, Job, Judged, NOT_APPLICABLE, NOT_RUN, PASSED, Part, RECORD, Record,
    coverage, image_of, judge, label, os_of, planned, reports_in,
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
    // Each system has one image, so a record can name it from the system it was made on.
    for job in JOBS {
        assert_eq!(image_of(os_of(job.image).unwrap()), Some(job.image));
    }
    assert_eq!(image_of("solaris"), None);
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
    let sorted = |image: &str, files: &BTreeMap<String, String>| {
        let mut found = reports_in(image, &folders(files), &|path| files.get(path).cloned());
        found.sort_unstable();
        found
    };
    let found = sorted("windows-2025", &downloaded(&uploaded("windows-2025")));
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
    // The reports of a single artifact, which lie in no folder of its name, are found too, and
    // only those of the job it is of.
    let single = downloaded(&only(&JOBS[4]));
    let at = |profile: &str| format!("target/parts/target/nextest/{profile}/junit.xml");
    assert_eq!(
        sorted("macos-15", &single),
        [
            ("ci", at("ci")),
            ("e2e", at("e2e")),
            ("keychain", at("keychain")),
        ]
    );
    // Nothing is read as the report of a job on another system, or of none.
    assert_eq!(sorted("ubuntu-24.04", &single), []);
}

const COMMIT: &str = "3e9f4c252c829a3eee70f1cda374c71c0043077b";

/// A file of `job`'s artifact in a folder of the artifact's name.
fn file(job: &Job, path: &str) -> String {
    format!("{DOWNLOADS}/{}/{path}", job.artifact())
}

/// `files` as the pinned download action leaves them: each artifact in a folder of its name, but
/// the files of a single one straight in the download folder.
fn downloaded(files: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let artifacts = folders(files);
    let [single] = artifacts.as_slice() else {
        return files.clone();
    };
    files
        .iter()
        .map(|(path, text)| (path.replacen(&format!("/{single}/"), "/", 1), text.clone()))
        .collect()
}

/// The names in the download folder.
fn folders(files: &BTreeMap<String, String>) -> Vec<String> {
    let mut folders: Vec<String> = files
        .keys()
        .filter_map(|path| path.split('/').nth(2).map(str::to_owned))
        .collect();
    folders.dedup();
    folders
}

/// What is uploaded when only `job` of its system reaches its end.
fn only(job: &Job) -> BTreeMap<String, String> {
    let mut files = uploaded(job.image);
    files.retain(|path, _| path.starts_with(&file(job, "")));
    files
}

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
                if bound { NOT_APPLICABLE } else { PASSED },
            ));
            if let Some((_, profile)) = REPORTS.iter().find(|(writes, _)| writes == row)
                && !bound
            {
                files.insert(
                    file(job, &junit_path(profile)),
                    String::from("<testsuites/>"),
                );
            }
        }
        let record = Record {
            image: image.to_owned(),
            parts: label(job.parts),
            commit: COMMIT.to_owned(),
            os: os.to_owned(),
            strict: true,
            checks,
        };
        files.insert(file(job, RECORD), record.to_json().to_string());
    }
    files
}

fn judged(image: &str, files: &BTreeMap<String, String>) -> Vec<String> {
    judged_by(JOBS, image, &downloaded(files))
}

/// The findings when the download folder holds exactly `files`.
fn judged_by(jobs: &[Job], image: &str, files: &BTreeMap<String, String>) -> Vec<String> {
    let os = os_of(image).unwrap();
    judge(&Judged {
        image,
        jobs,
        rows: &rows(),
        reports: REPORTS,
        commit: COMMIT,
        folders: &folders(files),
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

#[test]
fn exactly_the_jobs_without_an_artifact_are_named_however_many_there_are() {
    covers!("QA-093", "QA-030");
    let missing = |job: &Job| {
        format!(
            "the job `{}` on {} left no record of its checks: it did not finish, was cancelled or \
             got no machine",
            label(job.parts),
            job.image
        )
    };
    for image in CHECKS_MATRIX {
        let jobs: Vec<&Job> = JOBS.iter().filter(|job| job.image == *image).collect();
        // Every choice of the system's jobs, from none to all (two on macOS and Linux, four on
        // Windows): what the others left is judged, and passes.
        for choice in 0..1_usize << jobs.len() {
            let (mut files, mut wanted) = (uploaded(image), Vec::new());
            for (at, job) in jobs.iter().enumerate() {
                if choice & (1 << at) == 0 {
                    files.retain(|path, _| !path.starts_with(&file(job, "")));
                    wanted.push(missing(job));
                }
            }
            assert_eq!(judged(image, &files), wanted, "{image}: {choice:b}");
        }
    }
    // A system whose checks one job runs always has a single artifact, and can pass.
    let whole = [Job {
        image: "windows-2025",
        parts: &[
            Part::Static,
            Part::Tests,
            Part::Contracts,
            Part::Browser,
            Part::Desktop,
        ],
    }];
    let mut files = BTreeMap::new();
    let mut checks = Vec::new();
    for (path, text) in uploaded("windows-2025") {
        let at = path.splitn(4, '/').nth(3).unwrap();
        if at == RECORD {
            checks.extend(Record::parse(&text).unwrap().checks);
        } else {
            files.insert(format!("{DOWNLOADS}/{at}"), text);
        }
    }
    let record = Record {
        image: whole[0].image.to_owned(),
        parts: label(whole[0].parts),
        commit: COMMIT.to_owned(),
        os: String::from("windows"),
        strict: true,
        checks,
    };
    files.insert(
        format!("{DOWNLOADS}/{RECORD}"),
        record.to_json().to_string(),
    );
    assert_eq!(
        judged_by(&whole, "windows-2025", &files),
        Vec::<String>::new()
    );
}

#[test]
fn a_single_artifact_counts_only_for_the_job_its_record_names() {
    covers!("QA-093", "QA-030");
    let job = &JOBS[4];
    let single = downloaded(&only(job));
    let record = format!("{DOWNLOADS}/{RECORD}");
    // No record, an unreadable one, one of another system's job, and one of parts no job runs.
    let changed = |text: Option<String>| {
        let mut files = single.clone();
        files.remove(&record);
        files.extend(text.map(|text| (record.clone(), text)));
        judged_by(JOBS, "macos-15", &files)
    };
    let edited = |change: &dyn Fn(&mut Record)| {
        let mut edited = Record::parse(&single[&record]).unwrap();
        change(&mut edited);
        changed(Some(edited.to_json().to_string()))
    };
    for (found, reason) in [
        (changed(None), "holds no record of its checks"),
        (changed(Some(String::from("{}"))), "cannot be read"),
        (
            edited(&|record| record.image = String::from("ubuntu-24.04")),
            "is of the job `static+tests+contracts` on ubuntu-24.04, which is no job on macos-15",
        ),
        (
            edited(&|record| record.parts = String::from("static")),
            "is of the job `static` on macos-15, which is no job on macos-15",
        ),
    ] {
        assert!(found[0].contains(reason), "{reason}: {found:#?}");
        // No job of the system is taken to have left it.
        assert_eq!(found.len(), 3, "{found:#?}");
        assert!(
            found[1..]
                .iter()
                .all(|line| line.contains("left no record"))
        );
    }
    // A record that names the system's other job has none of that job's checks.
    let other = edited(&|record| record.parts = label(JOBS[5].parts));
    assert!(
        other
            .iter()
            .any(|line| line.contains("`browser+desktop` did not run its check")),
        "{other:#?}"
    );
    // The action never leaves an artifact's folder beside the files of a single one.
    let mut both = single.clone();
    both.extend(only(&JOBS[5]));
    let found = judged_by(JOBS, "macos-15", &both);
    assert!(
        found[0].contains("the artifact ci-report-macos-15-browser+desktop is of no job"),
        "{found:#?}"
    );
}

#[test]
fn a_record_in_the_folder_of_another_job_fails() {
    covers!("QA-093");
    for job in JOBS {
        let parts = with_record(job, &|record| record.parts = String::from("static"));
        let image = with_record(job, &|record| record.image = String::from("macos-26"));
        for (found, of) in [
            (parts, format!("`static` on {}", job.image)),
            (image, format!("`{}` on macos-26", label(job.parts))),
        ] {
            assert_eq!(
                found,
                [format!(
                    "the artifact {} holds the record of another job, {of}",
                    job.artifact()
                )]
            );
        }
    }
}

#[test]
fn no_text_of_a_record_or_a_folder_name_starts_a_line_of_the_output() {
    covers!("QA-093");
    let forged = "x\n::notice title=forged::text\r::error::end";
    let one_line = |found: &[String]| {
        assert!(!found.is_empty());
        for problem in found {
            assert!(!problem.contains(['\n', '\r']), "{problem:?}");
        }
        assert!(
            found.iter().any(|line| line.contains(r"x\n::notice")),
            "{found:#?}"
        );
    };
    let job = &JOBS[0];
    one_line(&with_record(job, &|record| {
        record.image = forged.to_owned()
    }));
    one_line(&with_record(job, &|record| {
        record.parts = forged.to_owned()
    }));
    one_line(&with_record(job, &|record| {
        record.checks.push((forged.to_owned(), PASSED));
    }));
    // A result that is none of the known words, which a record made here cannot hold.
    for key in ["name", "result"] {
        let mut files = uploaded(job.image);
        let path = file(job, RECORD);
        let mut json: serde_json::Value = serde_json::from_str(&files[&path]).unwrap();
        json["checks"][0]["result"] = "unknown".into();
        json["checks"][0][key] = forged.into();
        files.insert(path, json.to_string());
        one_line(&judged(job.image, &files));
    }
    // The same in a single artifact, and the name of a folder.
    let mut single = downloaded(&only(job));
    let text = single.get_mut(&format!("{DOWNLOADS}/{RECORD}")).unwrap();
    let mut record = Record::parse(text).unwrap();
    record.parts = forged.to_owned();
    *text = record.to_json().to_string();
    one_line(&judged_by(JOBS, job.image, &single));
    let mut files = uploaded(job.image);
    files.insert(format!("{DOWNLOADS}/{forged}/file"), String::new());
    one_line(&judged(job.image, &files));
    // The commit and the system are compared and never shown.
    for found in [
        with_record(job, &|record| record.commit = forged.to_owned()),
        with_record(job, &|record| record.os = forged.to_owned()),
    ] {
        assert_eq!(found.len(), 1);
        assert!(!found[0].contains("forged"), "{found:?}");
    }
}

#[test]
fn only_the_known_words_are_results() {
    covers!("QA-093");
    let job = &JOBS[0];
    let record = &uploaded(job.image)[&file(job, RECORD)];
    let with = |result: serde_json::Value| {
        let mut json: serde_json::Value = serde_json::from_str(record).unwrap();
        json["checks"][0]["result"] = result;
        Record::parse(&json.to_string())
    };
    for known in [PASSED, FAILED, NOT_RUN, NOT_APPLICABLE] {
        assert_eq!(with(known.into()).unwrap().checks[0].1, known);
    }
    for unknown in ["", "Passed", "passed ", "failed", "skipped"] {
        assert!(
            with(unknown.into())
                .unwrap_err()
                .contains("the unknown result")
        );
    }
    assert!(with(true.into()).is_err());
}

/// The findings when the record of `job` is changed by `change`.
fn with_record(job: &Job, change: &dyn Fn(&mut Record)) -> Vec<String> {
    let mut files = uploaded(job.image);
    let path = file(job, RECORD);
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
            for result in [FAILED, NOT_RUN] {
                let found = with_record(job, &|record| record.checks[at].1 = result);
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
        record.checks[0].1 = NOT_APPLICABLE;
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
            record.checks.push((String::from("clippy"), PASSED));
        },
        "not of its parts",
    );
    // A record that cannot be read, and an artifact of no job on the system.
    let mut files = uploaded("ubuntu-24.04");
    files.insert(file(&JOBS[6], RECORD), String::from("{}"));
    files.insert(file(&JOBS[0], RECORD), String::from("{}"));
    let found = judged("ubuntu-24.04", &files);
    assert_eq!(found.len(), 2, "{found:#?}");
    assert!(found[0].contains("is of no job on ubuntu-24.04"));
    assert!(found[1].contains("cannot be read"));
}
