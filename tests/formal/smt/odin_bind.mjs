/**
 * Direct Odin Source-Binding Extractor for Deckhand Z3 SMT Proofs.
 *
 * Reads the real production Odin files under `src/core/` and extracts/verifies:
 *   - Constants (`MACHINE_NO_MAX`, `MACHINE_ID_SHIFT`, `MACHINE_ID_MASK`,
 *     `TOOL_CALL_FACT_VER`, `LOOP_MERGE_LINES_MAX`, `LOOP_MERGE_PROBE_TTL`,
 *     `POLICY_CHECK_MIN_SESSIONS`)
 *   - Enum definitions & exact discriminants (`Caller_Kind`, `Command_Who`,
 *     `Safety_Dial`, and all 7 `Tool_Fact_*` enums)
 *   - Exact bit-packing shifts, masks, and total bit width (`tool_call_facts_pack`
 *     vs `tool_call_facts_unpack` agreement)
 *   - Exact `WEB_USER_HERE_OK` and `WEB_REFUSED` command lists (cross-checked
 *     against `COMMAND_SPECS` in `src/core/command_table.odin`)
 *   - Exact production guard expressions in `machine_mirror.odin`, `tool_calls.odin`,
 *     `loop_challenger.odin`, `loop_phone_merge.odin`, `commands.odin`,
 *     `memory_index.odin`, `safety_dial.odin`, `scope.odin`, and `policy_check.odin`
 *
 * Every Z3 formula consumes the extracted values directly so any production
 * constant, bit-shift, allowlist, or guard drift fails CI immediately.
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const THIS_DIR = path.dirname(fileURLToPath(import.meta.url));
export const REPO_ROOT = path.resolve(THIS_DIR, '..', '..', '..');

function readSource(relPath, overrides = {}) {
  if (Object.prototype.hasOwnProperty.call(overrides, relPath)) {
    return overrides[relPath];
  }
  const full = path.join(REPO_ROOT, relPath);
  if (!fs.existsSync(full)) {
    throw new Error(`Odin source binding failed: missing production file ${relPath}`);
  }
  return fs.readFileSync(full, 'utf8');
}

function stripLineComments(text) {
  return text.replace(/\/\/[^\n]*/g, '');
}

function normalizeWs(s) {
  return s.replace(/\s+/g, ' ').trim();
}

function requireSnippets(relPath, source, snippets) {
  const norm = normalizeWs(stripLineComments(source));
  for (const snippet of snippets) {
    const target = normalizeWs(snippet);
    if (!norm.includes(target)) {
      throw new Error(
        `Odin source binding drift in ${relPath}: required production guard/expression not found:\n  ${snippet}`,
      );
    }
  }
}

function extractConstExpr(relPath, source, constName) {
  const re = new RegExp(`^\\s*${constName}\\s*::\\s*([^\\n]+)`, 'm');
  const m = source.match(re);
  if (!m) {
    throw new Error(`Odin source binding drift in ${relPath}: constant ${constName} not found`);
  }
  return stripLineComments(m[1]).trim();
}

function parseSimpleIntExpr(relPath, constName, expr) {
  let clean = expr.trim();
  const castMatch = clean.match(/^(?:i64|u64|int|u32|u8)\((.+)\)$/);
  if (castMatch) clean = castMatch[1].trim();
  if (/^\d+$/.test(clean)) return BigInt(clean);
  const mulMatch = clean.match(/^(\d+)\s*\*\s*(\d+)$/);
  if (mulMatch) return BigInt(mulMatch[1]) * BigInt(mulMatch[2]);
  throw new Error(
    `Odin source binding drift in ${relPath}: cannot parse integer constant ${constName} = "${expr}"`,
  );
}

