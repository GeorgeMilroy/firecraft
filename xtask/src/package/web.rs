//! The web archive (REL-010): the finished browser build of `cargo xtask wasm`, unchanged, with
//! sample files of the response headers a host should send (REL-032) and the notices.
//!
//! ```text
//! FireCraft-<version>-web/
//!   site/                      the files of apps/firecraft-web/dist, served from the root
//!   headers/firebase.json      a Firebase Hosting configuration with the headers
//!   headers/_headers           the same headers in the `_headers` form some static hosts read
//!   headers/README.txt         what to replace, and why each header is there
//!   LICENSE-MIT, LICENSE-APACHE, NOTICE, THIRD-PARTY-LICENSES.txt
//! ```
//!
//! The samples are written from the header rules of [`web::hosting`], the same code from which
//! the web smoke tests' server sends its headers: the page's policy in header form (the script and
//! the tab icon named by their exact URLs instead of `'self'`, and `frame-ancestors 'none'`), the
//! other headers of REL-032, and the caching of the page and of the hashed files. Those URLs need
//! the origin the site is served from, which a release does not know, so the samples name the
//! placeholder origin [`PLACEHOLDER_ORIGIN`] unless `--origin` gives one. Left unchanged, the
//! placeholder makes the browser refuse the script (and the icon): the app does not start, which
//! fails closed. Every sample names the origin it was made for, and `package verify web` reads it
//! back, makes the samples again for that origin and compares every byte.

use std::collections::BTreeMap;

use super::third_party::Scope;
use super::zip::{self, Entries};
use super::{Names, OUT_DIR};
use crate::ci::Ran;
use crate::web;
use crate::web::hosting::{self, Origin, Rule};

/// The origin the samples name when none is given.
pub const PLACEHOLDER_ORIGIN: &str = "https://firecraft.example";

/// The names of the samples, in the order they are written.
const SAMPLES: [&str; 3] = ["firebase.json", "_headers", "README.txt"];

/// The longest line Cloudflare Pages reads in a `_headers` file, and the most rules it reads.
const HEADERS_LINE_LIMIT: usize = 2000;
const HEADERS_RULE_LIMIT: usize = 100;

/// What introduces the origin in the README; the origin follows on the next line, indented.
const README_ORIGIN: &str = "These samples are made for this origin:\n  ";

/// `package web [--origin <https://host>]`.
pub fn package(names: &Names, args: &[&str]) -> Result<(), String> {
    let origin = match args {
        [] => PLACEHOLDER_ORIGIN.to_owned(),
        ["--origin", origin] => (*origin).to_owned(),
        _ => {
            return Err(String::from(
                "usage: cargo xtask package web [--origin <https://host>]",
            ));
        }
    };
    let site = web::finished_files().map_err(|error| {
        format!("web archive: {error}; build the web app first with `cargo xtask wasm`")
    })?;
    let notices = super::notice_files(names, Scope::Web)?;
    let entries = archive(names, &site, &notices, &origin)?;
    let bytes = zip::write(&entries)?;
    let path = super::out_dir()?.join(names.web());
    super::write(&path, &bytes, &names.web())?;
    println!(
        "wrote {OUT_DIR}/{} ({} files, {} bytes)",
        names.web(),
        entries.len(),
        bytes.len()
    );
    Ok(())
}

/// The archive's entries.
pub fn archive(
    names: &Names,
    site: &web::dist::Files,
    notices: &BTreeMap<String, Vec<u8>>,
    origin: &str,
) -> Result<Entries, String> {
    let root = names.web_root();
    let named = web::verify_copy(site)?;
    let mut entries = Entries::new();
    for (name, bytes) in site {
        entries.insert(format!("{root}/site/{name}"), bytes.clone());
    }
    for (name, text) in samples(&named, origin)? {
        entries.insert(format!("{root}/headers/{name}"), text.into_bytes());
    }
    for (name, bytes) in notices {
        entries.insert(format!("{root}/{name}"), bytes.clone());
    }
    Ok(entries)
}

