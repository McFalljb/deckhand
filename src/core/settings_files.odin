package core

// Settings as files: the rows of the Settings page (ui_settings_page.odin; ⌘,, the gear's All
// settings…, the palette), in fixed groups that settings_registry.odin puts in its sections and
// cards (the page opens or creates the files, never edits them):
//
//   pi (global)   the agent folder's settings files, by an allowlist
//                 (SETTINGS_PI_FILES; the instructions file by the name pi
//                 reads) and the folders prompts/, skills/, extensions/, themes/
//                 (SETTINGS_FOLDERS), which open like the Files tab's.
//                 Nothing else of the agent folder shows: not sessions/,
//                 npm/, git/, bin/, logs or pi's sign-ins.
//   This project  the session on screen's project (none for Chats): the
//                 contents of its .pi/ folder and its instructions file; a
//                 missing .pi/settings.json or instructions file is dimmed
//                 with a Create button (made only on that click, never over
//                 a file: O_EXCL)
//   Extensions    each extension's config file(s) and its folder
//   Codex         its home's config by codex.odin's allowlist (CODEX_CONFIG_FILES,
//                 CODEX_CONFIG_FOLDERS), once Codex is installed, and its hooks
//                 read-only (CODEX_VIEW_*: codex_view_only); never its state
//
// A click opens a file in an editor tab of the session on screen (a preview,
// as in the Files tab). Nothing here edits settings: the editor does, with
// two guards:
//
//   - credential files (pi's sign-ins, secret-looking names in the agent dir: by name, not mode)
//     are never shown, also not inside an opened folder, and the
//     editor refuses to open them at all (settings_credential;
//     editor_commands.odin, editor_file.odin)
//   - a JSON settings file pi reads (settings_json_kind) is saved only when
//     pi can read it; the error says the line and column (Save_File)
//
// The row menu renames and deletes only inside prompts/, skills/, themes/,
// extensions/ (settings_editable) and a project's .pi/, never pi's own
// config files. The agent folder is outside every project, so it is not
// watched (watching is recursive): settings_poll looks at the shown folders'
// times every EDITOR_POLL while the tab shows. After a pi settings file is
// saved, the hot-reload bar (reload.odin, ui_reload.odin) offers to reload
// the running pi tabs (pi reads its settings at start or on /reload).

import "core:encoding/json"
import jg "../jsonguard"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "base:runtime"
import "core:mem/virtual"
import "core:slice"
import "core:strconv"
import "core:strings"
import "core:sys/posix"
import "core:time"

// pi's agent directory: PI_CODING_AGENT_DIR, else ~/.pi/agent. As pi reads it (getAgentDir,
// expandTildePath): "~" is the home folder, "~/x" under it; a relative one (pi would take it from
// its cwd, which differs per tab) falls back to ~/.pi/agent.
pi_agent_dir :: proc() -> string {
	home := os.get_env("HOME", context.temp_allocator)
	d := os.get_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	if d == "~" do d = home
	else if strings.has_prefix(d, "~/") do d = strings.concatenate({strings.trim_right(home, "/"), d[1:]}, context.temp_allocator)
	if d != "" && strings.has_prefix(d, "/") do return d
	return strings.concatenate({home, "/.pi/agent"}, context.temp_allocator)
}

CREDENTIAL_REFUSED :: "credentials file: managed by pi (/login), not opened"

// pi's sign-in files at the agent dir's top (pi 1.5.2): its providers' keys and OAuth tokens
// (auth.json; oauth.json, the older file pi still migrates from), its MCP servers' OAuth state
// (mcp-auth.json, pi's mcp extension), the model store's (models-store.json). cursor-sdk*.json and
// intercom/ are matched apart.
@(private = "file")
PI_SIGN_IN_FILES :: [?]string{"auth.json", "oauth.json", "mcp-auth.json", "models-store.json"}

// A file Deckhand never lists, reads or opens: pi's sign-ins (PI_SIGN_IN_FILES, cursor-sdk*.json,
// intercom/), any file in the agent dir (any depth) whose name looks like a secret
// (secret_looking_name), Claude's and Codex's sign-ins and state, and any other name for pi's
// sign-in files (a symlink, a hard link: the same device and inode). By name, never by the file's
// mode: a umask of 077 makes every file 0600, and the user's own extensions, prompts and
// settings are theirs to see. Names match in any case (AUTH.JSON is auth.json on a volume that
// ignores case). A project's .env is an ordinary file: whoever can open it here can run a shell in
// the project anyway.
// ids: credential_ids() when checking many paths (nil: read now).
settings_credential :: proc(path: string, ids: []Cred_Id = nil) -> bool {
	if path == "" do return false
	clean, _ := filepath.clean(path, context.temp_allocator)
	if credential_path(clean) do return true
	// Most FSEvents already carry the real path. Check a distinct symlink target,
	// but don't resolve every provider's protected folders twice for the same name.
	if real := fs_real(clean); real != clean && credential_path(real) do return true
	if k, st := path_stat(clean); k == .File do return credential_inode(st.dev, st.inode, ids)
	return false
}

// settings_credential by the path as written only (not where it leads now): a name about to be
// given (rename_path's target, which on a volume that ignores case may still lead to the old one).
settings_credential_name :: proc(path: string) -> bool {
	if path == "" do return false
	clean, _ := filepath.clean(path, context.temp_allocator)
	return credential_path(clean)
}

@(private = "file")
credential_path :: proc(p: string) -> bool {
	lp := strings.to_lower(p, context.temp_allocator)
	for ad in ([2]string{pi_agent_dir(), fs_real(pi_agent_dir())}) {
		ad := strings.to_lower(strings.trim_right(ad, "/"), context.temp_allocator)
		if ad == "" || !strings.has_prefix(lp, strings.concatenate({ad, "/"}, context.temp_allocator)) do continue
		rel := lp[len(ad) + 1:]
		if rel == "intercom" || strings.has_prefix(rel, "intercom/") do return true
		if !strings.contains(rel, "/") {
			for f in PI_SIGN_IN_FILES do if rel == f do return true
			if strings.has_prefix(rel, "cursor-sdk") && strings.has_suffix(rel, ".json") do return true
		}
		// every part of the path below it: a folder for secrets protects what is inside it
		parts := strings.split(rel, "/", context.temp_allocator)
		for part, i in parts {
			if i == len(parts) - 1 ? secret_looking_name(part) : secret_folder(part) do return true
		}
	}
	// Claude Code's credentials, account state, transcripts (claude_reload.odin); Codex's sign-in,
	// sessions/ transcripts and state (codex.odin)
	// agy's sign-ins, conversations and state in every Antigravity profile (agy_accounts.odin)
	// Copilot's credentials, MCP secrets, session-state and state (copilot.odin)
	return claude_credential(p) || codex_credential(p) || agy_credential(p) || copilot_credential(p) || web_push_credential(p)
}

// Folders (names in lower case) whose files are secrets: named for them, or where tools keep
// theirs (.git/: its config may hold a token in a remote's URL).
@(private = "file")
SECRET_FOLDERS :: [?]string{"credential", "credentials", "secret", "secrets", "token", "tokens", ".secret", ".secrets", ".ssh", ".gnupg", ".aws", ".azure", ".docker", ".kube", ".git", ".password-store"}

// Dotfiles (lower case) that hold secrets: .env and .env.*, and the tools' credential files.
@(private = "file")
SECRET_DOTFILES :: [?]string{".npmrc", ".netrc", ".pypirc", ".git-credentials", ".pgpass", ".htpasswd", ".dockercfg", ".s3cfg", ".boto"}

// Extensions (lower case) of data files: there a name with token, secret or credential is taken for
// one. In code or docs (.ts, .js, .md, .py...) such a name is about them, not one.
@(private = "file")
DATA_EXTENSIONS :: [?]string{"", ".json", ".jsonl", ".txt", ".yaml", ".yml", ".toml", ".ini", ".env", ".conf", ".cfg"}

@(private = "package")
secret_folder :: proc(name: string) -> bool {
	for f in SECRET_FOLDERS do if name == f do return true
	return false
}

// A file name (lower case) that looks like it holds a secret: .env or .env.*, a known credential
// dotfile (SECRET_DOTFILES), a data file whose name says token, secret or credential, a key or
// certificate (.key, .pem, .p12), an SSH key (id_rsa, id_ed25519...).
@(private = "package")
secret_looking_name :: proc(name: string) -> bool {
	if name == ".env" || strings.has_prefix(name, ".env.") do return true
	for f in SECRET_DOTFILES do if name == f do return true
	if strings.has_prefix(name, "id_") do return true
	for ext in ([]string{".key", ".pem", ".p12"}) do if strings.has_suffix(name, ext) do return true
	ext := strings.has_prefix(name, ".") && strings.count(name, ".") == 1 ? "" : filepath.ext(name)
	data := false
	for e in DATA_EXTENSIONS do if ext == e do data = true
	if !data do return false
	for w in ([]string{"token", "secret", "credential"}) do if strings.contains(name, w) do return true
	return false
}

// After an open: the file open on fd is a credential, by its device and inode (credential_inode)
// or by its real path now (fd_real_path, then the name rule): what a symlink swapped in between a
// path's check and its open leads to. dev, inode: the open file's (fstat).
credential_fd :: proc(fd: posix.FD, dev, inode: u64) -> bool {
	if credential_inode(dev, inode) do return true
	return credential_open(fd_real_path(fd), 0, 0)
}

// credential_fd for a file whose real path, device and inode were seen when it was open (the
// control plane's snapshot, fsnap.odin). real "" = unknown; dev and inode 0 = not checked again.
credential_open :: proc(real: string, dev, inode: u64) -> bool {
	if (dev != 0 || inode != 0) && credential_inode(dev, inode) do return true
	return real != "" && (credential_path(real) || credential_path(fs_real(real)))
}

Cred_Id :: struct {
	dev, inode: u64,
}

