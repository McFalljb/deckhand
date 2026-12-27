//! Everything Deckhand knows and decides (docs/plans/rust-core-rewrite.md §3.2). One thread owns it, and
//! it reaches the system only through the traits it is given: `clippy.toml` beside this crate's manifest
//! bans files, sockets, programs, threads, clocks, the environment and hash maps.
// (tests may read their fixtures; the build without them is checked all the same)
#![cfg_attr(test, allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::disallowed_types))]

#[cfg(all(feature = "sim", not(test), not(debug_assertions)))]
compile_error!("`sim` is a world made up for tests, and never in a program that is released. An optimized simulator: --profile sim");

pub mod acp;
pub mod acp_harness;
pub mod agents;
pub mod atlas;
pub mod claude;
pub mod comments;
pub mod engine;
pub mod jobs;
pub mod library;
pub mod limits;
pub mod machines;
pub mod mail;
pub mod pi;
pub mod plugins;
#[cfg(any(test, feature = "sim"))]
pub mod probe;
pub mod services;
pub mod sessions;
pub mod tabhost;
mod tables;
pub mod toolset;
pub mod updates;
pub mod usage;
pub mod viewer;
pub mod web;

pub use deckhand_activity as activity;
pub use deckhand_docs as docs;
#[cfg(any(test, feature = "sim"))]
use deckhand_engine::engine::testing::probe as script;
pub use deckhand_engine::{HAS_TESTING, model, views};
pub use deckhand_harness as harness;
pub use deckhand_launch as launch;
pub use deckhand_ledger as ledger;
pub use deckhand_memory as memory;
pub use deckhand_policy as policy;
pub use deckhand_settings as settings;
pub use deckhand_terminal as terminal;
pub use deckhand_workspace as workspace;
#[cfg(test)]
use harness::scripted;
pub use tables::ALL;
