// Harness v3 & Loop v4 Findings in a browser (Pinned.tsx, InboxPanel.tsx, CasesSection.tsx, Findings, harness.ts):
// Mac-only actions render as notes and send nothing; read arguments, empty states, inline errors, retry backoff,
// Cases->Inbox join/race/Undo/reconnect invariants, and Findings v4 Fix/Merge/Disarm/Remount (#607) contracts.

import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { inspect } from "node:util";
import { FakeEvent, flush, loadBundle, makeApp, withDom, type Bundle, type FakeElement } from "./fakedom.ts";

const EXPORTS = `
  export { AtlasViewPanel, AtlasPage } from "./AtlasPage.tsx";
  export { AtlasPinned } from "./atlas/Pinned.tsx";
  export { atlasOverview, overviewClock, OVERVIEW_RETRY_MS, OVERVIEW_SLOW_RETRY_MS } from "./atlas/overview.ts";
  export { Deck } from "./Deck.tsx";
  export { Main } from "./App.tsx";
  export * as H from "./atlas/harness.ts";
`;

const spaced = (n: any): string => (n.nodeType === 3 ? n.data : n.childNodes.map((c: any) => (c.nodeType === 3 ? c.data : ` ${spaced(c)} `)).join(""));
const text = (el: FakeElement | null | undefined) => (el ? spaced(el).replace(/\s+/g, " ").trim() : "");
const sha = (s: string) => createHash("sha256").update(s, "utf8").digest("hex");
const NOW = Math.floor(Date.now() / 1000);

const MAC_ONLY = [
  "atlas_case_mute", "atlas_case_unmute", "atlas_fix_session_open", "atlas_health_retry",
  "set_atlas_auto_investigate", "atlas_investigate", "set_atlas_model", "set_investigator_model",
  "proposal_approve", "proposal_dismiss",
];
const MAC_BUTTONS = /^(Approve|Dismiss|Not now|Apply patch|Finish receipt|Resolved|Investigate|Mute|Mute 30d|Unmute|Open Fix Session|Open Fix Session \(Pre-fill\)|Switch Model|Retry)$/i;

function checkNoMac(root: FakeElement, commands: any[]) {
  assert.deepEqual(commands.filter((c) => MAC_ONLY.includes(c.type)), [], "no Mac-only command sent");
  assert.deepEqual(root.findAll((el) => el.localName === "button" && MAC_BUTTONS.test(el.textContent.trim())).map(text), [], "no Mac-only button rendered");
}

function toastingApp(onRun: (c: any) => any, opts: { phone?: boolean; sections?: Record<string, any> } = {}) {
  const m = makeApp({ onRun, ...opts });
  const toasts: Array<{ text: string; err: boolean }> = [];
  m.app.toast = (t: string, err?: boolean) => void toasts.push({ text: t, err: !!err });
  m.app.run = async (c: object) => {
    const r = await m.app.link.run(c);
    if (!r.ok && r.error !== "needs_confirmation") m.app.toast(r.error || "That did not work", true);
    return r;
  };
  return { ...m, toasts };
}

async function mount(b: Bundle, root: FakeElement, app: any, el: any) {
  b.render(b.h(b.AppCtx.Provider, { value: app }, el), root as unknown as Element);
  await flush();
  await flush();
}

async function withHarness(run: (ctx: { b: Bundle; root: FakeElement }) => Promise<void>) {
  const b = await loadBundle(EXPORTS);
  await withDom(b, async ({ root }) => run({ b, root }));
}

function fakeClock(b: Bundle) {
  const saved = { ...b.overviewClock };
  const timers = new Map<number, { fn: () => void; ms: number }>();
  let next = 1;
  b.overviewClock.set = (fn: () => void, ms: number) => (timers.set(next, { fn, ms }), next++);
  b.overviewClock.clear = (id: number) => void timers.delete(id);
  return {
    pending: () => [...timers.values()].map((t) => t.ms),
    async fire() {
      const [id, t] = [...timers.entries()][0];
      timers.delete(id);
      t.fn();
      await flush();
    },
    restore: () => Object.assign(b.overviewClock, saved),
  };
}

// ---- shared fixtures ----

const RECEIPTS = {
  window_days: 14, verified_count: 2,
  items: [
    { case_id: "case_r1", title: "MCP launch errors", counter_query: "x", baseline_hits: 12, baseline_uses: 20, post_hits: 0, post_uses: 18, verified_ts: NOW - 86400, summary: "verified" },
    { case_id: "case_r2", title: "art-studio skill recovery errors", counter_query: "y", baseline_hits: 7, baseline_uses: 9, post_hits: 1, post_uses: 14, verified_ts: NOW - 2 * 86400, summary: "" },
  ],
};
const PAUSED = {
  harness_health: {
    paused: true, model: "claude-bridge-work/claude-opus-5-5", auth_paused_model: "claude-bridge-work/claude-opus-5-5",
    kind: "auth", reason: "Atlas paused (claude-bridge-work/claude-opus-5-5): 401 Unauthorized: OAuth token expired",
    consecutive_failures: 1, since_ts: NOW - 3 * 3600 - 30,
  },
  receipts: RECEIPTS, verifying: [],
};
const RUNNING = {
  harness_health: { paused: false, model: "m", auth_paused_model: "", kind: "ok", reason: "", consecutive_failures: 0, since_ts: 0 },
  receipts: { window_days: 14, verified_count: 0, items: [] }, verifying: [],
};

const PCASE = {
  case_id: "case_pc_1", status: "change_ready", title: "Adopted custom subagents disappear", severity_tier: 2,
  friction_minutes: 38.4, distinct_root_sessions: 2, distinct_projects: 2,
  evidence_refs: ["sess_8879d3a3aaaaaaaa#14", "sess_941f68ebbbbbbbbb#6"],
  target_kind: "deckhand", target_name: "deckhand", core_stamped: true, unverified_source: false,
  counter_query: "papercut/deckhand:pi-subagents-agents", baseline_hits: 2, baseline_uses: 0, baseline_rate: 0,
  watching: "papercut/deckhand:pi-subagents-agents (baseline: 2 sessions)",
};
const prop = (id: string, kind: string, summary: string, extra: Record<string, unknown> = {}) => ({
  id, kind, signature: "", scope_key: "", scope_projects: "", scope_harnesses: "", scope_models: "", session_id: "",
  summary, why: "", suggested_scope: "", seen_sessions: 1, similar_to: "", conflict_note: "", delivery: "",
  target_file: "", preview: "", capacity_note: "", target_locked: false, created_ts: NOW - 3 * 3600 - 30,
  ...extra,
});
const PROPOSALS = [
  prop("p1", "fix_brief", "Adopted custom subagents disappear from pi-subagents", {
    delivery: "Fix Brief ready: open a pre-filled Fix Session (never auto-submitted). Approve once it is fixed: Deckhand verifies it over 7-14 days and may reopen it.",
    case_id: "case_pc_1", case: PCASE,
    payload: {
      fix_target_kind: "deckhand", fix_target_name: "deckhand", fix_core_stamped: true, fix_unverified_source: false,
      fix_cause: "Deckhand moved blender-artist.md out of ~/.pi/agent/agents/",
      fix_evidence_refs: ["sess_8879d3a3aaaaaaaa#14", "sess_cccccccccccccccc#2"],
      fix_suggested_data: "Load custom roles as well as the 4 built-in ones",
    },
  }),
  prop("p2", "skill_patch", "Add recovery step for blender MCP selector cache mismatch", {
    case: { ...PCASE, case_id: "case_sf", friction_minutes: 24, distinct_root_sessions: 3, distinct_projects: 1, evidence_refs: ["sess_3f21a904dddddddd#9"], watching: "skill_friction/art-studio (baseline: 3 in 7 runs)" },
    payload: { skill_name: "art-studio", skill_op: "append_recovery", skill_patch_text: "## Error Recovery\n- Unresolved MCP selector `blender`: verify live server metadata first.", skill_base_version: 6 },
  }),
  prop("p3", "rule_proposal", "Run the web checks before a PR", {
    payload: { rule_text: "Run `npm run check` in web/ before a PR.", rule_target: "project:AGENTS.md", rule_project_root: "/Users/me/code/app", rule_safety_loosening: true },
  }),
  prop("p4", "triggered_lesson", "Use the Homebrew python for tomllib", {
    payload: { trigger_kind: "err_sig", trigger_key: "ModuleNotFoundError: tomllib", mem_text: "Put /opt/homebrew/bin first on PATH.", project_tag: "deckhand" },
  }),
  prop("p5", "hygiene_cleanup", "Archive 2 of 5 stale notes", {
    payload: { cleanup_op: "archive_stale", cleanup_preview: "2 notes nobody recalled in 90 days", cleanup_items: ["archive:mem_b2:1:notes/old.md", "skill:old-helper:4:"] },
  }),
  prop("p6", "subagent_profile", "Update reviewer profile", { profile_slug: "reviewer", target_file: "~/.pi/agent/agents/reviewer.md" }),
  prop("p7", "memory", "Prefer rg over grep", { mem_text: "Prefer rg", mem_target: "memory", target_file: "MEMORY.md", preview: "+ Prefer rg over grep" }),
];

const caseRow = (extra: Record<string, unknown>) => ({
  case_id: "case_x", source_kind: "papercut", severity_tier: 2, status: "observed", title: "", summary: "", cause: "",
  target_kind: "", target_name: "", counter_query: "", normalizer_ver: 1, baseline_hits: 0, baseline_uses: 0,
  baseline_rate: 0, current_hits: 0, current_uses: 0, current_rate: 0, friction_minutes: 0, distinct_root_sessions: 0,
  distinct_projects: 0, root_session_keys: [], evidence_refs: [], origin_project_id: 0, core_stamped: true,
  unverified_source: false, muted: false, last_seen_ts: NOW - 7200, ...extra,
});
const CASES = [
  caseRow({
    case_id: "case_brk", severity_tier: 1, source_kind: "tool_problem", title: "MCP server failed to launch",
    counter_query: "detector=recurring_failure;key=mcp:launch", target_kind: "tool", target_name: "mcp",
    friction_minutes: 40, distinct_root_sessions: 4, distinct_projects: 2, evidence_refs: ["sess_aaaaaaaaaaaaaaaa#3"],
    baseline_hits: 5, baseline_uses: 40, last_finding_summary: "The MCP binary moved", last_confidence: "high",
    last_investigated_ts: NOW - 86400 - 30, core_stamped: false,
  }),
  caseRow({ case_id: "case_pc", title: "Adopted custom subagents disappear", target_kind: "deckhand", target_name: "deckhand", cause: "Moved out of the agents folder", distinct_root_sessions: 2, friction_minutes: 38 }),
  caseRow({ case_id: "case_un", severity_tier: 3, title: "A report from a tab", target_kind: "deckhand", target_name: "deckhand", core_stamped: false, unverified_source: true }),
  caseRow({ case_id: "case_poll", source_kind: "tool_problem", title: "sleep-poll in CI", counter_query: "detector=polling_loop;key=bash:sleep 5", target_kind: "tool", target_name: "bash", core_stamped: false }),
  caseRow({ case_id: "case_poll9", source_kind: "tool_problem", title: "sleep 9 in deploy", counter_query: "detector=polling_loop;key=bash:sleep 9", target_kind: "tool", target_name: "bash", core_stamped: false }),
  caseRow({ case_id: "case_corr", source_kind: "recurring_correction", title: "Asked twice to use rg", core_stamped: false }),
  caseRow({ case_id: "case_m", title: "A muted thing", muted: true, mute_expires_ts: NOW + 12 * 86400 - 60, mute_reason: "noisy while migrating" }),
  caseRow({ case_id: "case_inv", title: "Being looked at", status: "investigating", investigate_started_ts: NOW - 120 }),
  caseRow({ case_id: "case_app", title: "A fix landed", status: "applied" }),
  caseRow({ case_id: "case_sweep", title: "A fix past its deadline", status: "applied" }),
  caseRow({ case_id: "case_ver", title: "MCP launch errors", status: "verified", verified_summary: "12 → 0 over 18 runs" }),
  caseRow({ case_id: "case_ret", title: "Gone quiet", status: "resolved", auto_retired_ts: NOW - 86400 }),
];
const VERIFYING = [
  { case_id: "case_app", title: "A fix landed", applied_ts: NOW - 86400, days_left: 6, awaiting_sweep: false },
  { case_id: "case_sweep", title: "A fix past its deadline", applied_ts: NOW - 20 * 86400, days_left: 0, awaiting_sweep: true },
];
const CASES_LIST = { count: CASES.length, total: CASES.length, muted_count: 1, cases: CASES, verifying: VERIFYING, receipts: RECEIPTS };
const READY = caseRow({ case_id: "ready", status: "change_ready", linked_proposal_id: "p1", target_kind: "deckhand" });
const JOINED = { ...PCASE, case_id: "ready", links_proposal: true };
const LINKED = prop("p1", "memory", "Same", { case_id: "ready", case: JOINED, preview: "exact body" });

