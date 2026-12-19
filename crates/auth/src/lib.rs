//! # firecraft-auth (layer L2)
//!
//! Turns a credential (a service account key, a Google user sign-in, or the emulator's built-in
//! admin access) into access tokens, and refreshes them before they expire.
//!
//! May depend only on `firecraft-model` and `firecraft-ports`. It must not depend on the other L2
//! crate (`clients`), on any higher layer, on an adapter or on an interface library. Signing and
//! network access go through ports, so that key material stays inside the adapters (ARC-023).
