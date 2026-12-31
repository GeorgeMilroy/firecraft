//! Property tests of ARC-004 for the ports: the egress policy and the request and response types
//! every HTTP adapter shares.
//!
//! What reaches this code from outside: URLs, from data or from a user (an emulator address, a
//! pasted instance URL); a redirect's status and `Location`, from the network; response header
//! names and values, from the network; and a response body, chunk by chunk, of any length.
//!
//! The allow list is restated here from spec 003, not read from the module under test, so that a
//! change to the module's tables cannot also change what the properties expect.

#![allow(
    clippy::arithmetic_side_effects,
    reason = "test code: a count of at most a few redirects"
)]

use std::collections::VecDeque;
use std::net::{Ipv4Addr, Ipv6Addr};

use firecraft_model::MonotonicTime;
use firecraft_testkit::covers;
use firecraft_testkit::property::proptest::prelude::*;
use firecraft_testkit::property::{config, draw, host_spelling, hostile_text, url_text};
use url::{Host, Url};

use crate::egress::{Destination, EgressPolicy};
use crate::fakes::block_on;
use crate::http::{CREDENTIAL_HEADERS, CROSS_ORIGIN_HEADERS, MAX_REDIRECTS};
use crate::{BodyStream, BoxFuture, Header, HttpRequest, HttpResponse, Method, RetryCutoff};

/// The fixed hosts of the egress allow list, as spec 003 lists them.
const SPEC_FIXED_HOSTS: [&str; 7] = [
    "oauth2.googleapis.com",
    "firebase.googleapis.com",
    "firestore.googleapis.com",
    "identitytoolkit.googleapis.com",
    "firebasedatabase.googleapis.com",
    "storage.googleapis.com",
    "firebasestorage.googleapis.com",
];

/// The wildcard entries of spec 003, `*.firebaseio.com` and `*.firebasedatabase.app`.
const SPEC_WILDCARDS: [&str; 2] = [".firebaseio.com", ".firebasedatabase.app"];

/// A DNS label as a host name uses it, written out separately from the module's check.
fn is_label(label: &str) -> bool {
    let length_ok = !label.is_empty() && label.len() <= 63;
    let bytes_ok = label
        .bytes()
        .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'));
    length_ok && bytes_ok && !label.starts_with('-') && !label.ends_with('-')
}

/// Whether spec 003 lets FireCraft contact `name` over HTTPS.
fn spec_allows(name: &str) -> bool {
    SPEC_FIXED_HOSTS.contains(&name)
        || SPEC_WILDCARDS.iter().any(|suffix| {
            name.strip_suffix(suffix)
                .is_some_and(|head| !head.is_empty() && head.split('.').all(is_label))
        })
}

/// Whether `host` is one of the three loopback spellings of spec 003.
fn is_spec_loopback(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(name) => *name == "localhost",
        Host::Ipv4(address) => *address == Ipv4Addr::new(127, 0, 0, 1),
        Host::Ipv6(address) => *address == Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1),
    }
}

/// The destination spec 003 gives a parsed URL under the fixed policy, or `None` where it refuses
/// the URL: SEC-020 admits `http` and `https` only, no user name or password, the fixed hosts and
/// the wildcard entries on their default port over HTTPS, and the three loopback spellings. A
/// loopback URL may use plain HTTP (SEC-022) and any port, since the local emulators listen on
/// ports of their own.
fn spec_destination(url: &Url) -> Option<Destination> {
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let host = url.host()?;
    if is_spec_loopback(&host) {
        return Some(Destination::Loopback);
    }
    match host {
        Host::Domain(name) if spec_allows(name) => {
            (url.scheme() == "https" && url.port().is_none()).then_some(Destination::AllowListed)
        }
        _ => None,
    }
}

/// The destination spec 003 gives URL text: refused when it holds a control character, white
/// space or a backslash, which a URL FireCraft builds never holds and which the URL parser would
/// read differently from the text (module documentation of `egress`); otherwise as parsed.
fn spec_parse(text: &str) -> Option<Destination> {
    let clean = !text
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\');
    if !clean {
        return None;
    }
    spec_destination(&Url::parse(text).ok()?)
}