/// The paths of a rule as Firebase Hosting's `source` globs: `**` for every path.
fn firebase_sources(rule: &Rule) -> Vec<String> {
    match rule.paths {
        hosting::Paths::Every => vec![String::from("**")],
        _ => rule.paths.patterns(),
    }
}

/// `firebase.json`: the `hosting` section, as JSON with fixed formatting.
fn firebase(rules: &[Rule]) -> Result<String, String> {
    let mut blocks = Vec::new();
    for rule in rules {
        let headers = rule
            .headers
            .iter()
            .map(|(key, value)| {
                format!(
                    "          {{ \"key\": {}, \"value\": {} }}",
                    serde_json::Value::from(key.as_str()),
                    serde_json::Value::from(value.as_str())
                )
            })
            .collect::<Vec<_>>()
            .join(",\n");
        for source in firebase_sources(rule) {
            blocks.push(format!(
                "      {{\n        \"source\": {},\n        \"headers\": [\n{headers}\n        ]\n      }}",
                serde_json::Value::from(source)
            ));
        }
    }
    let text = format!(
        "{{\n  \"hosting\": {{\n    \"public\": \"site\",\n    \"headers\": [\n{}\n    ]\n  }}\n}}\n",
        blocks.join(",\n")
    );
    serde_json::from_str::<serde_json::Value>(&text)
        .map_err(|error| format!("the firebase.json sample is not JSON: {error}"))?;
    Ok(text)
}

/// `_headers`: a block per path, its headers indented below it.
fn headers_file(rules: &[Rule]) -> Result<String, String> {
    let mut text = String::new();
    let mut count = 0_usize;
    for rule in rules {
        for pattern in rule.paths.patterns() {
            count = count.saturating_add(1);
            text.push_str(&pattern);
            text.push('\n');
            for (name, value) in &rule.headers {
                text.push_str(&format!("  {name}: {value}\n"));
            }
        }
    }
    if count > HEADERS_RULE_LIMIT {
        return Err(format!(
            "the _headers sample has {count} rules; Cloudflare Pages reads {HEADERS_RULE_LIMIT}"
        ));
    }
    if let Some(line) = text.lines().find(|line| line.len() > HEADERS_LINE_LIMIT) {
        return Err(format!(
            "a line of the _headers sample is {} characters long; Cloudflare Pages reads \
             {HEADERS_LINE_LIMIT}: {}",
            line.len(),
            line.get(..60).unwrap_or(line)
        ));
    }
    Ok(text)
}

/// The README of the samples, for `origin`.
fn readme(origin: &Origin) -> String {
    let placeholder = if origin.as_str() == PLACEHOLDER_ORIGIN {
        format!(
            "{PLACEHOLDER_ORIGIN} is a placeholder. Make the samples for the real origin with \
             `cargo xtask package web --origin https://host`, or replace {PLACEHOLDER_ORIGIN} in \
             both files with the origin, written exactly as the browser shows it (https://host). \
             With the placeholder left in, the browser refuses the script and the app does not \
             start.\n\n"
        )
    } else {
        String::new()
    };
    format!(
        "Response headers for a host that serves the FireCraft web app\n\n\
         {README_ORIGIN}{origin}\n\n\
         {placeholder}\
         Serve the files of `site/` from the root of that origin, over HTTPS, and nothing else \
         there. The page declares its own content security policy, but a policy in the page \
         cannot forbid framing and must admit every script of its origin ('self'). Send these \
         headers as well:\n\n\
         - firebase.json: the `hosting` section for Firebase Hosting (deploy it with the files of \
         `site/` as its public folder).\n\
         - _headers: the same headers in the form that several static hosts read from a file \
         named `_headers` at the site's root.\n\n\
         One origin only\n\n\
         The policy names the app's script and its tab icon by their full URLs on this one \
         origin, so that no other script or image there can load. Served from any other origin, \
         the page still loads, but the browser refuses the script and the app does not start: \
         it fails closed. Firebase Hosting serves a site on two default domains, \
         SITE.web.app and SITE.firebaseapp.com, with the same content and configuration, and on \
         every custom domain connected to it. Its documentation describes no way to redirect \
         one default domain to the other (a redirect in firebase.json matches the path, not the \
         domain), but a custom domain can be connected so that it redirects every request to \
         another domain. So choose the one origin the app is opened from, make the samples for \
         it, and connect any other custom domain as a redirect to it. On the default domain \
         that is not chosen, the app does not start.\n\n\
         The headers:\n\
         - Content-Security-Policy: the page's policy, with the script and the icon named by \
         their URLs and frame-ancestors 'none'. It names no address for violation reports.\n\
         - X-Frame-Options: DENY, for browsers that do not read frame-ancestors.\n\
         - Cross-Origin-Opener-Policy: same-origin, so that a page that opens the app cannot \
         reach it.\n\
         - X-Content-Type-Options: nosniff, so that a file is used only as its type says.\n\
         - Referrer-Policy: no-referrer.\n\
         - Strict-Transport-Security: only HTTPS for a year. Leave it out if the host sends it \
         already.\n\
         - Cache-Control: {page_cache} for the page (`/` and `/index.html`): a browser may keep \
         it but asks the host before each use, so that it never starts a page that names files \
         a newer deploy has removed. Without it, Firebase Hosting lets a browser keep any file \
         for an hour.\n\
         - Cache-Control: {hashed_cache} for the script, the module and the icon, which are \
         named by the hash of their contents: a changed file gets a new name.\n\
         - Content-Type: application/wasm for the module, which browsers need to compile it as \
         it downloads.\n",
        origin = origin.as_str(),
        page_cache = hosting::PAGE_CACHE,
        hashed_cache = hosting::HASHED_CACHE,
    )
}

