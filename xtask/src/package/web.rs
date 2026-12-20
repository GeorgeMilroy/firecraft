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
//! The headers' policy is the page's own policy in header form ([`crate::web::header_policy`]):
//! the script and the tab icon named by their exact URLs instead of `'self'`, and
//! `frame-ancestors 'none'`. Those URLs need the origin the site is served from, which a release does not know, so the samples name
//! the placeholder origin [`PLACEHOLDER_ORIGIN`] unless `--origin` gives one. Left unchanged, the
//! placeholder makes the browser refuse the script (and the icon): the app does not start, which
//! fails closed.

use std::collections::BTreeMap;

use super::third_party::Scope;
use super::zip::{self, Entries};
use super::{Names, OUT_DIR};
use crate::web;

/// The origin the samples name when none is given.
pub const PLACEHOLDER_ORIGIN: &str = "https://firecraft.example";

/// The headers other than the policy, as REL-032 lists them, for every path.
const HEADERS: &[(&str, &str)] = &[
    ("X-Frame-Options", "DENY"),
    ("Cross-Origin-Opener-Policy", "same-origin"),
    ("X-Content-Type-Options", "nosniff"),
    ("Referrer-Policy", "no-referrer"),
    ("Strict-Transport-Security", "max-age=31536000"),
];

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

/// The sample header files for a page that declares `named.policy` and loads `named.script` and
/// `named.icon`, served from `origin`.
pub fn samples(named: &web::Named, origin: &str) -> Result<Vec<(String, String)>, String> {
    let origin = origin.trim_end_matches('/');
    let valid = origin.starts_with("https://")
        && origin.len() > "https://".len()
        && origin
            .trim_start_matches("https://")
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | ':'));
    if !valid {
        return Err(format!(
            "`{origin}` is not an https origin (`https://host`, lower case, no path)"
        ));
    }
    let header_policy = web::header_policy(
        &named.policy,
        &format!("{origin}/{}", named.script),
        &format!("{origin}/{}", named.icon),
    )?;
    let mut all: Vec<(&str, String)> = vec![("Content-Security-Policy", header_policy)];
    all.extend(
        HEADERS
            .iter()
            .map(|(name, value)| (*name, (*value).to_owned())),
    );

    // firebase.json, as JSON with fixed formatting.
    let json_headers = |headers: &[(&str, String)]| {
        headers
            .iter()
            .map(|(key, value)| {
                format!(
                    "          {{ \"key\": {}, \"value\": {} }}",
                    serde_json::Value::from(*key),
                    serde_json::Value::from(value.as_str())
                )
            })
            .collect::<Vec<_>>()
            .join(",\n")
    };
    let wasm = [("Content-Type", String::from("application/wasm"))];
    let firebase = format!(
        "{{\n  \"hosting\": {{\n    \"public\": \"site\",\n    \"headers\": [\n      {{\n        \
         \"source\": \"**\",\n        \"headers\": [\n{}\n        ]\n      }},\n      {{\n        \
         \"source\": \"**/*.wasm\",\n        \"headers\": [\n{}\n        ]\n      }}\n    ]\n  \
         }}\n}}\n",
        json_headers(&all),
        json_headers(&wasm)
    );
    serde_json::from_str::<serde_json::Value>(&firebase)
        .map_err(|error| format!("the firebase.json sample is not JSON: {error}"))?;

    let mut generic = String::from("/*\n");
    for (name, value) in &all {
        generic.push_str(&format!("  {name}: {value}\n"));
    }
    generic.push_str("/*.wasm\n  Content-Type: application/wasm\n");

    let readme = format!(
        "Response headers for a host that serves the FireCraft web app\n\n\
         Serve the files of `site/` from the root of an origin that serves nothing else, over \
         HTTPS.\nThe page declares its own content security policy, but a policy in the page \
         cannot forbid framing and must admit every script of its origin ('self'). Send these \
         headers as well:\n\n\
         - firebase.json: the `hosting` section for Firebase Hosting (deploy it with the files of \
         `site/` as its public folder).\n\
         - _headers: the same headers in the form that several static hosts read from a file \
         named `_headers` at the site's root.\n\n\
         Before you use either, replace {PLACEHOLDER_ORIGIN} with the origin the site is \
         served from, written exactly as the browser shows it (https://host). The policy names \
         the app's script and its tab icon by their full URLs, so that no other script or image \
         on the origin can load. With the placeholder left in, the browser refuses the script \
         and the app does not start.\n\n\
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
         - Content-Type: application/wasm for the module, which browsers need to compile it as \
         it downloads.\n\n\
         The files of `site/` are named by the hash of their contents and may be cached for as \
         long as the host allows; `index.html` should not be cached.\n"
    );
    Ok(vec![
        (String::from("firebase.json"), firebase),
        (String::from("_headers"), generic),
        (String::from("README.txt"), readme),
    ])
}

