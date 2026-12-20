package core

// Claude Code accounts (docs/CLAUDE-TABS.md §1b). An account in Deckhand is a Claude Code config folder:
// what CLAUDE_CONFIG_DIR names (its sign-in, settings, transcripts). Sign-ins that come from the
// environment (ANTHROPIC_API_KEY, apiKeyHelper, Bedrock, Vertex) are untouched: claude inherits
// the login environment as before, and Deckhand never stores a secret.
//
// Where accounts come from (all optional):
//   - the default: CLAUDE_CONFIG_DIR in the environment Claude tabs get (when absolute: that is
//     what the user's plain `claude` uses), else ~/.claude. Always there, even before Claude Code
//     made the folder. Starting it changes nothing in claude's environment.
//   - ~/.claude when CLAUDE_CONFIG_DIR names another default and ~/.claude is a folder.
//   - found (claude_accounts_refresh, stat only, never a read): folders directly under HOME whose
//     name starts with ".claude" and folders under ~/.config (or XDG_CONFIG_HOME) whose name
//     starts with "claude", that hold Claude Code's account file (.claude.json) or sign-in
//     (.credentials.json). Labels come from the folder's name (".claude-work" -> "Work").
//   - added by hand (Add_Claude_Account: Settings → Claude accounts → Add account…, a folder
//     picker), anywhere.
// The user renames or removes any but the default (Settings.claude_accounts keeps what they
// changed). With one account there is no account UI: no picker, no tags.
//
// A Claude tab and a history entry keep their account's folder (Agent_Tab.account,
// Agent_Record.account). Every start (new, resume, restore, restart) sets it: nothing for the
// default; else CLAUDE_CONFIG_DIR=<folder> (or unset, for ~/.claude while the default is
// another), set again in the tab's shell after the login profile ran (CLAUDE_ACCOUNT_SH), so a
// profile that exports CLAUDE_CONFIG_DIR cannot move a tab to another account. Agents name a
// configured account by its label or folder, never a folder of their own.
//
// Every account's folder, and every folder found or removed, is guarded like ~/.claude
// (claude_config_dirs, claude_credential): its transcripts, state and sign-ins are never listed,
// opened, watched or given to an agent.
//
// Codex accounts (docs/CODEX.md §6a) are the same code with harness `.Codex`: an account is a Codex
// home (what CODEX_HOME names). The default is CODEX_HOME as tabs get it, else ~/.codex
// (codex_home); ~/.codex too while CODEX_HOME names another; the rest only added by hand (no
// folders are looked for). A non-default account's tab gets CODEX_HOME=<home>, set again after
// the login profile (CODEX_ACCOUNT_SH). Every Codex home, also a removed one that still holds
// Codex's files, is guarded like ~/.codex (codex_credential). Deckhand never makes or writes a
// home: the user signs in on Codex's own screen in the tab.

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:slice"
import "core:strings"
import "core:unicode/utf8"

Claude_Account_Source :: enum u8 {
	Default, // CLAUDE_CONFIG_DIR of the login environment, else ~/.claude
	Home, // ~/.claude while CLAUDE_CONFIG_DIR names the default
	Found, // a folder with Claude Code's account file, found by stat
	Added, // the user's (Add account…)
}

// One account as the lists show it (temp).
Claude_Account :: struct {
	label:   string,
	dir:     string, // absolute, clean
	source:  Claude_Account_Source,
	default: bool, // the environment's default (what plain `claude` uses): never removed
	chosen:  bool, // the default for new sessions (Settings.claude_account_default, else the environment's)
}

// What the user changed about an account (Settings.claude_accounts; saved): a label of their
// own, an account they added, one they removed. Keyed by the folder.
Claude_Account_Setting :: struct {
	dir:     string,
	label:   string, // "" = from the folder's name
	added:   bool,
	removed: bool,
}

// Add an account: a Claude Code config folder (the user's); .Codex: a Codex home (wire: harness
// "codex", as on every account command).
Add_Claude_Account :: struct {
	dir:   string,
	label: string `cmd:"omit"`, // "" = from the folder's name
	harness: Harness `cmd:"codec=harness_ct"`, // .Claude or .Codex
}
Rename_Claude_Account :: struct {
	account: string, // its label or folder
	label:   string `cmd:"opt"`, // "" = from the folder's name again
	harness: Harness `cmd:"codec=harness_ct"`, // .Claude or .Codex
}
Remove_Claude_Account :: struct {
	account: string,
	harness: Harness `cmd:"codec=harness_ct"`, // .Claude or .Codex
	confirm: string `cmd:"omit,red=token"`,
	ask:     bool `cmd:"ui,omit"`, // always confirm (Settings Remove…: UI only, not on the wire)
}
// The account new Claude (.Codex: Codex) sessions start with (unless their project chose
// another): its label or folder; "" = the environment's default again.
Set_Claude_Account_Default :: struct {
	account: string `cmd:"opt"`,
	harness: Harness `cmd:"codec=harness_ct"`, // .Claude or .Codex
}

CLAUDE_ACCOUNT_LABEL_MAX :: 40

// The shell line that sets the tab's account after the login profile ran (claude_start puts it
// before the command): DECKHAND_CLAUDE_ACCOUNT set = this account (empty: ~/.claude, so
// CLAUDE_CONFIG_DIR is unset); not set = the default (the environment as the profile left it).
CLAUDE_ACCOUNT_SH :: `if [ -n "${DECKHAND_CLAUDE_ACCOUNT+x}" ]; then if [ -n "$DECKHAND_CLAUDE_ACCOUNT" ]; then CLAUDE_CONFIG_DIR=$DECKHAND_CLAUDE_ACCOUNT; export CLAUDE_CONFIG_DIR; else unset CLAUDE_CONFIG_DIR; fi; unset DECKHAND_CLAUDE_ACCOUNT; fi; `
// The same for a Codex tab (codex_start, codex_login_check): DECKHAND_CODEX_ACCOUNT -> CODEX_HOME.
CODEX_ACCOUNT_SH :: `if [ -n "${DECKHAND_CODEX_ACCOUNT+x}" ]; then if [ -n "$DECKHAND_CODEX_ACCOUNT" ]; then CODEX_HOME=$DECKHAND_CODEX_ACCOUNT; export CODEX_HOME; else unset CODEX_HOME; fi; unset DECKHAND_CODEX_ACCOUNT; fi; `