const card = (root: FakeElement, id: string) => root.find((el) => el.getAttribute("data-case") === id)!;
const kindCard = (root: FakeElement, kind: string) => root.find((el) => el.getAttribute("data-kind") === kind)!;
const finding = (overrides: object = {}) => ({
  id: "f_0123456789ab", v: 2, case_id: "case_pc", title: "Retry loop", group: "active", status: "found",
  actions: ["later", "not_this"], cause: "Timed out", change: "Back off", repo: "tools", attempts: [],
  target: { key: "poll:build", filters: { harness: "pi", role: "worker" }, tools: ["build"] }, ...overrides,
});
const mkPrAttempt = (n: number, prNum: number, head: string, add = 5, del = 1, ci = "success", review = "approve") => ({
  n, pr: { number: prNum, url: `https://github.com/acme/tools/pull/${prNum}`, head_sha: head, size_known: true, additions: add, deletions: del, ci, review },
  live: {}, outcome: { verdicts: [] },
});
const mkPreview = (over: Record<string, any> = {}) => ({
  outcome: "preview_ready", continue_on_mac: false, merge_token: "0123456789abcdef",
  repo: "acme/tools", pr_number: 11, pr_url: "https://github.com/acme/tools/pull/11",
  base_ref: "main", base_sha: "a".repeat(40), head_sha: "b".repeat(40),
  additions: 5, deletions: 1, files: ["src/a.odin"], ci_state: "success", review_decision: "approve",
  ...over,
});
const deckSections = { web: { watch: [], deck: [] } };

// ---- fakedom inspection & pure harness helpers ----

test("fakedom inspection stays shallow and harness helpers match core/window contracts", async () => {
  await withHarness(async ({ b, root }) => {
    const { app } = toastingApp((c) => (c.type === "proposal_list" ? { ok: true, data: { count: PROPOSALS.length, proposals: PROPOSALS } } : { ok: true, data: RUNNING }));
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "inbox" }));
    const c = kindCard(root, "skill_patch");
    const lines = inspect(c, { compact: false, customInspect: false, depth: 1000, maxArrayLength: Infinity, showHidden: false, showProxy: false, sorted: true, getters: true }).split("\n").length;
    assert.ok(lines < 200, `a card inspects to ${lines} lines`);
    const t0 = Date.now();
    assert.throws(() => assert.equal(c, null));
    assert.ok(Date.now() - t0 < 1000);

    const { H } = b;
    for (const [st, open, muted] of [
      ["observed", "main", "muted"], ["investigating", "main", "muted"], ["change_ready", "main", "muted"],
      ["applied", "main", "muted"], ["no_effect", "main", "muted"], ["regressed", "main", "muted"],
      ["inconclusive", "main", "muted"], ["resolved", "closed", "closed"], ["verified", "closed", "closed"],
      ["unverifiable", "closed", "closed"],
    ] as const) {
      assert.equal(H.caseSection({ status: st, muted: false }), open, st);
      assert.equal(H.caseSection({ status: st, muted: true }), muted, `${st} muted`);
    }
    for (const [st, chip] of [
      ["investigating", "Investigating…"], ["observed", ""], ["change_ready", "Fix waiting in Inbox"],
      ["no_effect", "Fix had no effect"], ["regressed", "Came back after fix"], ["inconclusive", "Inconclusive"], ["applied", "Verifying"],
    ]) assert.equal(H.caseStatusChip({ case_id: "a", status: st }), chip, st);
    assert.equal(H.caseStatusChip({ case_id: "a", status: "applied" }, [{ case_id: "a", title: "", applied_ts: 0, days_left: 3, awaiting_sweep: false }]), "Verifying (3d left)");
    assert.equal(H.caseStatusChip({ case_id: "a", status: "applied" }, [{ case_id: "a", title: "", applied_ts: 0, days_left: 0, awaiting_sweep: true }]), "Verifying (awaiting check)");
    assert.equal(H.caseStatusChip({ case_id: "a", status: "applied" }, [{ case_id: "a", title: "", applied_ts: 0, days_left: -2, awaiting_sweep: false }]), "Verifying (0d left)");
    assert.equal(H.closedStatusLabel({ status: "resolved", auto_retired_ts: 5 }), "Auto-retired");
    assert.equal(H.closedStatusLabel({ status: "resolved" }), "Resolved");

    for (const s of ["", "abc", "a".repeat(55), "a".repeat(64), "x".repeat(300), "polling_loop\u0000bash:sleep 5 é 🚀"]) assert.equal(H.sha256Hex(s), sha(s));
    assert.equal(H.problemIdHash("polling_loop", "bash:sleep 5"), sha("polling_loop\u0000bash:sleep 5").slice(0, 12));
    assert.deepEqual(H.caseDetector({ source_kind: "tool_problem", counter_query: "detector=polling_loop;key=a;key=b" }), { detector: "polling_loop", key: "a;key=b" });
    assert.equal(H.caseDetector({ source_kind: "papercut", counter_query: "detector=x;key=y" }), null);

    const v = (days_left: number, awaiting_sweep = false) => ({ case_id: "a", title: "", applied_ts: 0, days_left, awaiting_sweep });
    for (const [list, want] of [
      [[], "Nothing needs you"],
      [[v(5), v(9)], "Nothing needs you · 2 fixes being verified (5d left)"],
      [[v(9), v(4)], "Nothing needs you · 2 fixes being verified (4d left)"],
      [[v(0, true), v(6)], "Nothing needs you · 2 fixes being verified (6d left)"],
      [[v(3), v(0)], "Nothing needs you · 2 fixes being verified (due today)"],
      [[v(0, true)], "Nothing needs you · 1 fix being verified (awaiting next sync)"],
    ] as const) assert.equal(H.verifyingHeadline(list), want);
    assert.deepEqual([H.verifyingWhen(v(0)), H.verifyingWhen(v(4)), H.verifyingWhen(v(4, true))], ["due today", "4d left", "awaiting next sync"]);

    for (const [arg, want] of [
      [{ friction_minutes: 38.4, distinct_root_sessions: 2, distinct_projects: 2 }, "38 min across 2 sessions (2 repos)"],
      [{ friction_minutes: 1, distinct_root_sessions: 1, distinct_projects: 1 }, "1 min across 1 session"],
      [{ friction_minutes: 0.4, distinct_root_sessions: 1, distinct_projects: 0 }, "under 1 min across 1 session"],
      [{ friction_minutes: 150, distinct_root_sessions: 3, distinct_projects: 0 }, "2.5 h across 3 sessions"],
    ] as const) assert.equal(H.reachLine(arg), want);
    const withCase = (friction_minutes: number, distinct_root_sessions: number, distinct_projects = 1) => ({ kind: "x", seen_sessions: 4, case: { case_id: "c", friction_minutes, distinct_root_sessions, distinct_projects } }) as any;
    assert.equal(H.proposalCost(withCase(24, 3)), "24 min across 3 sessions");
    assert.equal(H.proposalCost(withCase(0.5, 0)), "under 1 min");
    assert.equal(H.proposalCost(withCase(0, 2, 3)), "seen in 2 sessions (3 repos)");
    assert.equal(H.proposalCost({ kind: "x", seen_sessions: 3 } as any), "came up in 3 sessions");
    assert.equal(H.proposalCost({ kind: "x", seen_sessions: 1 } as any), "");

    for (const [k, pat, want] of [
      ["err_sig", "ModuleNotFoundError: tomllib", "Shown when an error matches ModuleNotFoundError: tomllib:"],
      ["op_class", " git push ", "Shown when a command matches git push:"],
      ["path_glob", "web/**/*.ts", "Shown when a file matches web/**/*.ts:"],
      ["op_class", "", "Shown when a command matches:"],
    ]) assert.equal(H.triggerLine(k, pat), want);

    for (const [raw, want] of [
      ["file::0:MEMORY.md", "In MEMORY.md:"], ["file::0:", ""],
      ["keep:mem_a1:3:MEMORY.md", "Keep note ^mem_a1 (the copy that stays)"],
      ["archive:mem_b2:1:mem_a1", "Archive note ^mem_b2 (a copy of ^mem_a1)"],
      ["archive:mem_b2:1:notes/old.md", "Archive note ^mem_b2 (notes/old.md)"],
      ["archive:mem_b2:1:", "Archive note ^mem_b2"],
      ["promote:mem_c3:2:user", "Move note ^mem_c3 to USER.md (read every session)"],
      ["promote:mem_d4:2:memory", "Move note ^mem_d4 to MEMORY.md (read every session)"],
      ["promote:mem_d4:2:", "Move note ^mem_d4 to every session"],
      ["skill:old-helper:4:", "Archive unused skill old-helper"],
      ["later:x:1:y", "later x"], ["odd", "odd"],
    ]) assert.equal(H.cleanupItemLine(raw), want, raw);
    assert.deepEqual(["dedup_merge", "archive_stale", "migrate_recall"].map(H.cleanupOpLabel), ["duplicate notes", "unused notes and skills", "Recall notes"]);

    const t = 1_000_000;
    for (const [exp, want] of [[0, "Muted"], [t + 3600, "Muted for less than a day more"], [t - 60, "Muted for less than a day more"], [t + 86400, "Muted for 1 more day"], [t + 86401, "Muted for 2 more days"]] as const) {
      assert.equal(H.muteEndsLine({ mute_expires_ts: exp } as any, t), want);
    }
    assert.equal(H.healthReason("Atlas paused (p/m (beta)): auth error"), "auth error");
    assert.equal(H.healthReason("Atlas paused (p/m): repeated failures"), "repeated failures");
    assert.equal(H.healthReason("provider down"), "provider down");
    assert.equal(H.healthHeadline(undefined, "anthropic/m"), "Auth expired on anthropic/m");
    assert.equal(H.healthHeadline({ kind: "failures", model: "p/m" }), "Repeated failures on p/m");
  });
});

