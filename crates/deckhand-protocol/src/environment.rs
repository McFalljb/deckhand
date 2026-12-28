//! The names that say in a program's environment who it is and where it runs. No other program may inherit them: the core takes
//! them from what it starts, and the window from what the login shell says.

/// Where a program that Deckhand started reaches it, and as whom.
pub const SOCKET: &str = "DECKHAND_SOCKET";
pub const TOKEN: &str = "DECKHAND_TOKEN";

/// What a verified library export can give a program.
pub const AGY_MANAGED_ONLY: &str = "DECKHAND_AGY_MANAGED_ONLY";
pub const INSTRUCTIONS_FILE: &str = "DECKHAND_INSTRUCTIONS_FILE";
pub const PI_SKILL_DIRS: &str = "DECKHAND_PI_SKILL_DIRS";
pub const TOOLS_OFF: &str = "DECKHAND_TOOLS_OFF";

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
/// What Deckhand sets for its own. **Exactly these:** the user can have a `DECKHAND_…` of their own. (`tests/it/environment.rs` finds
/// whoever sets one that isn't here.)
pub const OURS: [&str; 18] = [
    SOCKET,
    TOKEN,
    AGY_MANAGED_ONLY,
    INSTRUCTIONS_FILE,
    PI_SKILL_DIRS,
    TOOLS_OFF,
    "DECKHAND_CLI",
    "DECKHAND_COPILOT_SESSION",
    "DECKHAND_STATUSLINE_DEPTH",
    "DECKHAND_APP",
    "DECKHAND_JOB",
    "DECKHAND_OUT",
    "DECKHAND_PREV",
    "DECKHAND_RUN",
    "DECKHAND_RUN_DIR",
    "DECKHAND_SCHEDULED_AT",
    "DECKHAND_STEPS_DIR",
    "PI_KIT_READONLY",
];

pub fn is_claudes(name: &str) -> bool {
    is_in(&CLAUDES, name)
}
/// What no program inherits: `OURS`, and a token of Deckhand's whatever it is called, for it lets in whoever has it.
pub fn is_ours(name: &str) -> bool {
    is_in(&OURS, name) || name.starts_with("DECKHAND_") && name.ends_with("TOKEN")
}
/// Whether a list has this name. One that ends in `*` stands for all that begin so.
pub fn is_in(names: &[&str], name: &str) -> bool {
    names.iter().any(|it| it.strip_suffix('*').map_or(*it == name, |begins| name.starts_with(begins)))
}
