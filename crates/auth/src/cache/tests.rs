#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: the times, sizes and offsets here are small and fixed by the test"
)]

use std::collections::HashMap;
use std::time::Duration;

use firecraft_model::{Category, Error, MonotonicTime, SecretBytes, error_code};
use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

use super::{
    Decision, GCLOUD_INTERVAL, Generation, RENEW_MARGIN, Renewal, RenewalFailure, Renewed, Ticket,
    TokenCache, TokenSlot,
};
use crate::scopes::{Access, ScopeNeed, ScopeSet, scopes_for};
use crate::token::AccessToken;

fn t(seconds: u64) -> MonotonicTime {
    MonotonicTime::from_nanos(seconds * 1_000_000_000)
}

fn token(n: u64) -> AccessToken {
    AccessToken::from_secret(SecretBytes::new(format!("test-token-{n}").into_bytes())).unwrap()
}

fn renewed(n: u64, deadline: MonotonicTime) -> Result<Renewed, RenewalFailure> {
    Ok(Renewed {
        token: token(n),
        deadline,
    })
}

fn ticket(decision: &Decision) -> Ticket {
    match decision {
        Decision::Renew(ticket) | Decision::UseAndRenew(_, ticket) => *ticket,
        other => panic!("expected a renewal, got {other:?}"),
    }
}

fn used(decision: &Decision) -> Generation {
    match decision {
        Decision::Use(generation) | Decision::UseAndRenew(generation, _) => *generation,
        other => panic!("expected a token, got {other:?}"),
    }
}

fn code(decision: &Decision) -> &'static str {
    match decision {
        Decision::Fail(error) => error.code().as_str(),
        other => panic!("expected a failure, got {other:?}"),
    }
}

/// A slot that holds a token issued at `at` with an hour to live.
fn holding(renewal: Renewal, at: u64) -> (TokenSlot, Generation) {
    let mut slot = TokenSlot::new(renewal);
    let renew = slot.need_token(t(at));
    let generation = used(&slot.renewal_finished(t(at), ticket(&renew), renewed(1, t(at + 3600))));
    (slot, generation)
}

#[test]
fn one_renewal_is_shared_and_its_token_used_until_its_deadline() {
    covers!("CON-050", "CON-051");
    let mut slot = TokenSlot::new(Renewal::TokenEndpoint);
    let renew = slot.need_token(t(0));
    assert!(matches!(renew, Decision::Renew(_)));
    // Every other request waits for the same renewal.
    assert_eq!(slot.need_token(t(0)), Decision::Wait);
    assert_eq!(slot.need_token(t(1)), Decision::Wait);
    let ready = slot.renewal_finished(t(2), ticket(&renew), renewed(1, t(3602)));
    let generation = used(&ready);
    assert_eq!(slot.token(generation).unwrap().expose(), b"test-token-1");
    assert_eq!(slot.need_token(t(100)), Decision::Use(generation));
    // Up to five minutes before the deadline the token is just used.
    assert_eq!(slot.need_token(t(3301)), Decision::Use(generation));
}

#[test]
fn a_token_is_renewed_five_minutes_early_and_never_used_after_its_deadline() {
    covers!("CON-050");
    let (mut slot, first) = holding(Renewal::TokenEndpoint, 0);
    let renewal = slot.need_token(t(3300));
    assert!(matches!(renewal, Decision::UseAndRenew(g, _) if g == first));
    // While the renewal runs, the old token is used until its deadline, and not after.
    assert_eq!(slot.need_token(t(3500)), Decision::Use(first));
    assert_eq!(slot.need_token(t(3600)), Decision::Wait);
    let second = used(&slot.renewal_finished(t(3601), ticket(&renewal), renewed(2, t(7201))));
    assert!(second > first);
    assert_eq!(slot.token(first).map(|_| ()), None);
    assert_eq!(slot.need_token(t(3602)), Decision::Use(second));
    assert_eq!(RENEW_MARGIN, Duration::from_secs(300));
}

#[test]
fn a_token_that_arrives_with_less_than_the_margin_is_used_until_it_expires() {
    covers!("CON-050");
    let mut slot = TokenSlot::new(Renewal::TokenEndpoint);
    let renew = slot.need_token(t(0));
    let short = used(&slot.renewal_finished(t(0), ticket(&renew), renewed(1, t(120))));
    // No renewal at once, although it is within the margin.
    assert_eq!(slot.need_token(t(1)), Decision::Use(short));
    assert_eq!(slot.need_token(t(119)), Decision::Use(short));
    assert!(matches!(slot.need_token(t(120)), Decision::Renew(_)));
}

