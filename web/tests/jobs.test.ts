// The Jobs tab and the job sheet (web/src/app/jobs.ts, Jobs.tsx, JobSheet.tsx): owner groups,
// limits and safety stops, why Run now is off, the sheet's Advanced settings and Run history; and
// with them what else this page gained beside the Mac's: Antigravity's status in Settings and the
// Changes tab's side-by-side diff and Open in editor. Rules first, then the components in a fake DOM.

import { test } from "node:test";
import assert from "node:assert/strict";
import {
  LIMIT_ROWS,
  groupOwnerValue,
  jobGroups,
  jobLine,
  jobRows,
  jobRuns,
  limitEntryHint,
  limitEntryText,
  limitParse,
  limitText,
  limitValue,
  openedSession,
  originLabel,
  tildePath,
  cachedJobRows,
  recentLine,
  relFuture,
  runBlocked,
  runDuration,
  runWhen,
  statusIcon,
  stepAdd,
  stepMove,
  stepRemove,
  STEPS_MAX,
  type JobStep,
} from "../src/app/jobs.ts";
import { DIFF_MODE_KEY, firstHunkLine, loadDiffMode, saveDiffMode, splitDiffRows, splitGutterDigits } from "../src/app/reading.ts";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { FakeEvent, flush, loadBundle, makeApp, wait, withDom, type FakeElement } from "./fakedom.ts";

const text = (el: FakeElement | null | undefined) => (el ? el.textContent.replace(/\s+/g, " ").trim() : "");
const NOW = 1_800_000_000;

// state.jobs as the core sends it (src/core/jobs.odin Job_Row; owner: jobs_owner.odin).
const job = (o: Record<string, any>) => ({
  id: "j", name: "Job", path: "/Users/me/Notes/jobs/j.md", project: "", folder: "/Users/me", schedule: "manual", enabled: true, paused: false, paused_why: "", running: false, queued: false, err: "",
  warnings: [], next_due: 0, last_at: 0, last_status: "", last_headline: "", last_run: "", unread: 0, recent: [], needs_you: [], machine: 0, owner: "other", owner_name: "Other", ...o,
});
const JOBS = [
  job({ id: "zeta1", name: "Zeta sweep", folder: "/Users/me/code/zeta", owner: "project", owner_name: "Zeta" }),
  job({ id: "triage", name: "Triage PRs", project: "~/code/app", folder: "/Users/me/code/app", schedule: "30 7 * * 1-5", owner: "project", owner_name: "app", unread: 2, last_status: "needs_you", last_headline: "2 PRs wait", last_run: "20261116-0730", needs_you: ["Review PR 12", "Review PR 14"], warnings: ["runs more often than every 30 minutes (cost)"], recent: ["- 2026-11-16 07:30 🙋 needs_you 42s $0.10 — 2 PRs wait · [run](file:///x/summary.md)", "- 2026-11-15 07:30 ✅ ok 30s — quiet"] }),
  job({ id: "digest", name: "Digest", owner: "atlas", owner_name: "Atlas", paused: true, paused_why: "3 failures in a row" }),
  job({ id: "lint", name: "Lint", folder: "/Users/me/code/app/web", owner: "project", owner_name: "app", running: true }),
  job({ id: "broken", name: "Broken", err: "schedule: missing" }),
  job({ id: "chatty", name: "Chatty", owner: "chats", owner_name: "Chats", enabled: false, schedule: "every 2h" }),
];
const LIMITS = { max_cost: 0, timeout: 600, max_turns: 0, day: 1, week: 0, month: 0, concurrency: 1, loop_calls: 0, stall: 0, fail_pause: 5 };

test("jobs: grouped by owner in the Mac's order, with what New job writes for each group", () => {
  const rows = jobRows(JOBS);
  const groups = jobGroups(rows);
  assert.deepEqual(groups.map((g) => [g.kind, g.label, g.jobs.map((j) => j.id), g.unread]), [
    ["project", "app", ["triage", "lint"], true],
    ["project", "Zeta", ["zeta1"], false],
    ["atlas", "Atlas", ["digest"], false],
    ["chats", "Chats", ["chatty"], false],
    ["other", "Other", ["broken"], false],
  ]);
  assert.deepEqual(groups.map((g) => g.key), ["0:project:app", "0:project:Zeta", "0:atlas:Atlas", "0:chats:Chats", "0:other:Other"]);
  const projects = [
    { cwd: "/Users/me/code/zeta", label: "~/code/zeta", machine: 0, group: "projects" },
    { cwd: "/Users/me/code/app", label: "~/code/app", machine: 0, group: "projects" },
    { cwd: "/Users/me/code", label: "~/code", machine: 0, group: "projects" },
    { cwd: "/Users/me/Chats", label: "~/Chats", group: "chats" },
  ];
  assert.deepEqual(groups.map((g) => groupOwnerValue(g, projects)), ["/Users/me/code/app", "/Users/me/code/zeta", "atlas", "chats", "none"], "a project by its listed folder: the one a job named, else the deepest listed project holding its jobs");
  assert.equal(groupOwnerValue(groups[1], []), "", "a project the page cannot name: no New job for it");
  assert.equal(groupOwnerValue(groups[0], []), "", "a for_project that names no listed project is never offered");
  // another machine's jobs are its own groups; an older core that names no owner: one flat list
  const remote = jobRows([job({ id: "r1", machine: 2, owner: "project", owner_name: "api" }), job({ id: "r2", machine: 2, owner: "atlas", owner_name: "Atlas" }), job({ id: "r3", machine: 3, owner: "other", owner_name: "" })]);
  assert.deepEqual(jobGroups(remote, 2).map((g) => [g.key, g.jobs.length]), [["2:project:api", 1], ["2:atlas:Atlas", 1]]);
  assert.deepEqual(jobGroups(remote, 3).map((g) => [g.label, g.jobs.length]), [["", 1]]);
  assert.deepEqual(jobGroups(remote, 0), []);
  assert.deepEqual(jobRows(undefined), []);
  assert.equal(jobRows([{ id: "x", owner: "weird" }])[0].owner, "other");
});

test("jobs: a group's New job never preselects a for_project that names no listed project (it falls back to the group's own)", () => {
  const projects = [
    { cwd: "/Users/me/code/app", label: "~/code/app", machine: 0, group: "projects" },
    { cwd: "/Users/me/code", label: "~/code", machine: 0, group: "projects" },
    { cwd: "/Users/me", label: "~", machine: 0, group: "projects" },
    { cwd: "/Users/me/code/app", label: "~/code/app", machine: 2, group: "projects" },
    { cwd: "/Users/me/old-project", label: "~/old-project", machine: 3, group: "projects" },
  ];
  const group = (...jobs: Record<string, any>[]) => jobGroups(jobRows(jobs.map((o, i) => job({ id: "g" + i, owner: "project", owner_name: "app", ...o }))))[0];
  // the job's note still says a project that is gone (renamed, removed): the core grouped it by
  // its folder under app, so "+" is for app, never for ~/old-project
  const stale = group({ project: "~/old-project", folder: "/Users/me/code/app" });
  assert.equal(groupOwnerValue(stale, projects), "/Users/me/code/app");
  assert.equal(groupOwnerValue(group({ project: "/Users/me/old-project", folder: "/Users/me/code/app/web" }), projects), "/Users/me/code/app", "an absolute one too; the deepest project holding the folder");
  // another machine's project of that path is not this machine's
  assert.equal(groupOwnerValue(group({ project: "~/old-project", folder: "/Users/me/elsewhere" }), projects), "", "the home folder holds a job only when it runs exactly there");
  assert.equal(groupOwnerValue(group({ project: "~/old-project", folder: "/Users/me" }), projects), "/Users/me");
  // a for_project that names a listed project decides, wherever the job runs: by ~/…, by its
  // full path (a trailing slash too), and beside a job with a stale one
  assert.equal(groupOwnerValue(group({ project: "~/code/app", folder: "/tmp/scratch" }), projects), "/Users/me/code/app");
  assert.equal(groupOwnerValue(group({ project: "/Users/me/code/app/", folder: "/tmp/scratch" }), projects), "/Users/me/code/app");
  assert.equal(groupOwnerValue(group({ project: "~/old-project", folder: "/Users/me/code/app" }, { project: "~/code/app", folder: "/tmp/scratch" }), projects), "/Users/me/code/app");
  // a name (not a path) is the core's to match: the folder decides here
  assert.equal(groupOwnerValue(group({ project: "app", folder: "/Users/me/code/app/web" }), projects), "/Users/me/code/app");
  assert.equal(groupOwnerValue(group({ project: "app", folder: "/srv/none" }), projects), "");
  // with no project whose label says where home is, a ~/… is matched by the label itself
  assert.equal(groupOwnerValue(group({ project: "~/code/app", folder: "/tmp/x" }), [{ cwd: "/data/app", label: "~/code/app", machine: 0, group: "projects" }]), "/data/app");
});

