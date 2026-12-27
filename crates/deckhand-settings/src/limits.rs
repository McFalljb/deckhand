//! How much the user can set, and the engine's limits again.

pub use deckhand_engine::limits::*;

deckhand_engine::limits! {
    /// Rules for closing that the user has for the agents of a single harness.
    CLOSE_RULES_MAX: usize = 32, Wire Refuse;
    /// Tokens that the user has copied. Each one is good until its core ends.
    CONTROL_TOKENS_MAX: usize = 32, Wire Refuse;
}
