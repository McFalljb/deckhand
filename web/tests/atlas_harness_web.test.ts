// Harness v3 in a browser (web/src/app/atlas/Pinned.tsx, InboxPanel.tsx, CasesSection.tsx and
// harness.ts): every element renders from fixtures; each action that is this Mac's user's only shows
// its "at your Mac" note and sends nothing; the reads a browser may make send the right arguments;
// the honest empty state; loads that fail show inline and toast nothing, and a failed button read
// toasts once (app.run's own toast).

import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { inspect } from "node:util";
import { FakeEvent, flush, loadBundle, makeApp, withDom, type FakeElement } from "./fakedom.ts";

const EXPORTS = `
  export { AtlasViewPanel, AtlasPage } from "./AtlasPage.tsx";
  export { AtlasPinned } from "./atlas/Pinned.tsx";
  export { atlasOverview, overviewClock, OVERVIEW_RETRY_MS, OVERVIEW_SLOW_RETRY_MS } from "./atlas/overview.ts";
  export { Deck } from "./Deck.tsx";
  export { Main } from "./App.tsx";
  export * as H from "./atlas/harness.ts";
`;
// What an element reads as: its text, with a space where one element ends and the next begins.
const spaced = (n: any): string => (n.nodeType === 3 ? n.data : n.childNodes.map((c: any) => (c.nodeType === 3 ? c.data : ` ${spaced(c)} `)).join(""));
const text = (el: FakeElement | null | undefined) => (el ? spaced(el).replace(/\s+/g, " ").trim() : "");
const NOW = Math.floor(Date.now() / 1000);

// The commands a browser may not send (command_table.odin .User_Here): never sent from these pages.
const MAC_ONLY = [
  "atlas_case_mute",
  "atlas_case_unmute",
  "atlas_fix_session_open",
  "atlas_health_retry",
  "set_atlas_auto_investigate",
  "atlas_investigate",
  "set_atlas_model",
  "set_investigator_model",
  "proposal_approve",
  "proposal_dismiss",
];
const noMacOnly = (commands: any[]) =>
  assert.deepEqual(
    commands.filter((c) => MAC_ONLY.includes(c.type)),
    [],
    "no command that is this Mac's user's only",
  );
// No button for an action that is at the Mac.
const MAC_BUTTONS = /^(Approve|Dismiss|Not now|Apply patch|Finish receipt|Resolved|Investigate|Mute|Mute 30d|Unmute|Open Fix Session|Open Fix Session \(Pre-fill\)|Switch Model|Retry)$/i;
const noMacButtons = (root: FakeElement) =>
  assert.deepEqual(
    root.findAll((el) => el.localName === "button" && MAC_BUTTONS.test(el.textContent.trim())).map(text),
    [],
    "no button for an action at the Mac",
  );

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

async function mount(bundle: any, root: FakeElement, app: any, el: any) {
  bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, el), root as unknown as Element);
  await flush();
  await flush();
}

// ---- fixtures ----
const RECEIPTS = {
  window_days: 14,
  verified_count: 2,
  items: [
    { case_id: "case_r1", title: "MCP launch errors", counter_query: "x", baseline_hits: 12, baseline_uses: 20, post_hits: 0, post_uses: 18, verified_ts: NOW - 86400, summary: "verified" },
    { case_id: "case_r2", title: "art-studio skill recovery errors", counter_query: "y", baseline_hits: 7, baseline_uses: 9, post_hits: 1, post_uses: 14, verified_ts: NOW - 2 * 86400, summary: "" },
  ],
};
const PAUSED = {
  harness_health: {
    paused: true,
    model: "claude-bridge-work/claude-opus-5-5",
    auth_paused_model: "claude-bridge-work/claude-opus-5-5",
    kind: "auth",
    reason: "Atlas paused (claude-bridge-work/claude-opus-5-5): 401 Unauthorized: OAuth token expired",
    consecutive_failures: 1,
    since_ts: NOW - 3 * 3600 - 30,
  },
  receipts: RECEIPTS,
  verifying: [],
};
const RUNNING = {
  harness_health: { paused: false, model: "m", auth_paused_model: "", kind: "ok", reason: "", consecutive_failures: 0, since_ts: 0 },
  receipts: { window_days: 14, verified_count: 0, items: [] },
  verifying: [],
};

const PCASE = {
  case_id: "case_pc_1",
  status: "change_ready",
  title: "Adopted custom subagents disappear",
  severity_tier: 2,
  friction_minutes: 38.4,
  distinct_root_sessions: 2,
  distinct_projects: 2,
  evidence_refs: ["sess_8879d3a3aaaaaaaa#14", "sess_941f68ebbbbbbbbb#6"],
  target_kind: "deckhand",
  target_name: "deckhand",
  core_stamped: true,
  unverified_source: false,
  counter_query: "papercut/deckhand:pi-subagents-agents",
  baseline_hits: 2,
  baseline_uses: 0,
  baseline_rate: 0,
  watching: "papercut/deckhand:pi-subagents-agents (baseline: 2 sessions)",
};
const prop = (id: string, kind: string, summary: string, extra: Record<string, unknown> = {}) => ({
  id,
  kind,
  signature: "",
  scope_key: "",
  scope_projects: "",
  scope_harnesses: "",
  scope_models: "",
  session_id: "",
  summary,
  why: "",
  suggested_scope: "",
  seen_sessions: 1,
  similar_to: "",
  conflict_note: "",
  delivery: "",
  target_file: "",
  preview: "",
  capacity_note: "",
  target_locked: false,
  created_ts: NOW - 3 * 3600 - 30,
  ...extra,
});
const PROPOSALS = [
  prop("p1", "fix_brief", "Adopted custom subagents disappear from pi-subagents", {
    delivery: "Fix Brief ready: open a pre-filled Fix Session (never auto-submitted). Approve once it is fixed: Deckhand verifies it over 7-14 days and may reopen it.",
    case_id: "case_pc_1",
    case: PCASE,
    payload: {
      fix_target_kind: "deckhand",
      fix_target_name: "deckhand",
      fix_core_stamped: true,
      fix_unverified_source: false,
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
  case_id: "case_x",
  source_kind: "papercut",
  severity_tier: 2,
  status: "observed",
  title: "",
  summary: "",
  cause: "",
  target_kind: "",
  target_name: "",
  counter_query: "",
  normalizer_ver: 1,
  baseline_hits: 0,
  baseline_uses: 0,
  baseline_rate: 0,
  current_hits: 0,
  current_uses: 0,
  current_rate: 0,
  friction_minutes: 0,
  distinct_root_sessions: 0,
  distinct_projects: 0,
  root_session_keys: [],
  evidence_refs: [],
  origin_project_id: 0,
  core_stamped: true,
  unverified_source: false,
  muted: false,
  last_seen_ts: NOW - 7200,
  ...extra,
});
const CASES = [
  caseRow({
    case_id: "case_brk",
    severity_tier: 1,
    source_kind: "tool_problem",
    title: "MCP server failed to launch",
    counter_query: "detector=recurring_failure;key=mcp:launch",
    target_kind: "tool",
    target_name: "mcp",
    friction_minutes: 40,
    distinct_root_sessions: 4,
    distinct_projects: 2,
    evidence_refs: ["sess_aaaaaaaaaaaaaaaa#3"],
    baseline_hits: 5,
    baseline_uses: 40,
    last_finding_summary: "The MCP binary moved",
    last_confidence: "high",
    last_investigated_ts: NOW - 86400 - 30,
    core_stamped: false,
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
const CASES_LIST = { count: CASES.length, total: CASES.length, muted_count: 1, last_curator_scan_ts: 0, cases: CASES, verifying: VERIFYING, receipts: RECEIPTS, curator_inventory: { skills: 1, agent_skills: 0, papercuts: 2, ts: NOW } };
const card = (root: FakeElement, id: string) => root.find((el) => el.getAttribute("data-case") === id)!;
const kindCard = (root: FakeElement, kind: string) => root.find((el) => el.getAttribute("data-kind") === kind)!;

const sha = (s: string) => createHash("sha256").update(s, "utf8").digest("hex");

// ---- the fake DOM stays cheap to assert about ----

test("fakedom: an element inspects as itself, as node:assert inspects a failing value (no whole-document diff)", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app } = toastingApp((c) => (c.type === "proposal_list" ? { ok: true, data: { count: PROPOSALS.length, proposals: PROPOSALS } } : { ok: true, data: RUNNING }));
    await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "inbox" }));
    const card = kindCard(root, "skill_patch");
    // node:assert's own options (lib/internal/assert/assertion_error.js): a diff of these lines costs
    // memory quadratic in their count, so an element must not pull in its parents, children or document
    const lines = inspect(card, { compact: false, customInspect: false, depth: 1000, maxArrayLength: Infinity, showHidden: false, showProxy: false, sorted: true, getters: true }).split("\n").length;
    assert.ok(lines < 200, `a card inspects to ${lines} lines`);
    const t0 = Date.now();
    assert.throws(() => assert.equal(card, null, "a failing assertion about an element"));
    assert.ok(Date.now() - t0 < 1000, "and failing on it is quick");
  });
});

// ---- helpers ----

test("Case sections: every status the core writes goes in exactly one section", async () => {
  const { H } = await loadBundle(EXPORTS);
  const place: Record<string, [string, string]> = {
    observed: ["main", "muted"],
    investigating: ["main", "muted"],
    change_ready: ["main", "muted"],
    applied: ["main", "muted"],
    no_effect: ["main", "muted"],
    regressed: ["main", "muted"],
    inconclusive: ["main", "muted"],
    resolved: ["closed", "closed"], // also a dismissed or auto-retired Case
    verified: ["closed", "closed"],
    unverifiable: ["closed", "closed"],
  };
  for (const [status, [open, whenMuted]] of Object.entries(place)) {
    assert.equal(H.caseSection({ status, muted: false }), open, status);
    assert.equal(H.caseSection({ status, muted: true }), whenMuted, `${status}, muted`);
  }
  assert.equal(H.caseStatusChip({ case_id: "a", status: "investigating" }), "Investigating…");
  assert.equal(H.caseStatusChip({ case_id: "a", status: "applied" }, [{ case_id: "a", title: "", applied_ts: 0, days_left: 3, awaiting_sweep: false }]), "Verifying (3d left)");
  assert.equal(H.caseStatusChip({ case_id: "a", status: "applied" }, [{ case_id: "a", title: "", applied_ts: 0, days_left: 0, awaiting_sweep: true }]), "Verifying (awaiting sweep)");
  assert.equal(H.caseStatusChip({ case_id: "a", status: "observed" }), "");
  // the window's chips (ui_atlas_cases.odin atlas_case_status)
  for (const [status, chip] of [
    ["change_ready", "Fix waiting in Inbox"],
    ["no_effect", "Fix had no effect"],
    ["regressed", "Came back after fix"],
    ["inconclusive", "Inconclusive"],
    ["applied", "Verifying"],
  ]) assert.equal(H.caseStatusChip({ case_id: "a", status }), chip, status);
  assert.equal(H.caseStatusChip({ case_id: "a", status: "applied" }, [{ case_id: "a", title: "", applied_ts: 0, days_left: -2, awaiting_sweep: false }]), "Verifying (0d left)");
  assert.equal(H.closedStatusLabel({ status: "resolved", auto_retired_ts: 5 }), "Auto-retired");
  assert.equal(H.closedStatusLabel({ status: "resolved" }), "Resolved");
});