// Folders found by claude_accounts_refresh (heap), in a stable order.
@(private = "file")
found_dirs: [dynamic]string

// ---- folders ----

@(private = "file")
home_dir_now :: proc() -> string {return strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")}

// ~/.claude ("" without HOME). Temp.
claude_home_config :: proc() -> string {
	h := home_dir_now()
	if h == "" do return ""
	return strings.concatenate({h, "/.claude"}, context.temp_allocator)
}

@(private = "file")
clean_dir :: proc(d: string) -> string {
	if d == "" || !filepath.is_abs(d) do return ""
	c, _ := filepath.clean(d, context.temp_allocator)
	return strings.trim_right(c, "/") == "" ? "/" : c
}

// ~/.codex ("" without HOME). Temp.
codex_home_config :: proc() -> string {
	h := home_dir_now()
	if h == "" do return ""
	return strings.concatenate({h, "/.codex"}, context.temp_allocator)
}

// The table owns the differences between folder accounts and managed profiles.
// The settings pointers refer to fields of the stable global state, not to list elements.
Harness_Accounts :: struct {
	supports_accounts: bool,
	default_home:      proc() -> string,
	list:              proc(h: Harness) -> []Claude_Account,
	list_dirs:         proc(h: Harness) -> []string,
	resolve:           proc(name: string, h: Harness) -> (string, string),
	known:             proc(dir: string, h: Harness, available: bool) -> bool,
	holding_dir:       proc(path: string, h: Harness) -> string,
	holding_noun:      string,
	last:              ^string,
	folder_refusal:    string,
	// Folder accounts only (the shared Claude / Codex settings and launch environment).
	settings:          ^[dynamic]Claude_Account_Setting,
	chosen:            ^string,
	home_config:       proc() -> string,
	marked:            proc(dir: string) -> bool,
	too_high:          proc(dir: string) -> bool,
	discover:          bool,
	allow_nested:      bool,
	marker, launch_env: string,
}

// Agent tabs historically interpret .Pi (the zero value) as Claude.
tab_accounts :: proc(h: Harness) -> ^Harness_Accounts {return &harness_spec(agent_tab_harness(h)).accounts}

@(private = "file")
marked :: proc(d: string, harness: Harness) -> bool {
	check := tab_accounts(harness).marked
	return check != nil && check(d)
}

codex_folder_marked :: proc(d: string) -> bool {
	if k, _ := path_stat(strings.concatenate({d, "/auth.json"}, context.temp_allocator)); k == .File do return true
	return path_kind(strings.concatenate({d, "/sessions"}, context.temp_allocator)) == .Dir
}

claude_folder_marked :: proc(d: string) -> bool {
	for f in ([2]string{".claude.json", ".credentials.json"}) {
		if k, _ := path_stat(strings.concatenate({d, "/", f}, context.temp_allocator)); k == .File do return true
	}
	return false
}

@(private = "file")
account_too_high :: proc(harness: Harness, d: string) -> bool {
	check := tab_accounts(harness).too_high
	return check != nil && check(d)
}

// Empty, never written: folder commands are refused for managed profiles and Copilot.
@(private = "file")
agy_no_accounts: [dynamic]Claude_Account_Setting
@(private = "file")
agy_no_account: string

@(private = "file")
settings_of :: proc(harness: Harness) -> ^[dynamic]Claude_Account_Setting {
	list := tab_accounts(harness).settings
	return list != nil ? list : &agy_no_accounts
}
@(private = "file")
chosen_of :: proc(harness: Harness) -> ^string {
	chosen := tab_accounts(harness).chosen
	return chosen != nil ? chosen : &agy_no_account
}
claude_account_last_of :: proc(harness: Harness) -> ^string {
	last := tab_accounts(harness).last
	return last != nil ? last : &agy_no_account
}

agy_default_profile :: proc() -> string {
	p := agy_profiles_root()
	return p != "" ? strings.concatenate({p, "/default"}, context.temp_allocator) : ""
}

@(private = "file")
env_default :: proc(harness: Harness) -> string {return tab_accounts(harness).default_home()}
@(private = "file")
home_config :: proc(harness: Harness) -> string {
	config := tab_accounts(harness).home_config
	return config != nil ? config() : ""
}

// Whether a folder holds Claude Code's account file or sign-in (stat only; never read).
claude_account_marked :: proc(d: string) -> bool {return marked(d, .Claude)}

// Looks for config folders again (stat only): main thread; at start, Rescan, Refresh shell
// environment, and when the accounts setting changed.
claude_accounts_refresh :: proc() {
	heap := runtime.heap_allocator()
	claude_accounts_gen += 1
	for d in found_dirs do delete(d, heap)
	clear(&found_dirs)
	if found_dirs.allocator.procedure == nil do found_dirs = make([dynamic]string, heap)
	h := home_dir_now()
	if h == "" || !filepath.is_abs(h) do return
	look :: proc(parent, prefix: string, skip: []string) {
		entries, err := os.read_all_directory_by_path(parent, context.temp_allocator)
		if err != nil do return
		slice.sort_by(entries, proc(a, b: os.File_Info) -> bool {return a.name < b.name})
		outer: for e in entries {
			if !strings.has_prefix(e.name, prefix) || e.name == prefix do continue
			for s in skip do if e.name == s || strings.has_prefix(e.name, strings.concatenate({s, "."}, context.temp_allocator)) do continue outer
			p := strings.concatenate({parent, "/", e.name}, context.temp_allocator)
			if path_kind(p) != .Dir || !marked(p, .Claude) do continue
			if len(found_dirs) < 32 do append(&found_dirs, strings.clone(p, runtime.heap_allocator()))
		}
	}
	look(h, ".claude", {".claude.json"})
	xdg := os.get_env("XDG_CONFIG_HOME", context.temp_allocator)
	if !filepath.is_abs(xdg) do xdg = strings.concatenate({h, "/.config"}, context.temp_allocator)
	look(clean_dir(xdg), "claude", {})
	// "claude" itself under ~/.config is a config folder by that name too
	if c := strings.concatenate({clean_dir(xdg), "/claude"}, context.temp_allocator); path_kind(c) == .Dir && marked(c, .Claude) && len(found_dirs) < 32 {
		append(&found_dirs, strings.clone(c, heap))
	}
}

// A label from a folder's name: ".claude-work" -> "Work", "claude_personal" -> "Personal",
// "acme-claude" -> "Acme-claude", ".claude" -> "Claude" (.Codex: ".codex-work" -> "Work"). Temp.
claude_account_label_of :: proc(dir: string, harness: Harness) -> string {
	word := harness_word(harness)
	name := filepath.base(dir)
	name = strings.trim_left(name, ".")
	low := strings.to_lower(name, context.temp_allocator)
	if strings.has_prefix(low, word) && len(name) > len(word) {
		rest := strings.trim_left(name[len(word):], "-_. ")
		if rest != "" do name = rest
	}
	if name == "" do name = word
	r, w := utf8.decode_rune_in_string(name)
	up := strings.to_upper(name[:w], context.temp_allocator)
	_ = r
	return cut_utf8(strings.concatenate({up, name[w:]}, context.temp_allocator), CLAUDE_ACCOUNT_LABEL_MAX)
}

@(private = "file")
setting_of :: proc(dir: string, harness: Harness) -> ^Claude_Account_Setting {
	for &s in settings_of(harness)^ do if s.dir == dir do return &s
	return nil
}

// Bumped whenever the accounts may differ (a look for folders, a command, the settings back).
claude_accounts_gen: u64

@(private = "file")
Accounts_Key :: struct {
	frame, gen:           u64,
	settings:             rawptr,
	n:                    int,
	home, def, chosen:    string, // heap
}

@(private = "file")
accounts_cache: [Harness]struct {
	key:  Accounts_Key,
	list: [dynamic]Claude_Account, // strings heap
	ok:   bool,
}

// The accounts now, the default first (temp; .Codex: Codex's). Never empty while HOME is set.
// Made once a frame or core tick (the rows, menus and tags all ask): again when anything it reads
// changed.
claude_accounts :: proc(harness: Harness) -> []Claude_Account {
	if list := tab_accounts(harness).list; list != nil do return list(harness)
	return folder_accounts(harness) // Copilot still exposes its one default folder to tab callers
}

agy_tab_accounts :: proc(harness: Harness) -> []Claude_Account {
	accts := agy_accounts()
	out := make([]Claude_Account, len(accts), context.temp_allocator)
	for a, i in accts {
		src := Claude_Account_Source.Added
		switch a.source {
		case .Default:         src = .Default
		case .Found:           src = .Found
		case .Profile, .Added: src = .Added
		}
		out[i] = Claude_Account{label = a.label, dir = a.dir, source = src, default = a.source == .Default, chosen = a.chosen}
	}
	return out
}

folder_accounts :: proc(harness: Harness) -> []Claude_Account {
	heap := runtime.heap_allocator()
	// frame: a frame or a core tick, so also while the window is hidden, and in a separate core
	list := settings_of(harness)
	key := Accounts_Key{frame = app_frames_called + core_loop.ticks, gen = claude_accounts_gen, settings = raw_data(list^), n = len(list^), home = home_dir_now(), def = env_default(harness), chosen = chosen_of(harness)^}
	c := &accounts_cache[agent_tab_harness(harness)]
	same := c.ok && c.key.frame == key.frame && c.key.gen == key.gen && c.key.settings == key.settings && c.key.n == key.n && c.key.home == key.home && c.key.def == key.def && c.key.chosen == key.chosen
	if !same {
		for a in c.list {
			delete(a.label, heap)
			delete(a.dir, heap)
		}
		clear(&c.list)
		if c.list.allocator.procedure == nil do c.list = make([dynamic]Claude_Account, heap)
		for a in accounts_make(harness) do append(&c.list, Claude_Account{label = strings.clone(a.label, heap), dir = strings.clone(a.dir, heap), source = a.source, default = a.default, chosen = a.chosen})
		delete(c.key.home, heap)
		delete(c.key.def, heap)
		delete(c.key.chosen, heap)
		c.key = key
		c.key.home = strings.clone(key.home, heap)
		c.key.def = strings.clone(key.def, heap)
		c.key.chosen = strings.clone(key.chosen, heap)
		c.ok = !fsnap_reading // a list made from the file snapshot's misses is not kept (fsnap.odin)
	}
	out := make([]Claude_Account, len(c.list), context.temp_allocator)
	for a, i in c.list do out[i] = Claude_Account{label = strings.clone(a.label, context.temp_allocator), dir = strings.clone(a.dir, context.temp_allocator), source = a.source, default = a.default, chosen = a.chosen}
	return out
}

@(private = "file")
accounts_make :: proc(harness: Harness) -> []Claude_Account {
	out := make([dynamic]Claude_Account, context.temp_allocator)
	seen := make([dynamic]string, context.temp_allocator) // real paths
	add :: proc(out: ^[dynamic]Claude_Account, seen: ^[dynamic]string, dir: string, src: Claude_Account_Source, harness: Harness) {
		d := clean_dir(dir)
		if d == "" do return
		real := fs_real(d)
		if slice.contains(seen[:], real) || slice.contains(seen[:], d) do return
		st := setting_of(d, harness)
		if src != .Default && st != nil && st.removed do return
		label := src == .Default ? harness_short(harness) : claude_account_label_of(d, harness)
		if st != nil && st.label != "" do label = st.label
		// two of one name: the later one by its folder
		for a in out do if strings.equal_fold(a.label, label) do label = path_tilde(d)
		append(seen, real, d)
		append(out, Claude_Account{label = label, dir = d, source = src, default = src == .Default})
	}
	def := env_default(harness)
	add(&out, &seen, def, .Default, harness)
	if home := home_config(harness); home != "" && home != def && path_kind(home) == .Dir do add(&out, &seen, home, .Home, harness)
	if tab_accounts(harness).discover do for d in found_dirs do add(&out, &seen, d, .Found, harness) // Codex homes are only added by hand
	for s in settings_of(harness)^ do if s.added && path_kind(s.dir) == .Dir && !account_too_high(harness, s.dir) do add(&out, &seen, s.dir, .Added, harness)
	chosen := 0
	for a, i in out do if i > 0 && a.dir == chosen_of(harness)^ do chosen = i
	if len(out) > 0 do out[chosen].chosen = true
	return out[:]
}

// Whether a Codex home would be HOME or above it (all of HOME would be "Codex's"): never an
// account.
codex_home_too_high :: proc(d: string) -> bool {
	h := home_dir_now()
	if d == "/" || h == "" do return true
	return within(h, d) || within(fs_real(h), fs_real(d))
}

// An account's label now ("" = not configured). Temp.
claude_account_label_now :: proc(dir: string, harness: Harness) -> string {
	for a in claude_accounts(harness) do if a.dir == dir do return a.label
	return ""
}

// More than one account: the pickers and the rows' tags show.
claude_accounts_many :: proc(harness: Harness) -> bool {return len(claude_accounts(harness)) > 1}

// Every folder Deckhand guards as Claude's (claude_credential): ~/.claude, the default, every
// account, and every folder found or added, also the removed ones (.Codex: as Codex's,
// codex_credential: ~/.codex, the default, every home added, also removed ones that still hold
// Codex's files; never HOME or above it). Temp.
claude_account_dirs :: proc(harness: Harness) -> []string {
	if dirs := tab_accounts(harness).list_dirs; dirs != nil do return dirs(harness)
	return folder_account_dirs(harness)
}

agy_tab_dirs :: proc(harness: Harness) -> []string {return agy_profile_dirs()}

folder_account_dirs :: proc(harness: Harness) -> []string {
	out := make([dynamic]string, context.temp_allocator)
	add :: proc(out: ^[dynamic]string, d: string, harness: Harness) {
		c := clean_dir(d)
		if c == "" || slice.contains(out[:], c) do return
		if account_too_high(harness, c) do return // only its auth.json (codex_credential)
		append(out, c)
	}
	add(&out, home_config(harness), harness)
	add(&out, env_default(harness), harness)
	if tab_accounts(harness).discover do for d in found_dirs do add(&out, d, harness)
	// a removed folder stays guarded while it holds Claude Code's (Codex's) files (a hand-added
	// one without them was never Claude's: removing it gives it back)
	for s in settings_of(harness)^ do if !s.removed || marked(s.dir, harness) do add(&out, s.dir, harness)
	return out[:]
}

// The account named by its label (any case) or folder (or name, for Antigravity); "" names none
// (err ""). Only configured accounts: never a folder an agent makes up.
claude_account_resolve :: proc(name: string, harness: Harness) -> (dir: string, err: string) {
	n := strings.trim_space(name)
	if n == "" do return "", ""
	if resolve := tab_accounts(harness).resolve; resolve != nil do return resolve(n, harness)
	return folder_account_resolve(n, harness)
}

agy_tab_resolve :: proc(n: string, harness: Harness) -> (string, string) {
	a, err := agy_account_resolve(n)
	if err != "" do return "", err
	return a.dir, ""
}

folder_account_resolve :: proc(n: string, harness: Harness) -> (string, string) {
	accts := claude_accounts(harness)
	c := clean_dir(n)
	for a in accts do if c != "" && (a.dir == c || fs_real(c) == fs_real(a.dir)) do return a.dir, ""
	for a in accts do if strings.equal_fold(a.label, n) do return a.dir, ""
	b := strings.builder_make(context.temp_allocator)
	for a, i in accts {
		if i > 0 do strings.write_string(&b, ", ")
		strings.write_string(&b, a.label)
	}
	return "", fmt.tprintf("no such %s account (Settings → %s accounts: %s)", harness_short(harness), harness_short(harness), strings.to_string(b))
}

// The folder a tab or record's account is ("" = the default: legacy entries). Temp.
claude_account_dir :: proc(account: string, harness: Harness) -> string {
	if account == "" do return env_default(harness)
	return account
}

// Whether an account folder is configured now (a tab's or record's, at its start).
claude_account_known :: proc(account: string, harness: Harness) -> bool {
	return account_known(account, harness, available = false)
}

account_known :: proc(account: string, harness: Harness, available: bool) -> bool {
	if known := tab_accounts(harness).known; known != nil do return known(account, harness, available)
	return folder_account_known(account, harness, available)
}

agy_tab_known :: proc(d: string, harness: Harness, available: bool) -> bool {
	// A legacy tab's blank account means default; project references must be explicit.
	dir := available ? d : claude_account_dir(d, harness)
	a, ok := agy_account_by_dir(dir)
	return ok && (!available || !a.missing)
}

folder_account_known :: proc(account: string, harness: Harness, available: bool) -> bool {
	d := claude_account_dir(account, harness)
	for a in claude_accounts(harness) do if a.dir == d do return true
	return false
}

// The account's label ("" with one account: no tag). Temp.
claude_account_tag :: proc(account: string, harness: Harness) -> string {
	accts := claude_accounts(harness)
	if len(accts) < 2 do return ""
	d := claude_account_dir(account, harness)
	rd := fs_real(d)
	for a in accts do if a.dir == d || (rd != "" && fs_real(a.dir) == rd) do return a.label
	return path_tilde(d)
}

// Launch and Settings use the same inventory and precedence. Keep the last
// account used here separately: it need not be the one we would start today.
claude_account_selection :: proc(p: ^Project, h: Harness, accounts: []Claude_Account, override: string) -> (pick: Claude_Account, source, history: string) {
	if len(accounts) == 0 do return {}, "harness", ""
	pick, source = accounts[0], "harness"
	last := claude_account_last_of(h)^
	for a in accounts do if a.dir == last do pick, source = a, "last_used"
	if p != nil do for r in state.claude_history {
		if r.harness != h || r.project != p.cwd || r.account == "" do continue
		for a in accounts do if a.dir == r.account do pick, source, history = a, "last_used", a.label
		if history != "" do break
	}
	for a in accounts do if a.chosen && !a.default do pick, source = a, "global"
	if override != "" do for a in accounts do if a.dir == override do pick, source = a, "project"
	return
}

claude_account_pick :: proc(p: ^Project, harness: Harness, file: ^Project_Harness_File = nil) -> string {
	if !tab_accounts(harness).supports_accounts do return env_default(harness)
	choice: Project_Harness
	if p != nil && p.machine == 0 && p.cwd != "" {
		if file != nil do choice = project_harness_choice(file.choices[:], p.cwd, harness)
		else do choice = project_harness_for(p.cwd, harness)
	}
	pick, _, _ := claude_account_selection(p, harness, claude_accounts(harness), choice.account)
	return pick.dir != "" ? pick.dir : env_default(harness)
}

// What a Claude tab's environment gets for its account (claude_start): nothing for the default;
// else DECKHAND_CLAUDE_ACCOUNT for CLAUDE_ACCOUNT_SH (after the login profile), and
// CLAUDE_CONFIG_DIR set or dropped here too (DECKHAND_CLAUDE_CMD replaces the shell line in tests).
// .Codex: a Codex tab's (codex_start), DECKHAND_CODEX_ACCOUNT and CODEX_HOME the same way.
claude_account_env :: proc(account: string, harness: Harness) -> []string {
	d := claude_account_dir(account, harness)
	if d == "" || d == env_default(harness) do return nil
	a := tab_accounts(harness)
	marker, name := a.marker, a.launch_env
	if name == "" do return nil
	out := make([dynamic]string, context.temp_allocator)
	if d == home_config(harness) {
		append(&out, fmt.tprintf("%s=", marker), fmt.tprintf("!%s", name))
	} else {
		append(&out, fmt.tprintf("%s=%s", marker, d), fmt.tprintf("%s=%s", name, d))
	}
	return out[:]
}

// The saved accounts setting back (persist.odin's settings): folders absolute only (Codex homes:
// never HOME or above it).
claude_accounts_restore :: proc(st: json.Object) {
	heap := runtime.heap_allocator()
	claude_accounts_gen += 1
	for harness in CLAUDE_ACCOUNT_HARNESSES {
		key := strings.concatenate({harness_word(harness), "_"}, context.temp_allocator)
		list_now := settings_of(harness)
		if list, ok := st[strings.concatenate({key, "accounts"}, context.temp_allocator)].(json.Array); ok {
			for x in list_now^ {
				delete(x.dir, heap)
				delete(x.label, heap)
			}
			clear(list_now)
			for v in list {
				o, oo := v.(json.Object)
				if !oo do continue
				dir, _ := o["dir"].(json.String)
				d := clean_dir(string(dir))
				if d == "" || setting_of(d, harness) != nil || account_too_high(harness, d) do continue
				label, _ := o["label"].(json.String)
				added, _ := o["added"].(json.Boolean)
				removed, _ := o["removed"].(json.Boolean)
				l := cut_utf8(strings.trim_space(one_line(string(label), context.temp_allocator)), CLAUDE_ACCOUNT_LABEL_MAX)
				append(list_now, Claude_Account_Setting{dir = strings.clone(d, heap), label = strings.clone(l, heap), added = bool(added), removed = bool(removed)})
				if len(list_now^) >= 64 do break
			}
		}
		if l, ok := st[strings.concatenate({key, "account_last"}, context.temp_allocator)].(json.String); ok && filepath.is_abs(string(l)) {
			delete(claude_account_last_of(harness)^, heap)
			claude_account_last_of(harness)^ = strings.clone(clean_dir(string(l)), heap)
		}
		if l, ok := st[strings.concatenate({key, "account_default"}, context.temp_allocator)].(json.String); ok && filepath.is_abs(string(l)) {
			delete(chosen_of(harness)^, heap)
			chosen_of(harness)^ = strings.clone(clean_dir(string(l)), heap)
		}
	}
	claude_accounts_refresh()
	if l, ok := st["agy_account_last"].(json.String); ok && filepath.is_abs(string(l)) {
		delete(state.settings.agy_account_last, heap)
		state.settings.agy_account_last = strings.clone(clean_dir(string(l)), heap)
	}
	agy_accounts_refresh() // agy's profiles (agy_accounts.odin)
	// an added account's projects and transcripts: the next scan (at launch the first scan ran
	// before the settings came back)
	added := false
	for a in state.settings.claude_accounts do if a.added do added = true
	for a in state.settings.codex_accounts do if a.added do added = true
	if added {
		claude_scan_prepare()
		claude_disk_rescan()
	}
}

// Menu rows that start Claude (or Codex: a command with harness .Codex) under an account: one row
// (label) with one account; with several, one row per account ("label · Work"), the pick for
// this place first is checked. Another machine's place: one row (its own accounts there; a Codex
// row's label as it is: that machine's checklist offered it).
claude_account_items :: proc(items: ^[dynamic]Menu_Item, label: string, cmd: Command) {
	harness := Harness.Claude
	pid, sid: u64
	#partial switch c in cmd {
	case New_Claude_Session:
		harness = c.harness
		pid = c.project_id
	case New_Claude_Tab:
		harness = c.harness
		pid, sid = c.project_id, c.session
		if s := find_session(c.session); s != nil do pid = s.project_id
	}
	if id_machine(pid) != 0 || id_machine(sid) != 0 {
		append(items, Menu_Item{label = label, cmd = cmd}) // its own install, not this Mac's (claude_offered, codex_offered)
		return
	}
	accts := claude_accounts(harness)
	if len(accts) < 2 || !harness_tab_installed(harness) {
		append(items, Menu_Item{label = harness_tab_label(harness, label), cmd = cmd})
		return
	}
	pick := claude_account_pick(find_project(pid), harness)
	for a in accts {
		c := cmd
		#partial switch &x in c {
		case New_Claude_Session: x.account = a.dir
		case New_Claude_Tab:     x.account = a.dir
		}
		append(items, Menu_Item{label = fmt.tprintf("%s · %s", label, a.label), check = a.dir == pick, cmd = c})
	}
}

