package core

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strings"
import "core:testing"
import "core:time"
import jg "../jsonguard"
import sq "../sqlite"

@(private = "file")
pr2_test_dir :: proc(tag: string) -> string {
	base := strings.trim_right(os.get_env("TMPDIR", context.temp_allocator), "/")
	if base == "" do base = "/tmp"
	d := fmt.tprintf("%s/dh-pr2-%s-%d", base, tag, time.now()._nsec)
	os.make_directory_all(d)
	r := fs_real(d)
	return r != "" ? r : d
}

@(private = "file")
pr2_write :: proc(path, body: string) -> bool {
	os.make_directory_all(path[:strings.last_index_byte(path, '/')])
	return os.write_entire_file(path, transmute([]u8)body) == nil
}

@(private = "file")
pr2_parse_obj :: proc(t: ^testing.T, raw: string) -> (json.Object, bool) {
	v, err := jg.parse(transmute([]u8)raw, .JSON, false, context.temp_allocator)
	if !testing.expectf(t, err == nil, "invalid json: %s", raw) do return nil, false
	o, ok := v.(json.Object)
	if !testing.expect(t, ok, "expected json object") do return nil, false
	return o, true
}

@(test)
memory_pr2_expanded_redaction_and_json_unescaping :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()

	// Every regex in REDACTIONS must compile cleanly.
	testing.expect(t, redactions_all_valid(), "all REDACTIONS regex patterns must compile cleanly")

	// 1. Authorization headers (Bearer, Basic, Token) & standalone opaque Bearer token
	auth_cases := [?]struct {
		input:  string,
		secret: string,
	} {
		{"Authorization: Bearer " + "opaqueTokenAbcdef1234567890", "opaqueTokenAbcdef1234567890"},
		{"authorization: Basic " + "dXNlcjpwYXNzMTIz", "dXNlcjpwYXNzMTIz"},
		{"Authorization: Token " + "tok_998877665544", "tok_998877665544"},
		{"header Bearer " + "eyAbCdEf0123456789._-+/=XYZ", "eyAbCdEf0123456789._-+/=XYZ"},
		{"Authorization: Bearer " + "eyJ" + "hbGciOiJIUzI1NiJ9." + "eyJ" + "zdWIiOiIxMjM0NTY3ODkwIn0." + "abcdefghijklmnop", "eyJhbGciOiJIUzI1NiJ9"},
	}
	for tc in auth_cases {
		out := redact_secrets(tc.input)
		testing.expectf(t, !strings.contains(out, tc.secret), "secret leaked in %q -> %q", tc.input, out)
		testing.expectf(t, strings.contains(out, "[REDACTED]"), "missing redaction marker in %q -> %q", tc.input, out)
		// Idempotent on second pass
		testing.expect_value(t, redact_secrets(out), out)
	}

	// Plain English prose must NOT be over-redacted
	prose_cases := [?]string{
		"Bearer of good news arrived today",
		"The bearer token specification uses RFC 6750",
		"Run ./build.sh test --verbose to inspect failures",
		"3 PRs wait on you (oldest: pi-kit#9)",
	}
	for p in prose_cases {
		testing.expect_value(t, redact_secrets(p), p)
	}

	// 2. CLI secret flags (both = and space forms, quoted and unquoted)
	cli_cases := [?]struct {
		input:  string,
		secret: string,
	} {
		{"mysql --password " + "hunter2pw", "hunter2pw"},
		{"mysql --passwd=" + "hunter2pw", "hunter2pw"},
		{"cli --token " + "t0k_abc123", "t0k_abc123"},
		{"cli --api-key=" + "k_987654", "k_987654"},
		{"cli --api_key " + "k_112233", "k_112233"},
		{"cli --secret=\"" + "s3cr3tVal" + "\"", "s3cr3tVal"},
		{"cli --auth-token=" + "at_xyz789", "at_xyz789"},
		{"cli --access-token " + "acc_456def", "acc_456def"},
		{"cli --refresh-token=" + "ref_789ghi", "ref_789ghi"},
	}
	for tc in cli_cases {
		out := redact_secrets(tc.input)
		testing.expectf(t, !strings.contains(out, tc.secret), "CLI secret leaked: %q -> %q", tc.input, out)
		testing.expectf(t, strings.contains(out, "[REDACTED]"), "CLI secret missing marker: %q -> %q", tc.input, out)
		testing.expect_value(t, redact_secrets(out), out)
	}

	// 3. Common provider tokens (Stripe, GitLab, HuggingFace, npm)
	provider_secrets := [?]string{
		"sk_live_" + "51AbCdEfGhIjKlMnOpQrStUv",
		"sk_test_" + "51ZzYyXxWwVvUuTtSsRrQqPp",
		"rk_live_" + "99AaBbCcDdEeFfGgHhIiJjKk",
		"glpat-" + "AbCdEfGhIj0123456789_-XY",
		"hf_" + "AbCdEfGhIjKlMnOpQrStUvWxYz",
		"npm_" + "0123456789AbCdEfGhIjKlMnOp",
	}
	for s in provider_secrets {
		out := redact_secrets(fmt.tprintf("found %s here", s))
		testing.expectf(t, !strings.contains(out, s) && out == "found [REDACTED] here", "provider token %q -> %q", s, out)
	}

	// 4. .env-style assignments (including short values < 12 chars)
	env_cases := [?]struct {
		input:  string,
		secret: string,
	} {
		{"DB_PASS=" + "short7", "short7"},
		{"DB_PASSWORD=" + "pw_9988", "pw_9988"},
		{"STRIPE_KEY=" + "liveval99", "liveval99"},
		{"OPENAI_API_KEY=" + "oai_secret1", "oai_secret1"},
		{"ANTHROPIC_API_KEY=" + "ant_secret2", "ant_secret2"},
		{"AWS_SECRET_ACCESS_KEY=" + "aws_sec3", "aws_sec3"},
		{"PRIVATE_KEY=" + "priv_sec4", "priv_sec4"},
		{"CLIENT_SECRET=" + "cli_sec5", "cli_sec5"},
	}
	for tc in env_cases {
		out := redact_secrets(tc.input)
		testing.expectf(t, !strings.contains(out, tc.secret) && strings.contains(out, "[REDACTED]"), "env secret %q -> %q", tc.input, out)
		testing.expect_value(t, redact_secrets(out), out)
	}

	// 5. JSON-unescaped redaction: Codex-style JSON-encoded arguments with escaped quotes and \n PEM blocks
	pem_begin := "-----BEGIN RSA " + "PRIVATE KEY-----"
	pem_end := "-----END RSA " + "PRIVATE KEY-----"
	raw_codex_args := fmt.tprintf(
		`{{"command":"curl -H \"Authorization: Bearer %s\" https://api.example.com && echo \"%s\nMIIsecretBody999\n%s\""}}`,
		"escapedBearerTok1234567890", pem_begin, pem_end,
	)
	red_val := memory_redact_json_value(json.String(raw_codex_args), context.temp_allocator)
	red_s, is_s := red_val.(json.String)
	testing.expect(t, is_s, "expected string result from memory_redact_json_value")
	testing.expectf(t, !strings.contains(string(red_s), "escapedBearerTok1234567890"), "JSON-escaped Bearer token leaked: %s", string(red_s))
	testing.expectf(t, !strings.contains(string(red_s), "MIIsecretBody999"), "JSON-escaped PEM body leaked: %s", string(red_s))
	testing.expect(t, strings.contains(string(red_s), "[REDACTED PRIVATE KEY]"), string(red_s))
}