// The device and inode of each of pi's sign-in files now.
credential_ids :: proc() -> []Cred_Id {
	out := make([dynamic]Cred_Id, context.temp_allocator)
	ad := pi_agent_dir()
	add :: proc(out: ^[dynamic]Cred_Id, p: string) {
		if k, st := path_stat(p); k == .File do append(out, Cred_Id{st.dev, st.inode})
	}
	for f in PI_SIGN_IN_FILES do add(&out, fmt.tprintf("%s/%s", ad, f))
	for p in claude_credential_files() do add(&out, p) // .credentials.json, .claude.json
	for p in codex_credential_files() do add(&out, p) // Codex's auth.json (codex.odin)
	for p in agy_credential_files() do add(&out, p) // agy's saved sign-ins (agy_accounts.odin)
	for p in copilot_credential_files() do add(&out, p) // Copilot's config/providers/mcp-config (copilot.odin)
	for p in web_push_credential_files() do add(&out, p) // Web Push VAPID private key and subscriptions (web_push.odin)
	for dir in ([2]string{ad, fmt.tprintf("%s/intercom", ad)}) {
		entries, ok := fsnap_list(dir)
		if !ok do continue
		for e in entries {
			if dir == ad && !(strings.has_prefix(e.name, "cursor-sdk") && strings.has_suffix(e.name, ".json")) do continue
			add(&out, fmt.tprintf("%s/%s", dir, e.name))
		}
	}
	return out[:]
}

// The device and inode of a file opened or about to be: one of pi's
// sign-in files under another name (disk_read checks the open file, so a
// swap after the path check is caught too). ids: as settings_credential.
credential_inode :: proc(dev, inode: u64, ids: []Cred_Id = nil) -> bool {
	list := ids
	if list == nil do list = credential_ids()
	for c in list do if c.dev == dev && c.inode == inode do return true
	return false
}

// Thread-safe, read-only snapshot of credential directories, files, and sign-in
// inodes. Built once on the main thread (credential_snapshot) and queried on
// background worker threads via credential_path_snap with zero global reads.
// Pass a job-owned Credential_Mark_Cache so per-directory folder-marker stats
// (.credentials.json/.claude.json and AGY_GUARD_MARKS) happen at most once per
// unique directory without touching global mark caches.
Credential_Snapshot :: struct {
	home:                      string,
	real_home:                 string,
	pi_agent_dirs:             [dynamic]string, // lowercase, trimmed
	claude_dirs:               [dynamic]string, // trimmed
	codex_dirs:                [dynamic]string, // trimmed
	codex_auth_files:          [dynamic]string,
	agy_dirs:                  [dynamic]string, // trimmed
	agy_profiles_root:         string,
	agy_profiles_root_real:    string,
	copilot_dirs:              [dynamic]string, // lowercase, trimmed
	copilot_sensitive_files:   [dynamic]string, // lowercase
	copilot_sensitive_folders: [dynamic]string, // lowercase, trimmed
	ids:                       []Cred_Id,
}

credential_snapshot :: proc(allocator := context.allocator) -> Credential_Snapshot {
	snap: Credential_Snapshot
	snap.pi_agent_dirs.allocator = allocator
	snap.claude_dirs.allocator = allocator
	snap.codex_dirs.allocator = allocator
	snap.codex_auth_files.allocator = allocator
	snap.agy_dirs.allocator = allocator
	snap.copilot_dirs.allocator = allocator
	snap.copilot_sensitive_files.allocator = allocator
	snap.copilot_sensitive_folders.allocator = allocator

	add_uniq :: proc(list: ^[dynamic]string, val: string, lower: bool, alloc: runtime.Allocator) {
		v := strings.trim_right(val, "/")
		if v == "" do return
		if lower do v = strings.to_lower(v, context.temp_allocator)
		for existing in list do if existing == v do return
		append(list, strings.clone(v, alloc))
	}

	home := strings.trim_right(os.get_env("HOME", context.temp_allocator), "/")
	snap.home = strings.clone(home, allocator)
	snap.real_home = strings.clone(strings.trim_right(fs_real(home), "/"), allocator)

	// Pi agent dir (both logical and real paths, lowercased)
	ad := pi_agent_dir()
	add_uniq(&snap.pi_agent_dirs, ad, true, allocator)
	add_uniq(&snap.pi_agent_dirs, fs_real(ad), true, allocator)

	// Claude config dirs
	for cfg in claude_config_dirs() {
		add_uniq(&snap.claude_dirs, cfg, false, allocator)
		add_uniq(&snap.claude_dirs, fs_real(cfg), false, allocator)
	}

	// Codex dirs and auth.json
	if a := codex_auth_file(); a != "" {
		add_uniq(&snap.codex_auth_files, a, false, allocator)
		add_uniq(&snap.codex_auth_files, fs_real(a), false, allocator)
	}
	for ch in claude_account_dirs(harness = .Codex) {
		add_uniq(&snap.codex_dirs, ch, false, allocator)
		add_uniq(&snap.codex_dirs, fs_real(ch), false, allocator)
	}

	// Agy profile dirs & profiles root
	apr := strings.trim_right(agy_profiles_root(), "/")
	snap.agy_profiles_root = strings.clone(apr, allocator)
	snap.agy_profiles_root_real = strings.clone(strings.trim_right(fs_real(apr), "/"), allocator)
	for ap in agy_profile_dirs() {
		add_uniq(&snap.agy_dirs, ap, false, allocator)
		add_uniq(&snap.agy_dirs, fs_real(ap), false, allocator)
	}

	// Copilot dirs & COPILOT_HOME sensitive files/folders (lowercased for APFS parity)
	if h, ok := child_home_setting(.Copilot); ok && filepath.is_abs(h) {
		ch, _ := filepath.clean(h, context.temp_allocator)
		base := strings.trim_right(ch, "/")
		for f in COPILOT_SENSITIVE_FILES {
			a := strings.concatenate({base, "/", f}, context.temp_allocator)
			add_uniq(&snap.copilot_sensitive_files, a, true, allocator)
			add_uniq(&snap.copilot_sensitive_files, fs_real(a), true, allocator)
		}
		for d in COPILOT_SENSITIVE_FOLDERS {
			a := strings.concatenate({base, "/", d}, context.temp_allocator)
			add_uniq(&snap.copilot_sensitive_folders, a, true, allocator)
			add_uniq(&snap.copilot_sensitive_folders, fs_real(a), true, allocator)
		}
	}
	for dir in copilot_dirs() {
		add_uniq(&snap.copilot_dirs, dir, true, allocator)
		add_uniq(&snap.copilot_dirs, fs_real(dir), true, allocator)
	}

	// Sign-in file device+inode snapshot
	creds := credential_ids()
	snap.ids = make([]Cred_Id, len(creds), allocator)
	copy(snap.ids, creds)
	return snap
}

credential_snapshot_free :: proc(snap: ^Credential_Snapshot, allocator := context.allocator) {
	free_list :: proc(list: ^[dynamic]string, alloc: runtime.Allocator) {
		for s in list do delete(s, alloc)
		delete(list^)
	}
	delete(snap.home, allocator)
	delete(snap.real_home, allocator)
	free_list(&snap.pi_agent_dirs, allocator)
	free_list(&snap.claude_dirs, allocator)
	free_list(&snap.codex_dirs, allocator)
	free_list(&snap.codex_auth_files, allocator)
	free_list(&snap.agy_dirs, allocator)
	delete(snap.agy_profiles_root, allocator)
	delete(snap.agy_profiles_root_real, allocator)
	free_list(&snap.copilot_dirs, allocator)
	free_list(&snap.copilot_sensitive_files, allocator)
	free_list(&snap.copilot_sensitive_folders, allocator)
	delete(snap.ids, allocator)
	snap^ = {}
}

// Job-owned, thread-safe per-directory folder-marker cache for credential_path_snap.
// Avoids touching the main-thread global mark maps in claude_reload.odin / agy_accounts.odin.
Credential_Mark_Cache :: struct {
	dirs:      map[string]u8,
	allocator: runtime.Allocator,
}

@(private = "file")
CRED_MARK_CLAUDE :: u8(1 << 0)
@(private = "file")
CRED_MARK_AGY :: u8(1 << 1)

credential_mark_cache_init :: proc(allocator := context.allocator) -> Credential_Mark_Cache {
	return Credential_Mark_Cache{
		dirs      = make(map[string]u8, 64, allocator),
		allocator = allocator,
	}
}

credential_mark_cache_free :: proc(cache: ^Credential_Mark_Cache) {
	if cache == nil do return
	alloc := cache.allocator.procedure != nil ? cache.allocator : context.allocator
	for k in cache.dirs do delete(k, alloc)
	delete(cache.dirs)
	cache^ = {}
}

@(private = "file")
cred_dir_marks :: proc(cache: ^Credential_Mark_Cache, d: string) -> u8 {
	if bits, ok := cache.dirs[d]; ok do return bits
	bits: u8 = 0
	if claude_dir_marked(d) do bits |= CRED_MARK_CLAUDE
	if agy_profile_guarded(d) do bits |= CRED_MARK_AGY
	alloc := cache.allocator.procedure != nil ? cache.allocator : context.allocator
	if cache.dirs == nil {
		cache.allocator = alloc
		cache.dirs = make(map[string]u8, 64, alloc)
	}
	if len(cache.dirs) < 16384 {
		cache.dirs[strings.clone(d, alloc)] = bits
	}
	return bits
}

@(private = "file")
cred_claude_marked :: proc(d: string, marks: ^Credential_Mark_Cache) -> bool {
	if marks == nil do return claude_dir_marked(d)
	return (cred_dir_marks(marks, d) & CRED_MARK_CLAUDE) != 0
}

@(private = "file")
cred_agy_marked :: proc(d: string, marks: ^Credential_Mark_Cache) -> bool {
	if marks == nil do return agy_profile_guarded(d)
	return (cred_dir_marks(marks, d) & CRED_MARK_AGY) != 0
}