// Why a folder cannot be an account ("" = it can): every account folder is guarded like
// ~/.claude (claude_credential), so it may not be HOME or above it, nor hold a project, the main
// folder or the chats folder (they would be locked out of the editor and Files). A Codex home
// (harness .Codex) is guarded like ~/.codex, and is never inside another guarded Codex or Claude folder,
// nor holds one; a Claude account is never a guarded Codex home, inside one or holding one.
claude_account_dir_refused :: proc(d: string, harness: Harness) -> string {
	h := home_dir_now()
	rd := fs_real(d)
	holds :: proc(d, rd, x: string) -> bool {
		if x == "" do return false
		rx := fs_real(x)
		return x == d || rx == rd || within(x, d) || within(rx, rd)
	}
	what := claude_account_what(harness)
	pick := fmt.tprintf("pick the %s itself", claude_account_noun(harness))
	if d == "/" || holds(d, rd, h) || account_too_high(harness, d) do return fmt.tprintf("%s is not your home folder or above it", what)
	for p in state.projects do if p.machine == 0 && holds(d, rd, p.cwd) do return fmt.tprintf("it holds the project %s: %s", p.label != "" ? p.label : p.cwd, pick)
	if holds(d, rd, state.settings.home_dir) do return fmt.tprintf("it holds Deckhand's main folder: %s", pick)
	if holds(d, rd, chats_cwd()) do return fmt.tprintf("it holds the chats folder: %s", pick)
	// never one harness's folder as the other's, nor (a Codex home) one inside another: one guard
	// would cover the other's files. The same harness's own folder: itself (a removed one added
	// again; a listed one: "already an account")
	// the harness's own first, then each other's
	own := agent_tab_harness(harness)
	order := make([dynamic]Harness, 0, len(CLAUDE_ACCOUNT_HARNESSES), context.temp_allocator)
	append(&order, own)
	for o in CLAUDE_ACCOUNT_HARNESSES do if o != own do append(&order, o)
	for other in order {
		same := other == own
		if same && tab_accounts(harness).allow_nested do continue // Claude's own folders nest as before
		for o in claude_account_dirs(other) {
			if same && (o == d || fs_real(o) == rd) do continue
			if holds(d, rd, o) || holds(o, fs_real(o), d) do return fmt.tprintf("it is, is inside, or holds %s (%s)", claude_account_what(other), path_tilde(o))
		}
	}
	return ""
}

