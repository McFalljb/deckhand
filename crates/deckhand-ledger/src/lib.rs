//! What was changed for the user, by whom, and how it goes back: a domain of the core, in a package of its own so that its tests build
//! without the others. `clippy.toml` beside this package's manifest bans files, sockets, programs, threads, clocks, the environment and
//! hash maps.
// (tests may read their fixtures; the build without them is checked all the same)
#![cfg_attr(test, allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::disallowed_types))]

#[cfg(test)]
mod engine;
mod ledger;
mod limits;

#[cfg(not(test))]
use deckhand_engine::engine;
#[cfg(test)]
use deckhand_engine::engine::testing::probe;
use deckhand_engine::{model, views};
use deckhand_policy as policy;
pub use ledger::*;
