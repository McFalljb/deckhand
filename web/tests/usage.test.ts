// The Usage page (web/src/app/usage.ts, UsagePage.tsx): the rows' rules, then the page, the right
// column's footer and its entries drawn into a fake DOM.

import { test } from "node:test";
import assert from "node:assert/strict";
import {
  accountFoot,
  ageText,
  clockText,
  costText,
  countdownText,
  durationText,
  homeOf,
  localLine,
  periodBrief,
  periodStat,
  planName,
  resetPassed,
  roleRuns,
  subagentSplit,
  subagentsShown,
  summaryLine,
  tilde,
  tokensText,
  usageAccounts,
  usageLevel,
  usageRow,
  usageSubagents,
  windowLabel,
} from "../src/app/usage.ts";
import { flush, loadBundle, makeApp, withDom, type FakeElement } from "./fakedom.ts";

const P = (turns = 0, input = 0, output = 0, cost = 0, cache_read = 0, cache_write = 0) => ({ turns, input, output, cache_read, cache_write, cost });

// The usage section as the core sends it (src/core/state_wire.odin: enums lowercased, times in
// Unix seconds), read at `now`.
function section(now: number) {
  return {
    usage: [
      {
        key: "claude:/Users/me/.claude", source: "claude", home: "/Users/me/.claude", label: "Work", plan: "max", status: "ok",
        windows: [
          { name: "", used_percent: 82.4, window_mins: 300, resets_at: now + 3 * 3600 + 5 * 60 },
          { name: "", used_percent: 18, window_mins: 10080, resets_at: now + 3 * 86400 },
          { name: "opus", used_percent: 97, window_mins: 10080, resets_at: now + 3 * 86400 },
        ],
        credits: "none", limit_hit: false, read_at: now - 240, tried_at: now - 240, error: "", also: ["/Users/me/.claude-b"], reading: false, via: "status_line", extra_at: 0, no_limits_why: "", live_note: "", provider: "",
        today: P(), week: P(), month: P(), models: [],
      },
      {
        key: "codex:/Users/me/.codex", source: "codex", home: "/Users/me/.codex", label: "Codex", plan: "plus", status: "signed_out",
        windows: [], credits: "", limit_hit: false, read_at: 0, tried_at: 0, error: "", also: [], reading: false, via: "none", extra_at: 0, no_limits_why: "", live_note: "", provider: "",
        today: P(), week: P(), month: P(), models: [],
      },
      {
        key: "pi:openai", source: "pi", home: "", label: "OpenAI", plan: "", status: "ok", windows: [], credits: "", limit_hit: false, read_at: now - 60, tried_at: 0, error: "", also: [], reading: false, via: "none", extra_at: 0, no_limits_why: "", live_note: "", provider: "openai",
        today: P(1, 1000, 200, 0.25), week: P(3, 400_000, 20_000, 6.71, 5000, 300), month: P(9, 1_300_000, 100_000, 142),
        models: [
          { model: "gpt-x", today: P(1, 1000, 200, 0.25), week: P(2, 300_000, 10_000, 5), month: P(6, 900_000, 50_000, 100) },
          { model: "gpt-mini", today: P(), week: P(1, 100_000, 10_000, 1.71), month: P(3, 400_000, 50_000, 42) },
        ],
      },
      {
        key: "antigravity:antigravity", source: "antigravity", home: "", label: "Antigravity", plan: "", status: "ok", windows: [], credits: "", limit_hit: false, read_at: now - 60, tried_at: 0, error: "", also: [], reading: false, via: "none", extra_at: 0, no_limits_why: "", live_note: "", provider: "antigravity",
        today: P(), week: P(), month: P(2, 4000, 200, 0), models: [],
      },
    ],
    usage_subagents: {
      parent_today: P(1, 1000, 200, 0.25), parent_week: P(10, 300_000, 20_000, 6),
      parent_month: P(20, 900_000, 60_000, 100),
      subagent_today: P(), subagent_week: P(6, 100_000, 10_000, 2), subagent_month: P(8, 400_000, 40_000, 42),
      subagent_runs: 4,
      roles: [
        { role: "reviewer", runs: 3, today_runs: 0, week_runs: 2, today: P(), week: P(4, 80_000, 8000, 1.5), month: P(5, 300_000, 30_000, 30), avg_duration_ms: 185_000 },
        { role: "worker", runs: 1, today_runs: 0, week_runs: 0, today: P(), week: P(), month: P(3, 100_000, 10_000, 12), avg_duration_ms: 0 },
      ],
    },
  };
}

