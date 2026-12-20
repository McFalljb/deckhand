// Deckhand's commands as the Home agent sees them (unit-tested in test/unit.test.ts). The desk_run
// tool's description is generated from this list. Deckhand does not list its commands yet: the
// extension asks with `list_commands` (a proposed control command, same shape as Cmd) and falls
// back to COMMANDS, which mirrors Deckhand docs/PROTOCOL.md §3 for the `control` caller.

export interface Cmd {
	type: string;
	args?: string; // fields, `?` = optional, e.g. "tab_id, confirm?"
	does: string;
	confirm_class?: string; // asks for confirmation (class from PROTOCOL.md §3)
	long_running?: boolean; // returns `pending`, then a `finished` event
}

/** The pane commands' note: Atlas (and the user) may change a session's panes; pi and Claude tabs may not (Deckhand refuses them). */
const PANES_ONLY = " (you and the user only: pi and Claude tabs cannot change panes)";

/** PROTOCOL.md §3, the commands a `control` caller may send (not the user-only, bridge-only or test-only ones). */
export const COMMANDS: Cmd[] = [
	{ type: "get_state", does: "the state snapshot (use desk_state)" },
	{ type: "add_project", args: "cwd", does: "add (or find) a project and select it; created_id = project id" },
	{ type: "select_project", args: "project_id", does: "select a project and list its sessions" },
	{ type: "rename_project", args: "project_id, name", does: 'rename a project ("" = path label)' },
	{ type: "open_session", args: "project_id, pi_session_id", does: "resume a pi session (focuses it if open); created_id = open session id" },
	{ type: "new_chat", args: "project_id", does: "start a new pi session; created_id = open session id" },
	{ type: "focus_session", args: "session", does: "show an open session" },
	{ type: "new_shell_tab", args: "session, pane?", does: "open a shell tab in an open session (in its pane `pane`, default the focused one); created_id = tab id" },
	{ type: "close_tab", args: "tab_id", does: "close a shell tab (a pi tab cannot be closed)", confirm_class: "tab_close" },
	{ type: "focus_tab", args: "tab_id", does: "focus a tab (its pane gets the keyboard) and make its session current" },
	{ type: "split_pane", args: "pane?, direction, tab_id?, focus?", does: `split a pane (default: the current session's focused one) "right", "down", "left" or "up"; tab_id: move that tab of the session into the new pane (not a pane's only tab), else a new shell opens there; focus false: the keyboard stays; created_id = the new pane id; at most 8 panes${PANES_ONLY}` },
	{ type: "close_pane", args: "pane", does: `unsplit: the pane goes and its tabs join the neighbouring pane (nothing closes)${PANES_ONLY}` },
	{ type: "focus_pane", args: "pane? | direction", does: `focus a pane (its tab gets the keyboard, its session current), or the current session's pane "left", "right", "up", "down", "next" or "prev" of the focused one${PANES_ONLY}` },
	{ type: "move_tab", args: "tab_id, pane, index?", does: `move a tab into another pane of its session at strip position index (default the end), or reorder it in its pane; a pane left empty closes${PANES_ONLY}` },
	{ type: "set_split", args: "split, ratio", does: `a divider's place: the share (0.05-0.95) of a split's first side; split = a split id from the session's layout (full: true)${PANES_ONLY}` },
	{ type: "equalize_panes", args: "session?", does: `even every divider of a session (default the current one)${PANES_ONLY}` },
	{ type: "copy_selection", args: "tab_id", does: "copy a tab's terminal selection" },
	{ type: "send_text", args: "tab_id, text", does: "paste text into a terminal (raw keystrokes into a pi tab; use desk_prompt for pi)" },
	{ type: "set_focus", args: "widget", does: 'focus a widget ("" = terminal; rename_project)' },
	{ type: "set_layout", args: "left_width?, right_width?, right_open?", does: "column widths (160-800 px) and the right column" },
	{ type: "set_panel", args: "panel, open", does: "open or close a panel in the right column" },
	{ type: "set_panel_collapsed", args: "panel, collapsed", does: "fold a panel's section" },
	{ type: "cancel_confirmation", args: "token", does: "drop a pending confirmation" },
	{ type: "rescan", does: "rescan projects and sessions", long_running: true },
	{ type: "quit", does: "quit Deckhand", confirm_class: "app_quit" },
	{ type: "pi_prompt", args: "tab_id, text", does: "send a prompt to a pi tab (use desk_prompt)", long_running: true },
	{ type: "pi_wait_idle", args: "tab_id, timeout_ms?", does: "wait until a pi tab is idle (use desk_wait)", long_running: true },
	{ type: "pi_reload", args: "tab_id", does: "reload a pi tab once it is idle", confirm_class: "session_restart", long_running: true },
	{ type: "set_theme", args: "name", does: "graphite, warm or ghostty" },
	{ type: "set_reduce_motion", args: "on", does: "no fades or pulsing dots" },
	{ type: "new_app_tab", args: "session?, name? | argv? | command?, cwd?, title?", does: "open an app tab (a program drawing into the tab, e.g. a game engine) in an open session: name = an app its .deckhand/apps.json declares (app_declared), or argv / a command line; created_id = tab id; then use app_call, app_screenshot, app_input, app_events" },
	{ type: "app_restart", args: "tab_id", does: "restart an app tab's program (the same argv; a hung one is killed first)" },
	{ type: "app_close", args: "tab_id, comments?", does: "close an app tab (the app gets tab.quit, then SIGTERM)", confirm_class: "tab_close" },
	{ type: "app_declared", args: "session?", does: "the apps a session's .deckhand/apps.json declares: data {session, apps [{name, argv, cwd?}]}" },
	{ type: "app_inspect", args: "tab_id, on", does: "show the app's boxes (its entities, panels…) over an app tab for the user (the tab's Inspect button)" },
	// Workspace & library management (.User_Control — local non-job Atlas + UI; confirmed per permission level)
	{ type: "set_project_memory_link", args: "project_id, target_project_id, linked, confirm?", does: "link or unlink two local projects for mutual transcript and Loaded memory access", confirm_class: "settings_write" },
	{ type: "memory_curate", args: "op, id, version, to?, confirm?", does: "curate a typed memory entry (lock, unlock, archive, forget, move)", confirm_class: "library_write" },
	{ type: "memory_forget_block", args: "project_id?, scope?, lo, width, confirm?", does: "invalidate a timeline summary block and its ancestors", confirm_class: "library_write" },
	{ type: "set_memory_fts_retention", args: "days, confirm?", does: "set transcript FTS5 search retention in days (0 = unlimited)", confirm_class: "settings_write" },
	{ type: "set_prompt_recall", args: "on, confirm?", does: "turn prompt-time no-model memory/skill recall on or off", confirm_class: "settings_write" },
	{ type: "rejection_restore", args: "id, confirm?", does: "remove a rejected proposal pattern by id so it can be suggested again", confirm_class: "library_write" },
	{ type: "ledger_undo", args: "change_id?, id?, since_ts?, confirm?", does: "restore a tracked file from its validated ledger backup snapshot", confirm_class: "library_write" },
	{ type: "skill_graduate", args: "name, expected_version?, pinned?, why?, confirm?", does: "promote a draft or stale shared skill to active", confirm_class: "library_write" },
	{ type: "skill_remove", args: "kind, name?, source_path?, expected_version?, cleanup_symlinks?, confirm?", does: "reversibly remove a Deckhand or writable native skill into adoption-backups", confirm_class: "library_write" },
	{ type: "skill_verify", args: "name, project_root?, run_checks?, confirm_digest?, confirm?", does: "verify a shared skill (lint and optional repo check run)", confirm_class: "library_write" },
	{ type: "adoption_restore", args: "id, remove_deckhand_copy?, force_overwrite?, confirm?", does: "restore an adoption backup to its original source path", confirm_class: "library_write" },
	{ type: "skill_purge", args: "name, expected_version?, confirm?", does: "permanently delete an archived Deckhand skill", confirm_class: "delete" },
	{ type: "adoption_purge", args: "id, confirm?", does: "permanently delete an adoption backup", confirm_class: "delete" },
	{ type: "subagent_profile_create", args: "slug, template?, scope?, project_cwd?, description?, mode?, model?, thinking?, tools?, skills?, mcp_servers?, harnesses?, body?, confirm?", does: "create a custom Deckhand subagent profile", confirm_class: "library_write" },
	{ type: "subagent_profile_set", args: "role, scope?, project_cwd?, text?, reset?, expected_hash?, expected_path?, description?, mode?, model?, thinking?, fallback_models?, cross_provider?, tools?, exclude_tools?, skills?, mcp_servers?, harnesses?, projects?, async?, timeout_ms?, confirm?", does: "update or reset a Deckhand subagent profile", confirm_class: "library_write" },
	{ type: "subagent_profile_clone", args: "source_role, target_slug, scope?, project_cwd?, source_scope?, source_project_cwd?, confirm?", does: "clone a subagent profile to a new custom slug", confirm_class: "library_write" },
	{ type: "subagent_profile_archive", args: "role, scope?, project_cwd?, expected_hash?, archived, confirm?", does: "archive or unarchive a custom subagent profile", confirm_class: "library_write" },
	{ type: "subagent_profile_delete", args: "role, scope?, project_cwd?, expected_hash?, confirm?", does: "reversibly remove a custom subagent profile or reset a built-in role", confirm_class: "library_write" },
	{ type: "subagent_profile_purge", args: "role, scope?, project_cwd?, confirm?", does: "permanently delete an archived custom subagent profile", confirm_class: "delete" },
	{ type: "subagent_adopt", args: "source_path, slug?, archive_native?, scope?, project_cwd?, confirm?", does: "adopt a discovered native subagent into Deckhand", confirm_class: "library_write" },
	{ type: "subagents_adopt_all", args: "archive_native?, scope?, project_cwd?, confirm?", does: "bulk adopt discovered native subagents into Deckhand", confirm_class: "library_write" },
	{ type: "catalog_set_activation", args: "project_id?, tool_id, mode, confirm?", does: "set a tool's global or project activation (inherit/on/off)", confirm_class: "library_write" },
	{ type: "catalog_set_activations", args: "changes, confirm?", does: "batch-update tool activations through the ledger", confirm_class: "library_write" },
	{ type: "catalog_set_policy", args: "project_id?, managed_only, confirm?", does: "set managed-only tool assignment policy (inherit/on/off)", confirm_class: "settings_write" },
	{ type: "setup_template_save", args: "id?, name, harness, model?, selections?, created_from?, sync?, confirm?", does: "create or edit a setup template", confirm_class: "library_write" },
	{ type: "setup_template_apply", args: "template_id, project_id, mode?, preview?, confirm?", does: "link and apply a setup template to a project (preview is read-only)", confirm_class: "fs_write" },
	{ type: "setup_template_sync", args: "template_id, preview?, confirm?", does: "sync a setup template's current revision to live-linked projects", confirm_class: "fs_write" },
	{ type: "setup_template_unlink", args: "project_id, confirm?", does: "detach a project from its setup template", confirm_class: "library_write" },
	{ type: "prompt_create", args: "harness, scope, project_id?, name, from?, confirm?", does: "create a pi prompt or Claude command", confirm_class: "library_write" },
	{ type: "instruction_plan", args: "project_id?, harness?, apply?, confirm?", does: "inspect effective instructions per harness, or write managed plan files with apply: true", confirm_class: "fs_write" },
	{ type: "dry_dock_create", args: "name?, resources?, recipe_id?, open?, confirm?", does: "create a Dry Dock folder with mounted resources", confirm_class: "fs_write" },
	{ type: "dry_dock_add_resource", args: "dock_id, alias, method, source_path, branch?, confirm?", does: "add a resource to an existing Dry Dock", confirm_class: "fs_write" },
	{ type: "dry_dock_remove_resource", args: "dock_id, alias, confirm?", does: "remove a resource from a Dry Dock", confirm_class: "delete" },
	{ type: "dry_dock_recipe_save", args: "id?, name, description?, resources, tool_overrides?, confirm?", does: "create or edit a Dry Dock recipe", confirm_class: "library_write" },
	{ type: "dry_dock_recipe_delete", args: "id, confirm?", does: "permanently delete a Dry Dock recipe", confirm_class: "delete" },
	{ type: "job_save", args: "path?, text, based_on?, confirm?", does: "create or update a job note", confirm_class: "library_write" },
	{ type: "job_set_enabled", args: "job, on, confirm?", does: "enable or disable a scheduled job", confirm_class: "library_write" },
	{ type: "job_owner_reassign", args: "job, owner?, project_id?, confirm?", does: "reassign which project owns a job", confirm_class: "library_write" },
	{ type: "jobs_resume", args: "job?, confirm?", does: "resume one paused job or all jobs", confirm_class: "library_write" },
	{ type: "service_save", args: "id?, toml, confirm?", does: "create or edit a local service specification", confirm_class: "fs_write" },
	{ type: "service_delete", args: "id, confirm?", does: "stop and permanently delete a local service", confirm_class: "delete" },
	{ type: "worktree_cleanup", args: "path, confirm?", does: "remove a clean merged worktree and delete its branch", confirm_class: "delete", long_running: true },
	{ type: "restart_session", args: "session?, tab_id?, confirm?", does: "restart an open session's agent process on the same conversation", confirm_class: "session_restart" },
	{ type: "pi_restart_updated", args: "confirm?", does: "restart pi tabs running an older binary, integration, or extension set", confirm_class: "session_restart" },
	{ type: "claude_restart_anyway", args: "tab_id, confirm?", does: "restart a Claude tab waiting only on stale subagents", confirm_class: "session_restart" },
	{ type: "projects_forget_missing", args: "cwds?, confirm?", does: "remove missing local projects from the Projects list (deletes nothing on disk)", confirm_class: "library_write" },
	{ type: "refresh_usage", does: "refresh coding-agent account quota and usage" },
	{ type: "refresh_shell_env", does: "re-read the login shell environment for new tabs", long_running: true },
	{ type: "set_project_harness", args: "project_id, harness, field, value?, confirm?", does: "set a project's harness account, model, thinking, or flags", confirm_class: "settings_write" },
	{ type: "set_harness_model", args: "harness, model, thinking, confirm?", does: "set a harness's default model and thinking level", confirm_class: "settings_write" },
	{ type: "set_agent_name", args: "name, confirm?", does: "set Atlas's display name", confirm_class: "settings_write" },
	{ type: "set_agent_model", args: "model, confirm?", does: "set Atlas's default model", confirm_class: "settings_write" },
	{ type: "notifications_mark_read", args: "id? | session? | all?", does: "mark notification bell entries read" },
	{ type: "notifications_clear", does: "clear all entries from the notification bell" },
	{ type: "mark_all_read", does: "mark all finished unseen tabs as read" },
	{ type: "restore_path", args: "id, confirm?", does: "restore a deleted item from the Trash by restore id", confirm_class: "fs_write" },
];

