package core

// Single built-in harness identity and adapter specification table: merges the sidebar marks
// (HARNESSES), the capability-matrix built-in adapters (HARNESS_ADAPTERS_BUILTIN), and the
// per-harness tab/CLI metadata used by tab_harness.odin. A new built-in Harness value must be
// placed in HARNESS_SPECS before it compiles.

import "core:fmt"

// Which agent a session row runs: an icon on every row (ui_sidebar.odin), the New session
// picker (harness.odin) and agent tabs. A new harness adds one entry to HARNESS_SPECS.
Harness :: enum u8 {
	Pi,
	Claude,
	Codex, // a Codex CLI tab is a Claude tab record with harness .Codex (codex.odin)
	Agy, // Google's Antigravity CLI (agy) tab: a Claude tab record with harness .Agy (agy.odin)
	Copilot, // GitHub Copilot CLI (copilot) tab: a Claude tab record with harness .Copilot (copilot.odin)
}

// A harness's picker/label name, its logo (an Icon that draws a logos.odin mark; .None while it
// has none) and the plain glyph drawn without a logo.
Harness_Mark :: struct {
	name:  string,
	logo:  Icon,
	glyph: Icon,
}

// One built-in harness's unified specification: adapter metadata, UI marks, display names,
// wire fragment, and tab/CLI hooks.
Harness_Spec :: struct {
	using adapter:      Harness_Adapter,
	title:              string, // picker & UI name ("pi", "Claude Code", "Codex", "Antigravity", "Copilot")
	short_name:         string, // tab & message short name ("pi", "Claude", "Codex", "Antigravity", "Copilot")
	logo:               Icon,
	glyph:              Icon,
	wire_harness_json:  string, // JSON fragment on non-Claude Claude_Tab/Claude_Record (`,"harness":"codex"`, etc.)
	account_noun:       string, // "Claude Code config folder", "Codex home", "Antigravity profile", "Copilot home"
	untitled:           string, // "Untitled Claude session", etc.
	missing_text:       string, // refusal & dead-tab note when not installed
	missing_note:       string, // menu/palette suffix when not installed
	missing_hint:       string, // dead-tab hint after Restart
	no_typing_text:     string, // non-empty when Deckhand never types into this harness's tab
	wait_why:           ^[Claude_Wait]string, // wait reasons when no_typing_text == ""
	args_check:         proc(args: []string) -> string,
	id_ok:              proc(id: string) -> bool,
	with_user_defaults: proc(args: []string, choice: Project_Harness) -> []string, // nil -> harness_with_defaults
	command_text:       proc(text: string) -> string, // nil -> no_typing_text
}