test("usage texts: tokens, cost, window names, levels, ages, countdowns, plans and durations", () => {
  assert.deepEqual([842, 4200, 420_000, 1_400_000, 142_000_000, 1_200_000_000, -5].map(tokensText), ["842", "4.2k", "420k", "1.4M", "142M", "1.2B", "0"]);
  assert.deepEqual([0, 0.004, 6.71, 142.4].map(costText), ["", "<$0.01", "$6.71", "$142"]);
  assert.deepEqual([0, 300, 10080, 20160, 1440, 45].map(windowLabel), ["limit", "5h", "wk", "2wk", "1d", "45m"]);
  assert.deepEqual([usageLevel(10, false), usageLevel(80, false), usageLevel(95, false), usageLevel(10, true)], ["normal", "warn", "full", "full"]);
  assert.deepEqual([ageText(0, 1000), ageText(990, 1000), ageText(1000 - 240, 1000), ageText(90_000 - 3 * 3600, 90_001), ageText(1, 2 * 86400 + 2)], ["", "now", "4m ago", "3h ago", "2d ago"]);
  assert.deepEqual([countdownText(0, 100), countdownText(90, 100), countdownText(130, 100), countdownText(100 + 12 * 60, 100), countdownText(100 + 3 * 3600 + 5 * 60, 100), countdownText(100 + 2 * 86400 + 4 * 3600, 100)], ["", "", "in <1m", "in 12m", "in 3h 05m", "in 2d 4h"]);
  assert.deepEqual([planName(""), planName("plus"), planName("self_serve_business")], ["", "Plus", "Self serve business"]);
  assert.deepEqual([0, 850, 42_000, 185_000, 180_000, 7_440_000].map(durationText), ["", "850ms", "42s", "3m05s", "3m", "2h04m"]);
});

test("usage clock: a reset time today, this week, and later, in the browser's local time", () => {
  const at = (y: number, mo: number, d: number, h: number, mi: number) => Math.floor(new Date(y, mo, d, h, mi).getTime() / 1000);
  const now = at(2026, 10, 30, 9, 0);
  assert.equal(clockText(0, now), "");
  assert.equal(clockText(at(2026, 10, 30, 15, 40), now), "15:40");
  assert.equal(clockText(at(2026, 11, 1, 2, 5), now), "2:05", "within 18 hours: the time alone");
  assert.equal(clockText(at(2026, 11, 3, 9, 0), now), "Thu 9:00");
  assert.equal(clockText(at(2026, 11, 30, 9, 0), now), "Dec 30");
});