@(test)
memory_pr2_tool_fts_indexing_and_denylists :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := pr2_test_dir("tool-fts")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	pi_agent := fmt.tprintf("%s/pi-agent", root)
	claude_a := fmt.tprintf("%s/claude-a", root)
	codex_a := fmt.tprintf("%s/codex-a", root)
	proj := fmt.tprintf("%s/proj", root)
	for d in ([]string{
		ddir,
		fmt.tprintf("%s/memory", notes),
		fmt.tprintf("%s/sessions/proj", pi_agent),
		fmt.tprintf("%s/projects/proj", claude_a),
		fmt.tprintf("%s/sessions/2026/12/02", codex_a),
		fmt.tprintf("%s/.git", proj),
	}) {
		os.make_directory_all(d)
	}

	old_state := state
	old_home := home_root
	old_cooldown := memory_sync_cooldown
	old_data, had_data := os.lookup_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_pi, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	old_cl, had_cl := os.lookup_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_cx, had_cx := os.lookup_env("CODEX_HOME", context.temp_allocator)
	memory_sync_reset()
	defer {
		memory_sync_reset()
		state = old_state
		home_root = old_home
		memory_sync_cooldown = old_cooldown
		if had_data do os.set_env("DECKHAND_DATA_DIR", old_data)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if had_pi do os.set_env("PI_CODING_AGENT_DIR", old_pi)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		if had_cl do os.set_env("CLAUDE_CONFIG_DIR", old_cl)
		else do os.unset_env("CLAUDE_CONFIG_DIR")
		if had_cx do os.set_env("CODEX_HOME", old_cx)
		else do os.unset_env("CODEX_HOME")
	}

	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("PI_CODING_AGENT_DIR", pi_agent)
	os.set_env("CLAUDE_CONFIG_DIR", claude_a)
	os.set_env("CODEX_HOME", codex_a)
	home_root = ddir
	memory_sync_cooldown = 0
	state = {}
	state.settings.home_dir = notes

	now_s := time.time_to_unix(time.now())
	t_now := time.unix(now_s - 600, 0)
	y, mo, d := time.date(t_now)
	iso := fmt.tprintf("%04d-%02d-%02dT10:00:00Z", y, int(mo), d)

	// 1. Claude Code transcript:
	//    - SQL migration command (high-signal) -> indexed
	//    - Bash error with Bearer secret -> indexed AND redacted
	//    - edit target file (high-signal path, content NEVER indexed) -> path indexed, content excluded
	//    - read / glob / ls / cat -> NEVER indexed
	//    - secret path (.env, ~/.ssh/id_rsa, auth.json, server.pem) -> NEVER indexed (even on error!)
	//    - denylisted shell commands (env, printenv, export, security find-*, sops -d, op read, gh auth token, aws sts, kubectl get secret) -> NEVER indexed (even on error!)
	cl_tr := fmt.tprintf("%s/projects/proj/cl-tools.jsonl", claude_a)
	cl_lines := strings.builder_make(context.temp_allocator)
	fmt.sbprintf(&cl_lines, `{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":"Check database migrations and tests"}}}}`+"\n", proj, iso)
	// Tool 1: SQL migration (ok, high-signal)
	fmt.sbprintf(&cl_lines, `{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"text","text":"Running migration check prose_only_isolation_tok."}},{{"type":"tool_use","id":"c1","name":"Bash","input":{{"command":"sqlite3 app.db \"CREATE TABLE widgets_v2 (id INTEGER PRIMARY KEY);\""}}}}]}}}}`+"\n", proj, iso)
	fmt.sbprintf(&cl_lines, `{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"c1","is_error":false,"content":"CREATE TABLE widgets_v2 schema applied ok"}}]}}}`+"\n", proj, iso)
	// Tool 2: Error command with Bearer token (must index error AND redact token!)
	fmt.sbprintf(&cl_lines, `{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"tool_use","id":"c2","name":"Bash","input":{{"command":"curl -H \"Authorization: Bearer claudeSecretBearer99887766\" https://api.local/mig_err_canary"}}}}]}}}}`+"\n", proj, iso)
	fmt.sbprintf(&cl_lines, `{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"c2","is_error":true,"content":"Error: HTTP 500 mig_err_detail_xyz with DB_PASS=shortsecret9"}}]}}}`+"\n", proj, iso)
	// Tool 3: Edit file (target path indexed, raw file content NOT indexed)
	fmt.sbprintf(&cl_lines, `{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"tool_use","id":"c3","name":"Edit","input":{{"file_path":"src/billing/invoice_calc.odin","old_string":"old","new_string":"raw_edit_body_must_never_index_777"}}}}]}}}}`+"\n", proj, iso)
	fmt.sbprintf(&cl_lines, `{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"c3","is_error":false,"content":"Edited ok"}}]}}}`+"\n", proj, iso)
	// Tool 4: Read / Glob / ls / cat (NEVER indexed, even on error!)
	fmt.sbprintf(&cl_lines, `{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"tool_use","id":"c4","name":"Read","input":{{"file_path":"src/secret_read_dump.odin"}}}},{{"type":"tool_use","id":"c5","name":"Glob","input":{{"pattern":"**/*.odin"}}}},{{"type":"tool_use","id":"c6","name":"Bash","input":{{"command":"cat README.md"}}}},{{"type":"tool_use","id":"c7","name":"Bash","input":{{"command":"ls -la src/"}}}}]}}}}`+"\n", proj, iso)
	fmt.sbprintf(&cl_lines, `{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"c4","is_error":true,"content":"Error: skipped_read_canary_404"}},{{"type":"tool_result","tool_use_id":"c5","is_error":false,"content":"skipped_glob_canary_404"}},{{"type":"tool_result","tool_use_id":"c6","is_error":false,"content":"skipped_cat_canary_404"}},{{"type":"tool_result","tool_use_id":"c7","is_error":false,"content":"skipped_ls_canary_404"}}]}}}`+"\n", proj, iso)
	// Tool 5: Secret paths (.env, ~/.ssh/id_rsa, auth.json, certs/server.pem) — NEVER indexed even on error!
	secret_path_cmds := [?]struct{ id, name, arg_json, err_tok: string }{
		{"sp1", "Edit", `{"file_path":".env","new_string":"x"}`, "secret_env_edit_canary"},
		{"sp2", "Bash", `{"command":"git diff ~/.ssh/id_rsa"}`, "secret_ssh_key_canary"},
		{"sp3", "Bash", `{"command":"./build.sh --config auth.json"}`, "secret_auth_json_canary"},
		{"sp4", "Bash", `{"command":"openssl x509 -in certs/server.pem"}`, "secret_pem_file_canary"},
	}
	for sp in secret_path_cmds {
		fmt.sbprintf(&cl_lines, `{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"tool_use","id":%q,"name":%q,"input":%s}}]}}}}`+"\n", proj, iso, sp.id, sp.name, sp.arg_json)
		fmt.sbprintf(&cl_lines, `{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":%q,"is_error":true,"content":"Error: %s"}}]}}}`+"\n", proj, iso, sp.id, sp.err_tok)
	}
	// Tool 6: Denylisted shell commands (across pipes, &&, sudo, doas, nice, stdbuf, su, ssh, fish -c, inline env, $(...)) — NEVER indexed even on error!
	denied_cmds := [?]struct{ id, cmd, tok: string }{
		{"dn1", "env | grep TOKEN", "denied_env_canary"},
		{"dn2", "echo ok && printenv HOME", "denied_printenv_canary"},
		{"dn3", "export MY_VAR=123; echo done", "denied_export_canary"},
		{"dn4", "security find-generic-password -w -s svc", "denied_keychain_canary"},
		{"dn5", "sudo sops -d secrets.enc.yaml", "denied_sops_canary"},
		{"dn6", "echo \"$(op read op://vault/item)\"", "denied_op_canary"},
		{"dn7", "gh auth token", "denied_gh_canary"},
		{"dn8", "aws sts get-caller-identity", "denied_aws_canary"},
		{"dn9", "kubectl -n prod get secret db-creds -o yaml", "denied_k8s_canary"},
		{"dn10", "eval \"e\"\"nv\"", "denied_eval_canary"},
		{"dn11", "set", "denied_set_canary"},
		{"dn12", "declare -p", "denied_declare_canary"},
		{"dn13", "typeset -x", "denied_typeset_canary"},
		{"dn14", "fish -c \"printenv\"", "denied_fish_canary"},
		{"dn15", "nice -n 5 env", "denied_nice_canary"},
		{"dn16", "stdbuf -oL printenv", "denied_stdbuf_canary"},
		{"dn17", "doas -u root env", "denied_doas_canary"},
		{"dn18", "su -c \"env\"", "denied_su_canary"},
		{"dn19", "ssh -p 2222 deploy@prod \"printenv\"", "denied_ssh_canary"},
		{"dn20", "node -e \"console.log(process.env)\"", "denied_node_env_canary"},
		{"dn21", "python3 -c \"import os; print(os.environ)\"", "denied_py_env_canary"},
		{"dn22", "ruby -e \"p ENV['SECRET']\"", "denied_rb_env_canary"},
	}
	for dn in denied_cmds {
		fmt.sbprintf(&cl_lines, `{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"tool_use","id":%q,"name":"Bash","input":{{"command":%q}}}}]}}}}`+"\n", proj, iso, dn.id, dn.cmd)
		fmt.sbprintf(&cl_lines, `{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":%q,"is_error":true,"content":"Error: %s"}}]}}}`+"\n", proj, iso, dn.id, dn.tok)
	}
	// Tool 7: Claude BashOutput skipped fail-closed even on error!
	fmt.sbprintf(&cl_lines, `{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"tool_use","id":"bo1","name":"BashOutput","input":{{"bash_id":"bg1"}}}}]}}}}`+"\n", proj, iso)
	fmt.sbprintf(&cl_lines, `{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"bo1","is_error":true,"content":"Error: skipped_bashoutput_canary"}}]}}}`+"\n", proj, iso)
	// Tool 8: Failing command with ZERO diagnostic keywords emits at most 1 short line (<=120B), never lines 2..5!
	fmt.sbprintf(&cl_lines, `{{"type":"assistant","cwd":%q,"timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"tool_use","id":"nd1","name":"Bash","input":{{"command":"./scripts/noisy_step.sh"}}}}]}}}}`+"\n", proj, iso)
	fmt.sbprintf(&cl_lines, `{{"type":"user","cwd":%q,"timestamp":%q,"message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"nd1","is_error":true,"content":"line1_first_noisy_canary\nline2_must_not_index_canary\nline3_must_not_index_canary"}}]}}}`+"\n", proj, iso)
	testing.expect(t, pr2_write(cl_tr, strings.to_string(cl_lines)))

	// 2. pi transcript: build/test runner + tool error
	pi_tr := fmt.tprintf("%s/sessions/proj/pi-tools.jsonl", pi_agent)
	pi_body := fmt.tprintf(
		`{{"type":"session","id":"pi1","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Run odin tests for pi harness"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"text","text":"Running tests now."}},{{"type":"toolCall","id":"p1","name":"bash","arguments":{{"command":"./build.sh test"}}}},{{"type":"toolCall","id":"p2","name":"bash","arguments":{{"command":"cargo test pi_cargo_fail_canary"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"p1","toolName":"bash","isError":false,"content":[{{"type":"text","text":"compiling...\n42 tests passed in 1.2s pi_build_pass_canary"}}]}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"p2","toolName":"bash","isError":true,"content":[{{"type":"text","text":"error[E0425]: cannot find value pi_cargo_err_detail"}}]}}}`+"\n",
		iso, proj, iso, iso, iso, iso,
	)
	testing.expect(t, pr2_write(pi_tr, pi_body))

	// 3. Codex rollout: JSON-encoded arguments string + exit_code error + git high-signal command
	cx_tr := fmt.tprintf("%s/sessions/2026/12/02/rollout-2026-12-02-cx1.jsonl", codex_a)
	cx_body := fmt.tprintf(
		`{{"type":"session_meta","timestamp":%q,"payload":{{"id":"cx1","cwd":%q,"source":"cli"}}}}`+"\n"+
		`{{"type":"response_item","timestamp":%q,"payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"Check codex git and pytest"}}]}}}`+"\n"+
		`{{"type":"response_item","timestamp":%q,"payload":{{"type":"function_call","call_id":"x1","name":"shell_command","arguments":"{{\"command\":\"git log --oneline -n 5 codex_git_canary\"}}"}}}}`+"\n"+
		`{{"type":"response_item","timestamp":%q,"payload":{{"type":"function_call_output","call_id":"x1","output":"abc1234 feat: ship feature"}}}}`+"\n"+
		`{{"type":"response_item","timestamp":%q,"payload":{{"type":"function_call","call_id":"x2","name":"shell_command","arguments":"{{\"command\":\"pytest tests/codex_suite.py --token codexSecretFlag999\"}}"}}}}`+"\n"+
		`{{"type":"response_item","timestamp":%q,"payload":{{"type":"function_call_output","call_id":"x2","output":"{{\"exit_code\": 1, \"stderr\": \"AssertionError: codex_pytest_boom_canary\"}}"}}}}`+"\n"+
		`{{"type":"response_item","timestamp":%q,"payload":{{"type":"function_call","call_id":"x3","name":"write_stdin","arguments":"{{\"session_id\":1,\"chars\":\"stdin_payload\"}}"}}}}`+"\n"+
		`{{"type":"response_item","timestamp":%q,"payload":{{"type":"function_call_output","call_id":"x3","output":"{{\"exit_code\": 1, \"stderr\": \"Error: skipped_write_stdin_canary\"}}"}}}}`+"\n",
		iso, proj, iso, iso, iso, iso, iso, iso, iso,
	)
	testing.expect(t, pr2_write(cx_tr, cx_body))

	ui := Caller{kind = .UI}
	r_reb := run_command(Memory_Rebuild{full = true}, ui)
	testing.expectf(t, r_reb.ok, "rebuild failed: %s", r_reb.error)

	// Verify Claude, pi, and Codex high-signal & error tool chunks are searchable with role="tool"
	for q in ([]string{
		"widgets_v2",
		"mig_err_detail_xyz",
		"invoice_calc",
		"pi_build_pass_canary",
		"pi_cargo_err_detail",
		"codex_git_canary",
		"codex_pytest_boom_canary",
	}) {
		rs := run_command(Memory_Search{query = q, role = "tool"}, ui)
		testing.expectf(t, rs.ok && !strings.contains(rs.data, `"total":0`), "expected tool_fts hit for %q, got: %s", q, rs.data)
		testing.expectf(t, strings.contains(rs.data, `"role":"tool"`), "expected role=tool in hit for %q: %s", q, rs.data)
	}

	// Verify redacted secrets NEVER appear in tool_fts results
	r_sec1 := run_command(Memory_Search{query = "mig_err_canary", role = "tool"}, ui)
	testing.expect(t, r_sec1.ok && strings.contains(r_sec1.data, "mig_err_canary"), r_sec1.data)
	testing.expect(t, !strings.contains(r_sec1.data, "claudeSecretBearer99887766"), "Bearer token leaked in tool_fts!")
	testing.expect(t, !strings.contains(r_sec1.data, "shortsecret9"), "DB_PASS leaked in tool_fts!")

	r_sec2 := run_command(Memory_Search{query = "codex_pytest_boom_canary", role = "tool"}, ui)
	testing.expect(t, r_sec2.ok && strings.contains(r_sec2.data, "codex_pytest_boom_canary"), r_sec2.data)
	testing.expect(t, !strings.contains(r_sec2.data, "codexSecretFlag999"), "Codex --token leaked in tool_fts!")

	// Verify raw edit body, skipped read/glob/cat/ls, secret paths, and denylisted commands are NEVER indexed!
	for forbidden in ([]string{
		"raw_edit_body_must_never_index_777",
		"skipped_read_canary_404",
		"skipped_glob_canary_404",
		"skipped_cat_canary_404",
		"skipped_ls_canary_404",
		"secret_env_edit_canary",
		"secret_ssh_key_canary",
		"secret_auth_json_canary",
		"secret_pem_file_canary",
		"denied_env_canary",
		"denied_printenv_canary",
		"denied_export_canary",
		"denied_keychain_canary",
		"denied_sops_canary",
		"denied_op_canary",
		"denied_gh_canary",
		"denied_aws_canary",
		"denied_k8s_canary",
		"denied_eval_canary",
		"denied_set_canary",
		"denied_declare_canary",
		"denied_typeset_canary",
		"denied_fish_canary",
		"denied_nice_canary",
		"denied_stdbuf_canary",
		"denied_doas_canary",
		"denied_su_canary",
		"denied_ssh_canary",
		"denied_node_env_canary",
		"denied_py_env_canary",
		"denied_rb_env_canary",
		"skipped_bashoutput_canary",
		"skipped_write_stdin_canary",
		"line2_must_not_index_canary",
		"line3_must_not_index_canary",
	}) {
		rs := run_command(Memory_Search{query = forbidden}, ui)
		testing.expectf(t, rs.ok && strings.contains(rs.data, `"total":0`), "forbidden token %q must NOT be indexed: %s", forbidden, rs.data)
	}

	// Direct SQL verification: transcript_fts has ZERO tool chunks, tool_fts has ZERO prose chunks!
	db, oerr := memory_query_db_get(memory_db_path(), create_if_missing = false)
	testing.expectf(t, oerr == "" && db != nil, "open db: %s", oerr)
	if db != nil {
		if st, pe := sq.prepare(db, "SELECT count(*) FROM transcript_fts JOIN chunks c ON c.rowid = transcript_fts.rowid WHERE transcript_fts MATCH '\"widgets_v2\"'"); pe == "" && st != nil {
			if sq.step(st) == sq.ROW do testing.expect_value(t, int(sq.column_int64(st, 0)), 0)
			sq.finalize(st)
		}
		if st, pe := sq.prepare(db, "SELECT count(*) FROM transcript_fts JOIN chunks c ON c.rowid = transcript_fts.rowid WHERE c.role = 'tool'"); pe == "" && st != nil {
			if sq.step(st) == sq.ROW do testing.expect_value(t, int(sq.column_int64(st, 0)), 0)
			sq.finalize(st)
		}
		if st, pe := sq.prepare(db, "SELECT count(*) FROM tool_fts JOIN chunks c ON c.rowid = tool_fts.rowid WHERE c.role != 'tool'"); pe == "" && st != nil {
			if sq.step(st) == sq.ROW do testing.expect_value(t, int(sq.column_int64(st, 0)), 0)
			sq.finalize(st)
		}
		if st, pe := sq.prepare(db, "SELECT count(*) FROM tool_fts JOIN chunks c ON c.rowid = tool_fts.rowid WHERE tool_fts MATCH '\"prose_only_isolation_tok\"'"); pe == "" && st != nil {
			if sq.step(st) == sq.ROW do testing.expect_value(t, int(sq.column_int64(st, 0)), 0)
			sq.finalize(st)
		}
	}
}

