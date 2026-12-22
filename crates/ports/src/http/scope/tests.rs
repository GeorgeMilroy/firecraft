//! The scope of SEC-027: each rule at the port, through `admit`, as every adapter and stand-in
//! runs it; and the property that a Firestore request is admitted exactly when its path's project
//! segment is the connection's.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code; a wrong sum fails the test"
)]

use std::sync::Arc;

use firecraft_model::{Category, Error};
use firecraft_testkit::covers;
use firecraft_testkit::property::config;
use firecraft_testkit::property::proptest::prelude::*;
use url::Url;

use super::{BUCKET_OUTSIDE_SCOPE, INSTANCE_OUTSIDE_SCOPE, PROJECT_OUTSIDE_SCOPE, ResourceScope};
use crate::egress::{DestinationClass, EgressPolicy, Redirect};
use crate::http::{HttpRequest, Method, admit};

const NUMBER: &str = "123456789012";

/// The connection of these tests: `demo-project`, with one instance and one bucket.
fn scope() -> ResourceScope {
    ResourceScope::project("demo-project")
        .with_instance_host("demo-db.europe-west1.firebasedatabase.app")
        .with_bucket("demo-project.firebasestorage.app")
}

/// A `GET` made with a connection's credential: it carries a made-up token.
fn get(url: &str) -> HttpRequest {
    HttpRequest::new(
        DestinationClass::RealProject,
        Method::Get,
        Url::parse(url).unwrap(),
    )
    .unwrap()
    .with_header("authorization", "Bearer synthetic-token")
    .unwrap()
}

/// What `admit` says of `url` sent with `scope`.
fn judged(scope: &ResourceScope, url: &str) -> Result<(), Error> {
    admit(
        &EgressPolicy::fixed(),
        &get(url).with_scope(Arc::new(scope.clone())),
    )
    .map(|_| ())
}

fn assert_refused(scope: &ResourceScope, url: &str, code: firecraft_model::ErrorCode) {
    let error = judged(scope, url).expect_err(url);
    assert_eq!(error.code(), code, "{url}");
    assert_eq!(error.category(), Category::InvalidInput, "{url}");
    assert!(
        error.facts().is_empty(),
        "nothing of the URL is in the error: {url}"
    );
}

#[test]
fn a_firestore_request_names_the_connections_project_by_id_or_known_number() {
    covers!("SEC-027");
    let scope = scope();
    for url in [
        "https://firestore.googleapis.com/v1/projects/demo-project/databases",
        "https://firestore.googleapis.com/v1/projects/demo-project/databases/(default)/documents:commit",
        // The server reads a percent-encoded segment decoded: this is the same project.
        "https://firestore.googleapis.com/v1/projects/demo%2Dproject/databases",
    ] {
        judged(&scope, url).expect(url);
    }
    for url in [
        "https://firestore.googleapis.com/v1/projects/demo-other/databases",
        "https://firestore.googleapis.com/v1/projects/Demo-Project/databases",
        "https://firestore.googleapis.com/v1/projects/demo-project%00/databases",
        "https://firestore.googleapis.com/v1/projects/demo-other%2Fx/databases",
        "https://firestore.googleapis.com/v1/projects/demo-%zzproject/databases",
        "https://firestore.googleapis.com/v1/projects/demo-%FFproject/databases",
        // A spelling of `projects` does not hide the project after it.
        "https://firestore.googleapis.com/v1/PROJECTS/demo-other/databases",
        "https://firestore.googleapis.com/v1/%70rojects/demo-other/databases",
        "https://firestore.googleapis.com/v1//projects/demo-other/databases",
        // A path that names no project cannot be shown to be the connection's.
        "https://firestore.googleapis.com/v1/x",
        "https://firestore.googleapis.com/v1/projects",
        // The number, before the connection knows it.
        "https://firestore.googleapis.com/v1/projects/123456789012/databases",
    ] {
        assert_refused(&scope, url, PROJECT_OUTSIDE_SCOPE);
    }
    let numbered = scope.clone().with_number(NUMBER);
    judged(
        &numbered,
        "https://firestore.googleapis.com/v1/projects/123456789012/databases",
    )
    .unwrap();
    assert_refused(
        &numbered,
        "https://firestore.googleapis.com/v1/projects/123456789013/databases",
        PROJECT_OUTSIDE_SCOPE,
    );
}

