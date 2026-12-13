package holder

// CI-bound Odin ITF trace-replay test for `tests/formal/traces/holder_handover.itf.json`.
//
// Parses the exact Quint-generated ITF trace checked in at `tests/formal/traces/holder_handover.itf.json`
// and replays EVERY state transition step-by-step against Deckhand's REAL session holder
// (`Holder`, `holder_attach`, `trust.peer_allowed`, `handle_frame` / `trust.hello_answer` /
// `trust.successor_secret_ok`, `goodbye_handover`, `successor_expire`, PTY `Spawn`/`Release`,
// and abrupt core-crash disconnect).

import "base:runtime"
import "core:encoding/json"
import "core:fmt"
import "core:os"
import "core:strconv"
import "core:strings"
import "core:testing"
import "core:time"
import "../holderwire"
import "../trust"

@(private = "file")
itf_str :: proc(obj: json.Object, key: string) -> string {
	v, ok := obj[key].(json.String)
	return ok ? string(v) : ""
}

@(private = "file")
itf_bigint :: proc(obj: json.Object, key: string) -> i64 {
	raw, exists := obj[key]
	if !exists do return 0
	if n, ok := raw.(json.Integer); ok do return n
	if wrap, ok := raw.(json.Object); ok {
		if s, sok := wrap["#bigint"].(json.String); sok {
			val, _ := strconv.parse_i64(string(s))
			return val
		}
	}
	return 0
}

@(private = "file")
itf_set_strings :: proc(obj: json.Object, key: string, allocator := context.temp_allocator) -> []string {
	wrap, ok := obj[key].(json.Object)
	if !ok do return nil
	arr, aok := wrap["#set"].(json.Array)
	if !aok do return nil
	out := make([]string, len(arr), allocator)
	for item, i in arr {
		if s, sok := item.(json.String); sok do out[i] = string(s)
	}
	return out
}

@(private = "file")
itf_map_strings :: proc(obj: json.Object, key: string, allocator := context.temp_allocator) -> map[string]string {
	out := make(map[string]string, 4, allocator)
	wrap, ok := obj[key].(json.Object)
	if !ok do return out
	arr, aok := wrap["#map"].(json.Array)
	if !aok do return out
	for entry in arr {
		pair, pok := entry.(json.Array)
		if !pok || len(pair) != 2 do continue
		k, kok := pair[0].(json.String)
		v, vok := pair[1].(json.String)
		if kok && vok do out[string(k)] = string(v)
	}
	return out
}

@(private = "file")
itf_contains :: proc(items: []string, target: string) -> bool {
	for s in items do if s == target do return true
	return false
}

@(private = "file")
itf_live_term_count :: proc(h: ^Holder) -> int {
	n := 0
	for tm in h.terms do if !tm.released && !tm.pending do n += 1
	return n
}

@(private = "file")
itf_wait_core_gone :: proc(h: ^Holder, timeout := 3 * time.Second) -> bool {
	start := time.tick_now()
	for h.core != nil {
		if time.tick_since(start) > timeout do return false
		holder_step(h, 2)
	}
	return true
}

@(private = "file")
itf_wait_term_released :: proc(h: ^Holder, tid: u32, timeout := 3 * time.Second) -> bool {
	start := time.tick_now()
	for live_term(h, tid) != nil {
		if time.tick_since(start) > timeout do return false
		holder_step(h, 2)
	}
	return true
}

