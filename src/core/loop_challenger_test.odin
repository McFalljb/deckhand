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

// Independent V1 truth table: allowed outcome sets by producer, then the
// extra mode/phase/cause requirements of each mechanism. Reserved codes fail.
@(private = "file")
challenger_valid :: proc(p, o, mode, phase, coverage, mech, dest: i64) -> bool {
	if coverage > 4 || (coverage == 3 && o == 1) do return false
	switch p {
	case 0, 2: return o == 0 && mech == 0 && dest == 0
	case 1: if o > 3 && o != 6 do return false
	case 3: if o != 4 do return false
	case 4: if o != 5 do return false
	case: return false
	}
	if coverage == 4 || (dest != 0 && p != 3) do return false
	switch mech {
	case 0: return true
	case 1: return mode == 3 && phase == 4
	case 2: return phase == 6
	case 3: return mode == 1 && phase == 6
	case 4: return o == 5
	case 5, 6: return o == 6
	}
	return false
}

@(test)
loop_challenger_fact_envelope :: proc(t: ^testing.T) {
	Entry :: struct {bits: i64, category: string}
	valid := make([dynamic]Entry, 0, 2200, context.temp_allocator)
	excluded, wrongly_supported := 0, 0
	for b in i64(0) ..< 1 << 19 {
		p, o, mode, phase := b & 7, b >> 3 & 7, b >> 6 & 3, b >> 8 & 7
		coverage, mech, dest := b >> 11 & 7, b >> 14 & 7, b >> 17
		want := challenger_valid(p, o, mode, phase, coverage, mech, dest)
		f := Tool_Call_Facts{Tool_Fact_Provenance(p), Tool_Fact_Outcome(o), Tool_Fact_Mode(mode), Tool_Fact_Phase(phase),
			Tool_Fact_Coverage(coverage), Tool_Fact_Mechanism(mech), Tool_Fact_Destination(dest)}
		got, ok := tool_call_facts_unpack(TOOL_CALL_FACT_VER, b)
		if ok != want || tool_call_facts_check(f) != want || tool_call_facts_pack(f) != (want ? b : -1) ||
		   (ok && got != f) || (!ok && got != {}) {
			testing.expectf(t, false, "V1 envelope disagrees on %d (valid=%t)", b, want)
			return
		}
		if !ok do continue
		category := challenger_class(got)
		append(&valid, Entry{b, category})
		if (got.outcome == .User_Cancel || got.outcome == .Dev_Failure) &&
		   (got.mechanism == .Batch_Write_Read || got.mechanism == .Repeated_Foreground_Poll) {
			excluded += 1
			if category != "" do wrongly_supported += 1
		}
	}
	testing.expect(t, excluded > 0)
	testing.expect_value(t, wrongly_supported, 0)
	testing.expect_value(t, len(valid), 2186)
	accepted, err := json.marshal(valid[:], {}, context.temp_allocator)
	testing.expect(t, err == nil)
	challenger_python(t, `import json, runpy, sys
rp = runpy.run_path(sys.argv[1])
entries = [dict(bits=b, category=rp['challenger_class'](f) or '') for b in range(1 << 19)
           if (f := rp['unpack_facts'](1, b)) is not None]
assert entries == json.loads(sys.argv[2])`, string(accepted))
	for i in 19 ..< 64 {
		for b in ([]i64{i64(1) << uint(i), (i64(1) << uint(i)) | 9, -i64(i)}) {
			got, ok := tool_call_facts_unpack(TOOL_CALL_FACT_VER, b)
			testing.expect(t, !ok && got == {})
		}
	}
}

