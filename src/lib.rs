//! Find and clean Rust `target/` directories to free disk space.
#![warn(missing_docs)]

/// Persistent cache for directory sizes with mtime-based invalidation.
pub mod cache;
/// Command-line argument parsing.
pub mod cli;
/// Human-readable formatting for sizes and durations.
pub mod format;
/// Parallel filesystem scanning for Rust `target/` directories.
pub mod scan;
/// Custom dialoguer theme for the interactive multi-select UI.
pub mod ui;
