//! The log form of an HTTP exchange (SEC-042, SEC-041): one pure function from a request and its
//! outcome to the [`Record`] that an adapter logs.
//!
//! SEC-042 allows the method, the host in its log form, a path *template*, the status, the
//! duration and the sizes, and nothing else. Every text in the record is source text (ARC-081):
//!
//! - the method is one of the words of [`Method`];
//! - the host is [`EgressPolicy::host_log_text`], which names a fixed host as it is, a wildcard's
//!   subdomain as the wildcard, loopback as `loopback` and anything else as `other`;
//! - the path is one of [`PATH_TEMPLATES`], with each identifier replaced by a named placeholder,
//!   or `{other}` for a path that no template describes. The template is chosen by matching, never
//!   built from the path, so no project ID, database, bucket or user ID can reach the log through
//!   it, and the query is never looked at.
//!
//! Headers and bodies are not part of the record at all, only the body sizes.

use std::time::Duration;

use firecraft_model::{Error, Level, Record, StaticText, text};

use crate::egress::EgressPolicy;
use crate::http::{HttpRequest, HttpResponse, Method};

/// The paths of the requests M1 sends, as templates. A segment in braces stands for one
/// identifier segment of the path; every other segment must match exactly.
pub const PATH_TEMPLATES: &[StaticText] = &[
    // The token endpoint and token information (KC-001, KC-352).
    text!("/token"),
    text!("/tokeninfo"),
    // Firebase projects: listing and `projects.get` (KC-010, KC-293).
    text!("/v1beta1/projects"),
    text!("/v1beta1/projects/{project}"),
    // The connection test's probes (CON-002): KC-011, KC-050, KC-013, KC-012.
    text!("/v1/projects/{project}/databases"),
    text!("/v1/projects/{project}/accounts:batchGet"),
    text!("/v1beta/projects/{project}/buckets"),
    text!("/v1beta/projects/{project_number}/locations/-/instances"),
    // The emulator probes of spec 005, section 6 (KC-018, KC-176, KC-177, KC-311, KC-312).
    text!("/"),
    text!("/emulators"),
    text!("/api/config"),
    text!("/v0"),
    text!("/b"),
];

/// The template of a path that no entry of [`PATH_TEMPLATES`] describes.
pub const OTHER_PATH: StaticText = text!("{other}");

/// How an exchange ended, as far as the log may tell.
#[derive(Clone, Copy, Debug)]
pub enum Outcome<'a> {
    /// The response's head arrived.
    Response {
        /// The status code.
        status: u16,
        /// The body's announced length, when the response announced one.
        body_bytes: Option<u64>,
    },
    /// The request failed or was refused; the error holds source text only.
    Failed(&'a Error),
}

impl<'a> Outcome<'a> {
    /// The outcome of a response.
    #[must_use]
    pub fn of(response: &HttpResponse) -> Outcome<'a> {
        Outcome::Response {
            status: response.status,
            body_bytes: response.content_length(),
        }
    }
}

/// The record an adapter logs for `request`, which ended as `outcome` after `duration`.
#[must_use]
pub fn record(request: &HttpRequest, outcome: Outcome<'_>, duration: Duration) -> Record {
    let url = request.url();
    let started = match outcome {
        Outcome::Response { .. } => Record::new(Level::Info, text!("http exchange")),
        Outcome::Failed(_) => Record::new(Level::Warn, text!("http exchange failed")),
    };
    let record = started
        .with_fact(text!("method"), method_text(request.method()))
        .with_fact(text!("host"), EgressPolicy::host_log_text(url))
        .with_fact(text!("path"), path_template(url.path()))
        .with_fact(
            text!("duration_ms"),
            u64::try_from(duration.as_millis()).unwrap_or(u64::MAX),
        )
        .with_fact(text!("request_bytes"), request.body().len());
    match outcome {
        Outcome::Response {
            status,
            body_bytes: Some(bytes),
        } => record
            .with_fact(text!("status"), status)
            .with_fact(text!("response_bytes"), bytes),
        Outcome::Response {
            status,
            body_bytes: None,
        } => record.with_fact(text!("status"), status),
        Outcome::Failed(error) => record.with_error(error),
    }
}

/// The method as source text.
#[must_use]
pub const fn method_text(method: Method) -> StaticText {
    match method {
        Method::Get => text!("GET"),
        Method::Head => text!("HEAD"),
        Method::Post => text!("POST"),
        Method::Put => text!("PUT"),
        Method::Patch => text!("PATCH"),
        Method::Delete => text!("DELETE"),
    }
}

/// The template of [`PATH_TEMPLATES`] that `path` matches, or [`OTHER_PATH`].
#[must_use]
pub fn path_template(path: &str) -> StaticText {
    PATH_TEMPLATES
        .iter()
        .find(|template| matches_template(template.as_str(), path))
        .copied()
        .unwrap_or(OTHER_PATH)
}

