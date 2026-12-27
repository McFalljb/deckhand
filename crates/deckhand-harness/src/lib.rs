//! What every coding agent has in common, how it is started and what is typed for it: a domain of the core, in a package of its own so
//! that its tests build without the others. `clippy.toml` beside this package's manifest bans files, sockets, programs, threads, clocks,
//! the environment and hash maps.
// (tests may read their fixtures; the build without them is checked all the same)
#![cfg_attr(test, allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::disallowed_types))]

mod harness;
mod limits;

use deckhand_activity as activity;
use deckhand_engine::{engine, model, views};
use deckhand_launch as launch;
use deckhand_ledger as ledger;
use deckhand_policy as policy;
#[cfg(test)]
use deckhand_settings as settings;
use deckhand_terminal as terminal;
use deckhand_workspace as workspace;
pub use harness::*;
