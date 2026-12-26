//! The names that say in a program's environment who it is and where it runs. No other program may inherit them: the core takes
//! them from what it starts, and the window from what the login shell says.

/// Where a program that Deckhand started reaches it, and as whom.
pub const SOCKET: &str = "DECKHAND_SOCKET";
pub const TOKEN: &str = "DECKHAND_TOKEN";

/// What a running Claude Code tells the programs that it starts: which session they are in, and how to reach it.
pub const CLAUDES: [&str; 11] = [
    "CLAUDECODE",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_PID",
    "CLAUDE_CODE_SSE_PORT",
    "CLAUDE_CODE_BRIDGE_SESSION_ID",
    "CLAUDE_CODE_REMOTE_SESSION_ID",
    "CLAUDE_JOB_DIR",
    "CLAUDE_CODE_SESSION_*",
    "CLAUDE_CODE_MESSAGING_*",
];
/// What Deckhand sets for its own, and an earlier one did. **Exactly these:** the user can have a `DECKHAND_…` of their own.
pub const OURS: [&str; 28] = [
    SOCKET,
    TOKEN,
    "DECKHAND_CONTROL_TOKEN",
    "DECKHAND_SHOTS_DIR",
    "DECKHAND_CLAUDE_TOKEN",
    "DECKHAND_CLAUDE_TAB",
    "DECKHAND_CLAUDE_ACCOUNT",
    "DECKHAND_CLAUDE_READONLY",
    "DECKHAND_CLI",
    "DECKHAND_CODEX_ACCOUNT",
    "DECKHAND_COPILOT_SESSION",
    "DECKHAND_STATUSLINE_USER",
    "DECKHAND_STATUSLINE_DEPTH",
    "DECKHAND_APP",
    "DECKHAND_NOTES_DIR",
    "DECKHAND_EXPECT_CWD",
    "DECKHAND_EXPECT_DEV_INO",
    "DECKHAND_JOB",
    "DECKHAND_RUN",
    "DECKHAND_RUN_DIR",
    "DECKHAND_SCHEDULED_AT",
    "DECKHAND_STEPS_DIR",
    "DECKHAND_PREV",
    "DECKHAND_NO_TOOLS",
    "DECKHAND_AGY_MANAGED_ONLY",
    "DECKHAND_GUI_LAUNCH",
    "PI_KIT_READONLY",
    "PI_KIT_NOTES_DIR",
];

pub fn is_claudes(name: &str) -> bool {
    is_in(&CLAUDES, name)
}
pub fn is_ours(name: &str) -> bool {
    is_in(&OURS, name)
}
/// Whether a list has this name. One that ends in `*` stands for all that begin so.
pub fn is_in(names: &[&str], name: &str) -> bool {
    names.iter().any(|it| it.strip_suffix('*').map_or(*it == name, |begins| name.starts_with(begins)))
}
