package core

import "core:strings"

// A Claude tab record's harness (Claude_Tab, Claude_Record, the commands that start one): which
// agent CLI the tab runs, and the rules and words that differ between them. Every choice between
// harnesses is a switch over Harness here or at its call site, never a two-way `harness_is_codex ?
// codex : claude`: a new Harness value does not build until each switch places it (#160). .Pi is
// never a Claude tab's (claude_harness_check) and is read as Claude Code, as claude_kind_harness
// reads it.

// Claude Code's: the places only Claude Code has (its transcripts, plugin, update bar, /model).
harness_is_claude :: proc(h: Harness) -> bool {return claude_kind_harness(h) == .Claude}

// The short name a tab, a row and a message use: "Claude", "Codex".
harness_short :: proc(h: Harness) -> string {
	switch h {
	case .Codex:       return "Codex"
	case .Agy:         return "Antigravity"
	case .Copilot:     return "Copilot"
	case .Claude, .Pi:
	}
	return "Claude"
}

// The harness's full name: "Claude Code", "Codex".
harness_title :: proc(h: Harness) -> string {
	switch h {
	case .Codex:       return "Codex"
	case .Agy:         return "Antigravity"
	case .Copilot:     return "Copilot"
	case .Claude, .Pi:
	}
	return "Claude Code"
}

// The harness's command, as settings keys, the wire and messages name it: "claude", "codex".
harness_word :: proc(h: Harness) -> string {
	switch h {
	case .Codex:       return "codex"
	case .Agy:         return "agy"
	case .Copilot:     return "copilot"
	case .Claude, .Pi:
	}
	return "claude"
}

// Why these flags cannot go to a Claude tab of h ("" = they can): its harness's own rule.
harness_tab_args_check :: proc(h: Harness, args: []string) -> string {
	switch h {
	case .Codex:       return codex_args_check(args)
	case .Agy:         return agy_args_check(args)
	case .Copilot:     return copilot_args_check(args)
	case .Claude, .Pi:
	}
	return claude_args_check(args)
}

// Whether id is a conversation id of h's (it goes into argv to resume).
harness_tab_id_ok :: proc(h: Harness, id: string) -> bool {
	switch h {
	case .Codex:       return codex_id_ok(id)
	case .Agy:         return agy_id_ok(id)
	case .Copilot:     return copilot_id_ok(id)
	case .Claude, .Pi:
	}
	return claude_id_ok(id)
}

// args with the user's defaults for h as the settings are now (temp; never saved).
harness_tab_defaults :: proc(h: Harness, args: []string, choice: Project_Harness, user: bool) -> []string {
	if !user do return harness_with_defaults(h, args, choice, user = false)
	switch h {
	case .Codex:       return codex_with_defaults(args, choice)
	case .Agy, .Copilot: return harness_with_defaults(h, args, choice)
	case .Claude, .Pi:
	}
	return claude_with_defaults(args, choice)
}

// Whether h is installed, as new tabs would find it.
harness_tab_installed :: proc(h: Harness) -> bool {
	switch h {
	case .Codex:       return codex_installed()
	case .Agy:         return agy_installed()
	case .Copilot:     return copilot_installed()
	case .Claude, .Pi:
	}
	return claude_installed()
}

// A command that would start h while it is not installed: refused, with how to install it.
harness_tab_missing :: proc(h: Harness, caller: Caller) -> (r: Result, missing: bool) {
	switch h {
	case .Codex:       return codex_missing(caller)
	case .Agy:         return agy_missing(caller)
	case .Copilot:     return copilot_missing(caller)
	case .Claude, .Pi:
	}
	return claude_missing(caller)
}

// A menu or palette label, with the note while h is not installed (temp).
harness_tab_label :: proc(h: Harness, label: string) -> string {
	switch h {
	case .Codex:       return codex_label(label)
	case .Agy:         return agy_label(label)
	case .Copilot:     return copilot_label(label)
	case .Claude, .Pi:
	}
	return claude_label(label)
}

// Why Deckhand may not type text into h's prompt ("" = it may): its own rule.
harness_tab_command_text :: proc(h: Harness, text: string) -> string {
	switch h {
	case .Codex:       return codex_command_text(text)
	case .Agy:         return AGY_NO_TYPING
	case .Copilot:     return copilot_command_text(text)
	case .Claude, .Pi:
	}
	return claude_command_text(text)
}

// What the terminal says when h is not installed (the tab's note and the dead-tab bar).
harness_tab_missing_text :: proc(h: Harness) -> string {
	switch h {
	case .Codex:       return CODEX_MISSING
	case .Agy:         return AGY_MISSING
	case .Copilot:     return COPILOT_MISSING
	case .Claude, .Pi:
	}
	return CLAUDE_MISSING
}

// Why text waits for h's tab (claude_wait_of), in h's words.
harness_tab_wait_why :: proc(h: Harness, w: Claude_Wait) -> string {
	switch h {
	case .Codex:       return CODEX_WAIT_WHY[w]
	case .Agy:         return AGY_NO_TYPING
	case .Copilot:     return COPILOT_WAIT_WHY[w]
	case .Claude, .Pi:
	}
	return CLAUDE_WAIT_WHY[w]
}

// The dead-tab bar's hint when h is still not installed after a Restart.
harness_tab_missing_hint :: proc(h: Harness) -> string {
	switch h {
	case .Codex:       return CODEX_MISSING_HINT
	case .Agy:         return AGY_MISSING_HINT
	case .Copilot:     return COPILOT_MISSING_HINT
	case .Claude, .Pi:
	}
	return CLAUDE_MISSING_HINT
}

// A tab's or record's harness in the replies' JSON (claude_tab_json, the history): `,"harness":"codex"`
// for Codex, nothing for Claude Code (the wire as before the field).
claude_harness_json :: proc(b: ^strings.Builder, h: Harness) {
	switch h {
	case .Codex:       strings.write_string(b, `,"harness":"codex"`)
	case .Agy:         strings.write_string(b, `,"harness":"agy"`)
	case .Copilot:     strings.write_string(b, `,"harness":"copilot"`)
	case .Claude, .Pi:
	}
}

// The harnesses whose tabs have accounts (claude_accounts.odin), in the snapshot's and the saved
// settings' order.
CLAUDE_ACCOUNT_HARNESSES :: [2]Harness{.Claude, .Codex}

// What one of h's accounts is: "Claude Code config folder", "Codex home".
claude_account_noun :: proc(h: Harness) -> string {
	switch h {
	case .Codex:       return "Codex home"
	case .Agy:         return "Antigravity profile"
	case .Copilot:     return "Copilot home"
	case .Claude, .Pi:
	}
	return "Claude Code config folder"
}
claude_account_what :: proc(h: Harness) -> string {return strings.concatenate({"a ", claude_account_noun(h)}, context.temp_allocator)}

// A row's title before its first prompt: "Untitled Claude session", "Untitled Codex session".
harness_untitled :: proc(h: Harness) -> string {
	switch h {
	case .Codex:       return "Untitled Codex session"
	case .Agy:         return "Untitled Antigravity session"
	case .Copilot:     return "Untitled Copilot session"
	case .Claude, .Pi:
	}
	return "Untitled Claude session"
}

// Whether h is installed, looked up again first when the cached answer is no.
harness_tab_installed_now :: proc(h: Harness) -> bool {
	switch h {
	case .Codex:       return codex_installed_now()
	case .Agy:         return agy_installed_now()
	case .Copilot:     return copilot_installed_now()
	case .Claude, .Pi:
	}
	return claude_installed_now()
}