/// A segment that holds an encoded slash, backslash or dot segment can hide the project, the
/// instance or the bucket a server reads, and is refused on every host the guard knows (SEC-027).
#[test]
fn an_encoded_separator_hides_no_project_instance_or_bucket() {
    covers!("SEC-027");
    let scope = scope();
    for url in [
        "https://identitytoolkit.googleapis.com/v1/projects%2Fdemo-other/accounts:query",
        "https://identitytoolkit.googleapis.com/v1/projects%5Cdemo-other/accounts:query",
        "https://identitytoolkit.googleapis.com/v1%2Fprojects%2fdemo-other/accounts:query",
        "https://identitytoolkit.googleapis.com/v1/projects/demo-project/x%2F..%2F..%2Fdemo-other",
        "https://firebase.googleapis.com/v1beta1/projects%2Fdemo-other/webApps",
        "https://firebase.googleapis.com/v1beta1/projects/demo-project%2F..%2Fdemo-other",
        "https://oauth2.googleapis.com/v1/projects%2Fdemo-other",
        "https://firestore.googleapis.com/v1/x%2F..%2Fprojects/demo-project/databases",
        "https://firestore.googleapis.com/v1/projects/demo-project/databases%2F..%2F..%2Fdemo-other/documents",
        "https://firestore.googleapis.com/v1/projects/demo-project/databases/..%5C..%5C..%5Cdemo-other/documents",
        "https://firebasedatabase.googleapis.com/v1beta/projects/demo-project/locations/x/instances%2Fdemo-other",
        "https://firebasestorage.googleapis.com/v1beta/projects/demo-project/buckets%2Fdemo-other.appspot.com",
    ] {
        assert_refused(&scope, url, PROJECT_OUTSIDE_SCOPE);
    }
    for url in [
        "https://storage.googleapis.com/storage/v1%2Fb/b/demo-project.firebasestorage.app/o",
        "https://storage.googleapis.com/storage/v1/b/demo-project.firebasestorage.app/o%2F..%2F..%2Fdemo-other",
        "https://storage.googleapis.com/storage/v1/b/demo-project.firebasestorage.app/o/a/copyTo%2Fb%2Fdemo-other/o/a",
        "https://firebasestorage.googleapis.com/v0/b/demo-project.firebasestorage.app/x%2F..%2F..%2Fdemo-other",
    ] {
        assert_refused(&scope, url, BUCKET_OUTSIDE_SCOPE);
    }
    // What follows the resource is free text: a document ID and an object's name may hold one.
    for url in [
        "https://firestore.googleapis.com/v1/projects/demo-project/databases/(default)/documents/users/a%2Fb",
        "https://firestore.googleapis.com/v1/projects/demo-project/databases/(default)/documents/users/a%5Cb/orders",
        "https://storage.googleapis.com/storage/v1/b/demo-project.firebasestorage.app/o/images%2Fa.png",
        "https://storage.googleapis.com/storage/v1/b/demo-project.firebasestorage.app/o/a%2Fb/copyTo/b/demo-project.firebasestorage.app/o/c%2Fd",
        "https://firebasestorage.googleapis.com/v0/b/demo-project.firebasestorage.app/o/images%2Fa.png",
    ] {
        judged(&scope, url).expect(url);
    }
}