test("jobs: a row's line, why Run now is off, run marks and the note's run lines", () => {
  const rows = jobRows(JOBS);
  const by = (id: string) => rows.find((j) => j.id === id)!;
  assert.deepEqual(jobLine(by("broken"), NOW), { text: "Error: schedule: missing", tone: "error" });
  assert.deepEqual(jobLine(by("lint"), NOW), { text: "Running…", tone: "running" });
  // a run's step (Job_Row.progress), as the window's row says it
  assert.deepEqual(jobLine({ ...by("lint"), progress: "step 2/4: Prompt triage" }, NOW), { text: "Running · step 2/4: Prompt triage", tone: "running" });
  assert.equal(jobRows([job({ running: true, progress: "Handoff: 3 opened…" })])[0].progress, "Handoff: 3 opened…");
  assert.deepEqual(jobLine(by("digest"), NOW), { text: "Paused: 3 failures in a row", tone: "waiting" });
  assert.deepEqual(jobLine({ ...by("zeta1"), queued: true }, NOW), { text: "Queued (runs at once limit)", tone: "muted" });
  assert.deepEqual(jobLine(by("zeta1"), NOW), { text: "manual · no runs yet", tone: "muted" });
  assert.deepEqual(jobLine(by("chatty"), NOW), { text: "disabled · no runs yet", tone: "muted" });
  assert.deepEqual(jobLine({ ...by("triage"), next_due: NOW + 3 * 3600 + 60 }, NOW), { text: "next in 3h · 🙋 2 PRs wait", tone: "muted" });
  assert.deepEqual([relFuture(NOW + 5, NOW), relFuture(NOW + 300, NOW), relFuture(NOW + 2 * 86400, NOW)], ["now", "in 5m", "in 2d"]);
  assert.deepEqual(["ok", "quiet", "needs_you", "failed", "check_failed", "timeout", "over_limit", "looping", "stalled", "folder_missing", "unchanged", "x"].map(statusIcon), ["✅", "💤", "🙋", "❌", "❌", "⏱", "💸", "🔁", "⏸", "📁", "·", "•"]);
  assert.equal(recentLine(JOBS[1].recent[0]), "2026-11-16 07:30 🙋 needs_you 42s $0.10 — 2 PRs wait");
  assert.equal(recentLine("- plain"), "plain");

  assert.equal(runBlocked(by("triage"), rows, { jobs_paused: false, job_limits: { concurrency: 0 } }), "");
  assert.equal(runBlocked(by("triage"), rows, { jobs_paused: true, job_limits: { concurrency: 0 } }), "All jobs are paused: Resume all first");
  assert.equal(runBlocked(by("triage"), rows, { job_limits: { concurrency: 1 } }), "No free slot: 1 of 1 running (the Runs at once limit)");
  assert.equal(runBlocked(by("triage"), rows, { job_limits: { concurrency: 2 } }), "");
  assert.equal(runBlocked(by("broken"), rows, { jobs_paused: true }), "This job's note does not parse: fix it first (Edit…)", "the note's error first");
  assert.equal(runBlocked(by("digest"), rows, {}), "", "a job paused by itself may be run by the user");
});

test("job limits: all ten, their texts, preset values and the typed value's rules", () => {
  assert.deepEqual(LIMIT_ROWS.map((r) => r.key), ["max_cost", "timeout", "max_turns", "day", "week", "month", "concurrency", "loop_calls", "stall", "fail_pause"]);
  assert.deepEqual(LIMIT_ROWS.map((r) => r.label), ["Cost per run", "Time per run", "Turns per run", "Spend per day", "Spend per week", "Spend per month", "Runs at once", "Looping after (same call)", "Stalled after (silence)", "Pause after failures"]);
  const row = (k: string) => LIMIT_ROWS.find((r) => r.key === k)!;
  // the value now: the setting's, a safety stop's default while it is not set
  assert.deepEqual(LIMIT_ROWS.map((r) => limitText(r, limitValue(r, LIMITS))), ["off", "10m", "off", "$1.00", "off", "off", "1", "5 calls", "10m", "5 in a row"]);
  assert.deepEqual(LIMIT_ROWS.map((r) => limitValue(r, undefined)), [0, 0, 0, 0, 0, 0, 0, 5, 600, 3]);
  // the preset values, as the Mac's button steps through them
  assert.deepEqual(row("max_cost").steps.map((v) => limitText(row("max_cost"), v)), ["off", "$0.10", "$0.50", "$1.00", "$5.00"]);
  assert.deepEqual(row("timeout").steps.map((v) => limitText(row("timeout"), v)), ["off", "5m", "10m", "20m", "1h"]);
  assert.deepEqual(row("max_turns").steps.map((v) => limitText(row("max_turns"), v)), ["off", "20 turns", "40 turns", "100 turns"]);
  assert.deepEqual(row("concurrency").steps, [0, 1, 2, 4]);
  assert.deepEqual(row("loop_calls").steps.map((v) => limitText(row("loop_calls"), v)), ["5 calls", "10 calls", "20 calls"]);
  assert.deepEqual(row("stall").steps.map((v) => limitText(row("stall"), v)), ["10m", "20m", "1h"]);
  assert.deepEqual(row("fail_pause").steps.map((v) => limitText(row("fail_pause"), v)), ["3 in a row", "5 in a row", "10 in a row"]);
  assert.deepEqual([limitText(row("timeout"), 45), limitText(row("timeout"), 5400), limitText(row("stall"), 90)], ["45s", "1.5h", "1.5m"]);
  // a typed value: dollars, minutes (sent as seconds) or a count; 0 turns a limit off, never a safety stop
  assert.deepEqual(limitParse(row("max_cost"), " $2.50 "), { ok: true, value: 2.5 });
  assert.deepEqual(limitParse(row("day"), "0"), { ok: true, value: 0 });
  assert.deepEqual(limitParse(row("timeout"), "45"), { ok: true, value: 2700 });
  assert.deepEqual(limitParse(row("timeout"), "0.5"), { ok: true, value: 30 });
  assert.deepEqual(limitParse(row("max_turns"), "60"), { ok: true, value: 60 });
  assert.deepEqual(limitParse(row("max_turns"), "1.5"), { ok: false, error: "Enter a whole number" });
  assert.deepEqual(limitParse(row("max_cost"), "lots"), { ok: false, error: "Enter an amount in USD, such as 2.50" });
  assert.deepEqual(limitParse(row("timeout"), "-5"), { ok: false, error: "Enter a number of minutes, such as 20" });
  assert.deepEqual(limitParse(row("concurrency"), ""), { ok: false, error: "Enter a whole number" });
  assert.deepEqual(limitParse(row("stall"), "0"), { ok: false, error: "A safety stop cannot be turned off: at least 1s" });
  assert.deepEqual(limitParse(row("loop_calls"), "1"), { ok: false, error: "A safety stop cannot be turned off: at least 2 calls" });
  assert.deepEqual(limitParse(row("fail_pause"), "0"), { ok: false, error: "A safety stop cannot be turned off: at least 1 in a row" });
  assert.deepEqual(limitParse(row("loop_calls"), "2"), { ok: true, value: 2 });
  assert.deepEqual(limitParse(row("month"), "99999999999"), { ok: false, error: "That is too large" });
  assert.deepEqual([limitEntryHint(row("max_cost")), limitEntryHint(row("timeout")), limitEntryHint(row("max_turns")), limitEntryHint(row("stall")), limitEntryHint(row("loop_calls"))], ["USD, 0 = off", "minutes, 0 = off", "a whole number, 0 = off", "minutes", "a whole number"]);
  assert.deepEqual([limitEntryText(row("timeout"), 600), limitEntryText(row("max_cost"), 0.5), limitEntryText(row("max_cost"), 0), limitEntryText(row("max_turns"), 40)], ["10", "0.50", "0", "40"]);
});

const RUNS = {
  job: "triage",
  runs: [
    { run: "20261116-0730", summary_path: "/d/runs/20261116-0730/summary.md", meta: { v: 1, job: "triage", status: "needs_you", scheduled_at: NOW, started: NOW + 2, ended: NOW + 2 + 185, exit: 0, cost: 0.1234, turns: 7, tokens: 42_000, no_summary: false, delivered: true, read: false, headline: "2 PRs wait", needs_you: ["Review PR 12", "Review PR 14"], blocked: [{ tool: "bash", command: "rm -rf x", cwd: "/x", sha256: "a" }] } },
    { run: "20261115-0730", summary_path: "/d/runs/20261115-0730/summary.md", meta: { status: "failed", scheduled_at: NOW - 86400, started: NOW - 86400, ended: NOW - 86400 + 42, exit: 1, cost: 0, turns: 1, tokens: 0, read: true, headline: "pi exited 1", needs_you: [], blocked: [] } },
  ],
};

test("job runs: job_runs' answer as rows, with each run's time, length and cost", () => {
  const runs = jobRuns(RUNS);
  assert.deepEqual(runs.map((r) => [r.run, r.status, r.turns, r.read, r.blocked, r.needs_you.length]), [["20261116-0730", "needs_you", 7, false, 1, 2], ["20261115-0730", "failed", 1, true, 0, 0]]);
  assert.deepEqual(runs.map(runDuration), ["3m 05s", "42s"]);
  assert.equal(runDuration({ ...runs[0], started: 0 }), "");
  assert.equal(runDuration({ ...runs[0], ended: runs[0].started + 3 * 3600 + 240 }), "3h 04m");
  const d = new Date(2026, 10, 16, 7, 30);
  assert.equal(runWhen(Math.floor(d.getTime() / 1000)), "2026-11-16 07:30");
  assert.equal(runWhen(0), "");
  assert.deepEqual(jobRuns({ runs: [{ run: "x" }, null] }).map((r) => [r.run, r.status, r.read]), [["x", "unknown", true]]);
  assert.deepEqual(jobRuns(undefined), []);
});