/// The destination classes of SEC-023, restated from its text: Google hosts; this machine and
/// the emulators the user added; the release API.
fn spec_class(destination: Destination) -> &'static str {
    match destination {
        Destination::AllowListed => "Google hosts",
        Destination::Loopback | Destination::UserEmulator => "this machine and its emulators",
        Destination::ReleaseApi => "the release API",
    }
}

/// The form of a URL's host in logs, as SEC-042 states it: a host named exactly on the allow list
/// as it is; a host admitted by a wildcard entry as that entry's pattern; a loopback address as
/// `loopback`; any other host as `other`. The release API host, which the list names exactly, is
/// shown as it is too.
fn spec_log_form(url: &Url) -> String {
    let Some(host) = url.host() else {
        return String::from("other");
    };
    if is_spec_loopback(&host) {
        return String::from("loopback");
    }
    let Host::Domain(name) = host else {
        return String::from("other");
    };
    if SPEC_FIXED_HOSTS.contains(&name) || name == "api.github.com" {
        return String::from(name);
    }
    SPEC_WILDCARDS
        .iter()
        .find(|suffix| {
            name.strip_suffix(*suffix)
                .is_some_and(|head| !head.is_empty() && head.split('.').all(is_label))
        })
        .map_or_else(|| String::from("other"), |suffix| format!("*{suffix}"))
}

/// Checks an admitted URL against spec 003 directly.
fn admitted_as_specified(url: &Url, destination: Destination) -> Result<(), TestCaseError> {
    prop_assert!(
        url.username().is_empty() && url.password().is_none(),
        "{url}"
    );
    let host = url.host();
    prop_assert!(host.is_some(), "{url}");
    let Some(host) = host else {
        return Ok(());
    };
    match destination {
        Destination::Loopback => {
            prop_assert!(is_spec_loopback(&host), "{url} admitted as loopback");
            prop_assert!(matches!(url.scheme(), "http" | "https"), "{url}");
        }
        Destination::AllowListed => {
            prop_assert_eq!(url.scheme(), "https", "{}", url);
            prop_assert!(url.port().is_none(), "{url} admitted with a port");
            let Host::Domain(name) = host else {
                return Err(TestCaseError::fail(format!(
                    "{url}: an address on the list"
                )));
            };
            prop_assert!(spec_allows(name), "{url} admitted for {name:?}");
        }
        // The fixed policy has no conditional host.
        Destination::UserEmulator | Destination::ReleaseApi => {
            return Err(TestCaseError::fail(format!("{url}: {destination:?}")));
        }
    }
    Ok(())
}

/// URLs a request may start from: one of each destination.
const ORIGINS: &[&str] = &[
    "https://firestore.googleapis.com/v1/projects/p/databases/(default)/documents",
    "https://oauth2.googleapis.com/token",
    "https://demo-db.firebaseio.com/a.json",
    "https://demo-db.europe-west1.firebasedatabase.app/",
    "http://127.0.0.1:8080/v1/projects/p",
    "http://localhost:9099/identitytoolkit",
    "http://[::1]:4000/",
    "https://localhost/",
];

/// `Location` values: URLs of every spelling, relative references, and any text.
fn location() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => url_text(),
        2 => prop::sample::select(&[
            "/", "/b", "b", "../b", "?q=1", "#f", "//firestore.googleapis.com/x",
            "//evil.example/", "///evil.example", "https:evil.example", "http:/b",
            "//localhost:8080/", "//127.0.0.1/", "//[::1]/", "//demo-db.firebaseio.com/",
            "//oauth2.googleapis.com:443/", "https://firestore.googleapis.com./",
        ][..])
        .prop_map(String::from),
        1 => hostile_text(24),
    ]
}

