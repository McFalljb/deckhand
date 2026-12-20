package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:path/filepath"
import "core:strings"
import "core:sys/posix"
import "core:testing"

when ODIN_TEST {

// Verifies 1:1 parity between live settings_credential / settings_credential_name,
// snapshot fsio_cred_match_path (both uncached and with Credential_Mark_Cache),
// and Memory_Sync_Job across tests/credential-paths/cases.json plus Copilot, Web Push,
// Claude settings.local.json, and Claude/Antigravity marker-walk cases.
@(test)
fsio_cred_fixture_and_provider_parity :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)

	// Load the shared cross-language fixture (repo root or parent when run from src/core).
	data, rerr := os.read_entire_file("tests/credential-paths/cases.json", context.temp_allocator)
	if rerr != nil {
		data, rerr = os.read_entire_file("../../tests/credential-paths/cases.json", context.temp_allocator)
	}
	testing.expect(t, rerr == nil, "read tests/credential-paths/cases.json")
	if rerr != nil do return
	v, jerr := json.parse(data, allocator = context.temp_allocator)
	testing.expect(t, jerr == nil, "parse cases.json")
	if jerr != nil do return

	root := tk_dir(t, "fsio-cred-parity")
	home := fmt.tprintf("%s/home", root)
	data_root := fmt.tprintf("%s/data", root)
	agy_data := fmt.tprintf("%s/antigravity", data_root)
	testing.expect(t, os.make_directory_all(home) == nil)
	testing.expect(t, os.make_directory_all(agy_data) == nil)

	// Isolate env & global home_root.
	tk_env(t, "HOME", home)
	tk_env(t, "DECKHAND_DATA_DIR", data_root)
	old_pi, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	old_cl, had_cl := os.lookup_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_cx, had_cx := os.lookup_env("CODEX_HOME", context.temp_allocator)
	old_cp, had_cp := os.lookup_env("COPILOT_HOME", context.temp_allocator)
	old_xdg, had_xdg := os.lookup_env("XDG_CONFIG_HOME", context.temp_allocator)
	os.unset_env("PI_CODING_AGENT_DIR")
	os.unset_env("CLAUDE_CONFIG_DIR")
	os.unset_env("CODEX_HOME")
	os.unset_env("COPILOT_HOME")
	os.unset_env("XDG_CONFIG_HOME")
	prev_home_root := home_root
	home_root = data_root
	defer {
		home_root = prev_home_root
		if had_pi do os.set_env("PI_CODING_AGENT_DIR", old_pi)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		if had_cl do os.set_env("CLAUDE_CONFIG_DIR", old_cl)
		else do os.unset_env("CLAUDE_CONFIG_DIR")
		if had_cx do os.set_env("CODEX_HOME", old_cx)
		else do os.unset_env("CODEX_HOME")
		if had_cp do os.set_env("COPILOT_HOME", old_cp)
		else do os.unset_env("COPILOT_HOME")
		if had_xdg do os.set_env("XDG_CONFIG_HOME", old_xdg)
		else do os.unset_env("XDG_CONFIG_HOME")
		agy_accounts_refresh()
		claude_marks_forget()
	}

	expand :: proc(p, home, agy_data: string) -> string {
		if strings.has_prefix(p, "~/") do return fmt.tprintf("%s/%s", home, p[2:])
		if strings.has_prefix(p, "@data/") do return fmt.tprintf("%s/%s", agy_data, p[6:])
		return p
	}

	obj := v.(json.Object)
	for f in obj["files"].(json.Array) {
		p := expand(string(f.(json.String)), home, agy_data)
		testing.expectf(t, tk_write(p, ""), "seed fixture file %s", p)
	}

	// Extra marker-walk & provider fixtures:
	// 1) Web Push credential files in home_root (closes prior credential_path_snap omission)
	vapid_p := web_push_vapid_path()
	subs_p := web_push_subs_path()
	testing.expect(t, tk_write(vapid_p, `{"v":1}`), "seed web push vapid")
	testing.expect(t, tk_write(subs_p, `[]`), "seed web push subs")
	// Hard link to web_push_vapid.json under an ordinary project path (caught by snap.ids)
	vapid_hl := fmt.tprintf("%s/proj/vapid_hardlink.txt", home)
	testing.expect(t, os.make_directory_all(filepath.dir(vapid_hl)) == nil)
	testing.expect(t, posix.link(strings.clone_to_cstring(vapid_p, context.temp_allocator), strings.clone_to_cstring(vapid_hl, context.temp_allocator)) == .OK)

	// 2) Nested Antigravity profile inside ~/.gemini/config/skills/nested-prof
	nested_agy := fmt.tprintf("%s/.gemini/config/skills/nested-prof", home)
	testing.expect(t, tk_write(fmt.tprintf("%s/antigravity-acp/installation_id", nested_agy), "id"))

	// 3) Unregistered Claude profile discovered only via parent-dir marker walk
	walk_claude := fmt.tprintf("%s/misc/claude-backup", home)
	testing.expect(t, tk_write(fmt.tprintf("%s/.credentials.json", walk_claude), "{}"))

	agy_accounts_refresh()
	claude_marks_forget()

	snap := credential_snapshot(context.allocator)
	defer credential_snapshot_free(&snap, context.allocator)
	marks := credential_mark_cache_init(context.allocator)
	defer credential_mark_cache_free(&marks)

	// Credential_Snapshot must remain JSON-marshalable (ui_view.odin hashes it).
	encoded, merr := json.marshal(snap, {}, context.temp_allocator)
	testing.expect(t, merr == nil && len(encoded) > 0, "Credential_Snapshot marshals cleanly")

	// 1) All cases in tests/credential-paths/cases.json
	cases := obj["cases"].(json.Array)
	testing.expect(t, len(cases) > 20)
	true_hits, false_hits := 0, 0
	for cv in cases {
		c := cv.(json.Object)
		raw := string(c["path"].(json.String))
		p := expand(raw, home, agy_data)
		want := bool(c["credential"].(json.Boolean))
		got_live := settings_credential(p)
		got_name := settings_credential_name(p)
		got_snap := fsio_cred_match_path(p, &snap, nil)
		got_cached := fsio_cred_match_path(p, &snap, &marks)
		got_compat := credential_path_snap(p, &snap, &marks)
		testing.expectf(t, got_live == want, "cases.json live %s: got %v want %v", raw, got_live, want)
		testing.expectf(t, got_name == want, "cases.json name %s: got %v want %v", raw, got_name, want)
		testing.expectf(t, got_snap == want, "cases.json snap %s: got %v want %v", raw, got_snap, want)
		testing.expectf(t, got_cached == want, "cases.json cached %s: got %v want %v", raw, got_cached, want)
		testing.expectf(t, got_compat == want, "cases.json compat %s: got %v want %v", raw, got_compat, want)
		if want do true_hits += 1
		else do false_hits += 1
	}
	testing.expect(t, true_hits > 0 && false_hits > 0, "sometimes: both credential and allowed cases ran")

	// 2) Extended parity matrix: Copilot, Web Push, settings.local.json, marker walks
	Extra_Case :: struct {
		path: string,
		want: bool,
		why:  string,
	}
	extras := []Extra_Case{
		// Copilot allowlist & fail-closed denials (including mixed-case APFS parity)
		{fmt.tprintf("%s/.copilot/settings.json", home), false, "copilot settings.json allowed"},
		{fmt.tprintf("%s/.copilot/copilot-instructions.md", home), false, "copilot instructions allowed"},
		{fmt.tprintf("%s/.copilot/skills/a/SKILL.md", home), false, "copilot skill allowed"},
		{fmt.tprintf("%s/.copilot/config.json", home), true, "copilot config.json denied"},
		{fmt.tprintf("%s/.copilot/mcp-config.json", home), true, "copilot mcp-config.json denied"},
		{fmt.tprintf("%s/.copilot/session-state/id/events.jsonl", home), true, "copilot session-state denied"},
		{fmt.tprintf("%s/.COPILOT/MCP-CONFIG.JSON", home), true, "copilot mixed-case denied"},
		// Web Push files (logical, mixed-case, and ordinary sibling in data_root)
		{vapid_p, true, "web push vapid denied in snapshot and live"},
		{subs_p, true, "web push subscriptions denied in snapshot and live"},
		{strings.to_upper(vapid_p, context.temp_allocator), true, "web push vapid uppercase denied"},
		{fmt.tprintf("%s/workspace.json", data_root), false, "ordinary file in data_root allowed"},
		// Claude settings.local.json and marker-walk parity
		{fmt.tprintf("%s/.claude/settings.local.json", home), false, "claude settings.local.json allowed"},
		{fmt.tprintf("%s/settings.local.json", walk_claude), false, "marker-walk claude settings.local.json allowed"},
		{fmt.tprintf("%s/CLAUDE.md", walk_claude), false, "marker-walk claude CLAUDE.md allowed"},
		{fmt.tprintf("%s/projects/p/sess.jsonl", walk_claude), true, "marker-walk claude transcript denied"},
		{fmt.tprintf("%s/unknown-state.json", walk_claude), true, "marker-walk claude state denied"},
		// Antigravity GEMINI.md / AGENTS.md / nested profile marker walk
		{fmt.tprintf("%s/.gemini/GEMINI.md", home), false, "agy GEMINI.md allowed"},
		{fmt.tprintf("%s/.gemini/AGENTS.md", home), false, "agy AGENTS.md allowed"},
		{fmt.tprintf("%s/antigravity-acp/settings.json", nested_agy), true, "nested agy profile inside skills denied"},
	}
	for tc in extras {
		got_live := settings_credential_name(tc.path)
		got_snap := fsio_cred_match_path(tc.path, &snap, nil)
		got_cached := fsio_cred_match_path(tc.path, &snap, &marks)
		testing.expectf(t, got_live == tc.want, "extra live (%s): %s got %v want %v", tc.why, tc.path, got_live, tc.want)
		testing.expectf(t, got_snap == tc.want, "extra snap (%s): %s got %v want %v", tc.why, tc.path, got_snap, tc.want)
		testing.expectf(t, got_cached == tc.want, "extra cached (%s): %s got %v want %v", tc.why, tc.path, got_cached, tc.want)
	}
	testing.expect(t, len(marks.dirs) > 0, "sometimes: Credential_Mark_Cache populated during marker walks")

	// Hard link to web_push_vapid.json caught via snap.ids and settings_credential
	hl_kind, hl_st := path_stat(vapid_hl)
	testing.expect(t, hl_kind == .File, "hard link exists")
	testing.expect(t, fsio_cred_inode_match(hl_st.dev, hl_st.inode, snap.ids[:]), "web push hard link caught by snap.ids")
	testing.expect(t, settings_credential(vapid_hl), "web push hard link caught by settings_credential")

	// 3) COPILOT_HOME set to HOME (too high): sensitive files/folders still protected in both live & snap
	os.set_env("COPILOT_HOME", home)
	snap_high := credential_snapshot(context.allocator, include_ids = false)
	defer credential_snapshot_free(&snap_high, context.allocator)
	for rel in ([]string{"mcp-config.json", "mcp-oauth-config/token.json", "MCP-SECRETS/key.json"}) {
		p := fmt.tprintf("%s/%s", home, rel)
		testing.expectf(t, settings_credential_name(p), "too-high COPILOT_HOME live %s", rel)
		testing.expectf(t, fsio_cred_match_path(p, &snap_high), "too-high COPILOT_HOME snap %s", rel)
	}
	testing.expect(t, !fsio_cred_match_path(fmt.tprintf("%s/proj/README.md", home), &snap_high), "too-high COPILOT_HOME keeps ordinary project files allowed")
	os.unset_env("COPILOT_HOME")

	// 4) Memory_Sync_Job embeds Credential_Snapshot + Credential_Mark_Cache cleanly
	job := memory_sync_job_make(full = false)
	defer memory_sync_job_free(job)
	for tc in extras {
		got_job := fsio_cred_match_path(tc.path, &job.creds, &job.cred_marks)
		testing.expectf(t, got_job == tc.want, "Memory_Sync_Job (%s): %s got %v want %v", tc.why, tc.path, got_job, tc.want)
	}
	testing.expect(t, fsio_cred_inode_match(hl_st.dev, hl_st.inode, job.creds.ids[:]), "Memory_Sync_Job catches web push hard link inode")

	// 5) Symlinked home_root resolves Web Push realpath in snapshot mode
	link_data := fmt.tprintf("%s/data-link", root)
	testing.expect(t, os.symlink(data_root, link_data) == nil)
	home_root = link_data
	snap_sym := credential_snapshot(context.allocator, include_ids = false)
	defer credential_snapshot_free(&snap_sym, context.allocator)
	testing.expect(t, fsio_cred_match_path(fmt.tprintf("%s/%s", link_data, WEB_PUSH_VAPID_FILE), &snap_sym), "symlinked home_root logical web push path denied")
	testing.expect(t, fsio_cred_match_path(fs_real(vapid_p), &snap_sym), "symlinked home_root real web push path denied")
	home_root = data_root

	// 6) Live mark cache does not latch a miss during fsnap_reading and respects claude_marks_forget()
	latch_dir := fmt.tprintf("%s/misc/latch-check", home)
	latch_secret := fmt.tprintf("%s/notes.txt", latch_dir)
	testing.expect(t, tk_write(fmt.tprintf("%s/.credentials.json", latch_dir), "{}"))
	testing.expect(t, tk_write(latch_secret, "x"))
	claude_marks_forget()
	prev_fsnap := fsnap_on
	fsnap_reset()
	fsnap_on = true
	defer {
		fsnap_reset()
		fsnap_on = prev_fsnap
	}
	{
		fsnap_scope()
		testing.expect(t, fsnap_reading, "fsnap_reading active")
		testing.expect(t, !settings_credential_name(latch_secret), "snapshot miss before pass is not known to be a credential")
	}
	testing.expect(t, settings_credential_name(latch_secret), "miss under fsnap_reading was not latched into live_marks")
}

