//! `package hosting`: the files of a deployment of the web app (REL-030, REL-032, REL-034), made
//! for its one canonical origin, ready for a static host.
//!
//! ```text
//! target/package/work/hosting/
//!   firebase.json                   the Firebase Hosting configuration, with the headers
//!   site/                           the files of the web build, unchanged
//!   site/canonical-origin.txt       the canonical origin, on one line
//! ```
//!
//! The site comes from the web archive of a release (`--archive`), so that what is deployed is
//! what the release checked and published, or else from the finished build in
//! `apps/firecraft-web/dist`. Either way it must pass the build's own verification (SEC-070 to
//! SEC-072) first.
//!
//! `firebase.json` is the web archive's sample made for the canonical origin: the page's policy
//! is read from the build's own page, so it is never copied by hand, and the headers are those of
//! [`crate::web::hosting`], the rules from which the archive's samples and the smoke tests'
//! server send them. The policy names the build's files by their hashed names, so the file
//! changes with every build and is made here rather than kept as a copy.
//!
//! `canonical-origin.txt` is written only for an origin the web app reads as exactly that origin
//! ([`hosting::canonical_origin_file`]), and the configuration is checked to serve that file as
//! it is ([`served_plainly`]): a rewrite, a redirect, a header that changes its media type, an
//! `ignore` pattern, `trailingSlash` or `i18n` that touched it would make the app read no file
//! (and keep its data at every host name) or a file it cannot read (and keep nothing).
//!
//! Nothing is deployed here: deploying is the owner's step (REL-041).

use std::path::Path;

use serde_json::Value;

use super::zip::{self, Entries};
use super::{Names, web as archive_web};
use crate::web::{self, dist, hosting};

/// Where the deployment's files are written, under the packaging work folder.
const FOLDER: &str = "hosting";

/// The path the web app asks for, as a request names it.
fn canonical_path() -> String {
    format!("/{}", hosting::CANONICAL_FILE)
}

/// `package hosting --origin <https://host> [--archive <web archive>]`.
pub fn run(names: &Names, args: &[&str]) -> Result<(), String> {
    let (origin, archive) = match args {
        ["--origin", origin] => (*origin, None),
        ["--origin", origin, "--archive", archive] | ["--archive", archive, "--origin", origin] => {
            (*origin, Some(*archive))
        }
        _ => {
            return Err(String::from(
                "usage: cargo xtask package hosting --origin <https://host> [--archive <file>]",
            ));
        }
    };
    // The origin first: a refused origin writes nothing and reads nothing.
    hosting::canonical_origin_file(origin)?;
    let (site, from) = match archive {
        Some(path) => {
            let bytes = super::read(Path::new(path), path)?;
            (site_of_archive(names, &bytes)?, path.to_owned())
        }
        None => (
            web::finished_files().map_err(|error| {
                format!(
                    "package hosting: {error}; build the web app first with `cargo xtask wasm`, \
                     or name a web archive with --archive"
                )
            })?,
            String::from(web::DIST_DIR),
        ),
    };
    let files = deployment(&site, origin)?;
    let dir = super::fresh_work_dir(FOLDER)?;
    for (name, bytes) in &files {
        super::write(&dir.join(name), bytes, name)?;
    }
    println!(
        "package hosting: wrote {} files for {} into target/package/work/{FOLDER}, from {from}: \
         firebase.json, and site/ with {}. Nothing was deployed; deploy that folder with the \
         Firebase CLI from inside it (`firebase deploy --only hosting`), to the site whose origin \
         this is",
        files.len(),
        origin.strip_suffix('/').unwrap_or(origin),
        hosting::CANONICAL_FILE
    );
    Ok(())
}