test("usage rows: every window's bar, the fullest main one, its level and what the row says instead", () => {
  const now = 1_800_000_000;
  const list = usageAccounts(section(now).usage);
  assert.equal(list.length, 4);
  const r = usageRow(list[0], now, "/Users/me");
  assert.deepEqual(r.bars.map((b) => [b.label, b.percent, b.level, b.main]), [["5h", 82, "warn", true], ["wk", 18, "normal", true], ["opus wk", 97, "full", false]]);
  assert.equal(r.fullest, 0, "the fullest of the main limit's windows (a model's window is not it)");
  assert.equal(r.bars[0].countdown, "in 3h 05m");
  assert.match(r.bars[0].reset, /^resets \d{1,2}:\d\d$/);
  assert.equal(r.line, "5h 82% · 4m ago");
  assert.equal(r.note, "");
  assert.equal(r.stale, false);
  // a reached limit: said in words, the main windows full
  const hit = usageRow({ ...list[0], limit_hit: true }, now);
  assert.equal(hit.note, "limit reached");
  assert.equal(hit.line, "limit reached · 5h 82% · 4m ago");
  assert.deepEqual(hit.bars.map((b) => b.level), ["full", "full", "full"]);
  // a read over an hour old fades; a window whose reset passed since says so instead of its percent
  const old = usageRow({ ...list[0], read_at: now - 2 * 3600, windows: [{ name: "", used_percent: 90, window_mins: 300, resets_at: now - 60 }] }, now);
  assert.equal(old.stale, true);
  assert.equal(old.bars[0].passed, true);
  assert.match(old.bars[0].note, /^reset at \d{1,2}:\d\d, no new data$/);
  assert.equal(old.fullest, -1);
  assert.equal(resetPassed({ name: "", used_percent: 1, window_mins: 300, resets_at: now + 1 }, now - 10, now), false);
  // not known, and two windows of one name
  const odd = usageRow({ ...list[0], windows: [{ name: "", used_percent: -1, window_mins: 0, resets_at: 0 }, { name: "", used_percent: 150, window_mins: 0, resets_at: 0 }] }, now);
  assert.deepEqual(odd.bars.map((b) => [b.label, b.percent, b.level]), [["limit", -1, "normal"], ["limit 2", 100, "full"]]);
  // what a row says in place of bars
  assert.equal(usageRow(list[1], now).note, "signed out");
  assert.equal(usageRow({ ...list[1], status: "no_limits" }, now).note, "no plan limits (API key)");
  assert.equal(usageRow({ ...list[1], status: "no_limits", no_limits_why: "Bedrock" }, now).note, "no plan limits (Bedrock)");
  assert.equal(usageRow({ ...list[1], status: "error", error: "timed out" }, now).note, "can't read: timed out");
  assert.equal(usageRow({ ...list[1], status: "unknown" }, now).note, "not read yet");
  assert.equal(usageRow({ ...list[1], status: "unknown", reading: true }, now).note, "reading…");
  assert.equal(usageRow({ ...list[1], status: "ok" }, now).note, "no limits reported");
  // a local provider's line; a field the core does not send reads as its zero
  assert.equal(localLine(list[2]), "today $0.25");
  assert.equal(localLine(list[3]), "30d 4.2k");
  assert.equal(usageRow(list[2], now).line, "today $0.25");
  const bare = usageAccounts([{ key: "codex:x", source: "codex" }, null, "junk"]);
  assert.equal(bare.length, 1);
  assert.deepEqual([bare[0].status, bare[0].windows.length, bare[0].month.turns, bare[0].via], ["unknown", 0, 0, "none"]);
  assert.deepEqual(usageAccounts(undefined), []);
});

test("usage sums: the summary line, a provider's periods, the parent vs subagents split and the folders", () => {
  const now = 1_800_000_000;
  const list = usageAccounts(section(now).usage);
  assert.equal(summaryLine(list), "2 plan accounts · 2 providers · Today $0.25 · 7d $6.71");
  assert.equal(summaryLine([list[3]]), "1 provider · 30d 4.2k tok");
  assert.equal(summaryLine([]), "");
  assert.equal(periodStat(list[2].week), "$6.71 · 425k tok · 3 turns");
  assert.equal(periodStat(list[3].month), "4.2k tok · 2 turns");
  assert.equal(periodStat(list[3].today), "no activity");
  assert.equal(periodBrief("7d", list[2].week), "7d $6.71 (425k)");
  assert.equal(periodBrief("Today", list[3].today), "Today 0");
  const sub = usageSubagents(section(now).usage_subagents);
  assert.equal(subagentsShown(sub), true);
  assert.equal(subagentsShown(usageSubagents(undefined)), false);
  const wk = subagentSplit(sub, "week");
  assert.deepEqual([wk.subPct, wk.parentPct, wk.bySpend, wk.any], [25, 75, true, true], "by spend when any costs");
  const free = subagentSplit(usageSubagents({ parent_week: P(1, 300, 0, 0), subagent_week: P(1, 100, 0, 0) }), "week");
  assert.deepEqual([free.subPct, free.parentPct, free.bySpend], [25, 75, false], "by tokens when nothing costs");
  const none = subagentSplit(sub, "today");
  assert.deepEqual([none.subPct, none.parentPct, none.any], [0, 100, true]);
  assert.deepEqual([subagentSplit(usageSubagents({}), "week").parentPct, subagentSplit(usageSubagents({}), "week").any], [0, false]);
  assert.deepEqual([roleRuns(sub.roles[0], "today"), roleRuns(sub.roles[0], "week"), roleRuns(sub.roles[0], "month")], [0, 2, 3]);
  const home = homeOf([{ cwd: "/srv/x", label: "x" }, { cwd: "/Users/me/code/app", label: "~/code/app" }]);
  assert.equal(home, "/Users/me");
  assert.deepEqual([tilde("/Users/me/.codex", home), tilde("/Users/me", home), tilde("/Users/meow/x", home), tilde("/opt/x", "")], ["~/.codex", "~", "/Users/meow/x", "/opt/x"]);
  assert.equal(accountFoot(list[0], home), "credits: none · ~/.claude + ~/.claude-b");
  assert.equal(accountFoot({ ...list[0], credits: "", also: [], live_note: "managed status line", error: "boom" }, home), "~/.claude · managed status line · last read failed: boom");
});

