//! Notes and chats, who may find them, and what was forgotten: a domain of the core, in a package of its own so that its tests build
//! without the others. `clippy.toml` beside this package's manifest bans files, sockets, programs, threads, clocks, the environment and
//! hash maps.
// (tests may read their fixtures; the build without them is checked all the same)
#![cfg_attr(test, allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::disallowed_types))]

#[cfg(test)]
mod engine;
mod limits;
mod memory;

#[cfg(not(test))]
use deckhand_engine::engine;
#[cfg(test)]
use deckhand_engine::engine::testing::probe;
use deckhand_engine::{model, views};
use deckhand_ledger as ledger;
use deckhand_policy as policy;
use deckhand_workspace as workspace;
pub use memory::*;
