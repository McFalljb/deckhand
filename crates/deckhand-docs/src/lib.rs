//! Open documents, saving, and what is kept of a text that isn't saved: a domain of the core, in a package of its own so that its tests build
//! without the others.
//! `clippy.toml` beside this package's manifest bans files, sockets, programs, threads, clocks, the environment and hash maps.
// (tests may read their fixtures; the build without them is checked all the same)
#![cfg_attr(test, allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::disallowed_types))]

mod docs;
mod limits;

#[allow(unused_imports, reason = "the same paths as in every package of the core")]
use deckhand_engine::{engine, model, views};
#[cfg(test)]
use deckhand_launch as launch;
#[cfg(test)]
use deckhand_policy as policy;
#[cfg(test)]
use deckhand_settings as settings;
#[cfg(test)]
use deckhand_terminal as terminal;
use deckhand_workspace as workspace;
pub use docs::*;