/// Header names: the credential and cross-origin ones, ordinary ones and any text.
fn header_name() -> impl Strategy<Value = String> {
    prop_oneof![
        3 => prop::sample::select(&[
            "authorization", "Authorization", "x-goog-api-key", "x-firebase-appcheck",
            "x-goog-user-project", "accept", "Accept-Language", "range", "if-none-match",
            "content-type", "content-encoding", "x-custom", "x-goog-encryption-key",
        ][..])
        .prop_map(String::from),
        1 => "[!#$%&'*+.^_`|~0-9A-Za-z-]{1,12}",
        1 => hostile_text(10),
    ]
}

/// Names under a wildcard entry whose first label is 62, 63 or 64 characters long: a label may
/// be 63 long and no longer, a boundary that random names almost never reach.
fn label_boundary() -> impl Strategy<Value = String> {
    (
        62_usize..=64,
        prop::sample::select(&SPEC_WILDCARDS[..]),
        prop::sample::select(&["", "x."][..]),
    )
        .prop_map(|(length, suffix, outer)| format!("{outer}{}{suffix}", "a".repeat(length)))
}

/// A response body that hands out the given chunks.
struct Chunks(VecDeque<Vec<u8>>);

impl BodyStream for Chunks {
    fn next_chunk(&mut self) -> BoxFuture<'_, Result<Option<Vec<u8>>, firecraft_model::Error>> {
        let next = self.0.pop_front();
        Box::pin(async move { Ok(next) })
    }
}

