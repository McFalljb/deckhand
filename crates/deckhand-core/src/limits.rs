//! How much the domains here keep, and for how long they wait, and the engine's limits again. (A domain with a package of its own has a
//! `limits.rs` there.)

pub use deckhand_engine::limits::*;

deckhand_engine::limits! {
    /// Agents that work at once for one that no agent started for a result, those included that their own start, if they may.
    CHILDREN_MAX: usize = 16, Workers Refuse;

    /// Questions that one agent leaves for its user where it is in its conversation, and all whose answer it hasn't been shown, wherever it
    /// asked them.
    ITEMS_MAX: usize = 20, Wire Refuse;
    /// The others of an agent: withdrawn, answered and told, or asked elsewhere in the tree of its conversation and not answered.
    ITEMS_KEPT_MAX: usize = 50, Wire DropOldest;
    /// The name that an agent gives such a question, in bytes.
    ITEM_NAME_BYTES_MAX: usize = 32, Wire Refuse;
    /// The question itself, and the label of an option.
    ITEM_LINE_BYTES_MAX: usize = 120, Wire Refuse;
    /// What is said about an option, and what the agent does until there is an answer.
    ITEM_ABOUT_BYTES_MAX: usize = 400, Wire Refuse;
    /// What the user has to know to answer it.
    ITEM_CONTEXT_BYTES_MAX: usize = 8 << 10, Wire Refuse;
    /// What the user writes to such a question, or to a row of an agent's panel.
    ANSWER_BYTES_MAX: usize = 4 << 10, Wire Refuse;
    /// Panels of one agent.
    PANELS_MAX: usize = 16, Wire Refuse;
    /// Rows in all of them together. The rest is left out, and a last one says how many that are.
    PANEL_ROWS_MAX: usize = 200, Wire Replace;
}