/** A `list_commands` result's commands, or undefined if it is not a usable list. */
export function parseCommands(data: unknown): Cmd[] | undefined {
	const list = (data as { commands?: unknown })?.commands;
	if (!Array.isArray(list) || !list.length) return undefined;
	const out: Cmd[] = [];
	for (const c of list) {
		if (!c || typeof c.type !== "string" || !c.type) return undefined;
		out.push({
			type: c.type,
			...(typeof c.args === "string" && c.args ? { args: c.args } : {}),
			does: typeof c.does === "string" ? c.does : "",
			...(typeof c.confirm_class === "string" && c.confirm_class ? { confirm_class: c.confirm_class } : {}),
			...(c.long_running === true ? { long_running: true } : {}),
		});
	}
	return out;
}

/** desk_run's description: what it does, then one line per command. */
export function runDescription(cmds: Cmd[]): string {
	const lines = cmds.map((c) => {
		const notes = [c.confirm_class && `confirms: ${c.confirm_class}`, c.long_running && "long-running"].filter(Boolean);
		return `- ${c.type}${c.args ? ` {${c.args}}` : ""}: ${c.does}${notes.length ? ` [${notes.join(", ")}]` : ""}`;
	});
	return [
		"Run one Deckhand command: `command` is {type, ...fields}. Targets are ids from desk_state (project_id, session = open session id, tab_id), never positions.",
		"Returns Deckhand's result. Long-running commands are waited for. A command that needs confirmation is parked in Deckhand; this tool then waits for the user to confirm or cancel it there and returns the outcome: never resend it, and never ask the user to change a confirmation setting so you can skip it.",
		"Commands:",
		...lines,
	].join("\n");
}