// ---- the page, drawn ----

const EXPORTS = `
  export { UsagePage } from "./UsagePage.tsx";
  export { RightPanels, TopBar } from "./Bars.tsx";
  export { Sidebar } from "./Sidebar.tsx";
  export { ACTIONS } from "./Palette.tsx";
`;
const text = (el: FakeElement | null | undefined) => (el ? el.textContent.replace(/\s+/g, " ").trim() : "");

test("UsagePage: header, plan limits with reset countdowns, providers by period, the subagents table, and Close", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root, press }) => {
    const { app } = makeApp({ sections: { usage: section(Date.now() / 1000) } });
    let closed = 0;
    const draw = () => bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.UsagePage, { onClose: () => closed++ })), root as unknown as Element);
    draw();
    await flush();

    assert.equal(text(root.one("usage-title")), "Usage");
    assert.equal(text(root.one("usage-summary")), "2 plan accounts · 2 providers · Today $0.25 · 7d $6.71");
    assert.ok(root.button("Refresh"), "Refresh");
    assert.ok(root.button("Close"), "Close");
    const sections = root.all("usage-section");
    assert.deepEqual(sections.map((s) => s.getAttribute("aria-label")), ["Plan limits", "Providers", "Subagents breakdown"]);
    assert.equal(root.one("usage-empty"), null);

    // Plan limits: Claude Code's windows as bars, each with when it resets and how long until then
    const [claude, codex] = sections[0].all("usage-card");
    assert.equal(text(sections[0].one("usage-section-meta")), "2 accounts");
    assert.equal(text(claude.one("usage-card-title")), "Work");
    assert.equal(text(claude.one("usage-plan")), "Max");
    assert.equal(text(claude.one("usage-card-meta")), "Claude status line · 4m ago");
    const rows = claude.all("usage-bar-row");
    assert.deepEqual(rows.map((r) => text(r.one("usage-bar-label"))), ["5h", "wk", "opus wk"]);
    assert.deepEqual(rows.map((r) => text(r.one("usage-bar-pct"))), ["82%", "18%", "97%"]);
    const bar = rows[0].one("usage-bar")!;
    assert.deepEqual([bar.getAttribute("role"), bar.getAttribute("aria-valuenow"), bar.getAttribute("aria-valuetext")], ["progressbar", "82", "82% used"]);
    const fill = rows[0].one("usage-bar-fill")!;
    assert.equal(fill.style.width, "82%");
    assert.ok(fill.hasClass("level-warn") && rows[2].one("usage-bar-fill")!.hasClass("level-full") && rows[1].one("usage-bar-fill")!.hasClass("level-normal"));
    assert.match(text(rows[0].one("usage-bar-reset")), /^resets \d{1,2}:\d\d · in 3h 0[45]m$/);
    assert.equal(text(claude.one("usage-foot")), "credits: none · ~/.claude + ~/.claude-b");
    assert.equal(text(codex.one("usage-note")), "signed out");
    assert.equal(codex.all("usage-bar-row").length, 0);

    // Providers: 7 days first; Today and 30d on the switch
    const prov = sections[1];
    const radios = prov.one("usage-periods")!.findAll((el) => el.getAttribute("role") === "radio");
    assert.deepEqual(radios.map((b) => [text(b), b.getAttribute("aria-checked")]), [["Today", "false"], ["7d", "true"], ["30d", "false"]]);
    let [openai, agy] = prov.all("usage-card");
    assert.equal(text(openai.one("usage-card-title")), "OpenAI");
    assert.equal(text(openai.one("usage-card-meta")), "$6.71 · 425k tok · 3 turns");
    assert.match(text(openai), /Today \$0\.25 \(1\.2k\) · 7d \$6\.71 \(425k\) · 30d \$142 \(1\.4M\)/);
    assert.match(text(openai), /7 days tokens: in 400k · out 20k · cache read 5\.0k · cache write 300/);
    assert.deepEqual(openai.all("usage-model-row").map((m) => text(m)), ["gpt-x$5.00 · 310k tok · 2 turns", "gpt-mini$1.71 · 110k tok · 1 turn"]);
    assert.equal(text(agy.one("usage-card-meta")), "no activity");
    radios[0].click();
    await flush();
    [openai, agy] = root.all("usage-section")[1].all("usage-card");
    assert.equal(text(openai.one("usage-card-meta")), "$0.25 · 1.2k tok · 1 turn");
    assert.deepEqual(openai.all("usage-model-row").map((m) => text(m.one("usage-model-name"))), ["gpt-x"], "only the models used in the period");
    root.all("usage-section")[1].one("usage-periods")!.findAll((el) => el.getAttribute("role") === "radio")[2].click();
    await flush();
    [openai, agy] = root.all("usage-section")[1].all("usage-card");
    assert.equal(text(openai.one("usage-card-meta")), "$142 · 1.4M tok · 9 turns");
    assert.equal(text(agy.one("usage-card-meta")), "4.2k tok · 2 turns");

    // Subagents: the share of spend and each role's runs, tokens, cost (30 days now)
    const subs = root.all("usage-section")[2];
    assert.equal(text(subs.one("usage-section-meta")), "30 days");
    assert.equal(text(subs.one("usage-card-title")), "Parent vs Subagents");
    assert.equal(text(subs.one("usage-card-meta")), "$42.00 · 440k tok · 30% of spend");
    assert.match(text(subs), /Parent \$100 \(960k · 70%\) · Subagents \$42\.00 \(440k · 30%\)/);
    assert.equal(subs.one("usage-split-sub")!.style.width, "30%");
    assert.deepEqual(subs.find((el) => el.localName === "thead")!.findAll((el) => el.localName === "th").map(text), ["By role", "Runs", "Tokens", "Cost", "Avg"]);
    const body = subs.find((el) => el.localName === "tbody")!.findAll((el) => el.localName === "tr");
    assert.deepEqual(body.map((tr) => tr.childNodes.map((c) => c.textContent)), [["reviewer", "3", "330k", "$30.00", "3m05s"], ["worker", "1", "110k", "$12.00", "–"]]);

    // Close, and Esc (not while an overlay is open over the page)
    root.button("Close")!.click();
    assert.equal(closed, 1);
    app.overlay.palette = true;
    draw();
    await flush();
    press("Escape");
    assert.equal(closed, 1, "the palette takes Esc first");
    app.overlay.palette = false;
    draw();
    await flush();
    assert.equal(press("Escape").defaultPrevented, true);
    assert.equal(closed, 2);
  });
});

