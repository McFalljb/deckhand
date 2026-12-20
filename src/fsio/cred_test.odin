package fsio

// Pure unit tests for cred.odin: provider allowlists, Credential_Snapshot matching,
// Credential_Mark_Cache caching, JSON marshalability, inode matching, cred_refuse_snap,
// secret_path rules, and shared helper predicates.

import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"

when ODIN_TEST {
	@(test)
	cred_match_path_all_providers_and_mark_cache :: proc(t: ^testing.T) {
		root := test_dir(t, "fsio-cred-pure")
		home := fmt.tprintf("%s/home", root)
		data_root := fmt.tprintf("%s/data", root)
		testing.expect(t, os.make_directory_all(home) == nil)
		testing.expect(t, os.make_directory_all(data_root) == nil)

		pi_dir := fmt.tprintf("%s/.pi/agent", home)
		claude_dir := fmt.tprintf("%s/.claude", home)
		codex_dir := fmt.tprintf("%s/.codex", home)
		agy_dir := fmt.tprintf("%s/.gemini", home)
		agy_profiles := fmt.tprintf("%s/antigravity/profiles", data_root)
		copilot_dir := fmt.tprintf("%s/.copilot", home)
		vapid := fmt.tprintf("%s/web_push_vapid.json", data_root)

		// Unregistered marker-walk directories on disk.
		walk_claude := fmt.tprintf("%s/misc/claude-backup", home)
		testing.expect(t, test_write(fmt.tprintf("%s/.credentials.json", walk_claude), "{}"))
		nested_agy := fmt.tprintf("%s/config/skills/nested-prof", agy_dir)
		testing.expect(t, test_write(fmt.tprintf("%s/antigravity-acp/installation_id", nested_agy), "id"))

		snap: Credential_Snapshot
		snap.home = strings.clone(home)
		snap.real_home = strings.clone(home)
		append(&snap.pi_agent_dirs, strings.to_lower(pi_dir))
		append(&snap.claude_dirs, strings.clone(claude_dir))
		append(&snap.codex_dirs, strings.clone(codex_dir))
		append(&snap.codex_auth_files, fmt.aprintf("%s/auth.json", codex_dir))
		append(&snap.agy_dirs, strings.clone(agy_dir))
		append(&snap.agy_dirs, strings.clone(agy_profiles))
		snap.agy_profiles_root = strings.clone(agy_profiles)
		snap.agy_profiles_root_real = strings.clone(agy_profiles)
		append(&snap.copilot_dirs, strings.to_lower(copilot_dir))
		append(&snap.copilot_sensitive_files, strings.to_lower(fmt.tprintf("%s/mcp-config.json", home)))
		append(&snap.copilot_sensitive_folders, strings.to_lower(fmt.tprintf("%s/mcp-secrets", home)))
		append(&snap.web_push_files, strings.to_lower(vapid))
		append(&snap.ids, Cred_Id{dev = 42, inode = 9999})
		defer credential_snapshot_free(&snap)

		// Credential_Snapshot must remain JSON-marshalable.
		encoded, merr := json.marshal(snap, {}, context.temp_allocator)
		testing.expect(t, merr == nil && len(encoded) > 0, "Credential_Snapshot marshals cleanly")

		marks := credential_mark_cache_init()
		defer credential_mark_cache_free(&marks)

		Case :: struct {
			path: string,
			want: bool,
			why:  string,
		}
		cases := []Case{
			// Pi agent dir
			{fmt.tprintf("%s/auth.json", pi_dir), true, "pi auth.json denied"},
			{fmt.tprintf("%s/cursor-sdk-1.json", pi_dir), true, "pi cursor-sdk*.json denied"},
			{fmt.tprintf("%s/intercom/state.json", pi_dir), true, "pi intercom/ denied"},
			{fmt.tprintf("%s/secrets/a.txt", pi_dir), true, "pi secrets/ folder denied"},
			{fmt.tprintf("%s/settings.json", pi_dir), false, "pi settings.json allowed"},
			// Claude (configured + marker walk)
			{fmt.tprintf("%s/settings.json", claude_dir), false, "claude settings.json allowed"},
			{fmt.tprintf("%s/settings.local.json", claude_dir), false, "claude settings.local.json allowed"},
			{fmt.tprintf("%s/projects/p/s.jsonl", claude_dir), true, "claude transcript denied"},
			{fmt.tprintf("%s/CLAUDE.md", walk_claude), false, "marker-walk claude CLAUDE.md allowed"},
			{fmt.tprintf("%s/unknown-state.json", walk_claude), true, "marker-walk claude state denied"},
			// Codex
			{fmt.tprintf("%s/config.toml", codex_dir), false, "codex config.toml allowed"},
			{fmt.tprintf("%s/hooks.json", codex_dir), false, "codex hooks.json allowed"},
			{fmt.tprintf("%s/auth.json", codex_dir), true, "codex auth.json denied"},
			{fmt.tprintf("%s/sessions/s.jsonl", codex_dir), true, "codex sessions denied"},
			// Antigravity (configured + profiles root + nested marker walk)
			{fmt.tprintf("%s/GEMINI.md", agy_dir), false, "agy GEMINI.md allowed"},
			{fmt.tprintf("%s/config/skills/a/SKILL.md", agy_dir), false, "agy skill allowed"},
			{fmt.tprintf("%s/antigravity-acp/acp_token.json", agy_dir), true, "agy token denied"},
			{fmt.tprintf("%s/default/GEMINI.md", agy_profiles), true, "agy profiles root denied wholesale"},
			{fmt.tprintf("%s/antigravity-acp/settings.json", nested_agy), true, "nested agy profile denied"},
			// Copilot (configured + too-high sensitive files/folders)
			{fmt.tprintf("%s/settings.json", copilot_dir), false, "copilot settings.json allowed"},
			{fmt.tprintf("%s/skills/a/SKILL.md", copilot_dir), false, "copilot skill allowed"},
			{fmt.tprintf("%s/config.json", copilot_dir), true, "copilot config.json denied"},
			{fmt.tprintf("%s/MCP-CONFIG.JSON", home), true, "too-high copilot sensitive file denied"},
			{fmt.tprintf("%s/MCP-SECRETS/k.json", home), true, "too-high copilot sensitive folder denied"},
			// Web Push & ordinary files
			{vapid, true, "web push vapid denied"},
			{strings.to_upper(vapid, context.temp_allocator), true, "web push vapid mixed-case denied"},
			{fmt.tprintf("%s/proj/README.md", home), false, "ordinary project file allowed"},
		}
		for tc in cases {
			got_uncached := cred_match_path(tc.path, &snap, nil)
			got_cached := cred_match_path(tc.path, &snap, &marks)
			testing.expectf(t, got_uncached == tc.want, "uncached (%s): got %v want %v", tc.why, got_uncached, tc.want)
			testing.expectf(t, got_cached == tc.want, "cached (%s): got %v want %v", tc.why, got_cached, tc.want)
		}
		testing.expect(t, len(marks.dirs) > 0, "sometimes: Credential_Mark_Cache populated")
		credential_mark_cache_clear(&marks)
		testing.expect_value(t, len(marks.dirs), 0)

		// Custom stat_kind hook overrides disk marker stats (e.g. fsnap integration seam).
		always_missing :: proc(_: string) -> Path_Kind { return .Missing }
		testing.expect(t, !cred_match_path(fmt.tprintf("%s/unknown-state.json", walk_claude), &snap, nil, always_missing))

		// Inode matching and cred_refuse_snap.
		testing.expect(t, cred_inode_match(42, 9999, snap.ids[:]))
		testing.expect(t, !cred_inode_match(42, 1234, snap.ids[:]))
		testing.expect(t, cred_refuse_snap(&snap, nil, "/ordinary", "/ordinary", true, {dev = 42, inode = 9999}) != "")
		testing.expect_value(t, cred_refuse_snap(&snap, nil, "/ordinary", "/ordinary", false, {dev = 42, inode = 9999}), "")
		testing.expect_value(t, cred_refuse_snap(&snap, nil, fmt.tprintf("%s/proj/README.md", home), "", true, {dev = 1, inode = 1}), "")
	}

	@(test)
	secret_path_and_shared_tables :: proc(t: ^testing.T) {
		home := "/Users/alice"
		real_home := "/System/Volumes/Data/Users/alice"

		Case :: struct {
			path: string,
			want: bool,
		}
		cases := []Case{
			{"", false},
			{fmt.tprintf("%s/proj/main.odin", home), false},
			{fmt.tprintf("%s/proj/.env", home), false},
			{fmt.tprintf("%s/proj/.envrc", home), true},
			{fmt.tprintf("%s/proj/.NETRC", home), true},
			{fmt.tprintf("%s/proj/id_rsa", home), true},
			{fmt.tprintf("%s/proj/ID_ED25519", home), true},
			{fmt.tprintf("%s/proj/tls.pem", home), true},
			{fmt.tprintf("%s/proj/tls.KEY", home), true},
			{fmt.tprintf("%s/proj/login.keychain-db", home), true},
			{"/Users/alice/Library/Keychains/login.db", true},
			{fmt.tprintf("%s/.ssh/config", home), true},
			{fmt.tprintf("%s/.ssh/config", real_home), true},
			{fmt.tprintf("%s/.aws/credentials", real_home), true},
			{fmt.tprintf("%s/.docker/config.json", home), true},
			{fmt.tprintf("%s/.config/gh/hosts.yml", real_home), true},
		}
		for tc in cases {
			testing.expectf(t, secret_path(tc.path, home, real_home) == tc.want, "secret_path(%q)", tc.path)
		}

		testing.expect(t, secret_folder(".ssh") && secret_folder("secrets") && secret_folder(".git"))
		testing.expect(t, !secret_folder("src") && !secret_folder("skills"))
		testing.expect(t, secret_looking_name(".env") && secret_looking_name(".env.local") && secret_looking_name("api-token.json") && secret_looking_name("server.pem"))
		testing.expect(t, !secret_looking_name("tokens.md") && !secret_looking_name("token.ts") && !secret_looking_name("settings.json"))
		testing.expect(t, user_home_dir("/Users/alice") && user_home_dir("/home/bob") && user_home_dir("/root") && !user_home_dir("/tmp/work"))
		testing.expect(t, claude_config_entry("/h/.claude/settings.local.json", "/h/.claude"))
		testing.expect(t, !claude_config_entry("/h/.claude/projects/a.jsonl", "/h/.claude"))
		testing.expect(t, agy_config_entry("/h/.gemini/GEMINI.md", "/h/.gemini"))
		testing.expect(t, agy_config_entry("/h/.gemini/config/skills/a/SKILL.md", "/h/.gemini"))
		testing.expect(t, !agy_config_entry("/h/.gemini/antigravity-acp/settings.json", "/h/.gemini"))
	}
}