#[test]
fn a_token_that_has_expired_on_arrival_fails_the_waiting_requests() {
    covers!("CON-050");
    let mut slot = TokenSlot::new(Renewal::TokenEndpoint);
    let renew = slot.need_token(t(10));
    let answer = slot.renewal_finished(t(10), ticket(&renew), renewed(1, t(10)));
    assert_eq!(code(&answer), "auth.token.expired_on_arrival");
}

#[test]
fn a_rejection_renews_and_retries_once_and_a_second_is_an_auth_error() {
    covers!("CON-052");
    let (mut slot, first) = holding(Renewal::TokenEndpoint, 0);
    let renew = slot.rejected(t(100), first, false);
    assert!(matches!(renew, Decision::Renew(_)));
    // The rejected token is not used again.
    assert_eq!(slot.token(first).map(|_| ()), None);
    assert_eq!(slot.need_token(t(100)), Decision::Wait);
    let second = used(&slot.renewal_finished(t(101), ticket(&renew), renewed(2, t(3701))));
    // Another request rejected with the old token just retries with the new one.
    assert_eq!(slot.rejected(t(102), first, false), Decision::Use(second));
    // The retry is rejected too: an Auth error, and no renewal.
    let twice = slot.rejected(t(103), second, true);
    assert_eq!(code(&twice), "auth.token.rejected_twice");
    if let Decision::Fail(error) = &twice {
        assert_eq!(error.category(), Category::Auth);
    }
    assert!(!slot.is_renewing());
}

#[test]
fn a_fresh_token_rejected_again_within_a_minute_is_not_renewed_again() {
    covers!("CON-052");
    let (mut slot, first) = holding(Renewal::TokenEndpoint, 0);
    let renew = slot.rejected(t(100), first, false);
    let second = used(&slot.renewal_finished(t(101), ticket(&renew), renewed(2, t(3701))));
    // Another request, not a retry, meets the same refusal: no second forced renewal.
    assert_eq!(
        code(&slot.rejected(t(120), second, false)),
        "auth.token.rejected_twice"
    );
    // A minute after the forced renewal, a rejection renews again.
    let (mut slot, first) = holding(Renewal::TokenEndpoint, 0);
    let renew = slot.rejected(t(100), first, false);
    let second = used(&slot.renewal_finished(t(101), ticket(&renew), renewed(2, t(3701))));
    assert!(matches!(
        slot.rejected(t(160), second, false),
        Decision::Renew(_)
    ));
}

#[test]
fn a_rejection_while_a_renewal_runs_waits_for_it() {
    covers!("CON-051", "CON-052");
    let (mut slot, first) = holding(Renewal::TokenEndpoint, 0);
    let renewal = slot.need_token(t(3300));
    assert_eq!(slot.rejected(t(3301), first, false), Decision::Wait);
    assert_eq!(slot.need_token(t(3301)), Decision::Wait);
    let second = used(&slot.renewal_finished(t(3302), ticket(&renewal), renewed(2, t(6902))));
    assert_eq!(slot.need_token(t(3303)), Decision::Use(second));
}

#[test]
fn gcloud_runs_at_most_once_a_minute_except_after_a_rejection() {
    covers!("CON-050", "CON-052");
    let mut slot = TokenSlot::new(Renewal::Gcloud);
    let run = slot.need_token(t(0));
    let not_signed_in = Error::new(Category::Auth, error_code!("test.gcloud_failed"));
    let failed = slot.renewal_finished(
        t(5),
        ticket(&run),
        Err(RenewalFailure::Other(not_signed_in.clone())),
    );
    assert_eq!(failed, Decision::Fail(not_signed_in.clone()));
    // Within the minute the failure is repeated, without running `gcloud`.
    assert_eq!(slot.need_token(t(30)), Decision::Fail(not_signed_in));
    // After it, `gcloud` runs again.
    let run = slot.need_token(t(61));
    assert!(matches!(run, Decision::Renew(_)));
    // A token that expires within the minute after the run: wait for the minute to pass.
    let short = used(&slot.renewal_finished(t(62), ticket(&run), renewed(1, t(90))));
    assert_eq!(slot.need_token(t(89)), Decision::Use(short));
    assert_eq!(slot.need_token(t(95)), Decision::WaitUntil(t(121)));
    assert!(matches!(slot.need_token(t(121)), Decision::Renew(_)));
    assert_eq!(GCLOUD_INTERVAL, Duration::from_secs(60));

    // A rejection runs `gcloud` at once, even within the minute.
    let (mut slot, first) = holding(Renewal::Gcloud, 0);
    assert!(matches!(
        slot.rejected(t(10), first, false),
        Decision::Renew(_)
    ));
}

