//! The deployment's canonical origin (REL-034). A host may serve the same files under more than
//! one host name (Firebase Hosting serves every site at `SITE.web.app` and `SITE.firebaseapp.com`,
//! KC-097), and each host name is an origin of its own with storage of its own: data saved at one
//! would be missing at the other. The deployment names its one origin in the file [`FILE`]; the
//! page reads it at start, before it opens anything, and at any other origin it reads and saves
//! no local data and sends the user to the canonical one.
//!
//! The rule is off where the deployment has no such file: the page's own origin is then
//! canonical, as for every copy hosted without one. A deployment has no such file when the server
//! answers 404 or 410, or answers with a page ([`is_page`]): a host set up to serve its page for
//! every path it has no file for does so for this one too, and every host name of one deployment
//! serves the same files, so a page in the file's place means the deployment has none. The file
//! names the origin, not the build, so one build serves every deployment.
//!
//! The file is asked for only at an `https` origin in a secure context, or at a loopback address
//! ([`asks`]). The request to any other origin would go over plain HTTP (SEC-021, SEC-022), also
//! where the user told the browser to trust that origin. Such a page saves nothing, sends the user
//! nowhere and says why.
//!
//! The request is the only one of the web app that does not go through the `HttpClient` port
//! (ARC-021). The port admits the hosts of the egress list and no other (SEC-020). The page's own
//! host may be any host, so naming it there would admit it for every request of the app.
//!
//! The decisions are plain data ([`asks`], [`decide`]), tested on every target; reading the file
//! is WebAssembly only ([`check`]).

use firecraft_ports::Url;

/// The file of the deployment that names its canonical origin, at the root of the site.
pub const FILE: &str = "/canonical-origin.txt";

/// The longest file read: an origin is far shorter. A longer answer is not such a file (a page
/// served in its place, for example).
pub const MAX_LEN: usize = 2048;

/// Whether this page's origin is the canonical one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Canonical {
    /// It is, or the deployment names none: the store is opened as usual.
    Here,
    /// The deployment names another origin, the one given: no store is opened, and the user is
    /// sent there.
    Elsewhere(String),
    /// The deployment's file could not be read, or names no origin of the accepted form: no
    /// store is opened, since this may be an origin that is not canonical, and the user is sent
    /// nowhere, since where is not known.
    Unreadable,
    /// The file was not asked for ([`asks`]): no store is opened, since this may be an origin that
    /// is not canonical, and the user is sent nowhere.
    NotAsked,
}

/// What the server answered for [`FILE`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer<'a> {
    /// No such file (404, 410, or the host's page served in its place): the deployment names no
    /// canonical origin.
    Missing,
    /// The file, as text.
    Text(&'a str),
    /// Any other answer, or no answer at all.
    Failed,
}

/// The origin `text` names, serialized as the browser writes `location.origin`, when it is one of
/// the accepted form: `https://host[:port]`, or `http://` for a loopback host, which browsers
/// treat as secure (KC-300); with at most a final `/` and surrounding white space, and no user,
/// path, query or fragment.
#[must_use]
pub fn origin_of(text: &str) -> Option<String> {
    let text = text.trim();
    let url = Url::parse(text).ok()?;
    let host = url.host_str()?;
    let loopback = host == "localhost"
        || host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback());
    let scheme_accepted = url.scheme() == "https" || (url.scheme() == "http" && loopback);
    let bare = url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none()
        && !text.ends_with("//");
    (scheme_accepted && bare).then(|| url.origin().ascii_serialization())
}

/// Whether a page at `own_origin` (as `location.origin` gives it) asks for [`FILE`]: at an `https`
/// origin in a secure context, and over plain HTTP only at a loopback address ([`origin_of`]),
/// also where the browser does not count that as a secure context (KC-300).
///
/// That the browser counts an `http` origin as secure is not enough, since its user can have it
/// trust any. A name below `localhost` does not count as loopback either, as nowhere in the app
/// (SEC-020): that it leads to this computer rests on the browser alone.
#[must_use]
pub fn asks(secure_context: bool, own_origin: &str) -> bool {
    origin_of(own_origin).is_some_and(|origin| secure_context || origin.starts_with("http://"))
}

/// Whether an answer of this media type is the host's page served in the file's place, which a
/// host that rewrites every unknown path to its page gives: `text/html`, with or without
/// parameters. The file itself is plain text.
#[must_use]
pub fn is_page(content_type: Option<&str>) -> bool {
    content_type.is_some_and(|value| {
        let media_type = value.split(';').next().unwrap_or_default().trim();
        media_type.eq_ignore_ascii_case("text/html")
    })
}