test("harness helpers: SHA-256 and the problem id hash match the core's; the lines read as the window's", async () => {
  const { H } = await loadBundle(EXPORTS);
  for (const s of ["", "abc", "a".repeat(55), "a".repeat(64), "x".repeat(300), "polling_loop\u0000bash:sleep 5 é 🚀"]) assert.equal(H.sha256Hex(s), sha(s), `sha256 of ${s.length} chars`);
  assert.equal(H.problemIdHash("polling_loop", "bash:sleep 5"), sha("polling_loop\u0000bash:sleep 5").slice(0, 12));
  assert.deepEqual(H.caseDetector({ source_kind: "tool_problem", counter_query: "detector=polling_loop;key=a;key=b" }), { detector: "polling_loop", key: "a;key=b" });
  assert.equal(H.caseDetector({ source_kind: "papercut", counter_query: "detector=x;key=y" }), null);
  assert.equal(H.verifyingHeadline([]), "Nothing needs you");
  const v = (days_left: number, awaiting_sweep = false) => ({ case_id: "a", title: "", applied_ts: 0, days_left, awaiting_sweep });
  assert.equal(H.verifyingHeadline([v(5), v(9)]), "Nothing needs you · 2 fixes being verified (5d left)");
  assert.equal(H.verifyingHeadline([v(9), v(4)]), "Nothing needs you · 2 fixes being verified (4d left)", "the soonest, not the first");
  assert.equal(H.verifyingHeadline([v(0, true), v(6)]), "Nothing needs you · 2 fixes being verified (6d left)", "one awaiting the weekly pass does not count");
  assert.equal(H.verifyingHeadline([v(3), v(0)]), "Nothing needs you · 2 fixes being verified (due today)");
  assert.equal(H.verifyingHeadline([v(0, true)]), "Nothing needs you · 1 fix being verified (awaiting the weekly check)");
  assert.equal(H.verifyingWhen(v(0)), "due today");
  assert.equal(H.verifyingWhen(v(4)), "4d left");
  assert.equal(H.verifyingWhen(v(4, true)), "awaiting the weekly check");
  // a Case row's reach (ui_atlas_cases.odin) and a card's cost (atlas_card_cost)
  assert.equal(H.reachLine({ friction_minutes: 38.4, distinct_root_sessions: 2, distinct_projects: 2 }), "38 min across 2 sessions (2 repos)");
  assert.equal(H.reachLine({ friction_minutes: 1, distinct_root_sessions: 1, distinct_projects: 1 }), "1 min across 1 session");
  assert.equal(H.reachLine({ friction_minutes: 0.4, distinct_root_sessions: 1, distinct_projects: 0 }), "under 1 min across 1 session");
  assert.equal(H.reachLine({ friction_minutes: 150, distinct_root_sessions: 3, distinct_projects: 0 }), "2.5 h across 3 sessions");
  const withCase = (friction_minutes: number, distinct_root_sessions: number, distinct_projects = 1) => ({ kind: "x", seen_sessions: 4, case: { case_id: "c", friction_minutes, distinct_root_sessions, distinct_projects } }) as any;
  assert.equal(H.proposalCost(withCase(24, 3)), "24 min across 3 sessions");
  assert.equal(H.proposalCost(withCase(0.5, 0)), "under 1 min");
  assert.equal(H.proposalCost(withCase(0, 2, 3)), "seen in 2 sessions (3 repos)");
  assert.equal(H.proposalCost({ kind: "x", seen_sessions: 3 } as any), "came up in 3 sessions");
  assert.equal(H.proposalCost({ kind: "x", seen_sessions: 1 } as any), "");
  // a triggered lesson's heading (atlas_card_trigger_heading)
  assert.equal(H.triggerLine("err_sig", "ModuleNotFoundError: tomllib"), "Shown when an error matches ModuleNotFoundError: tomllib:");
  assert.equal(H.triggerLine("op_class", " git push "), "Shown when a command matches git push:");
  assert.equal(H.triggerLine("path_glob", "web/**/*.ts"), "Shown when a file matches web/**/*.ts:");
  assert.equal(H.triggerLine("op_class", ""), "Shown when a command matches:");
  // the actions the core writes (curator_sweep.odin curator_item), in atlas_cleanup_item_text's words
  assert.equal(H.cleanupItemLine("file::0:MEMORY.md"), "In MEMORY.md:");
  assert.equal(H.cleanupItemLine("file::0:"), "", "a file marker with no file is not a line");
  assert.equal(H.cleanupItemLine("keep:mem_a1:3:MEMORY.md"), "Keep note ^mem_a1 (the copy that stays)");
  assert.equal(H.cleanupItemLine("archive:mem_b2:1:mem_a1"), "Archive note ^mem_b2 (a copy of ^mem_a1)", "dedup: the note that stays");
  assert.equal(H.cleanupItemLine("archive:mem_b2:1:notes/old.md"), "Archive note ^mem_b2 (notes/old.md)");
  assert.equal(H.cleanupItemLine("archive:mem_b2:1:"), "Archive note ^mem_b2");
  assert.equal(H.cleanupItemLine("promote:mem_c3:2:user"), "Move note ^mem_c3 to USER.md (read every session)");
  assert.equal(H.cleanupItemLine("promote:mem_d4:2:memory"), "Move note ^mem_d4 to MEMORY.md (read every session)");
  assert.equal(H.cleanupItemLine("promote:mem_d4:2:"), "Move note ^mem_d4 to every session");
  assert.equal(H.cleanupItemLine("skill:old-helper:4:"), "Archive unused skill old-helper");
  assert.equal(H.cleanupItemLine("later:x:1:y"), "later x", "an action this page does not know reads as itself");
  assert.equal(H.cleanupItemLine("odd"), "odd");
  assert.equal(H.cleanupOpLabel("dedup_merge"), "duplicate notes");
  assert.equal(H.cleanupOpLabel("archive_stale"), "unused notes and skills");
  assert.equal(H.cleanupOpLabel("migrate_recall"), "Recall notes");
  // a mute's end (atlas_case_muted_for)
  const now = 1_000_000;
  assert.equal(H.muteEndsLine({ mute_expires_ts: 0 } as any, now), "Muted");
  assert.equal(H.muteEndsLine({ mute_expires_ts: now + 3600 } as any, now), "Muted for less than a day more");
  assert.equal(H.muteEndsLine({ mute_expires_ts: now - 60 } as any, now), "Muted for less than a day more");
  assert.equal(H.muteEndsLine({ mute_expires_ts: now + 86400 } as any, now), "Muted for 1 more day");
  assert.equal(H.muteEndsLine({ mute_expires_ts: now + 86401 } as any, now), "Muted for 2 more days");
  assert.equal(H.healthReason("Atlas paused (p/m (beta)): auth error"), "auth error");
  assert.equal(H.healthReason("Atlas paused (p/m): repeated failures"), "repeated failures");
  assert.equal(H.healthReason("provider down"), "provider down");
  assert.equal(H.healthHeadline(undefined, "anthropic/m"), "Auth expired on anthropic/m");
  assert.equal(H.healthHeadline({ kind: "failures", model: "p/m" }), "Repeated failures on p/m");
});

// ---- pinned: Harness Health and Receipts ----

test("Pinned (phone drawer): the paused banner and Receipts sit above the body on every tab; Switch Model and Retry are a note", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app, commands, toasts } = toastingApp((c) => (c.type === "atlas_overview" ? { ok: true, data: PAUSED } : { ok: true, data: {} }), { phone: true });
    await mount(bundle, root, app, bundle.h(bundle.AtlasPage, { phone: true }));
    assert.deepEqual(commands, [{ type: "atlas_overview" }], "opening on Chat reads the overview, nothing else");
    const page = root.one("atlas-page")!;
    const kids = page.childNodes.filter((n: any) => n.nodeType === 1) as FakeElement[];
    assert.deepEqual(
      kids.map((k) => (k.hasClass("atlas-page-head") ? "head" : k.hasClass("atlas-pinned") ? "pinned" : k.hasClass("atlas-page-body") ? "body" : "?")),
      ["head", "pinned", "body"],
    );
    const banner = root.one("atlas-health")!;
    assert.equal(banner.getAttribute("role"), "status");
    assert.equal(text(banner), "⚠ Atlas paused · Auth expired on claude-bridge-work/claude-opus-5-5 401 Unauthorized: OAuth token expired · paused 3h ago Switch model or retry at your Mac");
    assert.equal(text(root.one("atlas-receipts")), "✓ Receipts (last 14d): 2 fixes verified MCP launch errors 12 → 0 (18 runs) art-studio skill recovery errors 7 → 1 (14 runs)");
    noMacButtons(root);
    // another tab: still pinned
    page.find((el) => el.getAttribute("role") === "tab" && text(el).startsWith("Insights"))!.click();
    await flush();
    assert.ok(root.one("atlas-health") && root.one("atlas-receipts"), "pinned on Insights too");
    noMacOnly(commands);
    assert.deepEqual(toasts, []);
  });
});

test("Pinned: nothing while running with no receipts; an older core's auth pause; a failed read shows inline and toasts nothing", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    let answer: any = { ok: true, data: RUNNING };
    const { app, toasts } = toastingApp(() => answer);
    await mount(bundle, root, app, bundle.h(bundle.AtlasPinned, {}));
    assert.equal(root.one("atlas-pinned"), null, "no strip at all");

    bundle.render(null, root as unknown as Element);
    answer = { ok: true, data: { auth_paused_model: "anthropic/m", receipts: { items: [] } } };
    await mount(bundle, root, app, bundle.h(bundle.AtlasPinned, {}));
    assert.match(text(root.one("atlas-health")), /Atlas paused · Auth expired on anthropic\/m Switch model or retry at your Mac/);
    assert.equal(root.one("atlas-receipts"), null, "no Receipts without one");

    bundle.render(null, root as unknown as Element);
    answer = { ok: false, error: "core busy" };
    await mount(bundle, root, app, bundle.h(bundle.AtlasPinned, {}));
    assert.equal(root.one("atlas-health"), null);
    assert.equal(text(root.one("atlas-warn-line")), "Atlas's status: core busy");
    assert.deepEqual(toasts, []);
  });
});

