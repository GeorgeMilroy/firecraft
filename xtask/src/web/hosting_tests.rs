//! The tests of the header rules (`crates/testkit/src/hosting.rs`), kept apart from that file
//! because two crates compile it.

use super::hosting::{
    CANONICAL_FILE, Files, HASHED_CACHE, Origin, PAGE_CACHE, Paths, Rule, canonical_origin_file,
    distinct, header_policy, headers_for, rules,
};
use firecraft_testkit::covers;

const PAGE: &str = "default-src 'none'; script-src 'self' 'sha256-M' 'sha256-L' \
                    'wasm-unsafe-eval'; style-src 'sha256-S'; img-src 'self'; connect-src 'self' \
                    http://localhost:*; require-trusted-types-for 'script'; trusted-types 'none'";

fn origin() -> Origin {
    Origin::parse("https://firecraft.example").unwrap()
}

const FILES: Files<'static> = Files {
    script: "app-1.js",
    module: "app-1_bg.wasm",
    icon: "icon-1.png",
};

#[test]
fn the_header_form_names_the_script_and_the_icon_by_url_and_refuses_framing() {
    covers!("SEC-070", "REL-032");
    let (script, icon) = ("app-1.js", "icon-1.png");
    assert_eq!(
        header_policy(PAGE, &origin(), script, icon).unwrap(),
        "default-src 'none'; script-src https://firecraft.example/app-1.js 'sha256-M' \
         'sha256-L' 'wasm-unsafe-eval'; style-src 'sha256-S'; \
         img-src https://firecraft.example/icon-1.png; connect-src 'self' \
         http://localhost:*; require-trusted-types-for 'script'; trusted-types 'none'; \
         frame-ancestors 'none'"
    );
    // The loopback origin of the smoke tests' server is named the same way.
    let loopback = Origin::parse("http://127.0.0.1:5").unwrap();
    assert!(
        header_policy(PAGE, &loopback, script, icon)
            .unwrap()
            .contains("script-src http://127.0.0.1:5/app-1.js 'sha256-M'")
    );
    // A page policy without Trusted Types is refused rather than copied weaker.
    let untyped = PAGE.replace("; trusted-types 'none'", "");
    assert!(header_policy(&untyped, &origin(), script, icon).is_err());
    assert!(header_policy("default-src 'none'", &origin(), script, icon).is_err());
    for bad_script in [
        "a.js; script-src *",
        "a b.js",
        "a.mjs",
        "",
        "../a.js",
        ".js",
    ] {
        assert!(
            header_policy(PAGE, &origin(), bad_script, icon).is_err(),
            "{bad_script}"
        );
    }
    let framed = format!("{PAGE}; frame-ancestors *");
    assert!(header_policy(&framed, &origin(), script, icon).is_err());
    let reported = format!("{PAGE}; report-uri /x");
    assert!(header_policy(&reported, &origin(), script, icon).is_err());
    // The icon: a PNG, in place of exactly `img-src 'self'`.
    for bad_icon in ["i.png data:", "i.png; img-src *", "i.svg", "data:image/png"] {
        assert!(
            header_policy(PAGE, &origin(), script, bad_icon).is_err(),
            "{bad_icon}"
        );
    }
    let no_image = PAGE.replace(" img-src 'self';", "");
    assert!(header_policy(&no_image, &origin(), script, icon).is_err());
    let wider = PAGE.replace("img-src 'self'", "img-src 'self' data:");
    assert!(header_policy(&wider, &origin(), script, icon).is_err());
}