proptest! {
    #![proptest_config(config(10_000))]

    /// No text, however a URL is spelled (user information, ports, trailing dots, upper case,
    /// IDNA mappings and look-alikes, percent-encoding, IPv4 and IPv6 spellings, backslashes,
    /// another host in the path or fragment), is admitted for a host outside the allow list
    /// (SEC-020), and every text the allow list admits is admitted, as the destination the spec
    /// gives it; what is sent on, the parsed URL's serialization, is judged the same way, and so
    /// is any URL parsed elsewhere.
    #[test]
    fn a_url_is_admitted_exactly_when_the_allow_list_admits_it(
        text in prop_oneof![
            9 => url_text(),
            1 => label_boundary().prop_map(|name| format!("https://{name}/")),
        ],
    ) {
        covers!(P: "ARC-004");
        let policy = EgressPolicy::fixed();
        let admitted = policy.parse(&text);
        prop_assert_eq!(
            admitted.as_ref().ok().map(|(_, destination)| *destination),
            spec_parse(&text),
            "{:?} {:?}", text, admitted
        );
        if let Ok((url, destination)) = admitted {
            admitted_as_specified(&url, destination)?;
            let again = Url::parse(url.as_str()).unwrap();
            prop_assert_eq!(again.host(), url.host(), "{:?}", text);
            prop_assert_eq!(policy.check(&again), Ok(destination), "{:?}", text);
            // Every admitted name may be looked up, except `localhost`, which is never looked
            // up: it means the loopback addresses (SEC-020).
            if let Some(Host::Domain(name)) = url.host() {
                prop_assert_eq!(policy.may_resolve(name), name != "localhost", "{:?}", text);
            }
        }
        // A parsed URL that the policy did not parse itself is judged by the same rules.
        if let Ok(url) = Url::parse(&text) {
            prop_assert_eq!(policy.check(&url).ok(), spec_destination(&url), "{}", url);
        }
    }

    /// The resolver's second line of defence looks up exactly the names of the allow list,
    /// however a name is spelled, and never `localhost` (SEC-020).
    #[test]
    fn a_name_may_be_looked_up_exactly_when_the_allow_list_names_it(
        name in prop_oneof![
            host_spelling(),
            hostile_text(30),
            prop::sample::select(&SPEC_FIXED_HOSTS[..]).prop_map(String::from),
            label_boundary(),
        ],
    ) {
        covers!(P: "ARC-004");
        prop_assert_eq!(
            EgressPolicy::fixed().may_resolve(&name),
            name != "localhost" && spec_allows(&name),
            "{:?}", name
        );
    }

    /// A redirect, whatever its status and `Location`, is followed exactly when SEC-023 allows
    /// it: a redirect status, a target the allow list admits, not from HTTPS to HTTP, and in the
    /// destination class of the request (Google hosts; this machine; the release API).
    #[test]
    fn a_redirect_is_followed_exactly_when_sec_023_allows_it(
        from in prop::sample::select(ORIGINS),
        status in prop_oneof![
            prop::sample::select(&[301_u16, 302, 303, 307, 308][..]),
            any::<u16>(),
        ],
        location in location(),
    ) {
        covers!(P: "ARC-004");
        let policy = EgressPolicy::fixed();
        let from = Url::parse(from).unwrap();
        let from_destination = spec_destination(&from).unwrap();
        let clean = !location.is_empty()
            && !location
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || c == '\\');
        let target = from.join(&location).ok();
        let to = target.as_ref().and_then(spec_destination);
        let allowed = matches!(status, 301 | 302 | 303 | 307 | 308)
            && clean
            && to.is_some_and(|to| spec_class(to) == spec_class(from_destination))
            && target
                .as_ref()
                .is_some_and(|target| !(from.scheme() == "https" && target.scheme() != "https"));
        let redirect = policy.redirect(&from, status, &location);
        prop_assert_eq!(redirect.is_ok(), allowed, "{:?} from {} with {}: {:?}", location, from, status, redirect);
        if let Ok(redirect) = redirect {
            prop_assert_eq!(redirect.status(), status);
            prop_assert_eq!(Some(redirect.target()), target.as_ref());
            admitted_as_specified(redirect.target(), to.unwrap())?;
        }
    }

    /// The form of a host that logs show is the word SEC-042 gives it, never text from the URL,
    /// whatever URL it is given (SEC-041).
    #[test]
    fn a_host_appears_in_logs_in_the_form_sec_042_gives_it(text in url_text()) {
        covers!(P: "ARC-004");
        if let Ok(url) = Url::parse(&text) {
            prop_assert_eq!(EgressPolicy::host_for_log(&url), spec_log_form(&url), "{:?}", text);
        }
    }

    /// A header is accepted exactly when its name is an HTTP token and its value holds no control
    /// character but a tab, whatever bytes a server or a caller sends; the name is kept in lower
    /// case and the value unchanged.
    #[test]
    fn a_header_is_accepted_exactly_when_it_fits_the_http_grammar(
        name in header_name(),
        value in prop::collection::vec(
            prop_oneof![any::<u8>(), Just(b'\t'), Just(b'\r'), Just(b'\n'), Just(0x7f_u8)],
            0..24,
        ),
    ) {
        covers!(P: "ARC-004");
        let token = !name.is_empty()
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
        let clean = value.iter().all(|b| *b == b'\t' || (*b >= 0x20 && *b != 0x7f));
        match Header::new(&name, value.clone()) {
            Ok(header) => {
                prop_assert!(token && clean, "{name:?} {value:?}");
                prop_assert_eq!(header.name(), name.to_ascii_lowercase());
                prop_assert_eq!(header.value(), &value[..]);
                // Its `Debug` form shows the name and the size only (SEC-040).
                prop_assert_eq!(
                    format!("{header:?}"),
                    format!("{}: <{} bytes>", name.to_ascii_lowercase(), value.len())
                );
            }
            Err(error) => {
                prop_assert!(!(token && clean), "{name:?} {value:?}");
                prop_assert_eq!(error.code().as_str(), "http.header_invalid");
            }
        }
    }

    /// Reading a body of any length in chunks of any size never holds more than the limit, and
    /// fails exactly when the body is longer than the limit.
    #[test]
    fn a_body_is_read_up_to_its_limit_and_never_beyond(
        chunks in prop::collection::vec(prop::collection::vec(any::<u8>(), 0..64), 0..12),
        limit in prop_oneof![0_usize..400, Just(usize::MAX)],
    ) {
        covers!(P: "ARC-004");
        let whole: Vec<u8> = chunks.concat();
        let response = HttpResponse {
            status: 200,
            headers: Vec::new(),
            body: Box::new(Chunks(chunks.into_iter().filter(|c| !c.is_empty()).collect())),
        };
        let read = block_on(response.read_to_end(limit)).unwrap();
        match read {
            Ok(body) => {
                prop_assert!(body.len() <= limit);
                prop_assert_eq!(body, whole);
            }
            Err(error) => {
                prop_assert!(whole.len() > limit);
                prop_assert_eq!(error.code().as_str(), "http.body_too_large");
            }
        }
    }
}

