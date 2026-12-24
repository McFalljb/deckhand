//! The client against the core's real engine, over a real socket (`examples/deckhand-bridge`), and against what no core ever
//! does (`odd`).
//!
//! It needs the stand-in's program: `cargo build -p deckhand-sim`.

mod calls;
mod events;
mod losses;
mod odd;
mod orders;
mod rig;
mod speed;