// ---- Pinned: Harness Health, Receipts, live re-reads, retry backoff, shared overview ----

test("Pinned: layout, states, live Main store/reconnect re-reads, retry backoff, and shared Refresh with Inbox/Cases", async () => {
  // 1. Phone drawer: paused banner + Receipts above body on every tab.
  await withHarness(async ({ b, root }) => {
    const { app, commands, toasts } = toastingApp((c) => (c.type === "atlas_overview" ? { ok: true, data: PAUSED } : { ok: true, data: {} }), { phone: true });
    await mount(b, root, app, b.h(b.AtlasPage, { phone: true }));
    assert.deepEqual(commands, [{ type: "atlas_overview" }]);
    const page = root.one("atlas-page")!;
    const kids = page.childNodes.filter((n: any) => n.nodeType === 1) as FakeElement[];
    assert.deepEqual(kids.map((k) => (k.hasClass("atlas-page-head") ? "head" : k.hasClass("atlas-pinned") ? "pinned" : k.hasClass("atlas-page-body") ? "body" : "?")), ["head", "pinned", "body"]);
    assert.equal(root.one("atlas-health")!.getAttribute("role"), "status");
    assert.equal(text(root.one("atlas-health")), "⚠ Atlas paused · Auth expired on claude-bridge-work/claude-opus-5-5 401 Unauthorized: OAuth token expired · paused 3h ago Switch model or retry at your Mac");
    assert.equal(text(root.one("atlas-receipts")), "✓ Receipts (last 14d): 2 fixes verified MCP launch errors 12 → 0 (18 runs) art-studio skill recovery errors 7 → 1 (14 runs)");
    page.find((el) => el.getAttribute("role") === "tab" && text(el).startsWith("Insights"))!.click();
    await flush();
    assert.ok(root.one("atlas-health") && root.one("atlas-receipts"));
    checkNoMac(root, commands);
    assert.deepEqual(toasts, []);
  });

  // 2. Running empty, legacy auth_paused_model, and inline error without toast.
  await withHarness(async ({ b, root }) => {
    let answer: any = { ok: true, data: RUNNING };
    const { app, toasts } = toastingApp(() => answer);
    await mount(b, root, app, b.h(b.AtlasPinned, {}));
    assert.equal(root.one("atlas-pinned"), null);
    b.render(null, root as unknown as Element);
    answer = { ok: true, data: { auth_paused_model: "anthropic/m", receipts: { items: [] } } };
    await mount(b, root, app, b.h(b.AtlasPinned, {}));
    assert.match(text(root.one("atlas-health")), /Atlas paused · Auth expired on anthropic\/m Switch model or retry at your Mac/);
    assert.equal(root.one("atlas-receipts"), null);
    b.render(null, root as unknown as Element);
    answer = { ok: false, error: "core busy" };
    await mount(b, root, app, b.h(b.AtlasPinned, {}));
    assert.equal(root.one("atlas-health"), null);
    assert.equal(text(root.one("atlas-warn-line")), "Atlas's status: core busy");
    assert.deepEqual(toasts, []);
  });

  // 3. Mounted Main re-reads on view pause/clear/provider-error and reconnect (never on unrelated delta or while down).
  await withHarness(async ({ b, root }) => {
    let answer: any = { ok: true, data: RUNNING };
    const layout = { left_open: false, right_open: false, left_width: 300, right_width: 320, left_tab: "sessions", collapsed: [] };
    const { app, store, commands } = toastingApp((c) => (c.type === "atlas_overview" ? answer : { ok: true, data: {} }), {
      sections: {
        sessions: { open_sessions: [{ id: 100, machine: 0, agent: "pi", pi_session_id: "h", project_id: 0, cwd: "/h", active_tab: 99, home: true, title: "Atlas" }], current_session: 100, home: 100 },
        "tabs:100": [], view: { layout },
      },
    });
    const reads = () => commands.filter((c) => c.type === "atlas_overview").length;
    const setView = async (v: Record<string, unknown>) => {
      store.applyDelta({ version: store.version + 1, sections: { view: { layout, ...v } } } as any);
      await flush();
    };
    app.route = { screen: "session", session: 100, project: 0 };
    await mount(b, root, app, b.h(b.Main, {}));
    assert.ok(root.one("phone-screen") && root.one("atlas-pinned") === null && reads() === 1);

    answer = { ok: true, data: PAUSED };
    await setView({ auth_paused_model: "claude-bridge-work/claude-opus-5-5" });
    assert.equal(reads(), 2);
    assert.match(text(root.one("atlas-health")), /Atlas paused · Auth expired on claude-bridge-work\/claude-opus-5-5/);

    store.applyDelta({ version: store.version + 1, sections: { settings: { settings: { agent_name: "Atlas" } } } } as any);
    await flush();
    assert.equal(reads(), 2, "unrelated delta does not re-read");

    answer = { ok: true, data: RUNNING };
    await setView({});
    assert.equal(reads(), 3);
    assert.equal(root.one("atlas-health"), null);

    answer = { ok: true, data: { ...RUNNING, harness_health: { ...RUNNING.harness_health, paused: true, kind: "provider", model: "p/m", reason: "provider overloaded" } } };
    await setView({ review_provider_error: "provider overloaded" });
    assert.match(text(root.one("atlas-health")), /Provider error on p\/m provider overloaded/);

    answer = { ok: true, data: RUNNING };
    const before = reads();
    (app.link as any).up = false;
    store.applyDelta({ version: store.version + 1, sections: {} } as any);
    await flush();
    assert.equal(reads(), before);
    (app.link as any).up = true;
    (app.link as any).serial++;
    store.applyDelta({ version: store.version + 1, sections: {} } as any);
    await flush();
    assert.equal(reads(), before + 1);
    assert.equal(root.all("atlas-pinned").length, 0);
  });

  // 4. Retry backoff [3, 10, 30, 60, 60]s + visibilitychange + recovery + unmount cancellation.
  const b = await loadBundle(EXPORTS);
  const clock = fakeClock(b);
  try {
    assert.deepEqual([...b.OVERVIEW_RETRY_MS, b.OVERVIEW_SLOW_RETRY_MS], [3000, 10000, 30000, 60000]);
    await withDom(b, async ({ root }) => {
      let fails = 100;
      const { app, commands, toasts } = toastingApp(() => (fails-- > 0 ? { ok: false, error: "core busy" } : { ok: true, data: RUNNING }));
      await mount(b, root, app, b.h(b.AtlasPinned, {}));
      assert.equal(text(root.one("atlas-warn-line")), "Atlas's status: core busy");
      const waits: number[] = [];
      for (let i = 0; i < 5; i++) { waits.push(...clock.pending()); await clock.fire(); }
      assert.deepEqual(waits, [3000, 10000, 30000, 60000, 60000]);
      assert.equal(commands.length, 6);
      assert.deepEqual(clock.pending(), [60000]);

      const doc = (globalThis as any).document;
      doc.visibilityState = "visible";
      doc.dispatchEvent(new FakeEvent("visibilitychange"));
      await flush();
      assert.deepEqual([commands.length, clock.pending().length], [7, 1]);

      fails = 0;
      await clock.fire();
      assert.deepEqual([commands.length, root.one("atlas-pinned"), clock.pending()], [8, null, []]);
      doc.dispatchEvent(new FakeEvent("visibilitychange"));
      await flush();
      assert.equal(commands.length, 8);

      fails = 100;
      (app.link as any).serial++;
      app.store.applyDelta({ version: app.store.version + 1, sections: {} } as any);
      await flush();
      assert.equal(clock.pending().length, 1);
      b.render(null, root as unknown as Element);
      assert.deepEqual(clock.pending(), []);
      doc.dispatchEvent(new FakeEvent("visibilitychange"));
      await flush();
      assert.equal(commands.length, 9);
      assert.deepEqual(toasts, []);
    });
  } finally {
    clock.restore();
  }

  // 5. Shared overview read between Pinned + Inbox/Cases, single error line, Refresh triggers strip re-read.
  await withHarness(async ({ b: bun, root }) => {
    let answer: any = { ok: true, data: RUNNING };
    const { app, commands, toasts } = toastingApp((c) => (c.type === "atlas_overview" ? answer : c.type === "proposal_list" ? { ok: true, data: { count: 0, proposals: [] } } : { ok: true, data: {} }), {
      sections: { settings: { settings: { atlas_learns: true } } },
    });
    const reads = () => commands.filter((c) => c.type === "atlas_overview").length;
    await mount(bun, root, app, bun.h("div", {}, bun.h(bun.AtlasPinned, {}), bun.h(bun.AtlasViewPanel, { view: "inbox" })));
    assert.equal(reads(), 1);
    root.button("Refresh")!.click();
    await flush();
    assert.equal(reads(), 2);
    answer = { ok: false, error: "overview timed out" };
    root.button("Refresh")!.click();
    await flush();
    assert.equal(reads(), 3);
    assert.deepEqual(root.all("atlas-warn-line").map(text), ["Atlas's status: overview timed out"]);
    assert.equal(root.one("atlas-empty-card"), null);
    assert.deepEqual(toasts, []);
  });

  for (const view of ["inbox", "insights"]) {
    await withHarness(async ({ b: bun, root }) => {
      let answer: any = { ok: true, data: RUNNING };
      const { app, commands } = toastingApp((c) =>
        c.type === "atlas_overview" ? answer : c.type === "proposal_list" ? { ok: true, data: { count: 0, proposals: [] } } : c.type === "atlas_cases_list" ? { ok: true, data: { ...CASES_LIST, cases: [] } } : { ok: true, data: {} },
      );
      await mount(bun, root, app, bun.h("div", {}, bun.h(bun.AtlasPinned, {}), bun.h(bun.AtlasViewPanel, { view })));
      assert.equal(root.one("atlas-health"), null);
      answer = { ok: true, data: PAUSED };
      const before = commands.filter((c) => c.type === "atlas_overview").length;
      root.button("Refresh")!.click();
      await flush();
      assert.ok(commands.filter((c) => c.type === "atlas_overview").length >= before + 1 && root.one("atlas-health"));
    });
  }
});

// ---- Inbox: all 7 kinds, phone note, empty states, failures, skill patches, rules, fix brief verification ----

