//! The session holder (docs/plans/rust-core-rewrite.md §3.4). A library too, so that the simulator can step it.

#[cfg(panic = "abort")]
compile_error!("deckhand-holder catches panics, so it can't be built with panic = \"abort\" (the profile `release-cli` is the CLI's)");