// Thread-safe credential path check against a Credential_Snapshot (zero global reads).
// Mirrors settings_credential_name (pi, Claude, Codex, Agy, Copilot), including the
// parent-directory folder-marker walks of claude_credential and agy_credential.
// When marks is non-nil, each directory's marker stat is cached once per job.
credential_path_snap :: proc(path: string, snap: ^Credential_Snapshot, marks: ^Credential_Mark_Cache = nil) -> bool {
	if path == "" || snap == nil do return false
	clean, _ := filepath.clean(path, context.temp_allocator)
	lp := strings.to_lower(clean, context.temp_allocator)
	base := filepath.base(clean)
	lbase := strings.to_lower(base, context.temp_allocator)

	snap_under :: proc(p, dir: string) -> bool {
		return dir != "" && len(p) > len(dir) && strings.has_prefix(p, dir) && p[len(dir)] == '/'
	}
	home_or_above :: proc(d, home, real_home: string) -> bool {
		if d == "" || d == "/" || d == "." do return true
		for h in ([2]string{home, real_home}) {
			if h != "" && (d == h || snap_under(h, d)) do return true
		}
		return false
	}

	// 1) Pi agent dir rules (mirrors credential_path)
	for ad in snap.pi_agent_dirs {
		if !snap_under(lp, ad) do continue
		rel := lp[len(ad) + 1:]
		if rel == "intercom" || strings.has_prefix(rel, "intercom/") do return true
		if strings.index_byte(rel, '/') < 0 {
			for f in PI_SIGN_IN_FILES do if rel == f do return true
			if strings.has_prefix(rel, "cursor-sdk") && strings.has_suffix(rel, ".json") do return true
		}
		parts := strings.split(rel, "/", context.temp_allocator)
		for part, i in parts {
			if i == len(parts) - 1 ? secret_looking_name(part) : secret_folder(part) do return true
		}
	}

	// 2) Claude Code rules (mirrors claude_credential, including parent-dir marker walk)
	if lbase == ".credentials.json" || lbase == ".claude.json" || strings.has_prefix(lbase, ".claude.json.") do return true
	claude_matched := false
	for c in snap.claude_dirs {
		if home_or_above(c, snap.home, snap.real_home) || !snap_under(clean, c) do continue
		if !claude_config_entry(clean, c) do return true
		claude_matched = true
		break
	}
	if !claude_matched {
		for d := filepath.dir(clean); !home_or_above(d, snap.home, snap.real_home); {
			if !user_home_dir(d) && cred_claude_marked(d, marks) {
				if !claude_config_entry(clean, d) do return true
				break
			}
			next := filepath.dir(d)
			if next == d do break
			d = next
		}
	}

	// 3) Codex rules (mirrors codex_credential)
	if strings.equal_fold(base, "auth.json") && strings.equal_fold(filepath.base(filepath.dir(clean)), ".codex") do return true
	for af in snap.codex_auth_files {
		if af != "" && clean == af do return true
	}
	for c in snap.codex_dirs {
		if !snap_under(clean, c) do continue
		first, _, rest := strings.partition(clean[len(c) + 1:], "/")
		allowed := false
		for f in CODEX_CONFIG_FOLDERS do if first == f do allowed = true
		if !allowed && rest == "" do for f in CODEX_CONFIG_FILES do if first == f do allowed = true
		for f in CODEX_VIEW_FOLDERS do if first == f do allowed = true
		if !allowed && rest == "" do for f in CODEX_VIEW_FILES do if first == f do allowed = true
		if !allowed do return true
	}

	// 4) Antigravity / agy rules (mirrors agy_credential, including parent-dir marker walk)
	for f in ([3]string{"acp_token.json", "oauth_creds.json", "google_accounts.json"}) {
		if strings.equal_fold(base, f) do return true
	}
	for c in snap.agy_dirs {
		if home_or_above(c, snap.home, snap.real_home) || !snap_under(clean, c) do continue
		if (snap.agy_profiles_root != "" && c == snap.agy_profiles_root) || (snap.agy_profiles_root_real != "" && c == snap.agy_profiles_root_real) do return true
		if !agy_config_entry(clean, c) do return true
	}
	for d := filepath.dir(clean); !home_or_above(d, snap.home, snap.real_home); {
		if !user_home_dir(d) && cred_agy_marked(d, marks) && !agy_config_entry(clean, d) do return true
		next := filepath.dir(d)
		if next == d do break
		d = next
	}

	// 5) Copilot rules (mirrors copilot_credential, case-insensitive)
	for f in snap.copilot_sensitive_files {
		if f != "" && lp == f do return true
	}
	for d in snap.copilot_sensitive_folders {
		if d != "" && (lp == d || snap_under(lp, d)) do return true
	}
	for c in snap.copilot_dirs {
		if !snap_under(lp, c) do continue
		first, _, rest := strings.partition(lp[len(c) + 1:], "/")
		allowed := false
		for f in COPILOT_CONFIG_FOLDERS do if first == f do allowed = true
		if !allowed && rest == "" do for f in COPILOT_CONFIG_FILES do if first == f do allowed = true
		if !allowed do return true
	}

	return false
}

// ---- the list ----

Settings_File_Kind :: enum u8 {
	File,
	Folder, // opens in the tree
}

Settings_File_Row :: struct {
	group:  string, // "pi", "project", "ext"
	label:  string,
	detail: string, // what it is
	path:   string,
	kind:   Settings_File_Kind,
	exists: bool,
	create: bool, // missing: a Create button makes it (a project's files)
	seed:   string, // what Create writes
	pi:     bool, // pi reads it at start: saving it shows the hot-reload bar (reload.odin)
	button: string, // not a file: a setting shown as text (note) with this button (ATLAS_MODEL_ROW)
	reset:  bool, // a folder row (folders.odin): a Reset button (back to the default)
	reveal: bool, // a folder row: a Reveal in Finder button
	remove: bool, // a Claude account's row (claude_accounts.odin): a Remove button
	make_default: bool, // a Claude account's row: a Make default button
}

// The Settings tab's Claude accounts group (claude_accounts.odin): an account's row is
// CLAUDE_ACCOUNT_ROW + its folder (Rename…, Remove); the last row adds one (a folder picker).
CLAUDE_ACCOUNT_ROW :: "deckhand:claude-account:"
CLAUDE_ACCOUNT_ADD_ROW :: "deckhand:claude-account-add"
CLAUDE_ACCOUNT_SCAN_ROW :: "deckhand:claude-account-scan"
CLAUDE_ACCOUNT_MORE_ROW :: "deckhand:claude-account-more"
// The Codex accounts group's (claude_accounts.odin with harness .Codex): an account's row, Add account….
CODEX_ACCOUNT_ROW :: "deckhand:codex-account:"
CODEX_ACCOUNT_ADD_ROW :: "deckhand:codex-account-add"


// The Settings tab's Atlas group: its model is a row that is no file; its
// button opens pi's model selector in Atlas's terminal.
ATLAS_MODEL_ROW :: "deckhand:atlas-model"

// The Claude Code group's default flags for new tabs (Set_Claude_Default_Flags): the setting's
// row (what is on), the flag's toggle row and its warning line.
CLAUDE_FLAGS_HEAD_ROW :: "deckhand:claude-default-flags-head"
CLAUDE_FLAGS_ROW :: "deckhand:claude-default-flags"
CLAUDE_FLAGS_WARN_ROW :: "deckhand:claude-default-flags-warning"

// The Claude Code card's read-only lists (claude_lists.odin): a plugin of enabledPlugins is
// CLAUDE_PLUGIN_ROW + its account's folder + "|" + its id, a user MCP server CLAUDE_MCP_ROW + the
// folder + "|" + its name. No button: Claude Code's /plugin and `claude mcp` change them.
CLAUDE_PLUGIN_ROW :: "deckhand:claude-plugin:"
CLAUDE_MCP_ROW :: "deckhand:claude-mcp:"
// The Codex card's read-only list of installed plugins (codex_plugins.odin: folder names only):
// CODEX_PLUGIN_ROW + its Codex home + "|" + "<plugin>@<marketplace>". No button.
CODEX_PLUGIN_ROW :: "deckhand:codex-plugin:"

// The Machines group (machines.odin; Settings › Machines over SSH on, or other
// machines allowed in): a machine's row is MACHINE_ROW + its number (Connect / Take back, Remove);
// then a row adds one, and the last allows other machines to connect to this one (the hub door).
MACHINE_ROW :: "deckhand:machine:"
MACHINE_ADD_ROW :: "deckhand:machine-add"
MACHINE_REACH_ROW :: "deckhand:machine-reachable"
MACHINE_SSH_ROW :: "deckhand:machine-ssh" // Machines over SSH is off: Turn on
// Its coding agents (its core's checklist, read-only here): MACHINE_CHECK_ROW + no + ":" + item id,
// with Copy (the command, run in a shell tab there).
MACHINE_CHECK_ROW :: "deckhand:machine-check:"

// Web access (web.odin): the switch, the listen address, Pair a browser… and each paired browser
// (WEB_DEVICE_ROW + its id: Revoke).
WEB_ACCESS_ROW :: "deckhand:web-access"
WEB_LISTEN_ROW :: "deckhand:web-listen"
WEB_PAIR_ROW :: "deckhand:web-pair"
WEB_DEVICE_ROW :: "deckhand:web-device:"
WEB_PLAIN_HTTP_NOTE :: "Plain HTTP: use it over Tailscale, a VPN or an HTTPS proxy"

@(private = "file")
web_settings_rows :: proc(out: ^[dynamic]Settings_File_Row) {
	on := state.settings.web_access
	w := state.live.web
	detail := "off · a browser you pair acts as you on this machine"
	if on do detail = w.listening ? fmt.tprintf("ON · listening on %s", w.address) : w.error != "" ? fmt.tprintf("ON · cannot listen: %s", w.error) : "ON"
	append(out, Settings_File_Row{group = "machines", exists = true, label = "Web access", detail = detail, path = WEB_ACCESS_ROW, button = on ? "Turn off" : "Turn on…"})
	append(out, Settings_File_Row{group = "machines", exists = true, label = "Listen address", detail = fmt.tprintf("%s · %s", web_listen_address(), WEB_PLAIN_HTTP_NOTE), path = WEB_LISTEN_ROW, button = "Change…"})
	if !on do return
	append(out, Settings_File_Row{group = "machines", exists = true, label = "Pair a browser…", detail = "A one-time code to type in the browser", path = WEB_PAIR_ROW, button = "Pair…"})
	for d in w.devices {
		append(out, Settings_File_Row{group = "machines", exists = true, label = d.name, detail = fmt.tprintf("paired %s · last seen %s%s", web_day(d.paired), web_day(d.last_seen), d.linked ? " · viewing now" : ""), path = strings.concatenate({WEB_DEVICE_ROW, d.id}, context.temp_allocator), button = "Revoke"})
	}
}

