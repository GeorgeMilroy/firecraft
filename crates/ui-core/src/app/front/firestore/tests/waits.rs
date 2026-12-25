//! What is said while a request waits before it is sent again.

use super::super::waiting::said;
use super::*;

#[test]
fn a_wait_is_said_in_its_own_tab_until_it_is_over_or_stopped() {
    covers!("ARC-052");
    let mut rig = Rig::with_users(1);
    rig.mood(Mood::Busy);
    let tab = rig.open("users");
    let waiting = rig.front.firestore.waiting(Some(tab)).unwrap();
    assert_eq!((waiting.attempt, waiting.attempts), (2, 5));
    assert_eq!(rig.front.firestore.waiting(None), None);
    // The second attempt is on its way: nothing arrived, and nothing waits any more.
    rig.mood(Mood::Answers);
    rig.clock.advance(waiting.left);
    rig.settle();
    assert_eq!(rig.front.firestore.waiting(Some(tab)), None);
    assert_eq!(rig.ids(tab), ["u0000"]);

    rig.mood(Mood::Busy);
    rig.read(Reading::Refresh(tab));
    assert!(rig.front.firestore.waiting(Some(tab)).is_some());
    rig.read(Reading::Stop(tab));
    assert_eq!(rig.front.firestore.waiting(Some(tab)), None);
}

/// The engine reports the time that is left twice a second. What is said stays as it is, so that a
/// screen reader says it once, and no report starts a timer of its own.
#[test]
fn a_wait_is_said_in_the_same_words_until_the_next_attempt() {
    covers!("ARC-052", "ARC-036");
    let mut rig = Rig::with_users(1);
    rig.mood(Mood::Busy);
    let tab = rig.open("users");
    let step = std::time::Duration::from_millis(100);
    let (mut all, mut longest, mut timers) = (Vec::new(), step, None);
    for _ in 0..90 {
        if let Some(waiting) = rig.front.firestore.waiting(Some(tab)) {
            all.push(said(&waiting, false));
            longest = longest.max(waiting.left);
            // The engine's sleep and the one until this wait is over are among the first ones.
            let sleepers = rig.clock.sleepers();
            assert!(sleepers <= *timers.get_or_insert(sleepers), "{sleepers}");
        }
        rig.clock.advance(step);
        rig.follow();
    }
    assert!(
        longest > step * 10,
        "a wait of several reports: {longest:?}"
    );
    all.dedup();
    assert_eq!(all.len(), 4, "{all:?}");
    for (attempt, said) in (2..=5).zip(&all) {
        assert!(said.contains(&format!("Attempt {attempt} of 5")), "{said}");
    }
}

#[test]
fn the_navigator_s_waits_are_those_of_what_it_lists() {
    covers!("ARC-052");
    let mut rig = Rig::with_users(1);
    rig.mood(Mood::Busy);
    let root = rig.root();
    rig.read(Reading::Toggle(root.clone()));
    let waiting = rig.front.firestore.listing_waits(&root).unwrap();
    assert_eq!(rig.front.firestore.waiting(None), Some(waiting));
    // Another listing of the navigator that is on its way does not wait for that.
    let other = root.at("users");
    rig.ask(Reading::Toggle(other.clone()));
    assert!(rig.front.firestore.listed(&other).unwrap().is_loading());
    assert_eq!(rig.front.firestore.listing_waits(&other), None);
    assert!(rig.front.firestore.listing_waits(&root).is_some());
}

#[test]
fn what_is_said_of_a_wait_names_why_how_long_and_what_follows() {
    covers!("ARC-052");
    let mut waiting = firecraft_engine::Waiting {
        cause: firecraft_model::Category::Quota,
        attempt: 2,
        attempts: 5,
        left: std::time::Duration::from_millis(1_200),
    };
    assert_eq!(
        said(&waiting, false),
        "Google refused the request because of a limit or a quota. \
         Attempt 2 of 5 follows within 2 seconds."
    );
    waiting.left = std::time::Duration::ZERO;
    waiting.cause = firecraft_model::Category::Network;
    let emulated = said(&waiting, true);
    assert!(!emulated.contains("Google"), "{emulated}");
    assert!(emulated.ends_with("Attempt 2 of 5 follows within 1 second."));
}