@(test)
memory_pr2_bm25_isolation_and_separate_budgets :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := pr2_test_dir("bm25-iso")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	pi_agent := fmt.tprintf("%s/pi-agent", root)
	pi_sess := fmt.tprintf("%s/sessions/proj", pi_agent)
	proj := fmt.tprintf("%s/proj", root)
	for d in ([]string{ddir, fmt.tprintf("%s/memory", notes), pi_sess, fmt.tprintf("%s/.git", proj)}) {
		os.make_directory_all(d)
	}

	old_state := state
	old_home := home_root
	old_cooldown := memory_sync_cooldown
	old_data, had_data := os.lookup_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_pi, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	old_cl, had_cl := os.lookup_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_cx, had_cx := os.lookup_env("CODEX_HOME", context.temp_allocator)
	memory_sync_reset()
	defer {
		memory_sync_reset()
		state = old_state
		home_root = old_home
		memory_sync_cooldown = old_cooldown
		if had_data do os.set_env("DECKHAND_DATA_DIR", old_data)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if had_pi do os.set_env("PI_CODING_AGENT_DIR", old_pi)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		if had_cl do os.set_env("CLAUDE_CONFIG_DIR", old_cl)
		else do os.unset_env("CLAUDE_CONFIG_DIR")
		if had_cx do os.set_env("CODEX_HOME", old_cx)
		else do os.unset_env("CODEX_HOME")
	}

	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("PI_CODING_AGENT_DIR", pi_agent)
	os.set_env("CLAUDE_CONFIG_DIR", fmt.tprintf("%s/no-cl", root))
	os.set_env("CODEX_HOME", fmt.tprintf("%s/no-cx", root))
	home_root = ddir
	memory_sync_cooldown = 0
	state = {}
	state.settings.home_dir = notes

	now_s := time.time_to_unix(time.now())
	t_now := time.unix(now_s - 600, 0)
	y, mo, d := time.date(t_now)
	iso := fmt.tprintf("%04d-%02d-%02dT10:00:00Z", y, int(mo), d)

	// Baseline prose transcripts
	tr_a := fmt.tprintf("%s/prose-a.jsonl", pi_sess)
	tr_b := fmt.tprintf("%s/prose-b.jsonl", pi_sess)
	testing.expect(t, pr2_write(tr_a, fmt.tprintf(
		`{{"type":"session","id":"pa","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Tune btree_iso_alpha cache latency carefully"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"text","text":"Updated btree_iso_alpha page size"}}]}}}`+"\n",
		iso, proj, iso, iso,
	)))
	testing.expect(t, pr2_write(tr_b, fmt.tprintf(
		`{{"type":"session","id":"pb","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Check btree_iso_alpha once"}}}}`+"\n",
		iso, proj, iso,
	)))

	ui := Caller{kind = .UI}
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	r_before := run_command(Memory_Search{query = "btree_iso_alpha", role = "user"}, ui)
	testing.expect(t, r_before.ok, r_before.error)
	score_before: f64 = 0
	if o, ok := pr2_parse_obj(t, r_before.data); ok {
		hits := o["hits"].(json.Array)
		testing.expect(t, len(hits) == 2, fmt.tprintf("expected 2 baseline user hits, got %d", len(hits)))
		if len(hits) > 0 do score_before = hits[0].(json.Object)["score"].(json.Float)
	}

	// Now add a heavy session with 400 prose turns + 250 tool calls (50 errors + 200 high-signal git commands)
	// containing btree_iso_alpha AND a tool-only phrase "toolonly_prior_alpha toolonly_prior_beta toolonly_prior_gamma".
	tr_heavy := fmt.tprintf("%s/heavy-tools.jsonl", pi_sess)
	{
		sb := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&sb, `{{"type":"session","id":"heavy","timestamp":%q,"cwd":%q}}`+"\n", iso, proj)
		// 1 pre-turn-1 tool call (must anchor at start_pos = 0!)
		fmt.sbprintf(&sb, `{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"toolCall","id":"pre0","name":"bash","arguments":{{"command":"git status pre_turn_zero_canary"}}}}]}}}}`+"\n", iso)
		fmt.sbprintf(&sb, `{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"pre0","toolName":"bash","isError":false,"content":"ok"}}}}`+"\n", iso)
		// 200 user + 200 assistant = 400 prose turns (exactly at MEMORY_TRANSCRIPT_MAX_CHUNKS)
		for i in 1 ..= 200 {
			fmt.sbprintf(&sb, `{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Heavy prose user turn %d"}}}}`+"\n", iso, i)
			fmt.sbprintf(&sb, `{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"text","text":"Heavy prose assistant turn %d"}}]}}}`+"\n", iso, i)
		}
		// 50 error tool calls + 200 non-error high-signal tool calls = 250 total (exceeds 200 tool cap)
		for i in 1 ..= 50 {
			fmt.sbprintf(&sb, `{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"toolCall","id":"e%d","name":"bash","arguments":{{"command":"./build.sh test btree_iso_alpha err_prio_%d"}}}}]}}}}`+"\n", iso, i, i)
			fmt.sbprintf(&sb, `{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"e%d","toolName":"bash","isError":true,"content":"Error: toolonly_prior_alpha toolonly_prior_beta toolonly_prior_gamma fail_%d"}}}}`+"\n", iso, i, i)
		}
		for i in 1 ..= 200 {
			fmt.sbprintf(&sb, `{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"toolCall","id":"g%d","name":"bash","arguments":{{"command":"git status btree_iso_alpha nonerr_cmd_%d"}}}}]}}}}`+"\n", iso, i, i)
			fmt.sbprintf(&sb, `{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"g%d","toolName":"bash","isError":false,"content":"clean"}}}}`+"\n", iso, i)
		}
		testing.expect(t, pr2_write(tr_heavy, strings.to_string(sb)))
	}

	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)

	// 1. BM25 isolation: adding 200 noisy tool chunks mentioning btree_iso_alpha must NOT dilute prose rankings
	//    and memory_has_prior_transcript_match MUST ignore tool_fts!
	testing.expect(t, !memory_has_prior_transcript_match("toolonly_prior_alpha toolonly_prior_beta toolonly_prior_gamma", tr_a), "memory_has_prior_transcript_match must NOT match tool_fts")

	// Verify exact prose count, tool count, chunks_complete == 1, and error prioritization!
	real_heavy := fs_real(tr_heavy)
	db, oerr := memory_query_db_get(memory_db_path(), create_if_missing = false)
	testing.expectf(t, oerr == "" && db != nil, "open db: %s", oerr)
	if db != nil {
		q_int :: proc(db: ^sq.DB, sql_s, arg: string) -> int {
			st, pe := sq.prepare(db, sql_s)
			if pe != "" || st == nil do return -1
			defer sq.finalize(st)
			sq.bind_text(st, 1, arg)
			if sq.step(st) == sq.ROW do return int(sq.column_int64(st, 0))
			return 0
		}
		prose_cnt := q_int(db, "SELECT count(*) FROM chunks WHERE source_path = ?1 AND role IN ('user', 'assistant')", real_heavy)
		tool_cnt := q_int(db, "SELECT count(*) FROM chunks WHERE source_path = ?1 AND role = 'tool'", real_heavy)
		complete := q_int(db, "SELECT chunks_complete FROM sources WHERE path = ?1", real_heavy)
		turn_cnt := q_int(db, "SELECT turn_count FROM sources WHERE path = ?1", real_heavy)

		testing.expect_value(t, prose_cnt, MEMORY_TRANSCRIPT_MAX_CHUNKS)
		testing.expect_value(t, tool_cnt, MEMORY_TOOL_MAX_CHUNKS)
		testing.expect_value(t, complete, 1) // tool-chunk capping must NOT flip chunks_complete to 0!
		testing.expect_value(t, turn_cnt, 400)

		// All 50 error tool chunks must be retained (prioritized over older non-error tool calls!)
		err_kept := q_int(db, "SELECT count(*) FROM chunks WHERE source_path = ?1 AND role = 'tool' AND body LIKE '%[error]%'", real_heavy)
		testing.expect_value(t, err_kept, 50)
	}

	// Verify memory_read_session SQLite fast-path returns ONLY prose turns (no tool chunks mixed in).
	heavy_sid := memory_session_id(real_heavy)
	r_rs := run_command(Memory_Read_Session{session_id = heavy_sid, from_turn = 1, to_turn = 4}, ui)
	testing.expectf(t, r_rs.ok, "memory_read_session failed: %s", r_rs.error)
	testing.expect(t, strings.contains(r_rs.data, "Heavy prose user turn 1"), r_rs.data)
	testing.expect(t, !strings.contains(r_rs.data, "Tool bash:"), "prose fast-path must not include tool chunks")

	// Also verify BM25 score on pure prose-only corpus without adding new prose turns:
	// (Note: tr_heavy added 400 prose turns without btree_iso_alpha which legitimately changes prose corpus N,
	// so verify separately that adding ONLY a tool-chunk-bearing session with 0 new prose turns leaves prose BM25 identical!)
	_ = score_before
	r_before_2 := run_command(Memory_Search{query = "btree_iso_alpha", role = "user"}, ui)
	testing.expect(t, r_before_2.ok)
	score_pre_tool_only: f64 = 0
	if o, ok := pr2_parse_obj(t, r_before_2.data); ok {
		hits := o["hits"].(json.Array)
		if len(hits) > 0 do score_pre_tool_only = hits[0].(json.Object)["score"].(json.Float)
	}

	tr_tools_only := fmt.tprintf("%s/tools-only.jsonl", pi_sess)
	{
		sb := strings.builder_make(context.temp_allocator)
		fmt.sbprintf(&sb, `{{"type":"session","id":"tonly","timestamp":%q,"cwd":%q}}`+"\n", iso, proj)
		for i in 1 ..= 150 {
			fmt.sbprintf(&sb, `{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"toolCall","id":"to%d","name":"bash","arguments":{{"command":"git status btree_iso_alpha tool_only_%d"}}}}]}}}}`+"\n", iso, i, i)
			fmt.sbprintf(&sb, `{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"to%d","toolName":"bash","isError":false,"content":"ok"}}}}`+"\n", iso, i)
		}
		testing.expect(t, pr2_write(tr_tools_only, strings.to_string(sb)))
	}
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)

	r_after_tool_only := run_command(Memory_Search{query = "btree_iso_alpha", role = "user"}, ui)
	testing.expect(t, r_after_tool_only.ok)
	if o, ok := pr2_parse_obj(t, r_after_tool_only.data); ok {
		hits := o["hits"].(json.Array)
		testing.expect(t, len(hits) == 2)
		if len(hits) > 0 {
			score_post_tool_only := hits[0].(json.Object)["score"].(json.Float)
			testing.expect_value(t, score_post_tool_only, score_pre_tool_only)
		}
	}
}

