//! The response headers a host sends with the finished web build (REL-032), as rules: which
//! paths, which headers.
//!
//! This one file is compiled into two crates. The test kit (feature `web`) holds it, and its
//! smoke-test server sends exactly the headers these rules give, so that the browser tests
//! exercise the headers the archive ships, not a second description of them. xtask compiles it
//! with `#[path]` and writes the web archive's header samples from these rules (`package web`, in
//! `firebase.json` and `_headers` form); `package verify web` makes them again to compare. The
//! test kit may not be a normal dependency of xtask (ARC-091) and nothing may depend on xtask, so
//! the source is shared rather than the crate, and it uses the standard library only. Its tests
//! are in `xtask/src/web/hosting_tests.rs`, which can name the test kit's `covers!`.
//!
//! It also holds the canonical-origin file of a deployment ([`canonical_origin_file`], REL-034),
//! which `package hosting` writes. The web adapter's tests (`firecraft-platform-web`, through the
//! test kit's feature `hosting`) hold it to the web app's own reading of that file.
//!
//! The rules, for a build whose page is `index.html` and whose other files are named by the hash
//! of their bytes:
//!
//! - every path: the header form of the page's policy ([`header_policy`]) and the other headers
//!   of REL-032;
//! - the page (`/` and `/index.html`): `Cache-Control: no-cache`, so that a browser asks again
//!   before it uses a stored copy, and never starts a page that names files a later deploy has
//!   removed;
//! - the script, the module and the icon: a year's lifetime and `immutable`, which is safe because
//!   a changed file gets a new name;
//! - the module: `Content-Type: application/wasm`, which a browser needs to compile it as it
//!   downloads.
//!
//! No two rules give one path the same header: a host that joins the values of several matching
//! rules (Cloudflare Pages joins them with a comma) would otherwise send a header no rule wrote.
//! [`rules`] checks that before it returns.

/// The page, which is served at `/` as well.
pub const PAGE: &str = "index.html";

/// The headers other than the policy that every path gets, as REL-032 lists them.
pub const HEADERS: &[(&str, &str)] = &[
    ("X-Frame-Options", "DENY"),
    ("Cross-Origin-Opener-Policy", "same-origin"),
    ("X-Content-Type-Options", "nosniff"),
    ("Referrer-Policy", "no-referrer"),
    ("Strict-Transport-Security", "max-age=31536000"),
];

/// The page's caching: a browser may store it, but must ask the host before using it.
pub const PAGE_CACHE: &str = "no-cache";

/// The caching of a file named by the hash of its bytes: a year, and never asked for again
/// while it lasts.
pub const HASHED_CACHE: &str = "public, max-age=31536000, immutable";

/// The origin a site is served from: `https://host` or `https://host:port` (lower case, no path),
/// or `http://127.0.0.1:port`, the loopback origin of the smoke tests' server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin(String);