/// The request a hop leads to: its method, its headers as names and values, and its body.
type Next = (Method, Vec<(String, Vec<u8>)>, Vec<u8>);

/// A chain of redirects: the first request's method, origin, headers and body, and the hops as
/// statuses and `Location` values.
type Chain = (
    Method,
    &'static str,
    Vec<(String, String)>,
    Vec<u8>,
    Vec<(u16, String)>,
);

/// The request a redirect leads to as SEC-023 states it, restated from its text and not from
/// the code under test, or the error code of a redirect that is not followed. `followed` counts
/// the hops already taken from the first request.
///
/// - A chain is limited to five hops: the sixth is refused (`http.redirect_limit`).
/// - To another origin (scheme, host or port), only a GET or HEAD without a body is followed,
///   whatever the status (`http.redirect_unsafe_cross_origin` otherwise); it keeps its method
///   and takes no body and only the headers SEC-023 lists, of which `user-agent` is the client's
///   own and never the caller's.
/// - To the same origin, method, body and headers stay as the status requires (RFC 9110,
///   section 15.4): a 303 turns any method but HEAD into a GET, and a 301 or 302 turns a POST
///   into a GET; 307 and 308 change nothing. A request turned into a GET carries no body, and so
///   none of the `content-*` headers that describe one. A request that changes remote data
///   (`changes`) is not turned into a GET but refused (`http.redirect_drops_change`).
///
/// - A target whose query names a credential parameter is never sent (SEC-024,
///   `http.credential_in_url`).
///
/// When a request breaks more than one of these rules, any of their codes is a correct refusal:
/// the spec does not order them.
fn spec_follow(
    request: &HttpRequest,
    followed: u32,
    status: u16,
    target: &Url,
    changes: bool,
) -> Result<Next, Vec<&'static str>> {
    let mut refusals = Vec::new();
    if followed >= 5 {
        refusals.push("http.redirect_limit");
    }
    let credential = [
        "access_token",
        "key",
        "token",
        "id_token",
        "auth",
        "refresh_token",
        "client_secret",
        "code_verifier",
    ];
    if target
        .query_pairs()
        .any(|(name, _)| credential.iter().any(|c| name.eq_ignore_ascii_case(c)))
    {
        refusals.push("http.credential_in_url");
    }
    let headers = || {
        request
            .headers()
            .iter()
            .map(|header| (header.name().to_owned(), header.value().to_vec()))
    };
    let next = if request.url().origin() == target.origin() {
        let to_get = match status {
            303 => request.method() != Method::Head,
            301 | 302 => request.method() == Method::Post,
            _ => false,
        };
        if to_get && changes {
            refusals.push("http.redirect_drops_change");
        }
        if to_get {
            let kept = headers().filter(|(name, _)| !name.starts_with("content-"));
            (Method::Get, kept.collect(), Vec::new())
        } else {
            (
                request.method(),
                headers().collect(),
                request.body().to_vec(),
            )
        }
    } else {
        let safe =
            matches!(request.method(), Method::Get | Method::Head) && request.body().is_empty();
        if !safe {
            refusals.push("http.redirect_unsafe_cross_origin");
        }
        let listed = [
            "accept",
            "accept-language",
            "range",
            "if-none-match",
            "if-modified-since",
        ];
        let kept = headers().filter(|(name, _)| listed.contains(&name.as_str()));
        (request.method(), kept.collect(), Vec::new())
    };
    if refusals.is_empty() {
        Ok(next)
    } else {
        Err(refusals)
    }
}