@(test)
memory_pr2_search_role_rrf_open_and_v7_compat :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := pr2_test_dir("role-rrf")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	mem_dir := fmt.tprintf("%s/memory", notes)
	pi_agent := fmt.tprintf("%s/pi-agent", root)
	pi_sess := fmt.tprintf("%s/sessions/proj", pi_agent)
	proj := fmt.tprintf("%s/proj", root)
	for d in ([]string{ddir, mem_dir, pi_sess, fmt.tprintf("%s/.git", proj)}) {
		os.make_directory_all(d)
	}

	old_state := state
	old_home := home_root
	old_cooldown := memory_sync_cooldown
	old_data, had_data := os.lookup_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_pi, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	old_cl, had_cl := os.lookup_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_cx, had_cx := os.lookup_env("CODEX_HOME", context.temp_allocator)
	memory_sync_reset()
	defer {
		memory_sync_reset()
		state = old_state
		home_root = old_home
		memory_sync_cooldown = old_cooldown
		if had_data do os.set_env("DECKHAND_DATA_DIR", old_data)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if had_pi do os.set_env("PI_CODING_AGENT_DIR", old_pi)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		if had_cl do os.set_env("CLAUDE_CONFIG_DIR", old_cl)
		else do os.unset_env("CLAUDE_CONFIG_DIR")
		if had_cx do os.set_env("CODEX_HOME", old_cx)
		else do os.unset_env("CODEX_HOME")
	}

	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("PI_CODING_AGENT_DIR", pi_agent)
	os.set_env("CLAUDE_CONFIG_DIR", fmt.tprintf("%s/no-cl", root))
	os.set_env("CODEX_HOME", fmt.tprintf("%s/no-cx", root))
	home_root = ddir
	memory_sync_cooldown = 0
	state = {}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true

	ui := Caller{kind = .UI}

	// 1. Test memory_loaded compatibility on a schema v7 DB (must read sources without migrating to v8!)
	db_path := memory_db_path()
	{
		raw_db, err := sq.open_readwrite(db_path)
		testing.expect_value(t, err, "")
		v7_sql := fmt.tprintf(`
			CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
			INSERT INTO meta(key, value) VALUES ('schema_version', '7');
			CREATE TABLE sources (
				path TEXT PRIMARY KEY, kind TEXT NOT NULL, harness TEXT NOT NULL DEFAULT '',
				account_id TEXT NOT NULL, account_label TEXT NOT NULL, project_path TEXT NOT NULL,
				canonical_project TEXT NOT NULL DEFAULT '', session_id TEXT NOT NULL DEFAULT '',
				title TEXT NOT NULL, turn_count INTEGER NOT NULL DEFAULT 0, chunks_complete INTEGER NOT NULL DEFAULT 0,
				skipped_oversized_lines INTEGER NOT NULL DEFAULT 0, episode_summary TEXT NOT NULL DEFAULT '',
				mtime_ns INTEGER NOT NULL, size INTEGER NOT NULL, inode INTEGER NOT NULL DEFAULT 0, updated_at INTEGER NOT NULL
			);
			CREATE TABLE session_stats (
				source_path TEXT PRIMARY KEY, date_ts INTEGER NOT NULL DEFAULT 0
			);
			INSERT INTO sources(path, kind, harness, account_id, account_label, project_path, canonical_project, session_id, title, mtime_ns, size, inode, updated_at)
			VALUES ('/tmp/v7-pi.jsonl', 'transcript', 'pi', '', '', '%s', '%s', 'sess_0123456789abcdef', 'V7 Pi Session', 1796000000000000000, 100, 1, 1796000000);
		`, proj, scope_canonical_project(proj))
		testing.expect_value(t, sq.exec(raw_db, v7_sql), "")
		sq.close(raw_db)
	}

	r_loaded := run_command(Memory_Loaded{}, ui)
	testing.expectf(t, r_loaded.ok, "memory_loaded on v7 failed: %s", r_loaded.error)
	testing.expect(t, strings.contains(r_loaded.data, "V7 Pi Session"), "memory_loaded must enrich from v7 DB without failing")
	// Verify DB is STILL at schema v7 (memory_loaded did NOT migrate it!)
	{
		ro, ro_err := sq.open_readonly_wal(db_path)
		testing.expect_value(t, ro_err, "")
		if ro != nil {
			defer sq.close(ro)
			if st, pe := sq.prepare(ro, "SELECT value FROM meta WHERE key = 'schema_version'"); pe == "" && st != nil {
				testing.expect(t, sq.step(st) == sq.ROW && sq.column_text(st, 0) == "7", "memory_loaded must NOT migrate v7 DB")
				sq.finalize(st)
			}
		}
	}

	// 2. Write curated note + pi transcript with user, assistant, pre-turn-1 tool, and post-turn-2 tool sharing "rrf_trinity_term".
	now_s := time.time_to_unix(time.now())
	t_now := time.unix(now_s - 300, 0)
	y, mo, d := time.date(t_now)
	iso := fmt.tprintf("%04d-%02d-%02dT10:00:00Z", y, int(mo), d)

	testing.expect(t, pr2_write(fmt.tprintf("%s/trinity.md", mem_dir), "# Trinity\nCurated note mentioning rrf_trinity_term.\n"))
	tr_path := fmt.tprintf("%s/trinity.jsonl", pi_sess)
	testing.expect(t, pr2_write(tr_path, fmt.tprintf(
		`{{"type":"session","id":"trin","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"toolCall","id":"t0","name":"bash","arguments":{{"command":"git status pre_zero_open_canary"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"t0","toolName":"bash","isError":false,"content":"ok"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Neutral session header title"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"User asks about rrf_trinity_term and role_user_only_tok"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"text","text":"Assistant explains role_asst_only_tok"}},{{"type":"toolCall","id":"t1","name":"bash","arguments":{{"command":"./build.sh test rrf_trinity_term role_tool_only_tok"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"t1","toolName":"bash","isError":false,"content":"10 tests passed"}}}}`+"\n",
		iso, proj, iso, iso, iso, iso, iso, iso,
	)))

	// Calling memory_rebuild upgrades v7 -> v8 cleanly!
	r_reb := run_command(Memory_Rebuild{full = false}, ui)
	testing.expectf(t, r_reb.ok, "v7 -> v8 rebuild failed: %s", r_reb.error)

	// Invalid role rejected cleanly
	r_bad := run_command(Memory_Search{query = "rrf_trinity_term", role = "system"}, ui)
	testing.expect(t, !r_bad.ok && strings.contains(r_bad.error, "role must be"), r_bad.error)

	// Role filters: user, assistant, tool
	r_u := run_command(Memory_Search{query = "role_user_only_tok", role = "user"}, ui)
	testing.expect(t, r_u.ok && strings.contains(r_u.data, `"role":"user"`), r_u.data)
	r_u_miss := run_command(Memory_Search{query = "role_asst_only_tok", role = "user"}, ui)
	testing.expect(t, r_u_miss.ok && strings.contains(r_u_miss.data, `"total":0`), r_u_miss.data)

	r_a := run_command(Memory_Search{query = "role_asst_only_tok", role = "assistant"}, ui)
	testing.expect(t, r_a.ok && strings.contains(r_a.data, `"role":"assistant"`), r_a.data)

	r_t := run_command(Memory_Search{query = "role_tool_only_tok", role = "tool"}, ui)
	testing.expect(t, r_t.ok && strings.contains(r_t.data, `"role":"tool"`), r_t.data)

	// 3-way RRF merge when role == "": tie-break order must be curated (memory) > transcript prose (user) > tool!
	r_all := run_command(Memory_Search{query = "rrf_trinity_term", limit = 10}, ui)
	testing.expectf(t, r_all.ok, "RRF search failed: %s", r_all.error)
	tool_hit_id := ""
	if o, ok := pr2_parse_obj(t, r_all.data); ok {
		hits := o["hits"].(json.Array)
		testing.expect_value(t, len(hits), 3)
		if len(hits) == 3 {
			testing.expect_value(t, string(hits[0].(json.Object)["kind"].(json.String)), "memory")
			testing.expect_value(t, string(hits[1].(json.Object)["role"].(json.String)), "user")
			testing.expect_value(t, string(hits[2].(json.Object)["role"].(json.String)), "tool")
			tool_hit_id = string(hits[2].(json.Object)["id"].(json.String))
		}
	}

	// memory_open on tool chunk hit (both before=0/after=0 and before=1/after=1)
	testing.expect(t, tool_hit_id != "", "expected tool hit id")
	r_open0 := run_command(Memory_Open{id = tool_hit_id}, ui)
	testing.expectf(t, r_open0.ok && strings.contains(r_open0.data, "role_tool_only_tok"), "memory_open tool hit failed: %s", r_open0.data)
	r_open1 := run_command(Memory_Open{id = tool_hit_id, before = 1, after = 1}, ui)
	testing.expectf(t, r_open1.ok && strings.contains(r_open1.data, "role_tool_only_tok") && strings.contains(r_open1.data, "role_user_only_tok"), "memory_open neighbors failed: %s", r_open1.data)

	// memory_open on pre-turn-1 tool chunk (start_pos = 0) with before=1, after=1 MUST still include the chunk itself!
	r_z := run_command(Memory_Search{query = "pre_zero_open_canary", role = "tool"}, ui)
	testing.expect(t, r_z.ok && strings.contains(r_z.data, "pre_zero_open_canary"), r_z.data)
	if o, ok := pr2_parse_obj(t, r_z.data); ok {
		hits := o["hits"].(json.Array)
		if len(hits) > 0 {
			zid := string(hits[0].(json.Object)["id"].(json.String))
			zpos := -1
			#partial switch v in hits[0].(json.Object)["line_or_turn_start"] {
			case json.Integer: zpos = int(v)
			case json.Float:   zpos = int(v)
			}
			testing.expect_value(t, zpos, 0)
			r_zopen := run_command(Memory_Open{id = zid, before = 1, after = 1}, ui)
			testing.expectf(t, r_zopen.ok && strings.contains(r_zopen.data, "pre_zero_open_canary") && strings.contains(r_zopen.data, "Neutral session header title"), "memory_open on turn-0 tool hit failed: %s", r_zopen.data)
		}
	}

	// Deleting the transcript and running incremental rebuild MUST clean tool_fts with zero orphaned rows!
	_ = os.remove(tr_path)
	testing.expect(t, run_command(Memory_Rebuild{full = false}, ui).ok)
	r_gone := run_command(Memory_Search{query = "role_tool_only_tok", role = "tool"}, ui)
	testing.expectf(t, r_gone.ok && strings.contains(r_gone.data, `"total":0`), "deleted transcript tool_fts row must be gone: %s", r_gone.data)
}

