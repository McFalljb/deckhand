package core

import "core:strings"
import "core:time"

// Shared Safety Dial, master switches, and emergency pause controls (#191 item 6 / #192 Step 4).
//
// Stored in State.settings so they replicate automatically to the window and paired web clients
// (state_wire.odin) and persist in workspace.json (persist.odin) with backward-compatible
// defaults (.Balanced for all dials, false for master switches and pauses).
//
// Agent access (D16) no longer reads the dials as authority: delegation.odin reads them once, an
// explicit Strict becoming "agents only propose here"; Balanced and Free grant nothing new.
//
// Security invariant:
// - set_permission_level, set_safety_dial, and set_mods_enabled are strictly .User_Here (only the
//   local user at this Mac; never agents, control, scripts, mods, hubs, or paired web browsers).
// - set_mods_paused is .User (local user and paired web/phone; never
//   agents, control, scripts, mods, or tabs).

Permission_Level :: enum u8 {
	Balanced, // default (zero value): safe, backward-compatible default
	Strict,
	Free,
}

PERMISSION_LEVEL_NAMES := [Permission_Level]string {
	.Balanced = "balanced",
	.Strict   = "strict",
	.Free     = "free",
}

PERMISSION_LEVEL_DESCRIPTIONS := [Permission_Level]string {
	.Strict   = "Default behavior: proposals and 1-click confirmations for workspace/library edits, settings, files, restarts, and deletes. Memory cap 50/day; strict undo breakers.",
	.Balanced = "Default behavior: direct memory & draft skills, auto-runs reversible library edits; 1-click confirm for settings/links, files, restarts, and deletes. Memory cap 200/day.",
	.Free     = "Default behavior: interactive Atlas auto-runs reversible library/workspace edits (recorded in the ledger for 1-click Undo) and permanent deletions (skill_purge, adoption_purge, subagent_profile_purge, service_delete) without confirmation — permanent deletions cannot be undone. Unlimited daily memory writes, direct active skills, and undo breakers off (live peer concurrency caps remain 16 per owner / 32 global).",
}

PERMISSION_TRUST_ROOT_NOTE :: "Even in Free mode, Deckhand never lets agents change permissions, add SSH machines/browsers/accounts, weaken sandbox flags, approve Lua mods, or self-update."

Set_Permission_Level :: struct {
	level: Permission_Level `cmd:"names=permission_level"`,
}

Safety_Dial :: enum u8 {
	Balanced, // default (zero value): safe, backward-compatible default
	Strict,
	Free,
}

SAFETY_DIAL_NAMES := [Safety_Dial]string {
	.Balanced = "balanced",
	.Strict   = "strict",
	.Free     = "free",
}

Safety_Area :: enum u8 {
	Mods,
	Atlas_Memory,
	Atlas_Skills,
}

SAFETY_AREA_NAMES := [Safety_Area]string {
	.Mods         = "mods",
	.Atlas_Memory = "atlas_memory",
	.Atlas_Skills = "atlas_skills",
}

Set_Safety_Dial :: struct {
	area:  Safety_Area `cmd:"names=safety_area"`,
	level: Safety_Dial `cmd:"names=safety_dial"`,
}

Set_Atlas_Learns :: struct {
	on: bool,
}

Set_Mods_Enabled :: struct {
	on: bool,
}

Set_Mods_Paused :: struct {
	paused: bool,
}

Set_Prompt_Recall :: struct {
	on:      bool,
	confirm: string `cmd:"omit,red=token"`,
}

Memory_Project_Link :: struct {
	a, b: string, // canonical project paths, a < b
}

Set_Project_Memory_Link :: struct {
	project_id, target_project_id: u64,
	linked:  bool,
	confirm: string `cmd:"omit,red=token"`,
}

permission_level :: proc() -> Permission_Level {
	return state.settings.permission_level
}

safety_dial_for_permission_level :: proc(level: Permission_Level) -> Safety_Dial {
	switch level {
	case .Balanced: return .Balanced
	case .Strict:   return .Strict
	case .Free:     return .Free
	}
	return .Balanced
}

safety_dials_mixed :: proc(st: ^Settings) -> bool {
	want := safety_dial_for_permission_level(st.permission_level)
	return st.dial_mods != want || st.dial_atlas_memory != want || st.dial_atlas_skills != want
}

// Count of configurable caller/class confirmation modes differing from the active
// permission_level's defaults.
confirm_overrides_count :: proc(st: ^Settings) -> int {
	n := 0
	for caller in ([]Caller_Kind{.Script, .Control, .Panel}) {
		for class in Command_Class {
			if st.confirm[caller][class] != confirm_default_for(st.permission_level, caller, class) {
				n += 1
			}
		}
	}
	return n
}

