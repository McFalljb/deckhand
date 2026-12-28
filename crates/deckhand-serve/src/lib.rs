//! The core as a program (docs/plans/rust-core-rewrite.md §3.5): real I/O, lifecycle, the network edge.

#[cfg(panic = "abort")]
compile_error!("deckhand-serve catches panics, so it can't be built with panic = \"abort\" (the profile `release-cli` is the CLI's)");

pub mod command;
pub mod edge;
pub mod handover;
pub mod holder;
pub mod import_v1;
pub mod io;
pub mod launch;
pub mod link;
pub mod login_agent;
pub mod machines;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod serve;
pub mod versions;