test("UsagePage: Esc in a field or a dialog is that field's (the sidebar's filter, a limit's value): the page stays open", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root, press }) => {
    const { app } = makeApp({ sections: { usage: section(Date.now() / 1000) } });
    let closed = 0;
    // the page beside the left column's filter field, a Jobs limit's field and a dialog, as in the window
    bundle.render(
      bundle.h(
        bundle.AppCtx.Provider,
        { value: app },
        bundle.h(
          "div",
          {},
          bundle.h("input", { id: "sidebar-filter", class: "filter-input" }),
          bundle.h("textarea", { class: "note" }),
          bundle.h("select", { class: "pick" }),
          bundle.h("div", { class: "editable", contenteditable: "true" }),
          bundle.h("div", { role: "dialog" }, bundle.h("button", { class: "in-dialog" }, "OK")),
          bundle.h("button", { class: "plain" }, "Plain"),
          bundle.h(bundle.UsagePage, { onClose: () => closed++ }),
        ),
      ),
      root as unknown as Element,
    );
    await flush();
    for (const cls of ["filter-input", "note", "pick", "editable", "in-dialog"]) {
      const e = press("Escape", root.one(cls)!);
      assert.equal(closed, 0, `Esc in .${cls} does not close Usage`);
      assert.equal(e.defaultPrevented, false, `Esc in .${cls} is left to it`);
    }
    // anywhere else (a button, the page itself, nothing focused): Esc closes the page
    assert.equal(press("Escape", root.one("plain")!).defaultPrevented, true);
    assert.equal(closed, 1);
    press("Escape", root.one("usage-title")!);
    assert.equal(closed, 2);
    press("Escape");
    assert.equal(closed, 3);
    press("Enter", root.one("plain")!);
    assert.equal(closed, 3, "only Esc");
  });
});