#[test]
fn an_instance_or_a_bucket_outside_the_resource_set_is_refused() {
    covers!("SEC-027");
    let scope = scope();
    judged(
        &scope,
        "https://demo-db.europe-west1.firebasedatabase.app/users.json",
    )
    .unwrap();
    for url in [
        "https://other-db.europe-west1.firebasedatabase.app/users.json",
        "https://demo-db.firebaseio.com/users.json",
        "https://demo-db.us-central1.firebasedatabase.app/.json",
    ] {
        assert_refused(&scope, url, INSTANCE_OUTSIDE_SCOPE);
    }
    for url in [
        "https://storage.googleapis.com/storage/v1/b/demo-project.firebasestorage.app/o",
        "https://storage.googleapis.com/upload/storage/v1/b/demo-project.firebasestorage.app/o",
        "https://storage.googleapis.com/download/storage/v1/b/demo-project.firebasestorage.app/o/a",
        "https://firebasestorage.googleapis.com/v0/b/demo-project.firebasestorage.app/o/a",
        "https://firebasestorage.googleapis.com/v1beta/projects/demo-project/buckets",
        "https://firebasestorage.googleapis.com/v1beta/projects/demo-project/buckets/demo-project.firebasestorage.app",
    ] {
        judged(&scope, url).expect(url);
    }
    for url in [
        "https://storage.googleapis.com/storage/v1/b/other-bucket/o",
        "https://storage.googleapis.com/storage/v1/b/demo-project.firebasestorage.app%2E/o",
        "https://storage.googleapis.com/upload/storage/v1/b/other-bucket/o",
        // A bucket listing, the XML API and any other form name no bucket of the set.
        "https://storage.googleapis.com/storage/v1/b",
        "https://storage.googleapis.com/demo-project.firebasestorage.app/a",
        "https://firebasestorage.googleapis.com/v0/b/other-bucket/o/a",
        "https://firebasestorage.googleapis.com/v1beta/projects/demo-project/buckets/other:addFirebase",
    ] {
        assert_refused(&scope, url, BUCKET_OUTSIDE_SCOPE);
    }
    assert_refused(
        &scope,
        "https://firebasestorage.googleapis.com/v1beta/projects/demo-other/buckets",
        PROJECT_OUTSIDE_SCOPE,
    );
}

/// The requests of M1 that carry a credential name no database, instance or bucket: the project
/// listing passes any scope, `projects.get` and the probes pass the connection's own, and the
/// instance listing passes with the number the connection test reads first.
#[test]
fn the_management_requests_name_only_the_connections_project() {
    covers!("SEC-027");
    let scope = scope();
    for url in [
        "https://firebase.googleapis.com/v1beta1/projects",
        "https://firebase.googleapis.com/v1beta1/projects?pageToken=x",
        "https://firebase.googleapis.com/v1beta1/projects/demo-project",
        "https://identitytoolkit.googleapis.com/v1/projects/demo-project/accounts:batchGet",
        "https://firebasedatabase.googleapis.com/v1beta/projects/demo-project/locations/-/instances",
        "https://oauth2.googleapis.com/token",
    ] {
        judged(&scope, url).expect(url);
    }
    for url in [
        "https://firebase.googleapis.com/v1beta1/projects/demo-other",
        "https://firebase.googleapis.com/v1beta1/projects/123456789012",
        "https://identitytoolkit.googleapis.com/v1/projects/demo-other/accounts:batchGet",
        "https://firebasedatabase.googleapis.com/v1beta/projects/demo-other/locations/-/instances",
        // A number the connection does not know is refused here as anywhere.
        "https://firebasedatabase.googleapis.com/v1beta/projects/123456789012/locations/-/instances",
    ] {
        assert_refused(&scope, url, PROJECT_OUTSIDE_SCOPE);
    }
    // The connection test alone may list the instances by a number it has just read, and
    // nothing else by it.
    let learning = scope.clone().learning_number();
    judged(
        &learning,
        "https://firebasedatabase.googleapis.com/v1beta/projects/123456789012/locations/-/instances",
    )
    .unwrap();
    for url in [
        "https://firebasedatabase.googleapis.com/v1beta/projects/123456789012/locations/-/instances/demo-db",
        "https://firebasedatabase.googleapis.com/v1beta/projects/123456789012/locations/-/instances/demo-db:disable",
        "https://firebasedatabase.googleapis.com/v1beta/projects/123456789012",
        "https://firebase.googleapis.com/v1beta1/projects/123456789012",
        "https://firestore.googleapis.com/v1/projects/123456789012/databases/(default)/documents",
        "https://firebasedatabase.googleapis.com/v1beta/projects/demo-other/locations/-/instances",
    ] {
        assert_refused(&learning, url, PROJECT_OUTSIDE_SCOPE);
    }
    // Once the number is known, the instance listing names it or nothing.
    let numbered = scope.with_number(NUMBER);
    judged(
        &numbered,
        "https://firebasedatabase.googleapis.com/v1beta/projects/123456789012/locations/-/instances",
    )
    .unwrap();
    assert_refused(
        &numbered,
        "https://firebasedatabase.googleapis.com/v1beta/projects/1/locations/-/instances",
        PROJECT_OUTSIDE_SCOPE,
    );
}

