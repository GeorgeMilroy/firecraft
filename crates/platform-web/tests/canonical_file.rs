//! The canonical-origin file of a deployment (REL-034), as the deployment step writes it
//! (`hosting::canonical_origin_file`, behind `cargo xtask package hosting`), against the web
//! app's own reading of it (`firecraft_platform_web::canonical::origin_of`). The step is xtask's,
//! which may depend on no FireCraft crate but the test kit, so the rule lives in the test kit's
//! `hosting` file, which xtask compiles by its path; this test of the web adapter holds the two
//! together: whatever the step writes, the app reads as exactly that origin, and whatever the app
//! would refuse, the step refuses before it writes anything.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed assertion is how a test reports"
)]

use firecraft_platform_web::canonical::{Answer, Canonical, decide, origin_of};
use firecraft_testkit::covers;
use firecraft_testkit::hosting::canonical_origin_file;

/// Every combination of these pieces is tried: forms that pass, forms the app refuses, forms the
/// app would read as another origin, and forms a browser reads as an address.
const SCHEMES: &[&str] = &["https://", "http://", "HTTPS://", "", "ftp://"];
const HOSTS: &[&str] = &[
    "demo-project.web.app",
    "demo-project.firebaseapp.com",
    "firecraft.example",
    "localhost",
    "a",
    "127.0.0.1",
    "1.2.3.4",
    "demo.123",
    "demo.0x1f",
    "0x7f000001",
    "Demo-Project.web.app",
    "demo-project..web.app",
    "demo-project.web.app.",
    "-demo.example",
    "demo-.example",
    "xn--nxasmq6b.example",
    "xn--a.example",
    "a_b.example",
    "user@firecraft.example",
    "[::1]",
    "",
];
const PORTS: &[&str] = &[
    "", ":443", ":8443", ":0", ":1", ":65535", ":65536", ":08443", ":",
];
const ENDS: &[&str] = &["", "/", "//", "/app", "?a=1", "#a", "\n", " "];

#[test]
fn the_web_app_reads_exactly_the_origin_the_deployment_step_writes() {
    covers!("REL-034");
    let mut written = 0_usize;
    for scheme in SCHEMES {
        for host in HOSTS {
            for port in PORTS {
                for end in ENDS {
                    let given = format!("{scheme}{host}{port}{end}");
                    let Ok(file) = canonical_origin_file(&given) else {
                        continue;
                    };
                    written = written.saturating_add(1);
                    let origin = file
                        .strip_suffix('\n')
                        .unwrap_or_else(|| panic!("{given:?}: the file has no line end"));
                    assert!(!origin.contains(['\n', '\r', ' ']), "{given:?}: {file:?}");
                    // The app reads the file as this origin, and the origin as itself.
                    assert_eq!(
                        origin_of(&file).as_deref(),
                        Some(origin),
                        "{given:?}: the app reads {file:?} otherwise"
                    );
                    assert_eq!(origin_of(&given).as_deref(), Some(origin), "{given:?}");
                    // At that origin the app opens its store; at another it goes there.
                    assert_eq!(decide(origin, Answer::Text(&file)), Canonical::Here);
                    assert_eq!(
                        decide("https://other.example", Answer::Text(&file)),
                        Canonical::Elsewhere(origin.to_owned())
                    );
                }
            }
        }
    }
    // The forms that must pass did: https, a host name, an optional port, an optional final `/`.
    // 5 host names (the three of the examples, `localhost` and `a`) x 4 ports (none, 8443, 1,
    // 65535) x 2 ends (none, `/`).
    assert_eq!(written, 40, "the step wrote {written} files");
}

#[test]
fn what_the_web_app_refuses_the_deployment_step_refuses_too() {
    covers!("REL-034");
    for scheme in SCHEMES {
        for host in HOSTS {
            for port in PORTS {
                for end in ENDS {
                    let given = format!("{scheme}{host}{port}{end}");
                    if origin_of(&given).is_none() {
                        assert!(
                            canonical_origin_file(&given).is_err(),
                            "{given:?}: the app refuses it, but the step would write it"
                        );
                    }
                }
            }
        }
    }
}
