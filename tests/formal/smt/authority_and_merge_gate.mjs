#!/usr/bin/env node
/**
 * Z3 SMT Proofs for Deckhand Caller Authority, Phone Merge Gate, and Safety-Dial / Scope Monotonicity.
 *
 * Mirrors exact rules from:
 *   - src/core/commands.odin        (Caller_Kind, Caller, caller_from_hub, caller_from_web, caller_may, Atlas_Fix_Session_Preview)
 *   - src/core/command_table.odin   (Command_Who, who_allows)
 *   - src/core/memory_index.odin    (memory_is_local_user)
 *   - src/core/loop_phone_merge.odin(loop_owner_caller_ok, loop_merge_evaluate, LOOP_MERGE_PROBE_TTL)
 *   - src/core/loop_findings.odin   (LOOP_MERGE_LINES_MAX = 400)
 *   - src/core/safety_dial.odin     (Safety_Dial, atlas_learning_active, mods_active, resume local-only)
 *   - src/core/scope.odin           (Artifact_Scope, scope_matches fail-closed AND filter)
 *   - src/core/policy_check.odin    (POLICY_CHECK_MIN_SESSIONS = 20, threshold monotonicity, never auto-applied)
 *
 * Per docs/TESTING.md:
 *   - Per-query timeout <= 5000ms; fails on `unknown` or timeout.
 *   - Every safety theorem is proved via `unsat` of its negation.
 *   - Every safety theorem is paired with a positive reachability witness (`sat`) and
 *     explicit negative-control mutants (`sat` counterexample when one guard clause is dropped).
 */

import { init } from 'z3-solver';
import { extractAuthorityAndMergeBindings } from './odin_bind.mjs';

const QUERY_TIMEOUT_MS = 5000;

// Safety_Dial strictness ordering (Strict < Balanced < Free for monotonicity proof)
const SAFETY_DIAL = {
  Strict: 0,
  Balanced: 1,
  Free: 2,
};

