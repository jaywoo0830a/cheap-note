#![cfg(target_os = "macos")]

//! The macOS platform, as a library rather than only a binary.
//!
//! Two things need this code: the application (`src/main.rs`, which also answers `--bench`,
//! `--memory-report` and `--power-report`) and the measurement adapter (`src/bin/adapter/main.rs`, which
//! `tests/long_note.py` drives). Both must draw through the same [`platform::metal`] surface and read the
//! same counters, or the numbers in a report would describe a renderer the app does not run.
//!
//! The app, benchmark and test adapter all use the native services defined here.

pub mod platform;