impl Origin {
    /// Reads an origin; a `/` at its end is left out.
    pub fn parse(text: &str) -> Result<Self, String> {
        let origin = text.strip_suffix('/').unwrap_or(text);
        let host_like = |rest: &str| {
            !rest.is_empty()
                && !rest.starts_with([':', '.', '-'])
                && rest.chars().all(|c| {
                    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | ':')
                })
                && rest.matches(':').count() <= 1
                && rest.split_once(':').is_none_or(|(_, port)| {
                    !port.is_empty() && port.chars().all(|c| c.is_ascii_digit())
                })
        };
        let loopback = origin
            .strip_prefix("http://127.0.0.1:")
            .is_some_and(|port| {
                !port.is_empty() && port.len() <= 5 && port.chars().all(|c| c.is_ascii_digit())
            });
        let https = origin.strip_prefix("https://").is_some_and(host_like);
        if https || loopback {
            Ok(Self(origin.to_owned()))
        } else {
            Err(format!(
                "`{text}` is not an origin a policy can name (`https://host`, lower case, no path)"
            ))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether the origin is served over HTTPS, as every origin a release names must be.
    pub fn is_https(&self) -> bool {
        self.0.starts_with("https://")
    }

    /// The URL of the build's file `name` on this origin.
    pub fn url(&self, name: &str) -> String {
        format!("{}/{name}", self.0)
    }
}

/// The file of a deployment that names its canonical origin (REL-034), at the root of the site.
/// The web app asks its own origin for it at start (`firecraft_platform_web::canonical`). It is
/// not part of the build: the deployment step writes it beside the built files.
pub const CANONICAL_FILE: &str = "canonical-origin.txt";

/// The contents of [`CANONICAL_FILE`] for a deployment whose canonical origin is `text`: the
/// origin, written as the browser writes `location.origin`, and a line end.
///
/// Only an origin that the web app's own reading takes as exactly this origin is written, so
/// that a deployment never names an origin the app refuses (and then keeps nothing) or reads as
/// another one. Beyond [`Origin::parse`] this refuses: plain HTTP, the loopback origin, a port
/// of 443 (the browser leaves the default port out), a port with a leading zero or above 65535,
/// a host name with an empty label, a label longer than 63 characters, a label that begins or
/// ends with `-` or begins with `xn--` (an international name, which the browser would check and
/// may rewrite), and a host whose last label is a number or begins with `0x`, which a browser
/// reads as an IP address. A deployment names a host name, never an address.
pub fn canonical_origin_file(text: &str) -> Result<String, String> {
    let origin = Origin::parse(text)?;
    let refused = |why: &str| {
        Err(format!(
            "`{text}` cannot be the canonical origin of a deployment: {why}"
        ))
    };
    let Some(rest) = origin.as_str().strip_prefix("https://") else {
        return refused("it must begin with https://");
    };
    let (host, port) = match rest.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (rest, None),
    };
    if let Some(port) = port {
        let number = port.parse::<u32>().unwrap_or(0);
        if port.starts_with('0') || !(1..=65_535).contains(&number) {
            return refused("the port must be a number from 1 to 65535, without a leading zero");
        }
        if number == 443 {
            return refused("443 is the default port of https; write the origin without it");
        }
    }
    if host.len() > 253 {
        return refused("the host name is longer than 253 characters");
    }
    let labels: Vec<&str> = host.split('.').collect();
    for label in &labels {
        if label.is_empty() {
            return refused("the host name has an empty part between two dots, or ends in a dot");
        }
        if label.len() > 63 {
            return refused("a part of the host name is longer than 63 characters");
        }
        if label.starts_with('-') || label.ends_with('-') {
            return refused("a part of the host name begins or ends with -");
        }
        if label.starts_with("xn--") {
            return refused(
                "international host names (xn--) are not accepted; connect a plain name",
            );
        }
    }
    let last = labels.last().copied().unwrap_or_default();
    if last.chars().all(|c| c.is_ascii_digit()) || last.starts_with("0x") {
        return refused("it names an IP address, or a host a browser reads as one");
    }
    Ok(format!("{}\n", origin.as_str()))
}

/// The names of the build's files that the headers name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Files<'a> {
    pub script: &'a str,
    pub module: &'a str,
    pub icon: &'a str,
}

