package core

// The settings registry: every setting Deckhand's own Settings show, in one table (SETTINGS), and
// which section each settings file and row of settings_file_rows belongs to (SETTINGS_FILE_GROUPS).
// One name per setting: the palette's and the menu bar's actions take their labels from here
// (actions.odin's settings_labels_init), so the page, the palette, the menu, the gear and the
// guide say the same words.
//
// A setting runs what it ran before: its `action` (the window's actions.odin), whose command is
// `command` (command_table.odin), so caller_may decides exactly as for that action. Nothing here
// adds a command or authority. Whether only the user at this Mac may change it ("Only you, at this
// Mac") is the command's `who` (.User_Here), read from the command table: setting_this_mac_only.
//
// Deckhand writes only its own settings: pi's, Claude Code's and Codex's config are files that
// Settings opens (or makes on the user's click: settings_create), never edits.

import "core:fmt"
import "core:path/filepath"
import "core:slice"
import "core:strings"

Setting_Group :: enum u8 {
	Workspace,
	Harnesses,
	Atlas_Auto,
	Connectivity,
}

SETTING_GROUP_NAMES := [Setting_Group]string {
	.Workspace    = "Workspace & App",
	.Harnesses    = "Coding Harnesses & Authoring",
	.Atlas_Auto   = "Atlas, Autonomy & Automation",
	.Connectivity = "Connectivity",
}

Setting_Section :: enum u8 {
	// Workspace & App
	Appearance,
	Sessions,
	Notifications,
	// Coding Harnesses & Authoring
	Agents,
	Instructions,
	Subagents,
	Skills,
	// Atlas, Autonomy & Automation
	Atlas,
	Policies,
	Jobs,
	Mods,
	// Connectivity & Project
	Machines,
	Project, // This project · <name>: the files of the session on screen's project
}

SETTING_SECTION_GROUP := [Setting_Section]Setting_Group {
	.Appearance    = .Workspace,
	.Sessions      = .Workspace,
	.Notifications = .Workspace,
	.Agents        = .Harnesses,
	.Instructions  = .Harnesses,
	.Subagents     = .Harnesses,
	.Skills        = .Harnesses,
	.Atlas         = .Atlas_Auto,
	.Policies      = .Atlas_Auto,
	.Jobs          = .Atlas_Auto,
	.Mods          = .Atlas_Auto,
	.Machines      = .Connectivity,
	.Project       = .Connectivity,
}

SETTING_SECTION_NAMES := [Setting_Section]string {
	.Appearance    = "General & Appearance",
	.Sessions      = "Sessions, Folders & Safety",
	.Notifications = "Notifications",
	.Agents        = "Harnesses & Accounts",
	.Instructions  = "Instructions",
	.Subagents     = "Subagents",
	.Skills        = "Skills",
	.Atlas         = "Atlas & Learning",
	.Policies      = "Policies & Guardrails",
	.Jobs          = "Automation & Jobs",
	.Mods          = "Extensions & Mods",
	.Machines      = "Machines & Web Access",
	.Project       = "This project",
}

// More words a search finds a section by: its former names (Harnesses & Accounts was Coding agents).
SETTING_SECTION_KEYWORDS := #partial [Setting_Section]string {
	.Agents = "coding agents",
}

// What a setting's control is.
Setting_Kind :: enum u8 {
	Switch, // on and off
	Choice, // one of a few (choices)
	Stepper, // − value +
	Grid, // the notifications grid (Bell, macOS, Sound per kind)
	Button, // a button that runs its action (Change…, Add…, Copy)
	Status, // a coding agent's state, with the checklist's Install…/Update… (the setup sheet)
	List, // rows that come and go (machines, accounts, subfolders), each with its own buttons
}

// When a change takes effect.
Setting_Applies :: enum u8 {
	Now,
	Next_Start, // the pi tabs started from now on
	Next_Launch, // Deckhand's next launch
}

SETTING_APPLIES_BADGES := [Setting_Applies]string {
	.Now         = "",
	.Next_Start  = "Next start",
	.Next_Launch = "Next launch",
}

// The badge of a setting only the user at this Mac may change (setting_this_mac_only).
SETTING_THIS_MAC_BADGE :: "Only you, at this Mac"

// One choice of a Choice setting: its action's label is "<label>: <name>" ("Appearance: System").
Setting_Choice :: struct {
	action, name: string,
}

Setting :: struct {
	id:       string,
	section:  Setting_Section,
	card:     string, // the card it sits in on the page ("" = the section's own)
	label:    string, // its one name; "…" when its button opens something (the page drops it)
	hint:     string, // a line under it ("" = none; a live one is the window's)
	keywords: string, // more words the search matches
	kind:     Setting_Kind,
	action:   string, // the action whose label this is (actions.odin; "" = none in the palette)
	choices:  []Setting_Choice, // a Choice's actions, in order
	also:     []string, // other actions its control runs (their own labels: ⌘+, the grid's cells)
	command:  string, // the command its control sends (command_table.odin's type)
	applies:  Setting_Applies,
	row:      string, // the Settings rows it stands for (settings_file_rows' path; a prefix ends in ':')
	atlas:    bool, // "Atlas" in its label is the agent's name (agent_name)
	read_only: bool, // a List that only shows what is there: no command, no action, no buttons
	ext:      string, // a pi extension of Deckhand's integration (set_pi_extension's name)
}