/// The scope of a listing made before any project is chosen admits the listing and nothing that
/// names a project, an instance or a bucket.
#[test]
fn an_accounts_scope_reaches_no_project() {
    covers!("SEC-027");
    let account = ResourceScope::account();
    assert!(!account.names_project());
    judged(&account, "https://firebase.googleapis.com/v1beta1/projects").unwrap();
    assert_refused(
        &account,
        "https://firebase.googleapis.com/v1beta1/projects/demo-project",
        PROJECT_OUTSIDE_SCOPE,
    );
    assert_refused(
        &account,
        "https://firestore.googleapis.com/v1/projects/demo-project/databases",
        PROJECT_OUTSIDE_SCOPE,
    );
    assert_refused(
        &account,
        "https://demo-db.firebaseio.com/.json",
        INSTANCE_OUTSIDE_SCOPE,
    );
    assert_refused(
        &account,
        "https://storage.googleapis.com/storage/v1/b/demo/o",
        BUCKET_OUTSIDE_SCOPE,
    );
    // A number given to an account's scope names no project either.
    assert!(!account.with_number(NUMBER).names_project());
}

/// A request without a scope is judged as in M1; a scoped one is refused before it counts as
/// sent, and a redirect hop keeps the scope and is judged again while it carries the credential.
/// A copy or a rewrite names a second bucket after the source object: both are judged, so a
/// credentialed write never lands in a bucket outside the set.
#[test]
fn every_bucket_a_storage_path_names_is_in_the_resource_set() {
    covers!("SEC-027");
    let scope = scope().with_bucket("demo-archive");
    for url in [
        "https://storage.googleapis.com/storage/v1/b/demo-project.firebasestorage.app/o/a/copyTo/b/demo-archive/o/a",
        "https://storage.googleapis.com/storage/v1/b/demo-archive/o/a/rewriteTo/b/demo-project.firebasestorage.app/o/b",
        // An object may be named as a verb or as `b` is: its name is one segment.
        "https://storage.googleapis.com/storage/v1/b/demo-archive/o/copyTo",
        "https://storage.googleapis.com/storage/v1/b/demo-archive/o/b",
        "https://storage.googleapis.com/storage/v1/b/demo-archive/o/a%2Fb%2Fother-bucket/acl/allUsers",
    ] {
        judged(&scope, url).expect(url);
    }
    for url in [
        "https://storage.googleapis.com/storage/v1/b/demo-archive/o/a/copyTo/b/other-bucket/o/a",
        "https://storage.googleapis.com/storage/v1/b/demo-archive/o/a/rewriteTo/b/other-bucket/o/a",
        "https://storage.googleapis.com/storage/v1/b/demo-archive/o/a/rewriteTo/%62/other-bucket/o/a",
        "https://storage.googleapis.com/upload/storage/v1/b/demo-archive/o/a/copyTo/b/other-bucket/o/a",
        // A destination that is announced and not named.
        "https://storage.googleapis.com/storage/v1/b/demo-archive/o/a/copyTo/b",
    ] {
        assert_refused(&scope, url, BUCKET_OUTSIDE_SCOPE);
    }
}

/// A request to an instance host can name another database by `ns`: only the host's own
/// instance is admitted there, however the parameter's name is spelled.
#[test]
fn an_instance_request_names_no_other_database_by_its_query() {
    covers!("SEC-027");
    let scope = scope();
    for url in [
        "https://demo-db.europe-west1.firebasedatabase.app/a.json?shallow=true",
        "https://demo-db.europe-west1.firebasedatabase.app/a.json?ns=demo-db",
    ] {
        judged(&scope, url).expect(url);
    }
    for url in [
        "https://demo-db.europe-west1.firebasedatabase.app/.json?ns=other-db",
        "https://demo-db.europe-west1.firebasedatabase.app/.json?NS=other-db",
        "https://demo-db.europe-west1.firebasedatabase.app/.json?%6Es=other-db",
        "https://demo-db.europe-west1.firebasedatabase.app/.json?ns=demo-db&ns=other-db",
        "https://demo-db.europe-west1.firebasedatabase.app/.json?ns=",
    ] {
        assert_refused(&scope, url, INSTANCE_OUTSIDE_SCOPE);
    }
}