function extractEnum(relPath, source, enumName) {
  const re = new RegExp(`${enumName}\\s*::\\s*enum(?:\\s+\\w+)?\\s*\\{([\\s\\S]*?)\\}`, 'm');
  const m = source.match(re);
  if (!m) {
    throw new Error(`Odin source binding drift in ${relPath}: enum ${enumName} not found`);
  }
  const body = stripLineComments(m[1]);
  const names = body
    .split(',')
    .map((x) => x.trim())
    .filter((x) => x.length > 0);
  if (names.length === 0) {
    throw new Error(`Odin source binding drift in ${relPath}: enum ${enumName} is empty`);
  }
  const map = {};
  for (let i = 0; i < names.length; i += 1) {
    if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(names[i])) {
      throw new Error(
        `Odin source binding drift in ${relPath}: unsupported enum variant "${names[i]}" in ${enumName}`,
      );
    }
    map[names[i]] = i;
  }
  return { names, map, max: names.length - 1 };
}

function extractStringArray(relPath, source, arrayName) {
  const re = new RegExp(`${arrayName}\\s*:=\\s*\\[\\?\\]string\\s*\\{([\\s\\S]*?)\\}`, 'm');
  const m = source.match(re);
  if (!m) {
    throw new Error(`Odin source binding drift in ${relPath}: string array ${arrayName} not found`);
  }
  const body = stripLineComments(m[1]);
  const items = [];
  for (const match of body.matchAll(/"([^"]+)"/g)) {
    items.push(match[1]);
  }
  if (items.length === 0) {
    throw new Error(`Odin source binding drift in ${relPath}: string array ${arrayName} is empty`);
  }
  return items;
}

function extractProcBody(relPath, source, procName) {
  const startRe = new RegExp(`^\\s*${procName}\\s*::\\s*proc\\b`, 'm');
  const m = source.match(startRe);
  if (!m) {
    throw new Error(`Odin source binding drift in ${relPath}: proc ${procName} not found`);
  }
  const braceStart = source.indexOf('{', m.index);
  if (braceStart < 0) {
    throw new Error(`Odin source binding drift in ${relPath}: proc ${procName} missing body`);
  }
  let depth = 0;
  for (let i = braceStart; i < source.length; i += 1) {
    const ch = source[i];
    if (ch === '{') depth += 1;
    else if (ch === '}') {
      depth -= 1;
      if (depth === 0) return source.slice(braceStart, i + 1);
    }
  }
  throw new Error(`Odin source binding drift in ${relPath}: proc ${procName} unterminated body`);
}

function maskToBitWidth(mask) {
  if (mask <= 0n || ((mask + 1n) & mask) !== 0n) {
    throw new Error(`Odin source binding error: non-contiguous bitmask ${mask}`);
  }
  let bits = 0n;
  let v = mask;
  while (v > 0n) {
    bits += 1n;
    v >>= 1n;
  }
  return bits;
}

function extractCommandWhoMap(commandTableSrc) {
  const map = new Map();
  const re = /\{type\s*=\s*"([^"]+)"[\s\S]*?who\s*=\s*\.([A-Za-z_][A-Za-z0-9_]*)/g;
  for (const m of commandTableSrc.matchAll(re)) {
    map.set(m[1], m[2]);
  }
  return map;
}

/**
 * Extract & verify all Odin production bindings for `bit_packing_and_facts.mjs`.
 */