SETTINGS := [?]Setting {
	// ---- General & Appearance (this window, at once + Deckhand card) ----
	{id = "appearance", section = .Appearance, label = "Appearance", hint = "System follows macOS", keywords = "light dark system mode", kind = .Choice, choices = {{"appearance_system", "System"}, {"appearance_light", "Light"}, {"appearance_dark", "Dark"}}, command = "set_appearance"},
	{id = "look", section = .Appearance, label = "Look", hint = "Terminals follow the look", keywords = "theme graphite warm ghostty colour color", kind = .Choice, choices = {{"look_graphite", "Graphite"}, {"look_warm", "Warm"}, {"look_ghostty", "Ghostty"}}, command = "set_theme"},
	{id = "text_size", section = .Appearance, label = "Text size", hint = "Sidebar, tabs, menus and panels", keywords = "font small medium default large chrome", kind = .Choice, choices = {{"text_small", "Small"}, {"text_medium", "Medium"}, {"text_default", "Default"}, {"text_large", "Large"}}, command = "set_text_size"},
	{id = "term_text", section = .Appearance, label = "Terminal and editor text", hint = "Also ⌘+, ⌘− and ⌘0", keywords = "font size zoom points pt bigger smaller actual", kind = .Stepper, also = {"text_smaller", "text_bigger", "text_reset"}, command = "set_terminal_text_size"},
	{id = "reduce_motion", section = .Appearance, label = "Reduce motion", keywords = "animation fade slide", kind = .Switch, action = "reduce_motion", command = "set_reduce_motion"},
	{id = "dim_panes", section = .Appearance, label = "Dim inactive panes", hint = "Split panes without the keyboard dim slightly", keywords = "split focus", kind = .Switch, action = "dim_panes", command = "set_dim_panes"},
	{id = "update_checks", section = .Appearance, card = "Deckhand", label = "Check for updates automatically", hint = "About once a day", keywords = "update version release deckhand", kind = .Switch, action = "update_checks", also = {"check_updates"}, command = "set_update_check"},
	{id = "setup", section = .Appearance, card = "Deckhand", label = "Set up Deckhand…", hint = "Coding agents, main folder, chats", keywords = "first run setup deckhand", kind = .Button, action = "setup", command = "setup_sheet"},
	{id = "shortcuts", section = .Appearance, card = "Deckhand", label = "Keyboard shortcuts", keywords = "keys shortcuts deckhand", kind = .Button, action = "shortcuts", command = "set_focus"},
	{id = "control_token", section = .Appearance, card = "Deckhand", label = "Copy a control token", hint = "For deckhand --ctl scripts", keywords = "token ctl script control deckhand", kind = .Button, action = "copy_control_token", command = "copy_control_token"},
	// ---- Sessions, Folders & Safety ----
	{id = "keep_sessions", section = .Sessions, card = "Running", label = "Keep sessions running when Deckhand quits", hint = "The session holder keeps them; reopening Deckhand takes them back", keywords = "quit quitting holder keep update", kind = .Switch, action = "keep_sessions", command = "set_keep_sessions"},
	{id = "separate_core", section = .Sessions, card = "Running", label = "Run sessions in a background core", hint = "Applies once Deckhand Core has stopped", keywords = "background core separate process", kind = .Switch, action = "separate_core", command = "set_separate_core", applies = .Next_Launch},
	{id = "tidy_projects", section = .Sessions, card = "Running", label = "Tidy project list", hint = "Hide temp and missing folders, nest subfolders", keywords = "projects tidy hidden temp nest", kind = .Switch, action = "tidy_projects", command = "set_tidy_projects"},
	{id = "main_folder", section = .Sessions, card = "Folders", label = "Main folder…", hint = "sessions/, jobs/, memory/, atlas/ and chats/ live here", keywords = "home folder notes vault folders", kind = .Button, action = "home_dir", command = "set_home_dir", row = FOLDER_MAIN_ROW},
	{id = "subfolders", section = .Sessions, card = "Folders", label = "Subfolders", hint = "Each one default or yours", keywords = "sessions jobs memory atlas chats folder custom reset folders", kind = .List, also = {"folder_change"}, command = "set_folder", row = "deckhand:folder:"},
	{id = "chats_dir", section = .Sessions, card = "Folders", label = "Chats folder…", keywords = "chats folder directory folders", kind = .Button, action = "chats_dir", also = {"chats_dir_default"}, command = "set_folder"},
	{id = "confirm_policy", section = .Sessions, card = "Safety prompts", label = "Caller confirmation rules", hint = "When Script, Control, and Panel callers ask before destructive actions", keywords = "safety confirm policy script control panel ask trusted auto delete restart", kind = .Button, command = "set_confirm_policy"},
	{id = "confirm_close", section = .Sessions, card = "Safety prompts", label = "Close tab confirmation", hint = "When closing a running tab asks first, per tab kind", keywords = "safety close confirm tab pi shell claude editor auto always never", kind = .Button, command = "set_close_confirm"},
	{id = "rescan", section = .Sessions, card = "Fix-ups", label = "Rescan sessions", hint = "Look for projects and sessions again", keywords = "refresh stale", kind = .Button, action = "rescan", command = "rescan"},
	{id = "refresh_shell_env", section = .Sessions, card = "Fix-ups", label = "Refresh shell environment", hint = "Your login shell's PATH and variables, for new tabs", keywords = "env path login shell stale", kind = .Button, action = "refresh_shell_env", command = "refresh_shell_env"},
	{id = "reload_all_pi", section = .Sessions, card = "Fix-ups", label = "Reload all pi tabs", hint = "pi reads its settings again", keywords = "reload pi stale", kind = .Button, action = "reload_all_pi", command = "pi_reload_all"},
	{id = "restart_all_claude", section = .Sessions, card = "Fix-ups", label = "Restart all Claude tabs", hint = "Each resumes its conversation", keywords = "restart claude stale", kind = .Button, action = "restart_all_claude", command = "claude_restart_changed"},
	// ---- Notifications ----
	{id = "notify_grid", section = .Notifications, label = "Notify me about", hint = "Bell, macOS notification and sound for each kind", keywords = "bell macos notification sound needs you waiting finished errors jobs tink alert", kind = .Grid, also = {"bell_waiting", "bell_os_waiting", "bell_sound_waiting", "bell_finished", "bell_os_finished", "bell_sound_finished", "bell_errors", "bell_os_errors", "bell_sound_errors", "bell_jobs", "bell_os_jobs", "bell_sound_jobs"}, command = "set_notifications"},
	{id = "bell_dock", section = .Notifications, label = "Badge the Dock icon", hint = "Sessions that need you, on every machine", keywords = "dock badge count", kind = .Switch, action = "bell_dock", command = "set_notifications"},
	{id = "agent_notify", section = .Notifications, label = "Atlas's notifications", hint = "macOS notifications from Atlas while Deckhand is in the background", keywords = "agent notifications", kind = .Switch, action = "agent_notify", command = "set_notify", atlas = true},
	// ---- Harnesses & Accounts: canonical 5-harness order (pi, Claude Code, Codex, Antigravity, Copilot) ----
	{id = "pi_status", section = .Agents, card = "pi", label = "pi", hint = "Its version, Deckhand's integration and the recommended packages", keywords = "install update version recommended packages pi-subagents rpiv-todo checklist", kind = .Status, command = "setup_sheet", row = HARNESS_SETTINGS_ROW},
	{id = "pi_ext_guardrails", section = .Agents, card = "pi", label = "Guardrails", hint = "Ask/block rules, secret redaction · pi tabs, not jobs", keywords = "extension redact secrets rules block ask", kind = .Switch, command = "set_pi_extension", applies = .Next_Start, row = PI_EXT_ROW + "guardrails", ext = "guardrails"},
	{id = "pi_ext_shell", section = .Agents, card = "pi", label = "Background shells", hint = "Deckhand's shell extension: background shells, monitors, timers", keywords = "extension shell monitor timer bash_bg", kind = .Switch, command = "set_pi_extension", applies = .Next_Start, row = PI_EXT_ROW + "shell", ext = "shell"},
	{id = "pi_ext_notes", section = .Agents, card = "pi", label = "Session-note reminder", hint = "Deckhand's notes extension: a reminder before pi compacts", keywords = "extension notes compact", kind = .Switch, command = "set_pi_extension", applies = .Next_Start, row = PI_EXT_ROW + "notes", ext = "notes"},
	{id = "pi_ext_agents", section = .Agents, card = "pi", label = "Bundled subagents", hint = "worker, reviewer, researcher and simplifier subagents with workflow skills and prompts", keywords = "extension subagents worker reviewer researcher simplifier delegate review simplify research", kind = .Switch, command = "set_pi_extension", applies = .Next_Start, row = PI_EXT_ROW + "agents", ext = "agents"},
	{id = "pi_ext_model_rules", section = .Agents, card = "pi", label = "GPT model rules", hint = "Short GPT-specific rules when a pi tab runs an OpenAI GPT model", keywords = "extension model rules gpt openai", kind = .Switch, command = "set_pi_extension", applies = .Next_Start, row = PI_EXT_ROW + "model-rules", ext = "model-rules"},
	{id = "pi_ext_memory", section = .Agents, card = "pi", label = "Shared Atlas memory", hint = "memory_* tools on USER.md, MEMORY.md and daily notes; injects a startup snapshot into Atlas and scheduled jobs", keywords = "extension memory atlas user daily notes remember forget", kind = .Switch, command = "set_pi_extension", applies = .Next_Start, row = PI_EXT_ROW + "memory", ext = "memory"},
	{id = "pi_ext_action_items", section = .Agents, card = "pi", label = "Action items", hint = "Non-blocking questions and choices the agent leaves for you in the right sidebar (action_item tool)", keywords = "extension action items questions choices sidebar", kind = .Switch, command = "set_pi_extension", applies = .Next_Start, row = PI_EXT_ROW + "action-items", ext = "action-items"},
	{id = "pi_default_flags", section = .Agents, card = "pi", label = "Default flags…", hint = "Before a session's own flags, in the pi sessions you start", keywords = "flags default model provider thinking command line arguments", kind = .Button, action = "pi_default_flags", command = "set_harness_flags"},
	{id = "claude_status", section = .Agents, card = "Claude Code", label = "Claude Code", hint = "Its version and Deckhand's plugin", keywords = "claude install update version plugin checklist", kind = .Status, command = "setup_sheet", row = HARNESS_SETTINGS_ROW},
	{id = "claude_accounts", section = .Agents, card = "Claude Code", label = "Add Claude account…", hint = "Another Claude Code config folder (CLAUDE_CONFIG_DIR)", keywords = "accounts config folder default rename remove scan", kind = .List, action = "claude_account_add", command = "add_claude_account", row = "deckhand:claude-account"},
	{id = "claude_plugins", section = .Agents, card = "Claude Code", label = "Plugins", hint = "enabledPlugins in settings.json. Turn one on or off with /plugin in Claude Code; running tabs then offer Restart", keywords = "plugins marketplace enabledPlugins extensions", kind = .List, row = CLAUDE_PLUGIN_ROW, read_only = true},
	{id = "claude_mcp", section = .Agents, card = "Claude Code", label = "MCP servers (user)", hint = "Names and transports only. Add or remove them with `claude mcp`", keywords = "mcp servers tools user scope", kind = .List, row = CLAUDE_MCP_ROW, read_only = true},
	{id = "claude_skip_permissions", section = .Agents, card = "Claude Code", label = "Skip permissions in new tabs", hint = "Claude acts without asking. Tabs you start only, never an agent's.", keywords = "claude dangerously flags default permissions", kind = .Switch, action = "claude_skip_permissions", command = "set_claude_default_flags", row = CLAUDE_FLAGS_ROW},
	{id = "claude_usage_statusline", section = .Agents, card = "Claude Code", label = "Show Claude usage (wraps your status line)", hint = "Plan limits in the USAGE section from each tab's status line; yours still shows", keywords = "usage limits quota status line statusline 5h weekly rate", kind = .Switch, action = "claude_usage_statusline", command = "set_claude_usage", applies = .Next_Start},
	{id = "claude_usage_background", section = .Agents, card = "Claude Code", label = "Check Claude usage in the background (starts claude briefly)", hint = "While the USAGE section shows and no tab gave newer numbers; never a prompt", keywords = "usage limits quota background get_usage headless", kind = .Switch, action = "claude_usage_background", command = "set_claude_usage"},
	{id = "claude_default_flags", section = .Agents, card = "Claude Code", label = "Default flags…", hint = "Before a tab's own flags, in the tabs you start", keywords = "claude flags default model permission mode mcp config command line arguments", kind = .Button, action = "claude_default_flags", command = "set_harness_flags"},
	{id = "codex_status", section = .Agents, card = "Codex", label = "Codex", hint = "Its version", keywords = "codex openai install update version checklist", kind = .Status, command = "setup_sheet", row = HARNESS_SETTINGS_ROW},
	{id = "codex_accounts", section = .Agents, card = "Codex", label = "Add Codex account…", hint = "Another Codex home (CODEX_HOME); sign in on Codex's screen in its first tab", keywords = "accounts codex home default rename remove login sign in", kind = .List, action = "codex_account_add", command = "add_claude_account", row = "deckhand:codex-account"},
	{id = "codex_plugins", section = .Agents, card = "Codex", label = "Plugins", hint = "Installed in plugins/cache, by folder name. Install or remove them in Codex", keywords = "codex plugins marketplace extensions", kind = .List, row = CODEX_PLUGIN_ROW, read_only = true},
	{id = "codex_full_access", section = .Agents, card = "Codex", label = "Full access in new Codex tabs", hint = "Codex acts without asking, outside its sandbox. Tabs you start only, never an agent's.", keywords = "codex dangerously bypass approvals sandbox flags default permissions", kind = .Switch, action = "codex_full_access", command = "set_claude_default_flags"},
	{id = "codex_default_flags", section = .Agents, card = "Codex", label = "Default flags…", hint = "Before a tab's own flags, in the tabs you start", keywords = "codex flags default model sandbox approval search profile command line arguments", kind = .Button, action = "codex_default_flags", command = "set_harness_flags"},
	{id = "agy_status", section = .Agents, card = "Antigravity", label = "Antigravity", hint = "Its version and Install agy…", keywords = "antigravity agy install update version checklist", kind = .Status, command = "setup_sheet", row = HARNESS_SETTINGS_ROW},
	{id = "agy_accounts", section = .Agents, card = "Antigravity", label = "Add Antigravity account…", hint = "An agy profile folder (its --gemini-dir), used in place; sign in from a pi tab with /antigravity login", keywords = "antigravity agy gemini google accounts profile default rename remove scan oauth enterprise gcp", kind = .List, action = "agy_account_add", command = "add_antigravity_account", row = "deckhand:agy-account"},
	{id = "agy_default_flags", section = .Agents, card = "Antigravity", label = "Default flags…", hint = "Before a tab's own flags, in the tabs you start", keywords = "antigravity agy flags default model command line arguments", kind = .Button, action = "agy_default_flags", command = "set_harness_flags"},
	{id = "copilot_status", section = .Agents, card = "Copilot", label = "Copilot", hint = "Its version and Deckhand's plugin", keywords = "copilot github install update version plugin checklist", kind = .Status, command = "setup_sheet", row = HARNESS_SETTINGS_ROW},
	{id = "copilot_default_flags", section = .Agents, card = "Copilot", label = "Default flags…", hint = "Before a tab's own flags, in the tabs you start", keywords = "copilot flags default model effort agent sandbox command line arguments", kind = .Button, action = "copilot_default_flags", command = "set_harness_flags"},
	// ---- Atlas & Learning ----
	{id = "agent_name", section = .Atlas, card = "Identity & Models", label = "Atlas name…", hint = "Display name used in tabs, questions and notifications", keywords = "agent name rename atlas identity", kind = .Button, command = "set_agent_name"},
	{id = "atlas_model", section = .Atlas, card = "Identity & Models", label = "Atlas's model…", hint = "pi's model selector in Atlas's terminal", keywords = "agent model provider chat", kind = .Button, action = "agent_model", also = {"agent_model_pop"}, command = "agent_model_picker", row = ATLAS_MODEL_ROW, atlas = true},
	{id = "review_model", section = .Atlas, card = "Identity & Models", label = "Atlas learning model…", hint = "Consolidated model for Atlas learning & investigations (pick any pi model; empty = unset)", keywords = "atlas review model learning investigator provider", kind = .Button, action = "review_model", command = "set_review_model", atlas = true},
	{id = "investigator_model", section = .Atlas, card = "Identity & Models", label = "Investigator model…", hint = "Optional override for problem investigations (empty uses Atlas learning model)", keywords = "investigator investigate model atlas problem provider override", kind = .Button, action = "investigator_model", command = "set_investigator_model", atlas = true},
	{id = "atlas_learns", section = .Atlas, card = "Learning switches", label = "Atlas learns", hint = "Master switch for end-of-session reviews, memory suggestions and skill learning", keywords = "atlas learns learning loop master switch", kind = .Switch, command = "set_atlas_learns", atlas = true},
	{id = "review_enabled", section = .Atlas, card = "Learning switches", label = "Session reviews enabled", hint = "Run end-of-session reviews automatically while Atlas learns is on", keywords = "review enabled disabled end of session", kind = .Switch, command = "set_review_enabled"},
	{id = "prompt_recall_enabled", section = .Atlas, card = "Learning switches", label = "Only-when-relevant notes", hint = "Inject matching recall notes into prompts only when relevant", keywords = "prompt recall relevant notes memory", kind = .Switch, command = "set_prompt_recall"},
	{id = "memory_cross_project", section = .Atlas, card = "Learning switches", label = "Cross-project memory search in project tabs", hint = "Project tabs can opt in with all_projects or project_id (still scoped to their own account)", keywords = "memory cross project search transcripts sessions query all_projects", kind = .Switch, action = "memory_cross_project", command = "set_memory_cross_project"},
	{id = "atlas_auto_investigate", section = .Atlas, card = "Learning switches", label = "Auto-investigate", hint = "Off by default. At most one budgeted background investigation a day; it only proposes changes for your approval", keywords = "auto investigate investigation investigator background case daily budget propose", kind = .Switch, command = "set_atlas_auto_investigate"},
	{id = "dial_mods", section = .Atlas, card = "Safety dials", label = "Mods autonomy dial", hint = "Strict: approve every edit · Balanced: review new mods · Free: auto-apply safe updates", keywords = "safety dial mods strict balanced free autonomy", kind = .Button, command = "set_safety_dial"},
	{id = "dial_atlas_memory", section = .Atlas, card = "Safety dials", label = "Atlas Memory dial", hint = "Strict: stage all notes · Balanced: stage durable notes, auto-recall · Free: write directly", keywords = "safety dial atlas memory strict balanced free autonomy", kind = .Button, command = "set_safety_dial", atlas = true},
	{id = "dial_atlas_skills", section = .Atlas, card = "Safety dials", label = "Atlas Skills dial", hint = "Strict: user-only activation · Balanced: draft until graduated · Free: auto-activate", keywords = "safety dial atlas skills strict balanced free autonomy", kind = .Button, command = "set_safety_dial", atlas = true},
	{id = "review_daily_token_budget", section = .Atlas, card = "Budgets & retention", label = "24h review token budget", hint = "Rolling 24-hour token ceiling for end-of-session reviews (default 50,000)", keywords = "review budget daily token limit ceiling", kind = .Button, command = "set_review_budget"},
	{id = "memory_fts_retention_days", section = .Atlas, card = "Budgets & retention", label = "Transcript search retention", hint = "How many days of transcripts stay in the FTS5 index (30d, 90d, 365d, or Unlimited)", keywords = "memory fts retention days transcript history index", kind = .Button, command = "set_memory_fts_retention"},
	// ---- Automation & Jobs ----
	{id = "jobs_paused", section = .Jobs, card = "Execution", label = "Pause all jobs", hint = "Kill switch: stop scheduled jobs from starting new runs (running ones finish)", keywords = "jobs pause resume kill switch schedule", kind = .Switch, command = "jobs_pause"},
	{id = "pi_path", section = .Jobs, card = "Execution", label = "pi binary path for jobs…", hint = "Custom pi executable for scheduled job runs (empty = pi on PATH)", keywords = "pi path binary executable jobs schedule", kind = .Button, command = "set_pi_path"},
	{id = "job_limits", section = .Jobs, card = "Limits & safety stops", label = "Global job limits", hint = "Cost, timeout, turns, daily/weekly/monthly spend, concurrency and loop/stall/fail stops", keywords = "jobs limits cost timeout turns spend day week month concurrency loop stall fail", kind = .Button, command = "set_job_limits"},
	{id = "jobs", section = .Jobs, card = "Execution", label = "Show jobs", hint = "Atlas's scheduled jobs, their runs and limits", keywords = "jobs schedule limits pause cost", kind = .Button, action = "show_jobs", command = "set_left_tab"},
	// ---- Extensions & Mods ----
	{id = "mods_enabled", section = .Mods, card = "Lua mods", label = "Lua mods enabled", hint = "Run approved Lua extensions in Deckhand's sandboxed mod host", keywords = "mods lua extensions enabled", kind = .Switch, command = "set_mods_enabled"},
	{id = "mod_allow_hide_rows", section = .Mods, card = "Lua mods", label = "Mods may hide rows", hint = "Allow approved mods to hide non-urgent sidebar and file rows", keywords = "mods hide rows sidebar files", kind = .Switch, command = "set_mod_allow_hide_rows"},
	// ---- Machines & Web Access ----
	{id = "remote_machines", section = .Machines, label = "Machines over SSH", hint = "Off: no link to any machine; your list is kept", keywords = "machines remote ssh links", kind = .Switch, action = "remote_machines", command = "set_remote_machines", row = MACHINE_SSH_ROW},
	{id = "machines", section = .Machines, label = "Your machines", hint = "Connect, log in, update, rename or remove", keywords = "machine remote ssh connect log in login update install rename remove take back", kind = .List, command = "machine_connect", row = MACHINE_ROW},
	{id = "machine_add", section = .Machines, label = "Add a machine…", hint = "user@host or a name from ~/.ssh/config", keywords = "machine new ssh remote host via jump", kind = .Button, action = "machine_add", command = "machine_add", row = MACHINE_ADD_ROW},
	{id = "web_access", section = .Machines, card = "Web access", label = "Web access", hint = "Browsers you pair see and drive this machine's sessions, over plain HTTP. Asks first.", keywords = "web browser phone http remote access pair", kind = .Switch, command = "set_web_access", row = WEB_ACCESS_ROW},
	{id = "web_listen", section = .Machines, card = "Web access", label = "Listen address…", hint = WEB_PLAIN_HTTP_NOTE, keywords = "web browser address port listen tailscale http", kind = .Button, command = "set_web_listen", row = WEB_LISTEN_ROW},
	{id = "web_pair", section = .Machines, card = "Web access", label = "Pair a browser…", hint = "A one-time code to type in the browser", keywords = "web browser phone pair code", kind = .Button, command = "web_pair", row = WEB_PAIR_ROW},
	{id = "web_devices", section = .Machines, card = "Web access", label = "Paired browsers", hint = "Revoke one to sign it out", keywords = "web browser paired revoke devices", kind = .List, command = "web_revoke", row = WEB_DEVICE_ROW},
	{id = "machines_reachable", section = .Machines, label = "Allow other machines to connect to this Mac", hint = "A machine you allow acts as you here. Asks first.", keywords = "machines reachable hub inbound connect", kind = .Switch, command = "set_machines_reachable", row = MACHINE_REACH_ROW},
}