// A unix time as a day (temp): 2026-11-16.
web_day :: proc(unix: i64) -> string {
	if unix <= 0 do return "never"
	y, m, d := time.date(time.unix(unix, 0))
	return fmt.tprintf("%04d-%02d-%02d", y, int(m), d)
}

// A machine checklist row's machine and item (ok false: not one).
machine_check_row :: proc(path: string) -> (no: u64, id: string, ok: bool) {
	if !strings.has_prefix(path, MACHINE_CHECK_ROW) do return 0, "", false
	rest := path[len(MACHINE_CHECK_ROW):]
	i := strings.index_byte(rest, ':')
	if i < 0 do return 0, "", false
	n, nok := strconv.parse_u64(rest[:i], 10)
	return n, rest[i + 1:], nok
}

// A machine row's number (ok false: not one).
machine_row_no :: proc(path: string) -> (no: u64, ok: bool) {
	if !strings.has_prefix(path, MACHINE_ROW) do return 0, false
	n, nok := strconv.parse_u64(path[len(MACHINE_ROW):], 10)
	return n, nok
}

// The pi extensions group (pi_integration.odin): one row per optional extension of Deckhand's pi
// integration, PI_EXT_ROW + its name, with a Turn on / Turn off button (Set_Pi_Extension).
PI_EXT_ROW :: "deckhand:pi-extension:"

// A row that is a setting, not a file.
settings_setting_row :: proc(path: string) -> bool {return strings.has_prefix(path, "deckhand:")}

// The folders of pi's agent folder the tree shows (and that open).
SETTINGS_FOLDERS :: [?]string{"prompts", "skills", "extensions", "themes"}

// The folders of Claude Code's config folder the tree shows (and that open; never anything else
// of that folder: claude_credential).
CLAUDE_SETTINGS_FOLDERS :: [?]struct {
	name, detail: string,
}{{"agents", "subagents"}, {"skills", "skills"}, {"commands", "slash commands"}, {"output-styles", "output styles"}, {"rules", "rules"}}

// What each of Codex's config files and folders is (its Settings row; the lists themselves are
// codex.odin's: CODEX_CONFIG_*, CODEX_VIEW_*).
codex_config_detail :: proc(name: string) -> string {
	switch name {
	case "config.toml":        return "model, approvals, sandbox, MCP servers… (may hold tokens)"
	case "AGENTS.md":          return "instructions for every project"
	case "AGENTS.override.md": return "replaces AGENTS.md"
	case "prompts":            return "custom prompts"
	case "skills":             return "skills"
	case "rules":              return "rules"
	case "hooks.json":         return "Codex's hooks (read-only here)"
	case "hooks":              return "hook scripts (read-only here)"
	}
	return ""
}

// Whether path is one of Codex's hooks files (CODEX_VIEW_FILES, CODEX_VIEW_FOLDERS) in a Codex home
// (claude_account_dirs with harness .Codex), by name or where it leads: shown, never written, so the
// editor opens it read-only (editor_file.odin). The rest of a home is either the user's config
// (editable, as Claude's) or Codex's state (settings_credential: never opened nor saved).
codex_view_only :: proc(path: string) -> bool {
	if path == "" || !filepath.is_abs(path) do return false
	p, _ := filepath.clean(path, context.temp_allocator)
	for q in ([2]string{p, fs_real(p)}) do if q != "" {
		for home in claude_account_dirs(harness = .Codex) do for c in ([2]string{home, fs_real(home)}) {
			if c == "" || !under(q, c) do continue
			first, _, rest := strings.partition(q[len(c) + 1:], "/")
			for f in CODEX_VIEW_FOLDERS do if first == f do return true
			if rest == "" do for f in CODEX_VIEW_FILES do if first == f do return true
		}
	}
	return false
}

// pi's agent folder as written, cleaned (the tree's paths start here).
settings_agent_dir :: proc() -> string {
	d, _ := filepath.clean(pi_agent_dir(), context.temp_allocator)
	return d
}

// The project Settings shows: the session on screen's, else (the Settings page shows no session)
// the one it was opened from, this Mac's only ("" = none, Home, a chat, another machine's).
settings_project_cwd :: proc() -> string {
	cs := cur()
	if cs == nil && state.current_session == 0 && state.shown_before != 0 do cs = find_session(state.shown_before)
	if cs != nil && !cs.home && cs.machine == 0 {
		if p := find_project(cs.project_id); p != nil && p.group == .Projects do return p.cwd
	}
	return ""
}

when TEST_HOOKS {settings_file_row_scans: int}