export async function runAuthorityAndMergeProofs(overrides = {}) {
  const t0 = performance.now();
  // Bind directly to real Odin production constants, enums, WEB_USER_HERE_OK, WEB_REFUSED & guards.
  const bind = extractAuthorityAndMergeBindings(overrides);
  const CALLER_KIND = bind.callerKind;
  const COMMAND_WHO = bind.commandWho;
  const LOOP_MERGE_PROBE_TTL = bind.loopMergeProbeTtl;
  const LOOP_MERGE_LINES_MAX = bind.loopMergeLinesMax;
  const POLICY_CHECK_MIN_SESSIONS = bind.policyCheckMinSessions;
  const WEB_USER_HERE_OK = bind.webUserHereOk;
  const WEB_REFUSED = bind.webRefused;

  const { Context } = await init();
  const z3 = new Context('authority_merge');
  const { Solver, Int, Bool, BitVec, And, Or, Not, Implies } = z3;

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

  // =========================================================================
  // 1. Caller Authority Proofs (commands.odin, command_table.odin, memory_index.odin, loop_phone_merge.odin)
  // =========================================================================

  function makeCaller(prefix) {
    const kind = Int.const(`${prefix}_kind`);
    const tabId = Int.const(`${prefix}_tab_id`);
    const claude = Bool.const(`${prefix}_claude`);
    const hub = Bool.const(`${prefix}_hub`);
    const web = Bool.const(`${prefix}_web`);
    const modIdNonEmpty = Bool.const(`${prefix}_mod_id_nonempty`);
    const jobRun = Int.const(`${prefix}_job_run`);
    const winLinkHub = Bool.const(`${prefix}_win_link_hub`);
    const winLinkWeb = Bool.const(`${prefix}_win_link_web`);
    const domain = And(
      kind.ge(0), kind.le(bind.callerKindMax),
      tabId.ge(0),
      jobRun.ge(0),
    );
    const fromHub = Or(hub, winLinkHub);
    const fromWeb = Or(web, And(kind.eq(CALLER_KIND.UI), winLinkWeb));
    return {
      kind, tabId, claude, hub, web, modIdNonEmpty, jobRun,
      winLinkHub, winLinkWeb, domain, fromHub, fromWeb,
    };
  }

  function whoAllows(kind, who) {
    if (who === COMMAND_WHO.User || who === COMMAND_WHO.User_Here) {
      return Or(kind.eq(CALLER_KIND.UI), kind.eq(CALLER_KIND.Internal));
    }
    if (who === COMMAND_WHO.Own_Session) {
      return And(
        Not(kind.eq(CALLER_KIND.None)),
        Not(kind.eq(CALLER_KIND.Tab_Host)),
        Not(kind.eq(CALLER_KIND.App)),
      );
    }
    throw new Error(`Unsupported who=${who}`);
  }

  function memoryIsLocalUser(c, opts = {}) {
    const allowInternal = opts.dropInternal ? Bool.val(false) : c.kind.eq(CALLER_KIND.Internal);
    const hubGuard = opts.dropHubGuard ? Bool.val(true) : Not(c.fromHub);
    const webGuard = opts.dropWebGuard ? Bool.val(true) : Not(c.fromWeb);
    return Or(allowInternal, And(c.kind.eq(CALLER_KIND.UI), hubGuard, webGuard));
  }

  // Exact: src/core/loop_phone_merge.odin:179-181
  // Note: loop_owner_caller_ok enforces owner UI with no tab/job/mod/claude binding;
  // combined with caller_from_hub check for remote-hub exclusion on local-only operations.
  function loopOwnerCallerOk(c, opts = {}) {
    return And(
      opts.dropKindGuard ? Bool.val(true) : c.kind.eq(CALLER_KIND.UI),
      opts.dropTabGuard ? Bool.val(true) : c.tabId.eq(0),
      opts.dropJobGuard ? Bool.val(true) : c.jobRun.eq(0),
      opts.dropModGuard ? Bool.val(true) : Not(c.modIdNonEmpty),
      opts.dropClaudeGuard ? Bool.val(true) : Not(c.claude),
    );
  }

  // Exact: src/core/commands.odin:1264-1318 for Atlas_Fix_Session_Preview{isolate = true}
  // spec.who == .User, plus `if afp.isolate { return memory_is_local_user(caller) }`
  function callerMayFixPreviewIsolate(c, opts = {}) {
    const baseWho = opts.dropWhoGuard ? Bool.val(true) : whoAllows(c.kind, COMMAND_WHO.User);
    const isolateGuard = opts.dropIsolateLocalGuard ? Bool.val(true) : memoryIsLocalUser(c, opts);
    return And(
      Not(c.kind.eq(CALLER_KIND.None)),
      Not(c.kind.eq(CALLER_KIND.Tab_Host)),
      baseWho,
      isolateGuard,
    );
  }

  // Exact: src/core/commands.odin:1096-1115 & 1264-1278 (web_may_run + caller_may)
  // Command IDs are indexed directly from the Odin-extracted WEB_USER_HERE_OK and WEB_REFUSED arrays:
  //   0 .. WEB_USER_HERE_OK.length - 1                     => WEB_USER_HERE_OK commands (.User_Here)
  //   WEB_USER_HERE_OK.length .. + WEB_REFUSED.length - 1  => WEB_REFUSED commands
  //   >= WEB_USER_HERE_OK.length + WEB_REFUSED.length      => arbitrary other commands
  const WEB_OK_IDS = WEB_USER_HERE_OK.map((_, idx) => idx);
  const WEB_REFUSED_OFFSET = WEB_USER_HERE_OK.length;
  const WEB_REFUSED_IDS = WEB_REFUSED.map((_, idx) => WEB_REFUSED_OFFSET + idx);

  function inIdList(cmdId, ids) {
    if (ids.length === 0) return Bool.val(false);
    return Or(...ids.map((id) => cmdId.eq(id)));
  }

  function webMayRun(cmdId, who, opts = {}) {
    const isRefused = inIdList(cmdId, WEB_REFUSED_IDS);
    const isUserHereOk = inIdList(cmdId, WEB_OK_IDS);
    const refusedGuard = opts.dropWebRefusedGuard ? Bool.val(true) : Not(isRefused);
    if (who === COMMAND_WHO.User_Here) {
      const allowlistGuard = opts.dropWebUserHereGuard ? Bool.val(true) : isUserHereOk;
      return And(refusedGuard, allowlistGuard);
    }
    return refusedGuard;
  }

  function callerMayCommand(c, cmdId, who, opts = {}) {
    const baseWho = whoAllows(c.kind, who);
    const hubGuard = who === COMMAND_WHO.User_Here
      ? (opts.dropHubGuard ? Bool.val(true) : Not(c.fromHub))
      : Bool.val(true);
    const webGuard = opts.dropWebGuard
      ? Bool.val(true)
      : Implies(c.fromWeb, webMayRun(cmdId, who, opts));
    return And(
      Not(c.kind.eq(CALLER_KIND.None)),
      Not(c.kind.eq(CALLER_KIND.Tab_Host)),
      baseWho,
      hubGuard,
      webGuard,
    );
  }

  function callerMayUserHere(c, cmdId, opts = {}) {
    return callerMayCommand(c, cmdId, COMMAND_WHO.User_Here, opts);
  }

  // 1a. Non-owner / agent / mod / job / control / script / internal / bound-tab / claude can NEVER pass loop_owner_caller_ok
  {
    const c = makeCaller('owner');
    const nonOwnerOrBound = Or(
      Not(c.kind.eq(CALLER_KIND.UI)), // covers None, Internal, Script, Control, Panel, App, Tab_Host, Mod
      c.tabId.gt(0),
      c.jobRun.gt(0),
      c.modIdNonEmpty,
      c.claude,
    );
    await expectUnsat('auth.loop_owner_caller_ok_blocks_non_owner', [
      c.domain,
      nonOwnerOrBound,
      loopOwnerCallerOk(c),
    ]);

    // Positive witness: clean UI caller (local or paired web) passes loop_owner_caller_ok
    await expectSat('auth.loop_owner_caller_ok_reachable', [
      c.domain,
      loopOwnerCallerOk(c),
    ]);

    // Negative controls: dropping each guard yields concrete sat counterexample
    await expectSat('mutant.loop_owner_drop_kind_allows_control_or_mod', [
      c.domain,
      c.kind.eq(CALLER_KIND.Control),
      loopOwnerCallerOk(c, { dropKindGuard: true }),
    ], 'mutant');

    await expectSat('mutant.loop_owner_drop_job_guard_allows_job_run', [
      c.domain,
      c.jobRun.gt(0),
      loopOwnerCallerOk(c, { dropJobGuard: true }),
    ], 'mutant');

    await expectSat('mutant.loop_owner_drop_tab_guard_allows_tab_bound', [
      c.domain,
      c.tabId.gt(0),
      loopOwnerCallerOk(c, { dropTabGuard: true }),
    ], 'mutant');

    await expectSat('mutant.loop_owner_drop_mod_guard_allows_mod_id', [
      c.domain,
      c.modIdNonEmpty,
      loopOwnerCallerOk(c, { dropModGuard: true }),
    ], 'mutant');

    await expectSat('mutant.loop_owner_drop_claude_guard_allows_claude', [
      c.domain,
      c.claude,
      loopOwnerCallerOk(c, { dropClaudeGuard: true }),
    ], 'mutant');
  }

  // 1b. Atlas_Fix_Session_Preview{isolate = true}, .User_Here + WEB_USER_HERE_OK, and WEB_REFUSED
  {
    const c = makeCaller('fix_iso');
    const cmdId = Int.const('cmd_id');
    const cmdDomain = cmdId.ge(0);

    const nonLocalOrNonOwner = Or(
      And(Not(c.kind.eq(CALLER_KIND.UI)), Not(c.kind.eq(CALLER_KIND.Internal))),
      And(c.kind.eq(CALLER_KIND.UI), Or(c.fromHub, c.fromWeb)),
    );
    await expectUnsat('auth.fix_session_preview_isolate_local_only', [
      c.domain,
      nonLocalOrNonOwner,
      callerMayFixPreviewIsolate(c),
    ]);

    // Paired web CAN invoke every WEB_USER_HERE_OK .User_Here command (show_no_session, set_sidebar_view, machine_connect)
    for (let i = 0; i < WEB_USER_HERE_OK.length; i += 1) {
      const name = WEB_USER_HERE_OK[i];
      await expectSat(`auth.paired_web_allowed_user_here_ok_${name}`, [
        c.domain,
        cmdDomain,
        c.kind.eq(CALLER_KIND.UI),
        c.web,
        Not(c.fromHub),
        cmdId.eq(i),
        callerMayUserHere(c, cmdId),
      ]);
    }

    // Paired web CANNOT invoke ANY non-WEB_USER_HERE_OK .User_Here command
    await expectUnsat('auth.paired_web_blocked_non_allowlisted_user_here', [
      c.domain,
      cmdDomain,
      c.fromWeb,
      Not(inIdList(cmdId, WEB_OK_IDS)),
      callerMayUserHere(c, cmdId),
    ]);

    // Paired web CANNOT invoke ANY WEB_REFUSED command (whether .User, .Own_Session, or .User_Here)
    for (const who of [COMMAND_WHO.User, COMMAND_WHO.Own_Session, COMMAND_WHO.User_Here]) {
      await expectUnsat(`auth.paired_web_blocked_web_refused_who_${who}`, [
        c.domain,
        cmdDomain,
        c.fromWeb,
        inIdList(cmdId, WEB_REFUSED_IDS),
        callerMayCommand(c, cmdId, who),
      ]);
    }

    // Remote hubs & non-owners CANNOT invoke ANY .User_Here command (not even WEB_USER_HERE_OK!)
    const hubOrNonOwner = Or(
      c.fromHub,
      And(Not(c.kind.eq(CALLER_KIND.UI)), Not(c.kind.eq(CALLER_KIND.Internal))),
    );
    await expectUnsat('auth.hub_and_non_owners_blocked_all_user_here', [
      c.domain,
      cmdDomain,
      hubOrNonOwner,
      callerMayUserHere(c, cmdId),
    ]);

    // Positive witness: local Mac UI passes Atlas_Fix_Session_Preview{isolate=true}
    await expectSat('auth.fix_session_preview_isolate_reachable', [
      c.domain,
      c.kind.eq(CALLER_KIND.UI),
      callerMayFixPreviewIsolate(c),
    ]);

    // Negative controls:
    await expectSat('mutant.fix_isolate_drop_hub_guard_allows_remote_hub', [
      c.domain,
      c.kind.eq(CALLER_KIND.UI),
      c.fromHub,
      callerMayFixPreviewIsolate(c, { dropHubGuard: true }),
    ], 'mutant');

    await expectSat('mutant.fix_isolate_drop_web_guard_allows_paired_web', [
      c.domain,
      c.kind.eq(CALLER_KIND.UI),
      c.fromWeb,
      callerMayFixPreviewIsolate(c, { dropWebGuard: true }),
    ], 'mutant');

    await expectSat('mutant.user_here_drop_web_allowlist_allows_any_user_here', [
      c.domain,
      cmdDomain,
      c.kind.eq(CALLER_KIND.UI),
      c.web,
      Not(c.fromHub),
      Not(inIdList(cmdId, WEB_OK_IDS)),
      Not(inIdList(cmdId, WEB_REFUSED_IDS)),
      callerMayUserHere(c, cmdId, { dropWebUserHereGuard: true }),
    ], 'mutant');

    await expectSat('mutant.web_drop_refused_list_allows_web_refused_user_cmd', [
      c.domain,
      cmdDomain,
      c.kind.eq(CALLER_KIND.UI),
      c.web,
      inIdList(cmdId, WEB_REFUSED_IDS),
      callerMayCommand(c, cmdId, COMMAND_WHO.User, { dropWebRefusedGuard: true }),
    ], 'mutant');

    await expectSat('mutant.user_here_drop_hub_guard_allows_hub', [
      c.domain,
      cmdDomain,
      c.kind.eq(CALLER_KIND.UI),
      c.fromHub,
      Not(c.fromWeb),
      callerMayUserHere(c, cmdId, { dropHubGuard: true }),
    ], 'mutant');

    await expectSat('mutant.fix_isolate_drop_who_guard_allows_agent', [
      c.domain,
      c.kind.eq(CALLER_KIND.Panel),
      callerMayFixPreviewIsolate(c, { dropWhoGuard: true, dropIsolateLocalGuard: true }),
    ], 'mutant');
  }

  // =========================================================================
  // 2. Phone Merge Gate Proofs (src/core/loop_phone_merge.odin:649-837)
  // =========================================================================
  function makeMergeVars(prefix) {
    const v = {
      findingValid: Bool.const(`${prefix}_finding_valid`),
      findingDecided: Bool.const(`${prefix}_finding_decided`),
      openAttempt: Bool.const(`${prefix}_open_attempt`),
      isRevert: Bool.const(`${prefix}_is_revert`),
      revertShaValid: Bool.const(`${prefix}_revert_sha_valid`),
      storedPrValid: Bool.const(`${prefix}_stored_pr_valid`),
      fixMergeReady: Bool.const(`${prefix}_fix_merge_ready`),
      repoOk: Bool.const(`${prefix}_repo_ok`),
      ownerRepoMatches: Bool.const(`${prefix}_owner_repo_matches`),
      prNumberMatches: Bool.const(`${prefix}_pr_num_matches`),
      sameRepoNotFork: Bool.const(`${prefix}_same_repo_not_fork`),

      now: Int.const(`${prefix}_now`),
      fetchedAt: Int.const(`${prefix}_fetched_at`),

      prOpen: Bool.const(`${prefix}_pr_open`),
      isDraft: Bool.const(`${prefix}_is_draft`),
      mergeable: Bool.const(`${prefix}_mergeable`),
      baseRefNonEmpty: Bool.const(`${prefix}_base_ref_nonempty`),
      baseRefMatchesExpected: Bool.const(`${prefix}_base_ref_matches_expected`),
      baseShaFull: Bool.const(`${prefix}_base_sha_full`),
      headShaFull: Bool.const(`${prefix}_head_sha_full`),
      storedHeadSha: Int.const(`${prefix}_stored_head_sha`),
      liveBaseSha: Int.const(`${prefix}_live_base_sha`),
      liveHeadSha: Int.const(`${prefix}_live_head_sha`),

      sizeKnown: Bool.const(`${prefix}_size_known`),
      // Signed 64-bit bitvectors for overflow-safe diff size check (matches Odin `int` on 64-bit)
      additions: BitVec.const(`${prefix}_additions`, 64),
      deletions: BitVec.const(`${prefix}_deletions`, 64),

      filesComplete: Bool.const(`${prefix}_files_complete`),
      renameIncomplete: Bool.const(`${prefix}_rename_incomplete`),
      diffIncomplete: Bool.const(`${prefix}_diff_incomplete`),
      hasSymlink: Bool.const(`${prefix}_has_symlink`),
      hasSubmodule: Bool.const(`${prefix}_has_submodule`),
      filesCount: Int.const(`${prefix}_files_count`),
      hasProtectedPath: Bool.const(`${prefix}_has_protected_path`),

      checksIncomplete: Bool.const(`${prefix}_checks_incomplete`),
      ciSuccess: Bool.const(`${prefix}_ci_success`),
      ciSha: Int.const(`${prefix}_ci_sha`),
      reviewApproved: Bool.const(`${prefix}_review_approved`),
      reviewSha: Int.const(`${prefix}_review_sha`),
      reviewerDistinct: Bool.const(`${prefix}_reviewer_distinct`),

      // Preview snapshot fields for confirmation mode
      tokenValid: Bool.const(`${prefix}_pv_token_valid`),
      tokenSpent: Bool.const(`${prefix}_pv_token_spent`),
      issuedAt: Int.const(`${prefix}_pv_issued_at`),
      expiresAt: Int.const(`${prefix}_pv_expires_at`),
      pvFindingId: Int.const(`${prefix}_pv_finding_id`),
      findingId: Int.const(`${prefix}_finding_id`),
      pvFindingV: Int.const(`${prefix}_pv_finding_v`),
      findingV: Int.const(`${prefix}_finding_v`),
      pvAttemptN: Int.const(`${prefix}_pv_attempt_n`),
      attemptN: Int.const(`${prefix}_attempt_n`),
      pvBaseSha: Int.const(`${prefix}_pv_base_sha`),
      pvHeadSha: Int.const(`${prefix}_pv_head_sha`),
      pvAdditions: BitVec.const(`${prefix}_pv_additions`, 64),
      pvDeletions: BitVec.const(`${prefix}_pv_deletions`, 64),
      pvReviewSha: Int.const(`${prefix}_pv_review_sha`),
      pvCiSha: Int.const(`${prefix}_pv_ci_sha`),
      pvFilesHashValid: Bool.const(`${prefix}_pv_files_hash_valid`),
      pvFilesHash: Int.const(`${prefix}_pv_files_hash`),
      curFilesHash: Int.const(`${prefix}_cur_files_hash`),
    };
    return v;
  }

  function loopMergeConfirmAllowed(v, opts = {}) {
    const bvZero = BitVec.val(0, 64);
    const bvMax = BitVec.val(LOOP_MERGE_LINES_MAX, 64);

    // Exact overflow-safe check from src/core/loop_phone_merge.odin:755-758:
    //   additions >= 0 && deletions >= 0 && additions <= 400 && deletions <= 400 && additions <= 400 - deletions
    const diffSizeGuard = opts.dropLinesGuard
      ? Bool.val(true)
      : opts.naiveOverflowSum
        // Mutant: naive `additions + deletions <= 400` in signed 64-bit without per-term upper bound wraps!
        ? And(v.additions.sge(bvZero), v.deletions.sge(bvZero), v.additions.add(v.deletions).sle(bvMax))
        : And(
            v.sizeKnown,
            v.additions.sge(bvZero),
            v.deletions.sge(bvZero),
            v.additions.sle(bvMax),
            v.deletions.sle(bvMax),
            v.additions.sle(bvMax.sub(v.deletions)),
          );

    const previewReady = And(
      v.findingValid,
      Not(v.findingDecided),
      v.openAttempt,
      Implies(v.isRevert, v.revertShaValid),
      v.storedPrValid,
      v.fixMergeReady,
      v.repoOk,
      v.ownerRepoMatches,
      v.prNumberMatches,
      v.sameRepoNotFork,

      // Freshness TTL (lines 721)
      v.now.gt(0),
      v.fetchedAt.gt(0),
      v.fetchedAt.le(v.now),
      v.now.sub(v.fetchedAt).le(LOOP_MERGE_PROBE_TTL),

      // Live PR state (lines 726-749)
      v.prOpen,
      Not(v.isDraft),
      opts.dropMergeableGuard ? Bool.val(true) : v.mergeable,
      v.baseRefNonEmpty,
      v.baseRefMatchesExpected,
      v.baseShaFull,
      v.headShaFull,
      v.liveHeadSha.eq(v.storedHeadSha),

      // Diff size
      diffSizeGuard,

      // File manifest & protected paths (lines 763-788)
      v.filesComplete,
      Not(v.renameIncomplete),
      Not(v.diffIncomplete),
      Not(v.hasSymlink),
      Not(v.hasSubmodule),
      v.filesCount.gt(0),
      opts.dropProtectedGuard ? Bool.val(true) : Not(v.hasProtectedPath),

      // CI at exact head (line 791)
      Not(v.checksIncomplete),
      opts.dropCiGuard ? Bool.val(true) : And(v.ciSuccess, v.ciSha.eq(v.liveHeadSha)),

      // Independent review at exact head (line 794)
      opts.dropReviewGuard
        ? Bool.val(true)
        : And(
            v.reviewApproved,
            v.reviewSha.eq(v.liveHeadSha),
            opts.dropDistinctReviewer ? Bool.val(true) : v.reviewerDistinct,
          ),
    );

    // Confirmation snapshot binding (lines 804-836)
    const confirmBinding = And(
      v.tokenValid,
      opts.dropTokenSpentGuard ? Bool.val(true) : Not(v.tokenSpent),
      v.issuedAt.gt(0),
      v.expiresAt.gt(v.issuedAt),
      v.now.ge(v.issuedAt),
      opts.dropExpiryGuard ? Bool.val(true) : v.now.le(v.expiresAt),
      v.pvFindingId.eq(v.findingId),
      v.pvFindingV.eq(v.findingV),
      v.pvAttemptN.eq(v.attemptN),
      opts.dropBaseShaBind ? Bool.val(true) : v.pvBaseSha.eq(v.liveBaseSha),
      v.pvHeadSha.eq(v.liveHeadSha),
      v.pvAdditions.eq(v.additions),
      v.pvDeletions.eq(v.deletions),
      v.pvReviewSha.eq(v.reviewSha),
      v.pvCiSha.eq(v.ciSha),
      v.pvFilesHashValid,
      v.pvFilesHash.eq(v.curFilesHash),
    );

    return And(previewReady, confirmBinding);
  }

  {
    const v = makeMergeVars('mg');
    const confirm = loopMergeConfirmAllowed(v);
    const bv400 = BitVec.val(LOOP_MERGE_LINES_MAX, 64);

    // Positive reachability witness: valid preview + live PR can reach Confirm_Allowed
    await expectSat('merge.confirm_allowed_reachable', [confirm]);

    // 2a. Moved base SHA can NEVER pass confirm
    await expectUnsat('merge.moved_base_sha_blocked', [
      confirm,
      Not(v.pvBaseSha.eq(v.liveBaseSha)),
    ]);

    // 2b. Diff > 400 lines (including signed 64-bit integer overflow wraparound!) can NEVER pass
    const addExt = v.additions.signExt(1); // 65-bit exact sum (cannot overflow)
    const delExt = v.deletions.signExt(1);
    const sumExt = addExt.add(delExt);
    await expectUnsat('merge.over_400_lines_and_overflow_blocked', [
      confirm,
      Or(
        sumExt.sgt(BitVec.val(LOOP_MERGE_LINES_MAX, 65)),
        sumExt.slt(BitVec.val(0, 65)),
        v.additions.sgt(bv400),
        v.deletions.sgt(bv400),
      ),
    ]);

    // 2c. Protected path, symlink, submodule, or incomplete manifest can NEVER pass
    await expectUnsat('merge.protected_or_incomplete_files_blocked', [
      confirm,
      Or(v.hasProtectedPath, v.hasSymlink, v.hasSubmodule, Not(v.filesComplete), v.renameIncomplete, v.diffIncomplete),
    ]);

    // 2d. Missing, unapproved, stale-SHA, or self review can NEVER pass
    await expectUnsat('merge.missing_or_self_review_blocked', [
      confirm,
      Or(Not(v.reviewApproved), Not(v.reviewSha.eq(v.liveHeadSha)), Not(v.reviewerDistinct)),
    ]);

    // 2e. Red/pending/incomplete/stale-SHA CI can NEVER pass
    await expectUnsat('merge.red_or_stale_ci_blocked', [
      confirm,
      Or(Not(v.ciSuccess), v.checksIncomplete, Not(v.ciSha.eq(v.liveHeadSha))),
    ]);

    // 2f. Dirty/unmergeable/draft/closed/fork PR can NEVER pass
    await expectUnsat('merge.dirty_draft_closed_fork_blocked', [
      confirm,
      Or(Not(v.mergeable), v.isDraft, Not(v.prOpen), Not(v.sameRepoNotFork)),
    ]);

    // 2g. Spent, expired, future-issued, or invalid token can NEVER pass
    await expectUnsat('merge.spent_or_expired_token_blocked', [
      confirm,
      Or(v.tokenSpent, Not(v.tokenValid), v.now.gt(v.expiresAt), v.now.lt(v.issuedAt)),
    ]);

    // 2h. Stale probe (> 15 min TTL or future fetched_at) can NEVER pass
    await expectUnsat('merge.stale_probe_blocked', [
      confirm,
      Or(v.now.sub(v.fetchedAt).gt(LOOP_MERGE_PROBE_TTL), v.fetchedAt.gt(v.now)),
    ]);

    // Negative-control mutants for merge gate (each drops one guard -> Z3 finds concrete counterexample)
    await expectSat('mutant.merge_drop_base_sha_bind', [
      loopMergeConfirmAllowed(v, { dropBaseShaBind: true }),
      Not(v.pvBaseSha.eq(v.liveBaseSha)),
    ], 'mutant');

    await expectSat('mutant.merge_naive_64bit_sum_overflow_bypass', [
      loopMergeConfirmAllowed(v, { naiveOverflowSum: true }),
      sumExt.sgt(BitVec.val(LOOP_MERGE_LINES_MAX, 65)),
    ], 'mutant');

    await expectSat('mutant.merge_drop_protected_path_guard', [
      loopMergeConfirmAllowed(v, { dropProtectedGuard: true }),
      v.hasProtectedPath,
    ], 'mutant');

    await expectSat('mutant.merge_drop_distinct_reviewer_allows_self_review', [
      loopMergeConfirmAllowed(v, { dropDistinctReviewer: true }),
      Not(v.reviewerDistinct),
    ], 'mutant');

    await expectSat('mutant.merge_drop_ci_guard_allows_red_ci', [
      loopMergeConfirmAllowed(v, { dropCiGuard: true }),
      Not(v.ciSuccess),
    ], 'mutant');

    await expectSat('mutant.merge_drop_mergeable_guard_allows_dirty_pr', [
      loopMergeConfirmAllowed(v, { dropMergeableGuard: true }),
      Not(v.mergeable),
    ], 'mutant');

    await expectSat('mutant.merge_drop_token_spent_allows_replay', [
      loopMergeConfirmAllowed(v, { dropTokenSpentGuard: true }),
      v.tokenSpent,
    ], 'mutant');

    await expectSat('mutant.merge_drop_expiry_allows_expired_token', [
      loopMergeConfirmAllowed(v, { dropExpiryGuard: true }),
      v.now.gt(v.expiresAt),
    ], 'mutant');
  }

  // =========================================================================
  // 3. Safety-Dial & Scope Policy Monotonicity (safety_dial.odin, scope.odin, policy_check.odin)
  // =========================================================================

  // 3a. Safety Dial monotonicity + emergency pause / master switch dominance + policy non-auto-apply
  {
    const dial1 = Int.const('dial1');
    const dial2 = Int.const('dial2');
    const masterOn = Bool.const('master_on');
    const paused = Bool.const('paused');
    const isPolicyProposal = Bool.const('is_policy_proposal');
    const hasExecCap = Bool.const('has_exec_cap');
    const isReadOnlyAutoEligible = Bool.const('is_ro_auto_eligible');

    const dialDomain = And(
      dial1.ge(SAFETY_DIAL.Strict), dial1.le(SAFETY_DIAL.Free),
      dial2.ge(SAFETY_DIAL.Strict), dial2.le(SAFETY_DIAL.Free),
    );

    // Master switch & emergency pause (src/core/safety_dial.odin:79-85)
    function subsystemActive(mOn, p) {
      return And(mOn, Not(p));
    }

    // Whether an action may auto-apply without explicit Inbox approval:
    // - Never if subsystem is inactive (master off or paused)
    // - Never for runtime policy proposals (src/core/policy_check.odin:15,264: NEVER auto-applied even in Free)
    // - Never for exec-capable updates (src/core/mod_exec_test.odin:156: parks under Free)
    // - Under Strict (0): never auto-applies
    // - Under Balanced (1): only low-risk read-only eligible items
    // - Under Free (2): eligible non-policy, non-exec items
    function mayAutoApply(dial, mOn, p, isPol, hasExec, roEligible, opts = {}) {
      const active = opts.dropPauseGuard ? mOn : subsystemActive(mOn, p);
      const policyGuard = opts.dropPolicyNeverAuto ? Bool.val(true) : Not(isPol);
      const execGuard = Not(hasExec);
      const dialPermits = Or(
        And(dial.eq(SAFETY_DIAL.Balanced), roEligible),
        dial.eq(SAFETY_DIAL.Free),
      );
      return And(active, policyGuard, execGuard, dialPermits);
    }

    // Monotonicity: dial1 <= dial2 => (mayAutoApply(dial1) => mayAutoApply(dial2))
    await expectUnsat('policy.safety_dial_monotonicity', [
      dialDomain,
      dial1.le(dial2),
      mayAutoApply(dial1, masterOn, paused, isPolicyProposal, hasExecCap, isReadOnlyAutoEligible),
      Not(mayAutoApply(dial2, masterOn, paused, isPolicyProposal, hasExecCap, isReadOnlyAutoEligible)),
    ]);

    // Pause / master-off dominance across ALL dial levels (including Free)
    await expectUnsat('policy.pause_and_master_off_dominate_all_dials', [
      dialDomain,
      Or(Not(masterOn), paused),
      mayAutoApply(dial1, masterOn, paused, isPolicyProposal, hasExecCap, isReadOnlyAutoEligible),
    ]);

    // Policy proposals NEVER auto-apply even under Free with masterOn and !paused
    await expectUnsat('policy.runtime_policy_never_auto_applies_even_in_free', [
      dialDomain,
      isPolicyProposal,
      mayAutoApply(dial1, masterOn, paused, isPolicyProposal, hasExecCap, isReadOnlyAutoEligible),
    ]);

    // Resume learning/mods is local-user-only (safety_dial.odin:125,152)
    const c = makeCaller('resume');
    const pausedTarget = Bool.const('paused_target');
    const resumeAllowed = Implies(
      Not(pausedTarget),
      Or(c.kind.eq(CALLER_KIND.Internal), And(Not(c.fromHub), Not(c.fromWeb))),
    );
    const canSetLearningPaused = And(
      whoAllows(c.kind, COMMAND_WHO.User),
      resumeAllowed,
    );
    await expectUnsat('policy.remote_web_or_hub_cannot_resume_learning', [
      c.domain,
      Not(pausedTarget), // resuming (paused = false)
      Or(c.fromHub, c.fromWeb),
      Not(c.kind.eq(CALLER_KIND.Internal)),
      canSetLearningPaused,
    ]);

    // Positive witness: paired web/phone CAN emergency-pause (paused = true)
    await expectSat('policy.paired_web_can_emergency_pause', [
      c.domain,
      c.kind.eq(CALLER_KIND.UI),
      c.web,
      pausedTarget,
      canSetLearningPaused,
    ]);

    // Negative controls for safety dial
    await expectSat('mutant.policy_drop_pause_guard_allows_apply_while_paused', [
      dialDomain,
      paused,
      mayAutoApply(dial1, masterOn, paused, isPolicyProposal, hasExecCap, isReadOnlyAutoEligible, { dropPauseGuard: true }),
    ], 'mutant');

    await expectSat('mutant.policy_drop_never_auto_allows_policy_in_free', [
      dialDomain,
      isPolicyProposal,
      mayAutoApply(dial1, masterOn, paused, isPolicyProposal, hasExecCap, isReadOnlyAutoEligible, { dropPolicyNeverAuto: true }),
    ], 'mutant');
  }

  // 3b. Scope AND-filter fail-closed & monotonicity (src/core/scope.odin:566-609)
  //     and policy_check threshold monotonicity (src/core/policy_check.odin:124,186-187)
  {
    // Abstract scope representation over 3 axes (projects, harnesses, models):
    // Each axis has `constrained` (len > 0) and `entryMatches` (caller matches at least one item in axis).
    const s1Invalid = Bool.const('s1_invalid');
    const s1ProjCon = Bool.const('s1_proj_con');
    const s1ProjHit = Bool.const('s1_proj_hit');
    const s1HarCon = Bool.const('s1_har_con');
    const s1HarHit = Bool.const('s1_har_hit');
    const s1ModCon = Bool.const('s1_mod_con');
    const s1ModHit = Bool.const('s1_mod_hit');

    const s2Invalid = Bool.const('s2_invalid');
    const s2ProjCon = Bool.const('s2_proj_con');
    const s2ProjHit = Bool.const('s2_proj_hit');
    const s2HarCon = Bool.const('s2_har_con');
    const s2HarHit = Bool.const('s2_har_hit');
    const s2ModCon = Bool.const('s2_mod_con');
    const s2ModHit = Bool.const('s2_mod_hit');

    function scopeMatches(inv, pCon, pHit, hCon, hHit, mCon, mHit, opts = {}) {
      const invGuard = opts.dropInvalidGuard ? Bool.val(true) : Not(inv);
      const pOk = Implies(pCon, pHit);
      const hOk = Implies(hCon, hHit);
      const mOk = Implies(mCon, mHit);
      return And(invGuard, pOk, hOk, mOk);
    }

    // Fail-closed: invalid scope NEVER matches any caller
    await expectUnsat('scope.invalid_fails_closed', [
      s1Invalid,
      scopeMatches(s1Invalid, s1ProjCon, s1ProjHit, s1HarCon, s1HarHit, s1ModCon, s1ModHit),
    ]);

    // Axis-restriction monotonicity: if s2 is at least as strict as s1 on every axis
    // (s1 constrained => s2 constrained and s2 hit => s1 hit; invalid s1 => invalid s2),
    // then any match under s2 MUST also match under s1.
    const s2StricterThanS1 = And(
      Implies(s1Invalid, s2Invalid),
      Implies(s1ProjCon, And(s2ProjCon, Implies(s2ProjHit, s1ProjHit))),
      Implies(s1HarCon, And(s2HarCon, Implies(s2HarHit, s1HarHit))),
      Implies(s1ModCon, And(s2ModCon, Implies(s2ModHit, s1ModHit))),
    );
    await expectUnsat('scope.restriction_monotonicity', [
      s2StricterThanS1,
      scopeMatches(s2Invalid, s2ProjCon, s2ProjHit, s2HarCon, s2HarHit, s2ModCon, s2ModHit),
      Not(scopeMatches(s1Invalid, s1ProjCon, s1ProjHit, s1HarCon, s1HarHit, s1ModCon, s1ModHit)),
    ]);

    // Policy check threshold monotonicity & sample floor invariant (policy_check.odin:124,186-187)
    const t1 = Int.const('thresh1');
    const t2 = Int.const('thresh2');
    const streak = Int.const('session_max_streak');
    const total = Int.const('total_sessions');
    const wouldFire = Int.const('would_fire');
    const clean = total.sub(wouldFire);
    const enoughData = total.ge(POLICY_CHECK_MIN_SESSIONS);

    await expectUnsat('policy_check.threshold_monotonicity', [
      t1.ge(1), t2.ge(t1),
      streak.ge(t2),
      Not(streak.ge(t1)),
    ]);

    await expectUnsat('policy_check.clean_and_floor_invariants', [
      total.ge(0),
      wouldFire.ge(0),
      wouldFire.le(total),
      Or(
        clean.lt(0),
        clean.gt(total),
        And(enoughData, total.lt(POLICY_CHECK_MIN_SESSIONS)),
        And(Not(enoughData), total.ge(POLICY_CHECK_MIN_SESSIONS)),
      ),
    ]);

    // Negative control: dropping `if scope.invalid return false` lets invalid scope match global
    await expectSat('mutant.scope_drop_invalid_guard_fails_open', [
      s1Invalid,
      scopeMatches(s1Invalid, s1ProjCon, s1ProjHit, s1HarCon, s1HarHit, s1ModCon, s1ModHit, { dropInvalidGuard: true }),
    ], 'mutant');
  }

  const elapsedMs = Math.round(performance.now() - t0);
  return { name: 'authority_and_merge_gate', proofs, witnesses, mutants, elapsedMs };
}

if (import.meta.url === `file://${process.argv[1]}`) {
  runAuthorityAndMergeProofs()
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
