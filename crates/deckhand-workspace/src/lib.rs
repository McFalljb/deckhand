//! Projects, their files and folders, and git: a domain of the core, in a package of its own so that its tests build without the others.
//! `clippy.toml` beside this package's manifest bans files, sockets, programs, threads, clocks, the environment and hash maps.
// (tests may read their fixtures; the build without them is checked all the same)
#![cfg_attr(test, allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::disallowed_types))]

mod limits;
mod workspace;

#[allow(unused_imports, reason = "the same paths as in every package of the core")]
use deckhand_engine::{engine, model, views};
use deckhand_launch as launch;
use deckhand_policy as policy;
use deckhand_settings as settings;
#[cfg(test)]
use deckhand_terminal as terminal;
pub use workspace::*;