// The account (its label) whose config folder holds path, other than the environment's default
// ("" = none): a project, the main folder or the chats folder never goes there (every account
// folder is guarded like ~/.claude, so it would be locked out of the editor and Files). .Codex: a
// Codex home's.
claude_account_holding :: proc(path: string, harness: Harness) -> string {
	if path == "" do return ""
	rp := fs_real(path)
	for a in claude_accounts(harness) {
		if a.default do continue
		ra := fs_real(a.dir)
		if path == a.dir || rp == ra || within(path, a.dir) || within(rp, ra) do return a.label
	}
	return ""
}

agy_tab_holding :: proc(path: string, harness: Harness) -> string {return agy_account_holding(path)}

// A project, the main folder and Chats must stay outside guarded accounts.
account_holding_why :: proc(path: string) -> string {
	for h in Harness {
		a := &harness_spec(h).accounts
		if !a.supports_accounts do continue
		if label := a.holding_dir(path, h); label != "" {
			name := harness_short(h)
			return fmt.tprintf("that folder is inside the %s account %s's %s (Settings → %s accounts)", name, label, a.holding_noun, name)
		}
	}
	return ""
}

// ---- commands ----

COPILOT_NO_ACCOUNTS :: "Copilot tabs use your default COPILOT_HOME (multi-account UI is not supported yet)"