/** Same command type and same fields as `ours` (a target), ignoring `confirm`: e.g. an event's command vs the one we sent. */
export function sameCommand(theirs: unknown, ours: Record<string, unknown>): boolean {
	if (!theirs || typeof theirs !== "object") return false;
	const t = theirs as Record<string, unknown>;
	return Object.keys(ours).every((k) => k === "confirm" || JSON.stringify(t[k]) === JSON.stringify(ours[k]));
}

/**
 * The command Deckhand parked for our confirmation, from the snapshot: the control caller's pending
 * entry with the confirmation's `id` (needs_confirmation's). The snapshot's command is redacted (an
 * address without user:pass@, a query's values…), so only a Deckhand without ids is matched by
 * fields: the entry whose fields all equal ours (fields the model added are ignored).
 */
export function parkedFor(state: any, ours: Record<string, unknown>, id?: number): Record<string, unknown> | undefined {
	const list = Array.isArray(state?.pending_confirmations) ? state.pending_confirmations : [];
	if (typeof id === "number") return list.find((c: any) => c?.caller === "control" && c.command && c.id === id)?.command;
	return list.find((c: any) => c?.caller === "control" && c.command && sameCommand(ours, c.command))?.command;
}

/**
 * Whether a `command` event is the user's confirmed run of the parked command (not another try that
 * needs confirmation): by the event's `confirmation` (the id), else (a Deckhand without ids) by fields.
 */
export function confirmedBy(ev: any, parked: Record<string, unknown>, id?: number): boolean {
	if (ev?.caller !== "ui" || ev.result?.error === "needs_confirmation") return false;
	if (typeof id === "number") return ev.confirmation === id;
	return sameCommand(ev.command, parked);
}
