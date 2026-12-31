//! `recon`: a terminal log viewer.

// The public surface stays honest as more `_range` variants land. `pub`
// suppresses the dead-code warning outright in a lib crate, which is how five
// `Document` methods, `ActiveFilters::set_enabled` and two `FileView` methods
// reached #76 without ever surfacing on their own.
//
// The lint has a blind spot worth knowing (#166): a `pub fn` on a type that is
// itself nominally `pub` counts as reachable even when the type sits in a
// private module and nothing exports it, so two dozen `FileView` methods went
// unaudited for as long as `FileView` was `pub`. A type in a private module
// should be `pub(crate)`; the lint then sees every method on it.
#![warn(unreachable_pub)]

pub mod batch;
pub mod clipboard;
mod commands;
pub mod config;
pub mod config_path;
mod csv_fmt;
pub mod document;
pub mod editor;
pub mod emit;
pub mod files_from;
pub mod filetype;
pub mod filter;
pub mod filtersets;
#[cfg(test)]
pub(crate) mod fixtures;
mod follow;
pub mod generate;
pub mod given_type;
pub mod help;
mod hex;
pub mod keymap;
pub mod lines;
pub mod logfile;
pub mod logging;
mod mime;
pub mod panes;
mod path;
pub mod program_status;
mod project_index;
pub mod scan;
pub mod startup;
mod startup_report;
// Compiled by `build.rs`, which makes the stamp; here only for its tests.
#[cfg(test)]
mod stamp;
pub mod stdin;
mod syntax;
pub mod terminal_name;
mod toml_fmt;
// `pub` because `Startup` carries a `Demo`, and `Startup` is part of what
// `main` and the app's tests build. The tour format is a file format the
// reader can author later, as the design's out-of-scope note allows.
pub mod tours;
pub mod views;
pub mod visible;
mod widgets;

mod app;

pub use app::App;
pub use config::Config;