// Settings files and rows by settings_file_rows' group: their section and card. Rows of a group
// that are settings (settings_setting_row) are that section's lists (machines, accounts, folders);
// the others are its "Advanced: open the file" links.
Setting_File_Group :: struct {
	group:   string, // settings_file_rows' (a prefix ends in ':')
	section: Setting_Section,
	card:    string,
}

SETTINGS_FILE_GROUPS := [?]Setting_File_Group {
	{"pi", .Agents, "pi"},
	{"pi-ext", .Agents, "pi"},
	{"ext", .Agents, "pi"},
	{"claude", .Agents, "Claude Code"},
	{"claude:", .Agents, "Claude Code"}, // one per account once there are several
	{"claude-accounts", .Agents, "Claude Code"},
	{"claude-plugin", .Agents, "Claude Code"},
	{"claude-mcp", .Agents, "Claude Code"},
	{"agy-accounts", .Agents, "Antigravity"},
	{"codex", .Agents, "Codex"},
	{"codex:", .Agents, "Codex"}, // one per account once there are several
	{"codex-accounts", .Agents, "Codex"},
	{"codex-plugin", .Agents, "Codex"},
	{"agents", .Agents, ""},
	{"project", .Project, "pi"},
	{"claude-project", .Project, "Claude Code"},
	{"atlas", .Atlas, ""},
	{"jobs", .Jobs, "Execution"},
	{"chats", .Sessions, "Folders"},
	{"folders", .Sessions, "Folders"},
	{"machines", .Machines, ""},
}

