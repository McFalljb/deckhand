//! The window's session against the core's real engine over a real socket (`orders`, with `deckhand-client`'s bridge), and against
//! a core that a test plays: what the stand-in has none of, like terminals and calls, and what no core ever does (`played`).
//!
//! It needs two programs: `cargo build -p deckhand-sim && cargo build -p deckhand-client --examples`.

#![cfg(unix)]

mod orders;
mod played;
mod rig;
mod terminals;