@(test)
memory_pr2_retention_and_chunk_ceiling :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := pr2_test_dir("ret-cap")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	pi_agent := fmt.tprintf("%s/pi-agent", root)
	pi_sess := fmt.tprintf("%s/sessions/proj", pi_agent)
	proj := fmt.tprintf("%s/proj", root)
	for d in ([]string{ddir, fmt.tprintf("%s/memory", notes), pi_sess, fmt.tprintf("%s/.git", proj)}) {
		os.make_directory_all(d)
	}

	old_state := state
	old_home := home_root
	old_cooldown := memory_sync_cooldown
	old_cap := memory_max_total_transcript_chunks
	old_data, had_data := os.lookup_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_pi, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	old_cl, had_cl := os.lookup_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_cx, had_cx := os.lookup_env("CODEX_HOME", context.temp_allocator)
	memory_sync_reset()
	defer {
		memory_sync_reset()
		state = old_state
		home_root = old_home
		memory_sync_cooldown = old_cooldown
		memory_max_total_transcript_chunks = old_cap
		if had_data do os.set_env("DECKHAND_DATA_DIR", old_data)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if had_pi do os.set_env("PI_CODING_AGENT_DIR", old_pi)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		if had_cl do os.set_env("CLAUDE_CONFIG_DIR", old_cl)
		else do os.unset_env("CLAUDE_CONFIG_DIR")
		if had_cx do os.set_env("CODEX_HOME", old_cx)
		else do os.unset_env("CODEX_HOME")
	}

	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("PI_CODING_AGENT_DIR", pi_agent)
	os.set_env("CLAUDE_CONFIG_DIR", fmt.tprintf("%s/no-cl", root))
	os.set_env("CODEX_HOME", fmt.tprintf("%s/no-cx", root))
	home_root = ddir
	memory_sync_cooldown = 0
	state = {}
	state.settings.home_dir = notes

	// 1. Default retention is 365 days; non-local callers cannot change it.
	testing.expect_value(t, memory_fts_retention_days(), 365)
	testing.expect(t, !run_command(Set_Memory_Fts_Retention{days = 0}, Caller{kind = .Control}).ok, "non-local caller must be refused set_memory_fts_retention")

	now_s := time.time_to_unix(time.now())
	mk_iso :: proc(ts: i64) -> string {
		y, mo, d := time.date(time.unix(ts, 0))
		return fmt.tprintf("%04d-%02d-%02dT12:00:00Z", y, int(mo), d)
	}

	iso_200d := mk_iso(now_s - 200 * 86400)
	iso_400d := mk_iso(now_s - 400 * 86400)
	iso_10d  := mk_iso(now_s - 10 * 86400)
	iso_5d   := mk_iso(now_s - 5 * 86400)
	iso_1d   := mk_iso(now_s - 1 * 86400)

	tr_200d := fmt.tprintf("%s/s-200d.jsonl", pi_sess)
	tr_400d := fmt.tprintf("%s/s-400d.jsonl", pi_sess)
	testing.expect(t, pr2_write(tr_200d, fmt.tprintf(
		`{{"type":"session","id":"s200","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Keep retention_200d_token indexed under 365d default"}}}}`+"\n",
		iso_200d, proj, iso_200d,
	)))
	testing.expect(t, pr2_write(tr_400d, fmt.tprintf(
		`{{"type":"session","id":"s400","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Expire retention_400d_token under 365d default"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"toolCall","id":"old_t","name":"bash","arguments":{{"command":"./build.sh test retention_400d_tool_tok"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"old_t","toolName":"bash","isError":false,"content":"ok"}}}}`+"\n",
		iso_400d, proj, iso_400d, iso_400d, iso_400d,
	)))

	ui := Caller{kind = .UI}
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	// 200d session IS indexed; 400d session is NOT indexed under 365d default
	r200 := run_command(Memory_Search{query = "retention_200d_token"}, ui)
	testing.expect(t, r200.ok && strings.contains(r200.data, "retention_200d_token"), r200.data)
	r400 := run_command(Memory_Search{query = "retention_400d_token"}, ui)
	testing.expect(t, r400.ok && strings.contains(r400.data, `"total":0`), r400.data)

	// 2. Setting memory_fts_retention_days = 0 means UNLIMITED (persists and restores cleanly!).
	r_set0 := run_command(Set_Memory_Fts_Retention{days = 0}, ui)
	testing.expectf(t, r_set0.ok, "set_memory_fts_retention(0) failed: %s", r_set0.error)
	testing.expect_value(t, memory_fts_retention_days(), 0)

	// Verify workspace_json() persists explicit 0 and workspace_restore() restores explicit 0 (not 365!).
	saved := workspace_json()
	testing.expect(t, strings.contains(saved, `"memory_fts_retention_days":0`), saved)
	settings_defaults()
	testing.expect_value(t, memory_fts_retention_days(), 365)
	testing.expect_value(t, workspace_restore(saved), "")
	testing.expect_value(t, memory_fts_retention_days(), 0)
	state.settings.home_dir = notes

	// Normal incremental background sync (NO manual full rebuild!) MUST automatically re-index
	// previously excluded 400-day-old transcripts (both prose and tool) once retention is widened!
	_ = memory_sync_kick_if_needed(memory_db_path())
	memory_sync_wait()
	r400_unlim := run_command(Memory_Search{query = "retention_400d_token"}, ui)
	testing.expect(t, r400_unlim.ok && strings.contains(r400_unlim.data, "retention_400d_token"), r400_unlim.data)
	r400_tool := run_command(Memory_Search{query = "retention_400d_tool_tok", role = "tool"}, ui)
	testing.expect(t, r400_tool.ok && strings.contains(r400_tool.data, "retention_400d_tool_tok"), r400_tool.data)

	// 3. Soft storage ceiling (memory_max_total_transcript_chunks): prunes oldest transcripts first!
	// Remove old test files and create 3 sessions (10d, 5d, 1d), each producing 3 chunks (2 prose + 1 tool = 9 total).
	_ = os.remove(tr_200d)
	_ = os.remove(tr_400d)

	mk_sess :: proc(path, id, iso, proj, tok: string) -> bool {
		return pr2_write(path, fmt.tprintf(
			`{{"type":"session","id":%q,"timestamp":%q,"cwd":%q}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"User prose %s_prose"}}}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"text","text":"Asst prose %s_reply"}},{{"type":"toolCall","id":"t1","name":"bash","arguments":{{"command":"git status %s_tool"}}}}]}}}}`+"\n"+
			`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"t1","toolName":"bash","isError":false,"content":"ok"}}}}`+"\n",
			id, iso, proj, iso, tok, iso, tok, tok, iso,
		))
	}
	tr_old := fmt.tprintf("%s/cap-oldest.jsonl", pi_sess)
	tr_mid := fmt.tprintf("%s/cap-middle.jsonl", pi_sess)
	tr_new := fmt.tprintf("%s/cap-newest.jsonl", pi_sess)
	testing.expect(t, mk_sess(tr_old, "c1", iso_10d, proj, "cap_oldest"))
	testing.expect(t, mk_sess(tr_mid, "c2", iso_5d, proj, "cap_middle"))
	testing.expect(t, mk_sess(tr_new, "c3", iso_1d, proj, "cap_newest"))

	// Set ceiling to 6 chunks: 9 total -> must prune oldest (3 chunks), leaving middle (3) + newest (3) = 6!
	memory_max_total_transcript_chunks = 6
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	// Oldest prose & tool MUST be pruned from both transcript_fts and tool_fts!
	r_old_p := run_command(Memory_Search{query = "cap_oldest_prose"}, ui)
	testing.expectf(t, r_old_p.ok && strings.contains(r_old_p.data, `"total":0`), "oldest prose must be pruned: %s", r_old_p.data)
	r_old_t := run_command(Memory_Search{query = "cap_oldest_tool", role = "tool"}, ui)
	testing.expectf(t, r_old_t.ok && strings.contains(r_old_t.data, `"total":0`), "oldest tool must be pruned: %s", r_old_t.data)

	// Middle & newest MUST remain searchable (both prose and tool)!
	testing.expect(t, strings.contains(run_command(Memory_Search{query = "cap_middle_prose"}, ui).data, "cap_middle_prose"))
	testing.expect(t, strings.contains(run_command(Memory_Search{query = "cap_middle_tool", role = "tool"}, ui).data, "cap_middle_tool"))
	testing.expect(t, strings.contains(run_command(Memory_Search{query = "cap_newest_prose"}, ui).data, "cap_newest_prose"))
	testing.expect(t, strings.contains(run_command(Memory_Search{query = "cap_newest_tool", role = "tool"}, ui).data, "cap_newest_tool"))

	// Verify DB state: chunks_complete == 0 on pruned oldest source, sources & session_stats still present!
	real_old := fs_real(tr_old)
	old_sid := memory_session_id(real_old)
	db, oerr := memory_query_db_get(memory_db_path(), create_if_missing = false)
	testing.expectf(t, oerr == "" && db != nil, "open db after ceiling prune: %s", oerr)
	if db != nil {
		q_i :: proc(db: ^sq.DB, sql_s, arg: string) -> int {
			st, pe := sq.prepare(db, sql_s)
			if pe != "" || st == nil do return -1
			defer sq.finalize(st)
			if arg != "" do sq.bind_text(st, 1, arg)
			if sq.step(st) == sq.ROW do return int(sq.column_int64(st, 0))
			return 0
		}
		testing.expect_value(t, q_i(db, "SELECT count(*) FROM chunks WHERE kind = 'transcript'", ""), 6)
		testing.expect_value(t, q_i(db, "SELECT chunks_complete FROM sources WHERE path = ?1", real_old), 0)
		testing.expect_value(t, q_i(db, "SELECT count(*) FROM sources WHERE path = ?1", real_old), 1)
		testing.expect_value(t, q_i(db, "SELECT count(*) FROM session_stats WHERE source_path = ?1", real_old), 1)
	}

	// Verify pruned session is still listed by memory_sessions AND readable from disk via memory_read_session!
	r_sess := run_command(Memory_Sessions{}, ui)
	testing.expectf(t, r_sess.ok && strings.contains(r_sess.data, old_sid), "pruned session must stay in memory_sessions: %s", r_sess.data)
	r_read := run_command(Memory_Read_Session{session_id = old_sid, from_turn = 1, to_turn = 5}, ui)
	testing.expectf(t, r_read.ok && strings.contains(r_read.data, "cap_oldest_prose"), "pruned session must still be readable from disk: %s", r_read.data)
}