/// The site of a web archive of this version: the files under `<root>/site/`, flat.
fn site_of_archive(names: &Names, bytes: &[u8]) -> Result<dist::Files, String> {
    let entries = zip::read(bytes).map_err(|error| format!("package hosting: {error}"))?;
    let prefix = format!("{}/site/", names.web_root());
    let mut site = dist::Files::new();
    for (name, contents) in entries {
        if let Some(file) = name.strip_prefix(&prefix) {
            if file.contains('/') {
                return Err(format!("package hosting: {name}: the site must be flat"));
            }
            site.insert(file.to_owned(), contents);
        }
    }
    if site.is_empty() {
        return Err(format!(
            "package hosting: the archive holds no file under {prefix}; is it the web archive of \
             version {}?",
            names.version
        ));
    }
    Ok(site)
}

/// The files of the deployment for `site` at `origin`, by their paths in the deployment's
/// folder: `firebase.json`, the site's files under `site/`, and the canonical-origin file there.
/// The site must pass the build's own verification first.
pub fn deployment(site: &dist::Files, origin: &str) -> Result<Entries, String> {
    hosting::canonical_origin_file(origin)?;
    let named = web::verify_copy(site).map_err(|error| format!("package hosting: {error}"))?;
    files_for(&named, site, origin)
}

/// [`deployment`] for a site whose policy and file names `named` holds.
fn files_for(named: &web::Named, site: &dist::Files, origin: &str) -> Result<Entries, String> {
    let canonical = hosting::canonical_origin_file(origin)?;
    if site.contains_key(hosting::CANONICAL_FILE) {
        return Err(format!(
            "package hosting: the site already holds {}, which is not part of the build",
            hosting::CANONICAL_FILE
        ));
    }
    let samples = archive_web::samples(named, origin)?;
    let firebase = samples
        .into_iter()
        .find(|(name, _)| name == "firebase.json")
        .map(|(_, text)| text)
        .ok_or("package hosting: no firebase.json sample was made")?;
    let config: Value = serde_json::from_str(&firebase)
        .map_err(|error| format!("package hosting: firebase.json is not JSON: {error}"))?;
    let problems = served_plainly(&config);
    if !problems.is_empty() {
        return Err(format!(
            "package hosting: firebase.json would not serve {} as it is: {}",
            canonical_path(),
            problems.join("; ")
        ));
    }
    let mut files = Entries::new();
    files.insert(String::from("firebase.json"), firebase.into_bytes());
    for (name, bytes) in site {
        files.insert(format!("site/{name}"), bytes.clone());
    }
    files.insert(
        format!("site/{}", hosting::CANONICAL_FILE),
        canonical.into_bytes(),
    );
    Ok(files)
}

/// What in a Firebase Hosting configuration could answer a request for the canonical-origin
/// file with anything but the file as it was deployed, or keep it from being deployed: each
/// problem in words. A pattern this check cannot read for certain counts as one that matches.
pub fn served_plainly(config: &Value) -> Vec<String> {
    let path = canonical_path();
    let mut problems = Vec::new();
    let sites: Vec<&Value> = match config.get("hosting") {
        Some(Value::Array(sites)) => sites.iter().collect(),
        Some(site @ Value::Object(_)) => vec![site],
        _ => return vec![String::from("there is no `hosting` section")],
    };
    for site in sites {
        for key in ["rewrites", "redirects"] {
            let Some(rules) = site.get(key) else {
                continue;
            };
            let Some(rules) = rules.as_array() else {
                problems.push(format!("`{key}` is not a list"));
                continue;
            };
            for rule in rules {
                if let Some(why) = rule_touches(rule, &path) {
                    problems.push(format!("a rule of `{key}` {why}"));
                }
            }
        }
        if let Some(rules) = site.get("headers") {
            for rule in rules.as_array().into_iter().flatten() {
                let types = rule
                    .get("headers")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .any(|header| {
                        header
                            .get("key")
                            .and_then(Value::as_str)
                            .is_some_and(|key| key.eq_ignore_ascii_case("content-type"))
                    });
                if types && let Some(why) = rule_touches(rule, &path) {
                    problems.push(format!("a header rule that sets Content-Type {why}"));
                }
            }
        }
        if let Some(patterns) = site.get("ignore") {
            let patterns: Vec<&str> = patterns
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if let Some(pattern) = patterns.iter().find(|pattern| may_match(pattern, &path)) {
                problems.push(format!(
                    "`ignore` has `{pattern}`, which may leave the file out of the deploy"
                ));
            }
        }
        if site.get("trailingSlash") == Some(&Value::Bool(true)) {
            problems.push(String::from(
                "`trailingSlash: true` may redirect the file's address to one ending in /",
            ));
        }
        if site.get("i18n").is_some() {
            problems.push(String::from(
                "`i18n` may answer the file's address with another file",
            ));
        }
    }
    problems
}

