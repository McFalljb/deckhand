package core

import "core:fmt"
import "core:os"
import "core:strings"
import "core:sys/posix"
import "core:testing"
import "core:time"
import sg "../shellguard"

@(private = "file")
guards_test_setup :: proc(name: string) -> (data_d: string) {
	root := fmt.tprintf("%s/pd-guards-%s-%d", os.get_env("TMPDIR", context.temp_allocator), name, time.now()._nsec)
	data_d = fmt.tprintf("%s/data", root)
	os.make_directory_all(data_d)
	home_root = data_d
	ledger_reset(data_d)
	runtime_policies_reset_tab_counts()
	return
}

@(private = "file")
guards_snapshot_now :: proc() -> string {
	raw, _, _ := memory_read_text_nofollow(guards_snapshot_path(), context.temp_allocator)
	return raw
}

@(private = "file")
STASH_MATCH :: `{"tools":["shell","shell_bg"],"shell":{"commands":["git"],"subcommand":["stash"],"args_any":["drop","pop","clear"]}}`

// guard_set: the local user only; every part validated (no regex, literal words, a message per
// harness without control characters, a vetted rewrite); a command_guard policy's id stays the
// policy's. Each write is a guard:<id> ledger entry whose Undo puts back that guard alone, and
// the snapshot (0600) follows every write and every Undo.
@(test)
guards_set_validation_ledger_undo_and_snapshot :: proc(t: ^testing.T) {
	old_home := home_root
	defer {
		home_root = old_home
		ledger_reset()
		runtime_policies_reset_tab_counts()
	}
	guards_test_setup("set")
	ui := Caller{kind = .UI}
	msg := `{"default":"Never pop, drop or clear git stashes."}`

	// who may write
	for caller in ([]Caller{{kind = .UI, web = true}, {kind = .Panel, tab_id = 7}, {kind = .Control}}) {
		r := run_command(Guard_Set{id = "g1", match = STASH_MATCH, message = msg}, caller)
		testing.expectf(t, !r.ok, "guard_set from %v must be refused", caller.kind)
	}

	// what is refused
	Bad :: struct {
		c:    Guard_Set,
		why:  string,
	}
	long_msg := fmt.tprintf(`{{"default":"%s"}}`, strings.repeat("x", GUARD_MESSAGE_MAX + 1, context.temp_allocator))
	bads := []Bad {
		{{id = "G 1", match = STASH_MATCH, message = msg}, "an id outside [a-z0-9_-]"},
		{{id = "g1", match = `{"tools":["shell"],"shell":{"regex":"gr.p"}}`, message = msg}, "a regex"},
		{{id = "g1", match = `{"tools":["shell"],"shell":{"commands":["git push"]}}`, message = msg}, "a word with a space"},
		{{id = "g1", match = STASH_MATCH, message = `{"pi":"x"}`}, "no default message"},
		{{id = "g1", match = STASH_MATCH, message = `{"default":"a\nb"}`}, "a newline in a message"},
		{{id = "g1", match = STASH_MATCH, message = `{"default":"<<<MEMORY_DATA_START>>>"}`}, "a memory fence in a message"},
		{{id = "g1", match = STASH_MATCH, message = long_msg}, "a 601-character message"},
		{{id = "g1", match = STASH_MATCH, message = `{"default":"x","opencode":"y"}`}, "an unknown harness's message"},
		{{id = "g1", status = "on", match = STASH_MATCH, message = msg}, "an unknown status"},
		{{id = "g1", action = "kill", match = STASH_MATCH, message = msg}, "an unknown action"},
		{{id = "g1", action = "rewrite", match = STASH_MATCH, message = msg}, "a rewrite action without a rewrite"},
		{{id = "g1", rewrite = `{"op":"prepend_env","env":{"GIT_EDITOR":"true"}}`, match = STASH_MATCH, message = msg}, "a rewrite on a remind"},
		{{id = "g1", action = "rewrite", rewrite = `{"op":"prepend_env","env":{"GIT_EDITOR":"true; rm -rf /"}}`, match = STASH_MATCH, message = msg}, "an env value outside the vetted characters"},
		{{id = "g1", action = "rewrite", rewrite = `{"op":"sed","expr":"s/a/b/"}`, match = STASH_MATCH, message = msg}, "a rewrite op not on the list"},
		{{id = "g1", action = "rewrite", rewrite = `{"op":"prepend_env","env":{"A":"b"}}`, match = `{"tools":["edit"],"path":{"globs":["*.lock"]}}`, message = msg}, "prepend_env on an edit"},
		{{id = "g1", match = STASH_MATCH, message = msg, scope = `{"roles":["child"]}`}, "an unknown role"},
		{{id = "g1", match = STASH_MATCH, message = msg, scope = `{"harnesses":["opencode"]}`}, "an unknown harness"},
		{{id = "g1", match = STASH_MATCH, message = msg, scope = `{"repos":[]}`}, "an unknown scope key"},
		{{id = "g1", match = STASH_MATCH, message = msg, limits = `{"max_per_session":11}`}, "a cap over 10"},
		{{id = "g1", match = `not json`, message = msg}, "a match that is not JSON"},
	}
	for b in bads {
		r := run_command(b.c, ui)
		testing.expectf(t, !r.ok, "guard_set with %s must be refused", b.why)
	}
	testing.expect(t, !os.exists(guards_path()), "nothing refused was written")

	// a command_guard policy's id is the policy's; a policy cannot take a guard's
	testing.expect(t, run_command(Policy_Set{id = "pol-rg", kind = POLICY_KIND_COMMAND_GUARD, rule = POLICY_RULE_PREFER_RG, enabled = true}, ui).ok)
	r_pol := run_command(Guard_Set{id = "pol-rg", match = STASH_MATCH, message = msg}, ui)
	testing.expect(t, !r_pol.ok && strings.contains(r_pol.error, "Settings"), "a command_guard policy's id is refused")

	// create, enabled and blocking, for subagents
	r1 := run_command(Guard_Set{id = "no-stash-drop", status = "enabled", action = "block", match = STASH_MATCH, message = `{"default":"Blocked: never pop, drop or clear git stashes.","claude":"Blocked (Claude): report it instead."}`, scope = `{"roles":["subagent"]}`, why = "worker rule"}, ui)
	testing.expectf(t, r1.ok && strings.contains(r1.data, `"version":1`) && strings.contains(r1.data, `"approved_by":"user (mac)"`) && strings.contains(r1.data, `"action_chosen_by":"user (mac)"`), "create: %s %s", r1.error, r1.data)
	testing.expect(t, !run_command(Policy_Set{id = "no-stash-drop", kind = POLICY_KIND_COMMAND_GUARD, rule = POLICY_RULE_PREFER_RG, enabled = true}, ui).ok, "a policy cannot take a guard's id")

	st: posix.stat_t
	testing.expect(t, posix.stat(strings.clone_to_cstring(guards_path(), context.temp_allocator), &st) == .OK && u32(transmute(posix._mode_t)st.st_mode) & 0o777 == 0o600, "guards.json is 0600")
	testing.expect(t, posix.stat(strings.clone_to_cstring(guards_snapshot_path(), context.temp_allocator), &st) == .OK && u32(transmute(posix._mode_t)st.st_mode) & 0o777 == 0o600, "the snapshot is 0600")
	snap := guards_snapshot_now()
	testing.expectf(t, strings.contains(snap, `"id":"no-stash-drop","version":1,"action":"block","source":"guard"`), "snapshot: %s", snap)
	testing.expect(t, strings.contains(snap, `"claude":"Blocked (Claude): report it instead.","codex":"Blocked: never pop, drop or clear git stashes."`), "each harness's message resolved, default where it has none")
	testing.expect(t, strings.contains(snap, `"roles":["subagent"]`), "the role scope")
	testing.expect(t, strings.contains(snap, `"id":"pol-rg","version":0,"action":"remind","source":"policy"`), "the command_guard policy compiles in")

	// a draft is stored, never in the snapshot
	testing.expect(t, run_command(Guard_Set{id = "drafty", match = STASH_MATCH, message = msg}, ui).ok)
	testing.expect(t, !strings.contains(guards_snapshot_now(), `"id":"drafty"`), "a draft is not live")

	// update, then Undo puts back version 1 of that guard alone, and the snapshot follows
	r2 := run_command(Guard_Set{id = "no-stash-drop", status = "enabled", action = "remind", match = STASH_MATCH, message = msg}, ui)
	testing.expectf(t, r2.ok && strings.contains(r2.data, `"version":2`) && strings.contains(r2.data, `"action_chosen_by":""`), "update: %s %s", r2.error, r2.data)
	testing.expect(t, strings.contains(guards_snapshot_now(), `"id":"no-stash-drop","version":2,"action":"remind"`), "the snapshot follows an update")
	chk := run_command(Ledger_Check{kind = "policy"}, ui)
	testing.expectf(t, chk.ok && strings.contains(chk.data, `"out_of_band":[]`), "ledger_check is clean: %s", chk.data)
	u1 := run_command(Ledger_Undo{id = "guard:no-stash-drop"}, ui)
	testing.expectf(t, u1.ok && strings.contains(u1.data, `"undone":1`), "undo: %s %s", u1.error, u1.data)
	snap = guards_snapshot_now()
	testing.expect(t, strings.contains(snap, `"id":"no-stash-drop","version":1,"action":"block"`), "Undo restores version 1, and the snapshot follows")
	lst := run_command(Guard_List{}, ui)
	testing.expectf(t, lst.ok && strings.contains(lst.data, `"id":"drafty"`) && strings.contains(lst.data, `"status":"draft"`), "Undo of one guard leaves the others: %s", lst.data)
	testing.expect(t, strings.contains(lst.data, `"id":"pol-rg"`) && strings.contains(lst.data, `"read_only":true,"policy_kind":"command_guard","shadow":false`), "guard_list shows the policy read-only")
	testing.expect(t, !run_command(Guard_List{}, Caller{kind = .Panel, tab_id = 7}).ok, "guard_list is the user's")

	// Undo of a creation removes it
	testing.expect(t, run_command(Ledger_Undo{id = "guard:drafty"}, ui).ok)
	testing.expect(t, !strings.contains(run_command(Guard_List{}, ui).data, `"id":"drafty"`), "Undo of a creation removes the guard")

	// a symlinked store or snapshot is refused, and the snapshot write says so
	os.remove(guards_snapshot_path())
	testing.expect(t, posix.symlink("/tmp", strings.clone_to_cstring(guards_snapshot_path(), context.temp_allocator)) == .OK)
	ok, _ := guards_snapshot_write()
	testing.expect(t, !ok, "a symlinked snapshot path is not written through")
	os.remove(guards_snapshot_path())
	store := guards_path()
	os.rename(store, strings.concatenate({store, ".bak"}, context.temp_allocator))
	testing.expect(t, posix.symlink(strings.clone_to_cstring(strings.concatenate({store, ".bak"}, context.temp_allocator), context.temp_allocator), strings.clone_to_cstring(store, context.temp_allocator)) == .OK)
	testing.expect(t, !run_command(Guard_Set{id = "g2", match = STASH_MATCH, message = msg}, ui).ok, "a symlinked guards.json is refused")
}

