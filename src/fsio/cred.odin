package fsio

// Pure, snapshot-based credential and secret path matching engine.
//
// Zero Deckhand internal imports: all provider directories, sensitive files, and
// sign-in inodes are passed via Credential_Snapshot and optional per-job
// Credential_Mark_Cache. Provider allowlist tables live here as the single source
// of truth so refusal policies never drift across core callers and background workers.

import "base:runtime"
import "core:path/filepath"
import "core:strings"

// Device + inode identity of a sign-in file (catches hard links under another name).
Cred_Id :: struct {
	dev, inode: u64,
}

// pi's sign-in files at the agent dir's top (pi 1.5.2): its providers' keys and OAuth tokens
// (auth.json; oauth.json, the older file pi still migrates from), its MCP servers' OAuth state
// (mcp-auth.json, pi's mcp extension), and the model store's (models-store.json).
// cursor-sdk*.json and intercom/ are matched apart.
PI_SIGN_IN_FILES :: [?]string{"auth.json", "oauth.json", "mcp-auth.json", "models-store.json"}

// Folders (names in lower case) whose files are secrets: named for them, or where tools keep
// theirs (.git/: its config may hold a token in a remote's URL).
SECRET_FOLDERS :: [?]string{
	"credential", "credentials", "secret", "secrets", "token", "tokens",
	".secret", ".secrets", ".ssh", ".gnupg", ".aws", ".azure", ".docker",
	".kube", ".git", ".password-store",
}

// Dotfiles (lower case) that hold secrets: tools' credential files (besides .env / .env.*).
SECRET_DOTFILES :: [?]string{
	".npmrc", ".netrc", ".pypirc", ".git-credentials", ".pgpass",
	".htpasswd", ".dockercfg", ".s3cfg", ".boto",
}

// Extensions (lower case) of data files: there a name with token, secret or credential is taken
// for one. In code or docs (.ts, .js, .md, .py...) such a name is about them, not one.
DATA_EXTENSIONS :: [?]string{"", ".json", ".jsonl", ".txt", ".yaml", ".yml", ".toml", ".ini", ".env", ".conf", ".cfg"}

// Key and certificate extensions (lower case) shared by secret_path and wt_secret_name.
SECRET_KEY_EXTENSIONS :: [?]string{".pem", ".key", ".p12", ".pfx", ".keystore", ".jks"}

// Extra macOS keychain extensions refused by secret_path.
SECRET_KEYCHAIN_EXTENSIONS :: [?]string{".keychain", ".keychain-db"}

// Dotfiles (lower case) refused by secret_path (show_secret / Atlas memory index).
// Deliberately excludes .env (handled by project-scoped policies like wt_secret_name / editor_file).
SECRET_PATH_DOTFILES :: [?]string{".envrc", ".netrc", ".npmrc", ".pypirc", ".htpasswd", ".git-credentials", ".pgpass"}

// SSH private key filename prefixes (lower case) shared by secret_path and wt_secret_name.
SECRET_SSH_KEY_PREFIXES :: [?]string{"id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"}

// Secret folders/files under $HOME (and its realpath) refused by secret_path.
SECRET_HOME_SUBPATHS :: [?]string{".ssh", ".aws", ".gnupg", ".kube", ".docker/config.json", ".config/gh/hosts.yml"}

// Claude Code user config allowlist inside a Claude config folder.
CLAUDE_CONFIG_FILES :: [?]string{"settings.json", "settings.local.json", "CLAUDE.md", "keybindings.json"}
CLAUDE_CONFIG_FOLDERS :: [?]string{"agents", "skills", "commands", "output-styles", "rules", "hooks", "themes", "workflows"}

// Codex user config allowlist (editable) and hooks (view-only) inside a Codex home.
CODEX_CONFIG_FILES :: [?]string{"config.toml", "AGENTS.md", "AGENTS.override.md"}
CODEX_CONFIG_FOLDERS :: [?]string{"prompts", "skills", "rules"}
CODEX_VIEW_FILES :: [?]string{"hooks.json"}
CODEX_VIEW_FOLDERS :: [?]string{"hooks"}

