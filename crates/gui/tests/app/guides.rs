//! What **Add project** explains before a credential exists: how a key and an OAuth client are
//! made, the console pages for it, and what a key gives away.

use firecraft_gui::app::AppView;
use firecraft_testkit::covers;
use firecraft_testkit::gui::Stage;

use crate::rig::{Rig, window};
use crate::say::{assert_says, says};

const ACCOUNTS: &str = "https://console.cloud.google.com/iam-admin/serviceaccounts";
const CLIENTS: &str = "https://console.developers.google.com/auth/clients";
const PERSONAL: &str = "https://console.cloud.google.com/auth/overview/personal";
const LIBRARY: &str = "https://console.cloud.google.com/apis/library";

fn method(rig: &Rig, name: &str) -> Stage<AppView> {
    let mut stage = rig.mount(window(1_280.0, 3_000.0));
    rig.click(&mut stage, "Button", "Add project");
    rig.click(&mut stage, "Button", name);
    stage
}

/// Every page that was opened in the system browser.
fn opened(rig: &Rig) -> Vec<String> {
    let opened = rig.opener.opened();
    opened.iter().map(|url| url.as_str().to_owned()).collect()
}

/// Presses every button that opens a page, one after another.
fn open_all(rig: &Rig, stage: &mut Stage<AppView>) {
    let buttons: Vec<_> = stage
        .tree()
        .all("Button")
        .filter(|button| button.name.starts_with("Open in your browser"))
        .cloned()
        .collect();
    for button in &buttons {
        stage.click(button);
        rig.settle(stage);
    }
}

#[test]
fn a_key_is_explained_with_its_page_and_with_what_is_safer() {
    covers!(UI: "CON-100", "SEC-013");
    let rig = Rig::open();
    let mut stage = method(&rig, "Use a service account key");
    // The warning, and each of the ways that are safer.
    for part in [
        "long-lived and powerful",
        "least-privileged role",
        "Google Cloud CLI sign-in",
        "a Google account",
        "temporary access token",
    ] {
        assert_says(&mut stage, part);
    }
    // The steps, and the page they are done on, named in full.
    for part in ["choose the project", "choose Add key", "as JSON", ACCOUNTS] {
        assert_says(&mut stage, part);
    }
    assert!(opened(&rig).is_empty(), "no page opens by itself");
    open_all(&rig, &mut stage);
    assert_eq!(opened(&rig), [ACCOUNTS]);
    // For the project that is named, which is the one that is added then.
    rig.click(&mut stage, "TextInput", "Project ID");
    stage.enter("demo-other");
    rig.settle(&mut stage);
    let page = format!("{ACCOUNTS}?project=demo-other");
    assert_says(&mut stage, &page);
    open_all(&rig, &mut stage);
    assert_eq!(opened(&rig), [ACCOUNTS, &page]);
    // What cannot be a project goes into no address.
    rig.click(&mut stage, "TextInput", "Project ID");
    stage.press("end");
    stage.enter("&x=1#y");
    rig.settle(&mut stage);
    assert!(!says(&mut stage, "?project="));
    open_all(&rig, &mut stage);
    assert_eq!(opened(&rig), [ACCOUNTS, &page, ACCOUNTS]);
    assert!(rig.network.sent().is_empty());
}

#[test]
fn an_oauth_client_is_explained_with_its_pages_and_its_limits() {
    covers!(UI: "CON-134");
    let rig = Rig::open();
    let mut stage = method(&rig, "Sign in with a Google account");
    for part in [
        "FireCraft has no OAuth client of its own",
        "A consent page that names FireCraft therefore shows a client that someone created",
        "then Desktop app",
        "Personal mode needs no review and shows no warning",
        "only the Google account that created it",
        "each further account needs a client of its own",
        "shows a warning before you consent",
        "sign in again every seven days",
        "The Firebase Management API, and the API of each service you choose",
    ] {
        assert_says(&mut stage, part);
    }
    assert!(opened(&rig).is_empty(), "no page opens by itself");
    open_all(&rig, &mut stage);
    let opened = opened(&rig);
    assert_eq!(opened.len(), 3, "{opened:?}");
    assert_eq!(opened[0], CLIENTS);
    assert_eq!(opened[1], PERSONAL);
    assert_eq!(opened[2], LIBRARY);
    for page in &opened {
        assert!(says(&mut stage, page), "{page} is not named in full");
    }
    assert!(rig.browser.opened().is_empty(), "no sign-in has begun");
}