// Files a section lists only under "all files…" (and that search finds): the rest are its common
// ones, linked at once.
@(private = "file")
SETTINGS_FILES_RARE :: [?]string{"modes.json", "SYSTEM.md", "APPEND_SYSTEM.md", "output-styles", "rules", "HEARTBEAT.md", ".claude/settings.local.json", "CLAUDE.local.md"}

setting_by_id :: proc(id: string) -> ^Setting {
	for &s in SETTINGS do if s.id == id do return &s
	return nil
}

// The setting an action belongs to: its label (choice -1), or one of its choices (choice i);
// nil when none, or when the action only runs from it (`also`).
setting_for_action :: proc(action: string) -> (s: ^Setting, choice: int) {
	for &x in SETTINGS {
		if x.action == action do return &x, -1
		for c, i in x.choices do if c.action == action do return &x, i
	}
	return nil, -1
}

// The action's label from the registry: the setting's label, or "<label>: <choice>" ("" = none).
setting_action_label :: proc(action: string, allocator := context.temp_allocator) -> string {
	s, i := setting_for_action(action)
	if s == nil do return ""
	if i < 0 do return strings.clone(s.label, allocator)
	return fmt.aprintf("%s: %s", s.label, s.choices[i].name, allocator = allocator)
}

// A setting's label as shown: Atlas's own name in place of "Atlas" (set_agent_name).
setting_label :: proc(s: ^Setting) -> string {
	if !s.atlas do return s.label
	if n := agent_name(); n != "Atlas" {
		out, _ := strings.replace_all(s.label, "Atlas", n, context.temp_allocator)
		return out
	}
	return s.label
}