// Copilot CLI user config allowlist and well-known sensitive files/folders inside COPILOT_HOME.
COPILOT_CONFIG_FILES :: [?]string{"settings.json", "copilot-instructions.md", "lsp-config.json"}
COPILOT_CONFIG_FOLDERS :: [?]string{"instructions", "skills", "agents"}
COPILOT_SENSITIVE_FILES :: [?]string{"config.json", "providers.json", "mcp-config.json", "permissions-config.json", "session-store.db"}
COPILOT_SENSITIVE_FOLDERS :: [?]string{"mcp-oauth-config", "mcp-secrets"}

// Antigravity (agy) profile markers (stat only).
AGY_TOKEN_FILE :: "antigravity-acp/acp_token.json"
AGY_PROFILE_MARKS :: [?]string{AGY_TOKEN_FILE, "antigravity-acp/installation_id", "antigravity-cli/installation_id"}
AGY_GUARD_MARKS :: [?]string{AGY_TOKEN_FILE, "antigravity-acp/installation_id", "antigravity-cli/installation_id", "antigravity/installation_id"}

secret_folder :: proc(name: string) -> bool {
	for f in SECRET_FOLDERS do if name == f do return true
	return false
}

// A file name (lower case) that looks like it holds a secret: .env or .env.*, a known credential
// dotfile (SECRET_DOTFILES), a data file whose name says token, secret or credential, a key or
// certificate (.key, .pem, .p12), an SSH key (id_rsa, id_ed25519...).
secret_looking_name :: proc(name: string) -> bool {
	if name == ".env" || strings.has_prefix(name, ".env.") do return true
	for f in SECRET_DOTFILES do if name == f do return true
	if strings.has_prefix(name, "id_") do return true
	for ext in ([3]string{".key", ".pem", ".p12"}) do if strings.has_suffix(name, ext) do return true
	ext := strings.has_prefix(name, ".") && strings.count(name, ".") == 1 ? "" : filepath.ext(name)
	data := false
	for e in DATA_EXTENSIONS do if ext == e do data = true
	if !data do return false
	for w in ([3]string{"token", "secret", "credential"}) do if strings.contains(name, w) do return true
	return false
}

// Whether d is a user's home folder (another user's, or this one's when HOME is elsewhere).
user_home_dir :: proc(d: string) -> bool {
	parent := filepath.dir(d)
	return parent == "/Users" || parent == "/home" || d == "/root" || d == "/var/root"
}

// Whether p (under the Claude config folder c) is the user's config: a CLAUDE_CONFIG_FILES file
// at its top, or anything in a CLAUDE_CONFIG_FOLDERS folder.
claude_config_entry :: proc(p, c: string) -> bool {
	first, _, rest := strings.partition(p[len(c) + 1:], "/")
	for f in CLAUDE_CONFIG_FOLDERS do if first == f do return true
	if rest == "" do for f in CLAUDE_CONFIG_FILES do if first == f do return true
	return false
}

// Whether p (under the Antigravity profile d) is the user's own config agy reads:
// GEMINI.md and AGENTS.md at its top, its skills (config/skills/, antigravity-cli/skills/, config/skills.json).
agy_config_entry :: proc(p, d: string) -> bool {
	rel := p[len(d) + 1:]
	switch rel {
	case "GEMINI.md", "AGENTS.md", "config/skills.json": return true
	}
	return strings.has_prefix(rel, "config/skills/") || strings.has_prefix(rel, "antigravity-cli/skills/")
}

// Uncached stat-only check whether folder d directly holds Claude's sign-in or account file.
// Thread-safe: touches no globals.
claude_dir_marked :: proc(d: string, stat_kind: proc(path: string) -> Path_Kind = path_kind_raw) -> bool {
	if d == "" do return false
	sk := stat_kind != nil ? stat_kind : path_kind_raw
	for f in ([2]string{".credentials.json", ".claude.json"}) {
		if sk(strings.concatenate({d, "/", f}, context.temp_allocator)) == .File do return true
	}
	return false
}

// Whether folder d is guarded as an agy profile (agy's marks, or the Antigravity IDE's app data).
agy_profile_guarded :: proc(d: string, stat_kind: proc(path: string) -> Path_Kind = path_kind_raw) -> bool {
	if d == "" do return false
	sk := stat_kind != nil ? stat_kind : path_kind_raw
	for m in AGY_GUARD_MARKS {
		if sk(strings.concatenate({d, "/", m}, context.temp_allocator)) == .File do return true
	}
	return false
}

