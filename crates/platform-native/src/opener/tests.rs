use std::sync::Mutex;

use firecraft_ports::{BoxFuture, Opener, Url};
use firecraft_testkit::covers;

use super::{LINUX_OPEN, MACOS_OPEN, NativeOpener, Plan, plan_for};
use crate::DesktopSystem;

const ADDRESS: &str = "https://accounts.google.com/o/oauth2/v2/auth?client_id=demo&state=a%20b";

fn url(text: &str) -> Url {
    Url::parse(text).unwrap()
}

#[test]
fn each_system_hands_the_address_as_one_argument_to_its_own_interface() {
    covers!("SEC-011", "SEC-032");
    let address = url(ADDRESS);
    assert_eq!(
        plan_for(DesktopSystem::Windows, &address).unwrap(),
        Plan::Launcher {
            address: String::from(ADDRESS)
        }
    );
    assert_eq!(
        plan_for(DesktopSystem::MacOs, &address).unwrap(),
        Plan::Program {
            program: MACOS_OPEN,
            argument: String::from(ADDRESS)
        }
    );
    assert_eq!(
        plan_for(DesktopSystem::Linux, &address).unwrap(),
        Plan::Program {
            program: LINUX_OPEN,
            argument: String::from(ADDRESS)
        }
    );
    assert!(MACOS_OPEN.starts_with('/') && LINUX_OPEN.starts_with('/'));
    // The address is one argument, as the parser wrote it: no white space splits it.
    let hostile = url("http://127.0.0.1:1/?a=$(x);b=`y`&c=\"d\" e|f");
    let Plan::Program { argument, .. } = plan_for(DesktopSystem::Linux, &hostile).unwrap() else {
        panic!("not a program");
    };
    assert_eq!(argument, hostile.as_str());
    assert!(!argument.chars().any(char::is_whitespace));
}

#[test]
fn every_scheme_but_http_and_https_is_refused_before_anything_runs() {
    covers!("SEC-032");
    for text in [
        "file:///etc/passwd",
        "javascript:alert(1)",
        "ftp://example.com/",
        "mailto:user@example.com",
        "data:text/html,x",
        "ms-settings:privacy",
        "x-apple.systempreferences:",
    ] {
        for system in DesktopSystem::ALL {
            let refused = plan_for(system, &url(text)).unwrap_err();
            assert_eq!(refused.code().as_str(), "opener.scheme_refused", "{text}");
        }
    }
    assert!(plan_for(DesktopSystem::Windows, &url("http://127.0.0.1:9/")).is_ok());
}

static SEEN: Mutex<Vec<Plan>> = Mutex::new(Vec::new());

fn record(plan: Plan) -> BoxFuture<'static, Result<(), firecraft_model::Error>> {
    SEEN.lock().unwrap().push(plan);
    Box::pin(async { Ok(()) })
}

#[tokio::test]
async fn the_opener_hands_its_plan_over_and_runs_nothing_for_a_refused_address() {
    covers!("SEC-011", "SEC-032");
    let opener = NativeOpener::recording(DesktopSystem::MacOs, record);
    opener.open_url(&url(ADDRESS)).await.unwrap();
    let refused = opener.open_url(&url("file:///x")).await.unwrap_err();
    assert_eq!(refused.code().as_str(), "opener.scheme_refused");
    assert_eq!(
        *SEEN.lock().unwrap(),
        vec![Plan::Program {
            program: MACOS_OPEN,
            argument: String::from(ADDRESS)
        }]
    );
}
