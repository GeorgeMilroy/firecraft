//! # firecraft-platform-native (adapter)
//!
//! Desktop implementations of the ports: HTTP, the OS keychain, `redb`, files, dialogs,
//! processes, the loopback listener, the task spawner and the instance lock.
//!
//! May depend only on `firecraft-model` and `firecraft-ports` (ARC-010). Only the desktop app and
//! the CLI may depend on it. It must not depend on any other FireCraft crate or on an interface
//! library.
