//! How much the domains here keep, and for how long they wait, and the engine's limits again. (A domain with a package of its own has a
//! `limits.rs` there.)

pub use deckhand_engine::limits::*;

deckhand_engine::limits! {
    /// Agents that work at once for one that no agent started for a result, those included that their own start, if they may.
    CHILDREN_MAX: usize = 16, Workers Refuse;

    /// Questions of one agent that wait, wherever in its conversation it asked them: open ones, and those whose answer it hasn't been shown.
    /// Open ones from elsewhere give way to a new one.
    ITEMS_MAX: usize = 20, Wire Refuse;
    /// Those of an agent that are over: withdrawn, or it was shown the answer.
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

    /// One line on an ACP child's stdout, newline included. Past this ends that channel with a typed error.
    ACP_LINE_BYTES_MAX: usize = 16 << 20, Wire Refuse;
    /// Partial line buffer for an ACP child's stderr (scanned only for sign-in links).
    ACP_STDERR_LINE_BYTES_MAX: usize = 64 << 10, Wire DropOldest;
    /// Open requests in each direction (`client -> server` and `server -> client` counted separately).
    ACP_PENDING_REQUESTS_MAX: usize = 64, Wire Refuse;
    /// Queued outgoing bytes waiting to be accepted by the holder for one ACP child.
    ACP_OUTBOX_BYTES_MAX: usize = 4 << 20, Wire Refuse;
    /// Unresolved tool calls tracked per ACP channel for id-only permission requests.
    ACP_TOOL_CALLS_MAX: usize = 256, Wire DropOldest;
    /// Accumulated paths kept per tool call; past this marks paths incomplete so no setting auto-allows.
    ACP_TOOL_PATHS_MAX: usize = 256, Wire Refuse;
    /// Early `available_commands_update` session buckets kept before `session/new` returns.
    ACP_EARLY_COMMANDS_MAX: usize = 16, Wire DropOldest;
    /// Chat items retained in `ViewName::Chat` for one ACP channel.
    ACP_CHAT_ITEMS_MAX: usize = 2_000, Wire DropOldest;
    /// How long after `session/cancel` the core waits before ending the process.
    ACP_CANCEL_GRACE: std::time::Duration = std::time::Duration::from_secs(10), Wait Refuse;
}