claude_account_apply :: proc(cmd: Command, caller: Caller) -> (r: Result, changed: bool) {
	heap := runtime.heap_allocator()
	defer if changed do claude_accounts_gen += 1
	#partial switch c in cmd {
	case Add_Claude_Account:
		if why := tab_accounts(c.harness).folder_refusal; why != "" do return fail(why), false
		agent_tab_harness_check(c.harness)
		d := clean_dir(strings.trim_space(c.dir))
		if d == "" do return fail("dir must be an absolute folder"), false
		if path_kind(d) != .Dir do return fail("no such folder"), false
		if why := claude_account_dir_refused(d, c.harness); why != "" do return fail(why), false
		for a in claude_accounts(c.harness) do if a.dir == d || fs_real(a.dir) == fs_real(d) do return fail(fmt.tprintf("already an account: %s", a.label)), false
		label := cut_utf8(strings.trim_space(one_line(c.label, context.temp_allocator)), CLAUDE_ACCOUNT_LABEL_MAX)
		if st := setting_of(d, c.harness); st != nil {
			st.removed = false
			st.added = true
			if label != "" {
				delete(st.label, heap)
				st.label = strings.clone(label, heap)
			}
		} else do append(settings_of(c.harness), Claude_Account_Setting{dir = strings.clone(d, heap), label = strings.clone(label, heap), added = true})
		settings_gen += 1
		return {ok = true}, true
	case Rename_Claude_Account:
		if why := tab_accounts(c.harness).folder_refusal; why != "" do return fail(why), false
		agent_tab_harness_check(c.harness)
		d, err := claude_account_resolve(c.account, c.harness)
		if err != "" || d == "" do return fail(err != "" ? err : "account is needed"), false
		label := cut_utf8(strings.trim_space(one_line(c.label, context.temp_allocator)), CLAUDE_ACCOUNT_LABEL_MAX)
		for a in claude_accounts(c.harness) do if a.dir != d && label != "" && strings.equal_fold(a.label, label) do return fail("another account has that name"), false
		st := setting_of(d, c.harness)
		if st == nil {
			list := settings_of(c.harness)
			append(list, Claude_Account_Setting{dir = strings.clone(d, heap)})
			st = &list^[len(list^) - 1]
		}
		delete(st.label, heap)
		st.label = strings.clone(label, heap)
		settings_gen += 1
		return {ok = true}, true
	case Remove_Claude_Account:
		if why := tab_accounts(c.harness).folder_refusal; why != "" do return fail(why), false
		agent_tab_harness_check(c.harness)
		d, err := claude_account_resolve(c.account, c.harness)
		if err != "" || d == "" do return fail(err != "" ? err : "account is needed"), false
		if why := project_harness_removal_refusal(c.harness, d); why != "" do return fail(why), false
		if d == env_default(c.harness) do return fail(fmt.tprintf("the default account stays (it is what `%s` uses in your shell)", harness_word(c.harness))), false
		if caller.kind != .Internal && (c.ask || c.confirm != "") {
			label := claude_account_label_now(d, c.harness)
			if label == "" do label = fs_display(d)
			question := fmt.tprintf("Remove %s from Deckhand? Its folder is untouched and stays guarded. You can add it again any time.", label)
			gr, go_on, ch := confirm_gate(Remove_Claude_Account{account = d, harness = c.harness}, .Settings_Write, caller, c.confirm, question, force_ask = true)
			if !go_on do return gr, ch
		}
		st := setting_of(d, c.harness)
		if st == nil {
			list := settings_of(c.harness)
			append(list, Claude_Account_Setting{dir = strings.clone(d, heap)})
			st = &list^[len(list^) - 1]
		}
		st.removed = true
		st.added = false
		for s in ([2]^string{claude_account_last_of(c.harness), chosen_of(c.harness)}) do if s^ == d {
			delete(s^, heap)
			s^ = ""
		}
		settings_gen += 1
		return {ok = true}, true
	case Set_Claude_Account_Default:
		if why := tab_accounts(c.harness).folder_refusal; why != "" do return fail(why), false
		agent_tab_harness_check(c.harness)
		d, err := claude_account_resolve(c.account, c.harness)
		if err != "" do return fail(err), false
		if d == env_default(c.harness) do d = "" // the environment's: follows CLAUDE_CONFIG_DIR (CODEX_HOME)
		chosen := chosen_of(c.harness)
		if d == chosen^ do return {ok = true}, false
		delete(chosen^, heap)
		chosen^ = strings.clone(d, heap)
		settings_gen += 1
		return {ok = true}, true
	}
	return fail("not an account command"), false
}

