//! How much the domains here keep, and for how long they wait, and the engine's limits again. (A domain with a package of its own has a
//! `limits.rs` there.)

pub use deckhand_engine::limits::*;

deckhand_engine::limits! {
    /// Agents that work at once for one that no agent started for a result, those included that their own start, if they may.
    CHILDREN_MAX: usize = 16, Workers Refuse;
    /// Open peer tabs of one agent. These are separate from agents working for a result.
    PEER_TABS_MAX: usize = 16, Workers Refuse;

    /// A message or an answer, before cleaning, in bytes.
    MAIL_BYTES_MAX: usize = 16 << 10, Wire Refuse;
    /// Unread by one agent, including what waits for the user's yes.
    MAIL_UNREAD_MAX: usize = 16, Wire Refuse;
    /// Questions between agents that still expect an answer.
    MAIL_QUESTIONS_MAX: usize = 64, Wire Refuse;
    /// Finished messages, apart from answers that still have to be shown.
    MAIL_KEPT_MAX: usize = 256, Wire DropOldest;
    /// A question's lifetime in milliseconds: shortest, usual and longest.
    MAIL_LIFE: [u32; 3] = [5_000, 120_000, 600_000], Wait GiveUp;
    /// Burst and messages per second on Strict, Balanced and Free.
    MAIL_RATE: [(u64, u64); 3] = [(20, 1), (30, 1), (500, 50)], Wire Refuse;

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
    /// Comments per session. When full the oldest resolved one goes first, or the new one is refused.
    COMMENTS_MAX: usize = 20, Wire Refuse;
    /// The user's words, and the one-line name of what they picked, in UTF-8 bytes.
    COMMENT_TEXT_BYTES_MAX: usize = 2000, Wire Replace;
    COMMENT_LABEL_BYTES_MAX: usize = 600, Wire Replace;
    /// Pictures in one delivery. The text always goes, even if the picture doesn't.
    COMMENT_IMAGES_MAX: usize = 8, Wire Replace;
    COMMENT_IMAGE_BYTES_MAX: usize = 2 << 20, Wire Replace;

    /// Panels of one agent.
    PANELS_MAX: usize = 16, Wire Refuse;
    /// Rows in all of them together. The rest is left out, and a last one says how many that are.
    PANEL_ROWS_MAX: usize = 200, Wire Replace;

    /// Whole local packages, including files that no manifest mentions.
    PLUGIN_FILES_MAX: usize = 256, Wire Refuse;
    PLUGIN_BYTES_MAX: usize = 4 << 20, Wire Refuse;
    PLUGIN_DEPTH_MAX: usize = 6, Wire Refuse;
    PLUGIN_MANIFEST_MAX: usize = 64 << 10, Wire Refuse;
    PLUGIN_WORKER_MAX: usize = 256 << 10, Wire Refuse;
    PLUGIN_ACTIONS_MAX: usize = 64, Wire Refuse;
    PLUGIN_EVENTS_MAX: usize = 32, Wire Refuse;
    PLUGIN_THEMES_MAX: usize = 16, Wire Refuse;
    PLUGIN_LAYOUTS_MAX: usize = 8, Wire Refuse;
    PLUGIN_PANEL_OVERRIDES_MAX: usize = 8, Wire Refuse;
    PLUGIN_PANES_MAX: usize = 16, Wire Refuse;
    PLUGIN_LINKS_MAX: usize = 32, Wire Refuse;
    /// Per surface owner, across all sessions.
    PLUGIN_BARS_MAX: usize = 4, Wire Refuse;
    PLUGIN_BAR_BYTES_MAX: usize = 160, Wire Refuse;
    PLUGIN_STYLES_MAX: usize = 128, Wire Refuse;
    PLUGIN_ORDER_MAX: i32 = 1000, Wire Replace;
    PLUGIN_CHOICES_MAX: usize = 64, Wire Refuse;
    PLUGIN_GESTURE_MS: u32 = 30_000, Wait Refuse;
    PLUGIN_PROMPT_MS_MAX: u32 = 60_000, Wait GiveUp;
    /// Per local plugin. Store size includes keys and JSON punctuation.
    PLUGIN_KEYS_MAX: usize = 256, Wire Refuse;
    PLUGIN_VALUE_MAX: usize = 64 << 10, Wire Refuse;
    PLUGIN_STORE_MAX: usize = 256 << 10, Wire Refuse;
    PLUGIN_LOG_MAX: usize = 2 << 20, Wire DropOldest;
    PLUGIN_WORKER_MEMORY: u32 = 16 << 20, Workers GiveUp;
    PLUGIN_WORKER_STEPS: u32 = 1_000_000, Workers GiveUp;
    PLUGIN_WORKER_MS: u32 = 1000, Wait GiveUp;
    PLUGIN_STRIKES: u32 = 3, Workers GiveUp;
    PLUGIN_EXECS_MAX: usize = 4, Workers Wait;
    PLUGIN_QUEUE_MAX: usize = 64, Workers Refuse;
    PLUGIN_RESULTS_MAX: usize = 8, Wire DropOldest;
    PLUGIN_RESULT_MS: u64 = 600_000, Wait DropOldest;
    PLUGIN_EXEC_MS_MAX: u64 = 86_400_000, Wait GiveUp;
    PLUGIN_STREAM_MAX: usize = 1 << 20, Wire Replace;
    PLUGIN_ENV_NAME_MAX: usize = 128, Wire Refuse;
    PLUGIN_ENV_MAX: usize = 64, Wire Refuse;
    /// Active packages made by agents outside Free.
    AGENT_PLUGINS_MAX: usize = 128, Workers Refuse;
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