HARNESS_SPECS := [Harness]Harness_Spec {
	// pi reads AGENTS.md in the cwd and its ancestors itself; Deckhand's part arrives through the
	// extension's prompt context after them.
	.Pi = {
		adapter = {
			id                = "pi",
			name              = "pi",
			builtin           = true,
			terminals         = true,
			instruction_order = []Instruction_Layer_Kind{.Native_Unmanaged, .Project, .Shared, .Harness_Addition},
			project_native    = "AGENTS.md",
			addition_file     = "pi.md",
		},
		title      = "pi",
		short_name = "pi",
		logo       = .Logo_Pi,
		glyph      = .Harness_Pi,
		args_check = pi_args_check,
	},
	// Claude Code reads CLAUDE.md files itself, not AGENTS.md: the project's AGENTS.md is Deckhand's to deliver.
	.Claude = {
		adapter = {
			id                = "claude",
			name              = "Claude Code",
			builtin           = true,
			terminals         = true,
			instruction_order = []Instruction_Layer_Kind{.Native_Unmanaged, .Shared, .Project, .Harness_Addition},
			project_native    = "",
			native_files      = []string{"CLAUDE.md", "CLAUDE.local.md", ".claude/CLAUDE.md"},
			addition_file     = "CLAUDE.md",
		},
		title              = "Claude Code",
		short_name         = "Claude",
		logo               = .Logo_Claude if LOGO_CLAUDE_ON else .None, // logos.odin: LOGO_CLAUDE_ON
		glyph              = .Harness_Claude,
		account_noun       = "Claude Code config folder",
		untitled           = "Untitled Claude session",
		missing_text       = CLAUDE_MISSING,
		missing_note       = CLAUDE_MISSING_NOTE,
		missing_hint       = CLAUDE_MISSING_HINT,
		wait_why           = &CLAUDE_WAIT_WHY,
		args_check         = claude_args_check,
		id_ok              = claude_id_ok,
		with_user_defaults = claude_with_defaults,
		command_text       = claude_command_text,
	},
	.Codex = {
		adapter = {
			id                = "codex",
			name              = "Codex",
			builtin           = true,
			terminals         = true,
			instruction_order = []Instruction_Layer_Kind{.Native_Unmanaged, .Project, .Shared, .Harness_Addition},
			project_native    = "AGENTS.md",
			native_files      = []string{"AGENTS.override.md"},
			addition_file     = "codex.md",
		},
		title              = "Codex",
		short_name         = "Codex",
		logo               = .None, // no logo of its own: a plain prompt glyph
		glyph              = .Harness_Codex,
		wire_harness_json  = `,"harness":"codex"`,
		account_noun       = "Codex home",
		untitled           = "Untitled Codex session",
		missing_text       = CODEX_MISSING,
		missing_note       = CODEX_MISSING_NOTE,
		missing_hint       = CODEX_MISSING_HINT,
		wait_why           = &CODEX_WAIT_WHY,
		args_check         = codex_args_check,
		id_ok              = codex_id_ok,
		with_user_defaults = codex_with_defaults,
		command_text       = codex_command_text,
	},
	.Agy = {
		adapter = {
			id                = "agy",
			name              = "Antigravity",
			builtin           = true,
			terminals         = true,
			global_only       = true, // uses one shared profile across projects: only library defaults apply
			instruction_order = []Instruction_Layer_Kind{.Native_Unmanaged, .Shared, .Project, .Harness_Addition},
			project_native    = "",
			native_files      = []string{"GEMINI.md"},
			addition_file     = "agy.md",
		},
		title             = "Antigravity",
		short_name        = "Antigravity",
		logo              = .None, // no logo of its own: a plain arch glyph
		glyph             = .Harness_Agy,
		wire_harness_json = `,"harness":"agy"`,
		account_noun      = "Antigravity profile",
		untitled          = "Untitled Antigravity session",
		missing_text      = AGY_MISSING,
		missing_note      = AGY_MISSING_NOTE,
		missing_hint      = AGY_MISSING_HINT,
		no_typing_text    = AGY_NO_TYPING,
		args_check        = agy_args_check,
		id_ok             = agy_id_ok,
	},
	.Copilot = {
		adapter = {
			id                = "copilot",
			name              = "GitHub Copilot",
			builtin           = true,
			terminals         = true,
			instruction_order = []Instruction_Layer_Kind{.Native_Unmanaged, .Shared, .Project, .Harness_Addition},
			project_native    = "",
			native_files      = []string{".github/copilot-instructions.md"},
			addition_file     = "copilot.md",
		},
		title             = "Copilot",
		short_name        = "Copilot",
		logo              = .None, // no logo of its own: a plain glyph
		glyph             = .Harness_Copilot,
		wire_harness_json = `,"harness":"copilot"`,
		account_noun      = "Copilot home",
		untitled          = "Untitled Copilot session",
		missing_text      = COPILOT_MISSING,
		missing_note      = COPILOT_MISSING_NOTE,
		missing_hint      = COPILOT_MISSING_HINT,
		wait_why          = &COPILOT_WAIT_WHY,
		args_check        = copilot_args_check,
		id_ok             = copilot_id_ok,
		command_text      = copilot_command_text,
	},
}