test("diff: unified hunks as side-by-side rows with each file's line numbers; Open lands on the first change", () => {
  const diff = "@@ -10,4 +10,5 @@ fn main()\n keep\n-old one\n-old two\n+new one\n keep2\n+added\n@@ -40 +41,2 @@\n-gone\n+a\n+b\n\\ No newline at end of file\n";
  const rows = splitDiffRows(diff);
  assert.deepEqual(rows, [
    { hunk: "@@ -10,4 +10,5 @@ fn main()" },
    { left: { n: 10, text: "keep", del: false }, right: { n: 10, text: "keep", add: false } },
    { left: { n: 11, text: "old one", del: true }, right: { n: 11, text: "new one", add: true } },
    { left: { n: 12, text: "old two", del: true }, right: null },
    { left: { n: 13, text: "keep2", del: false }, right: { n: 12, text: "keep2", add: false } },
    { left: null, right: { n: 13, text: "added", add: true } },
    { hunk: "@@ -40 +41,2 @@" },
    { left: { n: 40, text: "gone", del: true }, right: { n: 41, text: "a", add: true } },
    { left: null, right: { n: 42, text: "b", add: true } },
    { hunk: "\\ No newline at end of file" },
  ]);
  assert.deepEqual(splitDiffRows("@@ -1 +1 @@\n+a\n-b\n"), [{ hunk: "@@ -1 +1 @@" }, { left: null, right: { n: 1, text: "a", add: true } }, { left: { n: 1, text: "b", del: true }, right: null }], "a removal after an addition is a new change");
  assert.deepEqual(splitDiffRows(""), []);
  // one gutter width for the whole diff: the widest line number's digits (at least 3), so the
  // column between the two files stays straight from line 999 to 1000
  assert.equal(splitGutterDigits(rows), 3);
  const long = splitDiffRows("@@ -998,3 +998,4 @@\n a\n b\n c\n+d\n");
  assert.deepEqual(long.filter((r) => "right" in r).map((r: any) => [r.left?.n ?? null, r.right?.n ?? null]), [[998, 998], [999, 999], [1000, 1000], [null, 1001]]);
  assert.equal(splitGutterDigits(long), 4);
  assert.equal(splitGutterDigits(splitDiffRows("@@ -99990,2 +123456,2 @@\n a\n b\n")), 6);
  assert.equal(splitGutterDigits([]), 3);
  assert.equal(firstHunkLine(diff), 10);
  assert.equal(firstHunkLine("@@ -0,0 +1,3 @@\n+a\n"), 1);
  assert.equal(firstHunkLine("@@ -3,2 +0,0 @@\n-a\n"), 1, "never line 0");
  assert.equal(firstHunkLine("Binary files differ"), 0);
  const mem = new Map<string, string>();
  const store = { get: (k: string) => mem.get(k) ?? null, set: (k: string, v: string) => void mem.set(k, v) };
  assert.equal(loadDiffMode(store), "unified");
  assert.equal(saveDiffMode("split", store), "split");
  assert.equal(mem.get(DIFF_MODE_KEY), "split");
  assert.equal(loadDiffMode(store), "split");
  mem.set(DIFF_MODE_KEY, "sideways");
  assert.equal(loadDiffMode(store), "unified");
});

// ---- the components, drawn ----

const EXPORTS = `
  export { JobsPanel } from "./Jobs.tsx";
  export { JobSheet } from "./JobSheet.tsx";
  export { SettingsPage } from "./Settings.tsx";
  export { ChangesView } from "./Changes.tsx";
`;
const jobsSections = (o: { paused?: boolean; limits?: Record<string, number>; machineJobs?: any[]; remote?: boolean } = {}) => ({
  jobs: { jobs: JOBS, jobs_unread: 2, jobs_notified: 0, machine_jobs: o.machineJobs ?? [] },
  settings: { settings: { jobs_paused: !!o.paused, remote_machines: !!o.remote, job_limits: o.limits ?? LIMITS } },
  machines: { machines: o.remote ? [{ no: 2, name: "studio", status: "online" }] : [] },
  web: { here: { name: "mini", label: "this Mac" } },
});
const groupNames = (root: FakeElement) => root.all("jobs-group").map((g) => [text(g.one("jobs-group-name")), text(g.one("jobs-group-count"))]);
const rowOf = (root: FakeElement, name: string) => root.all("job-row").find((r) => text(r.one("title")) === name)!;

test("JobsPanel: owner groups with counts and an unread dot, folding, New job for a group, and the open row", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app, commands } = makeApp({ sections: jobsSections({ limits: { ...LIMITS, concurrency: 0 } }), onRun: (c) => (c.type === "job_draft" ? { ok: true, data: { form: {} } } : { ok: true }) });
    const draw = () => bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.JobsPanel, {})), root as unknown as Element);
    draw();
    await flush();
    assert.equal(text(root.one("jobs-unread")), "2 unread");
    assert.deepEqual(groupNames(root), [["app", "2"], ["Zeta", "1"], ["Atlas", "1"], ["Chats", "1"], ["Other", "1"]]);
    const groups = root.all("jobs-owner");
    assert.deepEqual(groups.map((g) => g.all("job-row").map((r) => text(r.one("title")))), [["Triage PRs", "Lint"], ["Zeta sweep"], ["Digest"], ["Chatty"], ["Broken"]]);
    assert.deepEqual(groups.map((g) => !!g.one("jobs-unread-dot")), [true, false, false, false, false], "a dot on the group with an unread run");
    assert.equal(text(rowOf(root, "Triage PRs").one("badge")), "2");
    assert.equal(root.one("jobs-paused"), null);
    // each row says what it is up to, in the Mac's words
    assert.deepEqual(["Lint", "Digest", "Broken", "Chatty"].map((n) => text(rowOf(root, n).one("job-sub"))), ["Running…", "Paused: 3 failures in a row", "Error: schedule: missing", "disabled · no runs yet"]);
    assert.ok(rowOf(root, "Lint").one("job-sub")!.hasClass("tone-running") && rowOf(root, "Broken").one("job-sub")!.hasClass("tone-error"));
    assert.ok(rowOf(root, "Lint").button("Stop") && !rowOf(root, "Lint").button("Run now"), "a running job has Stop");

    // fold a group: its jobs go, its row stays with its count
    const app0 = root.all("jobs-group")[0];
    assert.equal(app0.getAttribute("aria-expanded"), "true");
    app0.click();
    await flush();
    assert.equal(root.all("jobs-group")[0].getAttribute("aria-expanded"), "false");
    assert.deepEqual(root.all("jobs-owner")[0].all("job-row").length, 0);
    assert.deepEqual(groupNames(root)[0], ["app", "2"]);
    root.all("jobs-group")[0].click();
    await flush();
    assert.equal(root.all("jobs-owner")[0].all("job-row").length, 2);

    // "+" on a group: New job with that owner preselected (the page cannot name Zeta's folder: no "+")
    const plus = (i: number) => root.all("jobs-group-row")[i].find((el) => el.hasClass("icon-btn"));
    assert.equal(plus(0)!.getAttribute("aria-label"), "New job for app");
    assert.equal(plus(1), null);
    plus(0)!.click();
    plus(2)!.click();
    plus(4)!.click();
    await flush();
    assert.deepEqual(commands.map((c) => [c.type, c.op, c.job, c.for_project]), [["job_draft", "open", "", "/Users/me/code/app"], ["job_draft", "open", "", "atlas"], ["job_draft", "open", "", "none"]]);
    assert.deepEqual([app.overlay.job?.for_project, app.overlay.job?.tab], ["none", "form"]);

    // a click on a job's name opens it: warnings, everything it needs you for, its recent runs
    commands.length = 0;
    let row = rowOf(root, "Triage PRs");
    assert.equal(text(row.all("job-sub")[1]), "Needs you: Review PR 12");
    row.one("job-name")!.click();
    await flush();
    row = rowOf(root, "Triage PRs");
    assert.ok(row.hasClass("open"));
    assert.equal(row.one("job-name")!.getAttribute("aria-expanded"), "true");
    const lines = row.all("job-detail-line").map(text);
    assert.deepEqual(lines, ["30 7 * * 1-5 · /Users/me/code/app", "⚠ runs more often than every 30 minutes (cost)", "• Review PR 12", "• Review PR 14", "2026-11-16 07:30 🙋 needs_you 42s $0.10 — 2 PRs wait", "2026-11-15 07:30 ✅ ok 30s — quiet"]);
    assert.deepEqual(row.all("job-detail-head").map(text), ["Needs you", "Recent runs"]);
    row.button("Run history")!.click();
    await flush();
    assert.deepEqual(commands.map((c) => [c.type, c.op, c.job]), [["job_draft", "open", "triage"]]);
    assert.deepEqual([app.overlay.job?.job, app.overlay.job?.tab], ["triage", "history"]);
    row.button("Mark read")!.click();
    await flush();
    assert.deepEqual(commands[1], { type: "job_mark_read", job: "triage" });
    rowOf(root, "Triage PRs").one("job-name")!.click();
    await flush();
    assert.equal(rowOf(root, "Triage PRs").one("job-detail"), null);
  });
});

test("JobsPanel: Run now is off, and says why, while jobs are paused, a note does not parse, or no slot is free", async () => {
  const bundle = await loadBundle(EXPORTS);
  const run = (root: FakeElement, name: string) => rowOf(root, name).one("job-run")!;
  // the Runs at once limit is reached (1, and Lint runs)
  await withDom(bundle, async ({ root }) => {
    const { app, store, commands } = makeApp({ sections: jobsSections() });
    const draw = () => bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.JobsPanel, {})), root as unknown as Element);
    draw();
    await flush();
    const why = "No free slot: 1 of 1 running (the Runs at once limit)";
    assert.deepEqual([run(root, "Triage PRs").disabled, run(root, "Triage PRs").getAttribute("title"), run(root, "Triage PRs").getAttribute("aria-disabled")], [true, why, "true"]);
    assert.equal(text(rowOf(root, "Zeta sweep").one("job-blocked")), why, "said on the row too: a touch screen has no hover");
    run(root, "Triage PRs").click();
    await flush();
    assert.deepEqual(commands, [], "a disabled Run now sends nothing");
    assert.deepEqual([run(root, "Broken").disabled, run(root, "Broken").getAttribute("title")], [true, "This job's note does not parse: fix it first (Edit…)"]);
    assert.equal(rowOf(root, "Broken").one("job-blocked"), null, "its error is the row's line already");

    // the limit raised: Run now is back and runs
    store.applyDelta({ version: 2, sections: { settings: { settings: { jobs_paused: false, job_limits: { ...LIMITS, concurrency: 2 } } } } });
    draw();
    await flush();
    assert.deepEqual([run(root, "Triage PRs").disabled, run(root, "Triage PRs").getAttribute("title")], [false, "Run it now"]);
    assert.equal(rowOf(root, "Zeta sweep").one("job-blocked"), null);
    run(root, "Triage PRs").click();
    await flush();
    assert.deepEqual(commands, [{ type: "job_run_now", job: "triage" }]);
    assert.equal(run(root, "Digest").disabled, false, "a job paused by itself can still be run by hand");

    // all jobs paused: the banner, Resume all, every Run now off
    commands.length = 0;
    store.applyDelta({ version: 3, sections: { settings: { settings: { jobs_paused: true, job_limits: { ...LIMITS, concurrency: 2 } } } } });
    draw();
    await flush();
    assert.equal(text(root.one("jobs-paused-text")), "All jobs paused");
    assert.deepEqual([run(root, "Zeta sweep").disabled, run(root, "Zeta sweep").getAttribute("title")], [true, "All jobs are paused: Resume all first"]);
    assert.ok(root.find((el) => el.getAttribute("aria-label") === "Resume all jobs"), "the header's button is Resume all while paused");
    assert.equal(root.find((el) => el.getAttribute("aria-label") === "Pause all jobs (running ones finish)"), null);
    root.one("jobs-paused")!.button("Resume all")!.click();
    await flush();
    assert.deepEqual(commands, [{ type: "jobs_resume" }]);
  });
});