// The label shown by id (setting_label; "" = no such setting).
setting_title :: proc(id: string) -> string {
	s := setting_by_id(id)
	return s != nil ? setting_label(s) : ""
}

// "Only you, at this Mac": its command is this Mac's user's only (who .User_Here: refused to
// agents, scripts and another machine's core viewing this one). Read from the command table.
setting_this_mac_only :: proc(s: ^Setting) -> bool {
	spec := command_spec(s.command)
	return spec != nil && spec.who == .User_Here
}

// Which setting a Settings row stands for (settings_file_rows' path): an exact `row`, else the
// longest prefix one (nil = none). A Harnesses & Accounts row picks its harness's Status.
setting_for_row :: proc(path: string) -> ^Setting {
	if !settings_setting_row(path) do return nil
	if strings.has_prefix(path, HARNESS_SETTINGS_ROW) {
		id := "pi_status"
		if it := harness_item(path[len(HARNESS_SETTINGS_ROW):]); it != nil {
			switch HARNESS_MANIFEST[it.row].harness {
			case .Pi:      id = "pi_status"
			case .Claude:  id = "claude_status"
			case .Codex:   id = "codex_status"
			case .Agy:     id = "agy_status"
			case .Copilot: id = "copilot_status"
			}
		}
		return setting_by_id(id)
	}
	best: ^Setting
	for &s in SETTINGS {
		if s.row == "" do continue
		if s.row == path do return &s
		if strings.has_prefix(path, s.row) && (best == nil || len(s.row) > len(best.row)) do best = &s
	}
	return best
}