permission_level_from_dials :: proc(mods, mem, skills: Safety_Dial) -> Permission_Level {
	if mods == .Free && mem == .Free && skills == .Free do return .Free
	if mods == .Strict || mem == .Strict || skills == .Strict do return .Strict
	return .Balanced
}

// Confirmation default for (level, caller, class). Non-control callers default to .Ask;
// .Control follows the permission_level matrix:
//   Strict:   Library_Write=.Ask,  Settings_Write=.Ask,  Fs_Write=.Ask,  Session_Restart=.Ask,  Delete=.Ask
//   Balanced: Library_Write=.Auto, Settings_Write=.Ask,  Fs_Write=.Ask,  Session_Restart=.Ask,  Delete=.Ask
//   Free:     Library_Write=.Auto, Settings_Write=.Auto, Fs_Write=.Auto, Session_Restart=.Auto, Delete=.Auto
PERMISSION_LEVEL_CONFIRM_CLASSES :: [?]Command_Class{.Library_Write, .Settings_Write, .Fs_Write, .Session_Restart, .Delete}

confirm_default_for :: proc(level: Permission_Level, caller: Caller_Kind, class: Command_Class) -> Confirm_Mode {
	if caller != .Control do return .Ask
	switch level {
	case .Strict:
		return .Ask
	case .Balanced:
		if class == .Library_Write do return .Auto
		return .Ask
	case .Free:
		switch class {
		case .Library_Write, .Settings_Write, .Fs_Write, .Session_Restart, .Delete:
			return .Auto
		case .Tab_Close, .App_Quit, .Open_Link, .Panel_Action:
			return .Ask
		}
	}
	return .Ask
}

apply_permission_level_confirm_defaults :: proc(level: Permission_Level) -> bool {
	changed := false
	for cl in PERMISSION_LEVEL_CONFIRM_CLASSES {
		want := confirm_default_for(level, .Control, cl)
		if state.settings.confirm[.Control][cl] != want {
			state.settings.confirm[.Control][cl] = want
			changed = true
		}
	}
	return changed
}

// Undo-rate circuit breaker thresholds for mods (mod_host.odin) and delegated grants
// (delegation.odin), tied to permission_level():
//   Strict:   >= 5 changes/groups and > 30% undone
//   Balanced: >= 10 changes/groups and > 50% undone
//   Free:     off (never trips)
undo_breaker_thresholds :: proc() -> (min_count: int, max_ratio: f64, enabled: bool) {
	switch permission_level() {
	case .Strict:   return 5, 0.30, true
	case .Balanced: return 10, 0.50, true
	case .Free:     return 0, 0, false
	}
	return 10, 0.50, true
}

safety_dial_of :: proc(area: Safety_Area) -> Safety_Dial {
	switch area {
	case .Mods:         return state.settings.dial_mods
	case .Atlas_Memory: return state.settings.dial_atlas_memory
	case .Atlas_Skills: return state.settings.dial_atlas_skills
	}
	return .Balanced
}

agent_memory_enabled :: proc() -> bool {
	return state.settings.atlas_learns
}

mods_active :: proc() -> bool {
	return state.settings.mods_enabled && !state.settings.mods_paused
}

apply_set_permission_level :: proc(c: Set_Permission_Level) -> (Result, bool) {
	dial: Safety_Dial
	switch c.level {
	case .Balanced: dial = .Balanced
	case .Strict:   dial = .Strict
	case .Free:     dial = .Free
	case:           return fail("unknown permission level"), false
	}
	confirm_differs := false
	for cl in PERMISSION_LEVEL_CONFIRM_CLASSES {
		if state.settings.confirm[.Control][cl] != confirm_default_for(c.level, .Control, cl) {
			confirm_differs = true
			break
		}
	}
	if state.settings.permission_level == c.level &&
		state.settings.dial_mods == dial &&
		state.settings.dial_atlas_memory == dial &&
		state.settings.dial_atlas_skills == dial &&
		!confirm_differs {
		return {ok = true}, false
	}
	prev := state.settings.permission_level
	state.settings.permission_level = c.level
	state.settings.dial_mods = dial
	state.settings.dial_atlas_memory = dial
	state.settings.dial_atlas_skills = dial
	_ = apply_permission_level_confirm_defaults(c.level)
	if prev == .Free && c.level != .Free {
		mod_host_enforce_agent_cap()
	}
	return {ok = true}, true
}