@(test)
memory_pr2_tool_fts_privilege_gate_and_open_isolation :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	root := pr2_test_dir("priv-gate")
	defer os.remove_all(root)

	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	pi_agent := fmt.tprintf("%s/pi-agent", root)
	pi_sess := fmt.tprintf("%s/sessions/proj1", pi_agent)
	proj1 := fmt.tprintf("%s/proj1", root)
	proj2 := fmt.tprintf("%s/proj2", root)
	for d in ([]string{ddir, notes, pi_sess, fmt.tprintf("%s/.git", proj1), fmt.tprintf("%s/.git", proj2)}) {
		os.make_directory_all(d)
	}

	old_state := state
	old_home := home_root
	old_cooldown := memory_sync_cooldown
	old_data, had_data := os.lookup_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_pi, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	old_cl, had_cl := os.lookup_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_cx, had_cx := os.lookup_env("CODEX_HOME", context.temp_allocator)
	memory_sync_reset()
	defer {
		memory_sync_reset()
		state = old_state
		home_root = old_home
		memory_sync_cooldown = old_cooldown
		if had_data do os.set_env("DECKHAND_DATA_DIR", old_data)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if had_pi do os.set_env("PI_CODING_AGENT_DIR", old_pi)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		if had_cl do os.set_env("CLAUDE_CONFIG_DIR", old_cl)
		else do os.unset_env("CLAUDE_CONFIG_DIR")
		if had_cx do os.set_env("CODEX_HOME", old_cx)
		else do os.unset_env("CODEX_HOME")
	}

	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("PI_CODING_AGENT_DIR", pi_agent)
	os.set_env("CLAUDE_CONFIG_DIR", fmt.tprintf("%s/no-cl", root))
	os.set_env("CODEX_HOME", fmt.tprintf("%s/no-cx", root))
	home_root = ddir
	memory_sync_cooldown = 0
	state = {}
	state.settings.home_dir = notes
	state.settings.atlas_learns = true

	// Register two projects and three sessions: proj1 tab (11), proj2 tab (22), home panel tab (33).
	append(&state.projects, Project{id = 1, cwd = proj1, label = "proj1"})
	append(&state.projects, Project{id = 2, cwd = proj2, label = "proj2"})
	s1 := Open_Session{id = 1, project_id = 1, cwd = proj1}
	append(&s1.tabs, Tab{id = 11})
	s2 := Open_Session{id = 2, project_id = 2, cwd = proj2}
	append(&s2.tabs, Tab{id = 22})
	sh := Open_Session{id = 3, project_id = 0, cwd = notes, home = true}
	append(&sh.tabs, Tab{id = 33})
	append(&state.open_sessions, s1, s2, sh)
	defer {
		for &osess in state.open_sessions do delete(osess.tabs)
		delete(state.open_sessions)
		delete(state.projects)
	}

	now_s := time.time_to_unix(time.now())
	t_now := time.unix(now_s - 300, 0)
	y, mo, d := time.date(t_now)
	iso := fmt.tprintf("%04d-%02d-%02dT10:00:00Z", y, int(mo), d)

	tr_path := fmt.tprintf("%s/priv-gate.jsonl", pi_sess)
	testing.expect(t, pr2_write(tr_path, fmt.tprintf(
		`{{"type":"session","id":"pg1","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Neutral session header"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Question about priv_gate_prose_tok"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[{{"type":"text","text":"Checking build output."}},{{"type":"toolCall","id":"t1","name":"bash","arguments":{{"command":"./build.sh test priv_gate_tool_tok"}}}}]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"t1","toolName":"bash","isError":false,"content":"12 tests passed"}}}}`+"\n",
		iso, proj1, iso, iso, iso, iso,
	)))

	ui := Caller{kind = .UI}
	ctl := Caller{kind = .Control}
	scr := Caller{kind = .Script}
	hub_ui := Caller{kind = .UI, hub = true}
	web_ui := Caller{kind = .UI, web = true}
	panel1 := Caller{kind = .Panel, tab_id = 11}
	panel2 := Caller{kind = .Panel, tab_id = 22}
	home_panel := Caller{kind = .Panel, tab_id = 33}
	mod_all := Caller{kind = .Mod, mod_id = "testmod", mod_caps = MOD_CAPS_ALL}

	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	// Fetch chunk IDs as local UI
	tool_id := ""
	r_ui_tool := run_command(Memory_Search{query = "priv_gate_tool_tok", role = "tool"}, ui)
	testing.expectf(t, r_ui_tool.ok && strings.contains(r_ui_tool.data, "priv_gate_tool_tok"), "UI must find tool chunk: %s", r_ui_tool.data)
	if o, ok := pr2_parse_obj(t, r_ui_tool.data); ok {
		hits := o["hits"].(json.Array)
		if len(hits) > 0 do tool_id = string(hits[0].(json.Object)["id"].(json.String))
	}
	testing.expect(t, tool_id != "", "expected tool chunk id")

	prose_id := ""
	r_ui_prose := run_command(Memory_Search{query = "priv_gate_prose_tok", role = "user"}, ui)
	testing.expectf(t, r_ui_prose.ok && strings.contains(r_ui_prose.data, "priv_gate_prose_tok"), "UI must find prose chunk: %s", r_ui_prose.data)
	if o, ok := pr2_parse_obj(t, r_ui_prose.data); ok {
		hits := o["hits"].(json.Array)
		if len(hits) > 0 do prose_id = string(hits[0].(json.Object)["id"].(json.String))
	}
	testing.expect(t, prose_id != "", "expected prose chunk id")

	// 1. Disallowed callers MUST be refused role="tool", get ZERO tool hits on role="", and be refused memory_open on tool_id!
	for denied in ([]Caller{mod_all, hub_ui, web_ui, scr, Caller{kind = .Control, hub = true}}) {
		r_role := run_command(Memory_Search{query = "priv_gate_tool_tok", role = "tool"}, denied)
		testing.expectf(t, !r_role.ok, "caller %v (hub=%v web=%v tab=%d) must be refused role=tool, got ok: %s", denied.kind, denied.hub, denied.web, denied.tab_id, r_role.data)

		r_all := run_command(Memory_Search{query = "priv_gate_tool_tok"}, denied)
		if r_all.ok {
			testing.expectf(t, strings.contains(r_all.data, `"total":0`), "caller %v must get 0 tool hits on role='', got: %s", denied.kind, r_all.data)
		}

		r_open := run_command(Memory_Open{id = tool_id}, denied)
		testing.expectf(t, !r_open.ok, "caller %v must be refused memory_open on tool chunk, got: %s", denied.kind, r_open.data)
		if denied.kind != .Mod {
			testing.expectf(t, strings.contains(r_open.error, "not found or out of scope"), "uniform error expected for %v, got: %s", denied.kind, r_open.error)
		}
	}

	// Cross-project tab (panel2) must see 0 tool hits from proj1 and be refused memory_open on proj1's tool chunk.
	r_p2_tool := run_command(Memory_Search{query = "priv_gate_tool_tok", role = "tool"}, panel2)
	testing.expectf(t, r_p2_tool.ok && strings.contains(r_p2_tool.data, `"total":0`), "cross-project tab must get 0 tool hits: %s", r_p2_tool.data)
	r_p2_all := run_command(Memory_Search{query = "priv_gate_tool_tok"}, panel2)
	testing.expectf(t, r_p2_all.ok && strings.contains(r_p2_all.data, `"total":0`), "cross-project tab must get 0 hits on role='': %s", r_p2_all.data)
	r_p2_open := run_command(Memory_Open{id = tool_id}, panel2)
	testing.expectf(t, !r_p2_open.ok && strings.contains(r_p2_open.error, "not found or out of scope"), "cross-project tab must be refused tool open: %s", r_p2_open.error)

	// 2. Prose memory_open with before/after MUST NEVER leak tool chunks into prose windows!
	for c_prose in ([]Caller{ui, panel1, ctl, home_panel}) {
		r_p := run_command(Memory_Open{id = prose_id, before = 2, after = 2}, c_prose)
		testing.expectf(t, r_p.ok && strings.contains(r_p.data, "priv_gate_prose_tok"), "prose open failed for %v: %s", c_prose.kind, r_p.error)
		testing.expectf(t, !strings.contains(r_p.data, "priv_gate_tool_tok"), "prose memory_open must NEVER mix tool chunks for %v: %s", c_prose.kind, r_p.data)
	}

	// 3. Owning local project tab (panel1), local UI, and Atlas (ctl, home_panel) CAN search role="tool", role="", and open tool_id with neighbors!
	for allowed in ([]Caller{ui, panel1, ctl, home_panel}) {
		rt := run_command(Memory_Search{query = "priv_gate_tool_tok", role = "tool"}, allowed)
		testing.expectf(t, rt.ok && strings.contains(rt.data, "priv_gate_tool_tok"), "allowed caller %v must find role=tool: %s", allowed.kind, rt.data)
		ra := run_command(Memory_Search{query = "priv_gate_tool_tok"}, allowed)
		testing.expectf(t, ra.ok && strings.contains(ra.data, "priv_gate_tool_tok"), "allowed caller %v must find tool via role='': %s", allowed.kind, ra.data)
		ro := run_command(Memory_Open{id = tool_id, before = 1, after = 1}, allowed)
		testing.expectf(t, ro.ok && strings.contains(ro.data, "priv_gate_tool_tok") && strings.contains(ro.data, "priv_gate_prose_tok"), "allowed caller %v must open tool chunk with prose neighbors: %s", allowed.kind, ro.data)
	}
}

