//! The program itself: its workers on the core's real engine, which is `deckhand-sim stand-in` behind a real socket.
//!
//!   cargo build -p deckhand-sim && cargo build -p deckhand-client --examples && cargo nextest run -p deckhand-plugin-host

mod check;
mod ends;
mod rig;
mod scripts;
mod workers;