/// `Location` values for a chain: mostly targets the policy lets through, on the same origin as
/// any of [`ORIGINS`] or on another origin of the same class, so that chains run long; any
/// `Location` otherwise.
fn chain_location() -> impl Strategy<Value = String> {
    prop_oneof![
        4 => prop::sample::select(&[
            "/b", "b?x=1", "/c#f", "./d", "//localhost:9099/", "//127.0.0.1:8080/x",
            "http://localhost:9099/y", "https://firestore.googleapis.com/y",
            "https://oauth2.googleapis.com/t", "//demo-db.firebaseio.com/z",
        ][..])
        .prop_map(String::from),
        1 => location(),
    ]
}

/// One redirect status.
fn redirect_status() -> impl Strategy<Value = u16> {
    prop::sample::select(&[301_u16, 302, 303, 307, 308][..])
}

/// The request methods FireCraft uses.
fn method() -> impl Strategy<Value = Method> {
    prop::sample::select(
        &[
            Method::Get,
            Method::Head,
            Method::Post,
            Method::Put,
            Method::Patch,
            Method::Delete,
        ][..],
    )
}

/// A chain: a first request, as method, origin, headers and body, and its hops. The second arm
/// draws chains of six hops to the same origin, the one length that reaches the limit of five
/// and then the refusal past it, so the boundary is drawn on purpose and not by luck.
fn chain() -> impl Strategy<Value = Chain> {
    let headers = prop::collection::vec(
        (
            prop_oneof![
                3 => header_name(),
                1 => prop::sample::select(&["content-type", "content-language", "content-md5"][..])
                    .prop_map(String::from),
            ],
            "[ -~]{0,8}",
        ),
        0..6,
    );
    let hops = prop_oneof![
        3 => prop::collection::vec((redirect_status(), chain_location()), 0..9),
        1 => prop::collection::vec(
            (
                redirect_status(),
                prop::sample::select(&["/b", "b?x=1", "/c#f", "./d"][..]).prop_map(String::from),
            ),
            6,
        ),
    ];
    (
        method(),
        prop::sample::select(ORIGINS),
        headers,
        prop::collection::vec(any::<u8>(), 0..3),
        hops,
    )
}

/// The first request of a chain.
fn first_request(
    method: Method,
    from: &str,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
) -> HttpRequest {
    let url = Url::parse(from).unwrap();
    let class = EgressPolicy::fixed().check(&url).unwrap().class();
    let mut request = HttpRequest::new(class, method, url)
        .unwrap()
        .with_body(body);
    for (name, value) in headers {
        if let Ok(next) = request.duplicate().with_header(&name, value.into_bytes()) {
            request = next;
        }
    }
    request
}

