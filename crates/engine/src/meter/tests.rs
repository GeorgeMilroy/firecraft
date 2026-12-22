//! The meter's arithmetic, its reset, the take of the usage history, its bound on paths, and the
//! forms in which it never shows a path.

use firecraft_clients::firestore::Counts;
use firecraft_testkit::covers;

use super::{Caused, Figures, MAX_PATHS, Meter, PathKey, Service, Source, Tab, Tally};
use crate::safety::Caller;

fn caused(connection: &str, database: &str, tab: Option<&str>, path: &str) -> Caused {
    Caused {
        connection: connection.to_owned(),
        database: database.to_owned(),
        service: Service::Firestore,
        emulator: false,
        tab: tab.map(Tab::new),
        source: Source::Interactive,
        path: PathKey::Path(path.to_owned()),
    }
}

fn reads(exact: u64, estimated: u64) -> Figures {
    Figures::of_counts(&Counts {
        reads: exact,
        estimated_reads: estimated,
        ..Counts::default()
    })
}

#[test]
fn a_client_s_counts_are_added_exact_and_estimated_apart_per_connection_database_and_tab() {
    covers!("PRD-016", "FS-140", "FS-142");
    let meter = Meter::default();
    let counts = Counts {
        reads: 3,
        estimated_reads: 1,
        writes: 2,
        deletes: 1,
        failed: 4,
        unknown: 5,
    };
    let figures = Figures::of_counts(&counts);
    assert_eq!(
        figures.exact,
        Tally {
            reads: 3,
            writes: 2,
            deletes: 1,
            failed: 4,
            unknown: 5
        }
    );
    assert_eq!(
        figures.estimated,
        Tally {
            reads: 1,
            ..Tally::default()
        }
    );
    assert!(!figures.at_least);

    meter.report(
        &caused("c1", "(default)", Some("t1"), "users"),
        &reads(5, 1),
    );
    meter.report(
        &caused("c1", "(default)", Some("t2"), "users/a"),
        &reads(1, 0),
    );
    meter.report(&caused("c1", "other", Some("t1"), "orders"), &reads(2, 2));
    meter.report(&caused("c2", "(default)", None, "users"), &reads(7, 0));
    // A lower bound marks the whole figure (KC-500), however it is added.
    let mut bound = reads(1, 0);
    bound.at_least = true;
    meter.report(&caused("c2", "(default)", None, "users"), &bound);

    let session = meter.session();
    assert_eq!(session.connections.len(), 2);
    let first = &session.connections[0];
    assert_eq!(first.connection, "c1");
    assert!(!first.emulator);
    assert_eq!(first.figures.exact.reads, 8);
    assert_eq!(first.figures.estimated.reads, 3);
    let databases: Vec<(&str, u64, u64)> = first
        .resources
        .iter()
        .map(|r| {
            (
                r.database.as_str(),
                r.figures.exact.reads,
                r.figures.estimated.reads,
            )
        })
        .collect();
    assert_eq!(databases, [("(default)", 6, 1), ("other", 2, 2)]);
    let second = &session.connections[1];
    assert_eq!(second.figures.exact.reads, 8);
    assert!(second.figures.at_least);
    // The tabs: t1 read in two databases of c1, t2 in one; c2's requests named no tab.
    let tabs: Vec<(&str, &str, u64)> = session
        .tabs
        .iter()
        .map(|t| (t.tab.as_str(), t.database.as_str(), t.figures.exact.reads))
        .collect();
    assert_eq!(
        tabs,
        [
            ("t1", "(default)", 5),
            ("t1", "other", 2),
            ("t2", "(default)", 1)
        ]
    );
    // The paths and the source of each request, as PRD-052 breaks them down.
    let paths: Vec<(Option<&str>, u64)> = first.resources[0]
        .paths
        .iter()
        .map(|p| (p.path.as_deref(), p.figures.exact.reads))
        .collect();
    assert_eq!(paths, [(Some("users"), 5), (Some("users/a"), 1)]);
    assert_eq!(first.resources[0].sources.len(), 1);
    assert_eq!(first.resources[0].sources[0].source, Source::Interactive);
}

#[test]
fn an_emulator_connection_is_counted_apart_and_marked() {
    covers!("FS-140");
    let meter = Meter::default();
    let mut emulator = caused("e1", "(default)", Some("t"), "users");
    emulator.emulator = true;
    meter.report(&emulator, &reads(2, 0));
    meter.report(&caused("c1", "(default)", None, "users"), &reads(3, 0));
    let session = meter.session();
    let marked: Vec<(&str, bool, u64)> = session
        .connections
        .iter()
        .map(|c| (c.connection.as_str(), c.emulator, c.figures.exact.reads))
        .collect();
    assert_eq!(marked, [("c1", false, 3), ("e1", true, 2)]);
    assert!(session.tabs[0].emulator);
    let taken = meter.take();
    assert!(taken.iter().any(|t| t.emulator && t.connection == "e1"));
    assert!(taken.iter().any(|t| !t.emulator && t.connection == "c1"));
}

