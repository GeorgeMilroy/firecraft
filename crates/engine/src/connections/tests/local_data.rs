//! What FireCraft keeps for itself about a connection, through the engine on the fakes of the
//! ports: the names its listings saw (UX-026), its usage history written once a minute and at
//! the end of a day (PRD-051, PRD-052, FS-144).

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: times of a few days and counts of a few thousand"
)]

use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

use firecraft_model::{Category, Error, UtcTime};
use firecraft_ports::fakes::{FakeKvStore, block_on};
use firecraft_ports::{BoxFuture, Clock as _, LocalTimeFormat};
use firecraft_store::queries::KnownName;
use firecraft_store::records::{ConnectionRecord, Environment, Method, RecordId};
use firecraft_store::usage::{Apart, Source, UsageCount, UsageDay};
use firecraft_store::workspace::Service;
use firecraft_testkit::covers;
use serde_json::{Value, json};

use super::{Rig, WITH_VAULT, id_of, rig};
use crate::Caller;
use crate::firestore::ListingsOf;
use crate::local::background::{MAX_DAY_PATHS, add_count};
use crate::meter::{
    Caused, Figures, PathKey, Service as MeteredService, Source as MeteredSource, Tally,
};

const MINUTE: Duration = Duration::from_secs(60);

/// A system whose time zone is a fixed number of minutes east of UTC.
struct Zone(i32);

impl LocalTimeFormat for Zone {
    fn offset_minutes(&self, _at: UtcTime) -> Option<i32> {
        Some(self.0)
    }

    fn clock_hours(&self) -> Option<firecraft_ports::ClockHours> {
        None
    }
}

/// A system whose clocks change once, from the first number of minutes east of UTC to the second.
struct Changing(UtcTime, [i32; 2]);

impl LocalTimeFormat for Changing {
    fn offset_minutes(&self, at: UtcTime) -> Option<i32> {
        Some(self.1[usize::from(at >= self.0)])
    }

    fn clock_hours(&self) -> Option<firecraft_ports::ClockHours> {
        None
    }
}

impl Rig {
    pub(super) fn emulator(&self) -> String {
        id_of(
            &self
                .run(
                    "connections.add_emulator",
                    &json!({ "project_id": "demo-local", "firestore": "127.0.0.1:8080" }),
                )
                .unwrap(),
        )
    }

    pub(super) fn token(&self) -> String {
        id_of(&self.add_token(&json!({})))
    }

    /// `reads` documents read on `connection` at `path`, as the Firestore commands report them.
    pub(super) fn read(&self, connection: &str, emulator: bool, path: &str, reads: u64) {
        self.read_at(connection, emulator, PathKey::Path(path.to_owned()), reads);
    }

    /// [`Rig::read`], at a path or a collection group.
    fn read_at(&self, connection: &str, emulator: bool, path: PathKey, reads: u64) {
        self.engine.local().net().meter.report(
            &Caused {
                connection: connection.to_owned(),
                database: String::from("(default)"),
                service: MeteredService::Firestore,
                emulator,
                tab: None,
                source: MeteredSource::Interactive,
                path,
            },
            &Figures {
                exact: Tally {
                    reads,
                    ..Tally::default()
                },
                estimated: Tally::default(),
                at_least: false,
            },
        );
    }

    fn history(&self, period: &str) -> Value {
        self.run("usage.history.get", &json!({ "period": period }))
            .unwrap()
    }

    /// Lets the clock run for `duration`, and every write that comes due run.
    pub(super) fn wait(&self, duration: Duration) {
        self.clock.advance(duration);
        self.spawner.run_until_stalled();
    }

    fn set(&self, key: &str, value: &Value) {
        self.confirmed("settings.set", &json!({ "key": key, "value": value }), key)
            .unwrap();
    }
}

/// The emulator connection `id` when it reached `project`.
pub(super) fn reached(id: &str, project: &str) -> ListingsOf {
    ListingsOf::of(&ConnectionRecord::new(
        RecordId::parse(id).unwrap(),
        String::from("Demo"),
        project.to_owned(),
        Method::Emulator,
        Environment::Local,
        None,
        None,
    ))
}