proptest! {
    #![proptest_config(config(5_000))]

    /// Through any chain of redirects the policy allows, every hop goes exactly as SEC-023 says
    /// ([`spec_follow`]): it is followed or refused as the spec decides, with the method, body
    /// and headers the spec gives the next request, and a chain stops at five hops. So a request
    /// that has once left its origin carries no body and no header outside the cross-origin
    /// list, and no credential follows it.
    #[test]
    fn a_chain_of_redirects_goes_exactly_as_sec_023_says(
        (method, from, headers, body, hops) in chain(),
        changes in any::<bool>(),
    ) {
        covers!(P: "ARC-004", "SEC-023");
        let policy = EgressPolicy::fixed();
        let mut request = first_request(method, from, headers, body);
        if changes {
            request = request.with_retry_cutoff(RetryCutoff::At(MonotonicTime::ORIGIN));
        }
        let origin = request.url().origin();
        let mut followed = 0_u32;
        let mut left_origin = false;
        for (status, location) in hops {
            let Ok(redirect) = policy.redirect(request.url(), status, &location) else {
                continue;
            };
            let expected = spec_follow(&request, followed, status, redirect.target(), changes);
            match (request.duplicate().follow(&redirect), expected) {
                (Ok(next), Ok((method, headers, body))) => {
                    followed += 1;
                    prop_assert!(followed <= u32::from(MAX_REDIRECTS));
                    prop_assert_eq!(next.url(), redirect.target());
                    prop_assert_eq!(next.method(), method, "{} after {}", status, request.method().as_str());
                    let kept: Vec<(String, Vec<u8>)> = next
                        .headers()
                        .iter()
                        .map(|header| (header.name().to_owned(), header.value().to_vec()))
                        .collect();
                    prop_assert_eq!(kept, headers, "{} after {}", status, request.method().as_str());
                    prop_assert_eq!(next.body(), &body[..]);
                    left_origin |= next.url().origin() != origin;
                    if left_origin {
                        prop_assert!(next.body().is_empty());
                        for header in next.headers() {
                            prop_assert!(CROSS_ORIGIN_HEADERS.contains(&header.name()));
                            prop_assert!(!CREDENTIAL_HEADERS.contains(&header.name()));
                        }
                    }
                    request = next;
                }
                (Err(error), Err(codes)) => {
                    prop_assert!(codes.contains(&error.code().as_str()), "{} not in {:?}", error, codes);
                }
                (actual, expected) => {
                    return Err(TestCaseError::fail(format!(
                        "hop {} with {} after {} from {}: got {:?}, the spec says {:?}",
                        followed + 1, status, request.method().as_str(), request.url(),
                        actual.map(|next| next.method()), expected.map(|(method, ..)| method),
                    )));
                }
            }
        }
    }
}

/// Every host of the allow list in spec 003 shows in logs as SEC-042 says, word for word.
#[test]
fn every_host_of_the_allow_list_shows_in_logs_as_sec_042_says() {
    covers!("SEC-042");
    let shown = |text: &str| EgressPolicy::host_for_log(&Url::parse(text).unwrap());
    for host in SPEC_FIXED_HOSTS {
        assert_eq!(shown(&format!("https://{host}/v1")), host);
    }
    for (url, word) in [
        ("https://demo-db.firebaseio.com/a.json", "*.firebaseio.com"),
        ("https://a.b.firebaseio.com/", "*.firebaseio.com"),
        (
            "https://demo-db.europe-west1.firebasedatabase.app/",
            "*.firebasedatabase.app",
        ),
        ("https://api.github.com/repos", "api.github.com"),
        ("http://127.0.0.1:8080/", "loopback"),
        ("http://[::1]:4000/", "loopback"),
        ("http://localhost:9099/", "loopback"),
        ("https://firebaseio.com/", "other"),
        ("https://www.googleapis.com/", "other"),
        ("http://127.0.0.2/", "other"),
        ("https://evil.example/", "other"),
    ] {
        assert_eq!(shown(url), word, "{url}");
    }
}