// The settings files and folders at the top of the tree, in order (temp
// allocator); credential files never. Only what is there, or what may be
// made (Create).
settings_file_rows :: proc() -> []Settings_File_Row {
	when TEST_HOOKS do settings_file_row_scans += 1
	out := make([dynamic]Settings_File_Row, context.temp_allocator)
	memo := make(map[string]string, context.temp_allocator) // every row's credential check: fs_real_memo
	prev := fs_real_memo
	fs_real_memo = &memo
	defer fs_real_memo = prev
	ad := settings_agent_dir()
	j :: proc(a, b: string) -> string {return strings.concatenate({a, "/", b}, context.temp_allocator)}
	add :: proc(out: ^[dynamic]Settings_File_Row, r: Settings_File_Row) {
		if settings_credential(r.path) do return
		if r.group == "project" || r.group == "claude-project" {
			// A project must not redirect an offered file (especially Create) through a link.
			cwd := settings_project_cwd()
			if cwd == "" || fs_real(r.path) != fmt.tprintf("%s%s", fs_real(cwd), r.path[len(cwd):]) do return
		}
		row := r
		k := path_kind(r.path)
		row.exists = r.kind == .Folder ? k == .Dir : k == .File
		if r.button != "" || settings_setting_row(r.path) do row.exists = true
		if !row.exists && !row.create do return
		for x in out do if x.path == row.path do return
		append(out, row)
	}
	// pi's groups only with pi installed (harness.odin): someone with Claude Code alone sees none
	if pi_installed() {
		add(&out, {group = "pi", label = "settings.json", detail = "model, theme, packages…", path = j(ad, "settings.json"), pi = true})
		add(&out, {group = "pi", label = "models.json", detail = "may hold API keys", path = j(ad, "models.json"), pi = true})
		add(&out, {group = "pi", label = "modes.json", detail = "modes", path = j(ad, "modes.json"), pi = true})
		add(&out, {group = "pi", label = "keybindings.json", detail = "pi's keys", path = j(ad, "keybindings.json"), pi = true})
		add(&out, {group = "pi", label = "mcp.json", detail = "MCP servers (may hold tokens)", path = j(ad, "mcp.json"), pi = true})
		if name := context_file(ad); name != "" do add(&out, {group = "pi", label = name, detail = "instructions for every project", path = j(ad, name), pi = true})
		add(&out, {group = "pi", label = "SYSTEM.md", detail = "replaces pi's system prompt", path = j(ad, "SYSTEM.md"), pi = true})
		add(&out, {group = "pi", label = "APPEND_SYSTEM.md", detail = "added to pi's system prompt", path = j(ad, "APPEND_SYSTEM.md"), pi = true})
		add(&out, {group = "pi", label = "prompts", detail = "prompt templates", path = j(ad, "prompts"), kind = .Folder})
		add(&out, {group = "pi", label = "skills", detail = "skills", path = j(ad, "skills"), kind = .Folder})
		add(&out, {group = "pi", label = "extensions", detail = "local extensions", path = j(ad, "extensions"), kind = .Folder})
		add(&out, {group = "pi", label = "themes", detail = "custom themes", path = j(ad, "themes"), kind = .Folder})
		// Deckhand's optional pi extensions: on or off for the pi tabs started from now on
		for e in pi_integration_optional() {
			add(&out, {group = "pi-ext", label = e.name, detail = fmt.tprintf("%s · %s (default %s; pi tabs, not jobs)", e.on ? "ON" : "off", e.does, e.default_on ? "on" : "off"), path = strings.concatenate({PI_EXT_ROW, e.name}, context.temp_allocator), button = e.on ? "Turn off" : "Turn on"})
		}
		if cwd := settings_project_cwd(); cwd != "" {
			add(&out, {group = "project", label = ".pi/settings.json", detail = "overrides pi's settings here", path = j(cwd, ".pi/settings.json"), create = true, seed = "{}\n", pi = true})
			if name := context_file(cwd); name != "" do add(&out, {group = "project", label = name, detail = "this project's instructions", path = j(cwd, name), pi = true})
			else do add(&out, {group = "project", label = "AGENTS.md", detail = "this project's instructions", path = j(cwd, "AGENTS.md"), create = true, seed = "", pi = true})
		}
		for c in extension_configs() do add(&out, {group = "ext", label = c.label, detail = c.detail, path = c.path, kind = c.folder ? .Folder : .File, pi = !c.folder})
	}
	// Claude Code (claude_reload.odin), once it has a config folder here (it has been used): its
	// config only, never its credentials or state (.credentials.json, ~/.claude.json, projects/,
	// sessions…: claude_credential refuses them)
	// one group per account (claude_accounts.odin) once there are several
	claude_used := false
	accts := claude_accounts(.Claude)
	for a in accts {
		cd := a.dir
		if !os.is_dir(cd) do continue
		claude_used = true
		g := len(accts) > 1 ? strings.concatenate({"claude:", a.label}, context.temp_allocator) : "claude"
		add(&out, {group = g, label = "settings.json", detail = "permissions, hooks, env, model (applied live)", path = j(cd, "settings.json")})
		add(&out, {group = g, label = "CLAUDE.md", detail = "instructions for every project", path = j(cd, "CLAUDE.md"), create = true, seed = ""})
		add(&out, {group = g, label = "keybindings.json", detail = "Claude Code's keys", path = j(cd, "keybindings.json")})
		for f in CLAUDE_SETTINGS_FOLDERS do add(&out, {group = g, label = f.name, detail = f.detail, path = j(cd, f.name), kind = .Folder})
	}
	// the plugins of enabledPlugins and the user MCP servers' names, per account (claude_lists.odin:
	// read on a worker, the rows from its cache)
	if claude_used {
		claude_lists_want()
		for a in accts {
			if !os.is_dir(a.dir) do continue
			plugins, mcp, _ := claude_lists_of(a.dir)
			who := len(accts) > 1 ? strings.concatenate({" · ", a.label}, context.temp_allocator) : ""
			for p in plugins do add(&out, {group = "claude-plugin", label = p.id, detail = strings.concatenate({p.enabled ? "enabled" : "disabled", who}, context.temp_allocator), path = strings.concatenate({CLAUDE_PLUGIN_ROW, a.dir, "|", p.id}, context.temp_allocator)})
			for m in mcp do add(&out, {group = "claude-mcp", label = m.name, detail = strings.concatenate({m.transport != "" ? m.transport : "server", who}, context.temp_allocator), path = strings.concatenate({CLAUDE_MCP_ROW, a.dir, "|", m.name}, context.temp_allocator)})
		}
	}
	// the default flags for the Claude tabs the user starts (claude_with_defaults): off by default
	if claude_used {
		on := state.settings.claude_skip_permissions
		add(&out, {group = "claude", label = "Default flags for new tabs", detail = on ? "--dangerously-skip-permissions" : "none", path = CLAUDE_FLAGS_HEAD_ROW})
		add(&out, {group = "claude", label = "Skip permissions", detail = on ? "ON" : "off", path = CLAUDE_FLAGS_ROW, button = on ? "Turn off" : "Turn on"})
		add(&out, {group = "claude", label = "Warning:", detail = on ? "Claude acts without asking" : "on, Claude acts without asking", path = CLAUDE_FLAGS_WARN_ROW})
	}
	if cwd := settings_project_cwd(); cwd != "" && claude_used {
		add(&out, {group = "claude-project", label = ".claude/settings.json", detail = "the project's Claude Code settings (shared)", path = j(cwd, ".claude/settings.json"), create = true, seed = "{}\n"})
		add(&out, {group = "claude-project", label = ".claude/settings.local.json", detail = "your settings here (not committed)", path = j(cwd, ".claude/settings.local.json")})
		add(&out, {group = "claude-project", label = "CLAUDE.md", detail = "this project's instructions for Claude", path = j(cwd, "CLAUDE.md"), create = true, seed = ""})
		add(&out, {group = "claude-project", label = "CLAUDE.local.md", detail = "your instructions here (not committed)", path = j(cwd, "CLAUDE.local.md")})
		add(&out, {group = "claude-project", label = ".mcp.json", detail = "the project's MCP servers (may hold tokens)", path = j(cwd, ".mcp.json")})
	}
	// Codex (codex.odin), once installed and its home is there: its config by codex.odin's allowlist
	// (CODEX_CONFIG_FILES, CODEX_CONFIG_FOLDERS: edited by the user in the editor, as Claude's), its
	// hooks shown read-only (CODEX_VIEW_FILES, CODEX_VIEW_FOLDERS: codex_view_only), never its
	// sign-in or state (auth.json, sessions/, history…: codex_credential refuses them, to open and
	// to save). Never a Create: Deckhand makes nothing in a Codex home. One group per account once
	// there are several.
	if codex_installed() {
		caccts := claude_accounts(harness = .Codex)
		for a in caccts {
			cd := a.dir
			if !os.is_dir(cd) do continue
			g := len(caccts) > 1 ? strings.concatenate({"codex:", a.label}, context.temp_allocator) : "codex"
			for f in CODEX_CONFIG_FILES do add(&out, {group = g, label = f, detail = codex_config_detail(f), path = j(cd, f)})
			for f in CODEX_CONFIG_FOLDERS do add(&out, {group = g, label = f, detail = codex_config_detail(f), path = j(cd, f), kind = .Folder})
			for f in CODEX_VIEW_FILES do add(&out, {group = g, label = f, detail = codex_config_detail(f), path = j(cd, f)})
			for f in CODEX_VIEW_FOLDERS do add(&out, {group = g, label = f, detail = codex_config_detail(f), path = j(cd, f), kind = .Folder})
		}
		// its installed plugins, by folder names only (codex_plugins.odin): never plugins/' files
		for a in caccts {
			if !os.is_dir(a.dir) do continue
			who := len(caccts) > 1 ? strings.concatenate({" · ", a.label}, context.temp_allocator) : ""
			for e in codex_plugins_of(a.dir) do add(&out, {group = "codex-plugin", label = e.name, detail = strings.concatenate({codex_plugin_detail(e), who}, context.temp_allocator), path = strings.concatenate({CODEX_PLUGIN_ROW, a.dir, "|", e.name}, context.temp_allocator)})
		}
	}
	// Atlas (agent.odin): its prompt file (made on its first start; Create
	// writes the starter), its model
	if p := agent_prompt_path(); p != "" && pi_installed() {
		add(&out, {group = "atlas", label = ATLAS_PROMPT_FILE, detail = "Atlas's prompt, added to pi's", path = p, create = true, seed = ATLAS_PROMPT_STARTER})
		m := agent_model()
		add(&out, {group = "atlas", label = "Model", detail = m != "" ? m : "pi's default", path = ATLAS_MODEL_ROW, button = "Change…"})
		if ad := folder_of(.Atlas); ad != "" {
			hb := fmt.tprintf("%s/HEARTBEAT.md", ad)
			if path_kind(hb) == .File do add(&out, {group = "atlas", label = "HEARTBEAT.md", detail = "the heartbeat's checklist", path = hb})
		}
		// the job notes (jobs.odin)
		if jd := folder_of(.Jobs); jd != "" {
			entries, _ := os.read_all_directory_by_path(jd, context.temp_allocator)
			slice.sort_by(entries, proc(a, b: os.File_Info) -> bool {return a.name < b.name})
			for e in entries do if e.type == .Regular && strings.has_suffix(e.name, ".md") && !strings.has_prefix(e.name, ".") {
				add(&out, {group = "jobs", label = fmt.tprintf("jobs/%s", e.name), detail = "a job note (runs on its schedule while Deckhand is open)", path = e.fullpath})
			}
		}
	}
	// Chats: their instructions file (folders.odin; pi reads it in the chats folder)
	{
		d := chats_cwd()
		name := context_file(d)
		if name == "" do name = "AGENTS.md"
		add(&out, {group = "chats", label = fmt.tprintf("Chat instructions (%s)", name), detail = "how pi talks in chats", path = fmt.tprintf("%s/%s", d, name), create = true, seed = CHATS_AGENTS_STARTER})
	}
	// Folders (folders.odin): the main folder, each subfolder (default or custom)
	{
		h := state.settings.home_dir
		add(&out, {group = "folders", label = "Main folder", detail = h != "" ? fs_display(h) : "not set", path = FOLDER_MAIN_ROW, button = h != "" ? "Change…" : "Set up…", reveal = h != "" && os.is_dir(h)})
		for k in Folder_Kind {
			p := folder_of(k)
			custom := folder_custom(k)
			detail := p == "" ? "no main folder" : fmt.tprintf("%s · %s", custom ? "custom" : "default", fs_display(p))
			add(&out, {group = "folders", label = fmt.tprintf("%s/", enum_wire_name(k)), detail = detail, path = folder_row_path(k), button = "Change…", reset = custom, reveal = p != "" && os.is_dir(p)})
		}
		if prev := state.home_dir_prev; prev != "" && os.is_dir(prev) do add(&out, {group = "folders", label = "Old main folder", detail = fmt.tprintf("%s (nothing moved)", fs_display(prev)), path = FOLDER_PREV_ROW, button = "Reveal"})
	}
	// Claude Code's accounts (claude_accounts.odin), last: the accounts themselves: each one's row once there are several, and Add account… (a
	// config folder anywhere) once Claude Code has a config folder
	if claude_used {
		if len(accts) > 1 do for a in accts {
			what := a.chosen ? "default" : a.default ? "your shell's" : enum_wire_name(a.source)
			add(&out, {group = "claude-accounts", label = a.label, detail = fmt.tprintf("%s · %s", fs_display(a.dir), what), path = strings.concatenate({CLAUDE_ACCOUNT_ROW, a.dir}, context.temp_allocator), button = "Rename…", remove = !a.default, make_default = !a.chosen})
		}
		if len(accts) > 1 {
			add(&out, {group = "claude-accounts", label = "Add account…", detail = "a Claude Code config folder (CLAUDE_CONFIG_DIR)", path = CLAUDE_ACCOUNT_ADD_ROW, button = "Add…"})
			add(&out, {group = "claude-accounts", label = "Scan again", detail = "look for config folders in ~/.claude*, ~/.config/claude*", path = CLAUDE_ACCOUNT_SCAN_ROW, button = "Scan"})
		} else {
			// one account (most setups): one quiet row
			add(&out, {group = "claude-accounts", label = "More accounts…", detail = "another Claude Code config folder", path = CLAUDE_ACCOUNT_MORE_ROW, button = "Add…"})
		}
	}
	// Codex's accounts (claude_accounts.odin with harness .Codex), once Codex is installed: each one's row
	// once there are several, and Add account… (a Codex home the user made; Deckhand never makes or
	// writes one: the user signs in on Codex's screen in its first tab)
	if codex_installed() {
		caccts := claude_accounts(harness = .Codex)
		if len(caccts) > 1 do for a in caccts {
			what := a.chosen ? "default" : a.default ? "your shell's" : enum_wire_name(a.source)
			add(&out, {group = "codex-accounts", label = a.label, detail = fmt.tprintf("%s · %s", fs_display(a.dir), what), path = strings.concatenate({CODEX_ACCOUNT_ROW, a.dir}, context.temp_allocator), button = "Rename…", remove = !a.default, make_default = !a.chosen})
		}
		add(&out, {group = "codex-accounts", label = len(caccts) > 1 ? "Add account…" : "More accounts…", detail = "another Codex home (CODEX_HOME): sign in on Codex's screen in its first tab, or run CODEX_HOME=<home> codex login", path = CODEX_ACCOUNT_ADD_ROW, button = "Add…"})
	}
	// Antigravity's accounts (agy_accounts.odin), once agy is there or several are: each one's row,
	// Add account… (an agy profile folder, used in place) and Scan again
	agy_settings_rows(&out)
	// Harnesses & Accounts (ui_harness.odin): the harness checklist's states; Install…/Update… open the sheet
	for r in harness_settings_rows() do add(&out, r)
	// Machines over SSH (machines.odin): always there, so turning it off never looks like the
	// machines were deleted (the off row says so, with Turn on)
	{
		if !state.settings.remote_machines {
			n := len(state.machines)
			detail := n == 0 ? "turn it on to add a machine" : n == 1 ? "your machine is kept: turn it on to connect" : fmt.tprintf("your %d machines are kept: turn it on to connect", n)
			add(&out, {group = "machines", label = "Machines over SSH is off", detail = detail, path = MACHINE_SSH_ROW, button = "Turn on"})
		}
		if state.settings.remote_machines do for m in state.machines {
			// its status in plain words, as the sidebar says it (machine_status_text); its target
			// and ssh's own words are in the row's tooltip
			label, why, _ := machine_status_text(m)
			detail := why != "" ? why : label // what is wrong and what to do, else its status
			if m.status == .Online && m.version != "" && why == "" && m.job == .None do detail = fmt.tprintf("%s · Deckhand %s", detail, m.version)
			add(&out, {group = "machines", label = m.name, detail = detail, path = fmt.tprintf("%s%d", MACHINE_ROW, m.no), button = machine_action_label(m), remove = true})
			for c in m.checklist {
				r, _ := harness_row(c.id)
				add(&out, {group = "machines", label = fmt.tprintf("%s: %s", m.name, r.name), detail = fmt.tprintf("%s%s%s%s%s", MACHINE_CHECK_WORDS[c.state], c.version != "" ? " · " : "", c.version, c.command != "" ? " · " : "", c.command), path = fmt.tprintf("%s%d:%s", MACHINE_CHECK_ROW, m.no, c.id), button = c.command != "" ? "Copy" : ""})
			}
		}
		if state.settings.remote_machines do add(&out, {group = "machines", label = "Add a machine…", detail = "user@host or an ~/.ssh/config name", path = MACHINE_ADD_ROW, button = "Add…"})
		reach := state.settings.machines_reachable
		detail := reach ? "ON · they can see and drive this Mac's sessions" : "off"
		add(&out, {group = "machines", label = "Allow other machines to connect", detail = detail, path = MACHINE_REACH_ROW, button = reach ? "Turn off" : "Turn on…"})
		web_settings_rows(&out)
	}
	return out[:]
}

