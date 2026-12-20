package core

// The mods' area of the command transcripts (mod_host.odin, curator.odin; transcript_test.odin,
// TR_AREAS). `fixture mods` puts the mods' host on the notes fixture's data folder, none spawned;
// `set mods restart|stop` is a new core's host or a quit's; `set mod_age` ages a mod for the
// curator; `set ledger_ago` ages the ledger's changes for the undo circuit breaker, which `show
// mod_breaker` reads. The mod: State path and the mod:ID:token caller are the core's (tr_set_path,
// tr_caller).

import "core:fmt"
import "core:os"
import "core:strconv"
import "core:strings"
import "core:testing"
import "core:time"

tr_area_mods :: proc() -> Tr_Area {
	return {tables = {fixtures = TM_FIXTURES[:], sets = TM_SETS[:], shows = TM_SHOWS[:]}}
}

@(private = "file")
TM_FIXTURES := [?]Tr_Verb {
	// mods: the mods' host on the notes fixture's data dir (mods/, mod-state.json), none spawned;
	// mods on, not paused, the Safety Dial balanced
	{"mods", "", 0, proc(tr: ^Tr, _: []string, _: map[string]string) {
		data := fmt.tprintf("%s/data", tr.home)
		if tr.home == "" || home_root != data {
			tr_fail(tr, "mods: after fixture notes")
			return
		}
		mod_host_reset(data, no_spawn = true)
		harness_overlays_reset(data)
		state.settings.mods_enabled, state.settings.mods_paused, state.settings.mods_resumed_ts = true, false, 0
		state.settings.permission_level = .Balanced
		state.settings.dial_mods = .Balanced
		mod_active_agent_cap_override = -1
		testing.cleanup(tr.t, proc(_: rawptr) {
			mod_active_agent_cap_override = -1
			state.settings.permission_level = .Balanced
			mod_host_reset()
			harness_overlays_reset()
		}, nil)
	}},
}

@(private = "file")
TM_SETS := [?]Tr_Verb {
	// mods restart | stop: a new core's mods (metrics flushed, the host reset on the same dir,
	// mod_host_on_startup); the hosts stopped (as at a quit or pause: dirty metrics saved)
	{"mods", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		switch args[0] if len(args) == 1 else "" {
		case "restart":
			dir := strings.clone(mod_host.dir_override, context.temp_allocator)
			mod_host_flush_metrics()
			mod_host_reset(dir, no_spawn = true)
			mod_host_on_startup()
		case "stop": mod_host_stop_all()
		case: tr_fail(tr, "set mods restart|stop")
		}
	}},
	// mod_age ID DAYS: the mod first seen DAYS ago and never used (what the curator archives)
	{"mod_age", "", 2, proc(tr: ^Tr, args: []string, _: map[string]string) {
		m := mod_host.mods[args[0]] if len(args) == 2 else nil
		if m == nil {
			tr_fail(tr, "set mod_age ID DAYS: a mod")
			return
		}
		m.first_seen_ts, m.last_used_ts = tr_now()._nsec / 1e9 - i64(tr_u64(args[1])) * 86400, 0
	}},
	// ledger_ago SECONDS: every ledger change made SECONDS ago (the mods' undo circuit breaker's
	// 7-day window; before a resume, its watermark after them)
	{"ledger_ago", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		n, ok := strconv.parse_i64(args[0] if len(args) == 1 else "", 10)
		if !ok || n <= 0 do tr_fail(tr, "set ledger_ago SECONDS")
		else do ledger_set_change_ts_for_test("", time.now()._nsec / 1e9 - n)
	}},
	// mod_cap N: override the active agent mod cap for compact transcript tests (-1 restores default 128)
	{"mod_cap", "", 1, proc(tr: ^Tr, args: []string, _: map[string]string) {
		n, ok := strconv.parse_int(args[0] if len(args) == 1 else "", 10)
		if !ok || n < -1 do tr_fail(tr, "set mod_cap N")
		else do mod_active_agent_cap_override = n
	}},
}

@(private = "file")
TM_SHOWS := [?]Tr_Verb {
	// mod_breaker: the mods' undo circuit breaker (mod_check_circuit_breaker, nothing paused)
	{"mod_breaker", "", 0, proc(tr: ^Tr, _: []string, _: map[string]string) {
		cb := mod_check_circuit_breaker(apply_pause = false)
		fmt.sbprintf(&tr.out, "  tripped=%v agent_changes=%d reverted=%d\n", cb.tripped, cb.total_agent_changes, cb.reverted_changes)
	}},
}

