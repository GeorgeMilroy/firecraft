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

/// A listener on `address`, an address of the loopback range `127.0.0.0/8` other than
/// `127.0.0.1`, on a port that the operating system chooses. The egress policy counts only
/// `127.0.0.1` as loopback, so a stand-in here plays a host of another machine while every byte
/// stays on this one. Linux and Windows answer on the whole range; macOS only on `127.0.0.1`
/// unless an alias is configured, and there the bind fails.
///
/// # Errors
///
/// `InvalidInput` when `address` is outside `127.0.0.0/8`; otherwise the operating system's
/// error when it can bind no port.
pub fn loopback_listener_at(address: Ipv4Addr) -> std::io::Result<TcpListener> {
    if !address.is_loopback() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "not a loopback address",
        ));
    }
    #[expect(
        clippy::disallowed_methods,
        reason = "a socket bound outside the adapters: on loopback, for tests, in a crate that no \
                  release build contains (ARC-021, ARC-091)"
    )]
    TcpListener::bind((address, 0))
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::{loopback_listener, loopback_listener_at};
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

    #[test]
    fn a_listener_elsewhere_in_the_loopback_range_is_never_off_the_machine() {
        covers!("ARC-021");
        let refused = loopback_listener_at(Ipv4Addr::new(192, 0, 2, 1)).unwrap_err();
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput);
        let refused = loopback_listener_at(Ipv4Addr::UNSPECIFIED).unwrap_err();
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput);
    }
}