#[test]
fn a_reset_zeroes_one_connection_and_its_tabs_or_every_connection() {
    covers!("PRD-016");
    let meter = Meter::default();
    meter.report(&caused("c1", "(default)", Some("t1"), "a"), &reads(1, 0));
    meter.report(&caused("c2", "(default)", Some("t1"), "a"), &reads(2, 0));
    meter.report(&caused("c2", "(default)", Some("t2"), "b"), &reads(3, 0));

    meter.reset(Some("c2"));
    let session = meter.session();
    assert_eq!(session.connections.len(), 1);
    assert_eq!(session.connections[0].connection, "c1");
    let tabs: Vec<(&str, &str)> = session
        .tabs
        .iter()
        .map(|t| (t.tab.as_str(), t.connection.as_str()))
        .collect();
    assert_eq!(tabs, [("t1", "c1")]);

    // Counting starts again from zero.
    meter.report(&caused("c2", "(default)", Some("t2"), "b"), &reads(1, 0));
    assert_eq!(meter.session().connections[1].figures.exact.reads, 1);

    meter.reset(None);
    let session = meter.session();
    assert!(session.connections.is_empty());
    assert!(session.tabs.is_empty());
}

#[test]
fn the_history_takes_what_was_added_since_its_last_take_whatever_was_reset() {
    covers!("PRD-051", "PRD-052");
    let meter = Meter::default();
    meter.report(&caused("c1", "(default)", None, "users"), &reads(2, 1));
    let mut job = caused("c1", "(default)", None, "users");
    job.source = Source::Job;
    meter.report(&job, &reads(4, 0));
    meter.report(&caused("c1", "(default)", None, "users"), &reads(1, 0));
    meter.reset(None);

    let taken = meter.take();
    let rows: Vec<(Source, u64, u64)> = taken
        .iter()
        .map(|t| (t.source, t.figures.exact.reads, t.figures.estimated.reads))
        .collect();
    assert_eq!(rows, [(Source::Interactive, 3, 1), (Source::Job, 4, 0)]);
    assert!(
        taken
            .iter()
            .all(|t| t.path == PathKey::Path("users".to_owned()))
    );
    assert!(
        taken
            .iter()
            .all(|t| t.service == Service::Firestore && t.database == "(default)")
    );
    assert!(meter.take().is_empty(), "the next take starts from nothing");

    meter.report(&caused("c1", "(default)", None, "users"), &reads(1, 0));
    assert_eq!(meter.take().len(), 1);
}

#[test]
fn paths_beyond_the_first_thousand_are_counted_together_as_other_paths() {
    covers!("PRD-052");
    let meter = Meter::default();
    for index in 0..=MAX_PATHS {
        meter.report(
            &caused("c1", "(default)", None, &format!("c/{index}")),
            &reads(1, 0),
        );
    }
    // A path already kept is still counted as itself.
    meter.report(&caused("c1", "(default)", None, "c/0"), &reads(1, 0));
    let session = meter.session();
    let paths = &session.connections[0].resources[0].paths;
    assert_eq!(paths.len(), MAX_PATHS + 1);
    let other: Vec<_> = paths.iter().filter(|p| p.other_paths).collect();
    assert_eq!(other.len(), 1);
    assert_eq!(other[0].path, None);
    assert_eq!(other[0].figures.exact.reads, 1);
    assert!(
        paths
            .iter()
            .any(|p| p.path.as_deref() == Some("c/0") && p.figures.exact.reads == 2)
    );

    let taken = meter.take();
    assert_eq!(taken.len(), MAX_PATHS + 1);
    assert_eq!(taken.iter().filter(|t| t.path == PathKey::Other).count(), 1);
}

#[test]
fn each_caller_has_its_source() {
    covers!("PRD-052");
    assert_eq!(Source::of(Caller::Interface), Source::Interactive);
    assert_eq!(Source::of(Caller::Cli), Source::Interactive);
    assert_eq!(Source::of(Caller::Script), Source::Automation);
    assert_eq!(Source::of(Caller::Automation), Source::Automation);
    assert_eq!(Source::of(Caller::Assistant), Source::Automation);
}

#[test]
fn no_debug_form_of_the_meter_shows_a_path_or_a_tab() {
    covers!("SEC-091");
    let meter = Meter::default();
    let place = caused("c1", "(default)", Some("tab-secret"), "users/alice");
    meter.report(&place, &reads(1, 0));
    let shown = format!(
        "{place:?} {meter:?} {:?} {:?}",
        meter.session(),
        meter.take()
    );
    assert!(!shown.contains("alice"), "{shown}");
    assert!(!shown.contains("tab-secret"), "{shown}");
}

/// Counts keep the label of the connection as it was when they were made: a connection that was a
/// real project's and is an emulator's now has both, apart, in the session, per tab and in what
/// the history takes; a reset of it zeroes both (FS-144).
#[test]
fn counts_keep_the_label_they_were_made_with_when_the_connection_changes() {
    covers!("PRD-016");
    let meter = Meter::default();
    let real = caused("one", "(default)", Some("t"), "users");
    let mut emulator = real.clone();
    emulator.emulator = true;
    meter.report(&real, &reads(500, 0));
    meter.report(&emulator, &reads(1, 0));
    let session = meter.session();
    let shown: Vec<_> = session
        .connections
        .iter()
        .map(|c| (c.emulator, c.figures.exact.reads))
        .collect();
    assert_eq!(shown, [(false, 500), (true, 1)]);
    let tabs: Vec<_> = session
        .tabs
        .iter()
        .map(|tab| (tab.emulator, tab.figures.exact.reads))
        .collect();
    assert_eq!(tabs, [(false, 500), (true, 1)]);
    let taken: Vec<_> = meter
        .take()
        .iter()
        .map(|taken| (taken.emulator, taken.figures.exact.reads))
        .collect();
    assert_eq!(taken, [(false, 500), (true, 1)]);
    meter.reset(Some("one"));
    assert_eq!(meter.session(), super::SessionUsage::default());
}