export function extractBitPackingBindings(overrides = {}) {
  const machinesPath = 'src/core/machines.odin';
  const mirrorPath = 'src/core/machine_mirror.odin';
  const toolCallsPath = 'src/core/tool_calls.odin';
  const challengerPath = 'src/core/loop_challenger.odin';

  const machinesSrc = readSource(machinesPath, overrides);
  const mirrorSrc = readSource(mirrorPath, overrides);
  const toolCallsSrc = readSource(toolCallsPath, overrides);
  const challengerSrc = readSource(challengerPath, overrides);

  const machineNoMax = parseSimpleIntExpr(
    machinesPath,
    'MACHINE_NO_MAX',
    extractConstExpr(machinesPath, machinesSrc, 'MACHINE_NO_MAX'),
  );
  const machineIdShift = parseSimpleIntExpr(
    mirrorPath,
    'MACHINE_ID_SHIFT',
    extractConstExpr(mirrorPath, mirrorSrc, 'MACHINE_ID_SHIFT'),
  );
  const maskExpr = extractConstExpr(mirrorPath, mirrorSrc, 'MACHINE_ID_MASK');
  if (normalizeWs(maskExpr) !== '(u64(1) << MACHINE_ID_SHIFT) - 1') {
    throw new Error(
      `Odin source binding drift in ${mirrorPath}: unexpected MACHINE_ID_MASK formula "${maskExpr}"`,
    );
  }
  const machineIdMask = (1n << machineIdShift) - 1n;

  requireSnippets(mirrorPath, mirrorSrc, [
    'if machine == 0 do return id, true',
    'if machine > MACHINE_NO_MAX || id == 0 || id > MACHINE_ID_MASK do return 0, false',
    'return machine << MACHINE_ID_SHIFT | id, true',
    'id_machine :: proc(id: u64) -> u64 {return id >> MACHINE_ID_SHIFT}',
    'id_local :: proc(id: u64) -> u64 {return id & MACHINE_ID_MASK}',
  ]);

  // Tool_Call_Facts version, enums, pack shifts, unpack shifts & masks
  const toolCallFactVer = parseSimpleIntExpr(
    toolCallsPath,
    'TOOL_CALL_FACT_VER',
    extractConstExpr(toolCallsPath, toolCallsSrc, 'TOOL_CALL_FACT_VER'),
  );

  const enumDefs = [
    { field: 'provenance',     enumName: 'Tool_Fact_Provenance' },
    { field: 'outcome',        enumName: 'Tool_Fact_Outcome' },
    { field: 'execution_mode', enumName: 'Tool_Fact_Mode' },
    { field: 'phase',          enumName: 'Tool_Fact_Phase' },
    { field: 'coverage',       enumName: 'Tool_Fact_Coverage' },
    { field: 'mechanism',      enumName: 'Tool_Fact_Mechanism' },
    { field: 'destination',    enumName: 'Tool_Fact_Destination' },
  ];

  const enums = {};
  for (const def of enumDefs) {
    const parsed = extractEnum(toolCallsPath, toolCallsSrc, def.enumName);
    const bigMap = {};
    for (const [k, v] of Object.entries(parsed.map)) bigMap[k] = BigInt(v);
    enums[def.field] = { ...parsed, bigMap };
  }

  const packBody = stripLineComments(extractProcBody(toolCallsPath, toolCallsSrc, 'tool_call_facts_pack'));
  const unpackBody = stripLineComments(extractProcBody(toolCallsPath, toolCallsSrc, 'tool_call_facts_unpack'));

  const totalBitsMatch = unpackBody.match(/bits\s*<\s*0\s*\|\|\s*bits\s*>=\s*1\s*<<\s*(\d+)/);
  if (!totalBitsMatch) {
    throw new Error(
      `Odin source binding drift in ${toolCallsPath}: missing bits range check \`bits < 0 || bits >= 1 << N\` in tool_call_facts_unpack`,
    );
  }
  const factTotalBits = BigInt(totalBitsMatch[1]);

  requireSnippets(toolCallsPath, unpackBody, [
    'if ver == 0 do return {}, bits == 0',
    'if ver != TOOL_CALL_FACT_VER || bits < 0 || bits >= 1 << ' + factTotalBits.toString(),
    'if !tool_call_facts_check(f) do return {}, false',
  ]);

  const factFields = [];
  for (const def of enumDefs) {
    // Parse pack shift: `i64(f.<field>) << S` or unshifted `i64(f.<field>)`
    const packRe = new RegExp(`i64\\(f\\.${def.field}\\)(?:\\s*<<\\s*(\\d+))?`);
    const pm = packBody.match(packRe);
    if (!pm) {
      throw new Error(
        `Odin source binding drift in ${toolCallsPath}: field f.${def.field} missing from tool_call_facts_pack`,
      );
    }
    const packShift = pm[1] !== undefined ? BigInt(pm[1]) : 0n;

    // Parse unpack shift & mask: `<field> = <Enum>((bits >> S) & M)` or `<field> = <Enum>(bits & M)`
    const unpackRe = new RegExp(
      `${def.field}\\s*=\\s*${def.enumName}\\(\\s*(?:\\(bits\\s*>>\\s*(\\d+)\\)|bits)\\s*&\\s*(\\d+)\\s*\\)`,
    );
    const um = unpackBody.match(unpackRe);
    if (!um) {
      throw new Error(
        `Odin source binding drift in ${toolCallsPath}: field ${def.field} missing or malformed in tool_call_facts_unpack`,
      );
    }
    const unpackShift = um[1] !== undefined ? BigInt(um[1]) : 0n;
    const unpackMask = BigInt(um[2]);

    if (packShift !== unpackShift) {
      throw new Error(
        `Odin source binding drift in ${toolCallsPath}: ${def.field} pack shift (${packShift}) != unpack shift (${unpackShift})`,
      );
    }
    const bits = maskToBitWidth(unpackMask);
    factFields.push({
      name: def.field,
      shift: packShift,
      mask: unpackMask,
      bits,
      max: BigInt(enums[def.field].max),
    });
  }

  // Verify tool_call_facts_check core guards
  requireSnippets(toolCallsPath, toolCallsSrc, [
    'if f.coverage == .Missing_Result && f.outcome == .Success do return false',
    'if f.provenance == .Unknown || f.provenance == .Transcript_Inferred {',
    'return f.outcome == .Unknown && f.mechanism == .Unknown && f.destination == .Unknown',
    'if f.coverage == .Unsupported_Producer do return false',
    '(f.outcome == .Policy_Denial) != (f.provenance == .Guard_Event)',
    '(f.outcome == .Validation_Refusal) != (f.provenance == .Validator_Event)',
    '(f.destination != .Unknown && f.outcome != .Policy_Denial)',
    'case .Batch_Write_Read: return f.execution_mode == .Parallel_Batch && f.phase == .Search_Read',
    'case .Explicit_Watch_Wait: return f.phase == .Wait_Watch',
    'case .Repeated_Foreground_Poll: return f.execution_mode == .Foreground && f.phase == .Wait_Watch',
    'case .Pre_Dispatch_Refusal: return f.outcome == .Validation_Refusal',
    'case .Missing_Runtime_Prerequisite, .Python_Import_Error: return f.outcome == .Runtime_Failure',
  ]);

  // Verify challenger_class core guards
  requireSnippets(challengerPath, challengerSrc, [
    'if f.provenance != .Trusted_Tool_Event && f.provenance != .Guard_Event && f.provenance != .Validator_Event do return ""',
    'if f.coverage == .Missing_Result do return ""',
    'case .User_Cancel, .Dev_Failure: return ""',
    'case .Policy_Denial: return "policy_denial"',
    'case .Validation_Refusal: return "validation_refusal"',
    'case .Runtime_Failure: return "runtime_failure"',
    'case .Batch_Write_Read: return "batch_write_read"',
    'case .Repeated_Foreground_Poll: return "repeated_foreground_poll"',
    'return f.outcome == .Success ? "clean" : ""',
  ]);

  return {
    machineNoMax,
    machineIdShift,
    machineIdMask,
    toolCallFactVer,
    factTotalBits,
    factFullMask: (1n << factTotalBits) - 1n,
    factFields,
    enums,
  };
}