#[test]
fn a_credential_that_stops_working_needs_attention_until_reset() {
    covers!("CON-053");
    let (mut slot, first) = holding(Renewal::TokenEndpoint, 0);
    let renewal = slot.need_token(t(3300));
    let revoked = Error::new(Category::Auth, error_code!("auth.token.credential_refused"));
    let answer = slot.renewal_finished(
        t(3301),
        ticket(&renewal),
        Err(RenewalFailure::NeedsAttention(revoked.clone())),
    );
    assert_eq!(answer, Decision::Fail(revoked.clone()));
    assert_eq!(slot.needs_attention(), Some(&revoked));
    // The old token is dropped, and nothing is renewed while the connection needs attention.
    assert_eq!(slot.token(first).map(|_| ()), None);
    assert_eq!(slot.need_token(t(3302)), Decision::Fail(revoked.clone()));
    assert_eq!(
        slot.rejected(t(3303), first, false),
        Decision::Fail(revoked)
    );
    assert!(!slot.is_renewing());
    slot.reset();
    assert!(matches!(slot.need_token(t(3304)), Decision::Renew(_)));
}

#[test]
fn the_result_of_a_forgotten_renewal_is_never_taken() {
    covers!("CON-053", "CON-101");
    let mut slot = TokenSlot::new(Renewal::TokenEndpoint);
    let old = slot.need_token(t(0));
    // The credential is replaced while its renewal runs.
    slot.reset();
    let new = slot.need_token(t(1));
    assert_ne!(ticket(&old), ticket(&new));
    let stale = slot.renewal_finished(t(2), ticket(&old), renewed(1, t(3600)));
    assert_eq!(code(&stale), "auth.token.renewal_discarded");
    assert!(slot.is_renewing());
    assert_eq!(slot.need_token(t(2)), Decision::Wait);
    let generation = used(&slot.renewal_finished(t(3), ticket(&new), renewed(2, t(3600))));
    assert_eq!(slot.token(generation).unwrap().expose(), b"test-token-2");
}

#[test]
fn a_pasted_token_is_never_renewed_and_a_rejection_asks_for_a_new_one() {
    covers!("CON-027", "CON-028");
    let mut slot = TokenSlot::new(Renewal::Never);
    assert_eq!(code(&slot.need_token(t(0))), "auth.token.paste_needed");
    let first = slot.supply(token(1)).unwrap();
    assert_eq!(slot.need_token(t(1)), Decision::Use(first));
    // Its expiry is not known: it is used until the service refuses it.
    assert_eq!(slot.need_token(t(10 * 3600)), Decision::Use(first));
    let refused = slot.rejected(t(10 * 3600), first, false);
    assert_eq!(code(&refused), "auth.token.paste_needed");
    assert!(slot.needs_attention().is_some());
    assert_eq!(
        code(&slot.need_token(t(10 * 3600 + 1))),
        "auth.token.paste_needed"
    );
    let second = slot.supply(token(2)).unwrap();
    assert!(slot.needs_attention().is_none());
    assert_eq!(slot.need_token(t(10 * 3600 + 2)), Decision::Use(second));
    // A slot that is renewed takes no pasted token.
    assert_eq!(TokenSlot::new(Renewal::Gcloud).supply(token(3)), None);
}

#[test]
fn removing_a_connection_discards_its_tokens_at_once() {
    covers!("CON-054", "CON-050");
    let mut cache: TokenCache<&str> = TokenCache::new();
    let firestore = scopes_for(ScopeNeed::Firestore, Access::ReadWrite);
    let storage = scopes_for(ScopeNeed::StorageObjects, Access::ReadWrite);
    for (connection, scopes) in [("a", firestore), ("a", storage), ("b", firestore)] {
        let slot = cache.slot(&connection, scopes, Renewal::TokenEndpoint);
        let renew = slot.need_token(t(0));
        slot.renewal_finished(t(0), ticket(&renew), renewed(1, t(3600)));
    }
    assert_eq!(cache.len(), 3);
    // One slot per connection and scope set.
    assert!(cache.get(&"a", firestore).is_some());
    assert!(cache.get(&"a", ScopeSet::NONE).is_none());
    cache.remove_connection(&"a");
    assert_eq!(cache.len(), 1);
    assert!(cache.get(&"a", firestore).is_none());
    assert!(cache.get(&"b", firestore).is_some());
    let shown = format!("{cache:?} {:?}", cache.get(&"b", firestore).unwrap());
    assert!(!shown.contains("test-token"), "{shown}");
}