// Another machine's coding agent's state, in plain words (its Settings row and tooltip).
MACHINE_CHECK_WORDS := [Harness_Item_State]string {
	.Missing       = "not installed",
	.Too_Old       = "needs an update",
	.Ok            = "installed",
	.Built_In      = "built in",
	.Not_Loaded    = "not loaded",
	.Needs_Harness = "needs its coding agent first",
	.Unchecked     = "not checked yet",
}

// What a machine's row offers, in the sidebar and in Settings ("" = nothing): Cancel while its
// install or update runs, Retry after one failed, Update (M6-E; not one that must be made on that
// machine), Keep running… (Linux linger off), else what its status wants. Refused and unsupported:
// Try again (after the fix on that machine; the row says what to do), only when the user clicks it:
// never on a timer (machine_status_waits_for_user). A healthy machine has none
// (Open web page… is in its header's "…" menu).
machine_action_label :: proc(m: Machine_View) -> string {
	#partial switch m.job {
	case .Fetching, .Verifying, .Copying, .Handing_Over: return "Cancel"
	case .Cleaning: return ""
	}
	if machine_install_failed(m) do return "Retry"
	if m.update == .Button do return "Update" // Command_Only: no button, its sentence says what to do there
	if m.status == .Online && m.linger == .Off do return "Keep running…" // Linux: linger is off there
	#partial switch m.status {
	case .Needs_Login:   return "Log in…"
	case .Not_Installed: return "Install…"
	case .Taken:         return "Take back"
	case .Offline:       return "Connect"
	case .Refused, .Unsupported: return "Try again"
	}
	return ""
}

// The instructions file pi reads in dir: the first of these that is a
// file (pi 1.4: dist/core/resource-loader.js, loadContextFileFromDir), or "".
context_file :: proc(dir: string) -> string {
	for name in ([]string{"AGENTS.override.md", "AGENTS.md", "AGENTS.MD", "CLAUDE.md", "CLAUDE.MD"}) {
		if path_kind(strings.concatenate({dir, "/", name}, context.temp_allocator)) == .File do return name
	}
	return ""
}

@(private = "file")
Ext_Config :: struct {
	label, detail, path: string,
	folder:              bool, // the extension's own folder in the agent folder
}

// Extensions' own config files and local folders: for each package in settings.json (and
// each local extension), a config.json under <agent dir>/extensions/<name>/
// or ~/.config/<name>/ if there is one. Names: the package's without its
// scope, also without a "pi-" prefix and a trailing "s"
// (pi-subagents -> extensions/subagent/config.json). Extensions that only
// read environment variables have nothing to list.
@(private = "file")
extension_configs :: proc() -> []Ext_Config {
	out := make([dynamic]Ext_Config, context.temp_allocator)
	ad := settings_agent_dir()
	home := os.get_env("HOME", context.temp_allocator)
	xdg := os.get_env("XDG_CONFIG_HOME", context.temp_allocator)
	if xdg == "" do xdg = fmt.tprintf("%s/.config", home)
	names := make([dynamic]string, context.temp_allocator)
	for p in settings_packages() {
		n := p
		if i := strings.last_index_byte(n, '/'); i >= 0 do n = n[i + 1:]
		append(&names, n)
	}
	if entries, err := os.read_all_directory_by_path(fmt.tprintf("%s/extensions", ad), context.temp_allocator); err == nil {
		for e in entries do if e.type == .Directory && !strings.has_prefix(e.name, ".") do append(&names, e.name)
	}
	for n in names {
		variants := make([dynamic]string, context.temp_allocator)
		append(&variants, n)
		if strings.has_prefix(n, "pi-") do append(&variants, n[3:])
		for v in variants[:] do if strings.has_suffix(v, "s") do append(&variants, v[:len(v) - 1])
		for v in variants {
			for c in ([]string{fmt.tprintf("%s/extensions/%s/config.json", ad, v), fmt.tprintf("%s/%s/config.json", xdg, v)}) {
				if path_kind(c) != .File do continue
				dup := false
				for x in out do if x.path == c do dup = true
				if !dup do append(&out, Ext_Config{label = fmt.tprintf("%s config", n), detail = "the extension's own settings", path = c})
			}
		}
		// its folder, when it is a local one (packages live in npm/ and git/, not shown)
		for v in variants {
			d := fmt.tprintf("%s/extensions/%s", ad, v)
			if path_kind(d) != .Dir do continue
			dup := false
			for x in out do if x.path == d do dup = true
			if !dup do append(&out, Ext_Config{label = v, detail = "extension folder", path = d, folder = true})
		}
	}
	return out[:]
}

// Package names from settings.json's packages (npm:@x/name@1 -> @x/name;
// git and local sources -> their last path part). Read only.
@(private = "file")
settings_packages :: proc() -> []string {
	out := make([dynamic]string, context.temp_allocator)
	path := fmt.tprintf("%s/settings.json", pi_agent_dir())
	if k, st := path_stat(path); k != .File || st.size > 4 << 20 do return out[:]
	data, err := os.read_entire_file(path, context.temp_allocator)
	if err != nil do return out[:]
	v, jerr := jg.parse(data, .JSON5, true, context.temp_allocator)
	if jerr != nil do return out[:]
	root, _ := v.(json.Object)
	list, _ := root["packages"].(json.Array)
	for it in list {
		src: string
		#partial switch x in it {
		case json.String: src = string(x)
		case json.Object: src, _ = x["source"].(json.String)
		}
		if src == "" do continue
		name := src
		switch {
		case strings.has_prefix(src, "npm:"):
			name = src[4:]
			if at := strings.last_index_byte(name, '@'); at > 0 do name = name[:at]
		case:
			if i := strings.index(name, ":"); i >= 0 && !strings.has_prefix(name, "/") do name = name[i + 1:]
			if at := strings.last_index_byte(name, '@'); at > 0 do name = name[:at]
			name = strings.trim_suffix(filepath.base(strings.trim_right(name, "/")), ".git")
		}
		append(&out, name)
	}
	return out[:]
}

// ---- JSON check on save ----

// How pi reads a JSON settings file, so a save is refused only when pi
// would fail to read it (pi 1.4: dist/core/model-config.js,
// settings-manager.js, keybindings.js, extensions/mcp/config.js).
Json_Kind :: enum u8 {
	None, // not checked: pi does not read it, or the reader is unknown (extensions' files, modes.json)
	Strict, // JSON.parse after a BOM: settings.json, keybindings.json, mcp.json, a project's .pi/settings.json
	Comments, // stripJsonComments first (// comments, trailing commas): models.json
}

settings_json_kind :: proc(path: string) -> Json_Kind {
	rp := fs_real(path)
	ad := fs_real(pi_agent_dir())
	for name in ([]string{"settings.json", "keybindings.json", "mcp.json", "models.json"}) {
		if rp == strings.concatenate({ad, "/", name}, context.temp_allocator) do return name == "models.json" ? .Comments : .Strict
	}
	if strings.has_suffix(rp, "/.pi/settings.json") do return .Strict
	// Claude Code's settings files are strict JSON (its docs: a comment or a trailing comma is a
	// Settings Error at the next start)
	for d in claude_account_dirs(.Claude) do if cd := fs_real(d); cd != "" {
		for name in ([]string{"settings.json", "keybindings.json"}) do if rp == strings.concatenate({cd, "/", name}, context.temp_allocator) do return .Strict
	}
	if strings.has_suffix(rp, "/.claude/settings.json") || strings.has_suffix(rp, "/.claude/settings.local.json") do return .Strict
	return .None
}