fn matches_template(template: &str, path: &str) -> bool {
    let mut wanted = template.split('/');
    let mut given = path.split('/');
    loop {
        match (wanted.next(), given.next()) {
            (None, None) => return true,
            (Some(want), Some(got)) => {
                let placeholder = want.starts_with('{') && want.ends_with('}');
                let fits = if placeholder {
                    !got.is_empty()
                } else {
                    want == got
                };
                if !fits {
                    return false;
                }
            }
            _ => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{OTHER_PATH, Outcome, PATH_TEMPLATES, path_template, record};
    use crate::egress::EgressPolicy;
    use crate::http::{HttpRequest, Method};
    use firecraft_model::{Category, Error, error_code};
    use firecraft_testkit::covers;
    use url::Url;

    fn request(method: Method, url: &str) -> HttpRequest {
        let url = Url::parse(url).unwrap();
        let class = EgressPolicy::fixed().check(&url).unwrap().class();
        HttpRequest::new(class, method, url).unwrap()
    }

    #[test]
    fn the_record_holds_the_six_things_sec_042_allows_and_no_identifier() {
        covers!("SEC-042", "SEC-041", "SEC-040");
        // A made-up project, database and token, none of which may appear.
        let project = "quokka-orchard-7731";
        let token = format!("synthetic-{}", std::process::id());
        let sent = request(
            Method::Get,
            &format!("https://firestore.googleapis.com/v1/projects/{project}/databases?pageSize=1"),
        )
        .with_header("authorization", format!("Bearer {token}"))
        .unwrap()
        .with_body(format!("{{\"secret\":\"{token}\"}}").into_bytes());
        let logged = record(
            &sent,
            Outcome::Response {
                status: 403,
                body_bytes: Some(321),
            },
            Duration::from_millis(42),
        );
        let line = logged.to_string();
        assert_eq!(
            line,
            "INFO http exchange method=GET host=firestore.googleapis.com \
             path=/v1/projects/{project}/databases duration_ms=42 request_bytes=33 status=403 \
             response_bytes=321"
                .replace(
                    "request_bytes=33",
                    &format!("request_bytes={}", sent.body().len())
                )
        );
        for leak in [
            project,
            token.as_str(),
            "pageSize",
            "authorization",
            "secret",
        ] {
            assert!(!line.contains(leak), "{leak} in {line}");
        }
        // A Realtime Database host names the project: only the wildcard is logged.
        let rtdb = request(
            Method::Put,
            &format!("https://{project}-default-rtdb.firebaseio.com/users/u1.json"),
        );
        let line = record(
            &rtdb,
            Outcome::Response {
                status: 200,
                body_bytes: None,
            },
            Duration::ZERO,
        )
        .to_string();
        assert!(line.contains("host=*.firebaseio.com"), "{line}");
        assert!(line.contains("path={other}"), "{line}");
        assert!(!line.contains(project) && !line.contains("u1"), "{line}");
        assert!(!line.contains("response_bytes"), "{line}");
    }

    #[test]
    fn a_failure_is_logged_with_its_code_and_no_status() {
        covers!("SEC-042");
        let sent = request(Method::Post, "http://127.0.0.1:9/token");
        let error = Error::new(Category::Network, error_code!("network.connect"));
        let line = record(&sent, Outcome::Failed(&error), Duration::from_secs(2)).to_string();
        assert!(line.starts_with("WARN http exchange failed"), "{line}");
        assert!(line.contains("host=loopback"), "{line}");
        assert!(line.contains("path=/token"), "{line}");
        assert!(line.contains("duration_ms=2000"), "{line}");
        assert!(line.contains("network.connect"), "{line}");
        assert!(!line.contains("status="), "{line}");
        assert!(
            !line.contains("127.0.0.1") && !line.contains(":9"),
            "{line}"
        );
    }

    #[test]
    fn identifiers_in_a_path_become_placeholders() {
        covers!("SEC-041", "SEC-042");
        for (path, template) in [
            ("/token", "/token"),
            ("/tokeninfo", "/tokeninfo"),
            ("/v1beta1/projects", "/v1beta1/projects"),
            (
                "/v1beta1/projects/demo-project",
                "/v1beta1/projects/{project}",
            ),
            (
                "/v1/projects/demo-project/databases",
                "/v1/projects/{project}/databases",
            ),
            (
                "/v1/projects/demo-project/accounts:batchGet",
                "/v1/projects/{project}/accounts:batchGet",
            ),
            (
                "/v1beta/projects/demo-project/buckets",
                "/v1beta/projects/{project}/buckets",
            ),
            (
                "/v1beta/projects/123456/locations/-/instances",
                "/v1beta/projects/{project_number}/locations/-/instances",
            ),
            ("/", "/"),
            ("/emulators", "/emulators"),
            ("/api/config", "/api/config"),
            ("/v0", "/v0"),
            ("/b", "/b"),
        ] {
            assert_eq!(path_template(path), template, "{path}");
        }
        // Anything else, however close, is `{other}`: no text of the path is kept.
        for path in [
            "",
            "/v1beta1/projects/",
            "/v1beta1/projects//",
            "/v1/projects/demo-project/databases/(default)/documents/users/alice",
            "/v1/projects/demo-project/accounts:lookup",
            "/b/demo-bucket/o",
            "/tokeninfo/extra",
            "/emulator/v1/projects/demo-project/accounts",
        ] {
            assert_eq!(path_template(path), OTHER_PATH, "{path}");
        }
        // Each template's literal segments are fixed words; its placeholders are braced.
        for template in PATH_TEMPLATES {
            assert!(template.as_str().starts_with('/'), "{template}");
        }
    }
}