test("JobsPanel: other machines' jobs under their machine, grouped the same way and read-only", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const machineJobs = [job({ id: "r1", name: "Remote build", machine: 2, owner: "project", owner_name: "api", needs_you: ["Approve deploy"] }), job({ id: "r2", name: "Remote digest", machine: 2, owner: "atlas", owner_name: "Atlas" })];
    const { app } = makeApp({ sections: jobsSections({ machineJobs, remote: true, limits: { ...LIMITS, concurrency: 0 } }) });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.JobsPanel, {})), root as unknown as Element);
    await flush();
    const machines = root.findAll((el) => el.hasClass("jobs-group") && el.hasClass("machine"));
    assert.deepEqual(machines.map((m) => [text(m.one("jobs-group-name")), text(m.one("jobs-group-note")), text(m.one("jobs-group-count"))]), [["On mini", "this Mac", "6"], ["On studio", "", "2"]]);
    const there = root.one("jobs-machine")!;
    assert.deepEqual(there.all("jobs-owner").map((g) => [text(g.one("jobs-group-name")), g.all("job-row").map((r) => text(r.one("title")))]), [["api", ["Remote build"]], ["Atlas", ["Remote digest"]]]);
    const remote = there.all("job-row")[0];
    assert.equal(text(remote.one("job-sub")), "Needs you: Approve deploy");
    assert.equal(remote.find((el) => el.localName === "button"), null, "no Run now, no menu, no name to open: its own machine drives it");
    assert.equal(there.find((el) => el.hasClass("icon-btn")), null);
  });
});

test("Job limits: every limit's value, its preset chips and a typed value, with refusals said in place", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    let refuse = "";
    const { app, store, commands, toasts } = makeApp({ sections: jobsSections(), onRun: () => (refuse ? { ok: false, error: refuse } : { ok: true }) });
    const draw = () => bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.JobsPanel, {})), root as unknown as Element);
    draw();
    await flush();
    assert.equal(root.one("job-limits"), null, "folded until asked for");
    const toggle = () => root.find((el) => el.getAttribute("aria-label") === "Limits and safety stops" && el.localName === "button")!;
    toggle().click();
    await flush();
    assert.equal(toggle().getAttribute("aria-pressed"), "true");
    const rows = () => root.all("job-limit");
    assert.equal(text(root.one("job-limits-note")), "Limits (off unless set) and safety stops");
    assert.deepEqual(rows().map((r) => [text(r.one("job-limit-label")), text(r.one("job-limit-value"))]), [
      ["Cost per run", "off"], ["Time per run", "10m"], ["Turns per run", "off"], ["Spend per day", "$1.00"], ["Spend per week", "off"], ["Spend per month", "off"],
      ["Runs at once", "1"], ["Looping after (same call)", "5 calls"], ["Stalled after (silence)", "10m"], ["Pause after failures", "5 in a row"],
    ]);
    assert.equal(root.one("job-limit-edit"), null);

    // a row's value opens its preset chips (the current one checked) and a field for any other
    rows()[1].one("job-limit-value")!.click();
    await flush();
    let edit = rows()[1].one("job-limit-edit")!;
    const chips = () => rows()[1].one("job-limit-edit")!.findAll((el) => el.getAttribute("role") === "radio");
    assert.deepEqual(chips().map((c) => [text(c), c.getAttribute("aria-checked")]), [["off", "false"], ["5m", "false"], ["10m", "true"], ["20m", "false"], ["1h", "false"]]);
    assert.equal(text(edit.one("job-limit-unit")), "minutes, 0 = off");
    assert.equal(edit.one("job-limit-field")!.getAttribute("placeholder"), "10");
    assert.equal(edit.button("Set")!.disabled, true, "nothing typed yet");
    chips()[3].click();
    await flush();
    assert.deepEqual(commands, [{ type: "set_job_limits", timeout: 1200 }]);
    store.applyDelta({ version: 2, sections: { settings: { settings: { job_limits: { ...LIMITS, timeout: 1200 } } } } });
    draw();
    await flush();
    assert.equal(text(rows()[1].one("job-limit-value")), "20m");
    assert.deepEqual(chips().map((c) => c.getAttribute("aria-checked")), ["false", "false", "false", "true", "false"]);

    // a typed value: minutes for a time, sent as seconds
    commands.length = 0;
    const field = () => rows()[1].one("job-limit-field")!;
    const submit = () => rows()[1].find((el) => el.localName === "form")!.dispatchEvent(new FakeEvent("submit"));
    field().typeIn("45");
    await flush();
    submit();
    await flush();
    assert.deepEqual(commands, [{ type: "set_job_limits", timeout: 2700 }]);
    assert.equal(field().value, "", "taken: the field is cleared");
    // not a number: said under the field, nothing sent
    commands.length = 0;
    field().typeIn("soon");
    await flush();
    submit();
    await flush();
    assert.deepEqual(commands, []);
    edit = rows()[1].one("job-limit-edit")!;
    assert.deepEqual([text(edit.one("job-limit-err")), edit.one("job-limit-err")!.getAttribute("role")], ["Enter a number of minutes, such as 20", "alert"]);
    field().typeIn("3");
    await flush();
    assert.equal(rows()[1].one("job-limit-err"), null, "typing again clears it");
    // the core's refusal: its words under the field, the typed value kept, no toast beside it
    refuse = "amounts must be 0 (off) or more";
    submit();
    await flush();
    assert.equal(text(rows()[1].one("job-limit-err")), "amounts must be 0 (off) or more");
    assert.equal(field().value, "3");
    assert.deepEqual(toasts, []);
    refuse = "";

    // an amount in dollars; a safety stop has no off, and says so before sending
    commands.length = 0;
    rows()[0].one("job-limit-value")!.click();
    await flush();
    assert.equal(rows()[1].one("job-limit-edit"), null, "one row open at a time");
    rows()[0].one("job-limit-field")!.typeIn("2.5");
    await flush();
    rows()[0].find((el) => el.localName === "form")!.dispatchEvent(new FakeEvent("submit"));
    await flush();
    assert.deepEqual(commands, [{ type: "set_job_limits", max_cost: 2.5 }]);
    commands.length = 0;
    rows()[8].one("job-limit-value")!.click();
    await flush();
    assert.equal(rows()[8].one("job-limit-value")!.getAttribute("title"), "A safety stop: it cannot be turned off");
    assert.deepEqual(rows()[8].findAll((el) => el.getAttribute("role") === "radio").map(text), ["10m", "20m", "1h"], "no off among a safety stop's values");
    rows()[8].one("job-limit-field")!.typeIn("0");
    await flush();
    rows()[8].find((el) => el.localName === "form")!.dispatchEvent(new FakeEvent("submit"));
    await flush();
    assert.deepEqual(commands, []);
    assert.equal(text(rows()[8].one("job-limit-err")), "A safety stop cannot be turned off: at least 1s");
    rows()[8].findAll((el) => el.getAttribute("role") === "radio")[2].click();
    await flush();
    assert.deepEqual(commands, [{ type: "set_job_limits", stall: 3600 }]);
    toggle().click();
    await flush();
    assert.equal(root.one("job-limits"), null);
  });
});

test("jobs: the sessions a job's last run opened, found again by conversation id; an open session's from job X", () => {
  const [row] = jobRows([job({ id: "sweep", name: "CVE sweep", opened: [{ pi_session_id: "conv-a", cwd: "/w/a", session: 7 }, { pi_session_id: "", cwd: "/w/b", session: 9 }, { pi_session_id: "conv-c", cwd: "/w/c", session: 0 }, null] })]);
  assert.deepEqual(row.opened, [{ pi_session_id: "conv-a", cwd: "/w/a", session: 7 }, { pi_session_id: "", cwd: "/w/b", session: 9 }, { pi_session_id: "conv-c", cwd: "/w/c", session: 0 }]);
  assert.deepEqual(jobRows([job({})])[0].opened, [], "an older core: none");
  const open = [{ id: 70, pi_session_id: "conv-a" }, { id: 9, pi_session_id: "", origin_job: "sweep" }, { id: 11, machine: 2, pi_session_id: "conv-c" }];
  assert.equal(openedSession(row.opened[0], open, "sweep")?.id, 70, "by its conversation id (its id changed: a restart)");
  assert.equal(openedSession(row.opened[1], open, "sweep")?.id, 9, "no conversation id yet: by its id");
  assert.equal(openedSession(row.opened[2], open, "sweep"), undefined, "another machine's is not it: closed");
  // its conversation id changed after the run (/new): by its id while this job opened it
  const renewed = [{ id: 7, pi_session_id: "conv-new", origin_job: "sweep" }];
  assert.equal(openedSession(row.opened[0], renewed, "sweep")?.id, 7, "after /new: still open");
  assert.equal(openedSession(row.opened[0], [{ id: 7, pi_session_id: "conv-x", origin_job: "other" }], "sweep"), undefined, "the id now another job's session: closed");
  assert.equal(openedSession(row.opened[0], [{ id: 7, pi_session_id: "conv-x" }], "sweep"), undefined, "the id now a session no job opened: closed");
  // paths as the window shows them (path_tilde): the home folder from a project's ~/… label
  const projects = [{ cwd: "/Users/me/code/app", label: "~/code/app" }, { cwd: "/srv/x", label: "x" }];
  assert.equal(tildePath("/Users/me/code/cve/web", projects), "~/code/cve/web");
  assert.equal(tildePath("/Users/me", projects), "~");
  assert.equal(tildePath("/Users/meow/web", projects), "/Users/meow/web");
  assert.equal(tildePath("/Users/me/web", []), "/Users/me/web", "no ~/… project: as it is");
  // the sidebar's rows, parsed once per list
  const raw = [job({ id: "sweep" })];
  assert.equal(cachedJobRows(raw), cachedJobRows(raw));
  assert.deepEqual(cachedJobRows(raw), jobRows(raw));
  const jobs = jobRows([job({ id: "sweep", name: "CVE\nsweep" })]);
  assert.equal(originLabel({ origin_job: "sweep" }, jobs), "from job CVE sweep");
  assert.equal(originLabel({ origin_job: "gone1" }, jobs), "from job gone1", "a job that is gone: its id");
  assert.equal(originLabel({ origin_job: "" }, jobs), "");
  assert.equal(originLabel({ origin_job: "sweep", machine: 2 }, jobs), "", "another machine's session: never this Mac's job");
});