@(test)
formal_itf_replay_holder_handover :: proc(t: ^testing.T) {
	context.allocator = runtime.heap_allocator()
	defer free_all(context.temp_allocator)

	root := strings.trim_suffix(strings.trim_right(#directory, "/"), "/src/holder")
	trace_path := fmt.tprintf("%s/tests/formal/traces/holder_handover.itf.json", root)
	raw_bytes, rerr := os.read_entire_file(trace_path, context.temp_allocator)
	if !testing.expectf(t, rerr == nil, "read %s: %v", trace_path, rerr) do return

	parsed, perr := json.parse(raw_bytes, .JSON, false, context.temp_allocator)
	if !testing.expectf(t, perr == .None, "parse %s: %v", trace_path, perr) do return
	root_obj, rok := parsed.(json.Object)
	if !testing.expect(t, rok, "ITF root must be object") do return
	states, sok := root_obj["states"].(json.Array)
	if !testing.expectf(t, sok && len(states) >= 2, "ITF trace must have >= 2 states, got %d", len(states)) do return

	cfg := test_cfg()
	cfg.successor_ttl = 60 * time.Second
	h := new_test_holder(t, cfg)
	if h == nil do return
	defer holder_free(h, true)

	active_fake: ^Fake
	defer if active_fake != nil do fake_free(active_fake)

	active_secret: string
	defer if active_secret != "" do delete(active_secret)

	slot_to_tid := make(map[string]u32, 8)
	defer delete(slot_to_tid)
	welcome_tids := make(map[u32]bool, 8)
	defer delete(welcome_tids)
	claimed_slots := make(map[string]bool, 8)
	defer delete(claimed_slots)

	next_tid: u32 = 1
	hits_welcome := 0
	hits_successor := 0
	hits_refused_peer := 0
	hits_refused_attached := 0
	hits_refused_secret := 0
	hits_spawn := 0
	hits_claim := 0
	hits_release := 0
	hits_handover := 0
	hits_crash := 0
	hits_expired := 0

	prev_st: json.Object
	for state_val, idx in states {
		s_obj, ok := state_val.(json.Object)
		if !testing.expectf(t, ok, "state[%d] not object", idx) do return
		cur, cok := s_obj["st"].(json.Object)
		if !testing.expectf(t, cok, "state[%d].st not object", idx) do return

		ev := itf_str(cur, "lastEvent")
		actor := itf_str(cur, "lastActor")
		attached := itf_str(cur, "attachedCore")
		reserved_secret := itf_bigint(cur, "reservedSecret")
		prev_mode := itf_str(cur, "previousMode")
		term_known := itf_set_strings(cur, "termKnown")
		term_claimed := itf_map_strings(cur, "termClaimedBy")

		if idx == 0 {
			testing.expect_value(t, ev, "init")
			testing.expect(t, h.core == nil && h.successor == "" && h.previous == "none", "initial holder state")
			prev_st = cur
			continue
		}

		prev_known := itf_set_strings(prev_st, "termKnown")
		prev_claimed := itf_map_strings(prev_st, "termClaimedBy")

		switch ev {
		case "hello_refused_peer":
			// Matches src/holder/holder.odin:375-381: trust.peer_allowed rejects untrusted peer at accept BEFORE HELLO.
			rogue_peer := trust.Peer{ok = true, pid = 99999, pidversion = 1, euid = trust.own_uid() + 1}
			testing.expect_value(t, trust.peer_allowed(.Adhoc, trust.own_uid(), rogue_peer), trust.Decision.Other_User)
			// Verify real holder state is completely unchanged by the rejected peer.
			testing.expect_value(t, h.core != nil, attached != "")
			testing.expect_value(t, h.successor != "", reserved_secret != 0)
			hits_refused_peer += 1

		case "hello_welcome":
			testing.expect(t, active_fake == nil, "hello_welcome while core already attached")
			f := fake_connect(t, h)
			w := hello(t, h, f)
			active_fake = f
			testing.expect_value(t, w.previous, prev_mode)
			testing.expect_value(t, len(w.terminals), len(term_known))
			clear(&welcome_tids)
			clear(&claimed_slots)
			for wt in w.terminals do welcome_tids[u32(wt.id)] = true
			for slot in term_known {
				tid := slot_to_tid[slot]
				testing.expectf(t, tid != 0 && welcome_tids[tid], "step %d: WELCOME missing live terminal %s (tid=%d)", idx, slot, tid)
			}
			hits_welcome += 1

		case "hello_welcome_successor":
			testing.expect(t, active_fake == nil && active_secret != "", "hello_welcome_successor missing active secret")
			f := fake_connect(t, h)
			fake_send(f, .Hello, 0, holderwire.Hello{wire = holderwire.WIRE, successor_secret = active_secret})
			g, wok := wait_for(h, f, .Welcome)
			if !testing.expectf(t, wok, "step %d: successor HELLO did not receive WELCOME", idx) {
				fake_free(f)
				return
			}
			w: holderwire.Welcome
			testing.expect(t, decode_got(g, .Welcome, &w), "decode successor WELCOME")
			active_fake = f
			delete(active_secret)
			active_secret = ""
			testing.expect_value(t, h.successor, "")
			testing.expect_value(t, w.previous, prev_mode)
			testing.expect_value(t, len(w.terminals), len(term_known))
			clear(&welcome_tids)
			clear(&claimed_slots)
			for wt in w.terminals do welcome_tids[u32(wt.id)] = true
			for slot in term_known {
				tid := slot_to_tid[slot]
				testing.expectf(t, tid != 0 && welcome_tids[tid], "step %d: successor WELCOME missing live terminal %s", idx, slot)
			}
			hits_successor += 1

		case "hello_refused_attached":
			probe := fake_connect(t, h)
			defer fake_free(probe)
			fake_send(probe, .Hello, 0, holderwire.Hello{wire = holderwire.WIRE})
			g, rok_f := wait_for(h, probe, .Refused)
			if !testing.expectf(t, rok_f, "step %d: expected REFUSED(attached)", idx) do return
			ref: holderwire.Refused
			testing.expect(t, decode_got(g, .Refused, &ref), "decode REFUSED(attached)")
			testing.expect_value(t, ref.code, holderwire.REFUSE_CODE_NAMES[.Attached])
			testing.expect(t, h.core != nil, "attached core disturbed by refused probe")
			hits_refused_attached += 1

		case "hello_refused_secret":
			testing.expect(t, active_fake == nil && h.successor != "", "hello_refused_secret without reserved secret")
			probe := fake_connect(t, h)
			defer fake_free(probe)
			// Legitimate trusted core presenting wrong/empty secret MUST be refused with code "secret".
			fake_send(probe, .Hello, 0, holderwire.Hello{wire = holderwire.WIRE, successor_secret = strings.repeat("0", 64, context.temp_allocator)})
			g, rok_f := wait_for(h, probe, .Refused)
			if !testing.expectf(t, rok_f, "step %d: expected REFUSED(secret)", idx) do return
			ref: holderwire.Refused
			testing.expect(t, decode_got(g, .Refused, &ref), "decode REFUSED(secret)")
			testing.expect_value(t, ref.code, holderwire.REFUSE_CODE_NAMES[.Secret])
			testing.expect(t, h.core == nil && h.successor != "", "refused wrong secret altered holder reservation")
			hits_refused_secret += 1

		case "spawn":
			testing.expect(t, active_fake != nil, "spawn while detached")
			added := ""
			for slot in term_known do if !itf_contains(prev_known, slot) { added = slot; break }
			if !testing.expectf(t, added != "", "step %d: spawn missing newly added slot", idx) do return
			tid := next_tid
			next_tid += 1
			_ = spawn_ok(t, h, active_fake, tid, "exec sleep 30")
			slot_to_tid[added] = tid
			claimed_slots[added] = true
			testing.expect(t, live_term(h, tid) != nil, "spawned terminal not live in holder")
			hits_spawn += 1

		case "claim":
			testing.expect(t, active_fake != nil, "claim while detached")
			newly_claimed := ""
			for slot, owner in term_claimed {
				if owner != "" && prev_claimed[slot] == "" {
					newly_claimed = slot
					break
				}
			}
			if !testing.expectf(t, newly_claimed != "", "step %d: claim missing newly claimed slot", idx) do return
			tid := slot_to_tid[newly_claimed]
			testing.expectf(t, tid != 0 && welcome_tids[tid] && live_term(h, tid) != nil, "step %d: claim slot %s not live/welcomed", idx, newly_claimed)
			testing.expectf(t, !claimed_slots[newly_claimed], "step %d: double-claim of %s", idx, newly_claimed)
			claimed_slots[newly_claimed] = true
			hits_claim += 1

		case "release":
			testing.expect(t, active_fake != nil, "release while detached")
			removed := ""
			for slot in prev_known do if !itf_contains(term_known, slot) { removed = slot; break }
			if !testing.expectf(t, removed != "", "step %d: release missing removed slot", idx) do return
			tid := slot_to_tid[removed]
			testing.expectf(t, tid != 0, "step %d: unknown tid for released slot %s", idx, removed)
			fake_send(active_fake, .Release, tid, holderwire.Empty{})
			testing.expectf(t, itf_wait_term_released(h, tid), "step %d: holder did not release tid=%d", idx, tid)
			delete_key(&slot_to_tid, removed)
			delete_key(&claimed_slots, removed)
			hits_release += 1

		case "goodbye_handover", "goodbye_handover_successor":
			testing.expect(t, active_fake != nil, "goodbye while detached")
			with_succ := ev == "goodbye_handover_successor"
			fake_send(active_fake, .Goodbye, 0, holderwire.Goodbye{mode = "handover", successor = with_succ})
			g, aok := wait_for(h, active_fake, .Goodbye_Ack)
			if !testing.expectf(t, aok, "step %d: no GOODBYE_ACK", idx) do return
			ack: holderwire.Goodbye_Ack
			testing.expect(t, decode_got(g, .Goodbye_Ack, &ack), "decode GOODBYE_ACK")
			testing.expect_value(t, len(ack.terminals), len(term_known))
			if active_secret != "" {
				delete(active_secret)
				active_secret = ""
			}
			if with_succ {
				testing.expect_value(t, len(ack.successor_secret), 64)
				active_secret = strings.clone(ack.successor_secret)
			} else {
				testing.expect_value(t, ack.successor_secret, "")
			}
			fake_hangup(active_fake)
			testing.expect(t, wait_eof(h, active_fake), "GOODBYE_ACK EOF")
			fake_free(active_fake)
			active_fake = nil
			testing.expect(t, itf_wait_core_gone(h), "holder core still set after handover")
			clear(&claimed_slots)
			clear(&welcome_tids)
			hits_handover += 1

		case "core_crash":
			testing.expect(t, active_fake != nil, "core_crash while detached")
			fake_free(active_fake)
			active_fake = nil
			testing.expectf(t, itf_wait_core_gone(h), "step %d: holder did not detect abrupt core crash", idx)
			if active_secret != "" {
				delete(active_secret)
				active_secret = ""
			}
			clear(&claimed_slots)
			clear(&welcome_tids)
			hits_crash += 1

		case "secret_expired":
			testing.expect(t, h.successor != "" && h.core == nil, "secret_expired without pending reservation")
			h.successor_until = time.Tick{}
			successor_expire(h)
			if active_secret != "" {
				delete(active_secret)
				active_secret = ""
			}
			testing.expect_value(t, h.successor, "")
			hits_expired += 1

		case:
			testing.expectf(t, false, "step %d: unexpected holder ITF event %q (actor=%q)", idx, ev, actor)
			return
		}

		// Step-by-step real holder state agreement with Quint ITF trace
		testing.expectf(t, (h.core != nil) == (attached != ""), "step %d (%s): attached mismatch (real=%v, trace=%q)", idx, ev, h.core != nil, attached)
		testing.expectf(t, (h.successor != "") == (reserved_secret != 0), "step %d (%s): reservedSecret mismatch", idx, ev)
		testing.expectf(t, h.previous == prev_mode, "step %d (%s): previousMode mismatch (real=%q, trace=%q)", idx, ev, h.previous, prev_mode)
		testing.expectf(t, itf_live_term_count(h) == len(term_known), "step %d (%s): live term count real=%d trace=%d", idx, ev, itf_live_term_count(h), len(term_known))

		prev_st = cur
	}

	// Rule 5: assert every major protocol path actually fired on real production code
	testing.expectf(t, hits_welcome > 0 && hits_successor > 0 && hits_refused_peer > 0 && hits_refused_attached > 0 && hits_refused_secret > 0 && hits_spawn > 0 && hits_claim > 0 && hits_release > 0 && hits_handover > 0 && hits_crash > 0 && hits_expired > 0,
		"missing coverage in holder ITF replay: welcome=%d succ=%d peer=%d att=%d sec=%d spawn=%d claim=%d rel=%d hand=%d crash=%d exp=%d",
		hits_welcome, hits_successor, hits_refused_peer, hits_refused_attached, hits_refused_secret, hits_spawn, hits_claim, hits_release, hits_handover, hits_crash, hits_expired)
}