test("UsagePage: Refresh is busy until answered and while an account is read; a refusal is said on the page", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const sec = section(Date.now() / 1000);
    let answer: (r: any) => void = () => {};
    const { app, store, commands, toasts } = makeApp({ sections: { usage: sec }, onRun: () => new Promise((res) => (answer = res)) });
    const draw = () => bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.UsagePage, { onClose() {} })), root as unknown as Element);
    draw();
    await flush();
    const btn = () => root.one("usage-refresh")!;
    assert.deepEqual([text(btn()), btn().disabled, btn().getAttribute("aria-busy")], ["Refresh", false, "false"]);

    // in flight: one command, the button says so and cannot be pressed again
    btn().click();
    await flush();
    assert.deepEqual(commands, [{ type: "refresh_usage" }]);
    assert.deepEqual([text(btn()), btn().disabled, btn().getAttribute("aria-busy")], ["Refreshing…", true, "true"]);
    btn().click();
    await flush();
    assert.equal(commands.length, 1, "no second read while one is in flight");

    // refused: the core's own words on the page (an alert), the button back
    answer({ ok: false, error: "nothing to read now: Claude Code's usage comes from its tabs' status line (Check Claude usage in the background is off)" });
    await flush();
    const alert = root.one("usage-error")!;
    assert.equal(alert.getAttribute("role"), "alert");
    assert.match(text(alert), /^nothing to read now: Claude Code's usage comes from its tabs' status line/);
    assert.deepEqual([text(btn()), btn().disabled], ["Refresh", false]);
    assert.deepEqual(toasts, [], "said once, on the page");

    // again: taken; the error goes, and the button stays busy while the core reads an account
    btn().click();
    await flush();
    assert.equal(root.one("usage-error"), null, "a new try clears the last refusal");
    answer({ ok: true });
    await flush();
    assert.deepEqual([text(btn()), btn().disabled], ["Refresh", false]);
    sec.usage[1].reading = true;
    store.applyDelta({ version: 2, sections: { usage: sec } });
    draw();
    await flush();
    assert.deepEqual([text(btn()), btn().disabled, btn().getAttribute("aria-busy")], ["Refreshing…", true, "true"]);
    assert.match(text(root.all("usage-card")[1].one("usage-card-meta")), /reading…$/);
    sec.usage[1].reading = false;
    store.applyDelta({ version: 3, sections: { usage: sec } });
    draw();
    await flush();
    assert.equal(text(btn()), "Refresh");

    // the link is down: its own words, not the core's
    btn().click();
    await flush();
    answer({ ok: false, error: "not connected" });
    await flush();
    assert.equal(text(root.one("usage-error")), "Not connected: Refresh again once the page is back");
  });
});