test("Pinned re-reads in a mounted Main (the Atlas session): a pause that starts after mount shows and a later clear hides it (the view section's pause fields); a reconnect reads again", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    let answer: any = { ok: true, data: RUNNING };
    const { app, store, commands } = toastingApp((c) => (c.type === "atlas_overview" ? answer : { ok: true, data: {} }), {
      sections: {
        sessions: { open_sessions: [{ id: 100, machine: 0, agent: "pi", pi_session_id: "h", project_id: 0, cwd: "/h", active_tab: 99, home: true, title: "Atlas" }], current_session: 100, home: 100 },
        "tabs:100": [],
        view: { layout: { left_open: false, right_open: false, left_width: 300, right_width: 320, left_tab: "sessions", collapsed: [] } },
      },
    });
    const reads = () => commands.filter((c) => c.type === "atlas_overview").length;
    const view = async (v: Record<string, unknown>) => {
      store.applyDelta({ version: store.version + 1, sections: { view: { layout: { left_open: false, right_open: false, left_width: 300, right_width: 320, left_tab: "sessions", collapsed: [] }, ...v } } } as any);
      await flush();
    };
    app.route = { screen: "session", session: 100, project: 0 };
    await mount(bundle, root, app, bundle.h(bundle.Main, {})); // mounted once: only the store changes below
    assert.ok(root.one("phone-screen"), "the Atlas session's screen");
    assert.equal(root.one("atlas-pinned"), null);
    assert.equal(reads(), 1);

    // the pause starts: the view section says so, the strip reads the overview again
    answer = { ok: true, data: PAUSED };
    await view({ auth_paused_model: "claude-bridge-work/claude-opus-5-5" });
    assert.equal(reads(), 2);
    assert.match(text(root.one("atlas-health")), /Atlas paused · Auth expired on claude-bridge-work\/claude-opus-5-5/);

    // an unrelated change: no read
    store.applyDelta({ version: store.version + 1, sections: { settings: { settings: { agent_name: "Atlas" } } } } as any);
    await flush();
    assert.equal(reads(), 2);

    // it clears (retried at the Mac): hidden again
    answer = { ok: true, data: RUNNING };
    await view({});
    assert.equal(reads(), 3);
    assert.equal(root.one("atlas-health"), null);

    // a provider error the same way
    answer = { ok: true, data: { ...RUNNING, harness_health: { ...RUNNING.harness_health, paused: true, kind: "provider", model: "p/m", reason: "provider overloaded" } } };
    await view({ review_provider_error: "provider overloaded" });
    assert.match(text(root.one("atlas-health")), /Provider error on p\/m provider overloaded/);

    // the link drops (no read while down) and comes back: read again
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
    assert.equal(root.one("atlas-health"), null);
    assert.equal(root.all("atlas-pinned").length, 0);
  });
});

// The retry clock, by hand: what is waiting and after how long, and running it.
function fakeClock(bundle: any) {
  const saved = { ...bundle.overviewClock };
  const timers = new Map<number, { fn: () => void; ms: number }>();
  let next = 1;
  bundle.overviewClock.set = (fn: () => void, ms: number) => (timers.set(next, { fn, ms }), next++);
  bundle.overviewClock.clear = (id: number) => void timers.delete(id);
  return {
    pending: () => [...timers.values()].map((t) => t.ms),
    async fire() {
      const [id, t] = [...timers.entries()][0];
      timers.delete(id);
      t.fn();
      await flush();
    },
    restore: () => Object.assign(bundle.overviewClock, saved),
  };
}

test("Pinned: a failed read retries after 3, 10 and 30 s, then every 60 s, and at once when the page shows again, so an error never stays pinned", async () => {
  const bundle = await loadBundle(EXPORTS);
  const clock = fakeClock(bundle);
  try {
    assert.deepEqual([...bundle.OVERVIEW_RETRY_MS, bundle.OVERVIEW_SLOW_RETRY_MS], [3000, 10000, 30000, 60000]);
    await withDom(bundle, async ({ root }) => {
      let fails = 100;
      const { app, commands, toasts } = toastingApp(() => (fails-- > 0 ? { ok: false, error: "core busy" } : { ok: true, data: RUNNING }));
      await mount(bundle, root, app, bundle.h(bundle.AtlasPinned, {}));
      assert.equal(commands.length, 1);
      assert.equal(text(root.one("atlas-warn-line")), "Atlas's status: core busy");
      const waits: number[] = [];
      for (let i = 0; i < 5; i++) {
        waits.push(...clock.pending());
        await clock.fire();
      }
      assert.deepEqual(waits, [3000, 10000, 30000, 60000, 60000], "the quick retries, then the slow one, and it keeps going");
      assert.equal(commands.length, 6);
      assert.deepEqual(clock.pending(), [60000]);
      assert.equal(root.all("atlas-warn-line").length, 1);

      // the page shows again: read at once, and only one retry stays waiting
      const doc = (globalThis as any).document;
      doc.visibilityState = "visible";
      doc.dispatchEvent(new FakeEvent("visibilitychange"));
      await flush();
      assert.equal(commands.length, 7);
      assert.equal(clock.pending().length, 1);

      // it works again: the error goes, no retry waits, and showing the page does not read
      fails = 0;
      await clock.fire();
      assert.equal(commands.length, 8);
      assert.equal(root.one("atlas-pinned"), null, "the error went with the good read");
      assert.deepEqual(clock.pending(), []);
      doc.dispatchEvent(new FakeEvent("visibilitychange"));
      await flush();
      assert.equal(commands.length, 8, "nothing to retry");

      // a failure, then the strip goes: its retry goes with it
      fails = 100;
      (app.link as any).serial++;
      app.store.applyDelta({ version: app.store.version + 1, sections: {} } as any);
      await flush();
      assert.equal(clock.pending().length, 1);
      bundle.render(null, root as unknown as Element);
      assert.deepEqual(clock.pending(), []);
      doc.dispatchEvent(new FakeEvent("visibilitychange"));
      await flush();
      assert.equal(commands.length, 9, "no read once no strip shows");
      assert.deepEqual(toasts, []);
    });
  } finally {
    clock.restore();
  }
});

test("Pinned and Inbox share one overview read: Refresh reads it once, and a failure is said once (by the strip)", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    let answer: any = { ok: true, data: RUNNING };
    const { app, commands, toasts } = toastingApp((c) => (c.type === "atlas_overview" ? answer : c.type === "proposal_list" ? { ok: true, data: { count: 0, proposals: [] } } : { ok: true, data: {} }), {
      sections: { settings: { settings: { atlas_learns: true } } },
    });
    const reads = () => commands.filter((c) => c.type === "atlas_overview").length;
    await mount(bundle, root, app, bundle.h("div", {}, bundle.h(bundle.AtlasPinned, {}), bundle.h(bundle.AtlasViewPanel, { view: "inbox" })));
    assert.equal(reads(), 1, "opening: one read for the strip and Inbox");
    root.button("Refresh")!.click();
    await flush();
    assert.equal(reads(), 2, "Refresh: one more");

    answer = { ok: false, error: "overview timed out" };
    root.button("Refresh")!.click();
    await flush();
    assert.equal(reads(), 3);
    assert.deepEqual(root.all("atlas-warn-line").map(text), ["Atlas's status: overview timed out"], "one error line, the strip's");
    assert.equal(root.one("atlas-empty-card"), null, "and no Nothing needs you");
    assert.deepEqual(toasts, []);
  });
});

test("Pinned: Inbox's and Cases' Refresh have the strip read again", async () => {
  const bundle = await loadBundle(EXPORTS);
  for (const view of ["inbox", "insights"]) {
    await withDom(bundle, async ({ root }) => {
      let answer: any = { ok: true, data: RUNNING };
      const { app, commands } = toastingApp((c) =>
        c.type === "atlas_overview" ? answer : c.type === "proposal_list" ? { ok: true, data: { count: 0, proposals: [] } } : c.type === "atlas_cases_list" ? { ok: true, data: { ...CASES_LIST, cases: [] } } : { ok: true, data: {} },
      );
      await mount(bundle, root, app, bundle.h("div", {}, bundle.h(bundle.AtlasPinned, {}), bundle.h(bundle.AtlasViewPanel, { view })));
      assert.equal(root.one("atlas-health"), null);
      answer = { ok: true, data: PAUSED };
      const reads = commands.filter((c) => c.type === "atlas_overview").length;
      root.button("Refresh")!.click();
      await flush();
      assert.ok(commands.filter((c) => c.type === "atlas_overview").length >= reads + 1, `${view}: the strip read again`);
      assert.ok(root.one("atlas-health"), `${view}: the pause shows`);
    });
  }
});

// ---- Inbox ----

test("Inbox: one card shape for every kind, with its header, cause, body, evidence refs and Watching; Approve and Dismiss are a note", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app, commands, toasts } = toastingApp((c) =>
      c.type === "proposal_list" ? { ok: true, data: { count: PROPOSALS.length, proposals: PROPOSALS } } : c.type === "atlas_overview" ? { ok: true, data: { ...RUNNING, total_pending: 7 } } : { ok: true, data: {} },
    );
    await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "inbox" }));
    assert.deepEqual(commands.map((c) => c.type).sort(), ["atlas_overview", "proposal_list"]);
    assert.deepEqual(commands.find((c) => c.type === "proposal_list"), { type: "proposal_list", brief: true });

    const fix = kindCard(root, "fix_brief");
    assert.equal(text(fix.one("atlas-card-row")), "Fix brief deckhand · 38 min across 2 sessions (2 repos) 3h ago");
    assert.match(text(fix), /Adopted custom subagents disappear from pi-subagents Cause: Deckhand moved blender-artist\.md out of ~\/\.pi\/agent\/agents\//);
    assert.match(text(fix), /Suggested fix \(from the investigation, not verified\): Load custom roles/);
    assert.deepEqual(fix.all("atlas-ref").map(text), ["sess_8879d3a3aaaaaaaa#14", "sess_941f68ebbbbbbbbb#6", "sess_cccccccccccccccc#2"], "the Case's refs then the brief's, once each");
    assert.match(text(fix), /Watching: papercut\/deckhand:pi-subagents-agents \(baseline: 2 sessions\)/);
    assert.equal(text(fix).split("Approve once it is fixed: Deckhand verifies it over 7-14 days and may reopen it.").length - 1, 1, "the approval line once, as the core's delivery has it");
    assert.match(text(fix), /Fix Brief ready: open a pre-filled Fix Session \(never auto-submitted\)\./);
    assert.deepEqual(fix.all("atlas-mac-note").map(text), ["Approve or dismiss at your Mac", "· Fix Session: at your Mac"]);
    assert.equal(fix.button("Details"), null, "a v2 card shows its body on the card");

    const sp = kindCard(root, "skill_patch");
    assert.match(text(sp.one("atlas-card-row")), /^Skill patch art-studio \(v6 → v7\) · 24 min across 3 sessions 3h ago$/);
    assert.deepEqual(sp.all("atlas-diff-add").map(text), ["+ ## Error Recovery", "+ - Unresolved MCP selector `blender`: verify live server metadata first."]);
    assert.match(text(sp), /Evidence: sess_3f21a904dddddddd#9 Watching: skill_friction\/art-studio \(baseline: 3 in 7 runs\)/);

    const rule = kindCard(root, "rule_proposal");
    assert.match(text(rule), /^Rule app\/AGENTS\.md 3h ago Run the web checks before a PR ⚠ Loosens a safety rule \+ Run `npm run check` in web\/ before a PR\./);
    assert.ok(rule.hasClass("warn"));

    const lesson = kindCard(root, "triggered_lesson");
    assert.match(text(lesson), /^Triggered lesson deckhand 3h ago Use the Homebrew python for tomllib Shown when an error matches ModuleNotFoundError: tomllib: \+ Put \/opt\/homebrew\/bin first on PATH\./);

    const hyg = kindCard(root, "hygiene_cleanup");
    assert.match(text(hyg), /^Hygiene cleanup unused notes and skills 3h ago Archive 2 of 5 stale notes 2 notes nobody recalled in 90 days/);
    assert.deepEqual(hyg.all("atlas-cleanup-list")[0].findAll((el) => el.localName === "li").map(text), ["Archive note ^mem_b2 (notes/old.md)", "Archive unused skill old-helper"]);

    const prof = kindCard(root, "subagent_profile");
    assert.match(text(prof.one("atlas-card-row")), /^Subagent profile reviewer 3h ago$/);
    const mem = kindCard(root, "memory");
    assert.match(text(mem.one("atlas-card-row")), /^Memory note MEMORY\.md 3h ago$/);
    mem.button("Details")!.click();
    await flush();
    assert.equal(mem.button("Hide details")!.getAttribute("aria-expanded"), "true");
    assert.match(text(mem), /Text added to MEMORY\.md: \+ Prefer rg over grep/);

    assert.equal(root.all("atlas-mac-note").length, PROPOSALS.length + 1, "every card has the note (and the core-stamped brief its Fix Session one)");
    noMacButtons(root);
    noMacOnly(commands);
    assert.deepEqual(toasts, []);
  });
});