@(test)
cmd_mod_metrics :: proc(t: ^testing.T) {cmdlog(t, "mod_metrics")}

@(test)
cmd_mod_limits :: proc(t: ^testing.T) {cmdlog(t, "mod_limits")}

@(test)
cmd_mod_curator :: proc(t: ^testing.T) {cmdlog(t, "mod_curator")}

@(test)
cmd_mod_breaker :: proc(t: ^testing.T) {cmdlog(t, "mod_breaker")}

@(test)
cmd_mod_caller :: proc(t: ^testing.T) {cmdlog(t, "mod_caller")}

// The area's rows do what they say and refuse what they cannot read, where a golden update cannot
// take a mistake.
@(test)
cmd_harness_mods :: proc(t: ^testing.T) {
	{
		bad: Tr
		context.allocator = tr_begin(&bad, t)
		tr_run(&bad, {"fixture home", "fixture mods", "set mods sideways", "set mod_age nope 3", "set ledger_ago soon"})
		out := strings.clone(strings.to_string(bad.out), context.temp_allocator)
		failures := bad.failures
		tr_stop(&bad)
		for l in ([]string{"FAILED: mods: after fixture notes", "FAILED: set mods restart|stop", "FAILED: set mod_age ID DAYS: a mod", "FAILED: set ledger_ago SECONDS"}) {
			testing.expectf(t, strings.contains(out, l), "%q in\n%s", l, out)
		}
		testing.expect_value(t, failures, 4)
	}
	tr: Tr
	context.allocator = tr_begin(&tr, t)
	defer tr_stop(&tr)
	PROPOSE :: `> {"type":"mod_propose","id":"m1","manifest_toml":"id = \"m1\"\nversion = \"1.0.0\"\napi = 1\ncreated_by = \"agent\"\ncapabilities = [\"display\"]\n","init_lua":"return 1"}`
	tr_run(&tr, {"fixture home", "fixture notes", "fixture mods", "as control", PROPOSE})
	testing.expectf(t, tr.failures == 0 && mod_host.mods["m1"] != nil, "%s", strings.to_string(tr.out))
	// fixture mods: the host on the notes' data dir, mods on and not paused
	testing.expect(t, mod_host.dir_override == fmt.tprintf("%s/data", tr.home) && state.settings.mods_enabled && !state.settings.mods_paused)

	tr_run(&tr, {"set mod_age m1 31"})
	m := mod_host.mods["m1"]
	testing.expect_value(t, tr_now()._nsec / 1e9 - m.first_seen_ts, 31 * 86400)
	testing.expect_value(t, m.last_used_ts, 0)

	// stop saves the dirty metrics; restart reads them back from disk (not from memory)
	m.use_count = 7
	mod_host.metrics_dirty = true
	tr_run(&tr, {"set mods stop"})
	saved, _ := os.read_entire_file(fmt.tprintf("%s/data/mod-state.json", tr.home), context.temp_allocator)
	testing.expectf(t, strings.contains(string(saved), `"use_count":7`), "mod-state.json: %s", saved)
	mod_host.mods["m1"].use_count = 0
	mod_host.metrics_dirty = false
	tr_run(&tr, {"set mod:m1.last_error boom", "set mods restart"}) // last_error: in memory only
	testing.expect(t, mod_host.mods["m1"] != nil && mod_host.mods["m1"].use_count == 7 && mod_host.mods["m1"].last_error == "", "restart: a new host, mod-state.json read again")

	mark := len(tr.out.buf)
	tr_run(&tr, {"show mod_breaker"})
	cb := mod_check_circuit_breaker(apply_pause = false)
	want := fmt.tprintf("show mod_breaker\n  tripped=false agent_changes=%d reverted=0\n", cb.total_agent_changes)
	testing.expectf(t, cb.total_agent_changes == 1 && string(tr.out.buf[mark:]) == want, "%q", string(tr.out.buf[mark:]))

	// set ledger_ago: the ledger's changes that old (the breaker's 7-day window sees it)
	tr_run(&tr, {"set ledger_ago 518400"})
	testing.expect_value(t, mod_check_circuit_breaker(apply_pause = false).total_agent_changes, 1)
	tr_run(&tr, {"set ledger_ago 691200"})
	testing.expect_value(t, mod_check_circuit_breaker(apply_pause = false).total_agent_changes, 0)
	testing.expect_value(t, tr.failures, 0)
}
