//! `deckhand`, as whoever types it sees it: against the core's real engine behind a real socket (`deckhand-sim stand-in`,
//! through the client's `examples/deckhand-bridge`).
//!
//! It needs both: `cargo build -p deckhand-sim && cargo build -p deckhand-client --examples`. With `DECKHAND_CLI_BIN` another
//! `deckhand` is tested than the one that was just built: the one that is shipped, which ends at a panic.

mod answers;
mod commands;
mod diagnostics;
mod ends;
mod from_v1;
mod hooks;
mod mcp;
mod rig;
mod statusline;