test("JobsPanel: an open row lists the sessions its last run opened; an open one shows its session, a closed one says so", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const sections = jobsSections();
    sections.jobs.jobs = [job({ id: "sweep", name: "CVE sweep", last_run: "r1", last_status: "ok", last_headline: "opened 2 sessions", opened: [{ pi_session_id: "conv-a", cwd: "/Users/me/code/svc-a", session: 7 }, { pi_session_id: "conv-b", cwd: "/w/svc-b", session: 8 }] })];
    const projects = { projects: [{ id: 1, cwd: "/Users/me/code/app", label: "~/code/app" }] };
    const { app, commands } = makeApp({ sections: { ...sections, projects, sessions: { open_sessions: [{ id: 7, machine: 0, agent: "pi", pi_session_id: "conv-a", project_id: 1, cwd: "/Users/me/code/svc-a", active_tab: 0, title: "Fix CVEs", origin_job: "sweep", origin_run: "r1" }], current_session: 0, home: 0 } } });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.JobsPanel, {})), root as unknown as Element);
    await flush();
    rowOf(root, "CVE sweep").one("job-name")!.click();
    await flush();
    const row = rowOf(root, "CVE sweep");
    assert.deepEqual(row.all("job-detail-head").map(text), ["Opened 2 sessions"]);
    assert.deepEqual(row.all("job-opened").map((el) => [el.localName, text(el)]), [["button", "• ~/code/svc-a · Fix CVEs"], ["div", "• /w/svc-b (closed)"]]);
    commands.length = 0;
    row.all("job-opened")[0].click();
    await flush();
    assert.deepEqual(commands.map((c) => [c.type, c.session]), [["focus_session", 7]]);
    assert.deepEqual([app.route.screen, app.route.session], ["session", 7]);
  });
});

test("OpenRow: a session a job run opened says from job X (the job's name), as the window's sidebar", async () => {
  const bundle = await loadBundle(`export { OpenRow } from "./Sidebar.tsx";`);
  await withDom(bundle, async ({ root }) => {
    const sections = jobsSections();
    sections.jobs.jobs = [job({ id: "sweep", name: "CVE sweep" })];
    const s = { id: 7, machine: 0, agent: "pi", pi_session_id: "conv-a", project_id: 1, cwd: "/w/svc-a", active_tab: 0, title: "Fix CVEs", origin_job: "sweep", origin_run: "20261210-0800" };
    const plain = { ...s, id: 8, pi_session_id: "conv-b", origin_job: undefined, origin_run: undefined };
    const { app } = makeApp({ sections: { ...sections, sessions: { open_sessions: [s, plain], current_session: 0, home: 0 } } });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h("div", {}, bundle.h(bundle.OpenRow, { s }), bundle.h(bundle.OpenRow, { s: plain }))), root as unknown as Element);
    await flush();
    const rows = root.all("open-row");
    assert.equal(text(rows[0].one("origin")), "from job CVE sweep");
    assert.equal(rows[0].one("origin")!.getAttribute("title"), "from job CVE sweep (run 20261210-0800)");
    assert.equal(rows[1].one("origin"), null);
  });
});

// job_draft open's answer for an existing job (src/core/web_jobs.odin)
const FORM = { name: "Triage PRs", for_project: "~/code/app", folder: "~/code/app", preset: "weekdays", every_n: "2", at: "07:30", custom: "", prompt: "Look at the PRs.", access: "read", notify: "always", model: "", hours: "", max_cost: "", timeout: "", max_turns: "", enabled: "true", touches: "", worktree: "", check: "" };
const opened = (form: Record<string, any> = FORM) => ({
  path: "/Users/me/Notes/jobs/triage.md", shown: "~/Notes/jobs/triage.md", text: "---\nid: triage\n---\n# Triage PRs\n", based_on: "h1", id: "new1", date: "2026-11-16", note: false, err: "",
  form, owners: [{ label: "app", value: "~/code/app", folder: "~/code/app" }, { label: "None", value: "none", folder: "~" }], models: [], atlas_model: "", default_model: "",
});
const fieldOf = (root: FakeElement, label: string) => root.all("job-field").find((f) => text(f.one("job-label")) === label) ?? null;

// The sheet asks the core for its note a moment after each change (its effects, then its 80 ms
// pause): long enough for that to come back and be drawn.
const SETTLE = 300;

// The sheet as the page mounts it: there while the overlay names a job, gone once it closes.
function mountSheet(bundle: any, root: FakeElement, app: any) {
  const draw = () => bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, app.overlay.job ? bundle.h(bundle.JobSheet, {}) : null), root as unknown as Element);
  app.setOverlay = (o: object) => {
    Object.assign(app.overlay, o);
    draw();
  };
  draw();
}

test("JobSheet Advanced: enabled, folder, touches, worktree and script are shown, explained and written through job_draft", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const writes: any[] = [];
    const { app, commands } = makeApp({
      onRun: (c) => {
        if (c.type === "job_draft" && c.op === "write") {
          writes.push(c);
          const bad = c.worktree === "true" ? "worktree: true is not supported yet (a later Deckhand step)" : "";
          return { ok: true, data: { text: `note(${c.enabled},${c.touches},${c.worktree},${c.check})`, err: bad, next: "Next run: Mon 2026-11-16 07:30", next_ok: true, warnings: c.check ? ["runs more often than every 30 minutes (cost)"] : [] } };
        }
        return { ok: true, data: { path: "/Users/me/Notes/jobs/triage.md" } };
      },
    });
    app.overlay.job = { job: "triage", for_project: "", data: opened() };
    mountSheet(bundle, root, app);
    await wait(SETTLE);

    // folded at first (nothing advanced is set); its label names what is inside
    const adv = () => root.one("job-advanced")!;
    assert.equal(text(adv()), "Advanced: enabled, folder, touches, worktree, script, hours, limits");
    assert.equal(adv().getAttribute("aria-expanded"), "false");
    assert.equal(fieldOf(root, "Touches"), null);
    adv().click();
    await flush();
    assert.deepEqual(["Enabled", "Folder", "Touches", "Worktree", "Script", "Hours", "Max cost", "Timeout", "Max turns"].map((l) => !!fieldOf(root, l)), [true, true, true, true, true, true, true, true, true]);

    // Enabled: On / Off, with what Off means
    const radios = (label: string) => fieldOf(root, label)!.findAll((el) => el.getAttribute("role") === "radio");
    assert.deepEqual(radios("Enabled").map((c) => [text(c), c.getAttribute("aria-checked")]), [["On", "true"], ["Off", "false"]]);
    assert.match(text(fieldOf(root, "Enabled")!.one("job-hint")), /^Off: it does not run on its schedule\. Run now still runs it for you\.$/);
    // Folder and Touches: text fields with what they take
    const input = (label: string) => fieldOf(root, label)!.find((el) => el.localName === "input" || el.localName === "textarea")!;
    assert.equal(input("Folder").value, "~/code/app");
    assert.match(text(fieldOf(root, "Folder")!.one("job-hint")), /Where the job runs/);
    assert.match(text(fieldOf(root, "Touches")!.one("job-hint")), /comma-separated/);
    // Worktree: On cannot be chosen (the core refuses it), and the note says why
    assert.deepEqual(radios("Worktree").map((c) => [text(c), c.getAttribute("aria-checked"), c.disabled]), [["Not set", "true", false], ["Off", "false", false], ["On", "false", true]]);
    assert.equal(radios("Worktree")[2].getAttribute("title"), "Not supported yet: a job whose note says worktree: true does not run");
    assert.match(text(fieldOf(root, "Worktree")!.one("job-hint")), /not supported yet, so On cannot be chosen/);
    // Script: saved in the note's ## Script section, and what it does
    assert.match(text(fieldOf(root, "Script")!.one("job-hint")), /Saved in the note's ## Script section\. Deckhand runs it before pi/);
    assert.equal(root.one("job-warnings"), null);

    // each change goes to the core's own form → note (job_draft write) with the Advanced fields
    writes.length = 0;
    radios("Enabled")[1].click();
    await flush();
    input("Folder").typeIn("~/code/app/web");
    input("Touches").typeIn("src/, docs/a.md");
    radios("Worktree")[1].click();
    await flush();
    input("Script").typeIn("git status --porcelain | grep .");
    await wait(SETTLE);
    const last = writes[writes.length - 1];
    assert.deepEqual([last.type, last.op, last.enabled, last.folder, last.touches, last.worktree, last.check, last.base, last.path], ["job_draft", "write", "false", "~/code/app/web", "src/, docs/a.md", "false", "git status --porcelain | grep .", opened().text, opened().path]);
    assert.deepEqual(radios("Enabled").map((c) => c.getAttribute("aria-checked")), ["false", "true"]);
    assert.deepEqual(radios("Worktree").map((c) => c.getAttribute("aria-checked")), ["false", "true", "false"]);
    // the parser's warnings about the note come back and show under the form
    assert.deepEqual(root.one("job-warnings")!.all("job-hint").map(text), ["⚠ runs more often than every 30 minutes (cost)"]);
    // the preview is the core's note
    root.button("Preview note")!.click();
    await flush();
    assert.equal(text(root.one("job-preview")), "note(false,src/, docs/a.md,false,git status --porcelain | grep .)");

    // Save: the note as the core wrote it, with the Advanced fields in the last write
    commands.length = 0;
    root.button("Save")!.click();
    await flush();
    assert.deepEqual(commands.map((c) => [c.type, c.op ?? "", c.check ?? ""]), [["job_draft", "write", "git status --porcelain | grep ."], ["job_save", "", ""]]);
    assert.deepEqual([commands[1].path, commands[1].text, commands[1].based_on], [opened().path, "note(false,src/, docs/a.md,false,git status --porcelain | grep .)", "h1"]);
    assert.equal(app.overlay.job, null, "saved: the sheet closes");
    assert.equal(root.one("job-sheet"), null);
  });
});