test("UsagePage: with no usage data it says so, offers Harnesses & Accounts settings, and has no Refresh", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app, commands } = makeApp({ phone: true });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.UsagePage, { onClose() {} })), root as unknown as Element);
    await flush();
    assert.ok(root.one("usage-page")!.hasClass("phone"));
    const empty = root.one("usage-empty")!;
    assert.equal(text(empty.one("usage-empty-title")), "No usage data yet");
    assert.match(text(empty.one("usage-empty-text")), /Install Codex or Claude Code for plan-limit bars, or run pi or Antigravity sessions/);
    assert.equal(root.one("usage-refresh"), null);
    assert.equal(root.one("usage-summary"), null);
    assert.equal(root.all("usage-section").length, 0);
    assert.ok(root.button("Close"));
    root.button("Harnesses & Accounts settings…")!.click();
    assert.equal(app.route.screen, "settings");
    assert.deepEqual(commands, []);
  });
});

test("UsagePage: only plan accounts, or only subagents: no empty Providers card, and the period switch moves", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const sec = section(Date.now() / 1000);
    const { app } = makeApp({ sections: { usage: { usage: sec.usage.slice(0, 1), usage_subagents: sec.usage_subagents } } });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.UsagePage, { onClose() {} })), root as unknown as Element);
    await flush();
    const sections = root.all("usage-section");
    assert.deepEqual(sections.map((s) => s.getAttribute("aria-label")), ["Plan limits", "Subagents breakdown"]);
    assert.equal(text(sections[0].one("usage-section-meta")), "1 account");
    assert.ok(sections[1].one("usage-periods"), "the switch sits on the subagents head when no provider card has it");
    // a period with no subagent activity says so in place of the table
    sections[1].one("usage-periods")!.findAll((el) => el.getAttribute("role") === "radio")[0].click();
    await flush();
    const subs = root.all("usage-section")[1];
    assert.equal(text(subs.one("usage-card-meta")), "no activity in period");
    assert.match(text(subs), /No subagent activity in period/);
    assert.equal(subs.find((el) => el.localName === "table"), null);
  });
});

test("right column: the Usage footer lists each account, folds itself while action items wait, and opens the page", async () => {
  const bundle = await loadBundle(EXPORTS);
  const session = { id: 10, machine: 0, agent: "pi", pi_session_id: "s1", project_id: 1, cwd: "/Users/me/code/app", active_tab: 19, title: "Work" };
  const piTab = { id: 19, machine: 0, kind: { pi_tab: {} }, title: "pi", status: "running", agent: "idle", waiting: false, question: false, unseen: false };
  const base = { sessions: { open_sessions: [session], current_session: 10, home: 0 }, "tabs:10": [piTab], usage: section(Date.now() / 1000) };
  const item = { id: "a1", rev: 1, title: "Approve the migration", mode: "single", options: [{ label: "Tonight" }], status: "open" };

  // no action items: unfolded, a line per account with its fullest window's bar
  await withDom(bundle, async ({ root }) => {
    const { app } = makeApp({ sections: base });
    const draw = () => bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.RightPanels, {})), root as unknown as Element);
    draw();
    await flush();
    const foot = root.one("usage-footer")!;
    assert.ok(foot && !foot.hasClass("folded"));
    assert.equal(foot.one("usage-footer-toggle")!.getAttribute("aria-expanded"), "true");
    assert.deepEqual(foot.all("usage-footer-row").map((r) => [text(r.one("usage-footer-name")), text(r.one("usage-footer-line"))]), [["Work", "5h 82% · 4m ago"], ["Codex", "signed out"], ["OpenAI", "today $0.25"], ["Antigravity", "30d 4.2k"]]);
    assert.equal(foot.all("usage-footer-row")[0].one("usage-bar-fill")!.style.width, "82%");
    assert.ok(foot.all("usage-footer-row")[0].one("usage-footer-line")!.hasClass("level-warn"));
    assert.ok(root.one("right-scroll"), "the panels scroll above the footer");
    assert.equal(root.one("right-scroll")!.one("usage-footer"), null, "the footer is outside the scrolling panels");
    foot.button("Details")!.click();
    assert.equal(app.route.screen, "usage");
  });

  // action items wait: folded to one line (the account nearest its limit); a click unfolds it,
  // and it stays as the user left it
  await withDom(bundle, async ({ root }) => {
    const { app } = makeApp({ sections: { ...base, "action_items:19": [item] } });
    const draw = () => bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.RightPanels, {})), root as unknown as Element);
    draw();
    await flush();
    assert.match(text(root.one("action-items-panel")), /Action items \(1\)/);
    let foot = root.one("usage-footer")!;
    assert.ok(foot.hasClass("folded"), "folded by itself while an action item is open");
    assert.equal(foot.one("usage-footer-toggle")!.getAttribute("aria-expanded"), "false");
    assert.equal(text(foot.one("usage-footer-brief")), "Work · 5h 82% · 4m ago");
    assert.equal(foot.all("usage-footer-row").length, 0);
    foot.one("usage-footer-toggle")!.click();
    await flush();
    foot = root.one("usage-footer")!;
    assert.ok(!foot.hasClass("folded"));
    assert.equal(foot.all("usage-footer-row").length, 4);
    foot.one("usage-footer-toggle")!.click();
    await flush();
    assert.ok(root.one("usage-footer")!.hasClass("folded"));
  });

  // no usage data: no footer at all
  await withDom(bundle, async ({ root }) => {
    const { app } = makeApp({ sections: { ...base, usage: { usage: [] } } });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.RightPanels, {})), root as unknown as Element);
    await flush();
    assert.equal(root.one("usage-footer"), null);
  });
});