// The section and card of a settings_file_rows group (ok false: none).
settings_group_section :: proc(group: string) -> (section: Setting_Section, card: string, ok: bool) {
	for g in SETTINGS_FILE_GROUPS {
		if g.group == group || (strings.has_suffix(g.group, ":") && strings.has_prefix(group, g.group)) do return g.section, g.card, true
	}
	return {}, "", false
}

// A file row a section links only under "all files…": the rare files, extensions' configs and
// folders, job notes.
settings_file_rare :: proc(r: Settings_File_Row) -> bool {
	if r.group == "ext" || r.group == "jobs" do return true
	for n in SETTINGS_FILES_RARE do if r.label == n do return true
	return false
}

// ---- search: one box over the settings and the files ----

Settings_Hit_Kind :: enum u8 {
	Setting, // a registry entry
	File, // a settings file or folder (settings_file_rows)
	Row, // a row of a setting's list (a machine, an account, a subfolder, a coding agent's item)
}

Settings_Hit :: struct {
	kind:    Settings_Hit_Kind,
	setting: ^Setting, // .Setting; .Row: the setting it belongs to (nil = none)
	row:     Settings_File_Row, // .File, .Row (temp)
	section: Setting_Section,
	card:    string,
	score:   int,
	order:   int, // where it is listed: the registry's order, then the rows'
}