test("Inbox: all 7 card shapes, phone Take Back note, honest empty states, and load/overview failures", async () => {
  await withHarness(async ({ b, root }) => {
    const { app, commands, toasts } = toastingApp((c) =>
      c.type === "proposal_list" ? { ok: true, data: { count: PROPOSALS.length, proposals: PROPOSALS } } : c.type === "atlas_overview" ? { ok: true, data: { ...RUNNING, total_pending: 7 } } : { ok: true, data: {} },
    );
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "inbox" }));
    assert.deepEqual(commands.map((c) => c.type).sort(), ["atlas_overview", "proposal_list"]);
    assert.deepEqual(commands.find((c) => c.type === "proposal_list"), { type: "proposal_list", brief: true });

    const fix = kindCard(root, "fix_brief");
    assert.equal(text(fix.one("atlas-card-row")), "Fix brief deckhand · 38 min across 2 sessions (2 repos) 3h ago");
    assert.match(text(fix), /Adopted custom subagents disappear from pi-subagents Cause: Deckhand moved blender-artist\.md out of ~\/\.pi\/agent\/agents\//);
    assert.match(text(fix), /Suggested fix \(from the investigation, not verified\): Load custom roles/);
    assert.deepEqual(fix.all("atlas-ref").map(text), ["sess_8879d3a3aaaaaaaa#14", "sess_941f68ebbbbbbbbb#6", "sess_cccccccccccccccc#2"]);
    assert.match(text(fix), /Watching: papercut\/deckhand:pi-subagents-agents \(baseline: 2 sessions\)/);
    assert.equal(text(fix).split("Approve once it is fixed: Deckhand verifies it over 7-14 days and may reopen it.").length - 1, 1);
    assert.match(text(fix), /Fix Brief ready: open a pre-filled Fix Session \(never auto-submitted\)\./);
    assert.deepEqual(fix.all("atlas-mac-note").map(text), ["Approve or dismiss at your Mac", "· Fix Session: at your Mac"]);
    assert.equal(fix.button("Details"), null);

    const sp = kindCard(root, "skill_patch");
    assert.match(text(sp.one("atlas-card-row")), /^Skill patch art-studio \(v6 → v7\) · 24 min across 3 sessions 3h ago$/);
    assert.deepEqual(sp.all("atlas-diff-add").map(text), ["+ ## Error Recovery", "+ - Unresolved MCP selector `blender`: verify live server metadata first."]);
    assert.match(text(sp), /Evidence: sess_3f21a904dddddddd#9 Watching: skill_friction\/art-studio \(baseline: 3 in 7 runs\)/);

    const rule = kindCard(root, "rule_proposal");
    assert.match(text(rule), /^Rule app\/AGENTS\.md 3h ago Run the web checks before a PR ⚠ Loosens a safety rule \+ Run `npm run check` in web\/ before a PR\./);
    assert.ok(rule.hasClass("warn"));

    assert.match(text(kindCard(root, "triggered_lesson")), /^Triggered lesson deckhand 3h ago Use the Homebrew python for tomllib Shown when an error matches ModuleNotFoundError: tomllib: \+ Put \/opt\/homebrew\/bin first on PATH\./);
    const hyg = kindCard(root, "hygiene_cleanup");
    assert.match(text(hyg), /^Hygiene cleanup unused notes and skills 3h ago Archive 2 of 5 stale notes Weekly curator hygiene cleanup was retired\. Dismiss this proposal\. 2 notes nobody recalled in 90 days/);
    assert.deepEqual(hyg.all("atlas-cleanup-list")[0].findAll((el) => el.localName === "li").map(text), ["Archive note ^mem_b2 (notes/old.md)", "Archive unused skill old-helper"]);
    assert.deepEqual(hyg.all("atlas-mac-note").map(text), ["Dismiss at your Mac"]);
    assert.match(text(kindCard(root, "subagent_profile").one("atlas-card-row")), /^Subagent profile reviewer 3h ago$/);

    const mem = kindCard(root, "memory");
    assert.match(text(mem.one("atlas-card-row")), /^Memory note MEMORY\.md 3h ago$/);
    mem.button("Details")!.click();
    await flush();
    assert.equal(mem.button("Hide details")!.getAttribute("aria-expanded"), "true");
    assert.match(text(mem), /Text added to MEMORY\.md: \+ Prefer rg over grep/);
    assert.equal(root.all("atlas-mac-note").length, PROPOSALS.length + 1);
    checkNoMac(root, commands);
    assert.deepEqual(toasts, []);
  });

  // Phone Take Back note (normal card + retired hygiene_cleanup card).
  await withHarness(async ({ b, root }) => {
    const { app } = toastingApp((c) => (c.type === "proposal_list" ? { ok: true, data: { count: 1, proposals: [PROPOSALS[0]] } } : { ok: true, data: RUNNING }), { phone: true });
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "inbox", phone: true }));
    assert.equal(text(root.one("atlas-mac-note")), "Approve or dismiss at your Mac (Take Back first)");
  });
  await withHarness(async ({ b, root }) => {
    const hygProp = PROPOSALS.find((p) => p.kind === "hygiene_cleanup")!;
    const { app } = toastingApp((c) => (c.type === "proposal_list" ? { ok: true, data: { count: 1, proposals: [hygProp] } } : { ok: true, data: RUNNING }), { phone: true });
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "inbox", phone: true }));
    assert.equal(text(root.one("atlas-mac-note")), "Dismiss at your Mac (Take Back first)");
  });

  // Honest empty states + overview failure + list refresh failure.
  const verifying = [
    { case_id: "c1", title: "MCP launch errors", applied_ts: NOW - 9 * 86400, days_left: 5, awaiting_sweep: false },
    { case_id: "c2", title: "Skill friction in art-studio", applied_ts: NOW - 86400, days_left: 13, awaiting_sweep: false },
  ];
  for (const [list, head, rows] of [
    [verifying, "Nothing needs you · 2 fixes being verified (5d left)", ["MCP launch errors · 5d left", "Skill friction in art-studio · 13d left"]],
    [[{ ...verifying[0], days_left: 0, awaiting_sweep: true }], "Nothing needs you · 1 fix being verified (awaiting next sync)", ["MCP launch errors · awaiting next sync"]],
    [[], "Nothing needs you", []],
  ] as const) {
    await withHarness(async ({ b, root }) => {
      const { app } = toastingApp((c) => (c.type === "proposal_list" ? { ok: true, data: { count: 0, proposals: [] } } : { ok: true, data: { ...RUNNING, total_pending: 0, verifying: list } }), { sections: { settings: { settings: { atlas_learns: true } } } });
      await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "inbox" }));
      const empty = root.one("atlas-empty-card")!;
      assert.equal(text(empty.find((el) => el.localName === "strong")), head);
      assert.deepEqual(empty.findAll((el) => el.localName === "li").map(text), rows);
    });
  }

  await withHarness(async ({ b, root }) => {
    let fail = false;
    const { app, toasts } = toastingApp((c) => (c.type === "proposal_list" ? (fail ? { ok: false, error: "proposals unreadable" } : { ok: true, data: { count: 1, proposals: [PROPOSALS[0]] } }) : { ok: true, data: RUNNING }));
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "inbox" }));
    assert.ok(kindCard(root, "fix_brief"));
    fail = true;
    root.button("Refresh")!.click();
    await flush();
    assert.equal(kindCard(root, "fix_brief"), null);
    assert.equal(root.one("atlas-empty-card"), null);
    assert.equal(text(root.one("atlas-warn-line")), "proposals unreadable");
    assert.deepEqual(toasts, []);
  });

  await withHarness(async ({ b, root }) => {
    const { app, toasts } = toastingApp((c) => (c.type === "proposal_list" ? { ok: true, data: { count: 0, proposals: [] } } : { ok: false, error: "overview timed out" }), { sections: { settings: { settings: { atlas_learns: true } } } });
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "inbox" }));
    assert.equal(text(root.one("atlas-warn-line")), "Atlas's status: overview timed out");
    assert.equal(root.one("atlas-empty-card"), null);
    assert.doesNotMatch(text(root), /Nothing needs you/);
    assert.deepEqual(toasts, []);
  });
});

test("Inbox edge cards: skill_patch/legacy skill warnings, stale rule + unknown kind, fix_brief Unverified source", async () => {
  // 1. Skill patches & legacy skill edits.
  const sp = (id: string, extra: Record<string, unknown>) =>
    prop(id, "skill_patch", `Patch ${id}`, {
      delivery: "If you turn this on: appends an error recovery bullet to art-studio (v6).",
      payload: { skill_name: "art-studio", skill_op: "append_recovery", skill_patch_text: "- verify live server metadata first", skill_base_version: 6 },
      current_body_hash: "h", patch_diff: ["  ## Error Recovery", "+ - verify live server metadata first"], ...extra,
    });
  const patches = [
    sp("err", { stale: true, patch_error: 'Target skill "art-studio" is archived and cannot be patched.', conflict_note: 'Target skill "art-studio" is archived and cannot be patched.', patch_diff: [], current_body_hash: "" }),
    sp("stale", { stale: true }),
    sp("locked", { stale: true, skill_locked: true, target_locked: true }),
    sp("mine", { skill_created_by: "user" }),
    prop("old-stale", "skill", "Patch old-stale", { skill_name: "art-studio", skill_op: "append_recovery", current_body_hash: "h", stale: true, patch_diff: ["+ - a line"] }),
    prop("old-locked", "skill", "Patch old-locked", { skill_name: "art-studio", skill_op: "append_recovery", skill_locked: true, stale: true, skill_created_by: "user", patch_diff: ["+ - a line"] }),
  ];
  await withHarness(async ({ b, root }) => {
    const { app } = toastingApp((c) => (c.type === "proposal_list" ? { ok: true, data: { count: patches.length, proposals: patches } } : { ok: true, data: RUNNING }));
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "inbox" }));
    const byTitle = (t: string) => root.all("atlas-card").find((c) => text(c).includes(`Patch ${t}`))!;

    const err = byTitle("err");
    assert.ok(err.hasClass("warn") && err.one("atlas-diff-box") === null);
    assert.equal(err.all("atlas-warn-line").map(text).join(" | "), '⚠ Target skill "art-studio" is archived and cannot be patched.');
    assert.doesNotMatch(text(err), /The skill changed since/);
    assert.match(text(byTitle("stale")), /The skill changed since this was proposed: the diff is against its current text\. ## Error Recovery \+ - verify/);
    assert.deepEqual(byTitle("stale").all("atlas-diff-add").map(text), ["+ - verify live server metadata first"]);
    assert.match(text(byTitle("locked")), /⚠ This skill is locked: unlock it before applying the patch\. The skill changed since this was proposed/);
    assert.match(text(byTitle("mine")), /You wrote this skill\..*art-studio \(v6 → v7\)|art-studio \(v6 → v7\).*You wrote this skill\./);
    assert.match(text(byTitle("old-stale")), /Skill updated since proposed — showing fresh diff against current body\./);
    const oldLocked = text(byTitle("old-locked"));
    assert.match(oldLocked, /You wrote this skill ⚠ Skill "art-studio" is locked — unlock it before applying this edit/);
    assert.doesNotMatch(oldLocked, /showing fresh diff/);
  });

  // 2. Stale rules & unknown future_kind.
  const rulesAndFuture = [
    prop("r1", "rule_proposal", "Run the web checks before a PR", { stale: true, delivery: "Rule proposal rp_7 is already approved.", conflict_note: 'Referenced rule proposal "rp_7" is already approved.', payload: { rule_text: "Run `npm run check` in web/ before a PR.", rule_target: "project:AGENTS.md", rule_id: "rp_7" } }),
    prop("r2", "rule_proposal", "A rule with no reason", { stale: true, payload: { rule_text: "x", rule_target: "AGENTS.md" } }),
    prop("u1", "future_kind", "Something a newer core proposes", { delivery: "If you turn this on: does a new thing.", target_file: "notes/new.md", preview: "+ a new line" }),
  ];
  await withHarness(async ({ b, root }) => {
    const { app, commands } = toastingApp((c) => (c.type === "proposal_list" ? { ok: true, data: { count: rulesAndFuture.length, proposals: rulesAndFuture } } : { ok: true, data: RUNNING }));
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "inbox" }));
    const r1 = kindCard(root, "rule_proposal");
    assert.ok(r1.hasClass("warn"));
    assert.match(text(r1), /Rule proposal rp_7 is already approved\. ⚠ Referenced rule proposal "rp_7" is already approved\./);
    assert.equal(text(r1.one("atlas-diff-box")), "+ Run `npm run check` in web/ before a PR.");
    assert.match(text(root.all("atlas-card").find((el) => text(el).includes("A rule with no reason"))), /^Rule global AGENTS\.md 3h ago A rule with no reason ⚠ This rule proposal is no longer pending\./);
    const u = kindCard(root, "future_kind");
    assert.equal(text(u.one("atlas-card-row")), "future_kind notes/new.md 3h ago");
    assert.match(text(u), /Something a newer core proposes If you turn this on: does a new thing\. Approve or dismiss at your Mac Details/);
    u.button("Details")!.click();
    await flush();
    assert.match(text(u), /\+ a new line/);
    checkNoMac(root, commands);
  });

  // 3. Fix brief Unverified source only for unverified Case, not every unstamped detector Case.
  const brief = (id: string, kase: Record<string, unknown>, stamped: boolean) =>
    prop(id, "fix_brief", `Brief ${id}`, { case_id: kase.case_id, case: { ...PCASE, ...kase }, payload: { fix_target_kind: "deckhand", fix_target_name: "deckhand", fix_core_stamped: stamped, fix_unverified_source: !stamped } });
  const briefs = [
    brief("det", { case_id: "case_det", core_stamped: false, unverified_source: false }, false),
    brief("pc", { case_id: "case_pc_un", core_stamped: false, unverified_source: true }, false),
    brief("ok", { case_id: "case_ok", core_stamped: true, unverified_source: false }, true),
  ];
  await withHarness(async ({ b, root }) => {
    const { app, commands } = toastingApp((c) => (c.type === "proposal_list" ? { ok: true, data: { count: briefs.length, proposals: briefs } } : { ok: true, data: RUNNING }));
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "inbox" }));
    const byTitle = (t: string) => root.all("atlas-card").find((el) => text(el).includes(`Brief ${t}`))!;
    assert.doesNotMatch(text(byTitle("det")), /Unverified source/);
    assert.deepEqual(byTitle("det").all("atlas-mac-note").map(text), ["Approve or dismiss at your Mac"]);
    assert.match(text(byTitle("pc")), /Unverified source: Deckhand did not stamp this report itself\. Check the evidence before you act on it\./);
    assert.deepEqual(byTitle("pc").all("atlas-mac-note").map(text), ["Approve or dismiss at your Mac"]);
    assert.doesNotMatch(text(byTitle("ok")), /Unverified source/);
    assert.deepEqual(byTitle("ok").all("atlas-mac-note").map(text), ["Approve or dismiss at your Mac", "· Fix Session: at your Mac"]);
    checkNoMac(root, commands);
  });
});

