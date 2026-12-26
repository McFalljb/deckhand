//! Everything Deckhand knows and decides (docs/plans/rust-core-rewrite.md §3.2). One thread owns it, and
//! it reaches the system only through the traits it is given: `clippy.toml` beside this crate's manifest
//! bans files, sockets, programs, threads, clocks, the environment and hash maps.
// (tests may read their fixtures; the build without them is checked all the same)
#![cfg_attr(test, allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::disallowed_types))]

#[cfg(panic = "abort")]
compile_error!("deckhand-core catches panics, so it can't be built with panic = \"abort\" (the profile `release-cli` is the CLI's)");

#[cfg(all(feature = "sim", not(test), not(debug_assertions)))]
compile_error!("`sim` is a world made up for tests, and never in a program that is released. An optimized simulator: --profile sim");

pub mod acp;
pub mod acp_harness;
pub mod activity;
pub mod agents;
pub mod atlas;
pub mod claude;
pub mod comments;
pub mod docs;
pub mod engine;
pub mod harness;
pub mod jobs;
pub mod launch;
pub mod ledger;
pub mod library;
pub mod limits;
pub mod machines;
pub mod mail;
pub mod memory;
pub mod model;
pub mod pi;
pub mod plugins;
pub mod policy;
#[cfg(any(test, feature = "sim"))]
pub mod probe;
pub mod services;
pub mod sessions;
pub mod settings;
pub mod tabhost;
mod tables;
pub mod terminal;
pub mod toolset;
pub mod updates;
pub mod usage;
pub mod viewer;
pub mod views;
pub mod web;
pub mod workspace;

pub use tables::ALL;