/// The sample header files for a page that declares `named.policy` and loads `named.script`,
/// `named.module` and `named.icon`, served from `origin`.
pub fn samples(named: &web::Named, origin: &str) -> Result<Vec<(String, String)>, String> {
    let origin = Origin::parse(origin)?;
    if !origin.is_https() {
        return Err(format!(
            "`{}` is not an https origin (`https://host`, lower case, no path)",
            origin.as_str()
        ));
    }
    let rules = hosting::rules(&named.policy, &origin, &named.files())?;
    let texts = [firebase(&rules)?, headers_file(&rules)?, readme(&origin)];
    Ok(SAMPLES
        .iter()
        .map(|name| (*name).to_owned())
        .zip(texts)
        .collect())
}

/// The one origin a sample names: in the README, the line after [`README_ORIGIN`]; in the
/// others, the URL of `script` in every `script-src`, without the script's name.
fn named_origin(sample: &str, text: &str, script: &str) -> Result<String, String> {
    let mut found: Vec<String> = Vec::new();
    if sample == "README.txt" {
        for (at, marker) in text.match_indices(README_ORIGIN) {
            let line = text
                .get(at.saturating_add(marker.len())..)
                .and_then(|after| after.lines().next())
                .unwrap_or("");
            found.push(line.to_owned());
        }
    } else {
        let suffix = format!("/{script}");
        for (at, directive) in text.match_indices("script-src ") {
            let after = text.get(at.saturating_add(directive.len())..).unwrap_or("");
            let url = after
                .split(|c: char| c.is_ascii_whitespace() || matches!(c, ';' | '"'))
                .next()
                .unwrap_or("");
            match url.strip_suffix(&suffix) {
                Some(origin) => found.push(origin.to_owned()),
                None => {
                    return Err(format!(
                        "the {sample} sample's `script-src` does not name /{script} by its URL"
                    ));
                }
            }
        }
    }
    found.sort_unstable();
    found.dedup();
    match found.as_slice() {
        [origin] => Ok(origin.clone()),
        [] => Err(format!(
            "the {sample} sample names no origin that can be read"
        )),
        more => Err(format!(
            "the {sample} sample names more than one origin: {more:?}"
        )),
    }
}

