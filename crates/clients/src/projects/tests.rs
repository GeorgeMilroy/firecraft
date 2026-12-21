use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use super::{
    MAX_PAGE_TOKEN_LEN, MAX_PAGES, ProjectState, list_projects, list_projects_page, project_number,
    read_page,
};
use crate::exchange::ClientError;
use crate::json::{self, Limits};
use crate::refusal::RefusalKind;
use crate::request::{ProjectId, Request};
use firecraft_model::Category;
use firecraft_ports::fakes::{FakeHttpClient, ScriptedResponse, block_on};
use firecraft_ports::http::limits;
use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, json_value};

fn ok(body: &str) -> ScriptedResponse {
    ScriptedResponse::new(200).with_chunk(body.as_bytes().to_vec())
}

fn page(ids: &[&str], next: Option<&str>) -> String {
    let results: Vec<String> = ids
        .iter()
        .map(|id| {
            format!(
                r#"{{"projectId":"{id}","projectNumber":"1","displayName":"Name of {id}","state":"ACTIVE","resources":{{"x":1}},"etag":"e"}}"#
            )
        })
        .collect();
    let next = next.map_or(String::new(), |t| format!(r#","nextPageToken":"{t}""#));
    format!(r#"{{"results":[{}]{next}}}"#, results.join(","))
}

#[test]
fn the_listing_follows_the_page_token_until_there_is_none() {
    covers!("CON-024", "CON-110");
    let http = FakeHttpClient::default();
    http.respond(ok(&page(&["demo-a", "demo-b"], Some("t2"))));
    http.respond(ok(&page(&["demo-c"], Some("t=3&x"))));
    http.respond(ok(&page(&[], Some(""))));
    let listing = block_on(list_projects(&http, &|| false)).unwrap().unwrap();
    assert!(listing.complete);
    assert_eq!(listing.pages, 3);
    let ids: Vec<&str> = listing
        .projects
        .iter()
        .map(|p| p.project_id.as_received())
        .collect();
    assert_eq!(ids, ["demo-a", "demo-b", "demo-c"]);
    assert_eq!(
        listing.projects[0]
            .display_name
            .as_ref()
            .map(|n| n.as_received()),
        Some("Name of demo-a")
    );
    let sent = http.sent();
    let queries: Vec<Option<&str>> = sent.iter().map(|r| r.url().query()).collect();
    assert_eq!(
        queries,
        [None, Some("pageToken=t2"), Some("pageToken=t%3D3%26x")]
    );
    for request in &sent {
        assert_eq!(request.url().host_str(), Some("firebase.googleapis.com"));
        assert_eq!(request.url().path(), "/v1beta1/projects");
        assert!(
            request.headers().is_empty(),
            "no header is added by the client"
        );
    }
}

#[test]
fn the_listing_stops_after_a_hundred_pages_and_says_it_is_incomplete() {
    covers!("CON-024");
    let http = FakeHttpClient::default();
    for index in 0..=MAX_PAGES {
        http.respond(ok(&page(&["demo-project"], Some(&format!("t{index}")))));
    }
    let listing = block_on(list_projects(&http, &|| false)).unwrap().unwrap();
    assert!(!listing.complete);
    assert_eq!(listing.pages, MAX_PAGES);
    assert_eq!(http.sent().len(), 100);
    assert_eq!(http.unused_responses(), 1, "no 101st request");
}

#[test]
fn the_listing_can_be_cancelled_between_pages() {
    covers!("ARC-037");
    let http = FakeHttpClient::default();
    http.respond(ok(&page(&["demo-a"], Some("t2"))));
    http.respond(ok(&page(&["demo-b"], Some("t3"))));
    let asked = AtomicU32::new(0);
    let cancelled = || asked.fetch_add(1, Ordering::SeqCst) >= 1;
    let error = block_on(list_projects(&http, &cancelled))
        .unwrap()
        .unwrap_err();
    assert_eq!(error.error().category(), Category::Cancelled);
    assert_eq!(http.sent().len(), 1, "no request after the cancellation");
}

#[test]
fn a_refused_listing_gives_the_refusal_with_the_api_and_project_it_names() {
    covers!("CON-024", "CON-103");
    let http = FakeHttpClient::default();
    http.respond(ScriptedResponse::new(403).with_chunk(
        br#"{"error":{"code":403,"status":"PERMISSION_DENIED","details":[{"@type":"type.googleapis.com/google.rpc.ErrorInfo","reason":"SERVICE_DISABLED","domain":"googleapis.com","metadata":{"consumer":"projects/123456789012","service":"firebase.googleapis.com"}}]}}"#.to_vec(),
    ));
    let error = block_on(list_projects(&http, &|| false))
        .unwrap()
        .unwrap_err();
    let ClientError::Refused(refusal) = error else {
        panic!("{error:?}");
    };
    assert_eq!(refusal.request(), Request::ProjectList);
    assert_eq!(refusal.kind(), RefusalKind::ServiceDisabled);
    assert_eq!(
        refusal.service().map(|s| s.as_received()),
        Some("firebase.googleapis.com")
    );
    assert_eq!(
        refusal.project().map(|s| s.as_received()),
        Some("projects/123456789012")
    );
}

#[test]
fn a_page_above_the_limit_or_not_as_documented_fails_without_its_text() {
    covers!("SEC-061", "CON-024");
    let mut huge = page(&["demo-project"], None).into_bytes();
    huge.resize(limits::PROBE_ANSWER + 1, b' ');
    for (body, code) in [
        (huge, "http.body_too_large"),
        (b"[]".to_vec(), "clients.answer_unexpected"),
        (
            br#"{"results":[{"displayName":"demo-hidden"}]}"#.to_vec(),
            "clients.answer_unexpected",
        ),
        (
            br#"{"results":{"projectId":"demo-hidden"}}"#.to_vec(),
            "clients.answer_unexpected",
        ),
        (
            br#"{"results":[], "nextPageToken": 3}"#.to_vec(),
            "clients.answer_unexpected",
        ),
        (
            br#"{"results":[], "results": []}"#.to_vec(),
            "clients.answer_unexpected",
        ),
        (
            b"{\"results\":[{\"projectId\":\"demo-hidden\"}".to_vec(),
            "clients.answer_unexpected",
        ),
    ] {
        let http = FakeHttpClient::default();
        http.respond(ScriptedResponse::new(200).with_chunk(body));
        let error = block_on(list_projects_page(&http, None))
            .unwrap()
            .unwrap_err();
        let ClientError::Failed(failure) = &error else {
            panic!("{error:?}");
        };
        assert_eq!(failure.code().as_str(), code);
        assert!(!format!("{error:?} {failure}").contains("demo-hidden"));
    }
    // A token longer than a URL should hold is not what the API documents.
    let long = format!(
        r#"{{"nextPageToken":"{}"}}"#,
        "t".repeat(MAX_PAGE_TOKEN_LEN + 1)
    );
    let value = json::read(
        long.as_bytes(),
        Limits {
            max_bytes: usize::MAX,
            max_depth: 4,
        },
    )
    .unwrap();
    assert_eq!(read_page(&value), None);
}

#[test]
fn only_the_display_name_the_id_and_the_state_are_read() {
    covers!("CON-024", "SEC-128");
    let value = json::read(
        br#"{"results":[
          {"projectId":"demo-a","state":"DELETED","displayName":"\u202eA\nB"},
          {"projectId":"demo-b","state":"SOMETHING_NEW","resources":{"hostingSite":"x"}},
          {"projectId":"demo-c"}]}"#,
        Limits {
            max_bytes: usize::MAX,
            max_depth: 8,
        },
    )
    .unwrap();
    let page = read_page(&value).unwrap();
    assert_eq!(page.next, None);
    let states: Vec<ProjectState> = page.projects.iter().map(|p| p.state).collect();
    assert_eq!(
        states,
        [
            ProjectState::Deleted,
            ProjectState::Unspecified,
            ProjectState::Unspecified
        ]
    );
    // Returned as it came, for the interface to clean (SEC-128).
    assert_eq!(
        page.projects[0]
            .display_name
            .as_ref()
            .map(|n| n.as_received()),
        Some("\u{202e}A\nB")
    );
    assert_eq!(page.projects[2].display_name, None);
    assert!(!format!("{page:?}").contains("demo-"));
}

#[test]
fn the_project_number_is_read_from_projects_get() {
    covers!("CON-002");
    let http = FakeHttpClient::default();
    http.respond(ok(
        r#"{"projectId":"demo-project","projectNumber":"123456789012","displayName":"x"}"#,
    ));
    http.respond(ok(r#"{"projectId":"demo-project","projectNumber":"12x"}"#));
    let project = ProjectId::parse("demo-project").unwrap();
    let number = block_on(project_number(&http, &project)).unwrap().unwrap();
    assert_eq!(number.as_str(), "123456789012");
    let sent = http.sent();
    assert_eq!(sent[0].url().path(), "/v1beta1/projects/demo-project");
    let bad = block_on(project_number(&http, &project))
        .unwrap()
        .unwrap_err();
    assert_eq!(bad.error().code().as_str(), "clients.answer_unexpected");
}

/// The number later admits requests that name the project by it, so it is taken only from an
/// answer that names the project asked for (CON-040, SEC-027).
#[test]
fn a_number_is_not_taken_from_an_answer_that_names_another_project() {
    covers!("SEC-027");
    let project = ProjectId::parse("demo-project").unwrap();
    for answer in [
        r#"{"projectId":"demo-other","projectNumber":"123456789012"}"#,
        r#"{"projectId":"DEMO-PROJECT","projectNumber":"123456789012"}"#,
        r#"{"projectId":7,"projectNumber":"123456789012"}"#,
        r#"{"projectNumber":"123456789012"}"#,
    ] {
        let http = FakeHttpClient::default();
        http.respond(ok(answer));
        let refused = block_on(project_number(&http, &project))
            .unwrap()
            .unwrap_err();
        assert_eq!(
            refused.error().code().as_str(),
            "clients.answer_unexpected",
            "{answer}"
        );
    }
}

#[test]
fn a_redirect_is_not_followed() {
    covers!("SEC-023", "CON-024");
    let http = FakeHttpClient::default();
    http.respond(
        ScriptedResponse::new(302)
            .with_header(
                "location",
                "https://firebase.googleapis.com/v1beta1/projects",
            )
            .unwrap(),
    );
    let error = block_on(list_projects_page(&http, None))
        .unwrap()
        .unwrap_err();
    assert_eq!(
        error.error().code().as_str(),
        "clients.redirect_not_followed"
    );
    assert_eq!(http.sent().len(), 1);
}

proptest! {
    #![proptest_config(config(256))]

    #[test]
    fn any_page_gives_projects_or_a_located_failure_and_shows_none_of_it(
        value in json_value(4),
        bytes in prop::collection::vec(any::<u8>(), 0..128),
    ) {
        covers!(P: "SEC-061", "ARC-004", "CON-024");
        for body in [value.to_string().into_bytes(), bytes.clone()] {
            let http = FakeHttpClient::default();
            http.respond(ScriptedResponse::new(200).with_chunk(body.clone()));
            let result = block_on(list_projects_page(&http, None)).unwrap();
            if let Err(error) = result {
                let failure = error.error();
                prop_assert!(matches!(
                    failure.code().as_str(),
                    "clients.answer_unexpected"
                ));
                // Facts are the request, a place or a limit: no text of the page.
                for fact in failure.facts() {
                    prop_assert!(
                        ["request", "line", "column", "limit"].contains(&fact.name.as_str())
                    );
                }
            }
        }
    }
}

/// The listing's future can be sent to another thread on desktop, as the engine's spawner needs,
/// with a cancellation the engine can share; in the browser nothing more is asked (ARC-041).
#[test]
fn the_listing_can_run_on_another_thread() {
    covers!("ARC-041");
    fn sendable<T: firecraft_ports::MaybeSend>(_: &T) {}
    let http = FakeHttpClient::default();
    http.respond(ok(&page(&["demo-a"], None)));
    let stop = AtomicBool::new(false);
    let cancelled = || stop.load(Ordering::SeqCst);
    let listing = list_projects(&http, &cancelled);
    sendable(&listing);
    let listing = block_on(listing).unwrap().unwrap();
    assert_eq!(listing.projects.len(), 1);
}