#[test]
fn reads_an_https_origin_or_the_loopback_origin_and_nothing_else() {
    covers!("REL-032");
    for (text, origin, https) in [
        (
            "https://firecraft.example",
            "https://firecraft.example",
            true,
        ),
        ("https://demo-1.web.app/", "https://demo-1.web.app", true),
        ("https://x.example:8443", "https://x.example:8443", true),
        ("http://127.0.0.1:4321", "http://127.0.0.1:4321", false),
    ] {
        let read = Origin::parse(text).unwrap();
        assert_eq!(read.as_str(), origin);
        assert_eq!(read.is_https(), https, "{text}");
    }
    for bad in [
        "http://x.example",
        "https://",
        "https://x.example/path",
        "https://X.example",
        "https://x.example; script-src *",
        "https://x.example:",
        "https://x.example:1:2",
        "https://:443",
        "http://localhost:5",
        "http://127.0.0.1",
        "http://127.0.0.1:5/x",
        "https://x.example//",
    ] {
        assert!(Origin::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn the_rules_cache_the_page_never_unasked_and_the_hashed_files_for_a_year() {
    covers!("REL-032");
    let rules = rules(PAGE, &origin(), &FILES).unwrap();
    let names = |path: &str| -> Vec<(String, String)> { headers_for(&rules, path) };
    let value = |path: &str, header: &str| -> Option<String> {
        names(path)
            .into_iter()
            .find(|(name, _)| name == header)
            .map(|(_, value)| value)
    };
    for page in ["/", "/index.html", "/?x=1"] {
        assert_eq!(value(page, "Cache-Control").as_deref(), Some(PAGE_CACHE));
    }
    for file in ["/app-1.js", "/app-1_bg.wasm", "/icon-1.png"] {
        assert_eq!(value(file, "Cache-Control").as_deref(), Some(HASHED_CACHE));
    }
    assert_eq!(HASHED_CACHE, "public, max-age=31536000, immutable");
    assert_eq!(
        value("/app-1_bg.wasm", "Content-Type").as_deref(),
        Some("application/wasm")
    );
    assert_eq!(value("/app-1.js", "Content-Type"), None);
    // Every path gets the policy and the other headers of REL-032, and no header twice.
    for path in [
        "/",
        "/index.html",
        "/app-1.js",
        "/app-1_bg.wasm",
        "/icon-1.png",
        "/other",
    ] {
        let found = names(path);
        for header in [
            "Content-Security-Policy",
            "X-Frame-Options",
            "Cross-Origin-Opener-Policy",
            "X-Content-Type-Options",
            "Referrer-Policy",
            "Strict-Transport-Security",
        ] {
            assert_eq!(
                found.iter().filter(|(name, _)| name == header).count(),
                1,
                "{path} {header}"
            );
        }
    }
    assert_eq!(value("/other", "Cache-Control"), None);
    assert!(
        value("/", "Content-Security-Policy")
            .unwrap()
            .ends_with("; frame-ancestors 'none'")
    );
    // The rules' paths, as the samples write them.
    assert_eq!(rules[0].paths, Paths::Every);
    assert_eq!(rules[0].paths.patterns(), ["/*"]);
    assert_eq!(rules[1].paths.patterns(), ["/", "/index.html"]);
    assert_eq!(
        rules[2].paths.patterns(),
        ["/app-1.js", "/app-1_bg.wasm", "/icon-1.png"]
    );
    assert!(!Paths::Page.matches("/index.htm"));
    assert!(!Paths::Files(vec![String::from("a.js")]).matches("/b/a.js"));
}

#[test]
fn a_module_that_is_not_one_or_a_header_given_twice_is_refused() {
    covers!("REL-032");
    let bad_module = Files {
        module: "app-1.js",
        ..FILES
    };
    assert!(rules(PAGE, &origin(), &bad_module).is_err());
    let mut doubled = rules(PAGE, &origin(), &FILES).unwrap();
    let paths = [String::from("/"), String::from("/app-1.js")];
    assert!(distinct(&doubled, &paths).is_ok());
    // A second caching header for every path, in another case: a host would join the two.
    doubled.push(Rule {
        paths: Paths::Every,
        headers: vec![(String::from("cache-control"), String::from("no-store"))],
    });
    assert!(distinct(&doubled, &paths).is_err());
}

#[test]
fn the_canonical_origin_file_holds_one_https_host_name_as_the_browser_writes_it() {
    covers!("REL-034");
    for (given, written) in [
        (
            "https://demo-project.web.app",
            "https://demo-project.web.app\n",
        ),
        (
            "https://demo-project.web.app/",
            "https://demo-project.web.app\n",
        ),
        (
            "https://firecraft.example:8443",
            "https://firecraft.example:8443\n",
        ),
        ("https://localhost", "https://localhost\n"),
        ("https://a-b.c1.example", "https://a-b.c1.example\n"),
    ] {
        assert_eq!(
            canonical_origin_file(given).as_deref(),
            Ok(written),
            "{given}"
        );
    }
    // What the web app would refuse, read as another origin, or read as an address.
    for refused in [
        "http://demo-project.web.app",
        "http://127.0.0.1:8080",
        "https://Demo-Project.web.app",
        "https://demo-project.web.app/app",
        "https://demo-project.web.app//",
        "https://demo-project.web.app:443",
        "https://demo-project.web.app:0",
        "https://demo-project.web.app:08443",
        "https://demo-project.web.app:65536",
        "https://demo-project.web.app:99999999999",
        "https://demo-project..web.app",
        "https://demo-project.web.app.",
        "https://-demo.web.app",
        "https://demo-.web.app",
        "https://xn--nxasmq6b.example",
        "https://1.2.3.4",
        "https://demo.123",
        "https://demo.0x1f",
        "https://",
        "",
        "demo-project.web.app",
        "https://demo site.example",
        "https://demo-project.web.app\nhttps://other.example",
    ] {
        assert!(canonical_origin_file(refused).is_err(), "{refused:?}");
    }
    let long_label = format!("https://{}.example", "a".repeat(64));
    assert!(canonical_origin_file(&long_label).is_err());
    let long_host = format!("https://{}example", "abcdefghi.".repeat(26));
    assert!(canonical_origin_file(&long_host).is_err());
    assert_eq!(CANONICAL_FILE, "canonical-origin.txt");
}
