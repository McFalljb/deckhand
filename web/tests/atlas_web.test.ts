// Atlas's Activity & Audit and Insights views in a browser (web/src/app/atlas/): what each control
// sends, that opening a view only reads, that a failure toasts once (app.run's own toast) and that
// a read on opening shows its error inline.

import { test } from "node:test";
import assert from "node:assert/strict";
import { flush, loadBundle, makeApp, withDom, type FakeElement } from "./fakedom.ts";

const EXPORTS = `
  export { AtlasViewPanel } from "./AtlasPage.tsx";
  export { AtlasPinned } from "./atlas/Pinned.tsx";
  export { LEDGER_KINDS } from "./atlas/ActivityPanel.tsx";
  export { pruneMessage } from "./atlas/InsightsPanel.tsx";
`;
const text = (el: FakeElement | null | undefined) => (el ? el.textContent.replace(/\s+/g, " ").trim() : "");

// makeApp with app.run as App.tsx has it: a failed command toasts its error, once.
function toastingApp(onRun: (c: any) => any) {
  const m = makeApp({ onRun });
  const toasts: Array<{ text: string; err: boolean }> = [];
  m.app.toast = (t: string, err?: boolean) => void toasts.push({ text: t, err: !!err });
  m.app.run = async (c: object) => {
    const r = await m.app.link.run(c);
    if (!r.ok && r.error !== "needs_confirmation") m.app.toast(r.error || "That did not work", true);
    return r;
  };
  return { ...m, toasts };
}

async function mount(bundle: any, root: FakeElement, app: any, view: string) {
  bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.AtlasViewPanel, { view })), root as unknown as Element);
  await flush();
  await flush();
}

const CHANGE = { change_id: 7, ts: 1, entry_id: "memory:a", kind: "memory", action: "edit", who: "atlas", why: "", diff_summary: "", undoable: true };

test("Activity: each kind chip sends a kind ledger_list takes (rule is a prompt), pressed state follows; a failed list clears the rows", async () => {
  const bundle = await loadBundle(EXPORTS);
  assert.deepEqual(bundle.LEDGER_KINDS.map(([k]: [string]) => k), ["", "memory", "prompt", "skill", "policy", "mod"]);
  await withDom(bundle, async ({ root }) => {
    let failKind = "";
    const { app, commands, toasts } = toastingApp((c) =>
      c.type === "ledger_list" ? (failKind && c.kind === failKind ? { ok: false, error: "unknown ledger kind" } : { ok: true, data: { changes: [CHANGE] } }) : { ok: true, data: {} },
    );
    await mount(bundle, root, app, "history_safety");
    const group = root.find((el) => el.getAttribute("aria-label") === "Change log kind")!;
    const chips = group.findAll((el) => el.localName === "button");
    assert.deepEqual(chips.map(text), ["All", "memory", "rules & prompts", "skill", "policy", "mod"]);
    for (const [i, [k]] of (bundle.LEDGER_KINDS as Array<[string, string]>).entries()) {
      commands.length = 0;
      chips[i].click();
      await flush();
      const sent = commands.filter((c) => c.type === "ledger_list");
      assert.equal(sent.length, 1, `chip ${k || "All"}`);
      assert.equal(sent[0].kind, k || undefined, `chip ${k || "All"} sends kind ${k || "(none)"}`);
      assert.deepEqual(chips.map((b) => b.getAttribute("aria-pressed")), chips.map((_, j) => (j === i ? "true" : "false")));
    }
    assert.match(text(root), /memory:a/);
    // a list that fails: no stale rows under the filter, the error inline, no toast
    failKind = "skill";
    chips[3].click();
    await flush();
    assert.doesNotMatch(text(root), /memory:a/);
    assert.match(text(root.one("atlas-warn-line")), /unknown ledger kind/);
    assert.deepEqual(toasts, []);
  });
});