/// The generators above are only as strong as the cases they reach: with the fixed seed, the
/// URLs must be admitted for every destination and refused for every reason, and the redirects
/// must be followed as well as refused for every reason. A change to a generator that stopped
/// reaching one of them would leave its property passing without proving anything.
#[test]
fn the_generated_urls_reach_every_outcome() {
    covers!("ARC-004");
    use std::collections::BTreeMap;

    let policy = EgressPolicy::fixed();
    let mut outcomes: BTreeMap<String, usize> = BTreeMap::new();
    let mut redirects: BTreeMap<String, usize> = BTreeMap::new();
    let cases = draw(
        &(url_text(), prop::sample::select(ORIGINS), location()),
        4_000,
    );
    for (text, from, target) in cases {
        let outcome = match policy.parse(&text) {
            Ok((_, destination)) => format!("{destination:?}"),
            Err(refusal) => format!("{refusal:?}"),
        };
        *outcomes.entry(outcome).or_default() += 1;
        let outcome = match policy.redirect(&Url::parse(from).unwrap(), 307, &target) {
            Ok(_) => String::from("followed"),
            Err(refusal) => format!("{refusal:?}"),
        };
        *redirects.entry(outcome).or_default() += 1;
    }
    for expected in [
        "Loopback",
        "AllowListed",
        "InvalidUrl",
        "SchemeNotAllowed",
        "CredentialsInUrl",
        "HostNotAllowed",
        "PlainHttpNotAllowed",
        "PortNotAllowed",
    ] {
        assert!(
            outcomes.get(expected).copied().unwrap_or(0) >= 20,
            "{expected}: {outcomes:?}"
        );
    }
    for expected in [
        "followed",
        "NotARedirect",
        "HostNotAllowed",
        "RedirectDowngrade",
        "RedirectCrossesClass",
    ] {
        assert!(
            redirects.get(expected).copied().unwrap_or(0) >= 20,
            "{expected}: {redirects:?}"
        );
    }
}

/// The chains must reach every way a hop can go: kept on the same origin, turned into a GET by
/// each of 301, 302 and 303, a HEAD kept under 303, followed to another origin and refused there,
/// and the fifth hop followed with the sixth refused. Without them the chain property could pass
/// with any of these rules wrong.
#[test]
fn the_generated_chains_reach_every_way_a_hop_goes() {
    covers!("ARC-004");
    use std::collections::BTreeMap;

    let policy = EgressPolicy::fixed();
    let mut ways: BTreeMap<String, usize> = BTreeMap::new();
    for (method, from, headers, body, hops) in draw(&chain(), 5_000) {
        let mut request = first_request(method, from, headers, body);
        let mut followed = 0_u32;
        for (status, location) in hops {
            let Ok(redirect) = policy.redirect(request.url(), status, &location) else {
                continue;
            };
            let same_origin = redirect.target().origin() == request.url().origin();
            let way = match request.duplicate().follow(&redirect) {
                Ok(next) => {
                    followed += 1;
                    let way = match (same_origin, request.method(), next.method()) {
                        (false, _, _) => String::from("another origin, followed"),
                        (true, Method::Head, Method::Head) if status == 303 => {
                            String::from("HEAD kept under 303")
                        }
                        (true, before, Method::Get) if before != Method::Get => {
                            format!("{} turned into GET by {status}", before.as_str())
                        }
                        (true, ..) => String::from("same origin, kept"),
                    };
                    if followed == u32::from(MAX_REDIRECTS) {
                        *ways.entry(String::from("fifth hop followed")).or_default() += 1;
                    }
                    request = next;
                    way
                }
                Err(error) => String::from(error.code().as_str()),
            };
            *ways.entry(way).or_default() += 1;
        }
    }
    for expected in [
        "same origin, kept",
        "POST turned into GET by 301",
        "POST turned into GET by 302",
        "POST turned into GET by 303",
        "PUT turned into GET by 303",
        "HEAD kept under 303",
        "another origin, followed",
        "fifth hop followed",
        "http.redirect_limit",
        "http.redirect_unsafe_cross_origin",
    ] {
        assert!(
            ways.get(expected).copied().unwrap_or(0) >= 20,
            "{expected}: {ways:?}"
        );
    }
}

/// The label boundary is drawn on both sides, as admitted and as refused names.
#[test]
fn the_label_boundary_is_drawn_on_both_sides() {
    covers!("ARC-004");
    let policy = EgressPolicy::fixed();
    let names = draw(&label_boundary(), 200);
    for length in [63, 64] {
        let label = "a".repeat(length);
        let drawn: Vec<bool> = names
            .iter()
            .filter(|name| name.split('.').any(|part| part == label))
            .map(|name| policy.may_resolve(name))
            .collect();
        assert!(drawn.len() >= 20, "{length}: {}", drawn.len());
        assert!(
            drawn.iter().all(|admitted| *admitted == (length == 63)),
            "{length}"
        );
    }
}