/// The decision for a page at `own_origin` (as `location.origin` gives it) that read `answer`.
#[must_use]
pub fn decide(own_origin: &str, answer: Answer<'_>) -> Canonical {
    match answer {
        Answer::Missing => Canonical::Here,
        Answer::Failed => Canonical::Unreadable,
        Answer::Text(text) => match (origin_of(text), origin_of(own_origin)) {
            (Some(canonical), Some(own)) if canonical == own => Canonical::Here,
            (Some(canonical), Some(_)) => Canonical::Elsewhere(canonical),
            _ => Canonical::Unreadable,
        },
    }
}

/// Where a page at `path` of another origin sends the user: the same path at the canonical
/// origin. The query and the fragment are left behind.
#[must_use]
pub fn target(canonical: &str, path: &str) -> String {
    let path = if path.starts_with('/') { path } else { "/" };
    format!("{canonical}{path}")
}

/// Whether a page at `path` (as `location.pathname` gives it) is served from the root of its
/// origin (SEC-079). Anywhere else, other content of the origin is likely to share the app's
/// storage, and the engine is told so.
#[must_use]
pub fn at_root(path: &str) -> bool {
    matches!(path, "/" | "/index.html")
}

/// Reads [`FILE`] from the page's own origin and decides, where the page [`asks`] for it. The
/// request goes to the page's own origin, which the page's policy admits (`connect-src 'self'`),
/// without cookies or the HTTP cache, and follows no redirect: a redirected answer is no answer.
#[cfg(target_arch = "wasm32")]
pub async fn check() -> (Canonical, String) {
    use js_sys::futures::JsFuture;
    use wasm_bindgen::JsCast;
    use web_sys::{RequestCache, RequestCredentials, RequestInit, RequestRedirect, Response};

    let Some(window) = web_sys::window() else {
        return (Canonical::Unreadable, String::from("/"));
    };
    let location = window.location();
    let path = location.pathname().unwrap_or_else(|_| String::from("/"));
    let Ok(own) = location.origin() else {
        return (Canonical::Unreadable, path);
    };
    if !asks(window.is_secure_context(), &own) {
        return (Canonical::NotAsked, path);
    }
    let init = RequestInit::new();
    init.set_method("GET");
    init.set_cache(RequestCache::NoStore);
    init.set_credentials(RequestCredentials::Omit);
    init.set_redirect(RequestRedirect::Error);
    let answered = JsFuture::from(window.fetch_with_str_and_init(FILE, &init))
        .await
        .ok()
        .and_then(|response| response.dyn_into::<Response>().ok());
    let Some(response) = answered else {
        return (decide(&own, Answer::Failed), path);
    };
    let status = response.status();
    if status == 404 || status == 410 {
        return (decide(&own, Answer::Missing), path);
    }
    if status != 200 {
        return (decide(&own, Answer::Failed), path);
    }
    let content_type = response.headers().get("content-type").ok().flatten();
    if is_page(content_type.as_deref()) {
        return (decide(&own, Answer::Missing), path);
    }
    let text = match response.text() {
        Ok(promise) => JsFuture::from(promise)
            .await
            .ok()
            .and_then(|t| t.as_string()),
        Err(_) => None,
    };
    let decision = match text {
        Some(text) if text.len() <= MAX_LEN => decide(&own, Answer::Text(&text)),
        _ => decide(&own, Answer::Failed),
    };
    (decision, path)
}

#[cfg(test)]
mod tests {
    use super::{Answer, Canonical, asks, at_root, decide, is_page, origin_of, target};
    use firecraft_testkit::covers;

    #[test]
    fn without_the_file_the_pages_own_origin_is_canonical() {
        // The rule is off until a deployment names its origin: 404 and 410 mean no file.
        covers!("REL-034");
        assert_eq!(
            decide("https://demo-project.web.app", Answer::Missing),
            Canonical::Here
        );
        assert_eq!(
            decide("http://127.0.0.1:8080", Answer::Missing),
            Canonical::Here
        );
    }