// The snapshot's accounts (no secrets: labels and folders): Claude's, then Codex's.
claude_accounts_json :: proc(b: ^strings.Builder) {
	for harness in CLAUDE_ACCOUNT_HARNESSES {
		fmt.sbprintf(b, `,"%s_accounts":[`, harness_word(harness))
		for a, i in claude_accounts(harness) {
			if i > 0 do strings.write_byte(b, ',')
			strings.write_string(b, `{"label":`)
			json_quote(b, a.label)
			strings.write_string(b, `,"dir":`)
			json_quote(b, a.dir)
			fmt.sbprintf(b, `,"source":"%s"`, enum_wire_name(a.source))
			if a.default do strings.write_string(b, `,"default":true`)
			if a.chosen do strings.write_string(b, `,"chosen":true`)
			strings.write_byte(b, '}')
		}
		strings.write_byte(b, ']')
	}
}

// ---- the folder name Claude Code gives a project ----

CLAUDE_SLUG_MAX :: 200

// Claude Code's folder name under <config>/projects/ for a working folder (verified against
// Claude Code 2.1.317's own function, never by running it): every UTF-16 code unit that is not
// an ASCII letter or digit becomes "-" (so a character outside the BMP makes two); longer than
// 200: its first 200, "-", and the base-36 absolute value of the path's 32-bit string hash
// (h = h*31 + unit, over the UTF-16 units). Claude normalises the path to NFC first (a
// decomposed path counts its combining marks: claude_found matches those by the transcript's
// cwd). Lossy: never turned back into a path.
claude_project_slug :: proc(path: string, allocator := context.temp_allocator) -> string {
	b := strings.builder_make(context.temp_allocator)
	h: i32 = 0
	unit :: proc(h: ^i32, u: u32) {h^ = h^ * 31 + i32(u)}
	for i := 0; i < len(path); {
		r, w := utf8.decode_rune_in_string(path[i:])
		if r == utf8.RUNE_ERROR && w <= 1 {
			strings.write_byte(&b, '-') // an invalid byte: one replacement character
			unit(&h, 0xFFFD)
			i += 1
			continue
		}
		switch {
		case r >= 'a' && r <= 'z', r >= 'A' && r <= 'Z', r >= '0' && r <= '9':
			strings.write_byte(&b, u8(r))
			unit(&h, u32(r))
		case r >= 0x10000:
			strings.write_string(&b, "--")
			v := u32(r) - 0x10000
			unit(&h, 0xD800 + (v >> 10))
			unit(&h, 0xDC00 + (v & 0x3FF))
		case:
			strings.write_byte(&b, '-')
			unit(&h, u32(r))
		}
		i += w
	}
	s := strings.to_string(b)
	if len(s) <= CLAUDE_SLUG_MAX do return strings.clone(s, allocator)
	n := abs(i64(h))
	digits := "0123456789abcdefghijklmnopqrstuvwxyz"
	buf: [16]u8
	k := len(buf)
	if n == 0 {
		k -= 1
		buf[k] = '0'
	}
	for n > 0 {
		k -= 1
		buf[k] = digits[n % 36]
		n /= 36
	}
	return strings.concatenate({s[:CLAUDE_SLUG_MAX], "-", string(buf[k:])}, allocator)
}

