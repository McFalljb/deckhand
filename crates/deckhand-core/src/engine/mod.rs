//! The engine is a package of its own, `deckhand-engine`. Here is what its tests' world has once all domains are there.

pub use deckhand_engine::engine::*;

#[cfg(test)]
mod proofs;
#[cfg(any(test, feature = "sim"))]
pub mod stand_in;
#[cfg(any(test, feature = "sim"))]
pub mod testing;