// "" when text is one valid JSON value, else what is wrong and where (line
// and column, 1-based). As pi reads it: a leading BOM is dropped, then
// strict JSON.parse; with comments, pi's stripJsonComments runs first
// (// to the end of the line and a comma before } or ], outside strings).
json_check :: proc(text: string, comments := false) -> string {
	Chk :: struct {
		t:     string,
		i:     int,
		err:   string,
		depth: int,
	}
	body := strings.trim_prefix(text, "\xef\xbb\xbf")
	c := Chk{t = comments ? strip_json_comments(body) : body}
	ws :: proc(c: ^Chk) {for c.i < len(c.t) && (c.t[c.i] == ' ' || c.t[c.i] == '\t' || c.t[c.i] == '\n' || c.t[c.i] == '\r') do c.i += 1}
	bad :: proc(c: ^Chk, what: string) {if c.err == "" do c.err = what}
	str :: proc(c: ^Chk) {
		c.i += 1
		for c.i < len(c.t) {
			ch := c.t[c.i]
			if ch == '"' {
				c.i += 1
				return
			}
			if ch < 0x20 {
				bad(c, "a control character in a string")
				return
			}
			if ch == '\\' {
				if c.i + 1 >= len(c.t) do break
				e := c.t[c.i + 1]
				if strings.index_byte(`"\/bfnrtu`, e) < 0 {
					bad(c, "a bad escape in a string")
					return
				}
				c.i += 2
				continue
			}
			c.i += 1
		}
		bad(c, "a string that never ends")
	}
	value :: proc(c: ^Chk) {
		ws(c)
		if c.err != "" do return
		if c.i >= len(c.t) {
			bad(c, "unexpected end of the file")
			return
		}
		ch := c.t[c.i]
		switch {
		case ch == '{' || ch == '[':
			c.depth += 1
			if c.depth > 256 {
				bad(c, "nested too deeply")
				return
			}
			obj := ch == '{'
			close: u8 = obj ? '}' : ']'
			c.i += 1
			ws(c)
			if c.i < len(c.t) && c.t[c.i] == close {
				c.i += 1
				c.depth -= 1
				return
			}
			for c.err == "" {
				if obj {
					ws(c)
					if c.i >= len(c.t) || c.t[c.i] != '"' {
						bad(c, c.i < len(c.t) && c.t[c.i] == '}' ? "a comma before }" : "expected a key in double quotes")
						return
					}
					str(c)
					ws(c)
					if c.i >= len(c.t) || c.t[c.i] != ':' {
						bad(c, "expected ':' after the key")
						return
					}
					c.i += 1
				}
				ws(c)
				if !obj && c.i < len(c.t) && c.t[c.i] == ']' {
					bad(c, "a comma before ]")
					return
				}
				value(c)
				if c.err != "" do return
				ws(c)
				if c.i < len(c.t) && c.t[c.i] == ',' {
					c.i += 1
					continue
				}
				if c.i < len(c.t) && c.t[c.i] == close {
					c.i += 1
					c.depth -= 1
					return
				}
				bad(c, obj ? "expected ',' or '}'" : "expected ',' or ']'")
				return
			}
		case ch == '"':
			str(c)
		case strings.has_prefix(c.t[c.i:], "true"):
			c.i += 4
		case strings.has_prefix(c.t[c.i:], "false"):
			c.i += 5
		case strings.has_prefix(c.t[c.i:], "null"):
			c.i += 4
		case ch == '-' || (ch >= '0' && ch <= '9'):
			j := c.i
			if c.t[j] == '-' do j += 1
			digits :: proc(t: string, j: int) -> int {
				k := j
				for k < len(t) && t[k] >= '0' && t[k] <= '9' do k += 1
				return k
			}
			k := digits(c.t, j)
			if k == j || (c.t[j] == '0' && k > j + 1) {
				bad(c, "a bad number")
				return
			}
			if k < len(c.t) && c.t[k] == '.' {
				k2 := digits(c.t, k + 1)
				if k2 == k + 1 {
					bad(c, "a bad number")
					return
				}
				k = k2
			}
			if k < len(c.t) && (c.t[k] == 'e' || c.t[k] == 'E') {
				k += 1
				if k < len(c.t) && (c.t[k] == '+' || c.t[k] == '-') do k += 1
				k2 := digits(c.t, k)
				if k2 == k {
					bad(c, "a bad number")
					return
				}
				k = k2
			}
			c.i = k
		case ch == '/':
			bad(c, "a comment (JSON has none)")
		case:
			bad(c, "unexpected character")
		}
	}
	value(&c)
	if c.err == "" {
		ws(&c)
		if c.i < len(c.t) do c.err = "more after the end of the JSON value"
	}
	if c.err == "" do return ""
	at := min(c.i, len(c.t)) // in what was checked: stripping keeps every offset
	line := strings.count(c.t[:at], "\n") + 1
	col := at - (strings.last_index_byte(c.t[:at], '\n') + 1) + 1
	return fmt.tprintf("line %d, column %d: %s", line, col, c.err)
}

// pi's stripJsonComments (utils/json.js), with spaces in place of what it
// removes so lines and columns stay put: first // comments outside
// strings, then a comma followed by blanks and } or ] outside strings.
@(private = "file")
strip_json_comments :: proc(text: string) -> string {
	b := transmute([]u8)strings.clone(text, context.temp_allocator)
	// a string as pi's regex sees it: "..." with escapes (across lines), or a lone quote
	string_end :: proc(b: []u8, i: int) -> int {
		j := i + 1
		for j < len(b) {
			switch b[j] {
			case '\\': j += 2; continue
			case '"': return j + 1
			}
			j += 1
		}
		return -1 // never closed: the quote is just a character
	}
	for pass in 0 ..< 2 {
		i := 0
		for i < len(b) {
			if b[i] == '"' {
				if e := string_end(b, i); e > 0 {
					i = e
					continue
				}
			} else if pass == 0 && b[i] == '/' && i + 1 < len(b) && b[i + 1] == '/' {
				for i < len(b) && b[i] != '\n' {
					b[i] = ' '
					i += 1
				}
				continue
			} else if pass == 1 && b[i] == ',' {
				j := i + 1
				for j < len(b) && (b[j] == ' ' || b[j] == '\t' || b[j] == '\n' || b[j] == '\r') do j += 1
				if j < len(b) && (b[j] == '}' || b[j] == ']') do b[i] = ' '
			}
			i += 1
		}
	}
	return string(b)
}

// ---- after a save: offer to reload pi ----

// Atlas's tab, when a restart (pi_reload through its bridge) can reach it.
atlas_reloadable :: proc() -> u64 {
	ht := home_tab()
	return ht != nil && ht.status == .Running && ht.agent != .Unknown ? ht.id : 0
}

// Save_File saved path (editor_commands.odin): a file pi reads at start?
// Then the hot-reload bar shows at once (reload.odin), for the pi tabs that
// read it: Atlas's prompt only Atlas, a project's file that project's.
settings_after_save :: proc(tab_id: u64, path: string) {
	claude_reload_note_save(path) // a file a running Claude reads only at start (claude_reload.odin)
	if skills_after_editor_save(path) do return // a Deckhand skill's: its exports follow (skills.odin)
	if subagents_after_editor_save(path) do return // a subagent profile: its problems said (subagent_profiles.odin)
	rp := fs_real(path)
	if ap := agent_prompt_path(); ap != "" && fs_real(ap) == rp {
		reload_note_save(path, RELOAD_SCOPE_ATLAS)
		return
	}
	for r in settings_file_rows() do if r.pi && fs_real(r.path) == rp {
		reload_note_save(path, r.group == "project" ? settings_project_cwd() : "")
		return
	}
}

// ---- where the tree may act ----

@(private = "file")
under :: proc(p, dir: string) -> bool {return len(p) > len(dir) && strings.has_prefix(p, dir) && p[len(dir)] == '/'}

// The root a folder of pi's prompts/, skills/, extensions/ or themes/ (or one of
// them) keeps its open state under: the agent folder as written ("" = not
// one). Lexical: the tree's paths are as written.
settings_tree_root :: proc(path: string) -> string {
	if path == "" || !filepath.is_abs(path) do return ""
	p, _ := filepath.clean(path, context.temp_allocator)
	ad := settings_agent_dir()
	for sub in SETTINGS_FOLDERS {
		d := strings.concatenate({ad, "/", sub}, context.temp_allocator)
		if p == d || under(p, d) do return ad
	}
	for cd in claude_account_dirs(.Claude) do for f in CLAUDE_SETTINGS_FOLDERS {
		d := strings.concatenate({cd, "/", f.name}, context.temp_allocator)
		if p == d || under(p, d) do return cd
	}
	for cd in claude_account_dirs(harness = .Codex) do for f in ([2][]string{CODEX_CONFIG_FOLDERS[:], CODEX_VIEW_FOLDERS[:]}) do for sub in f {
		d := strings.concatenate({cd, "/", sub}, context.temp_allocator)
		if p == d || under(p, d) do return cd
	}
	return ""
}

// Where the user's file commands may also act outside projects (fs_check_write):
// strictly inside pi's prompts/, skills/, extensions/ or themes/, with the real
// folder above it inside the same real folder (a symlink cannot lead out),
// and never a credentials file.
settings_editable :: proc(path: string) -> (abs: string, ok: bool) {
	if path == "" || !filepath.is_abs(path) do return "", false
	p, _ := filepath.clean(path, context.temp_allocator)
	if settings_credential(p) do return "", false
	ad := settings_agent_dir()
	rad := fs_real(ad)
	parent := fs_real(filepath.dir(p))
	for sub in SETTINGS_FOLDERS {
		d := strings.concatenate({ad, "/", sub}, context.temp_allocator)
		rd := strings.concatenate({rad, "/", sub}, context.temp_allocator)
		if under(p, d) && (parent == rd || under(parent, rd)) do return p, true
	}
	return "", false
}

// A path the tree shows that Reveal in Finder may show (the user's only).
settings_revealable :: proc(path: string) -> bool {
	if path == "" || settings_credential(path) do return false
	if path == settings_agent_dir() || settings_tree_root(path) != "" do return true
	// the Folders group's (folders.odin)
	if path == state.settings.home_dir || path == state.home_dir_prev do return true
	for k in Folder_Kind do if path == folder_of(k) do return true
	for r in settings_file_rows() do if r.exists && r.path == path do return true
	return false
}

// Whether the row menu may rename and delete path: inside prompts/,
// skills/, extensions/ (settings_editable) or a project's .pi/; never pi's
// own config files.
settings_row_editable :: proc(path: string) -> bool {
	if _, ok := settings_editable(path); ok do return true
	if cwd := settings_project_cwd(); cwd != "" do return under(path, strings.concatenate({cwd, "/.pi"}, context.temp_allocator)) && !settings_credential(path)
	return false
}