test("Inbox on a phone: the note says Take Back first", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app } = toastingApp((c) => (c.type === "proposal_list" ? { ok: true, data: { count: 1, proposals: [PROPOSALS[0]] } } : { ok: true, data: RUNNING }), { phone: true });
    await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "inbox", phone: true }));
    assert.equal(text(root.one("atlas-mac-note")), "Approve or dismiss at your Mac (Take Back first)");
  });
});

test("Inbox: the honest empty state counts the fixes being verified; without any, Nothing needs you", async () => {
  const bundle = await loadBundle(EXPORTS);
  const verifying = [
    { case_id: "c1", title: "MCP launch errors", applied_ts: NOW - 9 * 86400, days_left: 5, awaiting_sweep: false },
    { case_id: "c2", title: "Skill friction in art-studio", applied_ts: NOW - 86400, days_left: 13, awaiting_sweep: false },
  ];
  for (const [list, head, rows] of [
    [verifying, "Nothing needs you · 2 fixes being verified (5d left)", ["MCP launch errors · 5d left", "Skill friction in art-studio · 13d left"]],
    [[{ ...verifying[0], days_left: 0, awaiting_sweep: true }], "Nothing needs you · 1 fix being verified (awaiting the weekly check)", ["MCP launch errors · awaiting the weekly check"]],
    [[], "Nothing needs you", []],
  ] as const) {
    await withDom(bundle, async ({ root }) => {
      const { app } = toastingApp((c) => (c.type === "proposal_list" ? { ok: true, data: { count: 0, proposals: [] } } : { ok: true, data: { ...RUNNING, total_pending: 0, verifying: list } }), {
        sections: { settings: { settings: { atlas_learns: true } } },
      });
      await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "inbox" }));
      const empty = root.one("atlas-empty-card")!;
      assert.equal(text(empty.find((el) => el.localName === "strong")), head);
      assert.deepEqual(empty.findAll((el) => el.localName === "li").map(text), rows);
    });
  }
});

test("Inbox: a failed load clears the last list and shows the error inline, no toast", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    let fail = false;
    const { app, toasts } = toastingApp((c) =>
      c.type === "proposal_list" ? (fail ? { ok: false, error: "proposals unreadable" } : { ok: true, data: { count: 1, proposals: [PROPOSALS[0]] } }) : { ok: true, data: RUNNING },
    );
    await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "inbox" }));
    assert.ok(kindCard(root, "fix_brief"));
    fail = true;
    root.button("Refresh")!.click();
    await flush();
    assert.equal(kindCard(root, "fix_brief"), null, "no stale card");
    assert.equal(root.one("atlas-empty-card"), null, "and no empty state claiming nothing needs you");
    assert.equal(text(root.one("atlas-warn-line")), "proposals unreadable");
    assert.deepEqual(toasts, []);
  });
});

test("Inbox › skill patch: a patch error is a warning with no diff; stale, locked and You wrote this skill in the window's words, for the v2 patch and the older skill edit", async () => {
  const bundle = await loadBundle(EXPORTS);
  const sp = (id: string, extra: Record<string, unknown>) =>
    prop(id, "skill_patch", `Patch ${id}`, {
      delivery: "If you turn this on: appends an error recovery bullet to art-studio (v6).",
      payload: { skill_name: "art-studio", skill_op: "append_recovery", skill_patch_text: "- verify live server metadata first", skill_base_version: 6 },
      current_body_hash: "h",
      patch_diff: ["  ## Error Recovery", "+ - verify live server metadata first"],
      ...extra,
    });
  const list = [
    sp("err", {
      stale: true,
      patch_error: 'Target skill "art-studio" is archived and cannot be patched.',
      conflict_note: 'Target skill "art-studio" is archived and cannot be patched.',
      patch_diff: [],
      current_body_hash: "",
    }),
    sp("stale", { stale: true }),
    sp("locked", { stale: true, skill_locked: true, target_locked: true }),
    sp("mine", { skill_created_by: "user" }),
    // the older skill edit (kind skill with a skill_op): the window's legacy lines
    prop("old-stale", "skill", "Patch old-stale", { skill_name: "art-studio", skill_op: "append_recovery", current_body_hash: "h", stale: true, patch_diff: ["+ - a line"] }),
    prop("old-locked", "skill", "Patch old-locked", { skill_name: "art-studio", skill_op: "append_recovery", skill_locked: true, stale: true, skill_created_by: "user", patch_diff: ["+ - a line"] }),
  ];
  await withDom(bundle, async ({ root }) => {
    const { app } = toastingApp((c) => (c.type === "proposal_list" ? { ok: true, data: { count: list.length, proposals: list } } : { ok: true, data: RUNNING }));
    await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "inbox" }));
    const cards = root.all("atlas-card").filter((el) => el.getAttribute("data-kind") === "skill_patch" || el.getAttribute("data-kind") === "skill");
    const byTitle = (t: string) => cards.find((c) => text(c).includes(`Patch ${t}`))!;

    const err = byTitle("err");
    assert.ok(err.hasClass("warn"));
    assert.equal(err.one("atlas-diff-box"), null, "no diff for a patch that no longer applies");
    assert.equal(err.all("atlas-warn-line").map(text).join(" | "), '⚠ Target skill "art-studio" is archived and cannot be patched.', "the error once (the core repeats it as the conflict note)");
    assert.doesNotMatch(text(err), /The skill changed since/, "the error, not the stale line");

    const stale = byTitle("stale");
    assert.match(text(stale), /The skill changed since this was proposed: the diff is against its current text\. ## Error Recovery \+ - verify/);
    assert.deepEqual(stale.all("atlas-diff-add").map(text), ["+ - verify live server metadata first"]);

    const locked = byTitle("locked");
    assert.match(text(locked), /⚠ This skill is locked: unlock it before applying the patch\. The skill changed since this was proposed/);

    assert.match(text(byTitle("mine")), /You wrote this skill\./);
    assert.match(text(byTitle("mine")), /art-studio \(v6 → v7\)/, "the target as the window shows it (atlas_card_target)");

    const oldStale = text(byTitle("old-stale"));
    assert.match(oldStale, /Skill updated since proposed — showing fresh diff against current body\./);
    const oldLocked = text(byTitle("old-locked"));
    assert.match(oldLocked, /You wrote this skill ⚠ Skill "art-studio" is locked — unlock it before applying this edit/);
    assert.doesNotMatch(oldLocked, /showing fresh diff/, "locked: not offered as a fresh diff");
  });
});

test("Inbox › a stale rule proposal says why (the window's fallback without one) and still shows its rule; an unknown kind renders as a generic card", async () => {
  const bundle = await loadBundle(EXPORTS);
  const list = [
    prop("r1", "rule_proposal", "Run the web checks before a PR", {
      stale: true,
      delivery: "Rule proposal rp_7 is already approved.",
      conflict_note: 'Referenced rule proposal "rp_7" is already approved.',
      payload: { rule_text: "Run `npm run check` in web/ before a PR.", rule_target: "project:AGENTS.md", rule_id: "rp_7" },
    }),
    prop("r2", "rule_proposal", "A rule with no reason", { stale: true, payload: { rule_text: "x", rule_target: "AGENTS.md" } }),
    prop("u1", "future_kind", "Something a newer core proposes", { delivery: "If you turn this on: does a new thing.", target_file: "notes/new.md", preview: "+ a new line" }),
  ];
  await withDom(bundle, async ({ root }) => {
    const { app, commands } = toastingApp((c) => (c.type === "proposal_list" ? { ok: true, data: { count: list.length, proposals: list } } : { ok: true, data: RUNNING }));
    await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "inbox" }));
    const rule = kindCard(root, "rule_proposal");
    assert.ok(rule.hasClass("warn"));
    assert.match(text(rule), /Rule proposal rp_7 is already approved\. ⚠ Referenced rule proposal "rp_7" is already approved\./);
    assert.equal(text(rule.one("atlas-diff-box")), "+ Run `npm run check` in web/ before a PR.", "the rule, as the window shows it");
    const r2 = root.all("atlas-card").find((el) => text(el).includes("A rule with no reason"))!;
    assert.match(text(r2), /^Rule global AGENTS\.md 3h ago A rule with no reason ⚠ This rule proposal is no longer pending\./);

    const u = kindCard(root, "future_kind");
    assert.equal(text(u.one("atlas-card-row")), "future_kind notes/new.md 3h ago");
    assert.match(text(u), /Something a newer core proposes If you turn this on: does a new thing\. Approve or dismiss at your Mac Details/);
    u.button("Details")!.click();
    await flush();
    assert.match(text(u), /\+ a new line/);
    noMacOnly(commands);
  });
});

test("Inbox: when the overview fails, the empty state says so instead of Nothing needs you", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app, toasts } = toastingApp((c) => (c.type === "proposal_list" ? { ok: true, data: { count: 0, proposals: [] } } : { ok: false, error: "overview timed out" }), {
      sections: { settings: { settings: { atlas_learns: true } } },
    });
    await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "inbox" }));
    assert.equal(text(root.one("atlas-warn-line")), "Atlas's status: overview timed out", "no strip here: Inbox says it");
    assert.equal(root.one("atlas-empty-card"), null);
    assert.doesNotMatch(text(root), /Nothing needs you/);
    assert.deepEqual(toasts, []);
  });
});

test("Inbox › fix brief: Unverified source only for an unverified Case's brief, not for every unstamped one", async () => {
  const bundle = await loadBundle(EXPORTS);
  const brief = (id: string, kase: Record<string, unknown>, stamped: boolean) =>
    prop(id, "fix_brief", `Brief ${id}`, {
      case_id: kase.case_id,
      case: { ...PCASE, ...kase },
      payload: { fix_target_kind: "deckhand", fix_target_name: "deckhand", fix_core_stamped: stamped, fix_unverified_source: !stamped },
    });
  const list = [
    // a detector Case's brief: the core marks every unstamped brief fix_unverified_source
    brief("det", { case_id: "case_det", core_stamped: false, unverified_source: false }, false),
    // an unstamped papercut's: a report Deckhand did not stamp
    brief("pc", { case_id: "case_pc_un", core_stamped: false, unverified_source: true }, false),
    brief("ok", { case_id: "case_ok", core_stamped: true, unverified_source: false }, true),
  ];
  await withDom(bundle, async ({ root }) => {
    const { app, commands } = toastingApp((c) => (c.type === "proposal_list" ? { ok: true, data: { count: list.length, proposals: list } } : { ok: true, data: RUNNING }));
    await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "inbox" }));
    const byTitle = (t: string) => root.all("atlas-card").find((el) => text(el).includes(`Brief ${t}`))!;
    const det = byTitle("det");
    assert.doesNotMatch(text(det), /Unverified source/, "a detector Case's brief: no warning");
    assert.deepEqual(det.all("atlas-mac-note").map(text), ["Approve or dismiss at your Mac"], "not core-stamped: no Fix Session");
    const pc = byTitle("pc");
    assert.match(text(pc), /Unverified source: Deckhand did not stamp this report itself\. Check the evidence before you act on it\./);
    assert.deepEqual(pc.all("atlas-mac-note").map(text), ["Approve or dismiss at your Mac"]);
    const ok = byTitle("ok");
    assert.doesNotMatch(text(ok), /Unverified source/);
    assert.deepEqual(ok.all("atlas-mac-note").map(text), ["Approve or dismiss at your Mac", "· Fix Session: at your Mac"]);
    noMacOnly(commands);
  });
});