// Verifies 1:1 parity between fsio_secret_path and show_secret across all secret rules
// and allowed non-secrets, including symlinked $HOME resolution.
@(test)
fsio_secret_path_parity :: proc(t: ^testing.T) {
	context.allocator = tk_atlas_lock(t)

	root := tk_dir(t, "fsio-secret-parity")
	real_home := fmt.tprintf("%s/real-home", root)
	link_home := fmt.tprintf("%s/link-home", root)
	testing.expect(t, os.make_directory_all(real_home) == nil)
	testing.expect(t, os.symlink(real_home, link_home) == nil)

	tk_env(t, "HOME", link_home)
	canon_home := fs_real(link_home)

	Case :: struct {
		path: string,
		want: bool,
	}
	cases := []Case{
		// Empty & ordinary paths
		{"", false},
		{fmt.tprintf("%s/proj/main.odin", link_home), false},
		{fmt.tprintf("%s/proj/.env", link_home), false}, // .env is NOT refused by show_secret/fsio_secret_path
		{fmt.tprintf("%s/proj/.env.example", link_home), false},
		{fmt.tprintf("%s/.docker/other.json", link_home), false},
		{fmt.tprintf("%s/.config/gh/config.yml", link_home), false},
		// Secret dotfiles (mixed case)
		{fmt.tprintf("%s/proj/.envrc", link_home), true},
		{fmt.tprintf("%s/proj/.NETRC", link_home), true},
		{fmt.tprintf("%s/proj/.npmrc", link_home), true},
		{fmt.tprintf("%s/proj/.pypirc", link_home), true},
		{fmt.tprintf("%s/proj/.htpasswd", link_home), true},
		{fmt.tprintf("%s/proj/.git-credentials", link_home), true},
		{fmt.tprintf("%s/proj/.pgpass", link_home), true},
		// SSH keys
		{fmt.tprintf("%s/proj/id_rsa", link_home), true},
		{fmt.tprintf("%s/proj/id_dsa", link_home), true},
		{fmt.tprintf("%s/proj/id_ecdsa", link_home), true},
		{fmt.tprintf("%s/proj/ID_ED25519", link_home), true},
		// Key / cert / keychain extensions
		{fmt.tprintf("%s/proj/tls.pem", link_home), true},
		{fmt.tprintf("%s/proj/tls.KEY", link_home), true},
		{fmt.tprintf("%s/proj/cert.p12", link_home), true},
		{fmt.tprintf("%s/proj/cert.pfx", link_home), true},
		{fmt.tprintf("%s/proj/app.keystore", link_home), true},
		{fmt.tprintf("%s/proj/trust.jks", link_home), true},
		{fmt.tprintf("%s/proj/login.keychain", link_home), true},
		{fmt.tprintf("%s/proj/login.keychain-db", link_home), true},
		// macOS Keychains path
		{"/Users/alice/Library/Keychains/login.db", true},
		// Home subpaths via both logical link_home and resolved real_home
		{fmt.tprintf("%s/.ssh", link_home), true},
		{fmt.tprintf("%s/.ssh/config", link_home), true},
		{fmt.tprintf("%s/.ssh/config", canon_home), true},
		{fmt.tprintf("%s/.aws/credentials", link_home), true},
		{fmt.tprintf("%s/.aws/credentials", canon_home), true},
		{fmt.tprintf("%s/.gnupg/secring.gpg", canon_home), true},
		{fmt.tprintf("%s/.kube/config", link_home), true},
		{fmt.tprintf("%s/.docker/config.json", link_home), true},
		{fmt.tprintf("%s/.docker/config.json", canon_home), true},
		{fmt.tprintf("%s/.config/gh/hosts.yml", link_home), true},
		{fmt.tprintf("%s/.config/gh/hosts.yml", canon_home), true},
	}

	for tc in cases {
		got_pure := fsio_secret_path(tc.path, link_home, canon_home)
		got_show := show_secret(tc.path)
		got_show_rh := show_secret(tc.path, canon_home)
		testing.expectf(t, got_pure == tc.want, "fsio_secret_path(%q): got %v want %v", tc.path, got_pure, tc.want)
		testing.expectf(t, got_show == tc.want, "show_secret(%q): got %v want %v", tc.path, got_show, tc.want)
		testing.expectf(t, got_show_rh == tc.want, "show_secret(%q, rh): got %v want %v", tc.path, got_show_rh, tc.want)
	}
}