/// What a property test does next.
#[derive(Clone, Debug)]
enum Step {
    Wait(u64),
    Need,
    /// A rejection of the token a request used: the latest one, or an older one.
    Reject {
        latest: bool,
        retried: bool,
    },
    /// The running renewal ends: with a token of this many seconds, or a failure.
    Finish(Option<u64>, bool),
    Reset,
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        3 => (0_u64..400).prop_map(Step::Wait),
        1 => (3000_u64..4000).prop_map(Step::Wait),
        4 => Just(Step::Need),
        2 => (any::<bool>(), any::<bool>()).prop_map(|(latest, retried)| Step::Reject { latest, retried }),
        3 => (prop::option::of(0_u64..4000), any::<bool>()).prop_map(|(life, attention)| Step::Finish(life, attention)),
        1 => Just(Step::Reset),
    ]
}

/// Runs `steps` against a slot and checks the rules after every decision.
fn simulate(renewal: Renewal, steps: &[Step]) -> Result<(), TestCaseError> {
    let mut slot = TokenSlot::new(renewal);
    let mut now = 0_u64;
    let mut running: Option<Ticket> = None;
    let mut deadlines: HashMap<Generation, u64> = HashMap::new();
    let mut used: Vec<Generation> = Vec::new();
    let mut last_start: Option<u64> = None;
    let mut last_forced_start: Option<u64> = None;
    let mut issued = 0_u64;
    if renewal == Renewal::Never {
        let generation = slot.supply(token(0)).unwrap();
        deadlines.insert(generation, u64::MAX);
    }
    for step in steps {
        let (decision, rejected) = match step {
            Step::Wait(seconds) => {
                now += seconds;
                continue;
            }
            Step::Need => (slot.need_token(t(now)), None),
            Step::Reject { latest, retried } => {
                let Some(generation) = (if *latest { used.last() } else { used.first() }).copied()
                else {
                    continue;
                };
                let decision = slot.rejected(t(now), generation, *retried);
                // A rejected token is never held again: the 401 rule is never dropped.
                prop_assert!(slot.token(generation).is_none());
                (decision, Some((generation, *retried)))
            }
            Step::Finish(life, attention) => {
                let Some(ticket) = running.take() else {
                    continue;
                };
                let result = match life {
                    Some(seconds) => {
                        issued += 1;
                        Ok(Renewed {
                            token: token(issued),
                            deadline: t(now + seconds),
                        })
                    }
                    None => {
                        let error = Error::new(Category::Auth, error_code!("test.renewal_failed"));
                        Err(if *attention {
                            RenewalFailure::NeedsAttention(error)
                        } else {
                            RenewalFailure::Other(error)
                        })
                    }
                };
                let deadline = result
                    .as_ref()
                    .ok()
                    .map(|r| r.deadline.nanos() / 1_000_000_000);
                let decision = slot.renewal_finished(t(now), ticket, result);
                if let (Decision::Use(generation), Some(deadline)) = (&decision, deadline) {
                    deadlines.insert(*generation, deadline);
                }
                (decision, None)
            }
            Step::Reset => {
                slot.reset();
                running = None;
                last_forced_start = None;
                continue;
            }
        };
        if let Decision::Use(generation) | Decision::UseAndRenew(generation, _) = &decision {
            // Never a token past its deadline, and never the one just rejected.
            prop_assert!(slot.token(*generation).is_some());
            prop_assert!(
                now < deadlines[generation],
                "{:?} used at {} after {}",
                generation,
                now,
                deadlines[generation]
            );
            if let Some((rejected, _)) = rejected {
                prop_assert_ne!(*generation, rejected);
            }
            used.push(*generation);
        }
        if let Decision::Renew(ticket) | Decision::UseAndRenew(_, ticket) = &decision {
            // One renewal at a time, never for a pasted token, never on a retry's rejection.
            prop_assert!(running.is_none(), "a second renewal while one runs");
            prop_assert!(renewal != Renewal::Never);
            prop_assert!(!matches!(rejected, Some((_, true))));
            let forced = slot.last_forced == Some(t(now)) && rejected.is_some();
            if forced {
                // A rejection forces a renewal at most once a minute.
                if let Some(at) = last_forced_start {
                    prop_assert!(now >= at + 60, "forced renewal at {} after {}", now, at);
                }
                last_forced_start = Some(now);
            } else if renewal == Renewal::Gcloud {
                // Otherwise `gcloud` runs at most once a minute.
                if let Some(at) = last_start {
                    prop_assert!(now >= at + 60, "gcloud ran at {} after {}", now, at);
                }
            }
            last_start = Some(now);
            running = Some(*ticket);
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(config(512))]

    #[test]
    fn the_rules_hold_over_any_sequence_of_events(
        renewal in prop_oneof![Just(Renewal::TokenEndpoint), Just(Renewal::Gcloud), Just(Renewal::Never)],
        steps in prop::collection::vec(step(), 0..60),
    ) {
        covers!(P: "CON-050", "CON-051", "CON-052");
        simulate(renewal, &steps)?;
    }
}