// Whether New file/New folder go in dir: pi's or the project's prompts/ and
// skills/, where the file command would allow it (fs_check_write: the real
// folder there too, so not in a skill that is a symlink to elsewhere).
settings_new_ok :: proc(dir: string) -> bool {
	if _, _, err := fs_check_write(strings.concatenate({dir, "/x"}, context.temp_allocator), {kind = .UI}); err != "" do return false
	bases := make([dynamic]string, context.temp_allocator)
	append(&bases, settings_agent_dir())
	if cwd := settings_project_cwd(); cwd != "" do append(&bases, strings.concatenate({cwd, "/.pi"}, context.temp_allocator))
	for b in bases do for sub in ([]string{"prompts", "skills"}) {
		d := strings.concatenate({b, "/", sub}, context.temp_allocator)
		if (dir == d || under(dir, d)) && path_kind(dir) == .Dir do return true
	}
	return false
}

// ---- the tree's rows ----

// Bumped when the poll sees a change in a shown folder (the rows are rebuilt).
settings_gen: u64
@(private = "file")
sf_ids: []Cred_Id // the sign-in files' ids, read once per rebuild
@(private = "file")
sf_has_ids: bool

// The last Create's error (owned), shown over the tree.
sf_error: string

// A credential file the tree leaves out (files_walk; settings_credential).
settings_hidden :: proc(path: string) -> bool {
	if !sf_has_ids {
		sf_ids, sf_has_ids = credential_ids(), true
	}
	return settings_credential(path, sf_ids)
}

settings_group_label :: proc(group, cwd: string) -> string {
	switch group {
	case "pi":      return "pi (global)"
	case "project": return fmt.tprintf("This project · %s", filepath.base(cwd))
	case "ext":     return "Extensions"
	case "pi-ext":  return "pi extensions (Deckhand's)"
	case "atlas":   return agent_name()
	case "jobs":    return fmt.tprintf("%s's jobs", agent_name())
	case "chats":   return "Chats"
	case "folders": return "Folders"
	case "claude":  return "Claude Code (global)"
	case "claude-accounts": return "Claude accounts"
	case "agy-accounts": return "Antigravity accounts"
	case "codex-accounts": return "Codex accounts"
	case "agents":  return "Harnesses & Accounts"
	case "machines": return "Machines"
	case "claude-project": return fmt.tprintf("Claude Code · %s", filepath.base(cwd))
	case "claude-plugin": return "Claude Code plugins"
	case "claude-mcp": return "Claude Code MCP servers (user)"
	case "codex-plugin": return "Codex plugins"
	}
	if strings.has_prefix(group, "claude:") do return fmt.tprintf("Claude Code · %s (global)", group[len("claude:"):])
	if group == "codex" do return "Codex (global)"
	if strings.has_prefix(group, "codex:") do return fmt.tprintf("Codex · %s (global)", group[len("codex:"):])
	return group
}

// The project's .pi tree, not a link elsewhere or the user's global agent directory.
settings_project_pi :: proc(cwd: string) -> string {
	if cwd == "" do return ""
	path := fmt.tprintf("%s/.pi", cwd)
	if path_kind(path) != .Dir || settings_credential(path) do return ""
	real := fs_real(path)
	if real != fmt.tprintf("%s/.pi", fs_real(cwd)) || within(fs_real(settings_agent_dir()), real) do return ""
	return path
}

SETTINGS_FILTER_SCAN :: 5000 // entries looked at by a filter

// Every file of the listed files and folders (open or not, ignored ones and node_modules left
// out, credentials never: settings_hidden), and of the project's .pi/ (cwd), at most
// SETTINGS_FILTER_SCAN entries looked at (temp allocator).
settings_scan_files :: proc(rows: []Settings_File_Row, cwd: string) -> []string {
	Dir :: struct {
		path:  string,
		depth: int,
	}
	files := make([dynamic]string, context.temp_allocator)
	seen := make(map[string]bool, context.temp_allocator)
	queue := make([dynamic]Dir, context.temp_allocator)
	for r in rows {
		if !r.exists || settings_setting_row(r.path) do continue
		if r.kind == .Folder do append(&queue, Dir{r.path, 0})
		else if !seen[r.path] {
			seen[r.path] = true
			append(&files, r.path)
		}
	}
	if dir := settings_project_pi(cwd); dir != "" do append(&queue, Dir{dir, 0})
	n := 0
	for qi := 0; qi < len(queue) && n < SETTINGS_FILTER_SCAN; qi += 1 {
		q := queue[qi]
		if path_kind(q.path) != .Dir || seen[q.path] do continue
		seen[q.path] = true
		// An explicit search or refresh must see edits outside watched projects too.
		// No git check: ignored files in a dotfiles repository are searchable here.
		entries, _ := fs_read_names(q.path, SETTINGS_FILTER_SCAN - n)
		n += len(entries)
		slice.sort_by(entries, proc(a, b: Fs_Entry) -> bool {return fs_name_less(a.name, b.name)})
		real := fs_real(q.path)
		entry: for e in entries {
			name := strings.to_lower(e.name, context.temp_allocator)
			if name == "node_modules" || name == ".ds_store" || secret_folder(name) || secret_looking_name(name) do continue
			for f in PI_SIGN_IN_FILES do if name == f do continue entry
			full := strings.concatenate({q.path, "/", e.name}, context.temp_allocator)
			if fs_real(full) != fmt.tprintf("%s/%s", real, e.name) || settings_hidden(full) do continue
			if e.kind == .Dir {
				if q.depth < 6 do append(&queue, Dir{full, q.depth + 1})
			} else if !seen[full] {
				seen[full] = true
				append(&files, full)
			}
		}
	}
	sf_has_ids = false
	return files[:]
}

// Filter mode: the rows that are settings whose words match (settings_search: their label,
// what they say, their group and their setting's name and keywords: "machine" keeps the machines),
// ---- Create, the poll, the palette ----

// A missing row's Create button: makes the file (never over one made since
// the tree was drawn: O_EXCL; one that is there opens as it is), then opens
// it (open = false: the caller opens it: the Settings page, behind itself). Only files the tree
// offers to create. The error shows over the tree. True: the file is there.
settings_create :: proc(path: string, session: u64 = 0, open := true) -> bool {
	delete(sf_error)
	sf_error = ""
	row: Settings_File_Row
	found := false
	for r in settings_file_rows() do if r.path == path && r.create {
		row, found = r, true
	}
	if !found do return false
	if !row.exists {
		os.make_directory_all(filepath.dir(row.path))
		f, err := os.open(row.path, {.Write, .Create, .Excl}, os.perm_number(0o644))
		if err == nil {
			_, werr := os.write_string(f, row.seed)
			os.close(f)
			if werr != nil {
				sf_error = strings.clone(fmt.tprintf("could not create %s: %v", fs_display(row.path), werr))
				return false
			}
		} else if path_kind(row.path) != .File {
			sf_error = strings.clone(fmt.tprintf("could not create %s: %v", fs_display(row.path), err))
			return false
		}
		fs_model_changed(row.path)
		settings_gen += 1
	}
	if !open do return true
	if replica_process { // a separate core's window: the core opens it (a failure shows as a toast)
		if replica_ui_send != nil do replica_ui_send(Open_File{path = row.path, session = session}, "Open")
		window_state_changed()
		return true
	}
	res := run_command(Open_File{path = row.path, session = session}, {kind = .UI})
	if !res.ok do sf_error = strings.clone(fmt.tprintf("%s: %s", fs_display(row.path), res.error))
	window_state_changed()
	return true
}

// A window whose core is another process: a command as the user's (ui), sent to the core; menu: a
// label its failure is shown under. The window sets it (client_core.odin).
replica_ui_send: proc(cmd: Command, menu: string)

@(private = "file")
sf_poll_at: time.Tick
@(private = "file")
sf_mtimes: map[string]i64 // folder (owned) -> its modification time at the last poll

// Set by the window while its Settings page shows (ui_settings_page.odin): the poll looks.
settings_watch: bool

// While the Settings page shows, every EDITOR_POLL (editor_tick): the shown
// folders outside projects (the agent folder, its open folders) and the
// project's folder and .pi/ are looked at; one whose time changed is listed
// again (the page's search finds its files). A few stats, no watcher on ~/.pi.
settings_poll :: proc() {
	claude_lists_poll()
	if !settings_watch do return
	if time.tick_since(sf_poll_at) < EDITOR_POLL do return
	sf_poll_at = time.tick_now()
	if sf_look(record_only = false) {
		settings_gen += 1
		window_state_changed()
	}
}

// Claude Code's plugins and MCP servers, read on a worker (claude_lists.odin): new rows for the
// window's Settings page (settings_gen), from the window's tick (settings_poll).
claude_lists_poll :: proc() {
	if !claude_lists_tick() do return
	settings_gen += 1
	window_state_changed()
}

// The poll now (tests).
settings_poll_now :: proc() {
	sf_poll_at = {}
	settings_poll()
}

// Looks at the shown folders' times; true when one changed since the last
// look (its listing is read again). record_only: the tree was just built,
// what it showed is the baseline.
@(private = "file")
sf_look :: proc(record_only: bool) -> bool {
	ad := settings_agent_dir()
	dirs := make([dynamic]string, context.temp_allocator)
	append(&dirs, ad)
	for sub in SETTINGS_FOLDERS do append(&dirs, strings.concatenate({ad, "/", sub}, context.temp_allocator))
	for d in files_cached_dirs(ad) do append(&dirs, d)
	if cwd := settings_project_cwd(); cwd != "" {
		append(&dirs, cwd)
		append(&dirs, strings.concatenate({cwd, "/.pi"}, context.temp_allocator))
	}
	changed := false
	for d in dirs {
		_, st := path_stat(d)
		old, known := sf_mtimes[d]
		if known && old == st.mtime do continue
		if !known {
			sf_mtimes[strings.clone(d)] = st.mtime
			continue
		}
		if record_only do continue // a change is the poll's to see
		sf_mtimes[d] = st.mtime
		files_path_changed(d)
		changed = true
	}
	return changed
}

// The palette's direct entries: a listed file by label in a group, opened in SESSION (0: the
// current one, and none without one).
settings_file_action :: proc(group, label: string, session: u64 = 0) -> (Command, bool) {
	if session == 0 && cur() == nil do return nil, false
	for r in settings_file_rows() {
		if r.label == label && r.group == group && r.exists && r.kind == .File do return Open_File{path = r.path, session = session}, true
	}
	return nil, false
}

