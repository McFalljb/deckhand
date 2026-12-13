#!/usr/bin/env node
/**
 * Z3 SMT Bitvector Proofs for Deckhand 64-bit Machine ID Packing and 19-bit Tool-Call Fact Bits.
 *
 * Mirrors exact bit layouts and classification rules from:
 *   - src/core/machine_mirror.odin (MACHINE_ID_SHIFT=40, MACHINE_ID_MASK, id_pack, id_machine, id_local)
 *   - src/core/machines.odin       (MACHINE_NO_MAX = 8191)
 *   - src/core/tool_calls.odin     (TOOL_CALL_FACT_VER=1, 19-bit fact_bits layout, tool_call_facts_check/pack/unpack)
 *   - src/core/loop_challenger.odin(challenger_class: Support vs Counterexample vs Unknown)
 *
 * Proved over the ENTIRE 64-bit / 19-bit bitvector space (zero sampling).
 * Includes explicit negative-control mutants proving bit-overlap / shift / guard bugs produce `sat` counterexamples.
 */

import { init } from 'z3-solver';

const QUERY_TIMEOUT_MS = 5000;

// Exact constants from src/core/machine_mirror.odin:49-50 & src/core/machines.odin:175
const MACHINE_ID_SHIFT = 40n;
const MACHINE_ID_MASK = (1n << MACHINE_ID_SHIFT) - 1n; // 0xFFFFFFFFFFn
const MACHINE_NO_MAX = 8191n;                          // 2^13 - 1
const JS_SAFE_INT_LIMIT = 1n << 53n;                   // 2^53 (TS exact integer ceiling)

// Exact 19-bit fact_bits field descriptors from src/core/tool_calls.odin:111-181
const FACT_FIELDS = [
  { name: 'provenance',     shift: 0n,  bits: 3n, max: 4n }, // 0..4 (Unknown..Validator_Event)
  { name: 'outcome',        shift: 3n,  bits: 3n, max: 6n }, // 0..6 (Unknown..Runtime_Failure)
  { name: 'execution_mode', shift: 6n,  bits: 2n, max: 3n }, // 0..3 (Unknown..Parallel_Batch)
  { name: 'phase',          shift: 8n,  bits: 3n, max: 7n }, // 0..7 (Unknown..Control_Guard)
  { name: 'coverage',       shift: 11n, bits: 3n, max: 4n }, // 0..4 (Unknown..Unsupported_Producer)
  { name: 'mechanism',      shift: 14n, bits: 3n, max: 6n }, // 0..6 (Unknown..Python_Import_Error)
  { name: 'destination',    shift: 17n, bits: 2n, max: 3n }, // 0..3 (Unknown..External_Path)
];

const FACT_TOTAL_BITS = 19n;
const FACT_FULL_MASK = (1n << FACT_TOTAL_BITS) - 1n; // 0x7FFFFn
const TOOL_CALL_FACT_VER = 1n;

// Exact enum values from src/core/tool_calls.odin:112-121
const PROV = { Unknown: 0n, Trusted_Tool_Event: 1n, Transcript_Inferred: 2n, Guard_Event: 3n, Validator_Event: 4n };
const OUTC = { Unknown: 0n, Success: 1n, Dev_Failure: 2n, User_Cancel: 3n, Policy_Denial: 4n, Validation_Refusal: 5n, Runtime_Failure: 6n };
const MODE = { Unknown: 0n, Foreground: 1n, Background: 2n, Parallel_Batch: 3n };
const PHASE = { Unknown: 0n, Setup_Worktree: 1n, Build: 2n, Test: 3n, Search_Read: 4n, Edit_Write: 5n, Wait_Watch: 6n, Control_Guard: 7n };
const COV = { Unknown: 0n, Complete: 1n, Partial_Timing: 2n, Missing_Result: 3n, Unsupported_Producer: 4n };
const MECH = {
  Unknown: 0n, Batch_Write_Read: 1n, Explicit_Watch_Wait: 2n, Repeated_Foreground_Poll: 3n,
  Pre_Dispatch_Refusal: 4n, Missing_Runtime_Prerequisite: 5n, Python_Import_Error: 6n,
};
const DEST = { Unknown: 0n, Repo_Write_Protected: 1n, Scratch_Denied: 2n, External_Path: 3n };

