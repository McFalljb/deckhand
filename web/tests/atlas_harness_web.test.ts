// Harness v3 in a browser (web/src/app/atlas/Pinned.tsx, InboxPanel.tsx, CasesSection.tsx and
// harness.ts): every element renders from fixtures; each action that is this Mac's user's only shows
// its "at your Mac" note and sends nothing; the reads a browser may make send the right arguments;
// the honest empty state; loads that fail show inline and toast nothing, and a failed button read
// toasts once (app.run's own toast).

import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { flush, loadBundle, makeApp, withDom, type FakeElement } from "./fakedom.ts";

const EXPORTS = `
  export { AtlasViewPanel, AtlasPage } from "./AtlasPage.tsx";
  export { AtlasPinned } from "./atlas/Pinned.tsx";
  export { SettingsPage } from "./Settings.tsx";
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
const MAC_BUTTONS = /^(Approve|Dismiss|Apply Patch|Resolved|Investigate|Mute|Mute 30d|Unmute|Open Fix Session|Open Fix Session \(Pre-fill\)|Switch Model|Retry)$/;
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
    reason: "Background investigation paused on first failure",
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
    payload: { cleanup_op: "archive_stale", cleanup_preview: "2 notes nobody recalled in 90 days", cleanup_items: ["archive:mem_1:3:", "merge:mem_2:1:mem_3"] },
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
  }),
  caseRow({ case_id: "case_pc", title: "Adopted custom subagents disappear", target_kind: "deckhand", target_name: "deckhand", cause: "Moved out of the agents folder", distinct_root_sessions: 2, friction_minutes: 38 }),
  caseRow({ case_id: "case_un", severity_tier: 3, title: "A report from a tab", target_kind: "deckhand", target_name: "deckhand", core_stamped: false, unverified_source: true }),
  caseRow({ case_id: "case_poll", source_kind: "tool_problem", title: "sleep-poll in CI", counter_query: "detector=polling_loop;key=bash:sleep 5", target_kind: "tool", target_name: "bash" }),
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
  assert.equal(H.caseStatusChip({ case_id: "a", status: "regressed" }), "Regressed");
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
  assert.equal(H.verifyingHeadline([{ case_id: "a", title: "", applied_ts: 0, days_left: 5, awaiting_sweep: false }, { case_id: "b", title: "", applied_ts: 0, days_left: 9, awaiting_sweep: false }]), "Nothing needs you · 2 fixes being verified (5d left)");
  assert.equal(H.verifyingHeadline([{ case_id: "a", title: "", applied_ts: 0, days_left: 0, awaiting_sweep: true }]), "Nothing needs you · 1 fix being verified (awaiting the weekly check)");
  assert.equal(H.reachLine({ friction_minutes: 38.4, distinct_root_sessions: 2, distinct_projects: 2 }), "38 min across 2 sessions (2 repos)");
  assert.equal(H.reachLine({ friction_minutes: 1, distinct_root_sessions: 1, distinct_projects: 0 }), "1 min across 1 session");
  assert.equal(H.cleanupItemLine("archive:mem_1:3:"), "archive mem_1");
  assert.equal(H.cleanupItemLine("merge:mem_2:1:mem_3"), "merge mem_2 (mem_3)");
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
    assert.equal(text(banner), "⚠ Atlas paused · Auth expired on claude-bridge-work/claude-opus-5-5 Background investigation paused on first failure · paused 3h ago Switch model or retry at your Mac");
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

test("Pinned (desktop, tablet): App.tsx puts the strip over the Atlas session's panes", () => {
  const src = readFileSync(new URL("../src/app/App.tsx", import.meta.url), "utf8");
  assert.match(src, /cs\?\.home \? \(\s*<div class="atlas-home" key=\{cs\.id\}>\s*<AtlasPinned \/>\s*<SessionPanes s=\{cs\} \/>/);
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
    assert.match(text(fix), /Approve once it is fixed: Deckhand verifies it over 7-14 days and may reopen it\./);
    assert.equal(text(fix.one("atlas-mac-note")), "Approve or dismiss at your Mac");
    assert.equal(fix.button("Details"), null, "a v2 card shows its body on the card");

    const sp = kindCard(root, "skill_patch");
    assert.match(text(sp.one("atlas-card-row")), /^Skill patch art-studio \(v6 → v7\) · 24 min across 3 sessions \(1 repo\) 3h ago$/);
    assert.deepEqual(sp.all("atlas-diff-add").map(text), ["+ ## Error Recovery", "+ - Unresolved MCP selector `blender`: verify live server metadata first."]);
    assert.match(text(sp), /Evidence: sess_3f21a904dddddddd#9 Watching: skill_friction\/art-studio \(baseline: 3 in 7 runs\)/);

    const rule = kindCard(root, "rule_proposal");
    assert.match(text(rule), /^Rule app · project:AGENTS\.md 3h ago Run the web checks before a PR ⚠ Loosens a safety rule \+ Run `npm run check` in web\/ before a PR\./);
    assert.ok(rule.hasClass("warn"));

    const lesson = kindCard(root, "triggered_lesson");
    assert.match(text(lesson), /^Triggered lesson deckhand 3h ago Use the Homebrew python for tomllib Shown when an error matches ModuleNotFoundError: tomllib Put \/opt\/homebrew\/bin first on PATH\./);

    const hyg = kindCard(root, "hygiene_cleanup");
    assert.match(text(hyg), /^Hygiene cleanup Archive stale 3h ago Archive 2 of 5 stale notes 2 notes nobody recalled in 90 days/);
    assert.deepEqual(hyg.all("atlas-cleanup-list")[0].findAll((el) => el.localName === "li").map(text), ["archive mem_1", "merge mem_2 (mem_3)"]);

    const prof = kindCard(root, "subagent_profile");
    assert.match(text(prof.one("atlas-card-row")), /^Subagent profile reviewer 3h ago$/);
    const mem = kindCard(root, "memory");
    assert.match(text(mem.one("atlas-card-row")), /^Memory note MEMORY\.md 3h ago$/);
    mem.button("Details")!.click();
    await flush();
    assert.equal(mem.button("Hide details")!.getAttribute("aria-expanded"), "true");
    assert.match(text(mem), /Text added to MEMORY\.md: \+ Prefer rg over grep/);

    assert.equal(root.all("atlas-mac-note").length, PROPOSALS.length, "every card has the note");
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

// ---- Cases ----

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
    assert.ok(brk.button("Problem details") && brk.button("Preview Fix Session"));
    assert.equal(brk.button("Draft Issue"), null, "a tool target has no issue draft");

    const pc = card(root, "case_pc");
    assert.match(text(pc), /Cause: Moved out of the agents folder/);
    assert.equal(text(pc.one("atlas-mac-note")), "Investigate or Mute 30d at your Mac");
    assert.ok(pc.button("Draft Issue") && pc.button("Preview Fix Session"));
    assert.equal(pc.button("Problem details"), null, "a papercut has no detector rows");

    const un = card(root, "case_un");
    assert.match(text(un), /Unverified source/);
    assert.equal(un.button("Preview Fix Session"), null, "no Fix Session for an unverified Case");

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

test("Cases › a button's read that fails toasts once (app.run) and its panel stays shut", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app, toasts } = toastingApp((c) =>
      c.type === "atlas_cases_list" ? { ok: true, data: CASES_LIST } : c.type === "atlas_fix_session_preview" ? { ok: false, error: "Unverified source: not core-stamped" } : { ok: true, data: RUNNING },
    );
    await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "insights" }));
    const pc = card(root, "case_pc");
    pc.button("Preview Fix Session")!.click();
    await flush();
    assert.deepEqual(toasts, [{ text: "Unverified source: not core-stamped", err: true }]);
    assert.equal(pc.one("atlas-prompt"), null);
    assert.equal(pc.button("Preview Fix Session")!.getAttribute("aria-expanded"), "false");
  });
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
          ? { ok: true, data: { problems: [row("prob_poll_000000000000", "curl"), row(mine, "bash")] } }
          : { ok: true, data: RUNNING },
    );
    await mount(bundle, root, app, bundle.h(bundle.AtlasViewPanel, { view: "insights" }));
    const poll = card(root, "case_poll");
    commands.length = 0;
    poll.button("Problem details")!.click();
    await flush();
    assert.deepEqual(commands, [{ type: "atlas_problems", days: 30, detector: "polling_loop", limit: 25 }]);
    assert.equal(poll.button("Problem details")!.getAttribute("aria-expanded"), "true");
    assert.equal(poll.all("atlas-subrow").length, 1, "only the row with this Case's key, though both have its title");
    assert.match(text(poll), /polling_loop up 4 hits · 2 sess · 3d sleep-poll in CI Top ops: bash ×4 Occurrences are at your Mac\./);
    assert.doesNotMatch(text(poll), /curl/);

    const brk = card(root, "case_brk");
    brk.button("Problem details")!.click();
    await flush();
    assert.deepEqual(commands[1], { type: "atlas_problems", days: 30, detector: "recurring_failure", limit: 25 });
    assert.match(text(brk), /No detector rows for this Case in the last 30 days\./);
    assert.deepEqual(toasts, []);
  });
});

// ---- Settings › Atlas & Learning ----

test("Settings › Atlas & Learning: Auto-investigate shows its state read-only with the Mac's note, and sends nothing", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const webset = {
      sections: [{ id: "atlas", name: "Atlas & Learning", group: "Atlas, Autonomy & Automation", note: "", empty: "" }],
      settings: [
        {
          id: "atlas_auto_investigate",
          section: "atlas",
          card: "Learning switches",
          label: "Auto-investigate",
          hint: "At most one budgeted Investigator run a day",
          keywords: "",
          kind: "switch",
          web: false,
          here: true,
          applies: "",
          choices: [],
          value: true,
          show: true,
          button: "",
          items: [],
        },
      ],
    };
    const { app, commands } = toastingApp(() => ({ ok: true, data: {} }), { sections: { webset } });
    await mount(bundle, root, app, bundle.h(bundle.SettingsPage, { onClose() {} }));
    const sw = root.find((el) => el.getAttribute("role") === "switch" && el.getAttribute("aria-label") === "Auto-investigate")!;
    assert.equal(sw.getAttribute("aria-checked"), "true");
    assert.equal(sw.disabled, true);
    const row = root.all("set-row").find((r) => /Auto-investigate/.test(text(r)))!;
    assert.match(text(row), /Change this at the Mac/);
    commands.length = 0;
    sw.click();
    await flush();
    assert.deepEqual(commands, []);
  });
});
