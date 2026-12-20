use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;

use super::{GrantedScopes, ServiceSelection, SignInService};
use crate::scopes::{
    DATASTORE, DEVSTORAGE_READ_ONLY, DEVSTORAGE_READ_WRITE, FIREBASE, FIREBASE_DATABASE,
    FIREBASE_READONLY,
};

fn list(selection: &ServiceSelection) -> Vec<String> {
    selection.requested().as_list().to_vec()
}

#[test]
fn m1_offers_the_scopes_of_its_probes_and_nothing_for_objects_or_database_data() {
    covers!("CON-105", "SEC-008");
    let every = ServiceSelection::of(&SignInService::ALL);
    assert_eq!(
        list(&every),
        ["openid", "email", FIREBASE_READONLY, DATASTORE, FIREBASE]
    );
    for never in [
        DEVSTORAGE_READ_WRITE,
        DEVSTORAGE_READ_ONLY,
        FIREBASE_DATABASE,
    ] {
        assert!(!list(&every).iter().any(|scope| scope == never), "{never}");
    }
}

#[test]
fn the_listing_scope_is_always_asked_and_alone_to_begin_with_in_m1() {
    covers!("CON-105");
    // No service has a screen in M1.
    let starting = ServiceSelection::starting(&[]);
    assert_eq!(list(&starting), ["openid", "email", FIREBASE_READONLY]);
    let mut chosen = ServiceSelection::starting(&[SignInService::Firestore]);
    assert!(chosen.contains(SignInService::Firestore));
    chosen.deselect(SignInService::Projects);
    chosen.deselect(SignInService::Firestore);
    assert!(chosen.contains(SignInService::Projects));
    assert_eq!(list(&chosen), ["openid", "email", FIREBASE_READONLY]);
    chosen.select(SignInService::Authentication);
    assert_eq!(
        list(&chosen),
        ["openid", "email", FIREBASE_READONLY, FIREBASE]
    );
}

#[test]
fn signing_in_again_starts_with_the_services_the_credential_was_granted() {
    covers!("CON-135", "CON-105");
    let granted =
        GrantedScopes::from_answer(Some(&format!("openid {FIREBASE_READONLY} {DATASTORE}")));
    let selection = ServiceSelection::of_credential(&granted);
    assert_eq!(
        selection.services().collect::<Vec<_>>(),
        [
            SignInService::Projects,
            SignInService::Firestore,
            SignInService::RealtimeDatabaseInstances
        ]
    );
    // A credential that lost the listing's scope still asks for it.
    let selection = ServiceSelection::of_credential(&GrantedScopes::from_answer(Some(FIREBASE)));
    assert!(selection.contains(SignInService::Projects));
    assert!(selection.contains(SignInService::Authentication));
}

#[test]
fn what_was_granted_is_read_from_the_answer_and_never_assumed() {
    covers!("CON-105");
    let granted = GrantedScopes::from_answer(Some(&format!(
        "openid https://www.googleapis.com/auth/userinfo.email {DATASTORE}"
    )));
    assert!(!granted.lists_projects());
    assert_eq!(
        granted.by_service(),
        [
            (SignInService::Projects, false),
            (SignInService::Firestore, true),
            (SignInService::Authentication, false),
            (SignInService::RealtimeDatabaseInstances, false),
            (SignInService::StorageBuckets, false),
        ]
    );
    let nothing = GrantedScopes::from_answer(None);
    assert!(nothing.by_service().iter().all(|(_, granted)| !granted));
    // Text that is no scope is left out.
    let odd = GrantedScopes::from_answer(Some("a\u{e9} \u{1}  b"));
    assert_eq!(odd.scopes().collect::<Vec<_>>(), ["b"]);
}

#[test]
fn granting_one_more_asks_again_for_everything_granted_and_the_new_scope() {
    covers!("CON-105");
    let granted = GrantedScopes::from_answer(Some(&format!(
        "openid https://www.googleapis.com/auth/userinfo.email {FIREBASE_READONLY} {DATASTORE} \
         https://www.googleapis.com/auth/unknown.to.firecraft"
    )));
    assert_eq!(
        granted
            .grant_one_more(SignInService::Authentication)
            .as_list(),
        ["openid", "email", DATASTORE, FIREBASE_READONLY, FIREBASE]
    );
    // Even when the listing's scope was refused before, it is asked for again.
    let granted = GrantedScopes::from_answer(Some(DATASTORE));
    assert_eq!(
        granted.grant_one_more(SignInService::Firestore).as_list(),
        ["openid", "email", DATASTORE, FIREBASE_READONLY]
    );
}

proptest! {
    #![proptest_config(config(512))]

    /// Whatever `scope` an answer holds, only printable ASCII scopes without a space are kept,
    /// and a service counts as granted only if all its scopes were listed.
    #[test]
    fn any_scope_member_is_read_without_assuming_a_grant(
        text in firecraft_testkit::property::hostile_text(120),
    ) {
        covers!(P: "CON-105");
        let granted = GrantedScopes::from_answer(Some(&text));
        for scope in granted.scopes() {
            prop_assert!(!scope.is_empty());
            prop_assert!(scope.bytes().all(|byte| (0x21..=0x7e).contains(&byte)));
            prop_assert!(text.split(' ').any(|part| part == scope));
        }
        for (service, covered) in granted.by_service() {
            let listed = service
                .scopes()
                .iter()
                .all(|scope| text.split(' ').any(|part| part == *scope));
            prop_assert_eq!(covered, listed);
        }
    }
}