test("Usage entries: the top bar's button, the sidebar's foot (with the fullest limit) and the palette", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app, commands } = makeApp({ sections: { usage: section(Date.now() / 1000), view: { layout: { left_open: true, left_tab: "sessions" }, sidebar: {} }, web: { fleet: { waiting: 0, errors: 0, unseen: 0, working: 0 }, open: [], attention: [], deck: [], filtered: 0, here: { name: "mac", label: "this Mac" }, watch: [] } } });
    const draw = () =>
      bundle.render(
        bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h("div", {}, bundle.h(bundle.TopBar, {}), bundle.h(bundle.Sidebar, { width: 300, onResize() {} }))),
        root as unknown as Element,
      );
    draw();
    await flush();
    const top = root.find((el) => el.localName === "button" && el.getAttribute("aria-label") === "Usage")!;
    assert.ok(top, "the top bar has Usage");
    assert.equal(top.getAttribute("aria-pressed"), "false");
    top.click();
    assert.equal(app.route.screen, "usage");
    draw();
    await flush();
    assert.equal(root.find((el) => el.localName === "button" && el.getAttribute("aria-label") === "Usage")!.getAttribute("aria-pressed"), "true");
    const side = root.one("side-usage")!;
    assert.equal(text(side.one("side-usage-label")), "Usage");
    assert.equal(text(side.one("side-usage-brief")), "5h 82%");
    assert.equal(side.getAttribute("aria-pressed"), "true");
    side.click();
    assert.equal(app.route.screen, "home", "a second click closes the page");
    draw();
    await flush();
    root.one("side-usage")!.click();
    assert.equal(app.route.screen, "usage");

    // the palette: Usage opens the page (closing the palette); Refresh usage only with accounts
    const act = (id: string) => bundle.ACTIONS.find((a: any) => a.id === id);
    app.route.screen = "home";
    app.overlay.palette = true;
    assert.equal(act("usage").label, "Usage");
    act("usage").run(app);
    assert.deepEqual([app.route.screen, app.overlay.palette], ["usage", false]);
    assert.equal(act("usage").detail(app), "current");
    assert.equal(act("usage_refresh").when(app), true);
    act("usage_refresh").run(app);
    await flush();
    assert.deepEqual(commands, [{ type: "refresh_usage" }]);
    assert.equal(act("usage_refresh").when(makeApp().app), false);
  });
});