// Every word of the query, case folded, in one of the fields (substrings: "dock" finds "Badge
// the Dock icon"); a file's name also by a fuzzy match, as the Files filter does. The score
// favours the label (fields[0]), then a word's start.
@(private = "file")
settings_match :: proc(words: []string, fields: []string, fuzzy_name := "") -> (score: int, ok: bool) {
	low := make([]string, len(fields), context.temp_allocator)
	for f, i in fields do low[i] = strings.to_lower(f, context.temp_allocator)
	for w in words {
		lw := strings.to_lower(w, context.temp_allocator)
		best := -1
		for f, i in low {
			at := strings.index(f, lw)
			if at < 0 do continue
			s := (i == 0 ? 40 : i == 1 ? 20 : 10) + (at == 0 || !is_word_char(f[at - 1]) ? 10 : 0)
			best = max(best, s)
		}
		if best < 0 && fuzzy_name != "" {
			if s, _, hit := fuzzy_score(w, fuzzy_name); hit do best = min(s, 9) // below any substring
		}
		if best < 0 do return 0, false
		score += best
	}
	return score, true
}

@(private = "file")
is_word_char :: proc(c: u8) -> bool {return (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') || c >= 0x80}

// Settings and files matching every word of query, best first (ties: the page's order). Labels,
// hints, keywords, cards and sections; for files their names, what they are and their paths.
// Empty query: nothing. rows: settings_file_rows() (nil: read now). deep: also every file inside
// the listed folders and the project's .pi/ (settings_scan_files), as the old tab's filter found them.
settings_search :: proc(query: string, rows: []Settings_File_Row = nil, deep := false) -> []Settings_Hit {
	out := make([dynamic]Settings_Hit, context.temp_allocator)
	words := strings.fields(query, context.temp_allocator)
	if len(words) == 0 do return out[:]
	for &s, i in SETTINGS {
		choices := make([dynamic]string, context.temp_allocator)
		for c in s.choices do append(&choices, c.name)
		names := strings.join(choices[:], " ", context.temp_allocator)
		if sc, ok := settings_match(words, {setting_label(&s), s.keywords, s.hint, names, s.card, SETTING_SECTION_NAMES[s.section], SETTING_SECTION_KEYWORDS[s.section]}); ok {
			append(&out, Settings_Hit{kind = .Setting, setting = &s, section = s.section, card = s.card, score = sc, order = i})
		}
	}
	list := rows
	if list == nil do list = settings_file_rows()
	cwd := settings_project_cwd()
	for r, i in list {
		sec, card, known := settings_group_section(r.group)
		if !known do continue
		group := settings_group_label(r.group, cwd)
		if settings_setting_row(r.path) {
			// a list's row: its own words, and its setting's
			st := setting_for_row(r.path)
			extra := st != nil ? strings.concatenate({setting_label(st), " ", st.keywords}, context.temp_allocator) : ""
			if sc, ok := settings_match(words, {r.label, r.detail, group, extra, SETTING_SECTION_KEYWORDS[sec]}); ok {
				append(&out, Settings_Hit{kind = .Row, setting = st, row = r, section = sec, card = card, score = sc, order = len(SETTINGS) + i})
			}
			continue
		}
		base := filepath.base(r.path)
		if sc, ok := settings_match(words, {r.label, base, r.detail, group, fs_display(r.path), card, SETTING_SECTION_NAMES[sec], SETTING_SECTION_KEYWORDS[sec], "file"}, base); ok {
			append(&out, Settings_Hit{kind = .File, row = r, section = sec, card = card, score = sc, order = len(SETTINGS) + i})
		}
	}
	if deep {
		listed := make(map[string]bool, context.temp_allocator)
		for r in list do listed[r.path] = true
		for f, i in settings_scan_files(list, cwd) {
			if listed[f] do continue
			// in which listed folder (its group), else the project's .pi/
			r := Settings_File_Row{group = "project", path = f, exists = true}
			for x in list do if x.kind == .Folder && strings.has_prefix(f, strings.concatenate({x.path, "/"}, context.temp_allocator)) {
				r.group = x.group
				r.label = strings.concatenate({x.label, f[len(x.path):]}, context.temp_allocator)
			}
			if r.label == "" do r.label = cwd != "" && strings.has_prefix(f, cwd) ? f[len(cwd) + 1:] : filepath.base(f)
			sec, card, _ := settings_group_section(r.group)
			base := filepath.base(f)
			if sc, ok := settings_match(words, {r.label, base, fs_display(f), card, SETTING_SECTION_NAMES[sec], SETTING_SECTION_KEYWORDS[sec], "file"}, base); ok {
				append(&out, Settings_Hit{kind = .File, row = r, section = sec, card = card, score = sc, order = len(SETTINGS) + len(list) + i})
			}
		}
	}
	slice.sort_by(out[:], proc(a, b: Settings_Hit) -> bool {
		if a.score != b.score do return a.score > b.score
		return a.order < b.order
	})
	return out[:]
}