/// The management API names an instance in its path: it is one of the connection's, as a bucket
/// named on the Firebase Storage host is.
#[test]
fn a_management_request_names_only_an_instance_of_the_resource_set() {
    covers!("SEC-027");
    let scope = scope();
    for url in [
        "https://firebasedatabase.googleapis.com/v1beta/projects/demo-project/locations/-/instances",
        "https://firebasedatabase.googleapis.com/v1beta/projects/demo-project/locations/europe-west1/instances/demo-db",
        "https://firebasedatabase.googleapis.com/v1beta/projects/demo-project/locations/europe-west1/instances/demo-db:disable",
    ] {
        judged(&scope, url).expect(url);
    }
    for url in [
        "https://firebasedatabase.googleapis.com/v1beta/projects/demo-project/locations/-/instances/other-db",
        "https://firebasedatabase.googleapis.com/v1beta/projects/demo-project/locations/-/instances/other-db:disable",
        "https://firebasedatabase.googleapis.com/v1beta/projects/demo-project/locations/-/INSTANCES/other-db",
        "https://firebasedatabase.googleapis.com/v1beta/projects/demo-project/locations/-/instances/demo-db.europe-west1",
    ] {
        assert_refused(&scope, url, INSTANCE_OUTSIDE_SCOPE);
    }
    // The scope of the connection test lists by a number, and names no instance by it.
    let learning = ResourceScope::project("demo-project").learning_number();
    assert_refused(
        &learning,
        &format!(
            "https://firebasedatabase.googleapis.com/v1beta/projects/{NUMBER}/locations/-/instances/other-db"
        ),
        PROJECT_OUTSIDE_SCOPE,
    );
}

/// A credential that goes to a real project without a scope is judged as one sent before any
/// project is chosen: it reaches no project, instance or bucket, whoever attached it.
#[test]
fn a_credential_without_a_scope_reaches_no_resource() {
    covers!("SEC-027");
    for (url, code) in [
        (
            "https://firestore.googleapis.com/v1/projects/demo-project/databases",
            PROJECT_OUTSIDE_SCOPE,
        ),
        (
            "https://firebase.googleapis.com/v1beta1/projects/demo-project",
            PROJECT_OUTSIDE_SCOPE,
        ),
        (
            "https://storage.googleapis.com/storage/v1/b/demo-project.firebasestorage.app/o",
            BUCKET_OUTSIDE_SCOPE,
        ),
        (
            "https://demo-db.europe-west1.firebasedatabase.app/.json",
            INSTANCE_OUTSIDE_SCOPE,
        ),
    ] {
        let error = admit(&EgressPolicy::fixed(), &get(url)).expect_err(url);
        assert_eq!(error.code(), code, "{url}");
    }
    // What names no resource still leaves: the token's own description, a listing of projects.
    for url in [
        "https://oauth2.googleapis.com/tokeninfo",
        "https://firebase.googleapis.com/v1beta1/projects",
    ] {
        admit(&EgressPolicy::fixed(), &get(url)).expect(url);
    }
    // Without a credential there is nothing to keep in: the request is judged as any other.
    let bare = HttpRequest::new(
        DestinationClass::RealProject,
        Method::Get,
        Url::parse("https://firestore.googleapis.com/v1/projects/demo-other/databases").unwrap(),
    )
    .unwrap();
    admit(&EgressPolicy::fixed(), &bare).unwrap();
}

