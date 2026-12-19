package core

import "core:strings"

// A Claude tab record's harness (Claude_Tab, Claude_Record, the commands that start one): which
// agent CLI the tab runs, and the rules and words that differ between them. Every lookup reads
// HARNESS_SPECS (harness_adapters.odin) through claude_kind_harness: a new Harness value must
// be placed in HARNESS_SPECS before it builds (#160). .Pi is never a Claude tab's
// (claude_harness_check) and is read as Claude Code, as claude_kind_harness reads it.

// Claude Code's: the places only Claude Code has (its transcripts, plugin, update bar, /model).
harness_is_claude :: proc(h: Harness) -> bool {return claude_kind_harness(h) == .Claude}

// The short name a tab, a row and a message use: "Claude", "Codex".
harness_short :: proc(h: Harness) -> string {
	return HARNESS_SPECS[claude_kind_harness(h)].short_name
}

// The harness's full name: "Claude Code", "Codex".
harness_title :: proc(h: Harness) -> string {
	return HARNESS_SPECS[claude_kind_harness(h)].title
}

// The harness's command, as settings keys, the wire and messages name it: "claude", "codex".
harness_word :: proc(h: Harness) -> string {
	return HARNESS_SPECS[claude_kind_harness(h)].id
}

// Why these flags cannot go to a Claude tab of h ("" = they can): its harness's own rule.
harness_tab_args_check :: proc(h: Harness, args: []string) -> string {
	return HARNESS_SPECS[claude_kind_harness(h)].args_check(args)
}

// Whether id is a conversation id of h's (it goes into argv to resume).
harness_tab_id_ok :: proc(h: Harness, id: string) -> bool {
	return HARNESS_SPECS[claude_kind_harness(h)].id_ok(id)
}

// args with the user's defaults for h as the settings are now (temp; never saved).
harness_tab_defaults :: proc(h: Harness, args: []string, choice: Project_Harness, user: bool) -> []string {
	if !user do return harness_with_defaults(h, args, choice, user = false)
	kh := claude_kind_harness(h)
	if fn := HARNESS_SPECS[kh].with_user_defaults; fn != nil do return fn(args, choice)
	return harness_with_defaults(kh, args, choice)
}

// Whether h is installed, as new tabs would find it.
harness_tab_installed :: proc(h: Harness) -> bool {
	_, found := harness_installed(claude_kind_harness(h))
	return found
}

// A command that would start h while it is not installed: refused, with how to install it.
harness_tab_missing :: proc(h: Harness, caller: Caller) -> (r: Result, missing: bool) {
	kh := claude_kind_harness(h)
	if caller.kind == .UI ? harness_installed_now(kh) : harness_tab_installed(kh) do return {}, false
	msg := HARNESS_SPECS[kh].missing_text
	if caller.kind == .UI do window_toast(msg, err = true)
	return fail(msg), true
}

// A menu or palette label, with the note while h is not installed (temp).
harness_tab_label :: proc(h: Harness, label: string) -> string {
	kh := claude_kind_harness(h)
	if harness_tab_installed(kh) do return label
	return strings.concatenate({label, HARNESS_SPECS[kh].missing_note}, context.temp_allocator)
}

// Why Deckhand may not type text into h's prompt ("" = it may): its own rule.
harness_tab_command_text :: proc(h: Harness, text: string) -> string {
	spec := HARNESS_SPECS[claude_kind_harness(h)]
	if spec.command_text != nil do return spec.command_text(text)
	return spec.no_typing_text
}

// What the terminal says when h is not installed (the tab's note and the dead-tab bar).
harness_tab_missing_text :: proc(h: Harness) -> string {
	return HARNESS_SPECS[claude_kind_harness(h)].missing_text
}

// Why text waits for h's tab (claude_wait_of), in h's words.
harness_tab_wait_why :: proc(h: Harness, w: Claude_Wait) -> string {
	spec := HARNESS_SPECS[claude_kind_harness(h)]
	if spec.no_typing_text != "" do return spec.no_typing_text
	return spec.wait_why[w]
}

// The dead-tab bar's hint when h is still not installed after a Restart.
harness_tab_missing_hint :: proc(h: Harness) -> string {
	return HARNESS_SPECS[claude_kind_harness(h)].missing_hint
}

// A tab's or record's harness in the replies' JSON (claude_tab_json, the history): `,"harness":"codex"`
// for Codex, nothing for Claude Code (the wire as before the field).
claude_harness_json :: proc(b: ^strings.Builder, h: Harness) {
	if s := HARNESS_SPECS[claude_kind_harness(h)].wire_harness_json; s != "" {
		strings.write_string(b, s)
	}
}

// The harnesses whose tabs have accounts (claude_accounts.odin), in the snapshot's and the saved
// settings' order.
CLAUDE_ACCOUNT_HARNESSES :: [2]Harness{.Claude, .Codex}

// What one of h's accounts is: "Claude Code config folder", "Codex home".
claude_account_noun :: proc(h: Harness) -> string {
	return HARNESS_SPECS[claude_kind_harness(h)].account_noun
}
claude_account_what :: proc(h: Harness) -> string {return strings.concatenate({"a ", claude_account_noun(h)}, context.temp_allocator)}

// A row's title before its first prompt: "Untitled Claude session", "Untitled Codex session".
harness_untitled :: proc(h: Harness) -> string {
	return HARNESS_SPECS[claude_kind_harness(h)].untitled
}

// Whether h is installed, looked up again first when the cached answer is no.
harness_tab_installed_now :: proc(h: Harness) -> bool {
	return harness_installed_now(claude_kind_harness(h))
}
