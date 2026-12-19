//! # firecraft-platform-web (adapter)
//!
//! Browser implementations of the ports: `fetch`, WebCrypto, IndexedDB, file pickers, the task
//! queue and the Web Locks API. It must compile for `wasm32-unknown-unknown` (ARC-012), and it
//! also compiles on desktop targets so that workspace-wide checks cover it.
//!
//! May depend only on `firecraft-model` and `firecraft-ports` (ARC-010). Only the browser app may
//! depend on it. It must not depend on any other FireCraft crate or on an interface library.