    #[test]
    fn the_file_is_asked_for_over_https_or_at_a_loopback_address_only() {
        // Any other request would go over plain HTTP to a host that is not this computer.
        covers!("SEC-021", "REL-034");
        for own in [
            "http://firecraft.example",
            "http://192.0.2.7:8080",
            "http://[2001:db8::1]",
            // Names that only look like this computer.
            "http://localhost.example",
            "http://localhost.evil.example",
            "http://127.0.0.1.example",
            "http://x.localhost:8080",
            "null",
            "",
        ] {
            // Also when the user told the browser to trust the origin, which then calls the page
            // a secure context.
            assert!(!asks(true, own), "{own:?}");
            assert!(!asks(false, own), "{own:?}");
        }
        for own in [
            "http://127.0.0.1:41001",
            "http://localhost:8080",
            "http://[::1]:8080",
        ] {
            assert!(asks(false, own), "{own}");
            assert!(asks(true, own), "{own}");
        }
        assert!(asks(true, "https://demo-project.web.app"));
        // A page that stands in one that came over plain HTTP.
        assert!(!asks(false, "https://demo-project.web.app"));
    }

    #[test]
    fn only_the_root_path_and_its_page_are_the_root_of_the_origin() {
        // What the engine then refuses is the unit's; the page itself is the browser tests'
        // (SEC-079).
        covers!("SEC-076");
        for path in ["/", "/index.html"] {
            assert!(at_root(path), "{path}");
        }
        for path in [
            "",
            "//",
            "/app/",
            "/app",
            "/index.html/",
            "/INDEX.HTML",
            "/app/index.html",
            "/index.htm",
        ] {
            assert!(!at_root(path), "{path:?}");
        }
    }

    #[test]
    fn a_page_served_in_the_files_place_means_the_deployment_has_no_file() {
        // A host that answers every unknown path with its page answers this one with it too.
        covers!("REL-034");
        for page in [
            "text/html",
            "text/html; charset=utf-8",
            " Text/HTML ;charset=UTF-8",
        ] {
            assert!(is_page(Some(page)), "{page}");
        }
        for file in [
            "text/plain",
            "text/plain; charset=utf-8",
            "application/octet-stream",
            "",
        ] {
            assert!(!is_page(Some(file)), "{file}");
        }
        assert!(!is_page(None));
    }

    #[test]
    fn the_file_names_this_origin_or_another_and_the_page_goes_there() {
        // Compared as origins: case, a default port and a final slash do not make another one.
        covers!("REL-034");
        let canonical = "https://demo-project.web.app";
        for text in [
            "https://demo-project.web.app",
            "https://demo-project.web.app/\n",
            "  HTTPS://Demo-Project.web.app:443  ",
        ] {
            assert_eq!(
                decide(canonical, Answer::Text(text)),
                Canonical::Here,
                "{text}"
            );
        }
        assert_eq!(
            decide(
                "https://demo-project.firebaseapp.com",
                Answer::Text(canonical)
            ),
            Canonical::Elsewhere(String::from(canonical))
        );
        assert_eq!(
            decide(
                "http://127.0.0.1:41001",
                Answer::Text("http://127.0.0.1:41002")
            ),
            Canonical::Elsewhere(String::from("http://127.0.0.1:41002"))
        );
        assert_eq!(
            target("https://demo-project.web.app", "/app/"),
            "https://demo-project.web.app/app/"
        );
        assert_eq!(
            target("https://demo-project.web.app", ""),
            "https://demo-project.web.app/"
        );
    }

    #[test]
    fn a_file_that_names_no_origin_of_the_accepted_form_keeps_the_page_from_its_store() {
        // Plain HTTP to a host that is not loopback, a path, a query, a fragment, a user, an
        // address with no host, markup sent as plain text, or no answer at all: the page cannot
        // tell that it is canonical, so it opens no store and sends the user nowhere.
        covers!("REL-034");
        let own = "https://demo-project.web.app";
        for text in [
            "http://demo-project.web.app",
            "https://demo-project.web.app/app",
            "https://demo-project.web.app/?a=1",
            "https://demo-project.web.app/#a",
            "https://user@demo-project.web.app",
            "file:///index.html",
            "<!DOCTYPE html><html></html>",
            "",
        ] {
            assert_eq!(
                decide(own, Answer::Text(text)),
                Canonical::Unreadable,
                "{text:?}"
            );
        }
        assert_eq!(decide(own, Answer::Failed), Canonical::Unreadable);
        assert_eq!(
            decide("not an origin", Answer::Text(own)),
            Canonical::Unreadable
        );
        assert_eq!(
            origin_of("http://localhost:8080/"),
            Some(String::from("http://localhost:8080"))
        );
        assert_eq!(
            origin_of("http://[::1]:8080"),
            Some(String::from("http://[::1]:8080"))
        );
    }
}
