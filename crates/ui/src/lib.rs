//! # firecraft-ui (layer L5)
//!
//! The egui interface: design tokens, components, screens and the application shell. Every
//! action it can trigger is a variant of one action enumeration, mapped to a command or marked
//! interface-only (ARC-034).
//!
//! May depend on layers L0 to L4 and is the only library crate allowed to depend on an interface
//! library such as `egui` (ARC-011). It must not depend on an adapter, and it must not call
//! clients, the store or adapters directly: it goes through engine commands (ARC-030).
