package core

// Recover automatically (holder_recover.odin): only a lost holder proven gone is replaced, and a
// replacement that keeps failing (or keeps dying) backs off instead of looping.

import "core:strings"
import "core:sync"
import "core:sys/posix"
import "core:testing"

// The schedule against a reference written apart: polled every 100 ms with the holder dead, the
// tries come at 0, then 5 s, 30 s, 2 min and every 10 min after the one before while each fails;
// one that succeeds and dies at once waits the same; a holder up 10 min starts the schedule over;
// a holder that is not proven dead is never tried and leaves the schedule as it was.
@(test)
holder_auto_schedule :: proc(t: ^testing.T) {
	// every try fails
	{
		a: Holder_Auto
		tries := make([dynamic]i64, context.temp_allocator)
		for now := i64(0); now <= 1_400_000; now += 100 do if holder_auto_due(&a, now, true) do append(&tries, now)
		want := []i64{0, 5_000, 35_000, 155_000, 755_000, 1_355_000}
		testing.expectf(t, len(tries) == len(want), "tries %v", tries)
		for w, i in want do if i < len(tries) do testing.expectf(t, tries[i] == w, "try %d at %d, want %d", i, tries[i], w)
	}
	// alive, away or hung (not proven dead): never, the schedule untouched
	{
		a := Holder_Auto{n = 2, next = 40_000, ok_at = 0}
		before := a
		for now := i64(0); now <= 100_000; now += 100 do testing.expect(t, !holder_auto_due(&a, now, false), "tried a holder not proven dead")
		testing.expect(t, a == before, "the schedule changed while the holder was not dead")
	}
	// each try succeeds, and the new holder dies at once: still backed off (no loop)
	{
		a: Holder_Auto
		n := 0
		for now := i64(0); now <= 60_000; now += 100 do if holder_auto_due(&a, now, true) {
			a.ok_at = now
			n += 1
		}
		testing.expect_value(t, n, 3) // 0, 5 s, 35 s
	}
	// a holder up 10 min: its loss is tried at once, and the schedule starts over
	{
		a := Holder_Auto{n = 4, next = 2_000_000, ok_at = 1_000_000}
		testing.expect(t, !holder_auto_due(&a, 1_000_000 + HOLDER_AUTO_STEADY - 1, true), "within 10 min of the last success: backed off")
		testing.expect(t, holder_auto_due(&a, 1_000_000 + HOLDER_AUTO_STEADY, true), "steady 10 min: tried at once")
		testing.expect(t, a.n == 1 && a.next == 1_000_000 + HOLDER_AUTO_STEADY + HOLDER_AUTO_DELAYS[0], "the schedule started over")
	}
}

// Proven dead: lost, not handed over, Keep sessions running on, and holder_alive says no: its pid
// runs nothing, or a process that is not the holder this core attached to (its start time, or its
// executable: not a session holder). Its own process still there (away, hung, stopped) is not.
// While lost, holder_alive and holder_proven_dead always disagree: one rule (finding e).
@(test)
holder_proven_dead_rules :: proc(t: ^testing.T) {
	when TEST_HOOKS { // holder_bin_name is a constant without the test hooks
		saved_pid, saved_start, saved_lost, saved_handed, saved_keep := hc.pid, hc.pid_start, sync.atomic_load(&hc.lost), hc.handed, state.settings.keep_sessions
		saved_bin := holder_bin_name
		defer {
			hc.pid, hc.pid_start, hc.handed = saved_pid, saved_start, saved_handed
			sync.atomic_store(&hc.lost, saved_lost)
			state.settings.keep_sessions = saved_keep
			holder_bin_name = saved_bin
		}
		me := i32(posix.getpid())
		id, ok := lock_proc_ident(me)
		if !testing.expect(t, ok && id.start != 0) do return
		gone := posix.fork() // a child that exited and was reaped: its pid runs nothing
		if gone == 0 do posix._exit(0)
		st: i32
		posix.waitpid(gone, &st, {})
		exe := holder_pid_exe(me)
		mine := exe[strings.last_index_byte(exe, '/') + 1:] // this test binary stands for the holder
		Row :: struct {
			pid:            i32,
			start:          i64,
			lost, handed:   bool,
			keep:           bool,
			bin:            string, // the holder's executable name
			dead:           bool,
		}
		rows := []Row {
			{i32(gone), id.start, true, false, true, mine, true}, // gone
			{me, id.start + 1, true, false, true, mine, true}, // its pid is another process's (start time)
			{me, id.start, true, false, true, HOLDER_BIN, true}, // an unrelated live process: not a session holder
			{me, id.start, true, false, true, mine, false}, // its own process: away or hung
			{me, 0, true, false, true, mine, false}, // no start time to compare: not proven
			{i32(gone), id.start, false, false, true, mine, false}, // not lost
			{i32(gone), id.start, true, true, true, mine, false}, // handed to another core
			{i32(gone), id.start, true, false, false, mine, false}, // Keep sessions running off: no holder wanted
			{0, 0, true, false, true, mine, false}, // never had one
		}
		agree := 0
		for r, i in rows {
			hc.pid, hc.pid_start, hc.handed = r.pid, r.start, r.handed
			sync.atomic_store(&hc.lost, r.lost)
			state.settings.keep_sessions = r.keep
			holder_bin_name = r.bin
			testing.expectf(t, holder_proven_dead() == r.dead, "row %d: %v", i, r)
			if r.lost && !r.handed && r.keep && r.pid > 0 {
				testing.expectf(t, holder_alive() == !holder_proven_dead(), "row %d: holder_alive and holder_proven_dead agree: %v", i, r)
				agree += 1
			}
		}
		testing.expect_value(t, agree, 5)
	}
}