test("JobSheet Advanced: the script's timeout and env names and the handoff (its prompt, max sessions, model) are shown, hinted and written through job_draft; the core's refusal shows", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const writes: any[] = [];
    const { app } = makeApp({
      onRun: (c) => {
        if (c.type === "job_draft" && c.op === "write") {
          writes.push(c);
          const bad = c.max_sessions === "21" ? "max_sessions: a number from 1 to 20" : c.prompt && c.handoff ? "## Handoff with a ## Prompt needs access: full (a read-only run cannot write handoff.json)" : "";
          return { ok: true, data: { text: "t", err: bad, next: "", next_ok: true, warnings: [] } };
        }
        return { ok: true, data: {} };
      },
    });
    const form = { ...FORM, prompt: "", check: "collect", script_timeout: "", script_env: "WIZ_CLIENT_ID", handoff: "Fix {key}.", max_sessions: "", handoff_model: "" };
    app.overlay.job = { job: "sweep", for_project: "", data: { ...opened(form), models: [{ id: "openai/gpt-5", thinking: true }], default_model: "google/gemini-2.5-pro" } };
    mountSheet(bundle, root, app);
    await wait(SETTLE);
    const adv = () => root.one("job-advanced")!;
    assert.equal(adv().getAttribute("aria-expanded"), "true", "unfolded: a handoff is set");
    assert.equal(text(adv()), "Advanced: enabled, folder, touches, worktree, script, handoff, hours, limits");
    for (const l of ["Script timeout", "Script env", "Handoff", "Max sessions", "Handoff model"]) assert.ok(fieldOf(root, l), l);
    const input = (label: string) => fieldOf(root, label)!.find((el) => el.localName === "input" || el.localName === "textarea" || el.localName === "select")!;
    assert.equal(input("Handoff").localName, "textarea", "a multi-line editor");
    assert.equal(input("Handoff").value, "Fix {key}.");
    assert.equal(input("Script env").value, "WIZ_CLIENT_ID");
    assert.match(text(fieldOf(root, "Handoff")!.one("job-hint")), /\{key\} \{folder\} \{title\} \{item_file\}/);
    assert.match(text(fieldOf(root, "Script env")!.one("job-hint")), /names only.*never saved in the note, sent here or shown/i);
    // the handoff model: pi's default, the models, Custom… (as Model's)
    const sel = input("Handoff model");
    assert.deepEqual(sel.findAll((el) => el.localName === "option").map(text), ["pi's default (google/gemini-2.5-pro)", "openai/gpt-5", "Custom…"]);

    writes.length = 0;
    input("Handoff").typeIn("Fix {key} in {folder}.\nOne PR.");
    input("Script env").typeIn("WIZ_CLIENT_ID, WIZ_CLIENT_SECRET");
    input("Script timeout").typeIn("2m");
    input("Max sessions").typeIn("3");
    sel.value = "openai/gpt-5";
    sel.dispatchEvent(new FakeEvent("change", { bubbles: true }));
    await wait(SETTLE);
    const last = writes[writes.length - 1];
    assert.deepEqual([last.handoff, last.script_env, last.script_timeout, last.max_sessions, last.handoff_model, last.model], ["Fix {key} in {folder}.\nOne PR.", "WIZ_CLIENT_ID, WIZ_CLIENT_SECRET", "2m", "3", "openai/gpt-5", ""]);
    // Custom…: a text field for any provider/id
    sel.value = "__custom__";
    sel.dispatchEvent(new FakeEvent("change", { bubbles: true }));
    await flush();
    const custom = fieldOf(root, "Handoff model")!.find((el) => el.localName === "input")!;
    custom.typeIn("anthropic/claude-sonnet-4:high");
    await wait(SETTLE);
    assert.equal(writes[writes.length - 1].handoff_model, "anthropic/claude-sonnet-4:high");
    // the parser's refusal is the footer's message, before Save
    input("Max sessions").typeIn("21");
    await wait(SETTLE);
    assert.match(text(root.one("job-msg")), /max_sessions: a number from 1 to 20/);
  });
});

test("JobSheet Advanced: a note that says worktree: true opens unfolded, On shown to move off it, and Save says the core's refusal", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app, commands } = makeApp({
      onRun: (c) => (c.op === "write" ? { ok: true, data: { text: "t", err: c.worktree === "true" ? "worktree: true is not supported yet (a later Deckhand step)" : "", next: "", next_ok: true, warnings: [] } } : { ok: true, data: {} }),
    });
    app.overlay.job = { job: "triage", for_project: "", data: opened({ ...FORM, worktree: "true", touches: "src/" }) };
    mountSheet(bundle, root, app);
    await wait(SETTLE);
    assert.equal(root.one("job-advanced")!.getAttribute("aria-expanded"), "true", "unfolded: an advanced setting is set");
    const wt = () => fieldOf(root, "Worktree")!;
    const on = () => wt().findAll((el) => el.getAttribute("role") === "radio")[2];
    assert.deepEqual([on().getAttribute("aria-checked"), on().disabled], ["true", false]);
    assert.ok(wt().one("job-hint")!.hasClass("error-ink"));
    assert.match(text(wt().one("job-hint")), /^This note says worktree: true, which Deckhand does not support yet/);
    assert.match(text(root.one("job-msg")), /worktree: true is not supported yet/, "what Save would refuse, before the click");
    commands.length = 0;
    root.button("Save")!.click();
    await flush();
    assert.deepEqual(commands.map((c) => c.type), ["job_draft"], "refused by the form's check: no job_save");
    assert.ok(app.overlay.job, "the sheet stays");
    // moving off it: On can no longer be picked
    wt().findAll((el) => el.getAttribute("role") === "radio")[1].click();
    await wait(SETTLE);
    assert.deepEqual([on().getAttribute("aria-checked"), on().disabled], ["false", true]);
    assert.doesNotMatch(text(root.one("job-msg")), /not supported/);
  });
});

test("JobSheet Advanced: a new job's Enabled is On and cannot be turned off (Create always writes enabled: true), and says so", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const writes: any[] = [];
    const { app, commands } = makeApp({ onRun: (c) => (c.op === "write" ? (writes.push(c), { ok: true, data: { text: "---\nenabled: true\n---\n", err: "", next: "", next_ok: true, warnings: [] } }) : { ok: true, data: { path: "/Users/me/Notes/jobs/new.md" } }) });
    app.overlay.job = { job: "", for_project: "", data: { ...opened(), path: "", shown: "", text: "", based_on: "" } };
    mountSheet(bundle, root, app);
    await wait(SETTLE);
    root.one("job-advanced")!.click();
    await flush();
    const radios = () => fieldOf(root, "Enabled")!.findAll((el) => el.getAttribute("role") === "radio");
    assert.deepEqual(radios().map((c) => [text(c), c.getAttribute("aria-checked"), c.disabled]), [["On", "true", false], ["Off", "false", true]]);
    assert.equal(radios()[1].getAttribute("title"), "A new job is created enabled: turn it off after Create (Disable in its menu, or Edit)");
    assert.equal(text(fieldOf(root, "Enabled")!.one("job-hint")), "A new job is always created enabled. To keep it from running on its schedule, turn it off after Create: Disable in the job's menu, or Edit.");
    // a click on Off changes nothing, and no write ever asks for enabled: false
    writes.length = 0;
    radios()[1].click();
    fieldOf(root, "Touches")!.find((el) => el.localName === "input")!.typeIn("src/");
    await wait(SETTLE);
    assert.ok(writes.length > 0);
    for (const w of writes) assert.notEqual(w.enabled, "false");
    assert.deepEqual(radios().map((c) => c.getAttribute("aria-checked")), ["true", "false"]);
    // Create saves the note the core showed
    commands.length = 0;
    root.button("Create")!.click();
    await flush();
    const save = commands.find((c) => c.type === "job_save");
    assert.deepEqual([save.text, save.path], ["---\nenabled: true\n---\n", undefined]);
    for (const c of commands) assert.notEqual(c.enabled, "false");
  });
});

test("JobSheet Advanced: a core that sends no Advanced settings shows hours and limits only, and none are sent", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const writes: any[] = [];
    const { app } = makeApp({ onRun: (c) => (c.op === "write" ? (writes.push(c), { ok: true, data: { text: "t", err: "", next: "", next_ok: true } }) : { ok: true, data: {} }) });
    const { enabled: _e, touches: _t, worktree: _w, check: _c, ...old } = FORM;
    app.overlay.job = { job: "", for_project: "", data: { ...opened(old), path: "", shown: "" } };
    mountSheet(bundle, root, app);
    await wait(SETTLE);
    assert.equal(text(root.one("job-advanced")), "Advanced: hours, limits");
    root.one("job-advanced")!.click();
    await flush();
    assert.deepEqual(["Enabled", "Folder", "Touches", "Worktree", "Check", "Hours", "Max turns"].map((l) => !!fieldOf(root, l)), [false, false, false, false, false, true, true]);
    assert.ok(writes.length > 0);
    for (const k of ["enabled", "touches", "worktree", "check"]) assert.equal(k in writes[0], false, `${k} is not sent`);
    assert.equal(root.one("job-tabs"), null, "a new job has no runs to show");
  });
});

