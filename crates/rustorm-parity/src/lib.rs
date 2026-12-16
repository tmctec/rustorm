//! rustorm-parity holds no code of its own. Its tests (`tests/parity.rs`)
//! put the same operations through the `rustorm` command line, the Go
//! `rustorm-tui`, `rustorm-gui` and `rustorm-gpui` on identical workspaces,
//! and require each to leave the files and backups `rustorm-core` writes
//! for the same operation, and the same message.