/**
 * Extract & verify all Odin production bindings for `authority_and_merge_gate.mjs`.
 */
export function extractAuthorityAndMergeBindings(overrides = {}) {
  const commandsPath = 'src/core/commands.odin';
  const cmdTablePath = 'src/core/command_table.odin';
  const memIndexPath = 'src/core/memory_index.odin';
  const mergePath = 'src/core/loop_phone_merge.odin';
  const findingsPath = 'src/core/loop_findings.odin';
  const policyPath = 'src/core/policy_check.odin';
  const dialPath = 'src/core/safety_dial.odin';
  const scopePath = 'src/core/scope.odin';

  const commandsSrc = readSource(commandsPath, overrides);
  const cmdTableSrc = readSource(cmdTablePath, overrides);
  const memIndexSrc = readSource(memIndexPath, overrides);
  const mergeSrc = readSource(mergePath, overrides);
  const findingsSrc = readSource(findingsPath, overrides);
  const policySrc = readSource(policyPath, overrides);
  const dialSrc = readSource(dialPath, overrides);
  const scopeSrc = readSource(scopePath, overrides);

  const callerKind = extractEnum(commandsPath, commandsSrc, 'Caller_Kind');
  const commandWho = extractEnum(cmdTablePath, cmdTableSrc, 'Command_Who');
  const safetyDialEnum = extractEnum(dialPath, dialSrc, 'Safety_Dial');

  // Verify Safety_Dial contains exactly Balanced, Strict, Free
  for (const name of ['Balanced', 'Strict', 'Free']) {
    if (!(name in safetyDialEnum.map)) {
      throw new Error(`Odin source binding drift in ${dialPath}: Safety_Dial missing .${name}`);
    }
  }

  const webUserHereOk = extractStringArray(commandsPath, commandsSrc, 'WEB_USER_HERE_OK');
  const webRefused = extractStringArray(commandsPath, commandsSrc, 'WEB_REFUSED');

  // Cross-check WEB_USER_HERE_OK and WEB_REFUSED against COMMAND_SPECS in command_table.odin
  const cmdWhoMap = extractCommandWhoMap(cmdTableSrc);
  const webUserHereSet = new Set(webUserHereOk);
  for (const cmd of webUserHereOk) {
    const who = cmdWhoMap.get(cmd);
    if (who !== 'User_Here') {
      throw new Error(
        `Odin source binding drift: WEB_USER_HERE_OK command "${cmd}" has who=.${who ?? 'MISSING'} in ${cmdTablePath} (expected .User_Here)`,
      );
    }
  }
  for (const cmd of webRefused) {
    if (webUserHereSet.has(cmd)) {
      throw new Error(
        `Odin source binding drift in ${commandsPath}: "${cmd}" appears in both WEB_USER_HERE_OK and WEB_REFUSED`,
      );
    }
    const who = cmdWhoMap.get(cmd);
    if (!who) {
      throw new Error(
        `Odin source binding drift: WEB_REFUSED command "${cmd}" not found in ${cmdTablePath}`,
      );
    }
  }

  // Extract numeric constants from production files
  const loopMergeLinesMax = Number(
    parseSimpleIntExpr(
      findingsPath,
      'LOOP_MERGE_LINES_MAX',
      extractConstExpr(findingsPath, findingsSrc, 'LOOP_MERGE_LINES_MAX'),
    ),
  );
  const loopMergeProbeTtl = Number(
    parseSimpleIntExpr(
      mergePath,
      'LOOP_MERGE_PROBE_TTL',
      extractConstExpr(mergePath, mergeSrc, 'LOOP_MERGE_PROBE_TTL'),
    ),
  );
  const policyCheckMinSessions = Number(
    parseSimpleIntExpr(
      policyPath,
      'POLICY_CHECK_MIN_SESSIONS',
      extractConstExpr(policyPath, policySrc, 'POLICY_CHECK_MIN_SESSIONS'),
    ),
  );

  // Verify exact guard expressions in production files
  requireSnippets(commandsPath, commandsSrc, [
    'caller_from_hub :: proc(c: Caller) -> bool {return c.hub || window_link_hub()}',
    'caller_from_web :: proc(c: Caller) -> bool {return c.web || (c.kind == .UI && window_link_web())}',
    'for x in WEB_REFUSED do if x == type do return false',
    'if who != .User_Here do return true',
    'for x in WEB_USER_HERE_OK do if x == type do return true',
    'if caller.kind == .None do return false',
    'if spec.who == .User_Here && caller_from_hub(caller) do return false',
    'if caller_from_web(caller) && !web_may_run(spec.type, spec.who) do return false',
    'if afp, is_afp := cmd.(Atlas_Fix_Session_Preview); is_afp && afp.isolate {',
    'return memory_is_local_user(caller)',
  ]);

  requireSnippets(cmdTablePath, cmdTableSrc, [
    'if kind == .Tab_Host || kind == .None do return false',
    'case .User, .User_Here: return kind == .UI || kind == .Internal',
    'case .Own_Session: return kind != .App',
  ]);

  requireSnippets(memIndexPath, memIndexSrc, [
    'if caller.kind == .Internal do return true',
    'if caller.kind == .UI && !caller_from_hub(caller) && !caller_from_web(caller) do return true',
  ]);

  requireSnippets(mergePath, mergeSrc, [
    'return caller.kind == .UI && caller.tab_id == 0 && caller.job_run == 0 && caller.mod_id == "" && !caller.claude',
    'if now <= 0 || live.fetched_at <= 0 || live.fetched_at > now || now - live.fetched_at > LOOP_MERGE_PROBE_TTL {',
    'if live.additions > LOOP_MERGE_LINES_MAX || live.deletions > LOOP_MERGE_LINES_MAX || live.additions > LOOP_MERGE_LINES_MAX - live.deletions {',
    'if !live.files_complete || live.rename_incomplete || live.diff_incomplete {',
    'if live.checks_incomplete || live.ci_state != "success" || live.ci_sha != live.head_sha {',
    'if live.review_decision != "approve" || live.review_sha != live.head_sha || !live.reviewer_distinct {',
    'if !loop_merge_token_ok(pv.merge_token) || pv.token_spent {',
    'if pv.issued_at <= 0 || pv.expires_at <= pv.issued_at || now < pv.issued_at || now > pv.expires_at {',
    'if pv.base_ref != live.base_ref || pv.base_sha != live.base_sha {',
    'if pv.head_sha != live.head_sha {',
    'if !loop_hex_lower_ok(pv.files_hash, 64) || pv.files_hash != cur_manifest {',
  ]);

  requireSnippets(dialPath, dialSrc, [
    'return state.settings.atlas_learns && !state.settings.learning_paused',
    'return state.settings.mods_enabled && !state.settings.mods_paused',
    'if !c.paused && caller.kind != .Internal && (caller_from_hub(caller) || caller_from_web(caller)) {',
  ]);

  requireSnippets(scopePath, scopeSrc, [
    'if scope.invalid do return false',
  ]);

  return {
    callerKind: callerKind.map,
    callerKindMax: callerKind.max,
    commandWho: commandWho.map,
    webUserHereOk,
    webRefused,
    webRefusedWho: Object.fromEntries(webRefused.map((c) => [c, cmdWhoMap.get(c)])),
    loopMergeLinesMax,
    loopMergeProbeTtl,
    policyCheckMinSessions,
  };
}