/// Why `rule` (a rewrite, a redirect or a header rule) may apply to `path`, or `None` when its
/// pattern cannot match it.
fn rule_touches(rule: &Value, path: &str) -> Option<String> {
    if rule.get("regex").is_some() {
        return Some(String::from(
            "has a regular expression, which this check cannot read; use `source` globs",
        ));
    }
    match rule.get("source").or_else(|| rule.get("glob")) {
        Some(Value::String(pattern)) => {
            may_match(pattern, path).then(|| format!("with the pattern `{pattern}` matches {path}"))
        }
        _ => Some(String::from("names no pattern this check can read")),
    }
}

/// Whether the glob `pattern` may match the request path `path`. On the safe side: `*` and `**`
/// both match any characters, `/` included; `?` matches one; `{a,b}` is each of its choices; a
/// pattern with a class, an extended glob, a nested brace or an escape is taken to match.
pub fn may_match(pattern: &str, path: &str) -> bool {
    if pattern.contains(['[', ']', '(', ')', '!', '+', '@', '\\']) {
        return true;
    }
    let Some(choices) = expand(pattern) else {
        return true;
    };
    choices.iter().any(|choice| {
        let anchored = if choice.starts_with('/') || choice.starts_with('*') {
            choice.clone()
        } else {
            format!("/{choice}")
        };
        let pattern: Vec<char> = anchored.chars().collect();
        let path: Vec<char> = path.chars().collect();
        glob(&pattern, &path)
    })
}

/// The choices of one level of braces: `a{b,c}d` is `abd` and `acd`. `None` for a nested or
/// unclosed brace.
fn expand(pattern: &str) -> Option<Vec<String>> {
    let Some(open) = pattern.find('{') else {
        return (!pattern.contains('}')).then(|| vec![pattern.to_owned()]);
    };
    let (before, rest) = pattern.split_at(open);
    let rest = rest.get(1..)?;
    let close = rest.find('}')?;
    let (inside, after) = rest.split_at(close);
    if inside.contains('{') {
        return None;
    }
    let after = after.get(1..)?;
    let mut choices = Vec::new();
    for tail in expand(after)? {
        for choice in inside.split(',') {
            choices.push(format!("{before}{choice}{tail}"));
        }
    }
    Some(choices)
}

/// Matches `pattern` against all of `text`: `*` any run of characters, `?` one, else itself.
fn glob(pattern: &[char], text: &[char]) -> bool {
    match pattern.split_first() {
        None => text.is_empty(),
        Some(('*', rest)) => {
            (0..=text.len()).any(|skip| glob(rest, text.get(skip..).unwrap_or(&[])))
        }
        Some(('?', rest)) => text.split_first().is_some_and(|(_, more)| glob(rest, more)),
        Some((wanted, rest)) => text
            .split_first()
            .is_some_and(|(found, more)| found == wanted && glob(rest, more)),
    }
}

#[cfg(test)]
mod tests {
    use super::{files_for, may_match, served_plainly};
    use crate::package::web::samples;
    use crate::web::Named;
    use crate::web::dist::Files;
    use firecraft_testkit::covers;
    use serde_json::json;

