package core

// Single built-in harness identity and adapter specification table: merges the sidebar marks
// (HARNESSES), the capability-matrix built-in adapters (HARNESS_ADAPTERS_BUILTIN), and the
// per-harness tab/CLI metadata used by tab_harness.odin. A new built-in Harness value must be
// placed in HARNESS_SPECS before it compiles.

import "base:runtime"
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

// Launch inputs are borrowed. Pi has its own session model; the other
// harnesses share an Agent_Tab and its already resolved user flags.
Launch_Ctx :: struct {
	s:      ^Open_Session,
	t:      ^Term,
	tab_id: u64,
	ct:     ^Agent_Tab,
	cwd:    string,
	args:   []string,
	pi:     ^Pi_Launch_Ctx,
}

// argv and env live through term_start. A minted id transfers to the tab
// only after a successful spawn. Plain Codex runs deliberately omit tools.
Launch_Spec :: struct {
	argv, env: []string,
	held:      Held_Start,
	tools:     Catalog_Launch,
	applied:   bool,
	minted:    string,
	plain:     string,
}

// Account-wide listings are optional (Claude lists per project). Readers
// run on workers; resume and account discovery run on the main thread.
Harness_Disk :: struct {
	sessions:   proc(home: string) -> string,
	files:      proc(homes: []Disk_Home) -> []Disk_File,
	first_line: proc(path: string) -> (string, string, bool, bool),
	resume:     proc(p: ^Project, f: Claude_Disk, caller: Caller) -> (Result, bool),
	refusal:    string,
}

Harness_Tools :: struct {
	read, search, edit, execute, web: []string,
	allowed: proc(tool: string) -> bool, // optional allowlist for explicit names
}

// Per-harness policy for a launch, the files it exports and the running tab.
Harness_Lifecycle :: struct {
	started:            proc(ctx: Launch_Ctx, launch: ^Launch_Spec),
	mode_of_args:       proc(args: []string) -> string,
	tools:              Harness_Tools,
	export_subagent:    proc(entry: Subagent_Export_Entry, allocator: runtime.Allocator) -> string,
	reload:             ^Claude_Reload_Info,
	reload_sources:     proc(w: ^Watcher, cwds: []string),
	permission_default: ^bool,
	permission_notice:  string, // confirmation, or refusal when no such default exists
	stage_subdir:       string,
	skill_root:         string,
	skill_ready:        proc(dir: string) -> bool,
	skill_projects:     bool,
	disk:               Harness_Disk,
	history_refusal:    string,
	guard_enter:        bool, // re-check the composer before sending Enter
	silent_notice:      string, // hook silence measured from the first turn
	reload_bar:         bool,
	update_bar:         bool,
}