// Projections backed by HARNESS_SPECS so existing callers (sidebar, window icons, capability
// matrix) read the same single source of truth without duplicating metadata.
HARNESSES: [Harness]Harness_Mark
HARNESS_ADAPTERS_BUILTIN: [Harness]Harness_Adapter

@(init)
harness_specs_init :: proc "contextless" () {
	for spec, h in HARNESS_SPECS {
		HARNESSES[h] = {name = spec.title, logo = spec.logo, glyph = spec.glyph}
		HARNESS_ADAPTERS_BUILTIN[h] = spec.adapter
	}
}

// Canonical adapter / wire id for a built-in harness ("pi", "claude", "codex", "agy", "copilot").
harness_id :: proc(h: Harness) -> string {
	return HARNESS_SPECS[h].id
}

// Looks up a built-in Harness enum value from its canonical id.
harness_from_id :: proc(id: string) -> (Harness, bool) {
	for spec, h in HARNESS_SPECS do if spec.id == id do return h, true
	return .Pi, false
}

// The icon a harness shows: its logo, else its glyph.
harness_mark_icon :: proc(m: Harness_Mark) -> Icon {return m.logo != .None ? m.logo : m.glyph}
harness_icon :: proc(h: Harness) -> Icon {return harness_mark_icon(HARNESSES[h])}

// A session row's harness icon. A dimmed row (hidden, its folder gone) gets the plain glyph,
// drawn in the muted colour: a logo keeps its own colours and is never faded.
harness_row_icon :: proc(h: Harness, dimmed: bool) -> Icon {return dimmed ? HARNESSES[h].glyph : harness_icon(h)}

// Invariant check over HARNESS_SPECS and its derived tables (called by harness_caps_check and tests).
harness_specs_check :: proc() -> string {
	for spec, h in HARNESS_SPECS {
		if !harness_adapter_id_ok(spec.id) do return fmt.tprintf("%v: invalid id %q", h, spec.id)
		if spec.id != enum_wire_name(h) do return fmt.tprintf("%v: id %q != wire name %q", h, spec.id, enum_wire_name(h))
		if !spec.builtin do return fmt.tprintf("%v: builtin must be true", h)
		if spec.name == "" || spec.title == "" || spec.short_name == "" do return fmt.tprintf("%v: empty display name", h)
		if spec.glyph == .None do return fmt.tprintf("%v: missing glyph", h)
		if back, ok := harness_from_id(spec.id); !ok || back != h do return fmt.tprintf("%v: harness_from_id(%q) mismatch", h, spec.id)
		if HARNESSES[h].name != spec.title || HARNESSES[h].logo != spec.logo || HARNESSES[h].glyph != spec.glyph {
			return fmt.tprintf("%v: HARNESSES out of sync with HARNESS_SPECS", h)
		}
		if HARNESS_ADAPTERS_BUILTIN[h].id != spec.id || HARNESS_ADAPTERS_BUILTIN[h].name != spec.name || HARNESS_ADAPTERS_BUILTIN[h].global_only != spec.global_only {
			return fmt.tprintf("%v: HARNESS_ADAPTERS_BUILTIN out of sync with HARNESS_SPECS", h)
		}
		if spec.args_check == nil do return fmt.tprintf("%v: missing args_check", h)
		if claude_kind_harness(h) == h {
			if spec.id_ok == nil do return fmt.tprintf("%v: missing id_ok", h)
			if spec.account_noun == "" || spec.untitled == "" do return fmt.tprintf("%v: missing account_noun or untitled", h)
			if spec.missing_text == "" || spec.missing_note == "" || spec.missing_hint == "" do return fmt.tprintf("%v: missing install copy", h)
			if spec.no_typing_text == "" && (spec.command_text == nil || spec.wait_why == nil) {
				return fmt.tprintf("%v: missing command_text or wait_why", h)
			}
		}
	}
	return ""
}