    const POLICY: &str = "default-src 'none'; script-src 'self' 'sha256-M' 'wasm-unsafe-eval'; \
                          img-src 'self'; connect-src 'self'; \
                          require-trusted-types-for 'script'; trusted-types 'none'";

    fn named() -> Named {
        Named {
            policy: String::from(POLICY),
            script: String::from("app-1.js"),
            module: String::from("app-1_bg.wasm"),
            icon: String::from("icon-1.png"),
        }
    }

    fn site() -> Files {
        ["index.html", "app-1.js", "app-1_bg.wasm", "icon-1.png"]
            .into_iter()
            .map(|name| (name.to_owned(), name.as_bytes().to_vec()))
            .collect()
    }

    #[test]
    fn the_deployment_is_the_site_the_sample_for_its_origin_and_the_canonical_file() {
        covers!("REL-032", "REL-034");
        let origin = "https://demo-project.web.app";
        let files = files_for(&named(), &site(), origin).unwrap();
        let names: Vec<&str> = files.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            [
                "firebase.json",
                "site/app-1.js",
                "site/app-1_bg.wasm",
                "site/canonical-origin.txt",
                "site/icon-1.png",
                "site/index.html",
            ]
        );
        // The site's files unchanged; the canonical origin on one line.
        for (name, bytes) in site() {
            assert_eq!(files[&format!("site/{name}")], bytes);
        }
        assert_eq!(
            files["site/canonical-origin.txt"],
            b"https://demo-project.web.app\n"
        );
        // firebase.json is, byte for byte, the archive's sample made for this origin: the page's
        // policy from the build, the script and the icon named on this origin.
        let sample = samples(&named(), origin).unwrap();
        assert_eq!(files["firebase.json"], sample[0].1.as_bytes());
        let text = String::from_utf8(files["firebase.json"].clone()).unwrap();
        assert!(text.contains("script-src https://demo-project.web.app/app-1.js 'sha256-M'"));
        assert!(!text.contains("rewrites") && !text.contains("redirects"));
        let config: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(served_plainly(&config), Vec::<String>::new());
        // A final `/` is left out; the file is the same.
        let slash = files_for(&named(), &site(), "https://demo-project.web.app/").unwrap();
        assert_eq!(slash, files);
    }

    #[test]
    fn no_deployment_is_made_for_an_origin_the_app_would_refuse_or_a_site_that_has_the_file() {
        covers!("REL-034");
        for origin in [
            "http://demo-project.web.app",
            "https://demo-project.web.app:443",
            "https://Demo-Project.web.app",
            "https://1.2.3.4",
            "https://demo-project.web.app/app",
        ] {
            assert!(files_for(&named(), &site(), origin).is_err(), "{origin}");
        }
        let mut with_file = site();
        with_file.insert(
            String::from("canonical-origin.txt"),
            b"https://other.example\n".to_vec(),
        );
        let problem = files_for(&named(), &with_file, "https://demo-project.web.app").unwrap_err();
        assert!(problem.contains("not part of the build"), "{problem}");
    }

    /// The origin of a Firebase Hosting preview channel: the site, two hyphens, the channel's
    /// name, a hyphen and the host's random part (`https://<site>--<channel>-<random>.web.app`).
    const PREVIEW: &str = "https://demo-site--preview-a1b2c3d4.web.app";

    /// Every address in `text`: each `https://` or `http://` run up to a character no address
    /// of these files holds.
    fn addresses(text: &str) -> Vec<String> {
        let mut found = Vec::new();
        for scheme in ["https://", "http://"] {
            for (at, _) in text.match_indices(scheme) {
                let address = text
                    .get(at..)
                    .unwrap_or_default()
                    .split(|c: char| c.is_ascii_whitespace() || matches!(c, ';' | '"' | ',' | '\''))
                    .next()
                    .unwrap_or_default();
                found.push(address.to_owned());
            }
        }
        found.sort_unstable();
        found.dedup();
        found
    }

    #[test]
    fn a_preview_channels_origin_is_accepted_and_is_the_one_origin_of_its_deployment() {
        // A deployment for a preview channel is made with the channel's own origin, whose host
        // has two hyphens in a row: everything made from it names exactly that origin, and the
        // site's files are not touched. A non-default port is carried the same way.
        covers!("REL-032", "REL-034");
        for origin in [PREVIEW, "https://demo-site--preview-a1b2c3d4.web.app:8443"] {
            let files = files_for(&named(), &site(), origin).unwrap();
            assert_eq!(
                files["site/canonical-origin.txt"],
                format!("{origin}\n").into_bytes(),
                "{origin}"
            );
            for (name, bytes) in site() {
                assert_eq!(files[&format!("site/{name}")], bytes, "{origin}: {name}");
            }
            let firebase = String::from_utf8(files["firebase.json"].clone()).unwrap();
            assert_eq!(
                firebase.as_str(),
                samples(&named(), origin).unwrap()[0].1,
                "{origin}"
            );
            // The policy names the script and the icon at that origin, and no other address.
            assert_eq!(
                addresses(&firebase),
                [format!("{origin}/app-1.js"), format!("{origin}/icon-1.png")],
                "{origin}"
            );
            assert!(
                firebase.contains(&format!("script-src {origin}/app-1.js 'sha256-M'")),
                "{origin}"
            );
            let config: serde_json::Value = serde_json::from_str(&firebase).unwrap();
            assert_eq!(served_plainly(&config), Vec::<String>::new(), "{origin}");
            // Given with a final `/`, the deployment is the same.
            let slash = files_for(&named(), &site(), &format!("{origin}/")).unwrap();
            assert_eq!(slash, files, "{origin}");
        }
    }

    #[test]
    fn a_preview_channels_origin_written_otherwise_is_refused() {
        // Each of these is refused before anything is made, as the canonical-origin file
        // decides: a path, a query or a fragment; the default port, which the browser leaves
        // out, and a port out of range or with a leading zero; plain HTTP, which only the
        // loopback host may use and a deployment never; upper case, which the browser lowers;
        // and a trailing dot, which makes a host name of its own.
        covers!("REL-032", "REL-034");
        for origin in [
            "https://demo-site--preview-a1b2c3d4.web.app/app",
            "https://demo-site--preview-a1b2c3d4.web.app//",
            "https://demo-site--preview-a1b2c3d4.web.app?channel=preview",
            "https://demo-site--preview-a1b2c3d4.web.app#preview",
            "https://demo-site--preview-a1b2c3d4.web.app:443",
            "https://demo-site--preview-a1b2c3d4.web.app:0",
            "https://demo-site--preview-a1b2c3d4.web.app:65536",
            "https://demo-site--preview-a1b2c3d4.web.app:08443",
            "https://demo-site--preview-a1b2c3d4.web.app:",
            "http://demo-site--preview-a1b2c3d4.web.app",
            "http://127.0.0.1:5000",
            "https://Demo-Site--preview-a1b2c3d4.web.app",
            "https://demo-site--preview-A1B2C3D4.web.app",
            "HTTPS://demo-site--preview-a1b2c3d4.web.app",
            "https://demo-site--preview-a1b2c3d4.web.app.",
            "https://demo-site--preview-a1b2c3d4.web.app./",
            "https://demo-site--preview-a1b2c3d4-.web.app",
            "demo-site--preview-a1b2c3d4.web.app",
        ] {
            // Refused for the origin itself, which the message quotes as given.
            let problem = files_for(&named(), &site(), origin).unwrap_err();
            assert!(
                problem.contains(&format!("`{origin}`")),
                "{origin}: {problem}"
            );
        }
    }

    const FILE: &str = "/canonical-origin.txt";

    #[test]
    fn a_pattern_that_may_reach_the_canonical_file_is_found() {
        covers!("REL-034");
        for pattern in [
            "**",
            "/**",
            "*",
            "/*",
            "**/*.txt",
            "/canonical-origin.txt",
            "canonical-origin.txt",
            "/canonical-*.txt",
            "/*-origin.???",
            "/{index.html,canonical-origin.txt}",
            "/canonical-origin.@(txt|html)",
            "/[c]anonical-origin.txt",
            "!(/index.html)",
            "/{a,{b,c}}",
            "/canonical\\-origin.txt",
        ] {
            assert!(may_match(pattern, FILE), "{pattern}");
        }
        for pattern in [
            "/",
            "/index.html",
            "/app/**",
            "/*.html",
            "/*.wasm",
            "/{index.html,app.js}",
            "/canonical-origin.txt/",
            "/canonical-origin.tx",
            "/?anonical-origin.txt?",
        ] {
            assert!(!may_match(pattern, FILE), "{pattern}");
        }
    }

    #[test]
    fn a_configuration_that_would_not_serve_the_canonical_file_as_it_is_is_refused() {
        covers!("REL-034");
        let plain = json!({ "hosting": {
            "public": "site",
            "headers": [
                { "source": "**", "headers": [{ "key": "X-Frame-Options", "value": "DENY" }] },
                { "source": "/app-1_bg.wasm",
                  "headers": [{ "key": "Content-Type", "value": "application/wasm" }] }
            ],
            "redirects": [{ "source": "/old/**", "destination": "/", "type": 301 }],
            "rewrites": [{ "source": "/app/**", "destination": "/index.html" }],
            "ignore": ["firebase.json", "**/.*"],
            "cleanUrls": true,
            "trailingSlash": false
        }});
        assert_eq!(served_plainly(&plain), Vec::<String>::new());
        let refused = |config: serde_json::Value, expected: &str| {
            let problems = served_plainly(&config);
            assert!(
                problems.iter().any(|problem| problem.contains(expected)),
                "{expected}: {problems:?}"
            );
        };
        // The page for every path, as a single-page app is often configured.
        refused(
            json!({ "hosting": { "rewrites": [{ "source": "**", "destination": "/index.html" }] }}),
            "a rule of `rewrites` with the pattern `**`",
        );
        refused(
            json!({ "hosting": { "redirects": [
                { "source": "/canonical-origin.txt", "destination": "https://other.example" }
            ] }}),
            "a rule of `redirects` with the pattern `/canonical-origin.txt`",
        );
        refused(
            json!({ "hosting": { "rewrites": [{ "regex": "^/c.*$", "destination": "/" }] }}),
            "regular expression",
        );
        refused(
            json!({ "hosting": { "rewrites": [{ "destination": "/" }] }}),
            "names no pattern",
        );
        refused(
            json!({ "hosting": { "rewrites": { "source": "/x" } }}),
            "`rewrites` is not a list",
        );
        refused(
            json!({ "hosting": { "headers": [
                { "source": "**/*.txt", "headers": [{ "key": "content-type", "value": "text/html" }] }
            ] }}),
            "a header rule that sets Content-Type",
        );
        refused(
            json!({ "hosting": { "ignore": ["**/*.txt"] }}),
            "`ignore` has `**/*.txt`",
        );
        refused(
            json!({ "hosting": { "trailingSlash": true }}),
            "trailingSlash",
        );
        refused(
            json!({ "hosting": { "i18n": { "root": "/localized" } }}),
            "i18n",
        );
        refused(json!({ "functions": {} }), "no `hosting` section");
        // Several sites: each is checked.
        refused(
            json!({ "hosting": [
                { "site": "a" },
                { "site": "b", "rewrites": [{ "source": "/*", "function": "f" }] }
            ]}),
            "with the pattern `/*`",
        );
    }
}
