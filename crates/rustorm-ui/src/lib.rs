//! rustorm-ui: the state and logic the rustorm desktop interfaces share,
//! with no toolkit types, so the egui `rustorm-gui` and the gpui
//! `rustorm-gpui` run the same code and differ only in drawing.
//!
//! - [`app`]: the state of the whole window, which both front ends draw.
//! - [`rows`]: the host table's rows, sorting and filters.
//! - [`ops`]: every write, each a sequence of `rustorm_core` operations.
//! - [`highlight`]: the editor's highlighting palette.
//! - [`completion`]: keyword completion on a buffer and a cursor.
//! - [`auto`]: the automatic resolution plan with its background logins.
//! - [`diff`]: the side-by-side line diff of a Combine conflict.
//! - [`bench`]: the benchmark script and its clocks.
//! - [`conflicts`], [`combine`], [`cleanup`]: the state of the Conflicts,
//!   Combine and Cleanup dialogs. Each turns a click into the [`ops::Op`]
//!   to run; the front end runs it and hands the result back.

pub mod app;
pub mod auto;
pub mod bench;
pub mod cleanup;
pub mod combine;
pub mod completion;
pub mod conflicts;
pub mod diff;
pub mod highlight;
pub mod ops;
pub mod rows;