/// A hop to another origin carries no credential (SEC-023): it is then no request made with the
/// connection's credential, and is judged as any other.
#[test]
fn the_scope_goes_with_every_copy_and_redirect_hop() {
    covers!("SEC-027", "SEC-023");
    let other = "https://firestore.googleapis.com/v1/projects/demo-other/databases";
    let without_credential = HttpRequest::new(
        DestinationClass::RealProject,
        Method::Get,
        Url::parse(other).unwrap(),
    )
    .unwrap()
    .with_scope(Arc::new(scope()));
    admit(&EgressPolicy::fixed(), &without_credential).unwrap();

    let departures = crate::Departures::new();
    let scoped = get(other)
        .with_departures(departures.clone())
        .with_scope(Arc::new(scope()));
    assert!(scoped.scope().is_some());
    let copy = scoped.duplicate();
    assert_eq!(copy.scope(), Some(&scope()));
    let error = admit(&EgressPolicy::fixed(), &copy).unwrap_err();
    assert_eq!(error.code(), PROJECT_OUTSIDE_SCOPE);
    assert_eq!(departures.sent(), 0, "a refused request has not left");

    let own = "https://firestore.googleapis.com/v1/projects/demo-project/databases";
    for status in [302, 307] {
        let request = get(own).with_scope(Arc::new(scope()));
        admit(&EgressPolicy::fixed(), &request).unwrap();
        let redirect: Redirect = EgressPolicy::fixed()
            .redirect(request.url(), status, other)
            .unwrap();
        let hop = request.follow(&redirect).unwrap();
        assert_eq!(hop.scope(), Some(&scope()), "{status}");
        let error = admit(&EgressPolicy::fixed(), &hop).unwrap_err();
        assert_eq!(error.code(), PROJECT_OUTSIDE_SCOPE, "{status}");
    }
    // A hop to another origin keeps the scope and drops the credential.
    let request = get("https://demo-db.europe-west1.firebasedatabase.app/a.json")
        .with_scope(Arc::new(scope()));
    let redirect = EgressPolicy::fixed()
        .redirect(
            request.url(),
            302,
            "https://storage.googleapis.com/storage/v1/b/other-bucket/o",
        )
        .unwrap();
    let hop = request.follow(&redirect).unwrap();
    assert_eq!(hop.scope(), Some(&scope()));
    assert!(hop.headers().is_empty());
    admit(&EgressPolicy::fixed(), &hop).unwrap();
    // A later scope replaces an earlier one.
    let replaced = get(other)
        .with_scope(Arc::new(ResourceScope::project("demo-other")))
        .with_scope(Arc::new(scope()));
    assert!(admit(&EgressPolicy::fixed(), &replaced).is_err());
}

#[test]
fn the_debug_form_names_no_project_host_or_bucket() {
    covers!("SEC-041");
    let shown = format!("{:?}", scope().with_number(NUMBER));
    for secret in [
        "demo-project",
        NUMBER,
        "demo-db",
        "firebasestorage",
        "firebasedatabase",
    ] {
        assert!(!shown.contains(secret), "{shown}");
    }
    assert!(shown.contains("instance_hosts: 1"), "{shown}");
}

// ----- the property ----------------------------------------------------------------------------

/// The characters a URL parser leaves alone in a path segment.
fn is_unreserved(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~')
}

/// `text` percent-decoded, written apart from the module's own decoder: `None` when a `%` is not
/// followed by two hexadecimal digits or the bytes are not UTF-8.
fn spec_decode(text: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find('%') {
        bytes.extend_from_slice(rest.get(..at)?.as_bytes());
        let hex = rest.get(at + 1..at + 3)?;
        if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        bytes.push(u8::from_str_radix(hex, 16).ok()?);
        rest = rest.get(at + 3..)?;
    }
    bytes.extend_from_slice(rest.as_bytes());
    String::from_utf8(bytes).ok()
}