/**
 * Red-first self-tests proving that mutating production Odin constants, shifts,
 * or guards causes extraction or Z3 proofs to FAIL RED immediately.
 */
export async function runOdinBindingRedFirstTests({
  checkMachineNoMaxWithZ3,
  checkFactFieldsDisjointWithZ3,
}) {
  let checks = 0;

  // 1. Mutate `MACHINE_NO_MAX :: 8191` -> `MACHINE_NO_MAX :: 8192` in machines.odin:
  //    extracted value feeds Z3 id_pack safe-integer proof and MUST fail RED!
  {
    const orig = readSource('src/core/machines.odin');
    const mutated = orig.replace('MACHINE_NO_MAX :: 8191', 'MACHINE_NO_MAX :: 8192');
    if (mutated === orig) throw new Error('Red-first test setup error: MACHINE_NO_MAX not mutated');
    const b = extractBitPackingBindings({ 'src/core/machines.odin': mutated });
    if (b.machineNoMax !== 8192n) {
      throw new Error(`Expected extracted mutated MACHINE_NO_MAX=8192, got ${b.machineNoMax}`);
    }
    const failedRed = await checkMachineNoMaxWithZ3(b);
    if (!failedRed) {
      throw new Error('RED-FIRST FAILURE: mutating MACHINE_NO_MAX 8191->8192 did NOT fail Z3 proof!');
    }
    checks += 1;
  }

  // 2. Mutate `i64(f.phase) << 8` -> `i64(f.phase) << 7` in tool_calls.odin (pack only):
  //    source binding MUST fail RED on pack/unpack shift mismatch!
  {
    const orig = readSource('src/core/tool_calls.odin');
    const mutated = orig.replace('i64(f.phase) << 8', 'i64(f.phase) << 7');
    if (mutated === orig) throw new Error('Red-first test setup error: pack phase shift not mutated');
    let threw = false;
    try {
      extractBitPackingBindings({ 'src/core/tool_calls.odin': mutated });
    } catch (err) {
      if (String(err.message).includes('pack shift (7) != unpack shift (8)')) threw = true;
    }
    if (!threw) {
      throw new Error('RED-FIRST FAILURE: mutating tool_call_facts_pack phase shift did NOT fail binding!');
    }
    checks += 1;
  }

  // 3. Mutate BOTH pack & unpack phase shift 8 -> 7 in tool_calls.odin:
  //    binding extracts shift=7 and feeds Z3 mask-disjointness proof, which MUST fail RED!
  {
    const orig = readSource('src/core/tool_calls.odin');
    const mutated = orig
      .replace('i64(f.phase) << 8', 'i64(f.phase) << 7')
      .replace('Tool_Fact_Phase((bits >> 8) & 7)', 'Tool_Fact_Phase((bits >> 7) & 7)');
    if (mutated === orig) throw new Error('Red-first test setup error: both phase shifts not mutated');
    const b = extractBitPackingBindings({ 'src/core/tool_calls.odin': mutated });
    const phaseField = b.factFields.find((f) => f.name === 'phase');
    if (!phaseField || phaseField.shift !== 7n) {
      throw new Error('Expected extracted mutated phase shift=7');
    }
    const failedRed = await checkFactFieldsDisjointWithZ3(b);
    if (!failedRed) {
      throw new Error('RED-FIRST FAILURE: mutating fact_bits phase shift 8->7 did NOT fail Z3 disjointness!');
    }
    checks += 1;
  }

  // 4. Drop `pv.base_sha != live.base_sha` in loop_phone_merge.odin:
  //    source binding MUST fail RED immediately!
  {
    const orig = readSource('src/core/loop_phone_merge.odin');
    const mutated = orig.replace('pv.base_ref != live.base_ref || pv.base_sha != live.base_sha', 'pv.base_ref != live.base_ref');
    if (mutated === orig) throw new Error('Red-first test setup error: pv.base_sha guard not mutated');
    let threw = false;
    try {
      extractAuthorityAndMergeBindings({ 'src/core/loop_phone_merge.odin': mutated });
    } catch (err) {
      if (String(err.message).includes('pv.base_sha != live.base_sha')) threw = true;
    }
    if (!threw) {
      throw new Error('RED-FIRST FAILURE: dropping pv.base_sha guard did NOT fail binding!');
    }
    checks += 1;
  }

  // 5. Mutate WEB_USER_HERE_OK in commands.odin to include a non-User_Here command:
  //    source binding MUST fail RED immediately!
  {
    const orig = readSource('src/core/commands.odin');
    const mutated = orig.replace('"machine_connect"', '"instructions_set"');
    if (mutated === orig) throw new Error('Red-first test setup error: WEB_USER_HERE_OK not mutated');
    let threw = false;
    try {
      extractAuthorityAndMergeBindings({ 'src/core/commands.odin': mutated });
    } catch (err) {
      if (String(err.message).includes('WEB_USER_HERE_OK')) threw = true;
    }
    if (!threw) {
      throw new Error('RED-FIRST FAILURE: mutating WEB_USER_HERE_OK did NOT fail binding!');
    }
    checks += 1;
  }

  return checks;
}