// One built-in harness's unified specification: adapter metadata, UI marks, display names,
// wire fragment, and tab/CLI hooks.
Harness_Spec :: struct {
	materialize:        proc(ctx: Launch_Ctx) -> (Launch_Spec, string),
	held_kind:          Held_Kind,
	using lifecycle:    ^Harness_Lifecycle,
	install:            Harness_Install_Spec,
	accounts:           Harness_Accounts,
	native:             ^Harness_Native,
	credential_rules:   proc(snap: ^Credential_Snapshot, allocator: runtime.Allocator),
	credential_files:   proc() -> []string,
	thinking_flag:      proc(level: string) -> [2]string,
	model_thinking:     bool, // --model id:level
	short_flag:         proc(name: string) -> string, // attached values and -c keys
	safe_options:       []string, // standalone switches for automated starts
	all_options_safe:   bool, // allowlist already excludes unsafe options
	bypass_warning:     proc(name, value, next: string) -> string,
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

// Unlike the tab helpers, this does NOT interpret the zero value as Claude.
harness_spec :: proc(h: Harness) -> ^Harness_Spec {return &HARNESS_SPECS[h]}

@(private = "file")
PI_NATIVE_ROOTS := Harness_Native {
	home = ".pi/agent", instructions = []string{"AGENTS.md"}, skills = "skills",
	agents = "agents", project_agents = []string{".pi/agents", ".agents/agents"},
	prompts = "prompts", project_prompts = ".pi", shared_root = ".agents", via = "agy",
}

@(private = "file")
CLAUDE_NATIVE_ROOTS := Harness_Native {
	home = ".claude", instructions = []string{"CLAUDE.md"}, skills = "skills",
	agents = "agents", project_agents = []string{".claude/agents"}, account_agents = true,
	prompts = "commands", project_prompts = ".claude",
}

@(private = "file")
CODEX_NATIVE_ROOTS := Harness_Native {
	home = ".codex", instructions = []string{"AGENTS.md", "AGENTS.override.md"}, skills = "skills",
	agents = "agents", project_agents = []string{".codex/agents"}, format = .Codex_Toml, shared_skills = true,
}

@(private = "file")
AGY_NATIVE_ROOTS := Harness_Native {
	home = ".gemini", instructions = []string{"AGENTS.md", "GEMINI.md"}, skills = "antigravity/skills",
	agents = "config/agents", shared_skills = true, home_only = true,
}

@(private = "file")
COPILOT_NATIVE_ROOTS := Harness_Native {
	home = ".copilot", instructions = []string{"copilot-instructions.md"}, skills = "skills",
	instruction_tree = "instructions", project_instructions = ".github",
	project_skills = []string{".github/skills", ".copilot/skills"}, shared_skills = true,
	agents = "agents", project_agents = []string{".github/agents"}, format = .Copilot_Md, read_only = true,
}

HARNESS_SPECS := [Harness]Harness_Spec {
	// pi reads AGENTS.md in the cwd and its ancestors itself; Deckhand's part arrives through the
	// extension's prompt context after them.
	.Pi = {
		materialize = pi_materialize, held_kind = .Pi,
		lifecycle = &PI_LIFECYCLE,
		adapter = {
			id                = "pi",
			name              = "pi",
			builtin           = true,
			terminals         = true,
			isolation_support = .Full,
			isolation_note    = "Hides user skills, prompts, and built-in MCP per run (--no-skills --no-prompt-templates --no-mcp) while keeping sign-in, sessions, and installed extensions intact.",
			instruction_order           = []Instruction_Layer_Kind{.Native_Unmanaged, .Project, .Shared, .Harness_Addition},
			managed_only_tracks_default = true,
			project_native              = "AGENTS.md",
			addition_file     = "pi.md",
		},
		install = {
			bin_name = "pi", min_version = PI_MIN_VERSION, version_of = pi_install_version,
			search_dirs = []string{"/.pi/agent/bin"}, agent_bin = true, npm = true,
			brew_update = pi_brew_update,
		},
		accounts = {default_home = pi_agent_dir},
		native = &PI_NATIVE_ROOTS,
		thinking_flag = pi_thinking_flag, model_thinking = true, all_options_safe = true,
		credential_rules = pi_credential_rules, credential_files = pi_credential_files,
		title      = "pi",
		short_name = "pi",
		logo       = .Logo_Pi,
		glyph      = .Harness_Pi,
		args_check = pi_args_check,
	},
	// Claude Code reads CLAUDE.md files itself, not AGENTS.md: the project's AGENTS.md is Deckhand's to deliver.
	.Claude = {
		materialize = claude_materialize, held_kind = .Claude,
		lifecycle = &CLAUDE_LIFECYCLE,
		adapter = {
			id                = "claude",
			name              = "Claude Code",
			builtin           = true,
			terminals         = true,
			isolation_support = .Full,
			isolation_note    = "Uses --setting-sources project,local, disables claude.ai MCP connectors, and enables --strict-mcp-config (unless enterprise managed-mcp.json exists). Omitting user settings also hides ~/.claude/settings.json keys (model, env, apiKeyHelper, personal permissions).",
			instruction_order = []Instruction_Layer_Kind{.Native_Unmanaged, .Shared, .Project, .Harness_Addition},
			project_native    = "",
			native_files      = []string{"CLAUDE.md", "CLAUDE.local.md", ".claude/CLAUDE.md"},
			addition_file     = "CLAUDE.md",
		},
		install = {
			bin_name = "claude", min_version = CLAUDE_MIN_VERSION, version_of = claude_install_version,
			search_dirs = []string{"/.local/bin", "/.claude/local"}, bin_hook = .Claude_Bin,
			managed_dir = "/claude/versions/", npm = true, brew_update = claude_brew_update,
		},
		accounts = {
			supports_accounts = true, default_home = claude_config_dir, home_config = claude_home_config,
			list = folder_accounts, list_dirs = folder_account_dirs, resolve = folder_account_resolve,
			known = folder_account_known, holding_dir = claude_account_holding, marked = claude_folder_marked,
			settings = &state.settings.claude_accounts, chosen = &state.settings.claude_account_default,
			last = &state.settings.claude_account_last, discover = true, allow_nested = true, holding_noun = "config folder",
			marker = "DECKHAND_CLAUDE_ACCOUNT", launch_env = "CLAUDE_CONFIG_DIR",
		},
		native = &CLAUDE_NATIVE_ROOTS,
		thinking_flag = effort_flag, safe_options = []string{"--verbose"}, bypass_warning = claude_bypass_warning,
		credential_rules = claude_credential_rules, credential_files = claude_credential_files,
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
		materialize = codex_materialize, held_kind = .Codex,
		lifecycle = &CODEX_LIFECYCLE,
		adapter = {
			id                = "codex",
			name              = "Codex",
			builtin           = true,
			terminals         = true,
			isolation_support = .Partial,
			isolation_note    = "Disables bundled skills and user config.toml MCP servers per run without changing CODEX_HOME. Codex CLI cannot suppress $CODEX_HOME/AGENTS.md or installed plugins per run.",
			instruction_order = []Instruction_Layer_Kind{.Native_Unmanaged, .Project, .Shared, .Harness_Addition},
			project_native    = "AGENTS.md",
			native_files      = []string{"AGENTS.override.md"},
			addition_file     = "codex.md",
		},
		install = {
			bin_name = "codex", min_version = CODEX_MIN_VERSION, version_of = codex_version_of,
			bin_hook = .Codex_Bin, test_bin_only = true, managed_dir = CODEX_STANDALONE_DIR, npm = true,
		},
		accounts = {
			supports_accounts = true, default_home = codex_home, home_config = codex_home_config,
			list = folder_accounts, list_dirs = folder_account_dirs, resolve = folder_account_resolve,
			known = folder_account_known, holding_dir = claude_account_holding, marked = codex_folder_marked,
			settings = &state.settings.codex_accounts, chosen = &state.settings.codex_account_default,
			last = &state.settings.codex_account_last, too_high = codex_home_too_high, holding_noun = "home",
			marker = "DECKHAND_CODEX_ACCOUNT", launch_env = "CODEX_HOME",
		},
		native = &CODEX_NATIVE_ROOTS,
		thinking_flag = codex_thinking_flag, short_flag = codex_flag_long,
		safe_options = []string{"--no-alt-screen", "--strict-config"}, bypass_warning = codex_bypass_warning,
		credential_rules = codex_credential_rules, credential_files = codex_credential_files,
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
		materialize = agy_materialize, held_kind = .Agy,
		lifecycle = &AGY_LIFECYCLE,
		adapter = {
			id                = "agy",
			name              = "Antigravity",
			builtin           = true,
			terminals         = true,
			global_only       = true, // uses one shared profile across projects: only library defaults apply
			isolation_support = .Partial,
			isolation_note    = "Managed profiles isolate from ~/.gemini and stop linking ~/.gemini skills and rules when enabled (library default across projects; in-place user folders stay untouched).",
			instruction_order = []Instruction_Layer_Kind{.Native_Unmanaged, .Shared, .Project, .Harness_Addition},
			project_native    = "",
			native_files      = []string{"GEMINI.md"},
			addition_file     = "agy.md",
		},
		install = {
			bin_name = "agy", min_version = AGY_MIN_VERSION, version_of = agy_install_version,
			search_dirs = []string{"/.local/bin"}, bin_hook = .Agy_Bin, test_bin_only = true, detect = agy_install_binary,
		},
		accounts = {
			supports_accounts = true, default_home = agy_default_profile, last = &state.settings.agy_account_last,
			list = agy_tab_accounts, list_dirs = agy_tab_dirs, resolve = agy_tab_resolve,
			known = agy_tab_known, holding_dir = agy_tab_holding, holding_noun = "profile", folder_refusal = AGY_NO_ACCOUNTS,
		},
		native = &AGY_NATIVE_ROOTS,
		thinking_flag = effort_flag, safe_options = []string{"--sandbox"}, bypass_warning = agy_bypass_warning,
		credential_rules = agy_credential_rules, credential_files = agy_credential_files,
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
		materialize = copilot_materialize, held_kind = .Copilot,
		lifecycle = &COPILOT_LIFECYCLE,
		adapter = {
			id                = "copilot",
			name              = "GitHub Copilot",
			builtin           = true,
			terminals         = true,
			isolation_support = .Partial,
			isolation_note    = "Disables built-in MCPs and user mcp-config.json servers per run without changing COPILOT_HOME. Copilot CLI has no per-run flags for ~/.copilot skills or agents; archive them on adoption.",
			instruction_order = []Instruction_Layer_Kind{.Native_Unmanaged, .Shared, .Project, .Harness_Addition},
			project_native    = "",
			native_files      = []string{".github/copilot-instructions.md"},
			addition_file     = "copilot.md",
		},
		install = {
			bin_name = "copilot", min_version = COPILOT_MIN_VERSION, version_of = copilot_version_of,
			search_dirs = []string{"/.local/bin"}, bin_hook = .Copilot_Bin, test_bin_only = true, npm = true,
		},
		accounts = {default_home = copilot_home, folder_refusal = COPILOT_NO_ACCOUNTS},
		native = &COPILOT_NATIVE_ROOTS,
		thinking_flag = effort_flag, safe_options = []string{"--no-auto-update"}, bypass_warning = copilot_bypass_warning,
		credential_rules = copilot_credential_rules, credential_files = copilot_credential_files,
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
	for &row in HARNESS_MANIFEST do if row.kind == .Harness do row.min_version = HARNESS_SPECS[row.harness].install.min_version
	context = runtime.default_context()
	if why := harness_specs_check(); why != "" do panic(why)
}

// Canonical adapter / wire id for a built-in harness ("pi", "claude", "codex", "agy", "copilot").
harness_id :: proc(h: Harness) -> string {
	return HARNESS_SPECS[h].id
}

// Looks up a built-in Harness enum value from its canonical id.
harness_from_id :: proc(id: string) -> (Harness, bool) {
	for h in Harness do if harness_id(h) == id do return h, true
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
		if HARNESS_ADAPTERS_BUILTIN[h].id != spec.id || HARNESS_ADAPTERS_BUILTIN[h].name != spec.name || HARNESS_ADAPTERS_BUILTIN[h].global_only != spec.global_only ||
		   HARNESS_ADAPTERS_BUILTIN[h].isolation_support != spec.isolation_support || HARNESS_ADAPTERS_BUILTIN[h].isolation_note != spec.isolation_note {
			return fmt.tprintf("%v: HARNESS_ADAPTERS_BUILTIN out of sync with HARNESS_SPECS", h)
		}
		if spec.isolation_support == .None || spec.isolation_note == "" {
			return fmt.tprintf("%v: missing isolation policy metadata", h)
		}
		if spec.lifecycle == nil do return fmt.tprintf("%v: missing lifecycle", h)
		for names in ([][]string{spec.tools.read, spec.tools.search, spec.tools.edit, spec.tools.execute, spec.tools.web}) {
			if len(names) == 0 do return fmt.tprintf("%v: incomplete portable tool mapping", h)
		}
		if spec.materialize == nil || HELD_KIND_NAMES[spec.held_kind] != spec.id do return fmt.tprintf("%v: missing launch hook or mismatched holder kind", h)
		if (spec.skill_ready == nil) != (spec.skill_root == "") || (spec.skill_projects && spec.skill_ready == nil) {
			return fmt.tprintf("%v: incomplete skill mount", h)
		}
		d := spec.disk
		if (d.sessions != nil) != (d.files != nil) || (d.sessions != nil) != (d.first_line != nil) {
			return fmt.tprintf("%v: incomplete disk reader", h)
		}
		if spec.args_check == nil || spec.thinking_flag == nil do return fmt.tprintf("%v: missing flag hooks", h)
		if spec.all_options_safe != (len(spec.safe_options) == 0) || spec.all_options_safe != (spec.bypass_warning == nil) {
			return fmt.tprintf("%v: inconsistent automated options and permission policy", h)
		}
		i := spec.install
		row := HARNESS_MANIFEST[harness_first_row(h)]
		if i.version_of == nil || i.bin_name != spec.id || i.min_version == "" || row.harness != h || row.min_version != i.min_version {
			return fmt.tprintf("%v: incomplete install detection or manifest mismatch", h)
		}
		if spec.credential_rules == nil || spec.credential_files == nil do return fmt.tprintf("%v: missing credential hooks", h)
		a := spec.accounts
		if a.default_home == nil || a.supports_accounts != (a.list != nil) || a.supports_accounts != (a.list_dirs != nil) ||
		   a.supports_accounts != (a.resolve != nil) || a.supports_accounts != (a.known != nil) || a.supports_accounts != (a.holding_dir != nil) ||
		   a.supports_accounts != (a.holding_noun != "") || a.supports_accounts != (a.last != nil) {
			return fmt.tprintf("%v: incomplete account hooks", h)
		}
		folders := a.settings != nil
		if folders != (a.chosen != nil) || folders != (a.home_config != nil) || folders != (a.marked != nil) ||
		   folders != (a.marker != "") || folders != (a.launch_env != "") || (folders && !a.supports_accounts) {
			return fmt.tprintf("%v: inconsistent folder account settings", h)
		}
		n := spec.native
		if n == nil || n.home == "" || n.skills == "" || n.agents == "" || len(n.instructions) == 0 || (n.prompts == "") != (n.project_prompts == "") {
			return fmt.tprintf("%v: incomplete discovery roots", h)
		}
		if claude_kind_harness(h) == h {
			if (d.resume == nil) != (d.refusal != "") || (spec.update_bar && !spec.reload_bar) || spec.guard_enter != (spec.silent_notice != "") {
				return fmt.tprintf("%v: inconsistent resume, status or reload policy", h)
			}
			if spec.mode_of_args == nil || spec.export_subagent == nil || !fsio_component(spec.stage_subdir) ||
			   spec.reload == nil || spec.reload_sources == nil || spec.permission_notice == "" || (spec.permission_default != nil) != folders {
				return fmt.tprintf("%v: incomplete agent launch, export or reload policy", h)
			}
			if folders == (a.folder_refusal != "") do return fmt.tprintf("%v: inconsistent folder_refusal", h)
			if i.bin_hook == .Script do return fmt.tprintf("%v: missing test binary hook", h)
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

// Materialize once, then share the spawn, rollback and catalog accounting.
harness_launch :: proc(h: Harness, ctx: Launch_Ctx) -> (bool, string) {
	adapter := harness_spec(h)
	assert((ctx.pi != nil) == (h == .Pi) && (ctx.ct == nil) == (h == .Pi))
	launch, why := adapter.materialize(ctx)
	if why != "" do return false, why
	assert(len(launch.argv) > 0 && launch.tools.harness == adapter.id)
	launch.held.kind = adapter.held_kind
	no_fallback := false
	dev, ino: u64
	if p := ctx.pi; p != nil do no_fallback, dev, ino = p.no_fallback, p.expect_dev, p.expect_ino
	if !term_start(ctx.t, launch.argv, ctx.cwd, launch.env, launch.held, no_fallback = no_fallback, expect_dev = dev, expect_ino = ino) {
		if ctx.ct != nil {
			skills_assignment_forget(ctx.tab_id)
			subagent_staged_forget(h, ctx.tab_id)
			socket_forget_tab(ctx.tab_id)
			if launch.minted != "" do delete(launch.minted)
		}
		return false, ""
	}
	if launch.minted != "" do ctx.ct.session_id = launch.minted
	if ctx.ct != nil do agent_tab_run_started(ctx.tab_id, ctx.t, ctx.ct)
	if launch.applied do catalog_note_applied(launch.tools.workspace, launch.tools.harness, launch.tools.digest, ctx.tab_id)
	if adapter.started != nil do adapter.started(ctx, &launch)
	return true, ""
}