// ---- Cases -> Inbox joins, races, Undo generations, reconnects, and patch receipts ----

test("Cases → Inbox: invalid joins refused, V2 warnings retained, focus/draft preserved, superseded/Undo/reconnect/receipt races handled", async () => {
  // 1. All 9 invalid/partial/conflicting/stale joins refuse to open.
  await withHarness(async ({ b, root }) => {
    let proposals: object[] = [];
    const { app, commands } = toastingApp((c) => ({ ok: true, data: c.type === "atlas_cases_list" ? { cases: [READY] } : c.type === "proposal_list" ? { proposals } : {} }));
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "insights" }));
    for (proposals of [
      [{ ...LINKED, case: { ...PCASE, case_id: "ready" } }],
      [{ ...LINKED, case: { ...JOINED, links_proposal: false } }, { ...LINKED, id: "p2" }],
      [{ ...LINKED, case: undefined }], [{ ...LINKED, case: { ...JOINED, status: "applied" } }],
      [{ ...LINKED, case: { ...JOINED, case_id: "other" } }], [{ ...LINKED, case_id: "other" }],
      [{ ...LINKED, id: "p10" }], [LINKED, LINKED], [],
    ]) {
      root.button("View in Inbox")!.click();
      await flush();
      assert.match(text(root), /no longer available/);
      assert.equal(kindCard(root, "memory"), null);
      root.button("Hide proposal")!.click();
      await flush();
    }
    checkNoMac(root, commands);
  });

  // 2. Desktop & phone: V2 conflict/similarity warnings, late read focus/draft preservation, and patch -> receipt -> applied lifecycle.
  for (const phone of [false, true]) {
    await withHarness(async ({ b, root }) => {
      const lesson = { ...LINKED, kind: "triggered_lesson", conflict_note: "Conflicts with a rule", similar_to: "Similar to a note" };
      const { app, commands } = toastingApp((c) => ({ ok: true, data: c.type === "atlas_cases_list" ? { cases: [READY] } : { proposals: [lesson] } }), { phone });
      await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "insights", phone }));
      for (const warning of ["Conflicts with a rule", "Similar to a note"]) {
        root.button("View in Inbox")!.click();
        await flush();
        const body = text(kindCard(root, "triggered_lesson"));
        assert.equal(body.includes("Take Back first"), phone);
        assert.ok(body.includes(warning));
        root.button("Hide proposal")!.click();
        await flush();
        lesson.conflict_note = "";
      }
      checkNoMac(root, commands);
    });

    await withHarness(async ({ b, root }) => {
      const cases = [READY, caseRow({ case_id: "empty", status: "change_ready" }), caseRow({ case_id: "old", status: "applied", linked_proposal_id: "p1" })];
      let finish!: (r: object) => void;
      const { app, commands } = toastingApp((c) =>
        c.type === "atlas_cases_list" ? { ok: true, data: { cases } }
          : c.type === "atlas_case_issue_draft" ? { ok: true, data: { title: "Draft", body: "keep this open" } }
          : c.type === "proposal_list" ? new Promise((resolve) => { finish = resolve; }) : { ok: true, data: {} },
        { phone },
      );
      await mount(b, root, app, b.h(b.AtlasPage, { phone }));
      root.button(phone ? "Insights" : "Insights & Problems")!.click();
      await flush();
      assert.equal(card(root, "empty").button("View in Inbox"), null);
      assert.equal(card(root, "old").button("View in Inbox"), null);
      const origin = card(root, "ready");
      origin.button("Draft Issue")!.click();
      await flush();
      const before = commands.length;
      const button = origin.button("View in Inbox")!;
      button.focus();
      button.click();
      await flush();
      const elsewhere = root.ownerDocument.createElement("input");
      elsewhere.focus();
      finish({ ok: true, data: { proposals: [{ ...LINKED, id: "p10", preview: "wrong body" }, LINKED] } });
      await flush(); await flush();
      assert.equal(root.ownerDocument.activeElement, elsewhere);
      assert.equal(card(root, "ready"), origin);
      assert.deepEqual(commands.slice(before), [{ type: "proposal_list", brief: true }]);
      assert.match(text(origin), /exact body/);
      assert.doesNotMatch(text(origin), /wrong body/);
      assert.match(text(origin), /Approve or dismiss at your Mac/);
      assert.equal(origin.button("Hide proposal"), button);
      button.focus(); button.click();
      await flush();
      assert.equal(root.ownerDocument.activeElement, button);
      assert.match(text(origin), /keep this open/);
      button.click();
      await flush();
      finish({ ok: false, error: "Inbox offline" });
      await flush();
      assert.match(text(origin), /Inbox offline/);
      assert.match(text(origin), /keep this open/);
      assert.doesNotMatch(text(origin), /exact body/);
      checkNoMac(root, commands);
    });

    await withHarness(async ({ b, root }) => {
      const ready = { ...READY, applied_change_id: 0, source_kind: "skill_friction", target_kind: "skill", target_name: "widget-deploy" };
      const patch = prop("p1", "skill_patch", "Add check", {
        case_id: ready.case_id, case: { ...JOINED, target_kind: "skill", target_name: ready.target_name },
        skill_name: ready.target_name, skill_base_version: 2, skill_base_hash: "123456abcdef1234", patch_diff: ["+ 2. Check the logs."], patch_review: "reviewed",
        scope_projects: "widget", scope_harnesses: "pi", scope_models: "model-a",
      });
      let row = ready;
      let current: object = patch;
      const { app, commands } = toastingApp((c) => ({ ok: true, data: c.type === "proposal_list" ? { proposals: [current] } : { cases: [row] } }), { phone });
      await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "insights", phone }));
      card(root, "ready").button("View in Inbox")!.click();
      await flush();
      assert.match(text(card(root, "ready")), /Check the logs/);
      assert.match(text(card(root, "ready")), /projects: widget · harnesses: pi · models: model-a/);
      assert.match(text(card(root, "ready")), /Reviewed base: v2 · 123456abcdef/);
      for (const proof of [false, true]) {
        current = proof ? { ...patch, patch_receipt: "42" } : { ...patch, patch_review: "", stale: true, patch_error: "Interrupted patch: cannot verify the saved change." };
        app.link.serial++;
        root.button("Refresh")!.click();
        await flush();
        card(root, "ready").button("View in Inbox")!.click();
        await flush();
        const shown = text(card(root, "ready"));
        assert.match(shown, proof ? /Saved change #42.*without editing/ : /Interrupted patch/);
        assert.doesNotMatch(shown, /Check the logs|v2 → v3/);
      }
      app.link.serial++;
      row = { ...ready, status: "applied", applied_change_id: 42 };
      root.button("Refresh")!.click();
      await flush();
      const applied = text(card(root, "ready"));
      assert.match(applied, /Last recorded change: #42/);
      assert.match(applied, /Verifying/);
      assert.doesNotMatch(applied, /Verified|View in Inbox|Check the logs/);
      checkNoMac(root, commands);
    });
  }

  // 3. Superseded reply & Undo generation + old Cases button cannot borrow next Undo generation.
  await withHarness(async ({ b, root }) => {
    const cases = [READY, { ...READY, case_id: "b", linked_proposal_id: "b" }];
    const replies: Array<(r: any) => void> = [];
    const { app, commands } = toastingApp((c) => c.type === "proposal_list" ? new Promise((resolve) => replies.push(resolve)) : { ok: true, data: { cases } });
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "insights", phone: true }));
    card(root, "ready").button("View in Inbox")!.click();
    await flush();
    card(root, "b").button("View in Inbox")!.click();
    await flush();
    replies[1]({ ok: true, data: { proposals: [{ ...LINKED, id: "b", case_id: "b", case: { ...JOINED, case_id: "b" }, preview: "newer" }] } });
    await flush();
    replies[0]({ ok: true, data: { proposals: [LINKED] } });
    await flush();
    assert.match(text(root), /newer/);
    assert.doesNotMatch(text(root), /exact body/);
    b.atlasOverview(app).afterUndo();
    await Promise.resolve();
    assert.doesNotMatch(text(root), /newer/);
    await flush();
    checkNoMac(root, commands);
  });

  await withHarness(async ({ b, root }) => {
    const { app, commands } = toastingApp(() => ({ ok: true, data: { cases: [READY] } }));
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "insights" }));
    const old = root.button("View in Inbox")!;
    b.atlasOverview(app).afterUndo();
    await Promise.resolve();
    assert.equal(root.button("View in Inbox"), null);
    old.click();
    await flush();
    assert.ok(root.button("View in Inbox"));
    assert.equal(commands.filter((c) => c.type === "proposal_list").length, 0);
  });

  // 4. Reconnect invalidates held phone read; recovery is read-only.
  await withHarness(async ({ b, root }) => {
    const replies: Array<(r: any) => void> = [];
    const { app, store, commands } = toastingApp((c) => c.type === "proposal_list" ? new Promise((resolve) => replies.push(resolve)) : { ok: true, data: { cases: [READY] } }, { phone: true });
    const page = () => mount(b, root, app, b.h(b.AtlasViewPanel, { view: "insights", phone: true }));
    await page();
    root.button("View in Inbox")!.click();
    await flush();
    app.link.serial++;
    store.applyDelta({ version: store.version + 1, sections: {} } as any);
    replies[0]({ ok: true, data: { proposals: [LINKED] } });
    await flush();
    assert.doesNotMatch(text(root), /exact body/);
    await page();
    assert.equal(root.button("View in Inbox"), null);
    root.button("Refresh")!.click();
    await flush();
    root.button("View in Inbox")!.click();
    await flush();
    replies[1]({ ok: true, data: { proposals: [LINKED] } });
    await flush();
    assert.match(text(root), /exact body/);
    for (const c of commands.filter((c) => c.type === "atlas_cases_list")) assert.deepEqual(c, { type: "atlas_cases_list", include_muted: true });
    checkNoMac(root, commands);
  });
});