export async function runBitPackingAndFactsProofs() {
  const t0 = performance.now();
  const { Context } = await init();
  const z3 = new Context('bit_packing_facts');
  const { Solver, BitVec, Bool, Int, And, Or, Not, If, Implies } = z3;

  let proofs = 0;
  let witnesses = 0;
  let mutants = 0;

  function makeSolver() {
    const s = new Solver();
    s.set('timeout', QUERY_TIMEOUT_MS);
    return s;
  }

  async function expectUnsat(name, assertions) {
    const s = makeSolver();
    for (const a of assertions) s.add(a);
    const res = await s.check();
    if (res !== 'unsat') {
      const model = res === 'sat' ? `\nCounterexample:\n${s.model().toString()}` : '';
      throw new Error(`PROOF FAILED [${name}]: expected unsat, got ${res}${model}`);
    }
    proofs += 1;
  }

  async function expectSat(name, assertions, kind = 'witness') {
    const s = makeSolver();
    for (const a of assertions) s.add(a);
    const res = await s.check();
    if (res !== 'sat') {
      throw new Error(`${kind.toUpperCase()} FAILED [${name}]: expected sat, got ${res}`);
    }
    if (kind === 'mutant') mutants += 1;
    else witnesses += 1;
    return s.model();
  }

  const bv64 = (n) => BitVec.val(n, 64);

  // =========================================================================
  // 1. 64-bit Machine ID Packing (src/core/machine_mirror.odin:49-50, 124-132)
  // =========================================================================
  function idPack(m, id, opts = {}) {
    const shift = bv64(opts.shift ?? MACHINE_ID_SHIFT);
    const mask = bv64(MACHINE_ID_MASK);
    const maxNo = bv64(opts.maxNo ?? MACHINE_NO_MAX);
    const localCase = m.eq(bv64(0));
    const remoteOk = And(
      m.ule(maxNo),
      Not(id.eq(bv64(0))),
      opts.dropRemoteIdMaskCheck ? Bool.val(true) : id.ule(mask),
    );
    const ok = If(localCase, Bool.val(true), remoteOk);
    const packed = If(localCase, id, If(remoteOk, m.shl(shift).or(id), bv64(0)));
    return { packed, ok };
  }

  function idMachine(p, shift = MACHINE_ID_SHIFT) {
    return p.lshr(bv64(shift));
  }

  function idLocal(p) {
    return p.and(bv64(MACHINE_ID_MASK));
  }

  {
    const m = BitVec.const('m', 64);
    const id = BitVec.const('id', 64);
    const m2 = BitVec.const('m2', 64);
    const id2 = BitVec.const('id2', 64);

    // Valid local/remote domain: machine <= 8191, local id < 2^40 (and remote id != 0)
    const validPair = (mm, ii) => And(
      mm.ule(bv64(MACHINE_NO_MAX)),
      ii.ule(bv64(MACHINE_ID_MASK)),
      Implies(Not(mm.eq(bv64(0))), Not(ii.eq(bv64(0)))),
    );

    const p1 = idPack(m, id);
    const p2 = idPack(m2, id2);

    // 1a. Exact round-trip across entire 64-bit domain: id_machine(pack(m,id)) == m && id_local(pack(m,id)) == id
    await expectUnsat('id_pack.roundtrip_exact', [
      validPair(m, id),
      Or(
        Not(p1.ok),
        Not(idMachine(p1.packed).eq(m)),
        Not(idLocal(p1.packed).eq(id)),
      ),
    ]);

    // 1b. Bijectivity (injectivity): equal packed IDs imply identical (machine, local_id)
    await expectUnsat('id_pack.injective', [
      validPair(m, id),
      validPair(m2, id2),
      p1.packed.eq(p2.packed),
      Or(Not(m.eq(m2)), Not(id.eq(id2))),
    ]);

    // 1c. Zero collision between local (machine == 0) and remote (machine != 0) IDs
    await expectUnsat('id_pack.zero_local_remote_collision', [
      validPair(m, id),
      validPair(m2, id2),
      m.eq(bv64(0)),
      Not(m2.eq(bv64(0))),
      p1.packed.eq(p2.packed),
    ]);

    // 1d. JS / TypeScript exact safe-integer ceiling: every valid packed ID < 2^53
    await expectUnsat('id_pack.below_2_pow_53', [
      validPair(m, id),
      p1.packed.uge(bv64(JS_SAFE_INT_LIMIT)),
    ]);

    // 1e. Out-of-range remote machine or id is always refused (ok == false)
    await expectUnsat('id_pack.refuses_out_of_range_remote', [
      Not(m.eq(bv64(0))),
      Or(m.ugt(bv64(MACHINE_NO_MAX)), id.eq(bv64(0)), id.ugt(bv64(MACHINE_ID_MASK))),
      p1.ok,
    ]);

    // Positive witness: maximum valid remote ID packs to 2^53 - 1
    await expectSat('id_pack.max_remote_witness', [
      m.eq(bv64(MACHINE_NO_MAX)),
      id.eq(bv64(MACHINE_ID_MASK)),
      p1.ok,
      p1.packed.eq(bv64(JS_SAFE_INT_LIMIT - 1n)),
    ]);

    // Negative-control mutants:
    // Mutant 1: shift by 39 instead of 40 breaks round-trip!
    const badShift = idPack(m, id, { shift: 39n });
    await expectSat('mutant.id_pack_wrong_shift_39_breaks_roundtrip', [
      validPair(m, id),
      Not(m.eq(bv64(0))),
      badShift.ok,
      Or(Not(idMachine(badShift.packed).eq(m)), Not(idLocal(badShift.packed).eq(id))),
    ], 'mutant');

    // Mutant 2: bumping MACHINE_NO_MAX to 8192 breaches 2^53 TypeScript safe integer limit!
    const badMaxNo = idPack(m, id, { maxNo: 8192n });
    await expectSat('mutant.id_pack_machine_8192_breaches_2_pow_53', [
      m.ule(bv64(8192n)),
      Not(m.eq(bv64(0))),
      Not(id.eq(bv64(0))),
      id.ule(bv64(MACHINE_ID_MASK)),
      badMaxNo.ok,
      badMaxNo.packed.uge(bv64(JS_SAFE_INT_LIMIT)),
    ], 'mutant');

    // Mutant 3: dropping id <= MACHINE_ID_MASK check lets remote id corrupt machine bits!
    const badRemoteId = idPack(m, id, { dropRemoteIdMaskCheck: true });
    await expectSat('mutant.id_pack_drop_id_mask_corrupts_machine', [
      m.ule(bv64(MACHINE_NO_MAX)),
      Not(m.eq(bv64(0))),
      Not(id.eq(bv64(0))),
      badRemoteId.ok,
      Not(idMachine(badRemoteId.packed).eq(m)),
    ], 'mutant');
  }

  // =========================================================================
  // 2. 19-bit Tool-Call Fact Bits & Challenger Classification
  //    (src/core/tool_calls.odin:111-181, src/core/loop_challenger.odin:32-46)
  // =========================================================================

  // 2a. Pairwise mask disjointness & 19-bit completeness
  {
    const masks = FACT_FIELDS.map((f) => ((1n << f.bits) - 1n) << f.shift);
    const probe = BitVec.const('mask_probe', 64);

    // Every pair of field masks has zero overlap
    const anyOverlap = [];
    for (let i = 0; i < masks.length; i += 1) {
      for (let j = i + 1; j < masks.length; j += 1) {
        anyOverlap.push(Not(bv64(masks[i]).and(bv64(masks[j])).eq(bv64(0))));
      }
    }
    await expectUnsat('fact_bits.masks_pairwise_disjoint', [Or(...anyOverlap)]);

    // Union of all 7 shifted masks equals exact 19-bit mask (0x7FFFF), zero gap, zero bit >= 19
    let unionMask = bv64(0);
    for (const m of masks) unionMask = unionMask.or(bv64(m));
    await expectUnsat('fact_bits.masks_complete_19bit', [
      Not(unionMask.eq(bv64(FACT_FULL_MASK))),
    ]);

    // No bit outside [0..18] is touched by any field mask
    await expectUnsat('fact_bits.no_bits_above_18', [
      Not(unionMask.and(bv64(~FACT_FULL_MASK & ((1n << 64n) - 1n))).eq(bv64(0))),
      probe.eq(unionMask),
    ]);

    // Negative control: shifting phase by 7 instead of 8 creates a bit overlap with execution_mode!
    const badPhaseMask = ((1n << 3n) - 1n) << 7n;
    const execModeMask = ((1n << 2n) - 1n) << 6n;
    await expectSat('mutant.fact_bits_phase_shift_7_overlaps_mode', [
      Not(bv64(badPhaseMask).and(bv64(execModeMask)).eq(bv64(0))),
    ], 'mutant');
  }

  // Exact Z3 encoding of tool_call_facts_check (src/core/tool_calls.odin:134-159)
  function makeFactVars(prefix) {
    return {
      prov: BitVec.const(`${prefix}_prov`, 64),
      outc: BitVec.const(`${prefix}_outc`, 64),
      mode: BitVec.const(`${prefix}_mode`, 64),
      phase: BitVec.const(`${prefix}_phase`, 64),
      cov: BitVec.const(`${prefix}_cov`, 64),
      mech: BitVec.const(`${prefix}_mech`, 64),
      dest: BitVec.const(`${prefix}_dest`, 64),
    };
  }

  function factsCheck(f) {
    const inRange = And(
      f.prov.ule(bv64(4n)),
      f.outc.ule(bv64(6n)),
      f.mode.ule(bv64(3n)),
      f.phase.ule(bv64(7n)),
      f.cov.ule(bv64(4n)),
      f.mech.ule(bv64(6n)),
      f.dest.ule(bv64(3n)),
    );
    const noMissingSuccess = Not(And(f.cov.eq(bv64(COV.Missing_Result)), f.outc.eq(bv64(OUTC.Success))));
    const untrustedProv = Or(f.prov.eq(bv64(PROV.Unknown)), f.prov.eq(bv64(PROV.Transcript_Inferred)));
    const untrustedRule = And(
      f.outc.eq(bv64(OUTC.Unknown)),
      f.mech.eq(bv64(MECH.Unknown)),
      f.dest.eq(bv64(DEST.Unknown)),
    );
    const trustedRules = And(
      Not(f.cov.eq(bv64(COV.Unsupported_Producer))),
      f.outc.eq(bv64(OUTC.Policy_Denial)).eq(f.prov.eq(bv64(PROV.Guard_Event))),
      f.outc.eq(bv64(OUTC.Validation_Refusal)).eq(f.prov.eq(bv64(PROV.Validator_Event))),
      Implies(Not(f.dest.eq(bv64(DEST.Unknown))), f.outc.eq(bv64(OUTC.Policy_Denial))),
      Implies(f.mech.eq(bv64(MECH.Batch_Write_Read)), And(f.mode.eq(bv64(MODE.Parallel_Batch)), f.phase.eq(bv64(PHASE.Search_Read)))),
      Implies(f.mech.eq(bv64(MECH.Explicit_Watch_Wait)), f.phase.eq(bv64(PHASE.Wait_Watch))),
      Implies(f.mech.eq(bv64(MECH.Repeated_Foreground_Poll)), And(f.mode.eq(bv64(MODE.Foreground)), f.phase.eq(bv64(PHASE.Wait_Watch)))),
      Implies(f.mech.eq(bv64(MECH.Pre_Dispatch_Refusal)), f.outc.eq(bv64(OUTC.Validation_Refusal))),
      Implies(
        Or(f.mech.eq(bv64(MECH.Missing_Runtime_Prerequisite)), f.mech.eq(bv64(MECH.Python_Import_Error))),
        f.outc.eq(bv64(OUTC.Runtime_Failure)),
      ),
    );
    return And(inRange, noMissingSuccess, If(untrustedProv, untrustedRule, trustedRules));
  }

  function factsPack(f, opts = {}) {
    const phaseShift = bv64(opts.phaseShift ?? 8n);
    return f.prov
      .or(f.outc.shl(bv64(3n)))
      .or(f.mode.shl(bv64(6n)))
      .or(f.phase.shl(phaseShift))
      .or(f.cov.shl(bv64(11n)))
      .or(f.mech.shl(bv64(14n)))
      .or(f.dest.shl(bv64(17n)));
  }

  function factsUnpackFields(bits) {
    return {
      prov:  bits.and(bv64(7n)),
      outc:  bits.lshr(bv64(3n)).and(bv64(7n)),
      mode:  bits.lshr(bv64(6n)).and(bv64(3n)),
      phase: bits.lshr(bv64(8n)).and(bv64(7n)),
      cov:   bits.lshr(bv64(11n)).and(bv64(7n)),
      mech:  bits.lshr(bv64(14n)).and(bv64(7n)),
      dest:  bits.lshr(bv64(17n)).and(bv64(3n)),
    };
  }

  function factsEqual(a, b) {
    return And(
      a.prov.eq(b.prov),
      a.outc.eq(b.outc),
      a.mode.eq(b.mode),
      a.phase.eq(b.phase),
      a.cov.eq(b.cov),
      a.mech.eq(b.mech),
      a.dest.eq(b.dest),
    );
  }

  function factsUnpackEnvelopeOk(ver, bits, opts = {}) {
    const zeroVerOk = opts.dropZeroVerBitsCheck ? Bool.val(true) : bits.eq(bv64(0n));
    const v1RangeOk = And(bits.sge(bv64(0n)), bits.slt(bv64(1n << FACT_TOTAL_BITS)));
    const f = factsUnpackFields(bits);
    return If(
      ver.eq(bv64(0n)),
      zeroVerOk,
      And(ver.eq(bv64(TOOL_CALL_FACT_VER)), v1RangeOk, factsCheck(f)),
    );
  }

  // Exact encoding of challenger_class (src/core/loop_challenger.odin:32-46)
  // Returns class enum Int:
  //   0 = "" (Unknown)
  //   1 = "clean" (Counterexample)
  //   2 = "policy_denial" (Support)
  //   3 = "validation_refusal" (Support)
  //   4 = "runtime_failure" (Support)
  //   5 = "batch_write_read" (Support)
  //   6 = "repeated_foreground_poll" (Support)
  function challengerClassId(f, opts = {}) {
    const trustedProv = Or(
      f.prov.eq(bv64(PROV.Trusted_Tool_Event)),
      f.prov.eq(bv64(PROV.Guard_Event)),
      f.prov.eq(bv64(PROV.Validator_Event)),
    );
    const provGate = opts.dropProvGate ? Bool.val(true) : trustedProv;
    const missingGate = opts.dropMissingResultGate ? Bool.val(true) : Not(f.cov.eq(bv64(COV.Missing_Result)));

    const body =
      If(Or(f.outc.eq(bv64(OUTC.User_Cancel)), f.outc.eq(bv64(OUTC.Dev_Failure))), Int.val(0),
      If(f.outc.eq(bv64(OUTC.Policy_Denial)), Int.val(2),
      If(f.outc.eq(bv64(OUTC.Validation_Refusal)), Int.val(3),
      If(f.outc.eq(bv64(OUTC.Runtime_Failure)), Int.val(4),
      If(f.mech.eq(bv64(MECH.Batch_Write_Read)), Int.val(5),
      If(f.mech.eq(bv64(MECH.Repeated_Foreground_Poll)), Int.val(6),
      If(f.outc.eq(bv64(OUTC.Success)), Int.val(1), Int.val(0))))))));

    return If(And(provGate, missingGate), body, Int.val(0));
  }

  // 2b. Pack/Unpack bijectivity & envelope safety across all 19-bit and 64-bit values
  {
    const f = makeFactVars('f');
    const packed = factsPack(f);
    const unpacked = factsUnpackFields(packed);

    // Every valid Tool_Call_Facts packs into [0, 2^19) and unpacks identically
    await expectUnsat('fact_bits.pack_unpack_roundtrip', [
      factsCheck(f),
      Or(
        packed.slt(bv64(0n)),
        packed.sge(bv64(1n << FACT_TOTAL_BITS)),
        Not(factsUnpackEnvelopeOk(bv64(TOOL_CALL_FACT_VER), packed)),
        Not(factsEqual(f, unpacked)),
      ),
    ]);

    // Conversely, every accepted v1 bitvector repacks to the exact same bits
    const rawBits = BitVec.const('raw_bits', 64);
    const rawVer = BitVec.const('raw_ver', 64);
    const u = factsUnpackFields(rawBits);
    await expectUnsat('fact_bits.unpack_pack_canonical', [
      rawVer.eq(bv64(TOOL_CALL_FACT_VER)),
      factsUnpackEnvelopeOk(rawVer, rawBits),
      Not(factsPack(u).eq(rawBits)),
    ]);

    // Envelope safety: ver==0 requires bits==0; unsupported ver or bits out of [0, 2^19) always rejected
    await expectUnsat('fact_bits.envelope_rejects_bad_ver_or_range', [
      factsUnpackEnvelopeOk(rawVer, rawBits),
      Or(
        And(rawVer.eq(bv64(0n)), Not(rawBits.eq(bv64(0n)))),
        And(Not(rawVer.eq(bv64(0n))), Not(rawVer.eq(bv64(TOOL_CALL_FACT_VER)))),
        rawBits.slt(bv64(0n)),
        rawBits.sge(bv64(1n << FACT_TOTAL_BITS)),
      ),
    ]);

    // 2c. Challenger Support / Counterexample / Unknown mutual exclusivity & completeness
    const cls = challengerClassId(f);
    const isUnknown = cls.eq(Int.val(0));
    const isCounterexample = cls.eq(Int.val(1));
    const isSupport = And(cls.ge(Int.val(2)), cls.le(Int.val(6)));

    // Jointly exhaustive and pairwise mutually exclusive for all checked facts
    await expectUnsat('challenger.three_way_partition_exact', [
      factsCheck(f),
      Or(
        Not(Or(isUnknown, isCounterexample, isSupport)),
        And(isUnknown, isCounterexample),
        And(isUnknown, isSupport),
        And(isCounterexample, isSupport),
      ),
    ]);

    // Untrusted provenance, Missing_Result, Unsupported_Producer, User_Cancel, Dev_Failure
    // MUST ALWAYS classify as Unknown (never Support or Counterexample)
    await expectUnsat('challenger.untrusted_and_excluded_always_unknown', [
      factsCheck(f),
      Or(
        f.prov.eq(bv64(PROV.Unknown)),
        f.prov.eq(bv64(PROV.Transcript_Inferred)),
        f.cov.eq(bv64(COV.Missing_Result)),
        f.cov.eq(bv64(COV.Unsupported_Producer)),
        f.outc.eq(bv64(OUTC.User_Cancel)),
        f.outc.eq(bv64(OUTC.Dev_Failure)),
      ),
      Not(isUnknown),
    ]);

    // Counterexample ("clean") requires trusted provenance, non-missing coverage, Success outcome,
    // and neither Batch_Write_Read nor Repeated_Foreground_Poll friction mechanism.
    await expectUnsat('challenger.clean_requires_non_friction_trusted_success', [
      factsCheck(f),
      isCounterexample,
      Or(
        Not(f.outc.eq(bv64(OUTC.Success))),
        f.mech.eq(bv64(MECH.Batch_Write_Read)),
        f.mech.eq(bv64(MECH.Repeated_Foreground_Poll)),
        f.cov.eq(bv64(COV.Missing_Result)),
      ),
    ]);

    // Positive witnesses: Support, Counterexample, and Unknown are all reachable on valid facts!
    await expectSat('challenger.support_reachable', [factsCheck(f), isSupport]);
    await expectSat('challenger.counterexample_reachable', [factsCheck(f), isCounterexample]);
    await expectSat('challenger.unknown_reachable', [factsCheck(f), isUnknown]);

    // Negative-control mutants:
    // Mutant 1: packing phase at shift 7 instead of 8 corrupts round-trip on valid facts!
    const badPacked = factsPack(f, { phaseShift: 7n });
    await expectSat('mutant.fact_bits_bad_phase_shift_breaks_roundtrip', [
      factsCheck(f),
      Not(factsEqual(f, factsUnpackFields(badPacked))),
    ], 'mutant');

    // Mutant 2: dropping bits==0 check for fact_ver==0 accepts non-zero historical bits!
    await expectSat('mutant.fact_bits_drop_ver0_zero_check', [
      rawVer.eq(bv64(0n)),
      Not(rawBits.eq(bv64(0n))),
      factsUnpackEnvelopeOk(rawVer, rawBits, { dropZeroVerBitsCheck: true }),
    ], 'mutant');

    // Mutant 3: dropping Missing_Result gate in challenger_class lets Missing_Result classify as Support!
    const clsNoMissing = challengerClassId(f, { dropMissingResultGate: true });
    await expectSat('mutant.challenger_drop_missing_result_gate', [
      factsCheck(f),
      f.cov.eq(bv64(COV.Missing_Result)),
      Not(clsNoMissing.eq(Int.val(0))),
    ], 'mutant');
  }

  const elapsedMs = Math.round(performance.now() - t0);
  return { name: 'bit_packing_and_facts', proofs, witnesses, mutants, elapsedMs };
}

if (import.meta.url === `file://${process.argv[1]}`) {
  runBitPackingAndFactsProofs()
    .then((r) => {
      console.log(
        `[smt] ${r.name}: ${r.proofs} unsat proofs, ${r.witnesses} sat witnesses, ${r.mutants} mutant counterexamples (${r.elapsedMs}ms)`,
      );
      process.exit(0);
    })
    .catch((err) => {
      console.error(err);
      process.exit(1);
    });
}
