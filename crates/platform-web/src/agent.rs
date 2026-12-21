//! Which browser the page runs in, as far as reaching this computer from the page goes (CON-030),
//! and whether the page was served over HTTPS.
//!
//! Only one thing is told apart: Safari, which blocks a request from an HTTPS page to loopback
//! and offers no permission to allow it, from the browsers that ask the user first or allow it
//! (Chrome, Edge, Firefox). That Safari does so is the knowledge register's KC-305, held as
//! Inferred: the whole reading rests on it, and lives in [`kind_of`] alone, so that a change is
//! made in one place. Every browser on iOS and iPadOS is built on Safari's engine, so it counts
//! as Safari whatever it calls itself.
//!
//! The browser's own description of itself (`navigator.userAgent`) is what is read: it is not a
//! proof of anything, and a page that is wrong about it only shows the wrong one of two
//! sentences; nothing is allowed or refused by it. The reading is plain data and compiles on
//! every target; [`here`] asks the browser, in the WebAssembly build only.

/// The browser, as far as reaching loopback from the page goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Safari, or any browser on iOS or iPadOS (KC-305).
    Safari,
    /// A browser that asks the user before the page reaches loopback, or lets it: Chrome, Edge,
    /// Firefox and the others.
    AsksOrAllows,
}

/// The kind of browser that describes itself as `user_agent` (KC-305, Inferred).
///
/// Safari names `Safari/` and `AppleWebKit/` and none of the Chromium names; Chrome and Edge
/// name `Safari/` too, beside `Chrome/` (and Edge `Edg/`), and Firefox names neither. A device
/// of iOS or iPadOS names itself (`iPhone`, `iPad`, `iPod`), whichever browser runs there.
#[must_use]
pub fn kind_of(user_agent: &str) -> Kind {
    let apple_device = ["iPhone", "iPad", "iPod"]
        .iter()
        .any(|device| user_agent.contains(device));
    let webkit_safari = user_agent.contains("Safari/") && user_agent.contains("AppleWebKit/");
    let chromium = ["Chrome/", "Chromium/", "CriOS/", "Edg/", "EdgA/", "Android"]
        .iter()
        .any(|name| user_agent.contains(name));
    if apple_device || (webkit_safari && !chromium) {
        Kind::Safari
    } else {
        Kind::AsksOrAllows
    }
}

/// Whether a page whose address starts with `protocol`, as `location.protocol` gives it
/// (`https:`), was served over HTTPS.
#[must_use]
pub fn secure_protocol(protocol: &str) -> bool {
    protocol.eq_ignore_ascii_case("https:")
}

/// The kind of browser this page runs in, and whether the page was served over HTTPS. A browser
/// that does not say counts as one that asks, over plain HTTP: the sentence about the
/// permission is then shown, and discovery left to the browser.
#[cfg(target_arch = "wasm32")]
#[must_use]
pub fn here() -> (Kind, bool) {
    let Some(window) = web_sys::window() else {
        return (Kind::AsksOrAllows, false);
    };
    let kind = window
        .navigator()
        .user_agent()
        .map_or(Kind::AsksOrAllows, |agent| kind_of(&agent));
    let secure = window
        .location()
        .protocol()
        .is_ok_and(|protocol| secure_protocol(&protocol));
    (kind, secure)
}

#[cfg(test)]
mod tests {
    use super::{Kind, kind_of, secure_protocol};

    /// What each browser says of itself, as recorded from its own `navigator.userAgent`.
    const SAFARI_MAC: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Safari/605.1.15";
    const SAFARI_IPHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.2 Mobile/15E148 Safari/604.1";
    const CHROME_IPHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/131.0.6778.73 Mobile/15E148 Safari/604.1";
    const FIREFOX_IPAD: &str = "Mozilla/5.0 (iPad; CPU OS 18_2 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) FxiOS/133.0 Mobile/15E148 Safari/605.1.15";
    const CHROME_WINDOWS: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
    const CHROME_MAC: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
    const CHROME_ANDROID: &str = "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36";
    const EDGE_WINDOWS: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";
    const FIREFOX_WINDOWS: &str =
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:133.0) Gecko/20100101 Firefox/133.0";
    const FIREFOX_LINUX: &str =
        "Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0";

    #[test]
    fn safari_and_every_browser_on_ios_are_told_from_chrome_edge_and_firefox() {
        firecraft_testkit::covers!("CON-030");
        for safari in [SAFARI_MAC, SAFARI_IPHONE, CHROME_IPHONE, FIREFOX_IPAD] {
            assert_eq!(kind_of(safari), Kind::Safari, "{safari}");
        }
        for other in [
            CHROME_WINDOWS,
            CHROME_MAC,
            CHROME_ANDROID,
            EDGE_WINDOWS,
            FIREFOX_WINDOWS,
            FIREFOX_LINUX,
        ] {
            assert_eq!(kind_of(other), Kind::AsksOrAllows, "{other}");
        }
        // A browser that says nothing of itself is not taken for Safari.
        assert_eq!(kind_of(""), Kind::AsksOrAllows);
    }

    #[test]
    fn only_an_https_page_is_secure() {
        firecraft_testkit::covers!("CON-030");
        assert!(secure_protocol("https:"));
        assert!(!secure_protocol("http:"));
        assert!(!secure_protocol("file:"));
    }
}