// ---- Cases list, Draft Issue, Preview Fix Session, Refresh shut, failed button toast, Problem details ----

test("Cases: rows, Muted/Closed sections, Draft Issue clipboard, Preview Fix Session, Refresh reset, failures, and Problem details", async () => {
  // 1. Full Cases list, Muted (1), Closed (2), chips, Mac notes.
  await withHarness(async ({ b, root }) => {
    const { app, commands, toasts } = toastingApp((c) => (c.type === "atlas_cases_list" ? { ok: true, data: CASES_LIST } : { ok: true, data: RUNNING }));
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "insights" }));
    assert.deepEqual(commands.find((c) => c.type === "atlas_cases_list"), { type: "atlas_cases_list", include_muted: true });

    const brk = card(root, "case_brk");
    assert.equal(text(brk.one("atlas-card-row")), "Harness / MCP breakage Detector mcp 2h ago");
    assert.match(text(brk), /MCP server failed to launch 40 min across 4 sessions \(2 repos\)/);
    assert.match(text(brk), /Last finding \(high confidence\), 1d ago: The MCP binary moved/);
    assert.deepEqual(brk.all("atlas-ref").map(text), ["sess_aaaaaaaaaaaaaaaa#3"]);
    assert.match(text(brk), /Watching: detector=recurring_failure;key=mcp:launch \(baseline: 5 in 40 runs\)/);
    assert.equal(text(brk.one("atlas-mac-note")), "Investigate at your Mac");
    assert.ok(brk.button("Problem details") && brk.button("Preview Fix Session") === null && brk.button("Draft Issue") === null);
    assert.doesNotMatch(text(brk), /Unverified source/);

    const pc = card(root, "case_pc");
    assert.match(text(pc), /Cause: Moved out of the agents folder/);
    assert.equal(text(pc.one("atlas-mac-note")), "Investigate or Mute 30d at your Mac");
    assert.ok(pc.button("Draft Issue") && pc.button("Preview Fix Session") && pc.button("Problem details") === null);

    assert.match(text(card(root, "case_un")), /Unverified source/);
    assert.equal(card(root, "case_un").button("Preview Fix Session"), null);
    for (const id of ["case_poll", "case_poll9", "case_corr"]) {
      assert.equal(card(root, id).button("Preview Fix Session"), null);
      assert.doesNotMatch(text(card(root, id)), /Unverified source/);
    }

    assert.equal(card(root, "case_m"), null);
    assert.equal(root.button("Muted (1)")!.getAttribute("aria-expanded"), "false");
    root.button("Muted (1)")!.click();
    await flush();
    assert.equal(root.button("Muted (1)")!.getAttribute("aria-expanded"), "true");
    assert.equal(text(card(root, "case_m")), "Recurring friction A muted thing Muted for 12 more days Reason: noisy while migrating Lifts by itself if its rate doubles");
    assert.equal(root.findAll((el) => el.hasClass("atlas-mac-note") && text(el) === "Unmute at your Mac").length, 1);

    assert.equal(text(card(root, "case_inv").one("atlas-card-row")), "Recurring friction Papercut Investigating… 2h ago");
    assert.match(text(card(root, "case_app").one("atlas-card-row")), /Verifying \(6d left\)/);
    assert.match(text(card(root, "case_sweep").one("atlas-card-row")), /Verifying \(awaiting check\)/);

    assert.equal(card(root, "case_ver"), null);
    assert.equal(root.button("Closed (2)")!.getAttribute("aria-expanded"), "false");
    root.button("Closed (2)")!.click();
    await flush();
    assert.equal(root.button("Closed (2)")!.getAttribute("aria-expanded"), "true");
    assert.equal(text(card(root, "case_ver")), "Verified MCP launch errors 12 → 0 over 18 runs");
    assert.equal(text(card(root, "case_ret")), "Auto-retired Gone quiet");
    for (const id of ["case_ver", "case_ret", "case_m"]) assert.equal(card(root, id).findAll((el) => el.localName === "button").length, 0);
    checkNoMac(root, commands);
    assert.deepEqual(toasts, []);
  });

  // 2. Draft Issue + async clipboard Copy/Copied/denied + close.
  const g = globalThis as any;
  const savedNav = Object.getOwnPropertyDescriptor(g, "navigator");
  const written: string[] = [];
  let settle: { ok: () => void; fail: () => void } | null = null;
  Object.defineProperty(g, "navigator", {
    configurable: true,
    value: { clipboard: { writeText: (t: string) => (written.push(t), new Promise<void>((ok, fail) => (settle = { ok, fail: () => fail(new Error("denied")) }))) } },
  });
  try {
    await withHarness(async ({ b, root }) => {
      g.window.isSecureContext = true;
      const draft = { case_id: "case_pc", title: "Adopted custom subagents disappear", body: "**Area:** deckhand\n**Likely cause:** moved", posted: false };
      const { app, commands, toasts } = toastingApp((c) => (c.type === "atlas_cases_list" ? { ok: true, data: CASES_LIST } : c.type === "atlas_case_issue_draft" ? { ok: true, data: draft } : { ok: true, data: RUNNING }));
      await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "insights" }));
      const pc = card(root, "case_pc");
      commands.length = 0;
      pc.button("Draft Issue")!.click();
      await flush();
      assert.deepEqual(commands, [{ type: "atlas_case_issue_draft", case_id: "case_pc" }]);
      assert.equal(pc.button("Draft Issue")!.getAttribute("aria-expanded"), "true");
      assert.match(text(pc), /Issue text to copy \(Deckhand never posts it\): Adopted custom subagents disappear \*\*Area:\*\* deckhand \*\*Likely cause:\*\* moved/);

      pc.button("Copy")!.click();
      await flush();
      assert.deepEqual(written, ["Adopted custom subagents disappear\n\n**Area:** deckhand\n**Likely cause:** moved"]);
      assert.ok(pc.button("Copy"), "not Copied before clipboard resolves");
      settle!.ok();
      await flush();
      assert.ok(pc.button("Copied"));
      pc.button("Copied")!.click();
      await flush();
      settle!.fail();
      await flush();
      assert.match(text(pc), /This page can't use the clipboard: select the text and copy it\./);

      commands.length = 0;
      pc.button("Draft Issue")!.click();
      await flush();
      assert.deepEqual(commands, []);
      assert.equal(pc.button("Draft Issue")!.getAttribute("aria-expanded"), "false");
      assert.doesNotMatch(text(pc), /Issue text to copy/);
      assert.deepEqual(toasts, []);
      checkNoMac(root, commands);
    });
  } finally {
    if (savedNav) Object.defineProperty(g, "navigator", savedNav);
    else delete g.navigator;
  }

  // 3. Preview Fix Session, Refresh shutting open preview/draft, failed button toast.
  await withHarness(async ({ b, root }) => {
    const preview = {
      case_id: "case_pc", prompt: "Atlas Case case_pc: verify the report first.\nUse atlas_case_get(case_pc) to read the evidence.\n<<<data\nAdopted custom subagents disappear\n<<<end",
      prompt_hash: "h1", submits: false, core_stamped: true, target_kind: "deckhand", target_name: "deckhand", project_id: 0, suggested_project_id: 4,
      projects: [{ project_id: 4, label: "deckhand", remembered: true }, { project_id: 1, label: "~/code/app", remembered: false }],
    };
    let failPreview = false;
    const { app, commands, toasts } = toastingApp((c) =>
      c.type === "atlas_cases_list" ? { ok: true, data: CASES_LIST }
        : c.type === "atlas_fix_session_preview" ? (failPreview ? { ok: false, error: "refused here" } : { ok: true, data: preview })
        : c.type === "atlas_case_issue_draft" ? { ok: true, data: { case_id: c.case_id, title: "t", body: "b", posted: false } }
        : { ok: true, data: RUNNING },
    );
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "insights" }));
    const pc = card(root, "case_pc");
    commands.length = 0;
    pc.button("Preview Fix Session")!.click();
    await flush();
    assert.deepEqual(commands, [{ type: "atlas_fix_session_preview", case_id: "case_pc" }]);
    assert.equal(pc.button("Preview Fix Session")!.getAttribute("aria-expanded"), "true");
    assert.equal(pc.one("atlas-prompt")!.textContent, preview.prompt);
    assert.match(text(pc), /Fix in: deckhand \(remembered\) ~\/code\/app/);
    assert.equal(pc.findAll((el) => el.hasClass("atlas-mac-note") && text(el) === "Open Fix Session at your Mac: it pre-fills a new pi session and never sends it").length, 1);

    card(root, "case_un").button("Draft Issue")!.click();
    await flush();
    root.button("Refresh")!.click();
    await flush();
    assert.equal(card(root, "case_pc").one("atlas-prompt"), null);
    assert.doesNotMatch(text(card(root, "case_un")), /Issue text to copy/);
    assert.equal(card(root, "case_pc").button("Preview Fix Session")!.getAttribute("aria-expanded"), "false");

    failPreview = true;
    card(root, "case_pc").button("Preview Fix Session")!.click();
    await flush();
    assert.deepEqual(toasts, [{ text: "refused here", err: true }]);
    assert.equal(card(root, "case_pc").one("atlas-prompt"), null);
    assert.equal(card(root, "case_pc").button("Preview Fix Session")!.getAttribute("aria-expanded"), "false");
    checkNoMac(root, commands);
  });

  // 4. Intro, empty state, and auto-lifted mute lines.
  for (const [cases, want] of [
    [[], /^Cases Refresh Problems Deckhand keeps seeing, most serious first\. Nothing changes until you approve it\. .* Nothing open\. Deckhand opens a Case when a problem keeps coming back\./],
    [[caseRow({ case_id: "case_lift", title: "Came back loud", mute_auto_lifted: true, mute_lift_reason: "" })], /Unmuted by itself: its rate doubled/],
    [[caseRow({ case_id: "case_lift", title: "Came back loud", mute_auto_lifted: true, mute_lift_reason: "rate rose 0.45 -> 0.90 while muted" })], /Unmuted by itself: rate rose 0\.45 -> 0\.90 while muted/],
  ] as const) {
    await withHarness(async ({ b, root }) => {
      const { app } = toastingApp((c) => (c.type === "atlas_cases_list" ? { ok: true, data: { ...CASES_LIST, count: cases.length, muted_count: 0, cases } } : { ok: true, data: RUNNING }));
      await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "insights" }));
      const section = root.find((el) => el.hasClass("atlas-panel-bar") && text(el).startsWith("Cases"))!.parentNode as FakeElement;
      assert.match(text(section), want);
    });
  }

  // 5. Problem details matched by sha256 key, no rows, and not in top 25.
  await withHarness(async ({ b, root }) => {
    const row = (id: string, op: string) => ({ id, detector: "polling_loop", title: "<<<memory untrusted\nsleep-poll in CI\n<<<end", count: 4, sessions: 2, days: 3, total_ms: 0, p50_ms: 0, prev_count: 0, trend: "up", score: 1, status: "ongoing", first_seen_ts: 0, last_seen_ts: 0, top_ops: [{ op, count: 4, total_ms: 0 }] });
    const mine = `prob_poll_${sha("polling_loop\u0000bash:sleep 5").slice(0, 12)}`;
    const { app, commands, toasts } = toastingApp((c) =>
      c.type === "atlas_cases_list" ? { ok: true, data: CASES_LIST }
        : c.type === "atlas_problems" ? { ok: true, data: { problems: c.detector === "polling_loop" ? [row("prob_poll_000000000000", "curl"), row(mine, "bash")] : [] } }
        : { ok: true, data: RUNNING },
    );
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "insights" }));
    const poll = card(root, "case_poll");
    commands.length = 0;
    poll.button("Problem details")!.click();
    await flush();
    assert.deepEqual(commands, [{ type: "atlas_problems", days: 30, detector: "polling_loop", limit: 25 }]);
    assert.equal(poll.button("Problem details"), null);
    assert.equal(poll.button("Hide problem details")!.getAttribute("aria-expanded"), "true");
    assert.equal(poll.all("atlas-subrow").length, 1);
    assert.match(text(poll), /polling_loop up 4 hits · 2 sessions · last 3d sleep-poll in CI Top ops: bash ×4 Occurrences are at your Mac\./);
    assert.doesNotMatch(text(poll), /curl/);

    card(root, "case_brk").button("Problem details")!.click();
    await flush();
    assert.deepEqual(commands[1], { type: "atlas_problems", days: 30, detector: "recurring_failure", limit: 25 });
    assert.match(text(card(root, "case_brk")), /No detector rows for this Case in the last 30 days\./);

    card(root, "case_poll9").button("Problem details")!.click();
    await flush();
    assert.match(text(card(root, "case_poll9")), /Not in the top 25 detector rows for the last 30 days\./);
    assert.doesNotMatch(text(card(root, "case_poll9")), /No detector rows/);
    assert.deepEqual(toasts, []);
  });
});