test("job sheet steps: + adds before a Handoff that ends the list, Up/Down move, Remove removes, at most 12", () => {
  const st = (kind: JobStep["kind"], name = "", from = 0): JobStep => ({ kind, name, text: kind, from });
  const list = [st("script", "findings", 1), st("handoff", "", 2)];
  const add = stepAdd(list, "prompt");
  assert.equal(add.at, 1);
  assert.deepEqual(add.steps.map((x) => [x.kind, x.from]), [["script", 1], ["prompt", 0], ["handoff", 2]]);
  assert.equal(stepAdd(list, "handoff").at, 2, "a Handoff goes at the end (the core says two are one too many)");
  assert.deepEqual(stepMove(add.steps, 1, -1).map((x) => x.kind), ["prompt", "script", "handoff"]);
  assert.equal(stepMove(add.steps, 0, -1), add.steps, "the first cannot move up");
  assert.equal(stepMove(add.steps, 2, 1), add.steps, "the last cannot move down");
  assert.deepEqual(stepRemove(add.steps, 0).map((x) => x.kind), ["prompt", "handoff"]);
  const full = Array.from({ length: STEPS_MAX }, () => st("prompt"));
  assert.deepEqual(stepAdd(full, "script"), { steps: full, at: -1 });
});

const STEPS_NOTICE = "Saving runs this job as steps, in the order shown: {out}, {prev} and step names in prompts become paths";

test("JobSheet Steps: the core's list as cards (number, kind, name, text, hint); add, move, remove and rename go to job_draft as the list; Script and Handoff leave Advanced", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const writes: any[] = [];
    const { app, commands } = makeApp({
      onRun: (c) => {
        if (c.type === "job_draft" && c.op === "write") {
          writes.push(c);
          const list: JobStep[] = JSON.parse(c.steps);
          const last = list.findIndex((x) => x.kind === "handoff");
          const err = last >= 0 && last !== list.length - 1 ? "## Handoff must be the last step" : "";
          // (the core's notice when the list makes a plain note one of steps: job_form_steps_notice)
          const warnings = list.some((x) => x.kind === "prompt") ? [STEPS_NOTICE] : [];
          return { ok: true, data: { text: `note(${list.map((x) => x.kind + (x.name ? ":" + x.name : "")).join(",")})`, err, next: "", next_ok: true, warnings, hints: list.map((x, i) => (x.kind === "script" ? "" : `hint ${i + 1}`)) } };
        }
        return { ok: true, data: { path: "/Users/me/Notes/jobs/triage.md" } };
      },
    });
    const steps: JobStep[] = [
      { kind: "script", name: "findings", text: "collect --json", from: 1 },
      { kind: "handoff", name: "", text: "Fix {key} with {findings}.", from: 2 },
    ];
    app.overlay.job = { job: "triage", for_project: "", data: opened({ ...FORM, prompt: "", script_timeout: "", script_env: "", handoff: "", max_sessions: "", handoff_model: "", steps }) };
    mountSheet(bundle, root, app);
    await wait(SETTLE);
    const cards = () => root.all("job-step");
    assert.equal(fieldOf(root, "Prompt"), null, "the steps, not one prompt");
    assert.deepEqual(cards().map((c) => text(c.one("job-step-title"))), ["1. Script", "2. Handoff"]);
    const input = (i: number, k: "name" | "text") => cards()[i].find((el) => (k === "name" ? el.localName === "input" : el.localName === "textarea"))!;
    assert.deepEqual([input(0, "name").value, input(0, "text").value, input(1, "text").value], ["findings", "collect --json", "Fix {key} with {findings}."]);
    // what a step can say: the core's hint under it
    assert.equal(cards()[0].one("job-hint"), null);
    assert.equal(text(cards()[1].one("job-hint")), "hint 2");
    // Up only below the first, Down only above the last
    const btns = (i: number) => cards()[i].findAll((el) => el.localName === "button").map(text);
    assert.deepEqual([btns(0), btns(1)], [["Down", "Remove"], ["Up", "Remove"]]);
    // the script and the handoff are steps now: not in Advanced
    root.one("job-advanced")!.click();
    await flush();
    assert.equal(fieldOf(root, "Script"), null);
    assert.equal(fieldOf(root, "Handoff"), null);
    assert.ok(fieldOf(root, "Max sessions"));

    // + Prompt: above the Handoff; its text and a name
    writes.length = 0;
    root.button("+ Prompt")!.click();
    await flush();
    assert.deepEqual(cards().map((c) => text(c.one("job-step-title"))), ["1. Script", "2. Prompt", "3. Handoff"]);
    input(1, "text").typeIn("Group {findings} by repo.");
    input(1, "name").typeIn("triage");
    await wait(SETTLE);
    const last = () => writes[writes.length - 1];
    assert.deepEqual(JSON.parse(last().steps), [
      { kind: "script", name: "findings", text: "collect --json", from: 1 },
      { kind: "prompt", name: "triage", text: "Group {findings} by repo.", from: 0 },
      { kind: "handoff", name: "", text: "Fix {key} with {findings}.", from: 2 },
    ]);
    assert.equal("check" in last(), false, "the list, not the old fields");
    // the core's warnings show under the steps, not at the form's end
    assert.deepEqual(root.one("job-steps")!.one("job-warnings")!.all("job-hint").map(text), [`⚠ ${STEPS_NOTICE}`]);
    assert.equal(root.all("job-warnings").length, 1);
    assert.equal("handoff" in last(), false);
    // Down on the Handoff's neighbour: the core's refusal (the parser's text) is the footer's message
    cards()[1].button("Down")!.click();
    await wait(SETTLE);
    assert.deepEqual(JSON.parse(last().steps).map((x: JobStep) => x.kind), ["script", "handoff", "prompt"]);
    assert.equal(text(root.one("job-msg")), "## Handoff must be the last step");
    cards()[2].button("Up")!.click();
    await wait(SETTLE);
    assert.equal(text(root.one("job-msg")), "Save rewrites the note's settings, title and the steps you changed; the rest stays");
    // Remove
    cards()[0].button("Remove")!.click();
    await wait(SETTLE);
    assert.deepEqual(JSON.parse(last().steps).map((x: JobStep) => x.kind), ["prompt", "handoff"]);
    // Save: the note the core wrote from the list
    commands.length = 0;
    root.button("Save")!.click();
    await flush();
    assert.deepEqual(commands.map((c) => c.type), ["job_draft", "job_save"]);
    assert.equal(commands[1].text, "note(prompt:triage,handoff)");
  });
});

test("JobSheet Run history: the job's runs from job_runs, newest first, with Refresh, an empty state and a refusal", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    let answer: any = { ok: true, data: RUNS };
    const { app, commands, toasts } = makeApp({ onRun: (c) => (c.type === "job_runs" ? answer : c.op === "write" ? { ok: true, data: { text: "t", err: "", next: "", next_ok: true, warnings: [] } } : { ok: true, data: {} }) });
    app.overlay.job = { job: "triage", for_project: "", data: opened(), tab: "history" };
    mountSheet(bundle, root, app);
    await wait(SETTLE);

    // opened on Run history: the tab is selected, the runs are asked for once
    const tabs = () => root.one("job-tabs")!.findAll((el) => el.getAttribute("role") === "tab");
    assert.deepEqual(tabs().map((t) => [text(t), t.getAttribute("aria-selected")]), [["Job", "false"], ["Run history", "true"]]);
    assert.deepEqual(commands.filter((c) => c.type === "job_runs"), [{ type: "job_runs", job: "triage", limit: 30 }]);
    assert.equal(root.one("job-form"), null);
    assert.equal(text(root.one("job-history-head")).replace(/Refresh$/, "").trim(), "2 runs");
    const rows = root.all("job-run-row");
    assert.equal(rows.length, 2);
    assert.equal(text(rows[0].one("job-run-status")), "🙋 needs you");
    assert.match(text(rows[0].one("job-run-when")), /^\d{4}-\d\d-\d\d \d\d:\d\d$/);
    assert.equal(text(rows[0].one("job-run-meta")), "3m 05s · $0.12 · 7 turns · 42k tok");
    assert.equal(text(rows[0].one("job-run-headline")), "2 PRs wait");
    assert.deepEqual(rows[0].all("job-run-needs").map(text), ["• Review PR 12", "• Review PR 14", "1 blocked command"]);
    assert.ok(rows[0].hasClass("unread") && rows[0].one("jobs-unread-dot"), "an unread run is marked");
    assert.equal(text(rows[1].one("job-run-status")), "❌ failed");
    assert.equal(text(rows[1].one("job-run-meta")), "42s · 1 turn · exit 1");
    assert.ok(!rows[1].hasClass("unread"));
    // nothing to save here: no Save, no Edit as note; Close closes
    assert.equal(root.button("Save"), null);
    assert.equal(root.button("Edit as note"), null);
    assert.match(text(root.one("job-msg")), /^The runs Deckhand kept for this job, newest first$/);

    // Refresh reads again; a refusal is said in place with Try again (no toast beside it)
    answer = { ok: false, error: "no such job" };
    root.one("job-history")!.button("Refresh")!.click();
    await flush();
    const err = root.one("job-history-err")!;
    assert.deepEqual([err.getAttribute("role"), text(err).replace(/Try again$/, "").trim()], ["alert", "no such job"]);
    assert.equal(root.all("job-run-row").length, 2, "the runs read before stay");
    assert.deepEqual(toasts, []);
    answer = { ok: true, data: { job: "triage", runs: [] } };
    err.button("Try again")!.click();
    await flush();
    assert.equal(root.one("job-history-err"), null);
    assert.equal(root.all("job-run-row").length, 0);
    assert.match(text(root.one("job-history")), /No runs yet/);
    assert.match(text(root.one("job-history")), /This job has not run yet\./);
    assert.equal(commands.filter((c) => c.type === "job_runs").length, 3);

    // back to the form and again to the runs: read again
    tabs()[0].click();
    await flush();
    assert.ok(root.one("job-form") && root.button("Save") && !root.one("job-history"));
    answer = { ok: true, data: RUNS };
    tabs()[1].click();
    await flush();
    assert.equal(root.all("job-run-row").length, 2);
    root.button("Close")!.click();
    assert.equal(app.overlay.job, null);
  });
});