apply_set_safety_dial :: proc(c: Set_Safety_Dial) -> (Result, bool) {
	changed := false
	switch c.area {
	case .Mods:
		if state.settings.dial_mods != c.level {
			state.settings.dial_mods = c.level
			changed = true
		}
	case .Atlas_Memory:
		if state.settings.dial_atlas_memory != c.level {
			state.settings.dial_atlas_memory = c.level
			changed = true
		}
	case .Atlas_Skills:
		if state.settings.dial_atlas_skills != c.level {
			state.settings.dial_atlas_skills = c.level
			changed = true
		}
	case:
		return fail("unknown safety dial area"), false
	}
	prev := state.settings.permission_level
	next := permission_level_from_dials(state.settings.dial_mods, state.settings.dial_atlas_memory, state.settings.dial_atlas_skills)
	if state.settings.permission_level != next {
		state.settings.permission_level = next
		_ = apply_permission_level_confirm_defaults(next)
		changed = true
	}
	if prev == .Free && next != .Free {
		mod_host_enforce_agent_cap()
	}
	return {ok = true}, changed
}

apply_set_mods_enabled :: proc(c: Set_Mods_Enabled) -> (Result, bool) {
	if state.settings.mods_enabled == c.on do return {ok = true}, false
	state.settings.mods_enabled = c.on
	if !c.on {
		mod_host_pause_all()
	} else if !state.settings.mods_paused {
		mod_host_resume()
	}
	return {ok = true}, true
}

apply_set_mods_paused :: proc(c: Set_Mods_Paused, caller: Caller) -> (Result, bool) {
	if !c.paused && caller.kind != .Internal && (caller_from_hub(caller) || caller_from_web(caller)) {
		return fail("only the local user can resume mods"), false
	}
	if c.paused {
		if state.settings.mods_paused do return {ok = true}, false
		state.settings.mods_paused = true
		ui_control_plane_input_moved({.Atlas_Mods}) // Atlas's mod list
		mod_host_pause_all()
		return {ok = true}, true
	}
	was_paused := state.settings.mods_paused
	cb_tripped := mod_check_circuit_breaker(apply_pause = false).tripped
	if !was_paused && !cb_tripped do return {ok = true}, false
	state.settings.mods_paused = false
	now_unix := time.now()._nsec / 1_000_000_000
	latest := ledger_latest_change_ts()
	state.settings.mods_resumed_ts = max(state.settings.mods_resumed_ts, max(now_unix, latest + 1))
	if state.settings.mods_enabled {
		mod_host_resume()
	}
	return {ok = true}, true
}

apply_set_prompt_recall :: proc(c: Set_Prompt_Recall) -> (Result, bool) {
	if state.settings.prompt_recall_enabled == c.on do return {ok = true}, false
	state.settings.prompt_recall_enabled = c.on
	return {ok = true}, true
}

// Shared with Project Settings. Worktrees of the same root are already in scope.
memory_link_root :: proc(p: ^Project) -> string {
	if p == nil || p.id == 0 || p.machine != 0 || p.group != .Projects || p.missing || p.cwd == "" do return ""
	return scope_canonical_project(p.cwd)
}

memory_link_peer :: proc(link: Memory_Project_Link, own: string) -> string {
	if link.a == own do return link.b
	if link.b == own do return link.a
	return ""
}

// Sole writer, including workspace restore: store each edge once in lexicographic order.
memory_set_link :: proc(left, right: string, linked: bool) -> bool {
	a, b := left, right
	if a == "" || b == "" || a == b do return false
	if a > b do a, b = b, a
	links := &state.settings.memory_project_links
	i := 0
	for i < len(links^) {
		x := links^[i]
		if x.a == a && x.b == b {
			if linked do return false
			delete(x.a)
			delete(x.b)
			ordered_remove(links, i)
			return true
		}
		if x.a > a || (x.a == a && x.b > b) do break
		i += 1
	}
	if !linked do return false
	assert(a < b)
	append(links, Memory_Project_Link{})
	copy(links^[i + 1:], links^[i:len(links^) - 1])
	links^[i] = {strings.clone(a), strings.clone(b)}
	return true
}

apply_set_project_memory_link :: proc(c: Set_Project_Memory_Link) -> (Result, bool) {
	a := memory_link_root(find_project(c.project_id))
	b := memory_link_root(find_project(c.target_project_id))
	if a == "" || b == "" || a == b do return fail("choose two distinct local projects"), false
	if !memory_set_link(a, b, c.linked) do return {ok = true}, false
	memory_query_cache_clear(invalidate_auth = true)
	settings_gen += 1
	ui_control_plane_input_moved()
	return {ok = true}, true // persist_on_event marks the workspace dirty
}