@(test)
memory_pr2_short_db_sql_cli_secret_redaction :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	testing.expect(t, redactions_all_valid(), "all REDACTIONS must compile cleanly")

	// 1. Direct redact_secrets checks for short DB/SQL/CLI credentials
	cases := [?]struct {
		input:  string,
		secret: string,
	} {
		{"PGPASSWORD=" + "hunter2" + " psql -h db.local -U app -c \"SELECT 1\"", "hunter2"},
		{"MYSQL_PWD=" + "abc" + " mysql -u root -e \"SHOW TABLES\"", "abc"},
		{"REDISCLI_AUTH=" + "r3d1s" + " redis-cli ping", "r3d1s"},
		{"mysql -uroot -p" + "hunter2" + " -e \"SHOW TABLES\"", "hunter2"},
		{"mariadb -u root -p " + "s3cr3t" + " -e \"SHOW TABLES\"", "s3cr3t"},
		{"sshpass -p " + "shortpw" + " ssh deploy@host \"git status\"", "shortpw"},
		{"redis-cli -a " + "radpass" + " ping", "radpass"},
		{"curl -u " + "admin:pass123" + " https://api.example.com/v1", "pass123"},
		{"curl --user=" + "admin:pass456" + " https://api.example.com/v1", "pass456"},
		{"psql postgres://app:" + "hunter2" + "@db.internal/prod -c \"SELECT 1\"", "hunter2"},
		{"sqlite3 app.db \"UPDATE users SET password='" + "Passw0rd!" + "' WHERE id=1\"", "Passw0rd!"},
	}
	for tc in cases {
		out := redact_secrets(tc.input)
		testing.expectf(t, !strings.contains(out, tc.secret), "short secret leaked in %q -> %q", tc.input, out)
		testing.expectf(t, strings.contains(out, "[REDACTED]"), "missing [REDACTED] in %q -> %q", tc.input, out)
		testing.expect_value(t, redact_secrets(out), out)
	}

	// Non-secret prose & flag-only mysql -p must NOT be over-redacted
	testing.expect_value(t, redact_secrets("password = true"), "password = true")
	testing.expect_value(t, redact_secrets(`mysql -p -e "SHOW TABLES"`), `mysql -p -e "SHOW TABLES"`)

	// 2. End-to-end transcript indexing: none of the plain-text passwords may land in chunks or tool_fts!
	root := pr2_test_dir("short-sec")
	defer os.remove_all(root)
	ddir := fmt.tprintf("%s/data", root)
	notes := fmt.tprintf("%s/notes", root)
	pi_agent := fmt.tprintf("%s/pi-agent", root)
	pi_sess := fmt.tprintf("%s/sessions/proj", pi_agent)
	proj := fmt.tprintf("%s/proj", root)
	for d in ([]string{ddir, notes, pi_sess, fmt.tprintf("%s/.git", proj)}) {
		os.make_directory_all(d)
	}

	old_state := state
	old_home := home_root
	old_cooldown := memory_sync_cooldown
	old_data, had_data := os.lookup_env("DECKHAND_DATA_DIR", context.temp_allocator)
	old_pi, had_pi := os.lookup_env("PI_CODING_AGENT_DIR", context.temp_allocator)
	old_cl, had_cl := os.lookup_env("CLAUDE_CONFIG_DIR", context.temp_allocator)
	old_cx, had_cx := os.lookup_env("CODEX_HOME", context.temp_allocator)
	memory_sync_reset()
	defer {
		memory_sync_reset()
		state = old_state
		home_root = old_home
		memory_sync_cooldown = old_cooldown
		if had_data do os.set_env("DECKHAND_DATA_DIR", old_data)
		else do os.unset_env("DECKHAND_DATA_DIR")
		if had_pi do os.set_env("PI_CODING_AGENT_DIR", old_pi)
		else do os.unset_env("PI_CODING_AGENT_DIR")
		if had_cl do os.set_env("CLAUDE_CONFIG_DIR", old_cl)
		else do os.unset_env("CLAUDE_CONFIG_DIR")
		if had_cx do os.set_env("CODEX_HOME", old_cx)
		else do os.unset_env("CODEX_HOME")
	}

	os.set_env("DECKHAND_DATA_DIR", ddir)
	os.set_env("PI_CODING_AGENT_DIR", pi_agent)
	os.set_env("CLAUDE_CONFIG_DIR", fmt.tprintf("%s/no-cl", root))
	os.set_env("CODEX_HOME", fmt.tprintf("%s/no-cx", root))
	home_root = ddir
	memory_sync_cooldown = 0
	state = {}
	state.settings.home_dir = notes

	now_s := time.time_to_unix(time.now())
	t_now := time.unix(now_s - 300, 0)
	y, mo, d := time.date(t_now)
	iso := fmt.tprintf("%04d-%02d-%02dT10:00:00Z", y, int(mo), d)

	tr_path := fmt.tprintf("%s/short-sec.jsonl", pi_sess)
	testing.expect(t, pr2_write(tr_path, fmt.tprintf(
		`{{"type":"session","id":"ss1","timestamp":%q,"cwd":%q}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"user","content":"Check db tools"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"assistant","content":[`+
			`{{"type":"toolCall","id":"c1","name":"bash","arguments":{{"command":"PGPASSWORD=pgpw_leak1 psql -c \"SELECT 1\""}}}},`+
			`{{"type":"toolCall","id":"c2","name":"bash","arguments":{{"command":"MYSQL_PWD=mypw_leak2 mysql -e \"SHOW TABLES\""}}}},`+
			`{{"type":"toolCall","id":"c3","name":"bash","arguments":{{"command":"mysql -uroot -pmysql_leak3 -e \"SHOW TABLES\""}}}},`+
			`{{"type":"toolCall","id":"c4","name":"bash","arguments":{{"command":"curl -u admin:curl_leak4 https://api.example.com/health"}}}},`+
			`{{"type":"toolCall","id":"c5","name":"bash","arguments":{{"command":"psql postgres://app:uri_leak5/base64+pw@db/prod -c \"SELECT 1\""}}}},`+
			`{{"type":"toolCall","id":"c6","name":"bash","arguments":{{"command":"sqlite3 app.db \"UPDATE users SET password='sql_leak6'\""}}}},`+
			`{{"type":"toolCall","id":"c7","name":"bash","arguments":{{"command":"bash -c 'set -euo pipefail; ./build.sh test'"}}}}`+
		`]}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"c1","toolName":"bash","isError":false,"content":"1 row"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"c2","toolName":"bash","isError":false,"content":"tables"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"c3","toolName":"bash","isError":false,"content":"tables"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"c4","toolName":"bash","isError":true,"content":"Error: 401 unauthorized"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"c5","toolName":"bash","isError":false,"content":"1 row"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"c6","toolName":"bash","isError":false,"content":"1 row"}}}}`+"\n"+
		`{{"type":"message","timestamp":%q,"message":{{"role":"toolResult","toolCallId":"c7","toolName":"bash","isError":true,"content":"Error: test_set_pipefail_sentinel failed"}}}}`+"\n",
		iso, proj, iso, iso, iso, iso, iso, iso, iso, iso, iso,
	)))

	ui := Caller{kind = .UI}
	testing.expect(t, run_command(Memory_Rebuild{full = true}, ui).ok)

	// Confirm all 7 tool chunks were indexed (including `set -euo pipefail; ./build.sh test`),
	// yet NONE of the 6 passwords (including `/` inside URI password) appear in chunks or tool_fts!
	db, oerr := memory_query_db_get(memory_db_path(), create_if_missing = false)
	testing.expectf(t, oerr == "" && db != nil, "open db: %s", oerr)
	if db != nil {
		if st, pe := sq.prepare(db, "SELECT count(*) FROM chunks WHERE role = 'tool'"); pe == "" && st != nil {
			if sq.step(st) == sq.ROW do testing.expect_value(t, int(sq.column_int64(st, 0)), 7)
			sq.finalize(st)
		}
		if st, pe := sq.prepare(db, "SELECT body FROM chunks"); pe == "" && st != nil {
			for sq.step(st) == sq.ROW {
				body := sq.column_text(st, 0)
				for leaked in ([]string{"pgpw_leak1", "mypw_leak2", "mysql_leak3", "curl_leak4", "uri_leak5", "base64+pw", "sql_leak6"}) {
					testing.expectf(t, !strings.contains(body, leaked), "password %q leaked into chunks.body: %s", leaked, body)
				}
			}
			sq.finalize(st)
		}
	}
	for leaked in ([]string{"pgpw_leak1", "mypw_leak2", "mysql_leak3", "curl_leak4", "uri_leak5", "sql_leak6"}) {
		rs := run_command(Memory_Search{query = leaked, role = "tool"}, ui)
		testing.expectf(t, rs.ok && strings.contains(rs.data, `"total":0`), "password %q must not match tool_fts: %s", leaked, rs.data)
	}
	r_set := run_command(Memory_Search{query = "test_set_pipefail_sentinel", role = "tool"}, ui)
	testing.expectf(t, r_set.ok && strings.contains(r_set.data, "test_set_pipefail_sentinel"), "set -euo pipefail script failure must be indexed in tool_fts: %s", r_set.data)
}