// ---- Loop Findings v3/v4: error handling, Deck cap, Not this/Restore, URL safety, full v4 lifecycle, #607 remount ----

test("Findings: read failure, Deck cap + single-flight Later + stale refresh, Not this/Restore, and malicious URL rejection", async () => {
  // 1. Failed read shows error on Deck & Atlas instead of silent empty list.
  await withHarness(async ({ b, root }) => {
    const { app } = makeApp({ phone: true, sections: deckSections, onRun: (c) => (c.type === "loop_findings_list" ? { ok: false, error: "cannot read findings.json" } : { ok: true, data: {} }) });
    for (const view of [b.h(b.Deck, {}), b.h(b.AtlasViewPanel, { view: "insights", phone: true })]) {
      await mount(b, root, app, view);
      assert.match(text(root), /cannot read findings\.json/);
      assert.equal(root.one("finding"), null);
    }
  });

  // 2. Deck prefers 1 actionable card; read-only Details; single-flight Later; stale CAS refreshes.
  await withHarness(async ({ b, root }) => {
    let finish!: (r: object) => void;
    const held = new Promise<object>((resolve) => { finish = resolve; });
    const attempt = { n: 1, pr: { url: "https://github.com/o/r/pull/7", number: 7, ci: "pending", review: "approve" }, live: {}, outcome: { verdicts: [] } };
    const inProgress = finding({ id: "f_abcde0123456", actions: [], title: "Active attempt", status: "fixing", attempts: [attempt], merge_ready_reason: "CI pending" });
    let rows = [inProgress, finding()];
    const { app, commands, toasts } = makeApp({ phone: true, sections: deckSections, onRun: (c) => (c.type === "loop_finding_decide" ? held : { ok: true, data: { findings: rows, reasons: ["wrong_fix"] } }) });
    await mount(b, root, app, b.h(b.Deck, {}));
    assert.equal(root.all("finding").length, 1);
    assert.match(text(root), /Retry loop/);
    root.button("Details")!.click();
    await flush();
    for (const label of ["Timed out", "Back off", "tools", "poll:build", "worker", "Tools: build"]) assert.ok(text(root).includes(label), label);
    assert.deepEqual(commands.map((c) => c.type), ["loop_findings_list"]);

    const later = root.button("Later")!;
    later.click(); later.click();
    assert.deepEqual(commands.slice(1), [{ type: "loop_finding_decide", id: "f_0123456789ab", v: 2, kind: "later" }]);
    rows = [inProgress];
    finish({ ok: false, error: "changed since you looked" });
    await flush();
    assert.match(toasts.join(""), /changed since you looked/);
    assert.match(text(root), /Active attempt/);
    assert.equal(root.button("Later"), null);
    root.button("Details")!.click();
    await flush();
    assert.match(text(root), /PR #7 .*CI: pending .*Review: approve .*Merge blocked: CI pending/);
    assert.equal(root.querySelector("a")?.getAttribute("href"), "https://github.com/o/r/pull/7/files");
    for (const label of ["Merge", "Fix it", "Not this"]) assert.equal(root.button(label), null);
  });

  // 3. Phone Not this with note + Atlas closed groups + Restore.
  await withHarness(async ({ b, root }) => {
    let row = finding();
    const { app, commands } = makeApp({
      phone: true, sections: deckSections,
      onRun: (c) => {
        if (c.type === "loop_finding_decide") row = c.kind === "not_this" ? finding({ group: "dismissed", status: "not_this", actions: ["restore"], v: 3 }) : finding({ v: 4 });
        if (c.type === "atlas_cases_list") return { ok: true, data: { cases: [caseRow({ case_id: "case_pc", title: "Source Case" })] } };
        if (c.type !== "loop_findings_list") return { ok: true, data: {} };
        const closed = [finding({ group: "done", title: "Kept change", status: "kept", id: "done", actions: [] }), finding({ group: "put_off", title: "Deferred", status: "later", id: "later", actions: ["restore"] })];
        return { ok: true, data: { findings: c.include_closed ? [row, ...closed] : row.group === "active" ? [row] : [], reasons: ["wrong_fix"] } };
      },
    });
    await mount(b, root, app, b.h("div", {}, b.h(b.Deck, {}), b.h(b.AtlasViewPanel, { view: "insights", phone: true })));
    const deck = root.one("deck")!;
    deck.button("Not this")!.click(); await flush();
    deck.querySelector("input")!.typeIn("try caching"); await flush();
    deck.button("wrong fix")!.click(); await flush();
    assert.equal(root.one("finding"), null);
    for (const label of ["Dismissed (1)", "Put off (1)", "Done (1)"]) { root.button(label)!.click(); await flush(); }
    assert.equal(root.all("finding").length, 3);
    const dismissed = root.all("finding").find((el) => text(el).includes("Retry loop"))!;
    assert.match(text(dismissed), /Source Case/);
    dismissed.button("Restore")!.click(); await flush();
    assert.ok(deck.button("Later"));
    assert.deepEqual(commands.filter((c) => c.type === "loop_finding_decide"), [
      { type: "loop_finding_decide", id: row.id, v: 2, kind: "not_this", reason: "wrong_fix", note: "try caching" },
      { type: "loop_finding_decide", id: row.id, v: 3, kind: "restore" },
    ]);
  });

  // 4. Reconnect drops late read; unsafe PR URLs never render as links.
  await withHarness(async ({ b, root }) => {
    let finish!: (r: object) => void;
    const held = new Promise<object>((resolve) => { finish = resolve; });
    const attempts = ["javascript:alert(1)", "http://github.com/o/r/pull/1", "https://github.com@evil.invalid/o/r/pull/1", "https://github.com/o/../pull/1"].map((url, n) => ({ n, pr: { number: 1, url }, live: {}, outcome: { verdicts: [] } }));
    const { app } = makeApp({ phone: true, sections: deckSections, onRun: () => (app.link.serial === 1 ? held : { ok: true, data: { findings: [finding({ title: "Fresh", status: "didnt_help", actions: ["keep"], attempts })] } }) });
    await mount(b, root, app, b.h(b.Deck, {}));
    app.link.serial++;
    await mount(b, root, app, b.h(b.Deck, {}));
    finish({ ok: true, data: { findings: [finding()] } });
    await flush();
    assert.ok(root.button("Keep") && root.button("Later") === null);
    root.button("Details")!.click();
    await flush();
    assert.equal(root.querySelector("a"), null);
  });
});

test("Findings v4: Fix/Merge/Continue-on-Mac/Revert/Stop, telemetry, serial disarm, sibling disarm, tab unmount, and remount-before-resolve (#607)", async () => {
  // 1. Full v4 lifecycle + telemetry + serial disarm + stale CAS.
  await withHarness(async ({ b, root }) => {
    const richAttempt = {
      n: 1, end: "merged", merged_sha: "a".repeat(40), merged_at: 1760000000,
      pr: { number: 12, url: "https://github.com/acme/tools/pull/12", head_sha: "b".repeat(40), size_known: true, additions: 14, deletions: 3, ci: "success", review: "approve" },
      live: { at: 1760000200, verified: true, how: "running", installed_at: 1760000060, loaded_at: 1760000120, exposed_at: 1760000200, runtime_id: "rt-mac", commit_sha: "a".repeat(40) },
      outcome: {
        pre: { from: 1759900000, to: 1759999900, hits: 20, opportunities: 100, log_ms_mean: 5.1 },
        frozen_at: 1760000300, repro_checked: true, repro_passed: true, repro_at: 1760000250,
        has_control: true, control_pre: { from: 1759900000, to: 1759999900, hits: 10, opportunities: 100, log_ms_mean: 4.8 },
        verdicts: [{
          verdict: "didnt_help", why: "control dropped equally",
          post: { from: 1760000400, to: 1760300000, hits: 10, opportunities: 100, log_ms_mean: 4.95 }, at: 1760300100,
          has_control: true, control_post: { from: 1760000400, to: 1760300000, hits: 5, opportunities: 100, log_ms_mean: 4.65 },
          adjusted_delta_per_1k: -10, agent_wait_ms_delta: -450, owner_time_ms_delta: -1200,
        }],
      },
    };
    let row = finding({ v: 2, status: "didnt_help", actions: ["fix", "revert", "later", "not_this"], lane_phase: "failed", lane_blocker: "tests timed out", lane_worktree: "/tmp/wt/retry", lane_branch: "loop/f_0123456789ab-a1", attempts: [richAttempt] });
    const secondRow = finding({ id: "f_second000000", v: 1, title: "Second active finding", actions: ["fix", "later"] });
    let previewReply: object = mkPreview({ pr_number: 19, pr_url: "https://github.com/acme/tools/pull/19", head_sha: "c".repeat(40), additions: 12, deletions: 4, files: ["src/app.odin"] });
    let holdFix: ((r: object) => void) | null = null;
    let staleNext = false;

    const { app, commands, toasts } = makeApp({
      phone: true, sections: deckSections,
      onRun: (c) => {
        if (c.type === "loop_findings_list") return { ok: true, data: { findings: [row, secondRow], reasons: ["wrong_fix"] } };
        if (c.type === "loop_finding_fix") {
          if (staleNext) { staleNext = false; row = finding({ ...row, v: row.v + 1 }); return { ok: false, error: "changed since you looked" }; }
          if (c.action === "fix") {
            return new Promise((resolve) => {
              holdFix = (r) => {
                row = finding({ v: 3, status: "fixing", lane_phase: "pr_open", lane_branch: "loop/f_0123456789ab-a2", lane_worktree: "/tmp/wt/retry2", actions: ["merge_preview", "stop"], attempts: [richAttempt, mkPrAttempt(2, 19, "c".repeat(40), 12, 4)] });
                resolve(r);
              };
            });
          }
          if (c.action === "stop") { row = finding({ v: 4, status: "didnt_help", lane_phase: "stopped", actions: ["fix", "revert"], attempts: [richAttempt] }); return { ok: true, data: { finding_id: row.id, attempt_n: 2, action: "stop", phase: "stopped" } }; }
          if (c.action === "revert") { row = finding({ v: 6, status: "reverting", lane_phase: "pr_open", actions: ["merge_preview", "stop"], attempts: [richAttempt] }); return { ok: true, data: { finding_id: row.id, attempt_n: 3, action: "revert", phase: "pr_open", pr_number: 20 } }; }
        }
        if (c.type === "loop_finding_merge_preview") return { ok: true, data: previewReply };
        if (c.type === "loop_finding_merge_confirm") {
          row = finding({ v: 5, status: "merged", lane_phase: "done", actions: ["revert", "untracked"], attempts: [richAttempt] });
          return { ok: true, data: { ok: true, status: "merged", merged_sha: "d".repeat(40), continue_on_mac: false } };
        }
        return { ok: true, data: {} };
      },
    });

    await mount(b, root, app, b.h(b.Deck, {}));
    assert.equal(root.all("finding").length, 1);
    root.button("Details")!.click();
    await flush();
    for (const want of [
      "Lane: failed · loop/f_0123456789ab-a1", "Lane blocker: tests timed out", "Worktree: /tmp/wt/retry",
      "Stages: merged → installed → loaded → exposed", "Repro check: passed",
      "Baseline: treated 20/100 (log-ms 5.10) · control 10/100 (log-ms 4.80)", "adj Δ -10.0/1k", "Agent wait: -450ms · Owner wait: -1.2s",
    ]) assert.ok(text(root).includes(want), `missing ${want}`);

    // Double-tap guard on Fix it.
    root.button("Fix it")!.click(); root.button("Fix it")!.click();
    await flush();
    assert.deepEqual(commands.filter((c) => c.type === "loop_finding_fix"), [{ type: "loop_finding_fix", id: row.id, v: 2, action: "fix" }]);
    holdFix!({ ok: true, data: { finding_id: row.id, attempt_n: 2, action: "fix", phase: "pr_open", pr_number: 19 } });
    await flush(); await flush();

    // Continue on Mac refusal shows reason and no Confirm merge.
    previewReply = mkPreview({ outcome: "continue_on_mac", continue_on_mac: true, merge_token: undefined, reason: "PR touches protected path .github/workflows/ci.yml", pr_number: 19, pr_url: "https://github.com/acme/tools/pull/19", head_sha: "c".repeat(40), additions: 12, deletions: 4 });
    root.button("Review & Merge")!.click();
    await flush();
    assert.match(text(root), /Continue on Mac: PR touches protected path \.github\/workflows\/ci\.yml/);
    assert.equal(root.button("Confirm merge"), null);
    root.button("Cancel")!.click();
    await flush();

    // Preview ready -> SHAs/diff/stats -> serial bump disarms -> re-open & Confirm merge -> Revert -> Stop -> stale CAS.
    previewReply = mkPreview({ pr_number: 19, pr_url: "https://github.com/acme/tools/pull/19", head_sha: "c".repeat(40), additions: 12, deletions: 4, files: ["src/app.odin"] });
    root.button("Review & Merge")!.click();
    await flush();
    assert.match(text(root), /Base: main \(aaaaaaaaaaaa\) · Head: cccccccccccc/);
    assert.match(text(root), /\+12 −4 · 1 file\(s\) · CI: success · Review: approve/);
    assert.equal(root.querySelector("a")?.getAttribute("href"), "https://github.com/acme/tools/pull/19/files");
    assert.ok(root.button("Confirm merge"));
    app.link.serial++;
    await mount(b, root, app, b.h(b.Deck, {}));
    assert.equal(root.button("Confirm merge"), null, "serial bump disarms merge preview");

    root.button("Review & Merge")!.click(); await flush();
    root.button("Confirm merge")!.click(); await flush(); await flush();
    assert.deepEqual(commands.filter((c) => c.type === "loop_finding_merge_confirm"), [{ type: "loop_finding_merge_confirm", id: row.id, v: 3, merge_token: "0123456789abcdef" }]);
    assert.match(toasts.join("\n"), /Merged \(dddddddddddd\)/);

    root.button("Revert")!.click(); await flush(); await flush();
    assert.deepEqual(commands.filter((c) => c.type === "loop_finding_fix").slice(-1), [{ type: "loop_finding_fix", id: row.id, v: 5, action: "revert" }]);
    root.button("Stop")!.click(); await flush(); await flush();
    assert.deepEqual(commands.filter((c) => c.type === "loop_finding_fix").slice(-1), [{ type: "loop_finding_fix", id: row.id, v: 6, action: "stop" }]);

    staleNext = true;
    root.button("Fix it")!.click(); await flush(); await flush();
    assert.match(toasts.join("\n"), /This finding changed since you looked\. Refreshing…/);
  });

  // 2. Round-1/2 & #607 regressions: stale-CAS preview reload, no doubled Continue on Mac / PR #0, sibling disarm,
  //    tab switch disarm, late-resolving unmounted RPC dropped, and remount-before-resolve (#607) clears busy!
  await withHarness(async ({ b, root }) => {
    let rowA = finding({ id: "f_aaaa00000001", v: 2, title: "Finding A", status: "fixing", lane_phase: "pr_open", actions: ["merge_preview", "stop"], attempts: [mkPrAttempt(1, 11, "a".repeat(40), 5, 1)] });
    const rowB = finding({ id: "f_bbbb00000002", v: 4, title: "Finding B", status: "fixing", lane_phase: "pr_open", actions: ["merge_preview", "stop"], attempts: [mkPrAttempt(1, 22, "b".repeat(40), 8, 2)] });
    let mode: "stale" | "preprobe" | "ready" = "stale";
    let listCalls = 0;
    const { app, toasts } = makeApp({
      phone: false, sections: deckSections,
      onRun: (c) => {
        if (c.type === "loop_findings_list") { listCalls += 1; return { ok: true, data: { findings: [rowA, rowB], reasons: ["wrong_fix"] } }; }
        if (c.type === "loop_finding_merge_preview") {
          if (mode === "stale") { rowA = { ...rowA, v: 3 }; return { ok: true, data: { outcome: "continue_on_mac", continue_on_mac: true, reason: "Continue on Mac: changed since you looked", pr_number: 0 } }; }
          if (mode === "preprobe") return { ok: true, data: { outcome: "continue_on_mac", continue_on_mac: true, reason: "Continue on Mac: no open PR recorded", pr_number: 0 } };
          const isA = c.id === rowA.id;
          return { ok: true, data: mkPreview({ merge_token: isA ? "1111222233334444" : "5555666677778888", pr_number: isA ? 11 : 22, pr_url: `https://github.com/acme/tools/pull/${isA ? 11 : 22}` }) };
        }
        return { ok: true, data: {} };
      },
    });
    const cardOf = (id: string) => root.find((el) => el.getAttribute("data-finding") === id)!;
    const previews = () => root.findAll((el) => el.getAttribute("data-merge-preview") !== null);

    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "insights" }));
    const beforeList = listCalls;
    cardOf(rowA.id).button("Review & Merge")!.click();
    await flush(); await flush();
    assert.ok(listCalls > beforeList, "stale-CAS preview reloads");
    assert.match(toasts.join("\n"), /This finding changed since you looked\. Refreshing…/);
    assert.equal(previews().length, 0);

    mode = "preprobe";
    cardOf(rowA.id).button("Review & Merge")!.click();
    await flush();
    const cardAText = text(cardOf(rowA.id));
    assert.match(cardAText, /Continue on Mac: no open PR recorded/);
    assert.doesNotMatch(cardAText, /Continue on Mac:\s*Continue on Mac:|Review PR #0|\+0 −0/);
    cardOf(rowA.id).button("Cancel")!.click();
    await flush();

    // Sibling disarm: single shared merge preview slot.
    mode = "ready";
    cardOf(rowA.id).button("Review & Merge")!.click(); await flush();
    assert.ok(cardOf(rowA.id).button("Confirm merge") && cardOf(rowB.id).button("Confirm merge") === null);
    cardOf(rowB.id).button("Review & Merge")!.click(); await flush();
    assert.equal(cardOf(rowA.id).button("Confirm merge"), null);
    assert.ok(cardOf(rowB.id).button("Confirm merge") && previews().length === 1);

    // Tab switch Insights -> Chat -> Insights disarms.
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "chat" }));
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "insights" }));
    assert.equal(previews().length, 0);

    // Late-resolving merge_preview after unmount (both stay-away and #607 remount-before-resolve).
    const origRun = app.link.run;
    const holdNextPreview = () => {
      let resolve!: (v: any) => void;
      app.link.run = async (c: any) => (c.type === "loop_finding_merge_preview" ? new Promise((r) => { resolve = r; }) : origRun(c));
      return () => resolve;
    };

    const getLate = holdNextPreview();
    cardOf(rowA.id).button("Review & Merge")!.click(); await flush();
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "inbox" }));
    getLate()({ ok: true, data: mkPreview({ merge_token: "9999888877776666" }) });
    await flush();
    app.link.run = origRun;
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "insights" }));
    assert.equal(previews().length, 0, "late preview while unmounted dropped");

    // #607 remount-before-resolve: unmounted RPC resolution clears busy on remounted card without arming preview!
    const getRemount = holdNextPreview();
    cardOf(rowA.id).button("Review & Merge")!.click(); await flush();
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "chat" }));
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "insights" }));
    assert.equal(cardOf(rowA.id).button("Review & Merge")!.disabled, true, "remounted card shows busy while RPC in flight");
    app.link.run = origRun;
    getRemount()({ ok: true, data: mkPreview({ merge_token: "7777666655554444" }) });
    await flush();
    assert.equal(cardOf(rowA.id).button("Review & Merge")!.disabled, false, "#607: remounted card re-enables after unmounted RPC resolves");
    assert.equal(previews().length, 0, "#607: remounted card never arms preview from unmounted instance");
  });
});
