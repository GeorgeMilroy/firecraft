//! What is said of a key that Google refused: why, what to do, and the times of both clocks where
//! this computer's may be the cause; and the clock and the time zone that times are shown in.

use firecraft_engine::connections::view::Tag;
use firecraft_gui::app::AppView;
use firecraft_model::UtcTime;
use firecraft_ports::{ClockHours, PlatformKind};
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;

use crate::adding::{ADD, choose, press, with_key};
use crate::rig::network::Answer;
use crate::rig::{PROJECT, Rig, window};
use crate::say::{assert_says, everything, has, says};

/// 2026-12-21 14:03:20 UTC, the time of this computer.
const NOW: i64 = 1_797_861_800_000;
/// The same as Google writes it, and an hour before and after.
const SAME: Option<&str> = Some("Mon, 21 Dec 2026 14:03:20 GMT");
const HOUR_BEFORE: Option<&str> = Some("Mon, 21 Dec 2026 13:03:20 GMT");
const HOUR_AFTER: Option<&str> = Some("Mon, 21 Dec 2026 15:03:20 GMT");

/// What a system reports of its clock: how far it is from UTC, in minutes, and its hours.
type System = (Option<i32>, Option<ClockHours>);
const IN_UTC: System = (None, Some(ClockHours::TwentyFour));

const CHECK_THE_CLOCK: &str = "check this computer's clock and set it if it is wrong, then test it \
    again; if the clock is right, the key was deleted: replace it with a new key, with Replace \
    credential, from its menu.";

fn at_a_known_time(rig: &Rig, (offset, hours): System) {
    rig.clock.set_utc(UtcTime::from_millis_since_epoch(NOW));
    rig.time_format.set(offset, hours);
}

/// Alpha, whose key was tested and refused as `answer` says, with the date that Google's answer
/// had, on Home. The settings of time follow the system.
fn refused(answer: Answer, date: Option<&str>, system: System) -> (Rig, Stage<AppView>) {
    let before = Rig::open();
    before.add_key("Alpha", Tag::Production, PROJECT);
    // After a restart no token is held, so the test asks for one.
    let saved = before.saved.after_restart();
    let rig = Rig::over(PlatformKind::Desktop, Some(&saved));
    at_a_known_time(&rig, system);
    rig.network.answer(answer);
    rig.network.dated(date);
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    rig.open_project(&mut stage, "Alpha");
    rig.click(&mut stage, "Button", "Test again");
    rig.click(&mut stage, "Button", "Home");
    (rig, stage)
}

/// What Home says of Alpha, which its overview says too.
#[track_caller]
fn assert_both_say(rig: &Rig, stage: &mut Stage<AppView>, texts: &[&str]) {
    for text in texts {
        let row = stage.tree().starting("Button", "Alpha, project ");
        assert!(row.description.contains(text), "{text}: {row}");
    }
    rig.open_project(stage, "Alpha");
    for text in texts {
        assert_says(stage, text);
    }
}

#[test]
fn a_refused_key_says_why_and_what_mends_it_on_home_and_on_the_overview() {
    covers!(UI: "CON-015", "CON-053");
    let either = "Google refused it: the key was deleted, or this computer's clock is wrong";
    for (answer, date, said) in [
        (Answer::RefuseTokens, None, [either, CHECK_THE_CLOCK]),
        (
            Answer::RefuseTokens,
            SAME,
            [
                "Its settings are kept",
                "the key, or its service account, was deleted. Replace the key with a new key of \
                 the service account, or with a key of another service account if the account \
                 itself is gone, with Replace credential, from its menu.",
            ],
        ),
        (
            Answer::DisabledAccount,
            None,
            [
                "Its settings are kept",
                "enable the service account in the Google Cloud console, then test it again, or \
                 replace the key with one of another service account, with Replace credential, \
                 from its menu.",
            ],
        ),
    ] {
        let (rig, mut stage) = refused(answer, date, IN_UTC);
        let case = format!("{answer:?}, {date:?}");
        for word in ["invalid_grant", "disabled_client"] {
            assert!(!everything(&mut stage).contains(word), "{case}: {word}");
        }
        assert_both_say(&rig, &mut stage, &said);
        assert_says(&mut stage, "Needs attention. ");
        for word in ["invalid_grant", "disabled_client"] {
            assert!(!everything(&mut stage).contains(word), "{case}: {word}");
        }
        assert!(has(&mut stage, "Button", "Replace credential"), "{case}");
        assert!(!stage.node("Button", "Test again").disabled, "{case}");
    }
}

/// The key is not at fault, so the connection needs no attention and no new key is asked for.
#[test]
fn a_clock_an_hour_from_googles_is_to_be_set_and_the_key_stays() {
    covers!(UI: "CON-015");
    let (rig, mut stage) = refused(Answer::RefuseTokens, HOUR_AFTER, IN_UTC);
    let row = stage.tree().starting("Button", "Alpha, project ");
    assert!(!row.name.contains("Needs attention"), "{row}");
    rig.open_project(&mut stage, "Alpha");
    let set_it = "This computer's clock is too far from Google's: set it to the right time, with \
                  its time zone, then test again.";
    let both = "This computer's clock: 2026-12-21 14:03 UTC. Google's clock: 2026-12-21 15:03 UTC.";
    assert_says(&mut stage, set_it);
    assert_says(&mut stage, both);
    assert!(!says(&mut stage, "Needs attention"));
    assert!(!has(&mut stage, "Button", "Replace credential"));
    assert!(!stage.node("Button", "Test again").disabled);
}