// ---- Settings › Harnesses & Accounts: Antigravity's status rows (src/core/web_settings.odin) ----

const statusSetting = (id: string, card: string, items: any[]) => ({ id, section: "agents", card, label: card, hint: "Its version", keywords: "", kind: "status", web: false, here: false, applies: "", choices: [], value: "", show: true, button: "", items });
const item = (label: string, detail: string, button = "") => ({ label, detail, button, acts: [], arg: "", codex: false });

test("Settings: Antigravity's status rows show under Harnesses & Accounts like pi's, Claude Code's, Codex's and Copilot's", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const webset = {
      sections: [{ id: "appearance", name: "Appearance", note: "", empty: "" }, { id: "agents", name: "Harnesses & Accounts", note: "1 update", empty: "" }],
      settings: [
        statusSetting("pi_status", "pi", [item("pi", "0.70.2 · npm"), item("Antigravity (through pi)", "1.5.30")]),
        statusSetting("claude_status", "Claude Code", [item("Claude Code", "2.1.0 · native")]),
        statusSetting("codex_status", "Codex", [item("Codex", "Not installed", "Install…")]),
        statusSetting("agy_status", "Antigravity", [item("Antigravity tabs", "1.5.20, older than 1.5.25", "Update agy…"), item("Deckhand integration", "Built in")]),
        statusSetting("copilot_status", "Copilot", [item("Copilot", "1.0.3")]),
      ],
    };
    const { app, commands } = makeApp({ sections: { webset } });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.SettingsPage, { onClose() {} })), root as unknown as Element);
    await flush();
    assert.deepEqual(commands, [{ type: "web_settings", open: true }]);
    root.all("set-nav-item").find((b) => text(b.one("set-nav-name")) === "Harnesses & Accounts")!.click();
    await flush();
    const cards = root.all("set-card");
    assert.deepEqual(cards.slice(0, 5).map((c) => text(c.one("set-card-title")).toLowerCase()), ["pi", "claude code", "codex", "antigravity", "copilot"], "Antigravity's card sits with the other agents'");
    const agy = cards[3];
    assert.deepEqual(agy.all("set-row").map((r) => [text(r.one("set-label")), text(r.one("set-hint"))]), [["Antigravity tabs", "1.5.20, older than 1.5.25"], ["Deckhand integration", "Built in"]]);
    // its Update agy… is the window's sheet: shown, off, and said to be at the Mac
    const update = agy.button("Update agy…")!;
    assert.deepEqual([update.disabled, update.getAttribute("title")], [true, "Change this at the Mac"]);
    assert.ok(agy.one("at-mac"));
    update.click();
    assert.equal(commands.length, 1, "nothing is sent from a browser");
    // a status the core has not checked yet says so (no rows)
    assert.deepEqual(cards[0].all("set-row").map((r) => text(r.one("set-label"))), ["pi", "Antigravity (through pi)"]);
  });
  await withDom(bundle, async ({ root }) => {
    const webset = { sections: [{ id: "agents", name: "Harnesses & Accounts", note: "", empty: "" }], settings: [statusSetting("agy_status", "Antigravity", [])] };
    const { app } = makeApp({ sections: { webset } });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.SettingsPage, { onClose() {} })), root as unknown as Element);
    await flush();
    root.one("set-nav-item")!.click();
    await flush();
    const first = root.all("set-row")[0];
    assert.deepEqual([text(first.one("set-label")), text(first.one("set-hint"))], ["Antigravity", "Not checked yet"]);
  });
});

// ---- the Changes tab's desktop diff: Split or Unified, and Open in editor ----

test("ChangesView (desktop): Split shows the old file beside the new one and is remembered; Open in editor opens at the first change", async () => {
  const bundle = await loadBundle(EXPORTS);
  const session = { id: 10, machine: 0, agent: "pi", pi_session_id: "s1", project_id: 1, cwd: "/repo/app", active_tab: 20, title: "Work" };
  const tab = { id: 20, machine: 0, kind: { changes_tab: { root: "/repo/app" } }, title: "Changes", status: "running", agent: "idle", waiting: false, question: false, unseen: false };
  const files = [
    { path: "src/first.ts", status: "M", scope: "uncommitted", staged: "none", added: 2, removed: 2 },
    { path: "src/gone.ts", status: "D", scope: "uncommitted", staged: "none", added: 0, removed: 9 },
  ];
  const sections = (i: number) => ({
    sessions: { open_sessions: [session], current_session: 10, home: 0 },
    "tabs:10": [tab],
    "webchg:20": { list: { root: "/repo/app", loading: false, branch: "feat", default_branch: "main", ahead: 0, files }, sel: { path: files[i].path, scope: "uncommitted", status: files[i].status }, busy: "", notice: "", notice_err: false },
    "webdiff:20": { path: files[i].path, text: "@@ -10,3 +10,3 @@\n keep\n-old one\n-old two\n+new one\n+new two\n", lines: 6, shown: 6, cut: false, loading: false, msg: "" },
  });
  await withDom(bundle, async ({ root, storage }) => {
    const { app, commands } = makeApp({ sections: sections(0) });
    const draw = () => bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.ChangesView, { s: session, tab })), root as unknown as Element);
    draw();
    await flush();
    // unified first: one column; the switch sits in the file's bar with the other actions
    const bar = root.one("ch-file-bar")!;
    const modes = () => root.one("ch-mode")!.findAll((el) => el.getAttribute("role") === "radio");
    assert.deepEqual(modes().map((b) => [text(b), b.getAttribute("aria-checked")]), [["Unified", "true"], ["Split", "false"]]);
    assert.ok(root.one("diff-text") && !root.one("diff-split"));
    assert.deepEqual(bar.findAll((el) => el.localName === "button" && el.hasClass("btn")).map(text), ["Open in editor", "Stage", "Unstage", "Discard…"]);

    // Split: the removed lines left, the added ones right, each with its file's line number
    modes()[1].click();
    await flush();
    assert.equal(storage.get(DIFF_MODE_KEY), "split", "kept for this browser");
    assert.ok(root.one("diff-split") && !root.one("diff-text"));
    assert.equal(text(root.one("ds-hunk")), "@@ -10,3 +10,3 @@");
    const rows = root.all("ds-row").map((r) => r.childNodes.map((c) => [(c as FakeElement).className, c.textContent]));
    assert.deepEqual(rows, [
      [["ds-num", "10"], ["ds-cell", "keep"], ["ds-num", "10"], ["ds-cell", "keep"]],
      [["ds-num del", "11"], ["ds-cell del", "old one"], ["ds-num add", "11"], ["ds-cell add", "new one"]],
      [["ds-num del", "12"], ["ds-cell del", "old two"], ["ds-num add", "12"], ["ds-cell add", "new two"]],
    ]);
    assert.deepEqual(modes().map((b) => b.getAttribute("aria-checked")), ["false", "true"]);
    assert.equal(root.one("diff-split")!.style["--ds-gutter"], "calc(3ch + 14px)", "one gutter width for every row");

    // Open in editor: the file in an editor tab of this session, at the first hunk's line
    root.button("Open in editor")!.click();
    await flush();
    assert.deepEqual(commands, [{ type: "show_file", path: "/repo/app/src/first.ts", session: 10, line: 10 }], "show_file: open_file is the window's, and answers no_window to a browser");
    modes()[0].click();
    await flush();
    assert.equal(storage.get(DIFF_MODE_KEY), "unified");
    assert.ok(root.one("diff-text") && !root.one("diff-split"));
  });
  // a diff that crosses line 999: every row shares the 4-digit gutter (set once, on the diff), and
  // the stylesheet sizes both number columns from it, never from each row's own digits
  await withDom(bundle, async ({ root, storage }) => {
    storage.set(DIFF_MODE_KEY, "split");
    const sec = sections(0);
    sec["webdiff:20"].text = "@@ -998,3 +998,4 @@\n a\n b\n c\n+d\n";
    const { app } = makeApp({ sections: sec });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.ChangesView, { s: session, tab })), root as unknown as Element);
    await flush();
    assert.deepEqual(root.all("ds-row").map((r) => text(r.all("ds-num")[1])), ["998", "999", "1000", "1001"]);
    assert.equal(root.one("diff-split")!.style["--ds-gutter"], "calc(4ch + 14px)");
    for (const r of root.all("ds-row")) assert.equal(r.style["--ds-gutter"], undefined, "no row sets its own");
    const css = readFileSync(join(dirname(fileURLToPath(import.meta.url)), "..", "src", "app.css"), "utf8");
    const rule = /\.ds-row\s*\{([^}]*)\}/.exec(css)?.[1] ?? "";
    assert.match(rule, /grid-template-columns:\s*var\(--ds-gutter[^;]*\)\s+minmax\(0,\s*1fr\)\s+var\(--ds-gutter[^;]*\)\s+minmax\(0,\s*1fr\)/);
    assert.doesNotMatch(rule, /max-content/, "a column sized by its own row's content would jag the divider");
  });
  // remembered: the next Changes tab opens split; a deleted file has nothing to open
  await withDom(bundle, async ({ root, storage }) => {
    storage.set(DIFF_MODE_KEY, "split");
    const { app, commands } = makeApp({ sections: sections(1) });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.ChangesView, { s: session, tab })), root as unknown as Element);
    await flush();
    assert.ok(root.one("diff-split"), "split from the start");
    const open = root.button("Open in editor")!;
    assert.deepEqual([open.disabled, open.getAttribute("title")], [true, "This file was deleted: there is nothing to open"]);
    open.click();
    assert.deepEqual(commands, []);
  });
  // a phone keeps its own reading mode: no switch, never split
  await withDom(bundle, async ({ root, storage }) => {
    storage.set(DIFF_MODE_KEY, "split");
    const { app } = makeApp({ phone: true, sections: sections(0) });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.ChangesView, { s: session, tab })), root as unknown as Element);
    await flush();
    assert.ok(root.one("diff-text") && !root.one("diff-split") && !root.one("ch-mode"));
  });
});
