//! The headless-parity table of ARC-034: every action the interface can trigger, with the engine
//! commands that perform it, or marked interface-only with the reason (ARC-030, FS-160). Each
//! table is one `match` over its enumeration without a catch-all, so that an action without a row
//! does not compile. The rows are in `parity/mod.rs`, with which the tests of the interface compare
//! what each action sends.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed unwrap or assertion is how a test reports"
)]

use std::collections::BTreeSet;

use firecraft_engine::{About, BuildInfo, Registry, commands};
use firecraft_ports::{CapabilityReport, PlatformKind};
use firecraft_testkit::covers;
use firecraft_ui_core::app::front::Action;
use firecraft_ui_core::app::front::activity::ActivityDeed;
use firecraft_ui_core::app::front::firestore::Reading;
use firecraft_ui_core::app::front::firestore::library::{Doomed, LibraryDeed, Naming};
use firecraft_ui_core::app::front::firestore::views::ViewDeed;
use firecraft_ui_core::app::front::firestore::writing::WriteDeed;
use firecraft_ui_core::app::front::marking::MarkDeed;
use firecraft_ui_core::app::front::usage::UsageDeed;
use firecraft_ui_core::app::front::vault::Deed;

use Parity::{Commands, In, InterfaceOnly};
use parity::{BY_ITSELF, NO_ACTION, Parity, TABLES, Table, table, unnamed};
use parity::{
    of_actions, of_activity, of_deletions, of_library, of_marks, of_names, of_passphrases,
    of_readings, of_usage, of_views, of_writes,
};

mod parity;

fn registry() -> Registry {
    commands::registry(About {
        build: BuildInfo {
            version: "9.8.7",
            commit: "0123456789abcdef0123456789abcdef01234567",
            date: "2026-12-19",
        },
        platform: PlatformKind::Desktop,
        capabilities: CapabilityReport::new(),
    })
    .unwrap()
}

/// The commands that the rows of `table` name.
fn named_in(table: &Table) -> impl Iterator<Item = &'static str> {
    let of = |parity: &Parity| match parity {
        Commands(ids) => *ids,
        InterfaceOnly(_) | In(_) => &[],
    };
    table
        .rows
        .iter()
        .flat_map(move |(_, parity)| of(parity))
        .copied()
}

#[test]
fn every_action_is_performed_by_registered_commands_or_is_interface_only_with_a_reason() {
    covers!("ARC-034", "ARC-030");
    let registry = registry();
    for table_of in TABLES {
        assert!(!table_of.rows.is_empty());
        for (row, parity) in table_of.rows {
            match parity {
                Commands(ids) => {
                    assert!(!ids.is_empty(), "{row}");
                    for id in *ids {
                        assert!(
                            registry.spec(id).is_some(),
                            "{row} names {id}, not registered"
                        );
                    }
                }
                InterfaceOnly(reason) => assert!(reason.len() > 10, "{row}"),
                In(name) => assert_ne!(table(name).name, table_of.name, "{row}"),
            }
        }
    }
    // A table that no row leads to would be of actions that nobody can ask for.
    for table in TABLES.iter().filter(|table| table.name != "of_actions") {
        let leads = |parity: &Parity| matches!(parity, In(name) if *name == table.name);
        let mut rows = TABLES.iter().flat_map(|it| it.rows);
        assert!(rows.any(|(_, parity)| leads(parity)), "{}", table.name);
    }
}

/// A catch-all would let an action without a row compile.
#[test]
fn no_table_has_a_catch_all() {
    covers!("ARC-034");
    for table in TABLES {
        for (row, _) in table.rows {
            for pattern in row.split('|').map(str::trim) {
                let (of, variant) = pattern.split_once("::").unwrap_or((pattern, ""));
                let starts_upper = |text: &str| text.starts_with(|it: char| it.is_uppercase());
                assert!(
                    starts_upper(of) && starts_upper(variant),
                    "{}: {row}",
                    table.name
                );
            }
        }
    }
}

#[test]
fn every_command_is_an_actions_or_says_what_else_runs_it() {
    covers!("ARC-034", "ARC-030");
    let registry = registry();
    let of_actions: BTreeSet<&str> = TABLES.iter().flat_map(named_in).collect();
    for (id, why) in NO_ACTION {
        assert!(registry.spec(id).is_some(), "{id} is not registered");
        assert!(
            !of_actions.contains(id) && !why.is_empty(),
            "{id} has an action"
        );
    }
    let others: BTreeSet<&str> = NO_ACTION.iter().map(|(id, _)| *id).collect();
    let missing: Vec<&str> = registry
        .specs()
        .map(|spec| spec.id().as_str())
        .filter(|id| !of_actions.contains(id) && !others.contains(id))
        .filter(|id| !commands::TEST_ONLY.contains(id))
        .collect();
    assert_eq!(missing, Vec::<&str>::new());
}