/// The one origin the samples of an archive were made for: each must name one, the same.
fn samples_origin(found: &[(String, String)], script: &str) -> Result<String, String> {
    let mut origins: Vec<(String, String)> = Vec::new();
    for (name, text) in found {
        origins.push((name.clone(), named_origin(name, text, script)?));
    }
    let first = origins
        .first()
        .map(|(_, origin)| origin.clone())
        .ok_or("the archive holds no header samples")?;
    if origins.iter().any(|(_, origin)| *origin != first) {
        return Err(format!(
            "the header samples name different origins: {}",
            origins
                .iter()
                .map(|(name, origin)| format!("{name} {origin}"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(first)
}

/// The origin the samples `found` (by name, as text) were made for, when they are, byte for byte,
/// the samples this program makes for the site `named` and that origin, and no other file.
fn check_samples(named: &web::Named, found: &[(String, String)]) -> Result<String, String> {
    let origin = samples_origin(found, &named.script)?;
    let expected = samples(named, &origin)
        .map_err(|error| format!("the samples name the origin {origin}: {error}"))?;
    let mut problems = Vec::new();
    for (name, text) in &expected {
        match found.iter().find(|(found_name, _)| found_name == name) {
            None => problems.push(format!("the {name} sample is missing")),
            Some((_, found_text)) if found_text != text => problems.push(format!(
                "the {name} sample is not the one made for {origin}"
            )),
            Some(_) => {}
        }
    }
    for (name, _) in found {
        if !expected
            .iter()
            .any(|(expected_name, _)| expected_name == name)
        {
            problems.push(format!("{name} is not a header sample"));
        }
    }
    if problems.is_empty() {
        Ok(origin)
    } else {
        Err(problems.join("; "))
    }
}

/// `package verify web`: the archive reads back; its site passes the web build's own
/// verification (SEC-070 to SEC-072) and is, file for file and byte for byte, the finished build
/// in `apps/firecraft-web/dist` (an error when there is none); its header samples are, byte for byte, the ones this
/// program makes for that site and for the origin they name; its notices are this commit's; and
/// no file holds a path of this machine (SEC-089). With no path of this machine to search for,
/// the result is "not run".
pub fn verify(names: &Names) -> Result<Ran, String> {
    let path = crate::repo::path(OUT_DIR)?.join(names.web());
    let bytes = super::read(&path, &names.web())?;
    let entries = zip::read(&bytes).map_err(|error| format!("verify web: {error}"))?;
    let root = format!("{}/", names.web_root());
    let mut site = web::dist::Files::new();
    let mut found = Vec::new();
    for (name, contents) in &entries {
        let Some(inner) = name.strip_prefix(&root) else {
            return Err(format!("verify web: {name} is outside the folder {root}"));
        };
        if let Some(file) = inner.strip_prefix("site/") {
            if file.contains('/') {
                return Err(format!("verify web: {name}: the site must be flat"));
            }
            site.insert(file.to_owned(), contents.clone());
        } else if let Some(sample) = inner.strip_prefix("headers/") {
            let text = String::from_utf8(contents.clone())
                .map_err(|_| format!("verify web: {name} is not UTF-8"))?;
            found.push((sample.to_owned(), text));
        }
    }
    let named = web::verify_copy(&site).map_err(|error| format!("verify web: {error}"))?;
    // The archive's own copy of the site only proves that it agrees with itself; what REL-010
    // asks is that it is the finished build. Without that build there is nothing to compare
    // with, which is a failure, never a pass.
    let build = web::finished_files().map_err(|error| {
        format!(
            "verify web: there is no finished web build to compare the archive's site with \
             ({error}); build it with `cargo xtask wasm` before `cargo xtask package verify web`"
        )
    })?;
    let site_problems = site_differences(&build, &site);
    if !site_problems.is_empty() {
        return Err(format!(
            "verify web: the archive's site is not the finished build in apps/firecraft-web/dist: \
             {}",
            site_problems.join("; ")
        ));
    }
    let origin = check_samples(&named, &found).map_err(|error| format!("verify web: {error}"))?;
    let notices = super::notice_files(names, Scope::Web)?;
    let expected = archive(names, &site, &notices, &origin)
        .map_err(|error| format!("verify web: the samples' origin {origin}: {error}"))?;
    let problems = differences(&expected, &entries);
    if !problems.is_empty() {
        return Err(format!("verify web: {}", problems.join("; ")));
    }
    let searched = super::scan_for_paths(
        entries
            .iter()
            .map(|(name, contents)| (format!("{}: {name}", names.web()), contents.as_slice())),
    )?;
    println!(
        "{}: {} files; the site verifies, the header samples are those for {origin}, the notices \
         are this commit's",
        names.web(),
        entries.len()
    );
    Ok(super::path_search_outcome(
        searched,
        &names.web(),
        &format!("{}: no path of this machine", names.web()),
    ))
}

/// How the site files of an archive differ from the finished build, file by file: missing,
/// different in any byte, or not part of the build.
fn site_differences(build: &web::dist::Files, site: &web::dist::Files) -> Vec<String> {
    let mut problems = Vec::new();
    for (name, contents) in build {
        match site.get(name) {
            None => problems.push(format!("site/{name} is missing")),
            Some(actual) if actual != contents => {
                problems.push(format!("site/{name} differs from the build"));
            }
            Some(_) => {}
        }
    }
    for name in site.keys() {
        if !build.contains_key(name) {
            problems.push(format!("site/{name} is not a file of the build"));
        }
    }
    problems
}

/// How `found` differs from `expected`, entry by entry: missing, different in any byte, or extra.
fn differences(expected: &Entries, found: &Entries) -> Vec<String> {
    let mut problems = Vec::new();
    for (name, contents) in expected {
        match found.get(name) {
            None => problems.push(format!("{name} is missing")),
            Some(actual) if actual != contents => problems.push(format!("{name} differs")),
            Some(_) => {}
        }
    }
    for name in found.keys() {
        if !expected.contains_key(name) {
            problems.push(format!("{name} does not belong in the archive"));
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::{PLACEHOLDER_ORIGIN, check_samples, samples, site_differences};
    use crate::web::Named;
    use crate::web::dist::Files;
    use firecraft_testkit::covers;

    #[test]
    fn the_site_of_the_archive_is_the_finished_build_byte_for_byte_and_file_for_file() {
        covers!("REL-010");
        let build: Files = [
            ("index.html", "page"),
            ("app-1.js", "script"),
            ("app-1_bg.wasm", "module"),
        ]
        .into_iter()
        .map(|(name, text)| (name.to_owned(), text.as_bytes().to_vec()))
        .collect();
        assert_eq!(site_differences(&build, &build), Vec::<String>::new());
        let mut site = build.clone();
        site.insert(String::from("app-1.js"), b"scripT".to_vec());
        site.remove("app-1_bg.wasm");
        site.insert(String::from("extra.js"), b"more".to_vec());
        assert_eq!(
            site_differences(&build, &site),
            [
                "site/app-1.js differs from the build",
                "site/app-1_bg.wasm is missing",
                "site/extra.js is not a file of the build",
            ]
        );
    }

    const POLICY: &str = "default-src 'none'; script-src 'self' 'sha256-M' 'sha256-L' \
                          'wasm-unsafe-eval'; img-src 'self'; connect-src 'self'; \
                          require-trusted-types-for 'script'; trusted-types 'none'";

    fn named(script: &str, icon: &str) -> Named {
        Named {
            policy: String::from(POLICY),
            script: String::from(script),
            module: script.replace(".js", "_bg.wasm"),
            icon: String::from(icon),
        }
    }

    fn standard() -> Named {
        named("app-0123456789abcdef.js", "icon-0123456789abcdef.png")
    }

    #[test]
    fn the_samples_send_the_header_policy_and_every_header_of_rel_032() {
        covers!("REL-010", "REL-032");
        let files = samples(&standard(), PLACEHOLDER_ORIGIN).unwrap();
        let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["firebase.json", "_headers", "README.txt"]);
        let policy = "default-src 'none'; script-src \
                      https://firecraft.example/app-0123456789abcdef.js 'sha256-M' 'sha256-L' \
                      'wasm-unsafe-eval'; \
                      img-src https://firecraft.example/icon-0123456789abcdef.png; \
                      connect-src 'self'; require-trusted-types-for 'script'; \
                      trusted-types 'none'; frame-ancestors 'none'";
        let firebase: serde_json::Value = serde_json::from_str(&files[0].1).unwrap();
        assert_eq!(firebase["hosting"]["public"], "site");
        let rule = |source: &str| {
            firebase["hosting"]["headers"]
                .as_array()
                .unwrap()
                .iter()
                .find(|rule| rule["source"] == source)
                .unwrap_or_else(|| panic!("no rule for {source}"))
                .clone()
        };
        let value = |source: &str, key: &str| {
            rule(source)["headers"]
                .as_array()
                .unwrap()
                .iter()
                .find(|header| header["key"] == key)
                .map(|header| header["value"].as_str().unwrap().to_owned())
        };
        assert_eq!(
            value("**", "Content-Security-Policy").as_deref(),
            Some(policy)
        );
        assert_eq!(value("**", "X-Frame-Options").as_deref(), Some("DENY"));
        assert_eq!(
            value("**", "Cross-Origin-Opener-Policy").as_deref(),
            Some("same-origin")
        );
        assert_eq!(
            value("**", "X-Content-Type-Options").as_deref(),
            Some("nosniff")
        );
        assert_eq!(
            value("**", "Referrer-Policy").as_deref(),
            Some("no-referrer")
        );
        assert!(value("**", "Strict-Transport-Security").is_some());
        // The page is asked for again before each use; the hashed files are kept for a year.
        for page in ["/", "/index.html"] {
            assert_eq!(value(page, "Cache-Control").as_deref(), Some("no-cache"));
        }
        for file in [
            "/app-0123456789abcdef.js",
            "/app-0123456789abcdef_bg.wasm",
            "/icon-0123456789abcdef.png",
        ] {
            assert_eq!(
                value(file, "Cache-Control").as_deref(),
                Some("public, max-age=31536000, immutable"),
                "{file}"
            );
        }
        let wasm = firebase["hosting"]["headers"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|rule| rule["headers"][0]["key"] == "Content-Type")
            .collect::<Vec<_>>();
        assert_eq!(wasm.len(), 1);
        assert_eq!(wasm[0]["source"], "/app-0123456789abcdef_bg.wasm");
        assert_eq!(wasm[0]["headers"][0]["value"], "application/wasm");

        let generic = &files[1].1;
        assert!(generic.starts_with("/*\n  Content-Security-Policy: "));
        assert!(generic.contains(&format!("  Content-Security-Policy: {policy}\n")));
        assert!(
            generic.contains(
                "\n/\n  Cache-Control: no-cache\n/index.html\n  Cache-Control: no-cache\n"
            )
        );
        assert!(generic.contains(
            "\n/icon-0123456789abcdef.png\n  Cache-Control: public, max-age=31536000, immutable\n"
        ));
        assert!(
            generic.ends_with("/app-0123456789abcdef_bg.wasm\n  Content-Type: application/wasm\n")
        );
        for (_, text) in &files {
            assert!(!text.contains("report-uri") && !text.contains("report-to"));
        }
        let readme = &files[2].1;
        assert!(readme.contains(&format!("made for this origin:\n  {PLACEHOLDER_ORIGIN}\n")));
        assert!(readme.contains("is a placeholder"));
        assert!(readme.contains("SITE.web.app and SITE.firebaseapp.com"));
        assert!(readme.contains("fails closed"));
        assert!(readme.contains("Cache-Control: no-cache for the page"));
    }

    #[test]
    fn another_origin_is_named_and_a_malformed_one_refused() {
        covers!("REL-032");
        let files = samples(
            &named("app-1.js", "icon-1.png"),
            "https://demo-firecraft.web.app/",
        )
        .unwrap();
        assert!(
            files[1]
                .1
                .contains("script-src https://demo-firecraft.web.app/app-1.js ")
        );
        assert!(
            files[1]
                .1
                .contains("; img-src https://demo-firecraft.web.app/icon-1.png; ")
        );
        assert!(
            files[2]
                .1
                .contains("origin:\n  https://demo-firecraft.web.app\n")
        );
        assert!(!files[2].1.contains("placeholder"));
        for bad in [
            "http://x.example",
            "https://",
            "https://x.example/path",
            "https://X.example",
            "https://x.example; script-src *",
            "http://127.0.0.1:5",
        ] {
            assert!(
                samples(&named("app-1.js", "icon-1.png"), bad).is_err(),
                "{bad}"
            );
        }
        // A policy line longer than Cloudflare Pages reads in `_headers`.
        let mut long = named("app-1.js", "icon-1.png");
        long.policy = long
            .policy
            .replace("'sha256-M'", &"'sha256-M' ".repeat(200));
        let problem = samples(&long, PLACEHOLDER_ORIGIN).unwrap_err();
        assert!(problem.contains("Cloudflare Pages reads 2000"), "{problem}");
    }

    #[test]
    fn the_samples_read_back_only_when_every_byte_is_the_one_made_for_their_origin() {
        covers!("REL-032");
        let site = standard();
        for origin in [PLACEHOLDER_ORIGIN, "https://demo-firecraft.web.app"] {
            let made = samples(&site, origin).unwrap();
            assert_eq!(check_samples(&site, &made).unwrap(), origin);
        }
        let made = samples(&site, "https://demo-firecraft.web.app").unwrap();
        let changed = |index: usize, change: &dyn Fn(&str) -> String| {
            let mut changed = made.clone();
            changed[index].1 = change(&changed[index].1);
            assert_ne!(changed, made, "the change changed nothing");
            check_samples(&site, &changed)
        };
        let csp_line = |text: &str| {
            text.lines()
                .find(|line| line.contains("Content-Security-Policy"))
                .unwrap()
                .to_owned()
        };
        // No policy at all, in either file: no origin can be read.
        for index in [0, 1] {
            let problem = changed(index, &|text| text.replace(&csp_line(text), "")).unwrap_err();
            assert!(problem.contains("names no origin"), "{problem}");
        }
        // A policy that admits every script.
        let problem = changed(1, &|text| {
            text.replace(
                "script-src https://demo-firecraft.web.app/",
                "script-src * https://demo-firecraft.web.app/",
            )
        })
        .unwrap_err();
        assert!(problem.contains("does not name"), "{problem}");
        // Weakened elsewhere, the origin still read: the bytes differ.
        for (index, from, to) in [
            (0, "; frame-ancestors 'none'", ""),
            (1, "; frame-ancestors 'none'", ""),
            (1, "  X-Frame-Options: DENY\n", ""),
            (0, "\"no-cache\"", "\"max-age=86400\""),
            (1, "connect-src 'self'", "connect-src *"),
            (2, "fails closed", "works anywhere"),
        ] {
            let problem = changed(index, &|text| text.replace(from, to)).unwrap_err();
            assert!(
                problem.contains("is not the one made for https://demo-firecraft.web.app"),
                "{from}: {problem}"
            );
        }
        // Samples that name different origins, or a README that names none.
        let problem = changed(2, &|text| {
            text.replace(
                "  https://demo-firecraft.web.app\n",
                "  https://other.example\n",
            )
        })
        .unwrap_err();
        assert!(problem.contains("different origins"), "{problem}");
        let problem =
            changed(2, &|text| text.replace("made for this origin:", "for:")).unwrap_err();
        assert!(
            problem.contains("README.txt sample names no origin"),
            "{problem}"
        );
        // All three moved to another origin together: each byte is then that origin's.
        let mut moved = made.clone();
        for (_, text) in &mut moved {
            *text = text.replace("demo-firecraft.web.app", "other.example");
        }
        assert_eq!(
            check_samples(&site, &moved).unwrap(),
            "https://other.example"
        );
        // A sample missing or one more.
        let mut fewer = made.clone();
        fewer.pop();
        assert!(
            check_samples(&site, &fewer)
                .unwrap_err()
                .contains("README.txt sample is missing")
        );
        let mut more = made.clone();
        more.push((String::from("netlify.toml"), made[1].1.clone()));
        assert!(
            check_samples(&site, &more)
                .unwrap_err()
                .contains("netlify.toml is not")
        );
        // An origin that is not https is refused even when every byte matches it.
        let mut http = made.clone();
        for (_, text) in &mut http {
            *text = text.replace("https://demo-firecraft.web.app", "http://127.0.0.1:5");
        }
        assert!(check_samples(&site, &http).is_err());
    }
}