// Thread-safe, read-only snapshot of credential directories, files, and sign-in
// inodes. Built once on the main thread and queried on background worker threads
// or live via cred_match_path with zero global reads.
// Pass a job-owned Credential_Mark_Cache so per-directory folder-marker stats
// (.credentials.json/.claude.json and AGY_GUARD_MARKS) happen at most once per
// unique directory without touching global mark caches.
// All fields stay plain JSON-marshalable (ui_view.odin hashes marshaled snapshots).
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
	web_push_files:            [dynamic]string, // lowercase, cleaned
	ids:                       [dynamic]Cred_Id,
}

credential_snapshot_free :: proc(snap: ^Credential_Snapshot, allocator := context.allocator) {
	if snap == nil do return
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
	free_list(&snap.web_push_files, allocator)
	delete(snap.ids)
	snap^ = {}
}

// Job-owned, thread-safe per-directory folder-marker cache for cred_match_path.
Credential_Mark_Cache :: struct {
	dirs:      map[string]u8,
	allocator: runtime.Allocator,
}

CRED_MARK_CLAUDE :: u8(1 << 0)
CRED_MARK_AGY :: u8(1 << 1)

credential_mark_cache_init :: proc(allocator := context.allocator) -> Credential_Mark_Cache {
	return Credential_Mark_Cache{
		dirs      = make(map[string]u8, 64, allocator),
		allocator = allocator,
	}
}

credential_mark_cache_clear :: proc(cache: ^Credential_Mark_Cache) {
	if cache == nil || cache.dirs == nil do return
	alloc := cache.allocator.procedure != nil ? cache.allocator : context.allocator
	for k in cache.dirs do delete(k, alloc)
	clear(&cache.dirs)
}

credential_mark_cache_free :: proc(cache: ^Credential_Mark_Cache) {
	if cache == nil do return
	alloc := cache.allocator.procedure != nil ? cache.allocator : context.allocator
	for k in cache.dirs do delete(k, alloc)
	delete(cache.dirs)
	cache^ = {}
}