/// Whether a file name can stand in a URL and a policy as it is: letters, digits, `.`, `_`, `-`.
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The policy a host sends as a response header for a page that declares `page_policy`, served
/// from `origin` with its script `script` and its icon `icon` (REL-032, KC-107): the same policy,
/// with the script and the icon each admitted by its exact URL instead of `'self'` (which would
/// admit any script or image the host serves on the origin, KC-099), and with
/// `frame-ancestors 'none'`, which only a header can carry (KC-094). Nothing else changes,
/// Trusted Types included (a page policy without them is refused); no address for violation
/// reports is added.
pub fn header_policy(
    page_policy: &str,
    origin: &Origin,
    script: &str,
    icon: &str,
) -> Result<String, String> {
    for (name, kind, suffix) in [(script, "a script", ".js"), (icon, "an icon", ".png")] {
        if !plain_name(name) || !name.ends_with(suffix) {
            return Err(format!(
                "`{name}` is not the plain file name of {kind} that a policy can name"
            ));
        }
    }
    let (script_url, icon_url) = (origin.url(script), origin.url(icon));
    let (mut script_named, mut icon_named) = (false, false);
    let mut directives: Vec<String> = Vec::new();
    for directive in page_policy.split(';') {
        let words: Vec<&str> = directive.split_whitespace().collect();
        let Some(&name) = words.first() else {
            continue;
        };
        if name == "frame-ancestors" || name.starts_with("report-") {
            return Err(format!("the page's policy already has `{name}`"));
        }
        if name == "script-src" && words.contains(&"'self'") {
            script_named = true;
            directives.push(
                words
                    .iter()
                    .map(|word| {
                        if *word == "'self'" {
                            script_url.as_str()
                        } else {
                            word
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        } else if name == "img-src" {
            // The icon is the build's one image: `img-src` admits it and nothing else.
            if words != ["img-src", "'self'"] {
                return Err(format!(
                    "the page's policy has `{}`, not `img-src 'self'`",
                    words.join(" ")
                ));
            }
            icon_named = true;
            directives.push(format!("img-src {icon_url}"));
        } else {
            directives.push(words.join(" "));
        }
    }
    if !script_named {
        return Err(String::from("the page's policy has no `script-src 'self'`"));
    }
    if !icon_named {
        return Err(String::from("the page's policy has no `img-src 'self'`"));
    }
    // The header must not be weaker than the page: Trusted Types stay on.
    for required in ["require-trusted-types-for 'script'", "trusted-types 'none'"] {
        if !directives.iter().any(|directive| directive == required) {
            return Err(format!("the page's policy has no `{required}`"));
        }
    }
    directives.push(String::from("frame-ancestors 'none'"));
    Ok(directives.join("; "))
}

/// The paths a rule applies to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Paths {
    /// Every path of the origin.
    Every,
    /// The page, at `/` and at `/index.html`.
    Page,
    /// These files of the build, each by its exact path.
    Files(Vec<String>),
}

impl Paths {
    /// The URL paths the rule is written for, in the samples: `/*` stands for every path.
    pub fn patterns(&self) -> Vec<String> {
        match self {
            Self::Every => vec![String::from("/*")],
            Self::Page => vec![String::from("/"), format!("/{PAGE}")],
            Self::Files(names) => names.iter().map(|name| format!("/{name}")).collect(),
        }
    }

    /// Whether a request for `path` (as sent, with any query or fragment) is one of these paths.
    pub fn matches(&self, path: &str) -> bool {
        let path = path.split(['?', '#']).next().unwrap_or("");
        match self {
            Self::Every => true,
            Self::Page => path == "/" || path.strip_prefix('/') == Some(PAGE),
            Self::Files(names) => names
                .iter()
                .any(|name| path.strip_prefix('/') == Some(name.as_str())),
        }
    }
}

/// One rule: the paths, and the headers each of them gets, by name and value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub paths: Paths,
    pub headers: Vec<(String, String)>,
}

/// The rules for a page that declares `page_policy`, served from `origin` with `files`: see the
/// module documentation.
pub fn rules(page_policy: &str, origin: &Origin, files: &Files) -> Result<Vec<Rule>, String> {
    if !plain_name(files.module) || !files.module.ends_with(".wasm") {
        return Err(format!(
            "`{}` is not the plain file name of a WebAssembly module",
            files.module
        ));
    }
    let policy = header_policy(page_policy, origin, files.script, files.icon)?;
    let mut every = vec![(String::from("Content-Security-Policy"), policy)];
    every.extend(
        HEADERS
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned())),
    );
    let header = |name: &str, value: &str| vec![(name.to_owned(), value.to_owned())];
    let rules = vec![
        Rule {
            paths: Paths::Every,
            headers: every,
        },
        Rule {
            paths: Paths::Page,
            headers: header("Cache-Control", PAGE_CACHE),
        },
        Rule {
            paths: Paths::Files(vec![
                files.script.to_owned(),
                files.module.to_owned(),
                files.icon.to_owned(),
            ]),
            headers: header("Cache-Control", HASHED_CACHE),
        },
        Rule {
            paths: Paths::Files(vec![files.module.to_owned()]),
            headers: header("Content-Type", "application/wasm"),
        },
    ];
    let paths: Vec<String> = ["/", "/index.html"]
        .into_iter()
        .map(String::from)
        .chain(
            [files.script, files.module, files.icon]
                .iter()
                .map(|name| format!("/{name}")),
        )
        .collect();
    distinct(&rules, &paths)?;
    Ok(rules)
}

/// Checks that each of `paths` gets each header from one rule at most.
pub fn distinct(rules: &[Rule], paths: &[String]) -> Result<(), String> {
    for path in paths {
        let mut names: Vec<String> = headers_for(rules, path)
            .into_iter()
            .map(|(name, _)| name.to_ascii_lowercase())
            .collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        if names.len() != count {
            return Err(format!(
                "two header rules give {path} the same header; a host would join their values"
            ));
        }
    }
    Ok(())
}

/// The headers the rules give a request for `path`, in the order of the rules.
pub fn headers_for(rules: &[Rule], path: &str) -> Vec<(String, String)> {
    rules
        .iter()
        .filter(|rule| rule.paths.matches(path))
        .flat_map(|rule| rule.headers.iter().cloned())
        .collect()
}