test("Activity: Undo since is at the Mac (no buttons, no confirmation); one change's Undo stays, and its failure toasts once", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    let succeed = false;
    const { app, commands, toasts } = toastingApp((c) => {
      if (c.type === "ledger_list") return { ok: true, data: { changes: succeed ? [] : [CHANGE] } };
      if (c.type === "ledger_undo" && !succeed) return { ok: false, error: "snapshot missing" };
      return { ok: true, data: {} };
    });
    await mount(bundle, root, app, "history_safety");
    for (const label of ["Last 1h", "Last 24h", "Last 7d", "Confirm Undo"]) assert.equal(root.button(label), null, `no ${label}`);
    assert.equal(root.find((el) => el.getAttribute("role") === "alertdialog"), null);
    assert.match(text(root), /Undo since… .* is done in Deckhand on your Mac/);
    root.button("Undo")!.click();
    await flush();
    assert.deepEqual(commands.filter((c) => c.type === "ledger_undo"), [{ type: "ledger_undo", change_id: 7 }]);
    assert.deepEqual(toasts, [{ text: "snapshot missing", err: true }], "app.run's toast only");
    await flush();
    succeed = true;
    root.button("Undo")!.click();
    await flush();
    await flush();
    assert.deepEqual(toasts.slice(1), [{ text: "Reverted change #7", err: false }]);
    assert.match(text(root), /No recorded changes yet/);
  });
});

test("Activity: a partial Undo invalidates receipts, Cases and the current filter even if fresh reads fail", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    let finishUndo!: (r: object) => void;
    let finishStale!: (r: object) => void;
    const undo = new Promise<object>((resolve) => { finishUndo = resolve; });
    const stale = new Promise<object>((resolve) => { finishStale = resolve; });
    const old = { ok: true, data: { receipts: { items: [{ case_id: "a", title: "Old fix", post_uses: 6 }] } } };
    let stage = "before";
    const { app, commands, toasts } = toastingApp((c) => {
      if (c.type === "ledger_undo") return undo;
      if (stage === "after") return { ok: false, error: `${c.type} unavailable` };
      if (c.type === "atlas_overview") return stage === "pending" ? stale : old;
      if (c.type === "memory_list") return { ok: true, data: { capacities: { user_used: 123, user_cap: 1500 } } };
      if (c.type === "atlas_cases_list") return { ok: true, data: { cases: [{ case_id: "a", status: "verified" }] } };
      if (c.type === "ledger_list") return { ok: true, data: { changes: [CHANGE] } };
      return { ok: true, data: {} };
    });
    const { h } = bundle;
    bundle.render(h(bundle.AppCtx.Provider, { value: app }, h(bundle.AtlasPinned, {}),
      h(bundle.AtlasViewPanel, { view: "history" }), h(bundle.AtlasViewPanel, { view: "insights" }),
      h(bundle.AtlasViewPanel, { view: "memory" })), root);
    await flush();
    await flush();
    assert.ok(root.one("atlas-receipts") && root.button("Closed (1)"));
    assert.match(text(root.one("atlas-mem-meters")), /123/);
    root.button("Undo")!.click();
    stage = "pending";
    root.button("memory")!.click(); // leave a pre-Undo overview in flight
    await flush();
    commands.length = 0;
    stage = "after";
    finishUndo({ ok: false, error: "ledger commit failed" });
    await flush();
    await flush();
    finishStale(old);
    await flush();
    assert.equal(root.one("atlas-receipts"), null, "no stale receipt");
    assert.equal(root.button("Closed (1)"), null, "no stale verified Case");
    assert.equal(root.one("atlas-mem-meters"), null, "no stale capacities after a failed reload");
    assert.doesNotMatch(text(root), /memory:a/);
    assert.equal(root.button("memory")!.getAttribute("aria-pressed"), "true");
    assert.deepEqual(commands.filter((c) => c.type === "ledger_list"), [{ type: "ledger_list", limit: 50, kind: "memory" }]);
    for (const type of ["atlas_overview", "atlas_cases_list", "memory_list", "ledger_list"]) {
      assert.equal(commands.filter((c) => c.type === type).length, 1, type);
      assert.ok(text(root).includes(`${type} unavailable`), type);
    }
    assert.deepEqual(toasts, [{ text: "ledger commit failed", err: true }]);
  });
});