// CLAUDE_CODE_PROJECT_DIR_NAME as Claude Code honours it (2.1.317): only while CLAUDE_CONFIG_DIR
// is set for it, and only a name of 1-64 letters, digits, '-' or '_' (not a Windows device
// name). Every project of such a process keeps its transcripts in that one folder. Temp; "" =
// none for that account.
claude_project_dir_override :: proc(account: string) -> string {
	v, _ := env_lookup(child_base_env(), "CLAUDE_CODE_PROJECT_DIR_NAME")
	if v == "" || len(v) > 64 do return ""
	for ch in transmute([]u8)v do if !(ch >= 'a' && ch <= 'z' || ch >= 'A' && ch <= 'Z' || ch >= '0' && ch <= '9' || ch == '-' || ch == '_') do return ""
	switch strings.to_lower(v, context.temp_allocator) {
	case "con", "prn", "aux", "nul": return ""
	}
	low := strings.to_lower(v, context.temp_allocator)
	if len(low) == 4 && (strings.has_prefix(low, "com") || strings.has_prefix(low, "lpt")) && low[3] >= '0' && low[3] <= '9' do return ""
	// set for claude: another account's, or the default's when the environment names it
	// ~/.claude runs with CLAUDE_CONFIG_DIR unset (as the default, or as another account); every
	// other account's folder is CLAUDE_CONFIG_DIR
	if claude_account_dir(account, .Claude) == claude_home_config() do return ""
	return strings.clone(v, context.temp_allocator)
}