// ---- Cases ----

const READY = caseRow({ case_id: "ready", status: "change_ready", linked_proposal_id: "p1", target_kind: "deckhand" });
const JOINED = { ...PCASE, case_id: "ready", links_proposal: true };
const LINKED = prop("p1", "memory", "Same", { case_id: "ready", case: JOINED, preview: "exact body" });

test("Cases → Inbox: missing, conflicting, stale and partial joins never open", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    let proposals: object[] = [];
    const { app, commands } = toastingApp((c) => ({ ok: true, data: c.type === "atlas_cases_list" ? { cases: [READY] } : c.type === "proposal_list" ? { proposals } : {} }));
    await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "insights" }));
    for (proposals of [
      [{ ...LINKED, case: { ...PCASE, case_id: "ready" } }], // older core, no backlink proof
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
    noMacOnly(commands);
  });
});

test("Cases → Inbox: linked V2 cards retain conflict and similarity warnings", async () => {
  const bundle = await loadBundle(EXPORTS);
  for (const phone of [false, true]) await withDom(bundle, async ({ root }) => {
    const lesson = { ...LINKED, kind: "triggered_lesson", conflict_note: "Conflicts with a rule", similar_to: "Similar to a note" };
    const { app, commands } = toastingApp((c) => ({ ok: true, data: c.type === "atlas_cases_list" ? { cases: [READY] } : { proposals: [lesson] } }), { phone });
    await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "insights", phone }));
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
    noMacOnly(commands);
  });
});

test("Cases → Inbox: late reads never steal focus or discard the Case draft on desktop and phone", async () => {
  const bundle = await loadBundle(EXPORTS);
  for (const phone of [false, true]) await withDom(bundle, async ({ root }) => {
    const cases = [READY, caseRow({ case_id: "empty", status: "change_ready" }), caseRow({ case_id: "old", status: "applied", linked_proposal_id: "p1" })];
    let finish!: (r: object) => void;
    const { app, commands } = toastingApp((c) => {
      if (c.type === "atlas_cases_list") return { ok: true, data: { cases } };
      if (c.type === "atlas_case_issue_draft") return { ok: true, data: { title: "Draft", body: "keep this open" } };
      if (c.type === "proposal_list") return new Promise((resolve) => { finish = resolve; });
    }, { phone });
    await mount(bundle, root, app, bundle.h(bundle.AtlasPage, { phone }));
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
    await flush();
    await flush();
    assert.equal(root.ownerDocument.activeElement, elsewhere, "the read must not take focus back");
    assert.equal(card(root, "ready"), origin, "same Case and scroll container");
    assert.deepEqual(commands.slice(before), [{ type: "proposal_list", brief: true }]);
    assert.match(text(origin), /exact body/);
    assert.doesNotMatch(text(origin), /wrong body/);
    assert.match(text(origin), /Approve or dismiss at your Mac/);
    assert.equal(origin.button("Hide proposal"), button);
    button.focus();
    button.click();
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
    noMacButtons(root);
    noMacOnly(commands);
  });
});

test("Cases → Inbox: a superseded reply cannot replace the newer proposal or survive Undo", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const cases = [READY, { ...READY, case_id: "b", linked_proposal_id: "b" }];
    const replies: ((r: any) => void)[] = [];
    const { app, commands } = toastingApp((c) => c.type === "proposal_list" ? new Promise((resolve) => replies.push(resolve)) : { ok: true, data: { cases } });
    await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "insights", phone: true }));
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
    bundle.atlasOverview(app).afterUndo();
    await Promise.resolve(); // the render before the reload effect runs
    assert.doesNotMatch(text(root), /newer/);
    await flush();
    noMacOnly(commands);
  });
});

test("Cases → Inbox: reconnect invalidates a held phone read; recovery is read-only", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const replies: ((r: any) => void)[] = [];
    const { app, store, commands } = toastingApp((c) => c.type === "proposal_list" ? new Promise((resolve) => replies.push(resolve)) : { ok: true, data: { cases: [READY] } }, { phone: true });
    const page = () => mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "insights", phone: true }));
    await page();
    root.button("View in Inbox")!.click();
    await flush();
    app.link.serial++;
    store.applyDelta({ version: store.version + 1, sections: {} } as any);
    // The old panel's reply can resolve before the parent re-renders on the next frame.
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
    noMacOnly(commands);
    noMacButtons(root);
  });
});

test("Cases → Inbox: desktop and phone refresh from an exact patch to the saved change, not verified impact", async () => {
  const bundle = await loadBundle(EXPORTS);
  for (const phone of [false, true]) await withDom(bundle, async ({ root }) => {
    const ready = { ...READY, applied_change_id: 0, source_kind: "skill_friction", target_kind: "skill", target_name: "widget-deploy" };
    const patch = prop("p1", "skill_patch", "Add check", {
      case_id: ready.case_id, case: { ...JOINED, target_kind: "skill", target_name: ready.target_name },
      skill_name: ready.target_name, skill_base_version: 2, skill_base_hash: "123456abcdef1234", patch_diff: ["+ 2. Check the logs."], patch_review: "reviewed",
      scope_projects: "widget", scope_harnesses: "pi", scope_models: "model-a",
    });
    let row = ready;
    let current: object = patch;
    const { app, commands } = toastingApp((c) => ({ ok: true, data: c.type === "proposal_list" ? { proposals: [current] } : { cases: [row] } }), { phone });
    await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "insights", phone }));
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
    const applied = card(root, "ready");
    assert.match(text(applied), /Last recorded change: #42/);
    assert.match(text(applied), /Verifying/);
    assert.doesNotMatch(text(applied), /Verified|View in Inbox|Check the logs/);
    noMacOnly(commands);
    noMacButtons(root);
  });
});

test("Cases → Inbox: an old Cases response cannot borrow the next Undo generation", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app, commands } = toastingApp(() => ({ ok: true, data: { cases: [READY] } }));
    await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "insights" }));
    const old = root.button("View in Inbox")!;
    bundle.atlasOverview(app).afterUndo();
    await Promise.resolve(); // before the passive effect clears and reloads Cases
    assert.equal(root.button("View in Inbox"), null);
    old.click();
    await flush();
    assert.ok(root.button("View in Inbox"));
    assert.equal(commands.filter((c) => c.type === "proposal_list").length, 0);
  });
});

test("Cases: each row's tier, source, reach, cause, last finding, refs and Watching; Investigate, Mute and Unmute are notes; Muted (N) lists expiry, reason and auto-lift", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app, commands, toasts } = toastingApp((c) => (c.type === "atlas_cases_list" ? { ok: true, data: CASES_LIST } : { ok: true, data: RUNNING }));
    await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "insights" }));
    assert.deepEqual(commands.find((c) => c.type === "atlas_cases_list"), { type: "atlas_cases_list", include_muted: true });

    const brk = card(root, "case_brk");
    assert.equal(text(brk.one("atlas-card-row")), "Harness / MCP breakage Detector mcp 2h ago");
    assert.match(text(brk), /MCP server failed to launch 40 min across 4 sessions \(2 repos\)/);
    assert.match(text(brk), /Last finding \(high confidence\), 1d ago: The MCP binary moved/);
    assert.deepEqual(brk.all("atlas-ref").map(text), ["sess_aaaaaaaaaaaaaaaa#3"]);
    assert.match(text(brk), /Watching: detector=recurring_failure;key=mcp:launch \(baseline: 5 in 40 runs\)/);
    assert.equal(text(brk.one("atlas-mac-note")), "Investigate at your Mac", "tier 1 is never muted");
    assert.ok(brk.button("Problem details"));
    assert.equal(brk.button("Preview Fix Session"), null, "a detector Case is not core-stamped: no Fix Session");
    assert.doesNotMatch(text(brk), /Unverified source/, "and no warning: it is not an unverified report");
    assert.equal(brk.button("Draft Issue"), null, "a tool target has no issue draft");

    const pc = card(root, "case_pc");
    assert.match(text(pc), /Cause: Moved out of the agents folder/);
    assert.equal(text(pc.one("atlas-mac-note")), "Investigate or Mute 30d at your Mac");
    assert.ok(pc.button("Draft Issue") && pc.button("Preview Fix Session"));
    assert.equal(pc.button("Problem details"), null, "a papercut has no detector rows");

    const un = card(root, "case_un");
    assert.match(text(un), /Unverified source/);
    assert.equal(un.button("Preview Fix Session"), null, "no Fix Session for an unverified Case");
    for (const id of ["case_poll", "case_poll9", "case_corr"]) {
      assert.equal(card(root, id).button("Preview Fix Session"), null, `${id}: not core-stamped, no Fix Session`);
      assert.doesNotMatch(text(card(root, id)), /Unverified source/, `${id}: no warning`);
    }

    // Muted (1): shut, then its row
    assert.equal(card(root, "case_m"), null);
    const mutedBtn = root.button("Muted (1)")!;
    assert.equal(mutedBtn.getAttribute("aria-expanded"), "false");
    mutedBtn.click();
    await flush();
    assert.equal(root.button("Muted (1)")!.getAttribute("aria-expanded"), "true");
    assert.equal(text(card(root, "case_m")), "Recurring friction A muted thing Muted for 12 more days Reason: noisy while migrating Lifts by itself if its rate doubles");
    assert.ok(root.findAll((el) => el.hasClass("atlas-mac-note") && text(el) === "Unmute at your Mac").length === 1);

    // the main list's chips: Investigating…, Verifying (Xd left), Verifying (awaiting sweep)
    assert.equal(text(card(root, "case_inv").one("atlas-card-row")), "Recurring friction Papercut Investigating… 2h ago");
    assert.match(text(card(root, "case_app").one("atlas-card-row")), /Verifying \(6d left\)/);
    assert.match(text(card(root, "case_sweep").one("atlas-card-row")), /Verifying \(awaiting sweep\)/);
    // Closed (2): shut, then compact rows with their status, no actions; a verified Case's summary
    assert.equal(card(root, "case_ver"), null);
    const closedBtn = root.button("Closed (2)")!;
    assert.equal(closedBtn.getAttribute("aria-expanded"), "false");
    closedBtn.click();
    await flush();
    assert.equal(root.button("Closed (2)")!.getAttribute("aria-expanded"), "true");
    assert.equal(text(card(root, "case_ver")), "Verified MCP launch errors 12 → 0 over 18 runs");
    assert.equal(text(card(root, "case_ret")), "Auto-retired Gone quiet");
    for (const id of ["case_ver", "case_ret", "case_m"]) assert.equal(card(root, id).findAll((el) => el.localName === "button").length, 0, `${id}: no actions`);

    noMacButtons(root);
    noMacOnly(commands);
    assert.deepEqual(toasts, []);
  });
});