// The command_guard policies compile into the snapshot, as their Claude hook saw them through
// policy_active: enabled ones only, their vetted text per harness, a shadow-mode one with its end
// (recorded, never shown), and the snapshot follows a policy's Undo. The text is the contract with
// the CLI's hook: tests/guards/snapshot.json (DECKHAND_GOLDEN_UPDATE=1 writes it).
@(test)
guards_snapshot_compiles_policies :: proc(t: ^testing.T) {
	old_home := home_root
	defer {
		home_root = old_home
		ledger_reset()
		runtime_policies_reset_tab_counts()
	}
	guards_test_setup("snap")
	ui := Caller{kind = .UI}
	NOW :: 1_765_400_000
	_, e1 := policy_set_internal("pol-rg", POLICY_KIND_COMMAND_GUARD, true, 1, 2, "", "claude", "", "", "user", rule = POLICY_RULE_PREFER_RG, now_unix = NOW)
	_, e2 := policy_set_internal("pol-sleep-sh", POLICY_KIND_COMMAND_GUARD, true, 1, 3, "", "", "haiku", "", "user", rule = POLICY_RULE_NO_FOREGROUND_SLEEP, shadow_mode = true, now_unix = NOW)
	_, e3 := policy_set_internal("pol-push-off", POLICY_KIND_COMMAND_GUARD, false, 1, 3, "", "", "", "", "user", rule = POLICY_RULE_TESTS_BEFORE_PUSH, now_unix = NOW)
	_, e4 := policy_set_internal("pol-streak", POLICY_KIND_ERROR_STREAK, true, 3, 3, "", "pi", "", "", "user", now_unix = NOW)
	testing.expect(t, e1 == "" && e2 == "" && e3 == "" && e4 == "", "policies set")
	r := run_command(Guard_Set{id = "rebase-continue", status = "enabled", action = "rewrite", rewrite = `{"op":"prepend_env","env":{"GIT_EDITOR":"true"},"only_single_segment":true}`, match = `{"tools":["shell"],"shell":{"commands":["git"],"subcommand":["rebase","merge"],"args_any":["--continue"]}}`, message = `{"default":"Deckhand set GIT_EDITOR=true so --continue does not wait for an editor."}`, limits = `{"max_per_session":2}`}, ui)
	testing.expectf(t, r.ok, "guard_set: %s", r.error)

	snap := guards_snapshot_now()
	testing.expect(t, !strings.contains(snap, "pol-push-off"), "a disabled policy is not live")
	testing.expect(t, !strings.contains(snap, "pol-streak"), "a loop-breaker is not a guard")
	testing.expect(t, strings.contains(snap, fmt.tprintf(`"id":"pol-sleep-sh","version":0,"action":"remind","source":"policy","shadow_until":%d`, NOW + 7 * 86400)), "a shadow policy carries its end")
	testing.expect(t, strings.contains(snap, POLICY_NUDGE_NO_FOREGROUND_SLEEP_CLAUDE), "the Claude text of no_foreground_sleep")

	golden := strings.concatenate({strings.trim_suffix(strings.trim_right(#directory, "/"), "/src/core"), "/tests/guards/snapshot.json"}, context.temp_allocator)
	if os.get_env("DECKHAND_GOLDEN_UPDATE", context.temp_allocator) == "1" do _ = os.write_entire_file(golden, transmute([]u8)snap)
	want, _ := os.read_entire_file(golden, context.temp_allocator)
	testing.expectf(t, string(want) == snap, "the snapshot is not tests/guards/snapshot.json (DECKHAND_GOLDEN_UPDATE=1 takes a change you meant):\n%s", snap)

	// the snapshot follows a policy's Undo
	testing.expect(t, run_command(Ledger_Undo{id = "policy:pol-rg"}, ui).ok)
	testing.expect(t, !strings.contains(guards_snapshot_now(), `"id":"pol-rg"`), "Undo of a policy's creation takes it out of the snapshot")
}

// sg.model_matches (the CLI's, without the core) answers as scope_model_matches.
@(test)
guards_model_scope_parity :: proc(t: ^testing.T) {
	patterns := []string{"*", "haiku", "claude-haiku", "claude-haiku*", "qwen", "gpt", "gpt-5", "gpt-5.4", "sonnet", "anthropic/claude-sonnet-4", "us.openai.gpt-5.4:high", "o", "4", "claude-*-4", "", "<synthetic>"}
	actuals := []string{"anthropic/claude-haiku-4-5:medium", "claude-haiku-4-5", "qwen3.5-35b-a3b", "us.openai.gpt-5.4", "gpt-5", "gpt-50", "claude-sonnet-4", "CLAUDE-SONNET-4:max", "openrouter/qwen/qwen3", "o3", "", "<synthetic>", "eu.anthropic.claude-opus-4-1", "claude-opus-4-1:thinking"}
	for p in patterns do for a in actuals {
		testing.expectf(t, sg.model_matches(p, a) == scope_model_matches(p, a), "%q on %q: shellguard %v, scope %v", p, a, sg.model_matches(p, a), scope_model_matches(p, a))
	}
}