/// How a segment is spelled from a text: each character kept, or percent-encoded with upper or
/// lower hexadecimal digits; a character the parser would change is always encoded.
fn spelled(text: &str, encode: &[bool], lower: &[bool]) -> String {
    let mut out = String::new();
    for (index, c) in text.chars().enumerate() {
        let wanted = encode
            .get(index % encode.len().max(1))
            .copied()
            .unwrap_or(false);
        if is_unreserved(c) && !wanted {
            out.push(c);
            continue;
        }
        let mut buffer = [0_u8; 4];
        for byte in c.encode_utf8(&mut buffer).bytes() {
            if lower
                .get(index % lower.len().max(1))
                .copied()
                .unwrap_or(false)
            {
                out.push_str(&format!("%{byte:02x}"));
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    out
}

/// A project ID of the form ProjectId accepts, never a word the path uses on its own.
fn project_id() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9-]{3,20}".prop_filter("a word of the path", |id| {
        !["projects", "databases"].contains(&id.as_str())
    })
}

/// The text a project segment is made from: the connection's ID or number, a case variant, a
/// look-alike, another project, a malformed escape, or any text at all.
fn segment_text(id: String, number: String) -> impl Strategy<Value = String> {
    let upper = id.to_ascii_uppercase();
    let first_upper = {
        let mut chars = id.chars();
        chars
            .next()
            .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
            .unwrap_or_default()
    };
    prop_oneof![
        4 => Just(id.clone()),
        3 => Just(number.clone()),
        1 => Just(upper),
        1 => Just(first_upper),
        1 => Just(format!("{id}%")),
        1 => Just(format!("{id}%G0")),
        1 => Just(format!("{number}0")),
        1 => Just(format!("{id} ")),
        1 => Just(format!("{id}\u{200B}")),
        2 => project_id(),
        2 => firecraft_testkit::property::hostile_text(12),
    ]
}

fn case() -> impl Strategy<Value = (String, String, bool, String, &'static str)> {
    (project_id(), "[1-9][0-9]{5,15}", any::<bool>()).prop_flat_map(|(id, number, known)| {
        (
            Just(id.clone()),
            Just(number.clone()),
            Just(known),
            segment_text(id, number),
            prop::sample::select(vec![
                "projects",
                "PROJECTS",
                "Projects",
                "%70rojects",
                "pro%6Aects",
            ]),
        )
    })
}

proptest! {
    #![proptest_config(config(5_000))]

    /// For any project ID, number and path, a Firestore request is admitted exactly when its
    /// path's project segment, decoded, equals the ID, or the number once the connection knows
    /// it; a percent-encoded or case variant of another segment never slips through, and a
    /// segment that does not decode is refused (SEC-027).
    #[test]
    fn a_firestore_request_is_admitted_exactly_when_its_project_segment_is_the_connections(
        (id, number, known, text, keyword) in case(),
        encode in prop::collection::vec(any::<bool>(), 1..6),
        lower in prop::collection::vec(any::<bool>(), 1..6),
    ) {
        covers!(P: "ARC-004");
        let segment = if text.contains('%') && spec_decode(&text).is_none() {
            // A malformed escape is sent as it is, since the parser keeps a `%` that starts none;
            // only the characters the parser would change are encoded.
            text.chars()
                .map(|c| {
                    if c == '%' || is_unreserved(c) {
                        c.to_string()
                    } else {
                        spelled(&c.to_string(), &[true], &lower)
                    }
                })
                .collect()
        } else {
            spelled(&text, &encode, &lower)
        };
        // A segment that is a dot segment once decoded is removed by the parser, not sent.
        prop_assume!(!spec_decode(&segment).is_some_and(|decoded| decoded == "." || decoded == ".."));
        let url = format!("https://firestore.googleapis.com/v1/{keyword}/{segment}/databases/(default)/documents");
        let parsed = Url::parse(&url).unwrap();
        // The segment reaches the server as it was written.
        let sent: Vec<&str> = parsed.path_segments().unwrap().collect();
        prop_assert_eq!(sent.get(2).copied(), Some(segment.as_str()), "{}", url);

        let mut scope = ResourceScope::project(id.clone());
        if known {
            scope = scope.with_number(number.clone());
        }
        let expected = spec_decode(&segment)
            .is_some_and(|decoded| decoded == id || (known && decoded == number));
        let admitted = judged(&scope, &url);
        prop_assert_eq!(admitted.is_ok(), expected, "{} {:?}", url, admitted);
        if let Err(error) = admitted {
            prop_assert_eq!(error.code(), PROJECT_OUTSIDE_SCOPE);
        }
    }
}