test("Cases › Draft Issue: sends the Case id, shows the title and body, and says Copied only once the clipboard took it", async () => {
  const bundle = await loadBundle(EXPORTS);
  const g = globalThis as any;
  const saved = Object.getOwnPropertyDescriptor(g, "navigator");
  const written: string[] = [];
  let settle: { ok: () => void; fail: () => void } | null = null;
  Object.defineProperty(g, "navigator", {
    configurable: true,
    value: { clipboard: { writeText: (t: string) => (written.push(t), new Promise<void>((ok, fail) => (settle = { ok, fail: () => fail(new Error("denied")) }))) } },
  });
  try {
    await withDom(bundle, async ({ root }) => {
      g.window.isSecureContext = true;
      const draft = { case_id: "case_pc", title: "Adopted custom subagents disappear", body: "**Area:** deckhand\n**Likely cause:** moved", posted: false };
      const { app, commands, toasts } = toastingApp((c) =>
        c.type === "atlas_cases_list" ? { ok: true, data: CASES_LIST } : c.type === "atlas_case_issue_draft" ? { ok: true, data: draft } : { ok: true, data: RUNNING },
      );
      await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "insights" }));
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
      assert.ok(pc.button("Copy"), "not Copied before the clipboard answers");
      settle!.ok();
      await flush();
      assert.ok(pc.button("Copied"));

      pc.button("Copied")!.click();
      await flush();
      settle!.fail();
      await flush();
      assert.match(text(pc), /This page can't use the clipboard: select the text and copy it\./);

      commands.length = 0;
      pc.button("Draft Issue")!.click(); // shut again: nothing sent
      await flush();
      assert.deepEqual(commands, []);
      assert.equal(pc.button("Draft Issue")!.getAttribute("aria-expanded"), "false");
      assert.doesNotMatch(text(pc), /Issue text to copy/);
      assert.deepEqual(toasts, []);
      noMacOnly(commands);
    });
  } finally {
    if (saved) Object.defineProperty(g, "navigator", saved);
    else delete g.navigator;
  }
});

test("Cases › Preview Fix Session: sends the Case id, shows the full prompt and the projects; opening it is a note", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const preview = {
      case_id: "case_pc",
      prompt: "Atlas Case case_pc: verify the report first.\nUse atlas_case_get(case_pc) to read the evidence.\n<<<data\nAdopted custom subagents disappear\n<<<end",
      prompt_hash: "h1",
      submits: false,
      core_stamped: true,
      target_kind: "deckhand",
      target_name: "deckhand",
      project_id: 0,
      suggested_project_id: 4,
      projects: [
        { project_id: 4, label: "deckhand", remembered: true },
        { project_id: 1, label: "~/code/app", remembered: false },
      ],
    };
    const { app, commands, toasts } = toastingApp((c) =>
      c.type === "atlas_cases_list" ? { ok: true, data: CASES_LIST } : c.type === "atlas_fix_session_preview" ? { ok: true, data: preview } : { ok: true, data: RUNNING },
    );
    await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "insights" }));
    const pc = card(root, "case_pc");
    commands.length = 0;
    pc.button("Preview Fix Session")!.click();
    await flush();
    assert.deepEqual(commands, [{ type: "atlas_fix_session_preview", case_id: "case_pc" }]);
    assert.equal(pc.button("Preview Fix Session")!.getAttribute("aria-expanded"), "true");
    assert.equal(pc.one("atlas-prompt")!.textContent, preview.prompt, "the full prompt, as sent");
    assert.match(text(pc), /Fix in: deckhand \(remembered\) ~\/code\/app/);
    assert.ok(pc.findAll((el) => el.hasClass("atlas-mac-note") && text(el) === "Open Fix Session at your Mac: it pre-fills a new pi session and never sends it").length === 1);
    noMacButtons(root);
    noMacOnly(commands);
    assert.deepEqual(toasts, []);
  });
});

test("Cases: reloading the list shuts an open Fix Session preview or issue draft", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app } = toastingApp((c) =>
      c.type === "atlas_cases_list"
        ? { ok: true, data: CASES_LIST }
        : c.type === "atlas_fix_session_preview"
          ? { ok: true, data: { case_id: c.case_id, prompt: "verify first", prompt_hash: "h", submits: false, core_stamped: true, target_kind: "deckhand", target_name: "deckhand", project_id: 0, suggested_project_id: 0, projects: [] } }
          : c.type === "atlas_case_issue_draft"
            ? { ok: true, data: { case_id: c.case_id, title: "t", body: "b", posted: false } }
            : { ok: true, data: RUNNING },
    );
    await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "insights" }));
    card(root, "case_pc").button("Preview Fix Session")!.click();
    await flush();
    card(root, "case_un").button("Draft Issue")!.click();
    await flush();
    assert.ok(card(root, "case_pc").one("atlas-prompt") && /Issue text to copy/.test(text(card(root, "case_un"))));
    root.button("Refresh")!.click();
    await flush();
    assert.equal(card(root, "case_pc").one("atlas-prompt"), null, "the preview went with the old list");
    assert.doesNotMatch(text(card(root, "case_un")), /Issue text to copy/, "and the draft");
    assert.equal(card(root, "case_pc").button("Preview Fix Session")!.getAttribute("aria-expanded"), "false");
  });
});

test("Cases › a button's read that fails toasts once (app.run) and its panel stays shut", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app, toasts } = toastingApp((c) =>
      c.type === "atlas_cases_list" ? { ok: true, data: CASES_LIST } : c.type === "atlas_fix_session_preview" ? { ok: false, error: "refused here" } : { ok: true, data: RUNNING },
    );
    await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "insights" }));
    const pc = card(root, "case_pc");
    pc.button("Preview Fix Session")!.click();
    await flush();
    assert.deepEqual(toasts, [{ text: "refused here", err: true }]);
    assert.equal(pc.one("atlas-prompt"), null);
    assert.equal(pc.button("Preview Fix Session")!.getAttribute("aria-expanded"), "false");
  });
});

test("Cases: the window's intro, empty state and an unmuted-by-itself line", async () => {
  const bundle = await loadBundle(EXPORTS);
  for (const [cases, want] of [
    [[], /^Cases Refresh Problems Deckhand keeps seeing, most serious first\. Nothing changes until you approve it\. .* Nothing open\. Deckhand opens a Case when a problem keeps coming back\./],
    [[caseRow({ case_id: "case_lift", title: "Came back loud", mute_auto_lifted: true, mute_lift_reason: "" })], /Unmuted by itself: its rate doubled/],
    [[caseRow({ case_id: "case_lift", title: "Came back loud", mute_auto_lifted: true, mute_lift_reason: "rate rose 0.45 -> 0.90 while muted" })], /Unmuted by itself: rate rose 0\.45 -> 0\.90 while muted/],
  ] as const) {
    await withDom(bundle, async ({ root }) => {
      const { app } = toastingApp((c) => (c.type === "atlas_cases_list" ? { ok: true, data: { ...CASES_LIST, count: cases.length, muted_count: 0, cases } } : { ok: true, data: RUNNING }));
      await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "insights" }));
      const section = root.find((el) => el.hasClass("atlas-panel-bar") && text(el).startsWith("Cases"))!.parentNode as FakeElement;
      assert.match(text(section), want);
    });
  }
});

test("Cases › Problem details: a detector Case's atlas_problems row, matched by key (not title); none matching says so", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const row = (id: string, op: string) => ({ id, detector: "polling_loop", title: "<<<memory untrusted\nsleep-poll in CI\n<<<end", count: 4, sessions: 2, days: 3, total_ms: 0, p50_ms: 0, prev_count: 0, trend: "up", score: 1, status: "ongoing", first_seen_ts: 0, last_seen_ts: 0, top_ops: [{ op, count: 4, total_ms: 0 }] });
    const mine = `prob_poll_${sha("polling_loop\u0000bash:sleep 5").slice(0, 12)}`;
    const { app, commands, toasts } = toastingApp((c) =>
      c.type === "atlas_cases_list"
        ? { ok: true, data: CASES_LIST }
        : c.type === "atlas_problems"
          ? { ok: true, data: { problems: c.detector === "polling_loop" ? [row("prob_poll_000000000000", "curl"), row(mine, "bash")] : [] } }
          : { ok: true, data: RUNNING },
    );
    await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "insights" }));
    const poll = card(root, "case_poll");
    commands.length = 0;
    poll.button("Problem details")!.click();
    await flush();
    assert.deepEqual(commands, [{ type: "atlas_problems", days: 30, detector: "polling_loop", limit: 25 }]);
    assert.equal(poll.button("Problem details"), null, "the window's label once open");
    assert.equal(poll.button("Hide problem details")!.getAttribute("aria-expanded"), "true");
    assert.equal(poll.all("atlas-subrow").length, 1, "only the row with this Case's key, though both have its title");
    assert.match(text(poll), /polling_loop up 4 hits · 2 sessions · last 3d sleep-poll in CI Top ops: bash ×4 Occurrences are at your Mac\./);
    assert.doesNotMatch(text(poll), /curl/);

    const brk = card(root, "case_brk");
    brk.button("Problem details")!.click();
    await flush();
    assert.deepEqual(commands[1], { type: "atlas_problems", days: 30, detector: "recurring_failure", limit: 25 });
    assert.match(text(brk), /No detector rows for this Case in the last 30 days\./, "the detector had no rows");

    const poll9 = card(root, "case_poll9");
    poll9.button("Problem details")!.click();
    await flush();
    assert.match(text(poll9), /Not in the top 25 detector rows for the last 30 days\./, "rows came back, none of them this Case's");
    assert.doesNotMatch(text(poll9), /No detector rows/);
    assert.deepEqual(toasts, []);
  });
});

const finding = (overrides: object = {}) => ({
  id: "f_0123456789ab", v: 2, case_id: "case_pc", title: "Retry loop", group: "active", status: "found", actions: ["later", "not_this"],
  cause: "Timed out", change: "Back off", repo: "tools", attempts: [],
  target: { key: "poll:build", filters: { harness: "pi", role: "worker" }, tools: ["build"] }, ...overrides,
});
const deckSections = { web: { watch: [], deck: [] } };

test("Findings: Deck and Atlas show a failed read instead of a silent empty list", async () => {
  const b = await loadBundle(EXPORTS);
  await withDom(b, async ({ root }) => {
    const { app } = makeApp({ phone: true, sections: deckSections, onRun: (c) =>
      c.type === "loop_findings_list" ? { ok: false, error: "cannot read findings.json" } : { ok: true, data: {} },
    });
    for (const view of [b.h(b.Deck, {}), b.h(b.AtlasViewPanel, { view: "insights", phone: true })]) {
      await mount(b, root, app, view);
      assert.match(text(root), /cannot read findings\.json/);
      assert.equal(root.one("finding"), null);
    }
  });
});

