//! The session holder's children and their screens: a domain of the core, in a package of its own so that its tests build without the
//! others.
//! `clippy.toml` beside this package's manifest bans files, sockets, programs, threads, clocks, the environment and hash maps.
// (tests may read their fixtures; the build without them is checked all the same)
#![cfg_attr(test, allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::disallowed_types))]

#[cfg(test)]
mod engine;
#[cfg(test)]
mod launch;
mod limits;
mod terminal;

#[cfg(not(test))]
use deckhand_engine::engine;
#[cfg(test)]
use deckhand_engine::engine::testing::probe;
#[allow(unused_imports, reason = "the same paths as in every package of the core")]
use deckhand_engine::{model, views};
use deckhand_settings as settings;
pub use terminal::*;
