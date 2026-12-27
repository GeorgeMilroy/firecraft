//! `cargo xtask durations <jobs.json> <job>...`: how long the jobs of one workflow run took,
//! against the target of QA-092 (the required pull-request checks finish within 20 minutes at
//! the median), printed and, in a workflow, made a public notice that can be read without signing
//! in.
//!
//! `<jobs.json>` is what GitHub's REST API "List jobs for a workflow run attempt" returns for the
//! run itself, one page or several pages one after another (`gh api --paginate`). Each `<job>`
//! names a job the checks wait for, as the workflow calls it: a job of that name, or any job of a
//! reusable workflow it calls (GitHub names those `<job> / <called job>`). The checks' duration
//! is the time from the first of those jobs being queued to the last one finishing.
//!
//! What it cannot see: a job still running when the file was read (it is left out and counted),
//! the time before the run's first job was queued, a re-run's earlier attempts, and other runs.
//! One run is not a median: the median needs the durations of many runs, which this command
//! reports one at a time. It reports and never judges: a run over the target does not fail.

use serde_json::Value;

use crate::annotations;
use crate::date::Date;

/// The target of QA-092, in seconds.
pub const TARGET_SECONDS: i64 = 20 * 60;

/// One job of the run, as the API reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub name: String,
    pub conclusion: String,
    /// Seconds since 1970 when the job was queued, started and completed.
    pub created: i64,
    pub started: Option<i64>,
    pub completed: Option<i64>,
}

/// Seconds since 1970 of a time written `YYYY-MM-DDTHH:MM:SSZ`, as the API writes them.
pub fn timestamp(text: &str) -> Option<i64> {
    let (date, time) = text.split_once('T')?;
    let time = time.strip_suffix('Z')?;
    let days = Date::parse("1970-01-01")?.days_until(Date::parse(date)?);
    let mut parts = time.split(':');
    let mut field = |limit: i64| -> Option<i64> {
        let part = parts.next()?;
        if part.len() != 2 || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        part.parse::<i64>().ok().filter(|value| *value < limit)
    };
    let (hours, minutes, seconds) = (field(24)?, field(60)?, field(61)?);
    if parts.next().is_some() {
        return None;
    }
    days.checked_mul(86_400)?
        .checked_add(hours.checked_mul(3_600)?)?
        .checked_add(minutes.checked_mul(60)?)?
        .checked_add(seconds)
}

/// The jobs of every page in `text`.
pub fn parse(text: &str) -> Result<Vec<Job>, String> {
    let mut jobs = Vec::new();
    let mut pages = 0_usize;
    for page in serde_json::Deserializer::from_str(text).into_iter::<Value>() {
        let page = page.map_err(|error| format!("the jobs are not JSON: {error}"))?;
        let Some(list) = page.get("jobs").and_then(Value::as_array) else {
            return Err(String::from("a page of the jobs has no `jobs` list"));
        };
        pages = pages.saturating_add(1);
        for job in list {
            let text = |key: &str| job.get(key).and_then(Value::as_str);
            let time = |key: &str| text(key).and_then(timestamp);
            let name = text("name").ok_or("a job has no name")?;
            let created = time("created_at")
                .ok_or_else(|| format!("the job `{name}` has no time it was queued"))?;
            jobs.push(Job {
                name: name.to_owned(),
                conclusion: text("conclusion")
                    .or_else(|| text("status"))
                    .unwrap_or("unknown")
                    .to_owned(),
                created,
                started: time("started_at"),
                completed: time("completed_at"),
            });
        }
    }
    if pages == 0 {
        return Err(String::from("the file of jobs is empty"));
    }
    Ok(jobs)
}

/// `seconds` as `N min SS s`.
pub fn minutes(seconds: i64) -> String {
    let seconds = seconds.max(0);
    format!(
        "{} min {:02} s",
        seconds.div_euclid(60),
        seconds.rem_euclid(60)
    )
}

/// Whether the job `name` is one of `counted`, or a job of the reusable workflow one of them calls.
fn is_counted(name: &str, counted: &[&str]) -> bool {
    counted.iter().any(|wanted| {
        name == *wanted
            || name
                .strip_prefix(wanted)
                .is_some_and(|rest| rest.starts_with(" / "))
    })
}

/// The report: a first line on the checks as a whole against the target, then one line per
/// counted job, longest first. An error when no finished job is counted.
pub fn report(jobs: &[Job], counted: &[&str]) -> Result<Vec<String>, String> {
    let mine: Vec<&Job> = jobs
        .iter()
        .filter(|job| is_counted(&job.name, counted))
        .collect();
    let finished: Vec<(&Job, i64)> = mine
        .iter()
        .filter_map(|job| job.completed.map(|completed| (*job, completed)))
        .collect();
    let (Some(first), Some(last)) = (
        mine.iter().map(|job| job.created).min(),
        finished.iter().map(|(_, completed)| *completed).max(),
    ) else {
        return Err(format!(
            "no finished job of this run is one of {}",
            counted.join(", ")
        ));
    };
    let total = last.saturating_sub(first);
    let verdict = if total > TARGET_SECONDS {
        format!(
            "over the target by {}",
            minutes(total.saturating_sub(TARGET_SECONDS))
        )
    } else {
        String::from("within the target")
    };
    let unfinished = mine.len().saturating_sub(finished.len());
    let mut lines = vec![format!(
        "The checks took {} from the first job queued to the last one finished, against a \
         target of {} at the median (QA-092): {verdict}. One run is not a median.{}",
        minutes(total),
        minutes(TARGET_SECONDS),
        if unfinished == 0 {
            String::new()
        } else {
            format!(" {unfinished} job(s) had not finished and are left out.")
        }
    )];
    let mut rows: Vec<(i64, String)> = finished
        .iter()
        .map(|(job, completed)| {
            let started = job.started.unwrap_or(job.created);
            let ran = completed.saturating_sub(started);
            let waited = started.saturating_sub(job.created);
            (
                ran,
                format!(
                    "{}: ran {}, queued {} before it, {}{}",
                    job.name,
                    minutes(ran),
                    minutes(waited),
                    job.conclusion,
                    if completed.saturating_sub(first) > TARGET_SECONDS {
                        "; finished after the target"
                    } else {
                        ""
                    }
                ),
            )
        })
        .collect();
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    lines.extend(rows.into_iter().map(|(_, line)| line));
    Ok(lines)
}

/// `cargo xtask durations <jobs.json> <job>...`.
pub fn run(args: &[&str]) -> Result<(), String> {
    let [file, counted @ ..] = args else {
        return Err(String::from(
            "usage: cargo xtask durations <jobs.json> <job>...",
        ));
    };
    if counted.is_empty() {
        return Err(String::from(
            "usage: cargo xtask durations <jobs.json> <job>...",
        ));
    }
    let text =
        std::fs::read_to_string(file).map_err(|error| format!("cannot read {file}: {error}"))?;
    let lines = report(&parse(&text)?, counted)?;
    for line in &lines {
        println!("{line}");
    }
    annotations::defer_notice("Duration of the checks (QA-092)", &lines.join("\n"));
    Ok(())
}
