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

/// Whether the world made up for tests is in here. The released program refuses to be built with it (`deckhand-serve`). The guard isn't in this
/// package: the tests of those above are measured in optimized builds, and have it then.
pub const HAS_TESTING: bool = cfg!(feature = "testing");

pub mod engine;
pub mod limits;
pub mod model;
pub mod views;