test("Activity: navigation keeps a valid Inbox badge update but Undo invalidates an earlier read", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    let finish!: (r: object) => void;
    const stale = new Promise<object>((resolve) => { finish = resolve; });
    let overview = stale;
    const { app } = toastingApp((c) => {
      if (c.type === "atlas_overview") return overview;
      if (c.type === "ledger_list") return { ok: true, data: { changes: [CHANGE] } };
      if (c.type === "ledger_undo") overview = Promise.resolve({ ok: true, data: { total_pending: 2 } });
      return { ok: true, data: {} };
    });
    const counts: number[] = [];
    const { h } = bundle;
    const inbox = () => bundle.render(h(bundle.AppCtx.Provider, { value: app },
      h(bundle.AtlasViewPanel, { view: "inbox", onInboxWaitingChange: (n: number) => counts.push(n) })), root);
    inbox();
    await flush();
    await mount(bundle, root, app, "history");
    root.button("Undo")!.click();
    await flush();
    inbox();
    await flush();
    await flush();
    assert.equal(counts.at(-1), 2);
    finish({ ok: true, data: { total_pending: 9 } });
    await flush();
    assert.deepEqual(counts, [2]);
    overview = new Promise<object>((resolve) => { finish = resolve; });
    root.button("Refresh")!.click();
    await mount(bundle, root, app, "memory");
    finish({ ok: true, data: { total_pending: 3 } });
    await flush();
    assert.deepEqual(counts, [2, 3]);
  });
});

test("Memory: overlapping resets share the same observed sync, never a newer one", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    let finish!: (r: object) => void;
    const earlier = new Promise<object>((resolve) => { finish = resolve; });
    const { app, store, commands } = toastingApp((c) => {
      if (c.type !== "memory_list") return { ok: true, data: {} };
      if (store.memorySyncGen === 1) return earlier;
      return { ok: true, data: { capacities: { user_used: 222, user_cap: 1500 } } };
    });
    await mount(bundle, root, app, "memory");
    commands.length = 0;
    // The filter's read already sees the new generation before the effect runs.
    store.applyFull({ version: 2, state: { view: { memory_sync_gen: 1 } } });
    root.button("Every session")!.click();
    await flush();
    assert.deepEqual(commands, [{ type: "memory_list", tier: "loaded", limit: 100 }]);
    store.applyFull({ version: 3, state: { view: { memory_sync_gen: 2 } } });
    await mount(bundle, root, app, "memory");
    assert.equal(commands.length, 2);
    finish({ ok: true, data: { capacities: { user_used: 111, user_cap: 1500 } } });
    await flush();
    assert.match(text(root.one("atlas-mem-meters")), /222/);
  });
});

test("Activity: reads on opening that fail show inline and toast nothing", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app, toasts } = toastingApp(() => ({ ok: false, error: "core busy" }));
    await mount(bundle, root, app, "history_safety");
    assert.deepEqual(toasts, []);
    assert.ok(root.all("atlas-warn-line").length >= 2, "the change log's and the lists' errors");
    assert.match(text(root), /core busy/);
  });
});

test("Insights: opening it only reads (Cases with muted ones, the overview, the rules; no curator_report); Run Curator Report fills the routing table", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const routing = { window_days: 30, qualifying_cells: 1, min_sessions: 5, recommendations: [], role_recommendations: [], role_cells: [{ agent_role: "reviewer", provider: "anthropic", model: "m1", runs: 9, success_rate: 1, error_rate: 0, avg_tokens: 10, avg_cost_usd: 0.1, avg_duration_ms: 100 }] };
    const { app, commands, toasts } = toastingApp((c) =>
      c.type === "atlas_overview"
        ? { ok: true, data: { routing_recommendations_count: 2, routing_top_recommendation: "use m1 for reviews", curator_inventory: { skills: 12, agent_skills: 3, papercuts: 4, ts: Math.floor(Date.now() / 1000) - 7200 } } }
        : c.type === "curator_report"
          ? { ok: true, data: { routing } }
          : { ok: true, data: {} },
    );
    await mount(bundle, root, app, "insights");
    assert.deepEqual(commands.map((c) => c.type).sort(), ["atlas_cases_list", "atlas_overview", "loop_findings_list", "rule_list"]);
    assert.deepEqual(commands.find((c) => c.type === "atlas_cases_list"), { type: "atlas_cases_list", include_muted: true });
    assert.equal(commands.some((c) => c.type === "atlas_problems"), false, "no standalone Problems list: Problems are a detector Case's drill-down");
    assert.equal(root.find((el) => el.getAttribute("aria-label") === "Problem window"), null);
    assert.match(text(root), /2 routing recommendations from recent sessions: use m1 for reviews/);
    assert.match(text(root), /Run Curator Report \(below\) for the full table, including subagent roles\./);
    assert.doesNotMatch(text(root), /last curator report/);
    // the curator inventory, beside Routing Telemetry
    const pair = root.one("atlas-insights-pair")!;
    assert.match(text(pair), /Model & Role Routing Telemetry.*Curator Inventory ?Skills ?12 ?Made by agents ?3 ?Papercuts ?4 ?Counted 2h ago by the weekly sweep\./);

    commands.length = 0;
    root.button("Run Curator Report")!.click();
    await flush();
    assert.deepEqual(commands, [{ type: "curator_report", apply_archival: false }]);
    assert.match(text(root), /Subagent Role Performance.*reviewer/);
    assert.equal(toasts.filter((t) => t.err).length, 0);
  });
});

