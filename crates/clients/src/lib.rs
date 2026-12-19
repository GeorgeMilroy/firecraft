//! # firecraft-clients (layer L2)
//!
//! Typed REST clients for Firestore, Identity Toolkit, the Realtime Database, Cloud Storage,
//! project discovery and the emulator hub.
//!
//! May depend only on `firecraft-model` and `firecraft-ports`. It must not depend on the other L2
//! crate (`auth`), on any higher layer, on an adapter or on an interface library. Every request
//! goes out through the `HttpClient` port (ARC-021), never through an HTTP library directly.