when ODIN_TEST {
	// Pure read-only structural invariant over an already-resolved Claude/Codex account list and
	// the persisted account settings table. Zero disk I/O; temp_allocator scratch only.
	claude_accounts_check :: proc(accts: []Claude_Account, harness: Harness) -> string {
		list := settings_of(harness)^
		if len(list) > 64 do return "account settings exceed 64 cap"
		seen_set := make(map[string]bool, len(list), context.temp_allocator)
		removed_dirs := make(map[string]bool, len(list), context.temp_allocator)
		for s in list {
			if s.dir == "" || !filepath.is_abs(s.dir) do return "account setting dir is not absolute"
			if clean_dir(s.dir) != s.dir do return "account setting dir is not clean"
			if seen_set[s.dir] do return "duplicate account setting dir"
			seen_set[s.dir] = true
			if s.added && s.removed do return "account setting cannot be both added and removed"
			if len(s.label) > CLAUDE_ACCOUNT_LABEL_MAX do return "account setting label exceeds max"
			if strings.contains_any(s.label, "\r\n") do return "account setting label has line break"
			if s.removed do removed_dirs[s.dir] = true
		}
		if ch := chosen_of(harness)^; ch != "" && (!filepath.is_abs(ch) || clean_dir(ch) != ch) {
			return "chosen default account dir is not clean absolute"
		}
		if last := claude_account_last_of(harness)^; last != "" && (!filepath.is_abs(last) || clean_dir(last) != last) {
			return "last used account dir is not clean absolute"
		}
		if len(accts) == 0 do return ""
		if !accts[0].default || accts[0].source != .Default do return "first account must be default"
		def_n, chosen_n := 0, 0
		seen_dir := make(map[string]bool, len(accts), context.temp_allocator)
		chosen_setting := chosen_of(harness)^
		chosen_present := false
		for a, i in accts {
			if a.label == "" do return "account has empty label"
			if a.dir == "" || !filepath.is_abs(a.dir) || clean_dir(a.dir) != a.dir do return "account dir is not clean absolute"
			if seen_dir[a.dir] do return "duplicate account dir"
			seen_dir[a.dir] = true
			if a.default {
				def_n += 1
				if i != 0 do return "default account must be index 0"
			}
			if a.chosen do chosen_n += 1
			if i > 0 && removed_dirs[a.dir] do return "removed non-default account still listed"
			if harness == .Codex && a.source == .Found do return "codex account cannot have Found source"
			if harness == .Codex && a.dir == "/" do return "codex account dir cannot be root"
			if i > 0 && chosen_setting != "" && a.dir == chosen_setting {
				chosen_present = true
				if !a.chosen do return "chosen_of setting present in accounts but not marked chosen"
			}
		}
		if def_n != 1 do return "must have exactly one default account"
		if chosen_n != 1 do return "must have exactly one chosen account"
		if !chosen_present && !accts[0].chosen do return "fallback chosen account must be default"
		return ""
	}

	// Pure read-only check of the cached accounts list & settings without triggering disk I/O.
	// When the cache entry is lazily invalidated (stale key awaiting rebuild on next claude_accounts
	// call), validate settings only (passing nil) rather than false-failing against stale cached slices.
	claude_accounts_cache_check :: proc(harness: Harness) -> string {
		c := &accounts_cache[agent_tab_harness(harness)]
		list := settings_of(harness)
		fresh := c.ok && c.key.gen == claude_accounts_gen && c.key.settings == raw_data(list^) && c.key.n == len(list^) && c.key.chosen == chosen_of(harness)^
		return claude_accounts_check(fresh ? c.list[:] : nil, harness)
	}
}