/// The table of FS-160 as the spec has it: the commands with the stage they come from.
fn specified() -> Vec<(&'static str, &'static str)> {
    let spec = include_str!("../../../docs/specs/007-firestore.md");
    let rows = spec
        .lines()
        .filter(|line| line.starts_with("| `firestore."));
    let rows = rows.flat_map(|line| {
        let cells: Vec<&str> = line.trim_matches('|').split(" | ").map(str::trim).collect();
        let from = cells.last().copied().unwrap().trim_end_matches('|').trim();
        let ids = cells.first().copied().unwrap().split(" / ");
        ids.map(move |id| (id.trim().trim_matches('`'), from))
            .collect::<Vec<_>>()
    });
    rows.collect()
}

#[test]
fn every_firestore_action_is_a_command_of_the_specification() {
    covers!("FS-160", "ARC-034");
    let registry = registry();
    let specified = specified();
    let now: BTreeSet<&str> = specified
        .iter()
        .filter(|(_, from)| *from == "M2")
        .map(|(id, _)| *id)
        .collect();
    assert!(
        now.len() > 20 && now.len() < specified.len(),
        "{specified:?}"
    );
    for id in &now {
        assert!(registry.spec(id).is_some(), "{id} is not registered");
    }
    // Nothing is registered that the table does not have.
    let registered = registry.specs().map(|spec| spec.id().as_str());
    for id in registered.filter(|id| id.starts_with("firestore.")) {
        assert!(now.contains(id), "{id} is not in the table of FS-160");
    }
    for name in [
        "of_readings",
        "of_tree",
        "of_library",
        "of_deletions",
        "of_names",
        "of_writes",
    ] {
        for id in named_in(table(name)).filter(|id| id.starts_with("firestore.")) {
            assert!(now.contains(id), "{name} names {id}");
        }
    }
}

/// The rows are what the `match` gives for the actions themselves.
#[test]
fn an_action_has_the_row_of_its_own_variant() {
    covers!("ARC-034");
    let ids = |parity: Parity| match parity {
        Commands(ids) => ids.to_vec(),
        InterfaceOnly(_) | In(_) => Vec::new(),
    };
    assert_eq!(ids(of_actions(&Action::EraseAllData)), ["data.erase_all"]);
    assert!(matches!(of_actions(&Action::OpenActivity), Commands(_)));
    assert!(matches!(
        of_activity(&ActivityDeed::Leave),
        InterfaceOnly(_)
    ));
    assert!(matches!(
        of_actions(&Action::Firestore(Reading::ClosePeek)),
        In("of_readings")
    ));
    assert!(matches!(of_readings(&Reading::ClosePeek), InterfaceOnly(_)));
    assert_eq!(ids(of_passphrases(&Deed::Set)), ["vault.passphrase.set"]);
    assert_eq!(
        ids(of_marks(&MarkDeed::Remove)),
        ["connections.resources.remove"]
    );
    assert_eq!(ids(of_usage(&UsageDeed::ReadAgain)), ["usage.history.get"]);
    assert_eq!(ids(of_views(&ViewDeed::ReadAgain)), ["data_views.list"]);
    assert!(matches!(
        of_library(&LibraryDeed::Fold(String::new())),
        InterfaceOnly(_)
    ));
    assert_eq!(
        ids(of_deletions(&Doomed::Run(1))),
        ["firestore.history.delete"]
    );
    let copy = Naming::Copy(String::new());
    assert_eq!(ids(of_names(&copy)), ["firestore.queries.duplicate"]);
    assert_eq!(
        ids(of_writes(&WriteDeed::Check(1))),
        ["firestore.documents.get", "activity.look_up"]
    );
}

/// The tests that drive the interface fail with a command that is not in the row of what was asked.
#[test]
fn a_command_that_no_row_names_is_told() {
    covers!("ARC-034");
    let run = Action::Firestore(Reading::ClosePeek);
    let export = Action::ExportSettings;
    let sent = ["settings.export", "workspace_session.save"];
    assert_eq!(unnamed(&[run.clone(), export], sent), Vec::<&str>::new());
    assert_eq!(unnamed(&[run], sent), ["settings.export"]);
    // A row of a table within a table, and a whole table where the action does not say which row.
    let write = Action::Firestore(Reading::Write(WriteDeed::Check(1)));
    assert_eq!(
        unnamed(&[write], ["activity.look_up", "activity.undo"]),
        ["activity.undo"]
    );
    let delete = Action::Firestore(Reading::Delete(true));
    assert_eq!(
        unnamed(&[delete], ["firestore.queries.delete"]),
        Vec::<&str>::new()
    );
    // What does more than read what is saved is let through only where it belongs.
    let asks = ["connections.test", "connections.detect_gcloud"];
    assert_eq!(unnamed(&[Action::ZoomIn], asks), asks);
    assert_eq!(unnamed(&[Action::NewTab], asks), [asks[1]]);
    let closes = Action::Firestore(Reading::ClosePeek);
    assert_eq!(unnamed(&[closes], asks), asks);
    let opens = Action::Firestore(Reading::OpenPeeked);
    assert_eq!(unnamed(&[opens], asks), [asks[1]]);
    assert_eq!(unnamed(&[Action::AddConnection], asks), Vec::<&str>::new());
    let registry = registry();
    for (id, why) in BY_ITSELF {
        assert!(registry.spec(id).is_some() && !why.is_empty(), "{id}");
    }
}
