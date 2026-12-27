//! How much the domains here keep, and for how long they wait, and the engine's limits again. (A domain with a package of its own has a
//! `limits.rs` there.)

pub use deckhand_engine::limits::*;

deckhand_engine::limits! {
    /// Agents that work at once for one that no agent started for a result, those included that their own start, if they may.
    CHILDREN_MAX: usize = 16, Workers Refuse;
}