@(private = "file")
challenger_python :: proc(t: ^testing.T, script: string, args: ..string) {
	replay := fmt.tprintf("%s/scripts/loop-eval/replay.py", strings.trim_suffix(strings.trim_right(#directory, "/"), "/src/core"))
	cmd := make([dynamic]string, context.temp_allocator)
	append(&cmd, "/usr/bin/env", "python3", "-I", "-c", script, replay)
	append(&cmd, ..args)
	st, _, stderr, err := os.process_exec(os.Process_Desc{command = cmd[:]}, context.temp_allocator)
	testing.expectf(t, err == nil && st.exit_code == 0, "challenger parity: %v %s", err, string(stderr))
}

@(test)
loop_challenger_fact_layout :: proc(t: ^testing.T) {
	// The exhaustive test binds these shifts/masks to pack and unpack. Read
	// the actual enum names and values, including codes absent in fixtures.
	layout := strings.builder_make(context.temp_allocator)
	strings.write_byte(&layout, '[')
	shifts := [7]int{0, 3, 6, 8, 11, 14, 17}
	masks := [7]int{7, 7, 3, 7, 7, 7, 3}
	for ty, i in ([]typeid{Tool_Fact_Provenance, Tool_Fact_Outcome, Tool_Fact_Mode, Tool_Fact_Phase,
	                       Tool_Fact_Coverage, Tool_Fact_Mechanism, Tool_Fact_Destination}) {
		en := runtime.type_info_base(type_info_of(ty)).variant.(runtime.Type_Info_Enum)
		for value, j in en.values do testing.expect_value(t, int(value), j)
		names, err := json.marshal(en.names, {}, context.temp_allocator)
		testing.expect(t, err == nil)
		fmt.sbprintf(&layout, "%s[%d,%d,%s]", i == 0 ? "" : ",", shifts[i], masks[i], string(names))
	}
	strings.write_byte(&layout, ']')
	challenger_python(t, `import json, runpy, sys
rp = runpy.run_path(sys.argv[1])
assert rp['TOOL_CALL_FACT_VER'] == int(sys.argv[2])
assert json.dumps(rp['FACT_FIELDS'], separators=(',', ':')) == sys.argv[3]
assert not any(rp['unpack_facts'](1, b) for b in (-1, 1 << 19, 1 << 62))`,
		fmt.tprintf("%d", TOOL_CALL_FACT_VER), strings.to_string(layout))
}

@(private = "file")
CH_CUTOFF :: i64(1_796_101_200_000) // 2026-12-01T00:00:00-05:00
@(private = "file")
CH_OFFSET :: i64(-5 * 3_600_000)

// Exercise the two real readers against the same database; compare bytes, not
// just sets of candidates. The Python connection must also leave no snapshot open.
@(private = "file")
challenger_result :: proc(t: ^testing.T, db: ^sq.DB, path: string) -> (json.Object, string) {
	raw, err := loop_challenger_json(db, CH_CUTOFF, CH_OFFSET)
	testing.expect_value(t, err, "")
	challenger_python(t, `import json, runpy, sqlite3, sys
rp = runpy.run_path(sys.argv[1])
db = sqlite3.connect(sys.argv[2])
db.execute('PRAGMA query_only = 1')
got = rp['challenger'](db, rp['parse_cutoff']('2026-12-01T00:00:00-05:00'))
assert not db.in_transaction
assert json.dumps(got, separators=(',', ':')) == sys.argv[3], got
assert got['blind_packets'] == sorted(got['ranked'], key=json.dumps)
for p in got['blind_packets']:
    assert set(p) == set('mechanism supporting_calls supporting_episodes distinct_roots distinct_days counterexamples unknown_observations reliable_duration_ms missing_timing evidence_status avoidability'.split())
    assert p['avoidability'] == 'unknown'
    assert p['mechanism'] in ('batch_write_read','repeated_foreground_poll','policy_denial','runtime_failure','validation_refusal')`, path, raw)
	v, perr := jg.parse_string(raw, .JSON, true, context.temp_allocator)
	testing.expectf(t, perr == nil && !strings.contains(raw, "CANARY"), "invalid/private output: %s", raw)
	return v.(json.Object), raw
}

@(private = "file")
challenger_fixture :: proc(t: ^testing.T) -> (db: ^sq.DB, path, dir: string) {
	tmp, _ := os.temp_dir(context.temp_allocator)
	dir = fmt.tprintf("%s/challenger-%d", strings.trim_right(tmp, "/"), time.now()._nsec)
	os.make_directory_all(dir)
	path = fmt.tprintf("%s/index.db", fs_real(dir))
	err: string
	db, err = memory_open_db(path)
	if !testing.expect_value(t, err, "") do return
	testing.expect_value(t, sq.exec(db, fmt.tprintf(`INSERT INTO sources(path,source_id,kind,harness,account_id,account_label,
		project_path,canonical_project,session_id,parent_session_id,title,mtime_ns,size,updated_at,tool_calls_ver) VALUES
		('/CANARY/a',1,'transcript','pi','','','/p','/p','CANARY_A','','',0,0,0,%d),
		('/CANARY/b',2,'transcript','pi','','','/p','/p','CANARY_B','','',0,0,0,%d),
		('/CANARY/c',3,'transcript','pi','','','/p','/p','child','CANARY_A','',0,0,0,%d),
		('/CANARY/d',4,'transcript','claude','acct','','/p','/p','mirror','','',0,0,0,%d);
		INSERT INTO tool_strings(id,val) VALUES (1,'read'),(2,'shell_list'),(3,'monitor'),(4,'bg_wait'),(5,'read:enoent'),(6,'CANARY');`,
		TOOL_CALLS_SCHEMA_VER, TOOL_CALLS_SCHEMA_VER, TOOL_CALLS_SCHEMA_VER, TOOL_CALLS_SCHEMA_VER)), "")
	return
}

@(test)
loop_challenger_controls :: proc(t: ^testing.T) {
	db, path, dir := challenger_fixture(t)
	defer os.remove_all(dir)
	if db == nil do return
	defer sq.close(db)
	insert := proc(t: ^testing.T, db: ^sq.DB, src, ts, op, tool, bits: i64, dur: i64 = 10, ver: i64 = TOOL_CALL_FACT_VER, bridge: i64 = 0) {
		testing.expect_value(t, sq.exec(db, fmt.tprintf(`INSERT INTO tool_calls(source_id,ts_ms,op_id,tool_id,fact_ver,fact_bits,
			duration_ms,dur_reliable,call_id_hash,is_bridge_id,is_error,err_sig_id) VALUES (%d,%d,%d,%d,%d,%d,%d,%d,%d,%d,%d,%d)`,
			src, ts, op, tool, ver, bits, dur, dur < 0 ? 0 : 1, bridge, bridge == 0 ? 0 : 1, tool == 1 ? 1 : 0, tool == 1 ? 5 : 0)), "")
	}
	batch := tool_call_facts_pack({provenance = .Trusted_Tool_Event, coverage = .Complete, phase = .Search_Read,
		execution_mode = .Parallel_Batch, mechanism = .Batch_Write_Read})
	missing := tool_call_facts_pack({provenance = .Trusted_Tool_Event, coverage = .Complete, phase = .Search_Read, execution_mode = .Parallel_Batch})
	poll := tool_call_facts_pack({provenance = .Trusted_Tool_Event, coverage = .Complete, outcome = .Success, phase = .Wait_Watch,
		execution_mode = .Foreground, mechanism = .Repeated_Foreground_Poll})
	watch := tool_call_facts_pack({provenance = .Trusted_Tool_Event, coverage = .Complete, outcome = .Success, phase = .Wait_Watch, mechanism = .Explicit_Watch_Wait})
	policy := tool_call_facts_pack({provenance = .Guard_Event, coverage = .Complete, outcome = .Policy_Denial})
	refusal := tool_call_facts_pack({provenance = .Validator_Event, coverage = .Complete, outcome = .Validation_Refusal, mechanism = .Pre_Dispatch_Refusal})
	failure := tool_call_facts_pack({provenance = .Trusted_Tool_Event, coverage = .Complete, outcome = .Runtime_Failure, mechanism = .Python_Import_Error})
	// Ten calls (including child retries) are one episode. Even a second root
	// on a second day is not yet three independent observations.
	lo := CH_CUTOFF - 14 * LOOP_DAY_MS
	for i in 0 ..< 10 do insert(t, db, i % 2 == 0 ? 1 : 3, lo + i64(i), 0, 6, failure)
	insert(t, db, 2, CH_CUTOFF - 1, 0, 6, failure)
	burst, _ := challenger_result(t, db, path)
	testing.expect_value(t, len(burst["ranked"].(json.Array)), 0)
	testing.expect_value(t, string(burst["evidence_status"].(json.String)), "observed")
	insert(t, db, 1, CH_CUTOFF - 1, 0, 6, failure)
	// Same errors, different mechanisms; same wait stratum, intentional vs repeated.
	for ts, i in ([]i64{lo, lo + LOOP_DAY_MS - 1, lo + LOOP_DAY_MS}) {
		src: i64 = i == 0 ? 1 : 2 // same root on either side of local midnight
		insert(t, db, src, ts, 1, 1, batch, i == 2 ? -1 : 10)
		insert(t, db, src, ts, 1, 1, missing)
		insert(t, db, src, ts, 2, 2, poll, 20)
		insert(t, db, src, ts, 2, i == 1 ? 4 : 3, watch)
		insert(t, db, src, ts, 3, 6, policy)
		insert(t, db, src, ts, 4, 6, refusal, 20) // measured tie with poll
	}
	clean := tool_call_facts_pack({provenance = .Trusted_Tool_Event, coverage = .Complete, outcome = .Success})
	insert(t, db, 1, lo, 4, 6, clean)
	insert(t, db, 1, CH_CUTOFF, 2, 2, poll)
	insert(t, db, 1, lo - 1, 2, 2, poll)
	insert(t, db, 1, CH_CUTOFF - 1, 3, 6, policy, 1, 1, 77)
	insert(t, db, 4, CH_CUTOFF - 1, 3, 6, policy, 1, 1, 77)
	root, before := challenger_result(t, db, path)
	// Sometimes: all five classes recur; recurrence beats duration and lexical
	// order breaks ties. Blind packets must not preserve this ordering.
	ranked := root["ranked"].(json.Array)
	if !testing.expect_value(t, len(ranked), 5) do return
	for name, i in ([]string{"policy_denial", "runtime_failure", "repeated_foreground_poll", "validation_refusal", "batch_write_read"}) {
		p := ranked[i].(json.Object)
		testing.expect_value(t, string(p["mechanism"].(json.String)), name)
		testing.expect_value(t, int(p["supporting_episodes"].(json.Integer)), i == 0 ? 4 : 3)
		testing.expect_value(t, int(p["distinct_roots"].(json.Integer)), 2)
		testing.expect_value(t, int(p["distinct_days"].(json.Integer)), i == 0 ? 3 : 2)
	}
	testing.expect_value(t, string(root["blind_packets"].(json.Array)[0].(json.Object)["mechanism"].(json.String)), "batch_write_read")
	race, wait := ranked[4].(json.Object), ranked[2].(json.Object)
	testing.expect_value(t, int(race["supporting_calls"].(json.Integer)), 3)
	testing.expect_value(t, int(race["unknown_observations"].(json.Integer)), 3)
	testing.expect_value(t, int(race["reliable_duration_ms"].(json.Integer)), 20)
	testing.expect_value(t, int(race["missing_timing"].(json.Integer)), 1)
	testing.expect_value(t, int(wait["supporting_calls"].(json.Integer)), 3)
	testing.expect_value(t, int(wait["counterexamples"].(json.Integer)), 3)
	testing.expect_value(t, string(wait["evidence_status"].(json.String)), "observed")
	testing.expect_value(t, int(ranked[3].(json.Object)["counterexamples"].(json.Integer)), 1)
	testing.expect_value(t, int(ranked[0].(json.Object)["supporting_calls"].(json.Integer)), 4)
	testing.expect_value(t, int(ranked[1].(json.Object)["supporting_calls"].(json.Integer)), 12)
	testing.expect_value(t, sq.exec(db, `CREATE TEMP TABLE rev AS SELECT * FROM tool_calls ORDER BY id DESC;
		DELETE FROM tool_calls; UPDATE rev SET id = -id; INSERT INTO tool_calls SELECT * FROM rev; DROP TABLE rev;`), "")
	_, after := challenger_result(t, db, path)
	testing.expect_value(t, after, before)

	// Historical, retired/future versions, corrupt and transcript-inferred calls
	// cannot create support or clean controls, even with otherwise plausible bits.
	inferred := tool_call_facts_pack({provenance = .Transcript_Inferred, phase = .Wait_Watch})
	for pair in ([][2]i64{{0, 0}, {0, poll}, {0, watch}, {2, poll}, {1, 1 << 19 | poll}, {1, inferred}, {1, 7}}) {
		insert(t, db, 1, lo, 2, 2, pair[1], 10, pair[0])
	}
	partial, partial_raw := challenger_result(t, db, path)
	testing.expect_value(t, int(partial["unknown_or_untrusted"].(json.Integer)), 10)
	wait = partial["ranked"].(json.Array)[2].(json.Object)
	testing.expect_value(t, int(wait["supporting_calls"].(json.Integer)), 3)
	testing.expect_value(t, int(wait["unknown_observations"].(json.Integer)), 7)
	testing.expect_value(t, string(wait["counterexamples"].(json.String)), "unknown")
	testing.expect_value(t, string(wait["evidence_status"].(json.String)), "partial")

	scope := Memory_Scope{is_project_tab = true, project_path = "/p", claude_account = "acct", allow_pi = true}
	scoped, serr := loop_challenger_json(db, CH_CUTOFF, CH_OFFSET, scope)
	testing.expect_value(t, serr, "")
	testing.expect_value(t, scoped, partial_raw)
	testing.expect_value(t, sq.exec(db, `UPDATE tool_calls SET call_id_hash = 88 WHERE source_id = 4;
		UPDATE sources SET canonical_project = '/elsewhere' WHERE source_id = 3;`), "")
	// Neither a pi twin outside the project nor its coverage can affect the scope.
	scoped, serr = loop_challenger_json(db, CH_CUTOFF, CH_OFFSET, scope)
	testing.expect_value(t, serr, "")
	testing.expect(t, strings.contains(scoped, `"mechanism":"policy_denial","supporting_calls":5`))
	insert(t, db, 3, lo, 2, 2, poll, 10, 1, 88)
	testing.expect_value(t, sq.exec(db, `UPDATE sources SET tool_calls_ver = 0 WHERE source_id = 3`), "")
	same, same_err := loop_challenger_json(db, CH_CUTOFF, CH_OFFSET, scope)
	testing.expect_value(t, same_err, "")
	testing.expect_value(t, same, scoped)
	stale, _ := challenger_result(t, db, path)
	testing.expect_value(t, string(stale["ranked"].(json.Array)[0].(json.Object)["counterexamples"].(json.String)), "unknown")
	testing.expect_value(t, sq.exec(db, `ALTER TABLE tool_calls DROP COLUMN fact_ver; ALTER TABLE tool_calls DROP COLUMN fact_bits;`), "")
	old, _ := challenger_result(t, db, path)
	testing.expect(t, bool(old["missing_fact_schema"].(json.Boolean)))
	testing.expect_value(t, string(old["evidence_status"].(json.String)), "unknown")
	testing.expect_value(t, len(old["ranked"].(json.Array)), 0)
	testing.expect_value(t, int(old["unknown_or_untrusted"].(json.Integer)), 40) // 41 in window, one bridge twin
	testing.expect_value(t, sq.exec(db, "DROP TABLE sources"), "")
	ancient, _ := challenger_result(t, db, path)
	testing.expect_value(t, string(ancient["unknown_or_untrusted"].(json.String)), "unknown")
}

@(test)
loop_challenger_coverage :: proc(t: ^testing.T) {
	db, path, dir := challenger_fixture(t)
	defer os.remove_all(dir)
	if db == nil do return
	defer sq.close(db)
	poll := tool_call_facts_pack({provenance = .Trusted_Tool_Event, coverage = .Complete, outcome = .Success,
		execution_mode = .Foreground, phase = .Wait_Watch, mechanism = .Repeated_Foreground_Poll})
	clean := tool_call_facts_pack({provenance = .Trusted_Tool_Event, coverage = .Complete, outcome = .Success})
	day := CH_CUTOFF - LOOP_DAY_MS
	testing.expect_value(t, sq.exec(db, fmt.tprintf(`INSERT INTO tool_calls(source_id,ts_ms,op_id,tool_id,fact_ver,fact_bits,dur_reliable,duration_ms) VALUES
		(1,%d,2,2,1,%d,1,10), (2,%d,2,2,1,%d,1,10), (2,%d,2,2,1,%d,1,10), (2,%d,2,4,1,%d,1,10);`,
		day, poll, day, poll, day - 1, poll, day, clean)), "")
	observed, baseline := challenger_result(t, db, path)
	testing.expect_value(t, string(observed["evidence_status"].(json.String)), "observed")
	// Tool 4 shares op 2 only via a clean control. Tool 3 is unrelated.
	for tool in ([]int{0, 2, 4, 3}) {
		testing.expect_value(t, sq.exec(db, fmt.tprintf("INSERT INTO tool_calls(source_id,ts_ms,op_id,tool_id,fact_ver) VALUES (1,%d,0,%d,0)", day, tool)), "")
		ambiguous, _ := challenger_result(t, db, path)
		packet := ambiguous["ranked"].(json.Array)[0].(json.Object)
		testing.expect_value(t, string(packet["mechanism"].(json.String)), "repeated_foreground_poll")
		testing.expect_value(t, string(packet["evidence_status"].(json.String)), tool == 3 ? "observed" : "partial")
		testing.expect_value(t, int(packet["unknown_observations"].(json.Integer)), tool == 3 ? 0 : 1)
		if tool == 3 {
			testing.expect_value(t, int(packet["counterexamples"].(json.Integer)), 1)
		} else {
			unknown, _ := packet["counterexamples"].(json.String)
			testing.expect_value(t, string(unknown), "unknown")
		}
		testing.expect_value(t, sq.exec(db, "DELETE FROM tool_calls WHERE fact_ver = 0"), "")
	}
	// Missing sources taint coverage, not calls with an existing, out-of-scope source.
	testing.expect_value(t, sq.exec(db, fmt.tprintf(`UPDATE sources SET canonical_project = '/elsewhere' WHERE source_id = 3;
		INSERT INTO tool_calls(source_id,ts_ms) VALUES (3,%d),(99,%d);`, day, CH_CUTOFF)), "")
	scope := Memory_Scope{is_project_tab = true, project_path = "/p", allow_pi = true}
	scoped, err := loop_challenger_json(db, CH_CUTOFF, CH_OFFSET, scope)
	testing.expect_value(t, err, "")
	testing.expect_value(t, scoped, baseline)
	testing.expect_value(t, sq.exec(db, "DELETE FROM tool_calls WHERE source_id = 3; UPDATE tool_calls SET ts_ms = ts_ms - 1 WHERE source_id = 99"), "")
	orphan, _ := challenger_result(t, db, path)
	testing.expect_value(t, string(orphan["evidence_status"].(json.String)), "partial")
	p := orphan["ranked"].(json.Array)[0].(json.Object)
	unknown, _ := p["counterexamples"].(json.String)
	testing.expect_value(t, string(unknown), "unknown")

	// Claude parallel calls can have complete control counts but no timing.
	batch := Tool_Call_Facts{provenance = .Trusted_Tool_Event, coverage = .Partial_Timing, phase = .Search_Read,
		execution_mode = .Parallel_Batch, mechanism = .Batch_Write_Read}
	testing.expect_value(t, sq.exec(db, fmt.tprintf(`DELETE FROM tool_calls WHERE source_id = 99;
		UPDATE sources SET harness = 'claude'; UPDATE tool_calls SET tool_id = 1, op_id = 1;
		UPDATE tool_calls SET fact_bits = %d, duration_ms = -1, dur_reliable = 0 WHERE fact_bits = %d;`,
		tool_call_facts_pack(batch), poll)), "")
	untimed, _ := challenger_result(t, db, path)
	p = untimed["ranked"].(json.Array)[0].(json.Object)
	testing.expect_value(t, string(p["evidence_status"].(json.String)), "partial")
	testing.expect_value(t, int(p["missing_timing"].(json.Integer)), 3)
	count, _ := p["counterexamples"].(json.Integer)
	testing.expect_value(t, int(count), 1)

	// Unkeyed, missing operation on the supporting tool, and missing root all
	// count once. A different tool's missing operation cannot contaminate this group.
	testing.expect_value(t, sq.exec(db, fmt.tprintf(`UPDATE sources SET session_id = '' WHERE source_id = 4;
		INSERT INTO tool_calls(source_id,ts_ms,op_id,tool_id,fact_ver,fact_bits) VALUES
		(1,%d,0,0,0,0), (1,%d,0,1,0,0), (1,%d,0,2,0,0), (4,%d,1,1,1,%d);`, day, day, day, day, clean)), "")
	for fallback in 0 ..< 2 {
		if fallback == 1 {
			// The same tool now also has direct fallback support. No double counting.
			testing.expect_value(t, sq.exec(db, "UPDATE tool_calls SET op_id = 0 WHERE source_id = 1 AND op_id = 1"), "")
		}
		partial, _ := challenger_result(t, db, path)
		p = partial["ranked"].(json.Array)[0].(json.Object)
		testing.expect_value(t, int(p["unknown_observations"].(json.Integer)), 3)
		unknown, _ = p["counterexamples"].(json.String)
		testing.expect_value(t, string(unknown), "unknown")
	}
	// A failing step must own its error after finalize, rollback and DB reuse.
	testing.expect_value(t, sq.exec(db, `ALTER TABLE tool_calls RENAME TO calls;
		CREATE VIEW tool_calls AS SELECT source_id,ts_ms,op_id,tool_id,fact_ver,abs(-9223372036854775808) AS fact_bits,
		dur_reliable,duration_ms,call_id_hash,is_bridge_id FROM calls;`), "")
	_, step_err := loop_challenger_json(db, CH_CUTOFF, CH_OFFSET)
	_ = sq.exec(db, "SELECT * FROM nonexistent")
	testing.expect_value(t, step_err, "integer overflow")
}
