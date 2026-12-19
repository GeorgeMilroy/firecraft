//! # firecraft-ports (layer L1)
//!
//! Traits for everything outside the process (HTTP, key protection, signing, key-value storage,
//! clock, randomness, files, pickers, opener, processes, local listener, spawner, instance lock),
//! each with an in-memory fake for deterministic tests (ARC-020). Layers L2 to L4 see the outside
//! world only through these traits, which is what lets one engine run on desktop, on the web and
//! under test.
//!
//! May depend only on `firecraft-model`. It must not depend on any higher layer, on an adapter, on
//! an interface library, or on a crate that performs I/O itself: adapters provide the I/O.
//!
//! The ports and their fakes arrive in a later work package.