/// `package verify web`: the archive reads back; its site passes the web build's own
/// verification (SEC-070 to SEC-072) and its samples are the ones that site gives; its notices
/// are this commit's; and no file holds a path of this machine (SEC-089).
pub fn verify(names: &Names) -> Result<(), String> {
    let path = crate::repo::path(OUT_DIR)?.join(names.web());
    let bytes = super::read(&path, &names.web())?;
    let entries = zip::read(&bytes).map_err(|error| format!("verify web: {error}"))?;
    let root = format!("{}/", names.web_root());
    let mut site = web::dist::Files::new();
    for (name, contents) in &entries {
        let Some(inner) = name.strip_prefix(&root) else {
            return Err(format!("verify web: {name} is outside the folder {root}"));
        };
        if let Some(file) = inner.strip_prefix("site/") {
            if file.contains('/') {
                return Err(format!("verify web: {name}: the site must be flat"));
            }
            site.insert(file.to_owned(), contents.clone());
        }
    }
    let notices = super::notice_files(names, Scope::Web)?;
    let expected_origin = PLACEHOLDER_ORIGIN;
    let mut expected = archive(names, &site, &notices, expected_origin)
        .map_err(|error| format!("verify web: {error}"))?;
    // An archive made with `--origin` has other samples; the site and the notices still match.
    let samples_of = |entries: &Entries| -> Vec<String> {
        entries
            .keys()
            .filter(|name| name.contains("/headers/"))
            .cloned()
            .collect()
    };
    if samples_of(&entries) != samples_of(&expected) {
        return Err(format!(
            "verify web: the archive's header samples are not {:?}",
            samples_of(&expected)
        ));
    }
    let custom_origin = entries
        .iter()
        .filter(|(name, _)| name.contains("/headers/"))
        .any(|(name, contents)| expected.get(name) != Some(contents));
    if custom_origin {
        println!("The header samples name another origin than the placeholder; not compared");
        expected.retain(|name, _| !name.contains("/headers/"));
    }
    let mut problems = Vec::new();
    for (name, contents) in &expected {
        match entries.get(name) {
            None => problems.push(format!("{name} is missing")),
            Some(actual) if actual != contents => problems.push(format!("{name} differs")),
            Some(_) => {}
        }
    }
    for name in entries.keys() {
        if !expected.contains_key(name) && !(custom_origin && name.contains("/headers/")) {
            problems.push(format!("{name} does not belong in the archive"));
        }
    }
    if !problems.is_empty() {
        return Err(format!("verify web: {}", problems.join("; ")));
    }
    super::scan_for_paths(
        entries
            .iter()
            .map(|(name, contents)| (format!("{}: {name}", names.web()), contents.as_slice())),
    )?;
    println!(
        "{}: {} files; the site verifies, the notices are this commit's, no path of this machine",
        names.web(),
        entries.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{PLACEHOLDER_ORIGIN, samples};
    use crate::web::Named;
    use firecraft_testkit::covers;

    const POLICY: &str = "default-src 'none'; script-src 'self' 'sha256-M' 'sha256-L' \
                          'wasm-unsafe-eval'; img-src 'self'; connect-src 'self'; \
                          require-trusted-types-for 'script'; trusted-types 'none'";

    fn named(script: &str, icon: &str) -> Named {
        Named {
            policy: String::from(POLICY),
            script: String::from(script),
            icon: String::from(icon),
        }
    }

    #[test]
    fn the_samples_send_the_header_policy_and_every_header_of_rel_032() {
        covers!("REL-010", "REL-032");
        let files = samples(
            &named("app-0123456789abcdef.js", "icon-0123456789abcdef.png"),
            PLACEHOLDER_ORIGIN,
        )
        .unwrap();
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
        let all = &firebase["hosting"]["headers"][0];
        assert_eq!(all["source"], "**");
        let value = |key: &str| {
            all["headers"]
                .as_array()
                .unwrap()
                .iter()
                .find(|header| header["key"] == key)
                .map(|header| header["value"].as_str().unwrap().to_owned())
        };
        assert_eq!(value("Content-Security-Policy").as_deref(), Some(policy));
        assert_eq!(value("X-Frame-Options").as_deref(), Some("DENY"));
        assert_eq!(
            value("Cross-Origin-Opener-Policy").as_deref(),
            Some("same-origin")
        );
        assert_eq!(value("X-Content-Type-Options").as_deref(), Some("nosniff"));
        assert_eq!(value("Referrer-Policy").as_deref(), Some("no-referrer"));
        assert!(value("Strict-Transport-Security").is_some());
        let wasm = &firebase["hosting"]["headers"][1];
        assert_eq!(wasm["source"], "**/*.wasm");
        assert_eq!(wasm["headers"][0]["value"], "application/wasm");
        let generic = &files[1].1;
        assert!(generic.starts_with("/*\n  Content-Security-Policy: "));
        assert!(generic.contains(&format!("  Content-Security-Policy: {policy}\n")));
        assert!(generic.ends_with("/*.wasm\n  Content-Type: application/wasm\n"));
        for (_, text) in &files {
            assert!(!text.contains("report-uri") && !text.contains("report-to"));
        }
        assert!(files[2].1.contains(PLACEHOLDER_ORIGIN));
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
        for bad in [
            "http://x.example",
            "https://",
            "https://x.example/path",
            "https://X.example",
            "https://x.example; script-src *",
        ] {
            assert!(
                samples(&named("app-1.js", "icon-1.png"), bad).is_err(),
                "{bad}"
            );
        }
    }
}