@(private = "file")
cred_dir_marks :: proc(cache: ^Credential_Mark_Cache, d: string, stat_kind: proc(path: string) -> Path_Kind) -> u8 {
	if bits, ok := cache.dirs[d]; ok do return bits
	bits: u8 = 0
	if claude_dir_marked(d, stat_kind) do bits |= CRED_MARK_CLAUDE
	if agy_profile_guarded(d, stat_kind) do bits |= CRED_MARK_AGY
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
cred_claude_marked :: proc(d: string, marks: ^Credential_Mark_Cache, stat_kind: proc(path: string) -> Path_Kind) -> bool {
	if marks == nil do return claude_dir_marked(d, stat_kind)
	return (cred_dir_marks(marks, d, stat_kind) & CRED_MARK_CLAUDE) != 0
}

@(private = "file")
cred_agy_marked :: proc(d: string, marks: ^Credential_Mark_Cache, stat_kind: proc(path: string) -> Path_Kind) -> bool {
	if marks == nil do return agy_profile_guarded(d, stat_kind)
	return (cred_dir_marks(marks, d, stat_kind) & CRED_MARK_AGY) != 0
}

// Pure device+inode match against a snapshotted credential ID slice.
cred_inode_match :: proc(dev, inode: u64, ids: []Cred_Id) -> bool {
	for c in ids do if c.dev == dev && c.inode == inode do return true
	return false
}

// Pure snapshot credential check shared by read_fd and fsnap_refuse.
cred_refuse_snap :: proc(
	creds: ^Credential_Snapshot,
	marks: ^Credential_Mark_Cache,
	path, real: string,
	regular: bool,
	stamp: Disk_Stamp,
	stat_kind: proc(path: string) -> Path_Kind = path_kind_raw,
) -> string {
	if !regular || creds == nil do return ""
	if cred_inode_match(stamp.dev, stamp.inode, creds.ids[:]) do return "credential path refused"
	if cred_match_path(real != "" ? real : path, creds, marks, stat_kind) do return "credential path refused"
	return ""
}

// Single pure credential path matcher against a Credential_Snapshot (zero global reads).
// Handles pi agent dir, Claude Code, Codex, Antigravity (agy), Copilot, and Web Push
// credential rules identically across live callers and background workers, including the
// parent-directory folder-marker walks of Claude and Antigravity.
// When marks is non-nil, each directory's marker stat is cached once per cache lifetime.
cred_match_path :: proc(
	path: string,
	snap: ^Credential_Snapshot,
	marks: ^Credential_Mark_Cache = nil,
	stat_kind: proc(path: string) -> Path_Kind = path_kind_raw,
) -> bool {
	if path == "" || snap == nil do return false
	sk := stat_kind != nil ? stat_kind : path_kind_raw
	clean, _ := filepath.clean(path, context.temp_allocator)
	lp := strings.to_lower(clean, context.temp_allocator)
	base := filepath.base(clean)
	lbase := strings.to_lower(base, context.temp_allocator)

	snap_under :: proc(p, dir: string) -> bool {
		return dir != "" && len(p) > len(dir) && strings.has_prefix(p, dir) && p[len(dir)] == '/'
	}
	home_or_above :: proc(d, home, real_home: string) -> bool {
		if d == "" || d == "/" || d == "." do return true
		for h0 in ([2]string{home, real_home}) {
			h := strings.trim_right(h0, "/")
			if h != "" && (d == h || snap_under(h, d)) do return true
		}
		return false
	}

	// 1) Pi agent dir rules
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

	// 2) Claude Code rules (including parent-dir marker walk)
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
			if !user_home_dir(d) && cred_claude_marked(d, marks, sk) {
				if !claude_config_entry(clean, d) do return true
				break
			}
			next := filepath.dir(d)
			if next == d do break
			d = next
		}
	}

	// 3) Codex rules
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

	// 4) Antigravity / agy rules (including parent-dir marker walk)
	for f in ([3]string{"acp_token.json", "oauth_creds.json", "google_accounts.json"}) {
		if strings.equal_fold(base, f) do return true
	}
	for c in snap.agy_dirs {
		if home_or_above(c, snap.home, snap.real_home) || !snap_under(clean, c) do continue
		if (snap.agy_profiles_root != "" && c == snap.agy_profiles_root) || (snap.agy_profiles_root_real != "" && c == snap.agy_profiles_root_real) do return true
		if !agy_config_entry(clean, c) do return true
	}
	for d := filepath.dir(clean); !home_or_above(d, snap.home, snap.real_home); {
		if !user_home_dir(d) && cred_agy_marked(d, marks, sk) && !agy_config_entry(clean, d) do return true
		next := filepath.dir(d)
		if next == d do break
		d = next
	}

	// 5) Copilot rules (case-insensitive for APFS parity)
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

	// 6) Web Push credential files (case-insensitive for APFS parity)
	for f in snap.web_push_files {
		if f != "" && lp == f do return true
	}

	return false
}

// Pure general secret-path matcher (zero global or env reads): keys, tokens, keychains,
// secret dotfiles, and home-folder credential directories. Backs both show_secret and
// Atlas's background memory indexer.
secret_path :: proc(path, home, real_home: string) -> bool {
	if path == "" do return false
	base := strings.to_lower(filepath.base(path), context.temp_allocator)
	for f in SECRET_PATH_DOTFILES do if base == f do return true
	for pre in SECRET_SSH_KEY_PREFIXES do if strings.has_prefix(base, pre) do return true
	for ext in SECRET_KEY_EXTENSIONS do if strings.has_suffix(base, ext) do return true
	for ext in SECRET_KEYCHAIN_EXTENSIONS do if strings.has_suffix(base, ext) do return true
	if strings.contains(path, "/Library/Keychains/") do return true
	for h0 in ([2]string{home, real_home}) {
		h := strings.trim_right(h0, "/")
		if h == "" do continue
		for d in SECRET_HOME_SUBPATHS {
			x := strings.concatenate({h, "/", d}, context.temp_allocator)
			if path == x || strings.has_prefix(path, strings.concatenate({x, "/"}, context.temp_allocator)) do return true
		}
	}
	return false
}