fn reads_of(history: &Value, connection: &str) -> u64 {
    history["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["connection"] == connection)
        .map_or(0, |row| row["totals"]["reads"].as_u64().unwrap())
}

/// The names of a listing are written with the time they were seen, read back for completion
/// under a prefix, at most twenty, and with no request (UX-026, UX-316).
#[test]
fn the_names_a_listing_saw_are_kept_and_listed_for_completion() {
    covers!("UX-359", "LOC-041");
    let rig = rig();
    let id = rig.emulator();
    let connection = RecordId::parse(&id).unwrap();
    let seen = |database: &str, path: &str| KnownName {
        connection_id: connection.clone(),
        database_id: database.to_owned(),
        path: path.to_owned(),
        last_seen: 1_766_102_400_000,
    };
    let background = &rig.engine.local().background;
    background.remember_names(
        reached(&id, "demo-local"),
        vec![seen("(default)", ""), seen("orders-db", "")],
    );
    // An answer asked of the project the connection reached before is not kept (LOC-041).
    background.remember_names(
        reached(&id, "demo-before"),
        vec![seen("(default)", "products-before")],
    );
    background.remember_names(
        reached(&id, "demo-local"),
        (0..25)
            .map(|n| seen("(default)", &format!("users/u{n:02}/orders")))
            .chain([seen("(default)", "products")])
            .collect(),
    );
    rig.spawner.run_until_stalled();
    let before = rig.google.received().len();
    let databases = rig
        .run("known_names.list", &json!({ "connection": id }))
        .unwrap();
    assert_eq!(
        databases["names"],
        json!([
            { "database": "(default)", "path": "", "last_seen": 1_766_102_400_000_i64 },
            { "database": "orders-db", "path": "", "last_seen": 1_766_102_400_000_i64 },
        ])
    );
    let under = rig
        .run(
            "known_names.list",
            &json!({ "connection": id, "database": "(default)", "prefix": "users/" }),
        )
        .unwrap();
    assert_eq!(under["names"].as_array().unwrap().len(), 20);
    assert_eq!(under["more"], true);
    assert_eq!(under["names"][0]["path"], "users/u00/orders");
    let products = rig
        .run(
            "known_names.list",
            &json!({ "connection": id, "database": "(default)", "prefix": "pro" }),
        )
        .unwrap();
    assert_eq!(products["names"][0]["path"], "products");
    assert_eq!(products["more"], false);
    assert_eq!(rig.google.received().len(), before, "no request was sent");
}

/// A write of names that fails is logged without the names and fails nothing (UX-026).
#[test]
fn a_write_of_names_that_fails_is_logged_without_them() {
    covers!("SEC-091");
    let rig = rig();
    let id = rig.emulator();
    rig.source.kv.faults().fail_next(
        FakeKvStore::WRITE,
        Error::new(
            Category::Internal,
            firecraft_model::error_code!("test.write_failed"),
        ),
    );
    rig.engine.local().background.remember_names(
        reached(&id, "demo-local"),
        vec![KnownName {
            connection_id: RecordId::parse(&id).unwrap(),
            database_id: String::from("(default)"),
            path: String::from("secret-collection-name"),
            last_seen: 1,
        }],
    );
    rig.spawner.run_until_stalled();
    let logged = rig.logged();
    assert!(logged.contains("known names not saved"), "{logged}");
    assert!(!logged.contains("secret-collection-name"), "{logged}");
    let listed = rig
        .run(
            "known_names.list",
            &json!({ "connection": id, "database": "(default)" }),
        )
        .unwrap();
    assert_eq!(listed["names"], json!([]));
}

/// The counts are written once a minute, each to the day it was taken in: a zone east and one
/// west of UTC each start a new day at their own midnight (PRD-051, ARC-072).
#[test]
fn the_usage_history_is_written_each_minute_to_the_day_of_its_time_zone() {
    covers!("PRD-051", "ARC-072");
    // 2025-12-19T00:00:00Z: in UTC+01:00 one in the morning, in UTC-05:00 seven in the evening
    // of the 18th.
    for (offset, before_midnight, first_day, second_day) in [
        (
            60,
            Duration::from_secs(23 * 3600 - 30),
            "2025-12-19",
            "2025-12-20",
        ),
        (
            -300,
            Duration::from_secs(5 * 3600 - 30),
            "2025-12-18",
            "2025-12-19",
        ),
    ] {
        let rig = rig();
        rig.engine.set_time_format(Arc::new(Zone(offset)));
        let id = rig.token();
        // Thirty seconds before midnight in that zone.
        rig.wait(before_midnight);
        rig.read(&id, false, "users", 3);
        // The next write comes at the last millisecond of the day: the counts are that day's.
        rig.wait(Duration::from_secs(30));
        rig.read(&id, false, "users", 5);
        rig.wait(MINUTE);
        let today = rig.history("today");
        assert_eq!(today["to"], second_day, "{offset}");
        assert_eq!(reads_of(&today, &id), 5, "{offset}");
        let yesterday = rig.history("yesterday");
        assert_eq!(yesterday["from"], first_day, "{offset}");
        assert_eq!(reads_of(&yesterday, &id), 3, "{offset}");
        let week = rig.history("last_7_days");
        assert_eq!(reads_of(&week, &id), 8, "{offset}");
        assert_eq!(week["longer_than_kept"], false);
        assert_eq!(week["session_only"], false);
        // What was written is read by the next run of the program.
        let rig = rig.restarted(&WITH_VAULT);
        rig.clock.advance(Duration::from_secs(24 * 3600));
        assert_eq!(reads_of(&rig.history("last_7_days"), &id), 8, "{offset}");
    }
}

/// Emulator counts are kept apart from real projects', with each source and path; a period
/// longer than what is kept says so (FS-144, PRD-051, PRD-052).
#[test]
fn emulator_counts_are_apart_and_a_longer_period_says_what_is_kept() {
    covers!("PRD-052", "PRD-051");
    let rig = rig();
    let real = rig.token();
    let emulator = rig.emulator();
    rig.read(&real, false, "users/alice/orders", 2);
    rig.read(&emulator, true, "users", 7);
    rig.wait(MINUTE);
    let today = rig.history("today");
    assert_eq!(today["billed"]["reads"], 2);
    assert_eq!(today["emulator"]["reads"], 7);
    let row = today["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["connection"] == emulator)
        .unwrap()
        .clone();
    assert_eq!(row["emulator"], true);
    assert_eq!(
        row["resources"][0]["paths"],
        json!([{ "path": "users", "collection_group": false, "source": "interactive", "totals": { "reads": 7, "writes": 0, "deletes": 0, "bytes": 0, "estimated_reads": 0, "at_least": false, "failed": 0, "unknown": 0 } }])
    );
    rig.set("retention.usage_history_days", &json!(7));
    let month = rig.history("last_30_days");
    assert_eq!(month["kept_days"], 7);
    assert_eq!(month["longer_than_kept"], true);
}

/// Every day of a period is given, with counts or without, and one of them can be broken down
/// alone; a day outside the period is refused (PRD-051, PRD-052).
#[test]
fn a_period_gives_each_of_its_days_and_breaks_one_of_them_down() {
    covers!("PRD-051", "PRD-052");
    let rig = rig();
    let id = rig.token();
    let emulator = rig.emulator();
    rig.read(&id, false, "users", 3);
    rig.wait(MINUTE);
    rig.wait(Duration::from_secs(2 * 24 * 3600));
    rig.read(&id, false, "orders", 5);
    rig.read(&emulator, true, "orders", 9);
    let week = rig.history("last_7_days");
    let days: Vec<_> = week["days"].as_array().unwrap().iter().collect();
    assert_eq!(days.len(), 7);
    assert_eq!(
        (&days[0]["day"], &days[6]["day"]),
        (&week["to"], &week["from"])
    );
    let reads: Vec<_> = (days.iter().map(|day| &day["billed"]["reads"])).collect();
    assert_eq!(reads, [5, 0, 3, 0, 0, 0, 0]);
    assert_eq!(days[0]["emulator"]["reads"], 9);
    // The emulator's database is none of those that Google bills.
    let database = json!([{ "connection": id, "resource": "(default)" }]);
    assert_eq!(
        [&days[0]["databases"], &days[2]["databases"]],
        [&database; 2]
    );
    assert_eq!(days[1]["databases"], json!([]));
    assert_eq!(week["billed"]["reads"], 8);

    let one = json!({ "period": "last_7_days", "day": days[2]["day"] });
    let one = rig.run("usage.history.get", &one).unwrap();
    assert_eq!(one["days"], week["days"]);
    assert_eq!(one["day"], days[2]["day"]);
    assert_eq!(one["billed"]["reads"], 3);
    let paths = &one["connections"][0]["resources"][0]["paths"];
    assert_eq!(
        (&paths[0]["path"], paths.as_array().unwrap().len()),
        (&json!("users"), 1)
    );

    for day in ["2024-01-01", "yesterday", ""] {
        let asked = json!({ "period": "last_7_days", "day": day });
        let refused = rig.run("usage.history.get", &asked).unwrap_err();
        assert_eq!(refused.code().as_str(), "usage.day_not_in_period", "{day}");
    }
}

/// On the 20th the clocks go forward or back at two in the morning, so that it has 23 or 25 hours.
/// It is one day of the period all the same, at every hour of the days after it, and the days
/// together are the total.
#[test]
fn a_day_on_which_the_clocks_change_is_one_day_of_the_period() {
    covers!("PRD-051", "ARC-072");
    for offsets in [[0, 60], [60, 0]] {
        let rig = rig();
        // The clock begins at 2025-12-19T00:00:00Z.
        let change = rig.clock.now_utc().millis_since_epoch() + 26 * 3_600_000;
        let zone = Changing(UtcTime::from_millis_since_epoch(change), offsets);
        rig.engine.set_time_format(Arc::new(zone));
        let id = rig.token();
        rig.wait(Duration::from_secs(12 * 3600));
        rig.read(&id, false, "users", 1);
        rig.wait(Duration::from_secs(24 * 3600));
        rig.read(&id, false, "users", 20);
        // To the first minutes of the 21st.
        let now = rig.clock.now_utc().millis_since_epoch() + i64::from(offsets[1]) * 60_000;
        let midnight = 86_400_000 - now.rem_euclid(86_400_000);
        rig.wait(Duration::from_millis(u64::try_from(midnight).unwrap()));
        rig.wait(MINUTE);
        rig.read(&id, false, "users", 300);
        for hour in 0..24 {
            let week = rig.history("last_7_days");
            let days = week["days"].as_array().unwrap();
            let named: Vec<_> = days
                .iter()
                .map(|day| day["day"].as_str().unwrap())
                .collect();
            let [today, changed, before, ..] = named[..] else {
                panic!("{named:?}");
            };
            assert_eq!(
                [today, changed, before],
                ["2025-12-21", "2025-12-20", "2025-12-19"],
                "{offsets:?}, hour {hour}"
            );
            assert_eq!(days.len(), 7);
            let reads = days
                .iter()
                .map(|day| day["billed"]["reads"].as_u64().unwrap());
            assert_eq!(reads.clone().take(3).collect::<Vec<_>>(), [300, 20, 1]);
            assert_eq!(week["billed"]["reads"], reads.sum::<u64>());
            let yesterday = rig.history("yesterday");
            assert_eq!(yesterday["from"], "2025-12-20", "{offsets:?}, hour {hour}");
            assert_eq!(reads_of(&yesterday, &id), 20);
            if hour < 23 {
                rig.wait(Duration::from_secs(3600));
            }
        }
    }
}

/// Clearing the family in Settings takes the counts that are not written yet as well, as
/// `usage.history.clear` does (PRD-051).
#[test]
fn clearing_the_family_leaves_no_count_that_was_not_written_yet() {
    covers!("PRD-051", "LOC-042");
    let rig = rig();
    let id = rig.token();
    rig.read(&id, false, "users", 3);
    rig.wait(MINUTE);
    rig.read(&id, false, "users", 5);
    let family = json!({ "family": "usage_history" });
    rig.confirmed("data.clear", &family, "usage_history")
        .unwrap();
    assert_eq!(rig.history("today")["billed"]["reads"], 0);
    rig.wait(MINUTE);
    assert_eq!(rig.history("today")["billed"]["reads"], 0);
}

/// What is an estimate, what is at least what it shows, and the writes that are counted apart
/// are kept as the meter had them, before and after they are saved (FS-140 to FS-142).
#[test]
fn the_history_keeps_estimates_and_the_writes_counted_apart() {
    covers!("PRD-051", "FS-140", "FS-141", "FS-142");
    let rig = rig();
    let id = rig.token();
    rig.engine.local().net().meter.report(
        &Caused {
            connection: id,
            database: String::from("(default)"),
            service: MeteredService::Firestore,
            emulator: false,
            tab: None,
            source: MeteredSource::Interactive,
            path: PathKey::Path(String::from("users")),
        },
        &Figures {
            exact: Tally {
                reads: 10,
                writes: 4,
                deletes: 1,
                failed: 2,
                unknown: 1,
            },
            estimated: Tally {
                reads: 3,
                ..Tally::default()
            },
            at_least: true,
        },
    );
    for written in [false, true] {
        if written {
            rig.wait(MINUTE);
        }
        assert_eq!(
            rig.history("today")["billed"],
            json!({
                "reads": 13, "writes": 4, "deletes": 1, "bytes": 0, "estimated_reads": 3,
                "at_least": true, "failed": 2, "unknown": 1
            }),
            "{written}"
        );
    }
}

/// The history keeps the label each count was made with, whatever the connection is now, before
/// and after it is written (FS-144); and a collection group's reads apart from those of the root
/// collection of the same ID (PRD-052).
#[test]
fn the_history_keeps_a_counts_label_and_a_collection_group_apart() {
    covers!("PRD-052");
    let rig = rig();
    let id = rig.emulator();
    // Made while the connection was a real project's.
    rig.read(&id, false, "users", 500);
    rig.read_at(&id, false, PathKey::Group(String::from("users")), 40);
    rig.read(&id, true, "users", 1);
    for written in [false, true] {
        if written {
            rig.wait(MINUTE);
        }
        let today = rig.history("today");
        assert_eq!(today["billed"]["reads"], 540, "{written}");
        assert_eq!(today["emulator"]["reads"], 1, "{written}");
        let rows = today["connections"].as_array().unwrap();
        assert_eq!(rows.len(), 2, "{written}");
        let paths: Vec<_> = rows[0]["resources"][0]["paths"]
            .as_array()
            .unwrap()
            .iter()
            .map(|path| {
                (
                    path["path"].clone(),
                    path["collection_group"].clone(),
                    path["totals"]["reads"].clone(),
                )
            })
            .collect();
        assert_eq!(
            paths,
            [
                (json!("users"), json!(false), json!(500)),
                (json!("users"), json!(true), json!(40)),
            ],
            "{written}"
        );
    }
}

/// At most 1,000 distinct paths are kept per connection, database, service and day; the rest are
/// counted under "other paths" (PRD-052).
#[test]
fn a_day_keeps_a_thousand_paths_and_counts_the_rest_together() {
    covers!("PRD-052");
    let mut day = UsageDay {
        connection_id: RecordId::parse("11111111-1111-4111-8111-111111111111").unwrap(),
        service: Service::Firestore,
        resource: String::from("(default)"),
        day: String::from("2025-12-19"),
        counts: Vec::new(),
    };
    let count = |path: Option<String>, source| UsageCount {
        source,
        path,
        group: false,
        emulator: false,
        reads: 1,
        writes: 0,
        deletes: 0,
        bytes: 0,
        apart: Apart::default(),
    };
    for n in 0..MAX_DAY_PATHS {
        add_count(&mut day, count(Some(format!("c{n}")), Source::Interactive));
    }
    // A path the day holds is still counted on its own, from another source too.
    add_count(&mut day, count(Some(String::from("c7")), Source::Job));
    add_count(
        &mut day,
        count(Some(String::from("new-a")), Source::Interactive),
    );
    add_count(
        &mut day,
        count(Some(String::from("new-b")), Source::Interactive),
    );
    let other: Vec<&UsageCount> = day
        .counts
        .iter()
        .filter(|kept| kept.path.is_none())
        .collect();
    assert_eq!(other.len(), 1);
    assert_eq!(other[0].reads, 2);
    assert!(
        day.counts
            .iter()
            .any(|kept| kept.path.as_deref() == Some("c7") && kept.source == Source::Job)
    );
    let mut paths: Vec<&String> = day
        .counts
        .iter()
        .filter_map(|kept| kept.path.as_ref())
        .collect();
    paths.sort_unstable();
    paths.dedup();
    assert_eq!(paths.len(), MAX_DAY_PATHS);

    // Through the writer: a day that holds a thousand paths, saved by an earlier run, counts a
    // new path under "other paths".
    let rig = rig();
    let id = rig.token();
    for n in 0..MAX_DAY_PATHS {
        rig.read(&id, false, &format!("c{n}"), 1);
    }
    rig.wait(MINUTE);
    let rig = rig.restarted(&WITH_VAULT);
    rig.run("data.summary", &json!({})).unwrap();
    rig.read(&id, false, "one-more", 4);
    rig.wait(MINUTE);
    let today = rig.history("today");
    let paths = today["connections"][0]["resources"][0]["paths"]
        .as_array()
        .unwrap();
    assert_eq!(paths.len(), MAX_DAY_PATHS + 1);
    assert!(
        paths
            .iter()
            .any(|row| row["path"].is_null() && row["totals"]["reads"] == 4)
    );
}

/// A write that fails is logged and fails no request; its counts are written by the next
/// (PRD-051).
#[test]
fn a_failed_write_of_the_usage_history_is_logged_and_tried_again() {
    covers!("PRD-051");
    let rig = rig();
    let id = rig.token();
    rig.read(&id, false, "users", 3);
    rig.source.kv.faults().fail_next(
        FakeKvStore::WRITE,
        Error::new(
            Category::Internal,
            firecraft_model::error_code!("test.write_failed"),
        ),
    );
    rig.wait(MINUTE);
    assert!(rig.logged().contains("usage history not saved"));
    // Still counted, and written a minute later.
    assert_eq!(reads_of(&rig.history("today"), &id), 3);
    rig.wait(MINUTE);
    let rig = rig.restarted(&WITH_VAULT);
    assert_eq!(reads_of(&rig.history("today"), &id), 3);
}

/// Counts whose write is reported as failed after it reached the disk are not added a second time
/// (PRD-051).
#[test]
fn a_write_that_failed_after_it_was_saved_is_not_counted_twice() {
    covers!("PRD-051");
    let rig = rig();
    let id = rig.token();
    // The first write of all reserves the family's seals in a batch of its own; the fault is for
    // the batch that holds the counts.
    rig.read(&id, false, "users", 3);
    rig.wait(MINUTE);
    rig.read(&id, false, "users", 4);
    rig.source.kv.faults().fail_next(
        FakeKvStore::WRITE_UNCERTAIN,
        Error::new(
            Category::Internal,
            firecraft_model::error_code!("store.commit_failed"),
        ),
    );
    rig.wait(MINUTE);
    assert_eq!(reads_of(&rig.history("today"), &id), 7);
    rig.wait(MINUTE);
    let rig = rig.restarted(&WITH_VAULT);
    assert_eq!(reads_of(&rig.history("today"), &id), 7);
}

/// The days are counted in the time zone the settings say from the first count of a run on, for
/// what is written and for the first answer of `usage.history.get`, whether or not the settings
/// were read before (PRD-051, ARC-072).
#[test]
fn a_run_counts_its_days_in_the_chosen_time_zone_from_the_start() {
    covers!("PRD-051", "ARC-072");
    let rig = rig();
    let id = rig.token();
    rig.set("appearance.time_zone", &json!("utc"));
    // Midnight in UTC, still the day before in the system's time zone.
    let behind = || Arc::new(Zone(-300));
    let rig = rig.restarted(&WITH_VAULT);
    rig.engine.set_time_format(behind());
    let first = rig.history("today");
    assert_eq!(first["to"], "2025-12-19");

    // Written as the program ends, before anything asked for the settings.
    let rig = rig.restarted(&WITH_VAULT);
    rig.engine.set_time_format(behind());
    rig.run("data.summary", &json!({})).unwrap();
    rig.read(&id, false, "users", 7);
    block_on(rig.engine.finish()).unwrap();
    let rig = rig.restarted(&WITH_VAULT);
    let today = rig.history("today");
    assert_eq!(today["to"], "2025-12-19");
    assert_eq!(reads_of(&today, &id), 7);
}

/// A task that runs on as soon as it is woken, inside the call that wakes it: another thread at
/// the worst moment.
struct AtOnce(Mutex<Option<BoxFuture<'static, ()>>>);

impl AtOnce {
    /// Starts `task`, which waits for the store.
    fn start(task: BoxFuture<'static, ()>) -> Arc<Self> {
        let started = Arc::new(Self(Mutex::new(Some(task))));
        Arc::clone(&started).wake();
        assert!(!started.is_ended(), "the task waits for the store");
        started
    }

    fn is_ended(&self) -> bool {
        self.0.lock().unwrap().is_none()
    }
}

impl Wake for AtOnce {
    fn wake(self: Arc<Self>) {
        let waker = Waker::from(Arc::clone(&self));
        let mut task = self.0.lock().unwrap();
        if let Some(future) = task.as_mut()
            && future
                .as_mut()
                .poll(&mut Context::from_waker(&waker))
                .is_ready()
        {
            *task = None;
        }
    }
}

/// A count is in the answer of the history once, saved or not yet written, also when a write
/// takes the store as soon as the answer has read it (PRD-051).
#[test]
fn a_write_right_after_the_history_was_read_hides_no_count() {
    covers!("PRD-051");
    let rig = rig();
    let id = rig.token();
    rig.read(&id, false, "users", 3);
    let slot = rig.engine.local().net().slot.clone().unwrap();
    let background = rig.engine.local().background.clone();

    // The history waits behind the test, then holds the store with the write behind it.
    let held = block_on(slot.lock()).unwrap();
    let mut asked = rig
        .engine
        .by(Caller::Interface)
        .invoke("usage.history.get", &json!({ "period": "today" }));
    rig.spawner.run_until_stalled();
    let mut second = Box::pin(slot.lock());
    let mut idle = Context::from_waker(Waker::noop());
    assert!(second.as_mut().poll(&mut idle).is_pending());
    drop(held);
    rig.spawner.run_until_stalled();
    let Poll::Ready(held) = second.as_mut().poll(&mut idle) else {
        panic!("the store is handed to the test");
    };
    let write = AtOnce::start(Box::pin(async move { background.write_usage().await }));
    drop(held);
    rig.spawner.run_until_stalled();
    assert!(write.is_ended());
    let history = block_on(asked.outcome()).unwrap().unwrap();
    assert_eq!(reads_of(&history, &id), 3);
    assert_eq!(reads_of(&rig.history("today"), &id), 3);
}

/// Whoever holds the store right after a write that failed finds its counts not yet written.
#[test]
fn the_counts_of_a_failed_write_are_back_before_the_store_is_given_up() {
    covers!("PRD-051");
    let rig = rig();
    let id = rig.token();
    rig.read(&id, false, "users", 3);
    rig.source.kv.faults().fail_next(
        FakeKvStore::WRITE,
        Error::new(
            Category::Internal,
            firecraft_model::error_code!("test.write_failed"),
        ),
    );
    let slot = rig.engine.local().net().slot.clone().unwrap();
    let background = rig.engine.local().background.clone();
    let held = block_on(slot.lock()).unwrap();
    let writer = background.clone();
    let write = AtOnce::start(Box::pin(async move { writer.write_usage().await }));
    let found = Arc::new(Mutex::new(None));
    let seen = Arc::clone(&found);
    let read = AtOnce::start(Box::pin(async move {
        let _held = slot.lock().await;
        *seen.lock().unwrap() = Some(background.unwritten(None).len());
    }));
    drop(held);
    assert!(write.is_ended() && read.is_ended());
    assert_eq!(*found.lock().unwrap(), Some(1));
}

/// The counts are written when the program ends; clearing the history deletes them, confirmed
/// with `usage_history` (PRD-051, SEC-124).
#[test]
fn the_counts_are_written_when_the_program_ends_and_cleared_on_confirmation() {
    covers!("PRD-051", "SEC-124");
    let rig = rig();
    let id = rig.token();
    rig.read(&id, false, "users", 6);
    let mut finished = std::pin::pin!(rig.engine.finish());
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    while finished.as_mut().poll(&mut context).is_pending() {
        rig.spawner.run_until_stalled();
    }
    let rig = rig.restarted(&WITH_VAULT);
    assert_eq!(reads_of(&rig.history("today"), &id), 6);
    let refused = rig.run("usage.history.clear", &json!({})).unwrap_err();
    assert_eq!(refused.code(), crate::CONFIRMATION_REQUIRED);
    assert_eq!(
        refused.fact("confirm").unwrap().to_string(),
        "[usage_history]"
    );
    rig.confirmed("usage.history.clear", &json!({}), "usage_history")
        .unwrap();
    assert_eq!(reads_of(&rig.history("today"), &id), 0);
}