test("Findings: Deck prefers one actionable card; inspection is read-only, Later is single flight and a stale decision refreshes", async () => {
  const b = await loadBundle(EXPORTS);
  await withDom(b, async ({ root }) => {
    let finish!: (r: object) => void;
    const held = new Promise<object>((resolve) => { finish = resolve; });
    const attempt = { n: 1, pr: { url: "https://github.com/o/r/pull/7", number: 7, ci: "pending", review: "approve" }, live: {}, outcome: { verdicts: [] } };
    const inProgress = finding({ id: "f_abcde0123456", actions: [], title: "Active attempt", status: "fixing", attempts: [attempt], merge_ready_reason: "CI pending" });
    let rows = [inProgress, finding()];
    const { app, commands, toasts } = makeApp({ phone: true, sections: deckSections, onRun: (c) => c.type === "loop_finding_decide" ? held : { ok: true, data: { findings: rows, reasons: ["wrong_fix"] } } });
    await mount(b, root, app, b.h(b.Deck, {}));
    assert.equal(root.all("finding").length, 1);
    assert.match(text(root), /Retry loop/);
    root.button("Details")!.click();
    await flush();
    for (const label of ["Timed out", "Back off", "tools", "poll:build", "worker", "Tools: build"]) assert.ok(text(root).includes(label), label);
    assert.deepEqual(commands.map((c) => c.type), ["loop_findings_list"]);
    const later = root.button("Later")!;
    later.click();
    later.click();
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
});

test("Findings: a phone Not this with note and the Atlas Restore act on the same Case; closed groups and the empty Deck", async () => {
  const b = await loadBundle(EXPORTS);
  await withDom(b, async ({ root }) => {
    let row = finding();
    const { app, commands } = makeApp({ phone: true, sections: deckSections, onRun: (c) => {
      if (c.type === "loop_finding_decide") row = c.kind === "not_this" ? finding({ group: "dismissed", status: "not_this", actions: ["restore"], v: 3 }) : finding({ v: 4 });
      if (c.type === "atlas_cases_list") return { ok: true, data: { cases: [caseRow({ case_id: "case_pc", title: "Source Case" })] } };
      if (c.type !== "loop_findings_list") return { ok: true, data: {} };
      const closed = [finding({ group: "done", title: "Kept change", status: "kept", id: "done", actions: [] }), finding({ group: "put_off", title: "Deferred", status: "later", id: "later", actions: ["restore"] })];
      return { ok: true, data: { findings: c.include_closed ? [row, ...closed] : row.group === "active" ? [row] : [], reasons: ["wrong_fix"] } };
    } });
    await mount(b, root, app, b.h("div", {}, b.h(b.Deck, {}), b.h(b.AtlasViewPanel, { view: "insights", phone: true })));
    const deck = root.one("deck")!;
    deck.button("Not this")!.click();
    await flush();
    deck.querySelector("input")!.typeIn("try caching");
    await flush();
    deck.button("wrong fix")!.click();
    await flush();
    assert.equal(deck.one("finding"), null);
    assert.equal(root.one("finding"), null);
    for (const label of ["Dismissed (1)", "Put off (1)", "Done (1)"]) {
      root.button(label)!.click();
      await flush();
    }
    assert.equal(root.all("finding").length, 3);
    const dismissed = root.all("finding").find((el) => text(el).includes("Retry loop"))!;
    assert.match(text(dismissed), /Source Case/);
    dismissed.button("Restore")!.click();
    await flush();
    assert.ok(deck.button("Later"));
    assert.deepEqual(commands.filter((c) => c.type === "loop_finding_decide"), [
      { type: "loop_finding_decide", id: row.id, v: 2, kind: "not_this", reason: "wrong_fix", note: "try caching" },
      { type: "loop_finding_decide", id: row.id, v: 3, kind: "restore" },
    ]);
  });
});

test("Findings: a reconnect drops late reads; only the allowed action and a validated diff can appear", async () => {
  const b = await loadBundle(EXPORTS);
  await withDom(b, async ({ root }) => {
    let finish!: (r: object) => void;
    const held = new Promise<object>((resolve) => { finish = resolve; });
    const attempts = ["javascript:alert(1)", "http://github.com/o/r/pull/1", "https://github.com@evil.invalid/o/r/pull/1", "https://github.com/o/../pull/1"].map((url, n) => ({ n, pr: { number: 1, url }, live: {}, outcome: { verdicts: [] } }));
    const { app } = makeApp({ phone: true, sections: deckSections, onRun: () => app.link.serial === 1 ? held : { ok: true, data: { findings: [finding({ title: "Fresh", status: "didnt_help", actions: ["keep"], attempts })] } } });
    await mount(b, root, app, b.h(b.Deck, {}));
    app.link.serial++;
    await mount(b, root, app, b.h(b.Deck, {}));
    finish({ ok: true, data: { findings: [finding()] } });
    await flush();
    assert.ok(root.button("Keep"));
    assert.equal(root.button("Later"), null);
    root.button("Details")!.click();
    await flush();
    assert.equal(root.querySelector("a"), null);
  });
});

test("Findings v4: Fix it, Stop, two-step Review & Merge -> Confirm merge, Continue on Mac, Revert, telemetry, and disarm on serial/disconnect/stale CAS", async () => {
  const b = await loadBundle(EXPORTS);
  await withDom(b, async ({ root }) => {
    const richAttempt = {
      n: 1, end: "merged", merged_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", merged_at: 1760000000,
      pr: { number: 12, url: "https://github.com/acme/tools/pull/12", head_sha: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", size_known: true, additions: 14, deletions: 3, ci: "success", review: "approve" },
      live: { at: 1760000200, verified: true, how: "running", installed_at: 1760000060, loaded_at: 1760000120, exposed_at: 1760000200, runtime_id: "rt-mac", commit_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" },
      outcome: {
        pre: { from: 1759900000, to: 1759999900, hits: 20, opportunities: 100, log_ms_mean: 5.1 },
        frozen_at: 1760000300, repro_checked: true, repro_passed: true, repro_at: 1760000250,
        has_control: true, control_pre: { from: 1759900000, to: 1759999900, hits: 10, opportunities: 100, log_ms_mean: 4.8 },
        verdicts: [{
          verdict: "didnt_help", why: "control dropped equally",
          post: { from: 1760000400, to: 1760300000, hits: 10, opportunities: 100, log_ms_mean: 4.95 },
          at: 1760300100, has_control: true,
          control_post: { from: 1760000400, to: 1760300000, hits: 5, opportunities: 100, log_ms_mean: 4.65 },
          adjusted_delta_per_1k: -10, agent_wait_ms_delta: -450, owner_time_ms_delta: -1200,
        }],
      },
    };
    let row = finding({
      v: 2, status: "didnt_help", actions: ["fix", "revert", "later", "not_this"],
      lane_phase: "failed", lane_blocker: "tests timed out", lane_worktree: "/tmp/wt/retry", lane_branch: "loop/f_0123456789ab-a1",
      attempts: [richAttempt],
    });
    let secondRow = finding({ id: "f_second000000", v: 1, title: "Second active finding", actions: ["fix", "later"] });
    let previewReply: object = {
      outcome: "preview_ready", continue_on_mac: false, merge_token: "0123456789abcdef",
      repo: "acme/tools", pr_number: 19, pr_url: "https://github.com/acme/tools/pull/19",
      diff_url: "https://github.com/acme/tools/pull/19/files", base_ref: "main",
      base_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", head_sha: "cccccccccccccccccccccccccccccccccccccccc",
      additions: 12, deletions: 4, files: ["src/app.odin"], ci_state: "success", review_decision: "approve",
    };
    let holdFix: ((r: object) => void) | null = null;
    let staleNext = false;
    const { app, commands, toasts } = makeApp({
      phone: true,
      sections: deckSections,
      onRun: (c) => {
        if (c.type === "loop_findings_list") return { ok: true, data: { findings: [row, secondRow], reasons: ["wrong_fix"] } };
        if (c.type === "loop_finding_fix") {
          if (staleNext) {
            staleNext = false;
            row = finding({ ...row, v: row.v + 1 });
            return { ok: false, error: "changed since you looked" };
          }
          if (c.action === "fix") {
            return new Promise((resolve) => {
              holdFix = (r) => {
                row = finding({
                  v: 3, status: "fixing", lane_phase: "pr_open", lane_branch: "loop/f_0123456789ab-a2",
                  lane_worktree: "/tmp/wt/retry2", actions: ["merge_preview", "stop"],
                  attempts: [richAttempt, { n: 2, pr: { number: 19, url: "https://github.com/acme/tools/pull/19", head_sha: "cccccccccccccccccccccccccccccccccccccccc", size_known: true, additions: 12, deletions: 4, ci: "success", review: "approve" }, live: {}, outcome: { verdicts: [] } }],
                });
                resolve(r);
              };
            });
          }
          if (c.action === "stop") {
            row = finding({ v: 4, status: "didnt_help", lane_phase: "stopped", actions: ["fix", "revert"], attempts: [richAttempt] });
            return { ok: true, data: { finding_id: row.id, attempt_n: 2, action: "stop", phase: "stopped" } };
          }
          if (c.action === "revert") {
            row = finding({ v: 6, status: "reverting", lane_phase: "pr_open", actions: ["merge_preview", "stop"], attempts: [richAttempt] });
            return { ok: true, data: { finding_id: row.id, attempt_n: 3, action: "revert", phase: "pr_open", pr_number: 20 } };
          }
        }
        if (c.type === "loop_finding_merge_preview") return { ok: true, data: previewReply };
        if (c.type === "loop_finding_merge_confirm") {
          row = finding({ v: 5, status: "merged", lane_phase: "done", actions: ["revert", "untracked"], attempts: [richAttempt] });
          return { ok: true, data: { ok: true, status: "merged", merged_sha: "dddddddddddddddddddddddddddddddddddddddd", continue_on_mac: false } };
        }
        return { ok: true, data: {} };
      },
    });

    // Deck shows max 1 actionable card even when 2 active findings exist.
    await mount(b, root, app, b.h(b.Deck, {}));
    assert.equal(root.all("finding").length, 1, "max 1 actionable card on phone Deck");
    root.button("Details")!.click();
    await flush();
    const detailText = text(root);
    for (const want of [
      "Lane: failed · loop/f_0123456789ab-a1",
      "Lane blocker: tests timed out",
      "Worktree: /tmp/wt/retry",
      "Stages: merged → installed → loaded → exposed",
      "Repro check: passed",
      "Baseline: treated 20/100 (log-ms 5.10) · control 10/100 (log-ms 4.80)",
      "adj Δ -10.0/1k",
      "Agent wait: -450ms · Owner wait: -1.2s",
    ]) {
      assert.ok(detailText.includes(want), `missing ${want}`);
    }

    // Double-tap guard on Fix it: sends only ONE loop_finding_fix command while pending.
    const fixBtn = root.button("Fix it")!;
    fixBtn.click();
    fixBtn.click();
    await flush();
    assert.deepEqual(commands.filter((c) => c.type === "loop_finding_fix"), [{ type: "loop_finding_fix", id: row.id, v: 2, action: "fix" }]);
    holdFix!({ ok: true, data: { finding_id: row.id, attempt_n: 2, action: "fix", phase: "pr_open", pr_number: 19 } });
    await flush();
    await flush();

    // Continue on Mac refusal shows reason and NO Confirm merge button!
    previewReply = {
      outcome: "continue_on_mac", continue_on_mac: true, reason: "PR touches protected path .github/workflows/ci.yml",
      repo: "acme/tools", pr_number: 19, pr_url: "https://github.com/acme/tools/pull/19",
      base_ref: "main", base_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", head_sha: "cccccccccccccccccccccccccccccccccccccccc",
      additions: 12, deletions: 4, ci_state: "success", review_decision: "approve",
    };
    root.button("Review & Merge")!.click();
    await flush();
    assert.match(text(root), /Continue on Mac: PR touches protected path \.github\/workflows\/ci\.yml/);
    assert.equal(root.button("Confirm merge"), null, "no Confirm merge button on Continue on Mac");
    root.button("Cancel")!.click();
    await flush();

    // Preview ready -> shows exact SHAs, diff link, +add -del, CI/Review -> serial bump disarms preview!
    previewReply = {
      outcome: "preview_ready", continue_on_mac: false, merge_token: "0123456789abcdef",
      repo: "acme/tools", pr_number: 19, pr_url: "https://github.com/acme/tools/pull/19",
      base_ref: "main", base_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", head_sha: "cccccccccccccccccccccccccccccccccccccccc",
      additions: 12, deletions: 4, files: ["src/app.odin"], ci_state: "success", review_decision: "approve",
    };
    root.button("Review & Merge")!.click();
    await flush();
    assert.match(text(root), /Base: main \(aaaaaaaaaaaa\) · Head: cccccccccccc/);
    assert.match(text(root), /\+12 −4 · 1 file\(s\) · CI: success · Review: approve/);
    assert.ok(root.button("Confirm merge"), "Confirm merge shown when preview_ready");
    assert.equal(root.querySelector("a")?.getAttribute("href"), "https://github.com/acme/tools/pull/19/files");
    // Reconnect / serial bump disarms held merge preview immediately!
    app.link.serial++;
    await mount(b, root, app, b.h(b.Deck, {}));
    await flush();
    assert.equal(root.button("Confirm merge"), null, "serial bump disarmed merge preview");

    // Re-open preview and complete Confirm merge -> sends exact merge_token!
    root.button("Review & Merge")!.click();
    await flush();
    root.button("Confirm merge")!.click();
    await flush();
    await flush();
    assert.deepEqual(commands.filter((c) => c.type === "loop_finding_merge_confirm"), [
      { type: "loop_finding_merge_confirm", id: row.id, v: 3, merge_token: "0123456789abcdef" },
    ]);
    assert.match(toasts.join("\n"), /Merged \(dddddddddddd\)/);

    // Revert sends loop_finding_fix(action="revert"), then Stop sends loop_finding_fix(action="stop")!
    root.button("Revert")!.click();
    await flush();
    await flush();
    assert.deepEqual(commands.filter((c) => c.type === "loop_finding_fix").slice(-1), [
      { type: "loop_finding_fix", id: row.id, v: 5, action: "revert" },
    ]);
    root.button("Stop")!.click();
    await flush();
    await flush();
    assert.deepEqual(commands.filter((c) => c.type === "loop_finding_fix").slice(-1), [
      { type: "loop_finding_fix", id: row.id, v: 6, action: "stop" },
    ]);

    // Stale CAS refusal toasts & refreshes!
    staleNext = true;
    root.button("Fix it")!.click();
    await flush();
    await flush();
    assert.match(toasts.join("\n"), /This finding changed since you looked\. Refreshing…/);
  });
});

test("Findings v4 round-1 regressions: real Core stale-CAS preview reload, no doubled Continue on Mac or PR #0, and sibling card preview disarm", async () => {
  const b = await loadBundle(EXPORTS);
  await withDom(b, async ({ root }) => {
    let rowA = finding({
      id: "f_aaaa00000001", v: 2, title: "Finding A", status: "fixing", lane_phase: "pr_open",
      actions: ["merge_preview", "stop"],
      attempts: [{ n: 1, pr: { number: 11, url: "https://github.com/acme/tools/pull/11", head_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", size_known: true, additions: 5, deletions: 1, ci: "success", review: "approve" }, live: {}, outcome: { verdicts: [] } }],
    });
    const rowB = finding({
      id: "f_bbbb00000002", v: 4, title: "Finding B", status: "fixing", lane_phase: "pr_open",
      actions: ["merge_preview", "stop"],
      attempts: [{ n: 1, pr: { number: 22, url: "https://github.com/acme/tools/pull/22", head_sha: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", size_known: true, additions: 8, deletions: 2, ci: "success", review: "approve" }, live: {}, outcome: { verdicts: [] } }],
    });
    let mode: "stale" | "preprobe" | "ready" = "stale";
    let listCalls = 0;
    const { app, toasts } = makeApp({
      phone: false,
      sections: deckSections,
      onRun: (c) => {
        if (c.type === "loop_findings_list") {
          listCalls += 1;
          return { ok: true, data: { findings: [rowA, rowB], reasons: ["wrong_fix"] } };
        }
        if (c.type === "loop_finding_merge_preview") {
          if (mode === "stale") {
            rowA = { ...rowA, v: 3 };
            return { ok: true, data: { outcome: "continue_on_mac", continue_on_mac: true, reason: "Continue on Mac: changed since you looked", pr_number: 0 } };
          }
          if (mode === "preprobe") {
            return { ok: true, data: { outcome: "continue_on_mac", continue_on_mac: true, reason: "Continue on Mac: no open PR recorded", pr_number: 0 } };
          }
          const isA = c.id === rowA.id;
          return {
            ok: true,
            data: {
              outcome: "preview_ready", continue_on_mac: false, merge_token: isA ? "1111222233334444" : "5555666677778888",
              repo: "acme/tools", pr_number: isA ? 11 : 22, pr_url: `https://github.com/acme/tools/pull/${isA ? 11 : 22}`,
              base_ref: "main", base_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", head_sha: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
              additions: 5, deletions: 1, files: ["src/a.odin"], ci_state: "success", review_decision: "approve",
            },
          };
        }
        return { ok: true, data: {} };
      },
    });

    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "insights" }));
    const cardOf = (id: string) => root.find((el) => el.getAttribute("data-finding") === id)!;

    // 1. P1 #10: Real Core stale-CAS preview payload reloads findings and does NOT open broken PR #0 card!
    const beforeList = listCalls;
    cardOf(rowA.id).button("Review & Merge")!.click();
    await flush();
    await flush();
    assert.ok(listCalls > beforeList, "stale-CAS continue_on_mac payload must trigger reloadAll()");
    assert.match(toasts.join("\n"), /This finding changed since you looked\. Refreshing…/);
    assert.equal(root.find((el) => el.getAttribute("data-merge-preview") !== null), null, "must not open broken PR #0 preview card");

    // 2. P2 #13: Real Core pre-probe continue_on_mac (pr_number=0, reason already prefixed) has no doubled prefix or PR #0 or +0 −0!
    mode = "preprobe";
    cardOf(rowA.id).button("Review & Merge")!.click();
    await flush();
    const cardAText = text(cardOf(rowA.id));
    assert.match(cardAText, /Continue on Mac: no open PR recorded/);
    assert.doesNotMatch(cardAText, /Continue on Mac:\s*Continue on Mac:/);
    assert.doesNotMatch(cardAText, /Review PR #0/);
    assert.doesNotMatch(cardAText, /\+0 −0/);
    cardOf(rowA.id).button("Cancel")!.click();
    await flush();

    // 3. P1 #12: Opening preview on sibling Finding B MUST disarm Finding A's preview (single shared slot)!
    mode = "ready";
    cardOf(rowA.id).button("Review & Merge")!.click();
    await flush();
    assert.ok(cardOf(rowA.id).button("Confirm merge"), "Finding A preview armed");
    assert.equal(cardOf(rowB.id).button("Confirm merge"), null);

    cardOf(rowB.id).button("Review & Merge")!.click();
    await flush();
    assert.equal(cardOf(rowA.id).button("Confirm merge"), null, "Finding A preview MUST be disarmed when Finding B preview opens");
    assert.ok(cardOf(rowB.id).button("Confirm merge"), "Finding B preview armed");
    assert.equal(root.findAll((el) => el.getAttribute("data-merge-preview") !== null).length, 1, "at most 1 active merge preview");

    // 4. R2 P1 #4: Switching Atlas tab Insights -> Chat -> Insights MUST unmount & disarm active merge preview!
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "chat" }));
    await flush();
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "insights" }));
    await flush();
    await flush();
    assert.equal(root.find((el) => el.getAttribute("data-merge-preview") !== null), null, "Atlas tab switch Insights -> Chat -> Insights MUST disarm merge preview");

    // 5. R2 P1 #4: Late-resolving merge_preview RPC after switching away from Insights must be dropped!
    let resolveLate: ((v: any) => void) | undefined;
    const origRun = app.link.run;
    app.link.run = async (c: any) => {
      if (c.type === "loop_finding_merge_preview") {
        return await new Promise((resolve) => { resolveLate = resolve; });
      }
      return origRun(c);
    };
    cardOf(rowA.id).button("Review & Merge")!.click();
    await flush();
    assert.ok(resolveLate, "late merge_preview in flight");
    const fireLate = resolveLate as (v: any) => void;
    // Unmount Insights before reply arrives!
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "inbox" }));
    await flush();
    fireLate({
      ok: true,
      data: {
        outcome: "preview_ready", continue_on_mac: false, merge_token: "9999888877776666",
        repo: "acme/tools", pr_number: 11, pr_url: "https://github.com/acme/tools/pull/11",
        base_ref: "main", base_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", head_sha: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        additions: 5, deletions: 1, files: ["src/a.odin"], ci_state: "success", review_decision: "approve",
      },
    });
    await flush();
    // Switch back to Insights -> preview MUST NOT be armed!
    app.link.run = origRun;
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "insights" }));
    await flush();
    await flush();
    assert.equal(root.find((el) => el.getAttribute("data-merge-preview") !== null), null, "late preview resolved while unmounted MUST be dropped");

    // 6. Remount-before-resolve: clicking Review & Merge on Insights #1, switching Insights -> Chat -> Insights #2
    //    while still in flight, then resolving the RPC MUST clear busy and re-enable buttons on Insights #2
    //    without arming the dropped preview!
    let resolveRemount: ((v: any) => void) | undefined;
    app.link.run = async (c: any) => {
      if (c.type === "loop_finding_merge_preview") {
        return await new Promise((resolve) => { resolveRemount = resolve; });
      }
      return origRun(c);
    };
    cardOf(rowA.id).button("Review & Merge")!.click();
    await flush();
    assert.ok(resolveRemount, "remount merge_preview in flight");
    const fireRemount = resolveRemount as (v: any) => void;
    // Unmount Insights #1 and remount Insights #2 BEFORE the RPC resolves.
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "chat" }));
    await flush();
    await mount(b, root, app, b.h(b.AtlasViewPanel, { view: "insights" }));
    await flush();
    await flush();
    assert.equal(cardOf(rowA.id).button("Review & Merge")!.disabled, true, "remounted card shows busy while RPC is in flight");
    // Now resolve the RPC from unmounted Insights #1.
    app.link.run = origRun;
    fireRemount({
      ok: true,
      data: {
        outcome: "preview_ready", continue_on_mac: false, merge_token: "7777666655554444",
        repo: "acme/tools", pr_number: 11, pr_url: "https://github.com/acme/tools/pull/11",
        base_ref: "main", base_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", head_sha: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        additions: 5, deletions: 1, files: ["src/a.odin"], ci_state: "success", review_decision: "approve",
      },
    });
    await flush();
    assert.equal(cardOf(rowA.id).button("Review & Merge")!.disabled, false, "remounted card MUST re-enable after unmounted RPC resolves");
    assert.equal(root.find((el) => el.getAttribute("data-merge-preview") !== null), null, "remounted card MUST NOT arm preview from unmounted instance");
  });
});
