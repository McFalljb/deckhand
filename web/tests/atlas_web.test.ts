// Atlas's Activity & Audit and Insights views in a browser (web/src/app/atlas/): what each control
// sends, that opening a view only reads, that a failure toasts once (app.run's own toast) and that
// a read on opening shows its error inline, and where the moved Mods view leads.

import { test } from "node:test";
import assert from "node:assert/strict";
import { FakeEvent, flush, loadBundle, makeApp, withDom, type FakeElement } from "./fakedom.ts";

const EXPORTS = `
  export { AtlasViewPanel } from "./AtlasPage.tsx";
  export { LEDGER_KINDS } from "./atlas/ActivityPanel.tsx";
  export { pruneMessage } from "./atlas/InsightsPanel.tsx";
  export { takePendingSettingsSection } from "./settingsNav.ts";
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
    const { app, commands, toasts } = toastingApp((c) =>
      c.type === "ledger_list" ? { ok: true, data: { changes: [CHANGE] } } : c.type === "ledger_undo" ? { ok: false, error: "snapshot missing" } : { ok: true, data: {} },
    );
    await mount(bundle, root, app, "history_safety");
    for (const label of ["Last 1h", "Last 24h", "Last 7d", "Confirm Undo"]) assert.equal(root.button(label), null, `no ${label}`);
    assert.equal(root.find((el) => el.getAttribute("role") === "alertdialog"), null);
    assert.match(text(root), /Undo since… .* is done in Deckhand on your Mac/);
    root.button("Undo")!.click();
    await flush();
    assert.deepEqual(commands.filter((c) => c.type === "ledger_undo"), [{ type: "ledger_undo", change_id: 7 }]);
    assert.deepEqual(toasts, [{ text: "snapshot missing", err: true }], "app.run's toast only");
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

test("Insights: opening it only reads (no curator_report); problem filters send their arguments; Run Curator Report fills the routing table", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const routing = { window_days: 30, qualifying_cells: 1, min_sessions: 5, recommendations: [], role_recommendations: [], role_cells: [{ agent_role: "reviewer", provider: "anthropic", model: "m1", runs: 9, success_rate: 1, error_rate: 0, avg_tokens: 10, avg_cost_usd: 0.1, avg_duration_ms: 100 }] };
    const { app, commands, toasts } = toastingApp((c) =>
      c.type === "atlas_overview"
        ? { ok: true, data: { routing_recommendations_count: 2, routing_top_recommendation: "use m1 for reviews" } }
        : c.type === "curator_report"
          ? { ok: true, data: { routing } }
          : { ok: true, data: {} },
    );
    await mount(bundle, root, app, "insights");
    assert.deepEqual(commands.map((c) => c.type).sort(), ["atlas_overview", "atlas_problems", "rule_list"]);
    assert.deepEqual(commands.find((c) => c.type === "atlas_problems"), { type: "atlas_problems", days: 14, limit: 25 });
    assert.match(text(root), /2 routing recommendations from recent sessions: use m1 for reviews/);
    assert.match(text(root), /Run Curator Report \(below\) for the full table, including subagent roles\./);
    assert.doesNotMatch(text(root), /last curator report/);

    const window = root.find((el) => el.getAttribute("aria-label") === "Problem window")!;
    const days = window.findAll((el) => el.localName === "button");
    assert.deepEqual(days.map((b) => b.getAttribute("aria-pressed")), ["false", "true", "false"]);
    commands.length = 0;
    days[2].click();
    await flush();
    assert.deepEqual(commands, [{ type: "atlas_problems", days: 30, limit: 25 }]);
    assert.deepEqual(days.map((b) => b.getAttribute("aria-pressed")), ["false", "false", "true"]);
    const select = (label: string) => root.find((el) => el.localName === "select" && el.getAttribute("aria-label") === label)!;
    commands.length = 0;
    select("Detector").value = "polling_loop";
    select("Detector").dispatchEvent(new FakeEvent("change", { bubbles: true }));
    await flush();
    assert.deepEqual(commands, [{ type: "atlas_problems", days: 30, limit: 25, detector: "polling_loop" }]);
    commands.length = 0;
    select("Project").value = "1";
    select("Project").dispatchEvent(new FakeEvent("change", { bubbles: true }));
    await flush();
    assert.deepEqual(commands, [{ type: "atlas_problems", days: 30, limit: 25, detector: "polling_loop", project_id: 1 }]);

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
    assert.ok(root.all("atlas-warn-line").length >= 3, "problems, routing summary and rules show their errors");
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

test("Insights: a failed Problems load clears the last filter's rows and shows the error inline", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const problem = { id: "p1", detector: "polling_loop", title: "sleep-poll in CI", count: 4, sessions: 2, days: 14, total_ms: 0, trend: "", status: "open", top_ops: [] };
    const { app, toasts } = toastingApp((c) =>
      c.type === "atlas_problems" ? (c.days === 30 ? { ok: false, error: "problems timed out" } : { ok: true, data: { problems: [problem] } }) : { ok: true, data: {} },
    );
    await mount(bundle, root, app, "insights");
    assert.match(text(root), /sleep-poll in CI/);
    const window = root.find((el) => el.getAttribute("aria-label") === "Problem window")!;
    window.findAll((el) => el.localName === "button")[2].click();
    await flush();
    assert.doesNotMatch(text(root), /sleep-poll in CI/, "no 14d rows under the 30d chip");
    assert.match(text(root.one("atlas-warn-line")), /problems timed out/);
    assert.deepEqual(toasts, []);
  });
});

test("Atlas's moved Mods view opens Settings at Extensions & Mods", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app } = makeApp();
    await mount(bundle, root, app, "mods");
    bundle.takePendingSettingsSection();
    root.button("Open Settings → Extensions & Mods")!.click();
    assert.equal(app.route.screen, "settings");
    assert.equal(bundle.takePendingSettingsSection(), "mods");
  });
});