test("Insights: Queue Pruning Proposals reports the reply; a failed button command toasts once; reads on opening fail inline", async () => {
  const bundle = await loadBundle(EXPORTS);
  assert.equal(bundle.pruneMessage({ proposals_created: 2, candidates: [{}, {}] }), "Queued 2 rule removal proposals for approval");
  assert.equal(bundle.pruneMessage({ proposals_created: 1, candidates: [{}] }), "Queued 1 rule removal proposal for approval");
  assert.equal(bundle.pruneMessage({ proposals_created: 0, candidates: [{}] }), "1 pruning candidate; none new to queue");
  assert.equal(bundle.pruneMessage({ proposals_created: 0, candidates: [{}, {}] }), "2 pruning candidates; none new to queue");
  assert.equal(bundle.pruneMessage({ proposals_created: 0, candidates: [] }), "No pruning candidates");
  await withDom(bundle, async ({ root }) => {
    let readsFail = true;
    let pruneFails = false;
    const { app, commands, toasts } = toastingApp((c) =>
      c.type === "rule_prune"
        ? pruneFails
          ? { ok: false, error: "prune failed here" }
          : { ok: true, data: { min_age_days: c.min_age_days, proposals_created: 3, candidates: [{}, {}, {}] } }
        : c.type === "rule_drift_lint"
          ? { ok: false, error: "lint failed here" }
          : readsFail
            ? { ok: false, error: "core busy" }
            : { ok: true, data: {} },
    );
    await mount(bundle, root, app, "insights");
    assert.deepEqual(toasts, [], "reads on opening never toast");
    assert.ok(root.all("atlas-warn-line").length >= 3, "Cases, routing summary and rules show their errors");
    readsFail = false;

    assert.equal(root.find((el) => el.localName === "button" && /^Check Pruning/.test(el.textContent.trim())), null);
    commands.length = 0;
    root.button("Queue Pruning Proposals (90d)")!.click();
    await flush();
    assert.deepEqual(commands[0], { type: "rule_prune", min_age_days: 90 });
    assert.deepEqual(toasts, [{ text: "Queued 3 rule removal proposals for approval", err: false }]);
    assert.match(text(root), /Queued 3 rule removal proposals for approval/);
    assert.doesNotMatch(text(root), /already waiting/);

    // a failed run: app.run's toast, and the last run's summary goes
    toasts.length = 0;
    pruneFails = true;
    root.button("Queue Pruning Proposals (90d)")!.click();
    await flush();
    assert.deepEqual(toasts, [{ text: "prune failed here", err: true }]);
    assert.doesNotMatch(text(root), /Queued 3 rule removal proposals/);

    toasts.length = 0;
    root.button("Run Drift Lint")!.click();
    await flush();
    assert.deepEqual(toasts, [{ text: "lint failed here", err: true }]);
  });
});

test("Insights: a failed Cases load clears the last list's rows and shows the error inline", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const row = { case_id: "case_a", source_kind: "papercut", severity_tier: 2, status: "observed", title: "sleep-poll in CI", muted: false, core_stamped: true, evidence_refs: [] };
    let fail = false;
    const { app, toasts } = toastingApp((c) =>
      c.type === "atlas_cases_list" ? (fail ? { ok: false, error: "cases timed out" } : { ok: true, data: { cases: [row], muted_count: 0, verifying: [] } }) : { ok: true, data: {} },
    );
    await mount(bundle, root, app, "insights");
    assert.match(text(root), /sleep-poll in CI/);
    fail = true;
    root.button("Refresh")!.click();
    await flush();
    assert.doesNotMatch(text(root), /sleep-poll in CI/, "no stale rows under a failed read");
    assert.match(text(root.one("atlas-warn-line")), /cases timed out/);
    assert.deepEqual(toasts, []);
  });
});
