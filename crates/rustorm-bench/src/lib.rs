//! The benchmark of rustorm-gui against rustorm-gpui: [`fixture`] writes
//! the configs, [`results`] judges and summarizes runs, and [`runner`]
//! (macOS) makes them. README.md defines every figure.

pub mod fixture;
pub mod results;
#[cfg(target_os = "macos")]
pub mod runner;
