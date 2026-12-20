//! Loopback listeners for tests.
//!
//! ARC-021 lets product code reach the network through the `HttpClient` port only and accept
//! connections through the `LocalListener` port only, and the workspace lints forbid opening a
//! socket anywhere else. Tests need a listener on loopback: for a stand-in server, or to learn a
//! port that is free. This is the one place that binds one, so that the lint's exception is
//! written once and every other `bind` in the workspace is a finding.

use std::net::{Ipv4Addr, TcpListener};

/// A listener on `127.0.0.1`, on a port that the operating system chooses.
///
/// # Errors
///
/// The operating system's error when it can bind no port.
pub fn loopback_listener() -> std::io::Result<TcpListener> {
    #[expect(
        clippy::disallowed_methods,
        reason = "the one socket bound outside the adapters: on loopback, for tests, in a crate \
                  that no release build contains (ARC-021, ARC-091)"
    )]
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
}

#[cfg(test)]
mod tests {
    use super::loopback_listener;
    use crate::covers;

    #[test]
    fn the_listener_is_on_loopback_and_on_a_port_of_its_own() {
        covers!("ARC-021");
        let first = loopback_listener().unwrap().local_addr().unwrap();
        let held = loopback_listener().unwrap();
        let second = loopback_listener().unwrap().local_addr().unwrap();
        assert!(first.ip().is_loopback(), "{first}");
        assert_ne!(first.port(), 0);
        assert_ne!(held.local_addr().unwrap().port(), second.port());
    }
}