/// A page cannot always read when Google answered.
#[test]
fn without_googles_time_this_computers_is_shown_alone() {
    covers!(UI: "CON-015");
    let (rig, mut stage) = refused(Answer::RefuseTokens, None, IN_UTC);
    let said = "This computer's clock: 2026-12-21 14:03 UTC. Google's time could not be read from \
                its answer.";
    assert_both_say(&rig, &mut stage, &[said]);
}

#[test]
fn both_clocks_are_shown_in_the_time_zone_that_the_system_reports() {
    covers!(UI: "CON-015", "ARC-072");
    let system = (Some(240), Some(ClockHours::TwentyFour));
    let (rig, mut stage) = refused(Answer::RefuseTokens, HOUR_BEFORE, system);
    let said = "This computer's clock: 2026-12-21 18:03 UTC+04:00. Google's clock: 2026-12-21 \
                17:03 UTC+04:00.";
    rig.open_project(&mut stage, "Alpha");
    assert_says(&mut stage, said);
    let (rig, mut stage) = refused(Answer::RefuseTokens, None, system);
    let alone = "This computer's clock: 2026-12-21 18:03 UTC+04:00. Google's time could not";
    assert_both_say(&rig, &mut stage, &[alone]);
}

/// How many say exactly `text`, and how many say a time of this computer's clock.
fn times(stage: &mut Stage<AppView>, text: &str) -> (usize, usize) {
    let tree = stage.tree();
    let names = || tree.nodes.iter().map(|it| it.name.as_str());
    (
        names().filter(|name| *name == text).count(),
        names()
            .filter(|name| name.contains("This computer's clock: "))
            .count(),
    )
}

#[test]
fn the_report_of_a_new_key_shows_the_clocks_with_each_service_when_they_may_be_the_cause() {
    covers!(UI: "CON-015", "CON-002");
    let both = "This computer's clock: 2026-12-21 14:03 UTC. Google's clock: 2026-12-21 15:03 UTC.";
    let alone = "This computer's clock: 2026-12-21 14:03 UTC. Google's time could not be read \
                 from its answer.";
    for (answer, date, said, count) in [
        (Answer::RefuseTokens, HOUR_AFTER, both, 4),
        (Answer::RefuseTokens, None, alone, 4),
        (Answer::Refused, None, "", 0),
    ] {
        for width in [360.0, 1_280.0] {
            let rig = Rig::open();
            at_a_known_time(&rig, IN_UTC);
            rig.network.answer(answer);
            rig.network.dated(date);
            let mut stage = with_key(&rig, window(width, 3_000.0));
            choose(&rig, &mut stage, "Development");
            press(&rig, &mut stage, ADD);
            assert_says(&mut stage, "Connection saved");
            let case = format!("{answer:?}, {date:?}, {width}");
            if count == 0 {
                assert_says(&mut stage, "Refused");
                assert!(!says(&mut stage, "Google's clock"), "{case}");
                assert_eq!(times(&mut stage, "").1, 0, "{case}");
            } else {
                assert_eq!(times(&mut stage, said), (count, count), "{case}");
            }
        }
    }
}

/// The overview of Alpha, tested at [`NOW`].
fn tested(rig: &Rig) -> Stage<AppView> {
    rig.add_key("Alpha", Tag::Production, PROJECT);
    rig.clock.set_utc(UtcTime::from_millis_since_epoch(NOW));
    let mut stage = rig.mount(window(1_280.0, 1_600.0));
    rig.open_project(&mut stage, "Alpha");
    rig.click(&mut stage, "Button", "Test again");
    stage
}

#[test]
fn a_connections_times_follow_the_clock_that_is_set() {
    covers!(UI: "ARC-072", "SEC-009");
    let rig = Rig::open();
    rig.set("appearance.clock", "12h");
    let mut stage = tested(&rig);
    assert_says(&mut stage, "Last tested 2026-12-21 2:03 PM UTC");
    let tree = stage.tree();
    let fact = |name: &str| tree.starting("Label", name).name;
    let used = fact("Last used: ");
    assert!(
        used.ends_with("just now (2026-12-21 2:03 PM UTC)"),
        "{used}"
    );
    let added = fact("Added: ");
    assert!(
        added.ends_with("days ago (2025-12-19 12:00 AM UTC)"),
        "{added}"
    );
}

/// One that reports neither is shown UTC, which is named, on a clock of 24 hours.
#[test]
fn a_connections_times_follow_the_clock_and_the_time_zone_of_the_system() {
    covers!(UI: "ARC-072");
    for ((offset, hours), said) in [
        (
            (Some(240), Some(ClockHours::Twelve)),
            "Last tested 2026-12-21 6:03 PM UTC+04:00",
        ),
        (
            (Some(-210), Some(ClockHours::TwentyFour)),
            "Last tested 2026-12-21 10:33 UTC-03:30",
        ),
        ((None, None), "Last tested 2026-12-21 14:03 UTC"),
    ] {
        let rig = Rig::open();
        rig.time_format.set(offset, hours);
        assert_says(&mut tested(&rig), said);
    }
}
