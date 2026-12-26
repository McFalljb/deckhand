//! What every domain of the core stands on: the engine, the model with a slot for each domain's state, and the views. **It names no
//! domain.** A core is given all of them once, at its start (`model::Domains`): the program's in `deckhand-core`, and a domain's own
//! tests with only that one and those that it uses (`engine::testing::Cast`).
//!
//! `clippy.toml` beside this package's manifest bans files, sockets, programs, threads, clocks, the environment and hash maps, as in
//! every package of the core.
// (tests may read their fixtures; the build without them is checked all the same)
#![cfg_attr(test, allow(clippy::disallowed_macros, clippy::disallowed_methods, clippy::disallowed_types))]

#[cfg(panic = "abort")]
compile_error!("the engine catches panics, so it can't be built with panic = \"abort\" (the profile `release-cli` is the CLI's)");

#[cfg(all(feature = "testing", not(test), not(debug_assertions)))]
compile_error!("`testing` is a world made up for tests, and never in a program that is released. An optimized simulator: --profile sim");

pub mod engine;
pub mod limits;
pub mod model;
pub mod views;