// Verifies shared tables (secret_folder, secret_looking_name) and basename policies
// (wt_secret_name, skill_asset_is_credential_name) plus leaf-module hygiene of fsio_cred.odin.
@(test)
fsio_cred_shared_tables_and_leaf_discipline :: proc(t: ^testing.T) {
	// secret_folder & secret_looking_name
	testing.expect(t, secret_folder(".ssh") && secret_folder("secrets") && secret_folder(".git"))
	testing.expect(t, !secret_folder("src") && !secret_folder("skills"))
	testing.expect(t, secret_looking_name(".env") && secret_looking_name(".env.local") && secret_looking_name("api-token.json") && secret_looking_name("server.pem"))
	testing.expect(t, !secret_looking_name("tokens.md") && !secret_looking_name("token.ts") && !secret_looking_name("settings.json"))

	// wt_secret_name composes shared key extensions, SSH prefixes, and secret dotfiles
	for s in ([]string{".env", ".env.prod", "my_secret.md", "id_rsa", "id_dsa", "id_ed25519", "cert.pem", "trust.jks", ".npmrc", ".git-credentials", "auth.json"}) {
		testing.expectf(t, wt_secret_name(s), "wt_secret_name(%q) should be true", s)
	}
	for ok_name in ([]string{"main.odin", "README.md", "settings.json"}) {
		testing.expectf(t, !wt_secret_name(ok_name), "wt_secret_name(%q) should be false", ok_name)
	}

	// skill_asset_is_credential_name composes secret_folder, secret_looking_name, PI_SIGN_IN_FILES
	testing.expect(t, skill_asset_is_credential_name(".ssh", true))
	testing.expect(t, !skill_asset_is_credential_name("scripts", true))
	for s in ([]string{"auth.json", "oauth.json", "mcp-auth.json", "models-store.json", ".claude.json", "acp_token.json", "vault.kdbx", ".env.local", "key.pem"}) {
		testing.expectf(t, skill_asset_is_credential_name(s, false), "skill_asset_is_credential_name(%q) should be true", s)
	}
	testing.expect(t, !skill_asset_is_credential_name("SKILL.md", false))

	// Leaf-module discipline: src/fsio/cred.odin must not read state, Settings, or env vars.
	src, err := os.read_entire_file("src/fsio/cred.odin", context.temp_allocator)
	if err != nil {
		src, err = os.read_entire_file("../fsio/cred.odin", context.temp_allocator)
	}
	testing.expect(t, err == nil, "read src/fsio/cred.odin")
	if err == nil {
		code := string(src)
		testing.expect(t, !strings.contains(code, "state."), "src/fsio/cred.odin must not reference state.*")
		testing.expect(t, !strings.contains(code, "os.get_env"), "src/fsio/cred.odin must not read env vars directly")
		testing.expect(t, !strings.contains(code, "os.lookup_env"), "src/fsio/cred.odin must not read env vars directly")
	}
}

} // when ODIN_TEST
