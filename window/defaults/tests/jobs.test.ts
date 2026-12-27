// The Jobs page: its list, its runs. (What draws them: jobs.ts.)
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { readdirSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { all, last, ROOT } from "./load";
import { add, answers, Atlas, atlas, begin, cancel, choose, type Command, command, control, cx, desk, draw, end, everything, hold, isClosed, job, jobs, Jobs, modal, named, notes, NOW, offers, open, page, panel, panels, press, read, redraws, rig, row, rows, running, sameIdTwice, sameStateTwice, sent, services, Services, settle, setUi, slice, sorted, store, TABLE, take, texts, toasts, UNTYPED, VIEWS, wrong } from "./jobs";
beforeEach(begin);
afterEach(end);

describe("the panels' files", () => {
  for (const [name, order] of [["jobs", 40], ["services", 47], ["atlas", 50]] as const) {
    test(`${name}: over the work area, beside the sidebar, and the kit's rules with no exception`, () => {
      const dir = `${ROOT}panels/${name}`;
      expect(JSON.parse(read(`${dir}/panel.json`))).toEqual({ slot: "work", order });
      expect(read(`${ROOT}layouts/main.json`)).toContain('"work"');
      const scripts = readdirSync(dir).filter((file) => file.endsWith(".js"));
      expect(scripts).toContain("main.js");
      for (const file of scripts) {
        const source = read(`${dir}/${file}`);
        expect([file, lint(source, file)]).toEqual([file, []]);
        expect(source).not.toContain("kit-lint-allow");
      }
    });
  }

  test("the check of a command finds what is wrong with one", () => {
    const bad: Command[] = [{ type: "job_explode" }, { type: "job_stop", jab: "a" }, { type: "job_run_now" }, { type: "service_stop" }, { type: "set_focus", widget: "jobs" }, { type: "mod_approve", id: "a" }, { type: "job_delete", job: "a", confirm: "t" }, { type: "set_page_detail", page: "services", bogus: "" }];
    expect(bad.filter((one) => !wrong(one))).toEqual([]);
    expect(UNTYPED.filter((type) => !TABLE.has(type))).toEqual([]);
  });
});

test("closed, each is an empty box, and asks the core for nothing", async () => {
  for (const Panel of [Jobs, Services, Atlas]) {
    for (const navigation of [{}, { focus_widget: "settings", left_tab: "sessions" }, { focus_widget: "palette" }]) {
      await open(Panel, { atlas_tab: "usage" }, { navigation });
      expect(isClosed()).toBe(true);
    }
  }
  expect(everything).toEqual([]);
});

describe("Jobs", () => {
  const RUNS = [
    { run: "r2", meta: { status: "ok", started: NOW, ended: NOW + 9, turns: 12, tokens: 9000, cost: 0.5, exit: 0, headline: "Fine", opened: [{ kind: "session", id: 4 }] } },
    { run: "r1", meta: { status: "failed", started: NOW - 900, ended: NOW - 100, turns: 3, tokens: 84000, cost: 0.04, exit: 1, headline: "No", handoff: [{ session: 88, folder: "~/work/deckhand", pi_session_id: "abc" }] } },
  ];

  test("opens for each that asks for it, and takes all of it back when it closes", async () => {
    const asks: [any, any, Command[]][] = [
      [{ jobs_open: true }, {}, []],
      [{}, { focus_widget: "jobs" }, [{ type: "set_focus", widget: "" }]],
      [{}, { left_tab: "all_jobs" }, [{ type: "set_left_tab", tab: "sessions", keep_layout: true }]],
      [{}, { left_tab: "jobs" }, [{ type: "set_left_tab", tab: "sessions", keep_layout: true }]],
    ];
    for (const [ui, navigation, undone] of asks) {
      await open(Jobs, ui, { navigation });
      expect(isClosed()).toBe(false);
      sent.length = 0;
      await press("jobs-close");
      expect(sent.splice(0)).toEqual(undone);
      slice("navigation", { focus_widget: "", left_tab: "sessions" });
      expect(isClosed()).toBe(true);
    }
  });

  test("a project's Jobs start with its own, All jobs with everyone's, and what is chosen stays", async () => {
    await open(Jobs);
    const at = (left_tab: string, more = {}) => (slice("navigation", { focus_widget: "", left_tab, ...more }), panel.scope.value());
    expect([at("jobs"), at("sessions"), at("all_jobs")]).toEqual(["project", "project", "all"]);
    panel.scope.set_value("atlas");
    expect([at("sessions"), at("all_jobs"), at("jobs", { focus_widget: "jobs", focus_target: "new" })]).toEqual(["atlas", "atlas", "atlas"]);
    at("sessions");
    slice("status", { session_project: 0 });
    expect(at("jobs")).toBe("atlas"); // there is no project
    // the session on screen is a chat's, or of another machine, whose jobs are not among the project's: none is hidden for that
    const from = (session_project: number) => (at("sessions"), slice("status", { session_project }), at("jobs"));
    slice("workspaces", { items: [...VIEWS().workspaces.items, { id: 3, group: "chats", machine: 0 }] });
    expect([from(1), from(7), from(3), at("all_jobs")]).toEqual(["project", "all", "chats", "all"]);
  });

  test("the header: what is unread, paused, over a limit and elsewhere", async () => {
    await jobs();
    expect(texts()).toEqual(expect.arrayContaining(["2 unread", "Schedules on", "Spending limit reached", "1 on other machines"]));
    await press("jobs-pause");
    await press("jobs-stop");
    slice("jobs", { paused: true });
    expect(texts()).toContain("All jobs paused");
    expect(last(control("job-run"), "disabled")).toBe(true);
    await press("jobs-resume");
    expect(take()).toEqual([{ type: "jobs_pause" }, { type: "job_stop" }, { type: "jobs_resume" }]);
  });

  test("the list: every machine's jobs, what each does, and the filters", async () => {
    await jobs();
    const names = () => rows().filter((label) => !/^(Hide|Edit step)/.test(label));
    expect(names()).toEqual(["Morning review, Needs you", "Benchmark, Running", "Digest, Failed", "Disk check, Passed"]);
    expect(rows()).toContain("Hide the jobs on build-box");
    const shown: any = { 1: ["Benchmark, Running"], 2: ["Morning review, Needs you", "Digest, Failed"], 3: ["Digest, Failed"] };
    for (const index of [1, 2, 3]) {
      await choose("jobs-activity", index);
      expect(names()).toEqual(shown[index]);
    }
    await press("jobs-clear");
    panel.search.set_value("disk build-box");
    expect(names()).toEqual(["Disk check, Passed"]);
    panel.search.set_value("nothing like it");
    expect(named("ListDetailShell")[0].calls.filter((call) => call.name === "detail")).toEqual([]);
    await press("jobs-clear");
    panel.scope.set_value("atlas");
    expect(names()).toEqual(["Digest, Failed"]);
    panel.scope.set_value("project");
    expect(names()).toEqual(["Morning review, Needs you", "Benchmark, Running"]);
  });

  test("a job of another machine is only shown: its id is another job's here", async () => {
    await jobs();
    await row("Digest, Failed");
    sent.length = 0;
    await row("Disk check, Passed");
    expect(texts()).toContain("On build-box. Change it there: this Mac only shows it.");
    for (const id of ["job-run", "job-stop", "job-pause", "job-edit", "job-delete", "job-enabled"]) expect(control(id)).toBeUndefined();
    expect(sent).toEqual([]);
  });

  test("the chosen job: run, pause, resume, stop, switch, delete, its note", async () => {
    await jobs();
    await press("job-run");
    await press("job-pause");
    await press("job-delete");
    await choose("job-enabled", false);
    await press("job-handled");
    await row("Digest, Failed");
    await press("job-resume");
    await row("Benchmark, Running");
    expect(last(control("job-delete"), "disabled")).toBe(true);
    await press("job-stop");
    await press("job-note");
    expect(take()).toEqual([
      { type: "job_run_now", job: "a1" }, { type: "jobs_pause", job: "a1" }, { type: "job_delete", job: "a1" }, { type: "job_set_enabled", job: "a1", on: false }, { type: "job_mark_read", job: "a1", dismiss: true },
      { type: "jobs_resume", job: "a3" }, { type: "job_stop", job: "a2" }, { type: "job_open", job: "a2", what: "note" },
    ]);
    expect(isClosed()).toBe(true); // the note is in the work area
  });

  test("a refusal is said, and what the core asks to confirm is left to the window", async () => {
    await jobs();
    rig.answers = { job_run_now: new Error("jobs are paused"), job_delete: { needs_confirmation: { summary: "Delete?" } } };
    await press("job-run");
    await press("job-delete");
    expect(toasts).toEqual(["jobs are paused"]);
  });

  test("runs sort by what they are, not by how it is written", async () => {
    rig.answers = { job_runs: { runs: RUNS } };
    await jobs();
    await choose("job-tabs", 1);
    expect(named("DataTable", panel.table)).toHaveLength(1);
    // 9s < 13m 20s, 12 > 3 turns, 9.0k < 84.0k, $0.50 > $0.04
    expect(["When", "Duration", "Turns", "Tokens", "Cost", "Exit"].map((column) => sorted(panel.table, column).join())).toEqual(["r1,r2", "r2,r1", "r1,r2", "r2,r1", "r1,r2", "r2,r1"]);
    expect(panel.table.rows[1].cells.slice(1).map((cell: any) => cell.text ?? cell)).toEqual(["Failed", "13m 20s", "3", "84.0k", "$0.04", "1", "No"]);
  });

  test("a run: its output, the way to its session, and Atlas", async () => {
    rig.answers = { job_runs: { runs: RUNS }, job_run_report: ({ run }: any) => ({ status: "ok", summary: `Said by ${run}` }) };
    await jobs();
    await choose("job-tabs", 1);
    const select = async (run: string) => (last(named("DataTable")[0], "on_select")(run, cx), settle());
    await select("r1");
    expect(texts()).toContain("Said by r1");
    await press("run-session-0"); // it is closed: its project opens it again
    expect(take()).toEqual([{ type: "job_runs", job: "a1", limit: 20 }, { type: "job_run_report", job: "a1", run: "r1" }, { type: "job_mark_read", job: "a1", run: "r1" }, { type: "open_session", project_id: 1, pi_session_id: "abc" }]);
    expect(isClosed()).toBe(true);
    setUi({ jobs_open: true });
    await settle();
    await select("r2");
    await press("run-report");
    setUi({ jobs_open: true });
    await settle();
    await select("r2");
    await press("run-session-0");
    setUi({ jobs_open: true });
    await settle();
    await select("r2");
    sent.length = 0;
    await press("run-ask");
    expect(sent).toEqual([{ type: "job_follow_up", job: "a1", run: "r2" }, { type: "set_focus", widget: "atlas:chat" }]);
    expect(everything).toContainEqual({ type: "focus_session", session: 4 });
    expect(everything).toContainEqual({ type: "job_open", job: "a1", what: "report" });
  });

  test("the answer about a job that was left does not land on the next one", async () => {
    await jobs();
    const answer = hold("job_runs");
    await choose("job-tabs", 1);
    await row("Digest, Failed");
    await choose("job-tabs", 1);
    expect(take().map((one) => one.job)).toEqual(["a1", "a3"]);
    expect(texts()).toContain("Reading its runs…");
    await answer(1, { runs: [RUNS[1]] });
    await answer(0, { runs: [RUNS[0]] });
    expect(panel.table.rows.map((one: any) => one.id)).toEqual(["r1"]);
    expect(named("DataTable", panel.table)).toHaveLength(1);
  });

  test("its runs are asked for once they are looked at, and no sooner", async () => {
    rig.answers = { job_runs: { runs: RUNS } };
    const asked = () => take().filter((one) => one.type === "job_runs");
    await jobs();
    await row("Digest, Failed");
    panel.search.set_value("morning");
    slice("jobs", { unread: 0 });
    await settle();
    expect(everything).toEqual([]); // opened on Overview, whatever is chosen there
    await choose("job-tabs", 1);
    expect(asked()).toEqual([{ type: "job_runs", job: "a1", limit: 20 }]);
    // what moves elsewhere asks for nothing; a new run of this job does, and what is shown stays until it is there
    slice("jobs", { unread: 1 });
    await choose("job-tabs", 0);
    await choose("job-tabs", 1);
    expect(asked()).toEqual([]);
    const answer = hold("job_runs");
    slice("jobs", { items: [job("a1", "Morning review", { last_run: "r3", last_at: NOW + 9 })] });
    await settle();
    expect([asked(), panel.table.rows.length, texts().includes("Reading its runs…")]).toEqual([[{ type: "job_runs", job: "a1", limit: 20 }], 2, false]);
    await answer(0, { runs: [{ run: "r3" }, ...RUNS] });
    expect(panel.table.rows.map((one: any) => one.id)).toEqual(["r3", "r2", "r1"]);
    expect(control("runs-more")).toBeUndefined();
    // the last output is one of them
    await jobs();
    rig.answers = { job_runs: { runs: RUNS } };
    await press("job-last");
    expect(asked()).toEqual([{ type: "job_runs", job: "a1", limit: 20 }]);
  });

  test("where there can be more runs, more are asked for", async () => {
    const all = Array.from({ length: 70 }, (_, i) => ({ run: `r${i}` }));
    rig.answers = { job_runs: ({ limit }: any) => ({ runs: all.slice(0, limit) }) };
    await jobs();
    await choose("job-tabs", 1);
    expect(panel.table.rows).toHaveLength(20);
    await press("runs-more");
    expect([take(), panel.table.rows.length, control("runs-more")]).toEqual([[{ type: "job_runs", job: "a1", limit: 20 }, { type: "job_runs", job: "a1", limit: 50 }], 50, undefined]);
  });

  test("runs that cannot be read are said, and are none", async () => {
    rig.answers = { job_runs: new Error("the disk is gone") };
    await jobs();
    await choose("job-tabs", 1);
    expect([toasts, panel.table.rows, named("DataTable", panel.table).length]).toEqual([["The runs could not be read: the disk is gone"], [], 1]);
  });

  test("while it is closed nothing the core says draws it", async () => {
    await open(Jobs);
    rig.redraws = 0;
    slice("jobs", { unread: 7 });
    slice("workspaces", { host: "Other" });
    slice("sessions", { open: [] });
    expect([redraws, isClosed()]).toEqual([0, true]);
    setUi({ jobs_open: true });
    expect(texts()).toContain("7 unread");
    rig.redraws = 0;
    slice("jobs", { unread: 8 });
    expect(redraws).toBe(1);
  });

  test("a run's output is the one that was opened last, though another job has a run of that name", async () => {
    rig.answers = { job_runs: { runs: RUNS } };
    const answer = hold("job_run_report");
    await jobs();
    await press("job-last");
    await row("Digest, Failed");
    await press("job-last");
    expect([panel.run, everything.filter((one) => one.type === "job_run_report").map((one) => one.job)]).toEqual(["r2", ["a1", "a3"]]);
    await answer(1, { summary: "Of the digest" });
    await answer(0, { summary: "Of the review" });
    expect([texts().includes("Of the digest"), texts().includes("Of the review")]).toEqual([true, false]);
  });

  test("a note without an id of its own is only opened: a command by its id is another job's, or everyone's", async () => {
    const copy = "id a1 is also used by morning.md: give this note its own id";
    const items = [job("a1", "Morning review"), job("a1", "Morning copy", { broken: true, error: copy, needs_you: ["Two"] }), job("", "Nameless", { error: "id: missing" }), job("", "Nameless", { broken: true, error: "id: missing" }), job("a4", "Unreadable", { broken: true, error: "schedule: no" }), job("a1", "Unmarked copy")];
    const paths = items.map((_, i) => `~/notes/jobs/${i}.md`);
    rig.answers = { job_list: { jobs: items.map(({ id, name }, i) => ({ id, name, path: paths[i] })) } };
    const at = [["copy", 0, 1, copy], ["nameless", 0, 2, "id: missing"], ["nameless", 1, 3, "id: missing"], ["unreadable", 0, 4, "schedule: no"], ["unmarked", 0, 5, ""]] as const;
    for (const [query, nth, place, why] of at) {
      await jobs({}, { jobs: { ...VIEWS().jobs, items } });
      panel.search.set_value(query === "copy" ? "morning copy" : query);
      last(draw().filter((one) => one.component === "Row" && last(one, "label") && last(one, "on_click"))[nth], "on_click")({}, cx);
      await settle();
      expect(draw().filter((one) => one.component === "Row" && last(one, "selected")).length).toBe(1);
      const pressable = draw().filter((one) => ["Button", "IconButton", "Switch", "Tabs"].includes(one.component)).map((one) => one.args[0]);
      expect(pressable.filter((id) => !/^jobs-|^job-form-/.test(id))).toEqual(["job-fix"]);
      expect(texts().some((text) => text.startsWith("Its note "))).toBe(true);
      if (why) expect(texts()).toContain(why);
      sent.length = 0;
      await press("job-fix");
      expect(sent).toEqual([{ type: "job_list" }, { type: "open_file", path: paths[place] }]);
    }
    // the one that has the id keeps its controls: the core finds it by that id
    await jobs({}, { jobs: { ...VIEWS().jobs, items } });
    take();
    await press("job-pause");
    expect(take()).toEqual([{ type: "jobs_pause", job: "a1" }]);
    // the core's list moved meanwhile: no note is better than another one
    await row("Unreadable, Invalid note");
    answers.job_list = { jobs: [{ id: "a4", name: "Another", path: "x" }] };
    await press("job-fix");
    expect([take(), toasts]).toEqual([[{ type: "job_list" }], ["The notes changed meanwhile. Choose the job again."]]);
  });

  test("a run that goes on can be stopped though its note is not right, by an id that is its own", async () => {
    const broken = { broken: true, running: true, error: "schedule: no" };
    const items = [job("a4", "Unreadable", broken), job("a5", "Idle", { ...broken, running: false }), job("", "Nameless", broken), job("a6", "First", broken), job("a6", "Second", broken)];
    // another machine's job may have the id: it is no twin of this one
    await jobs({}, { jobs: { ...VIEWS().jobs, items, remote: [job("a4", "Elsewhere", { machine: 2 })] } });
    const offered = () => draw().filter((one) => ["Button", "IconButton", "Switch", "Tabs"].includes(one.component) && /^job-(?!form-)/.test(one.args[0])).map((one) => one.args[0]);
    await row("Unreadable, Running");
    expect([offered(), texts().includes("schedule: no")]).toEqual([["job-stop", "job-fix"], true]);
    take();
    await press("job-stop");
    expect(take()).toEqual([{ type: "job_stop", job: "a4" }]);
    for (const label of ["Idle, Invalid note", "Nameless, Running", "First, Running", "Second, Running"]) {
      await row(label);
      expect([label, offered()]).toEqual([label, ["job-fix"]]);
    }
  });

  test("the answer about an owner closes the question it is of", async () => {
    const answer = hold("job_owner_reassign");
    await jobs();
    await press("job-owner");
    await modal("FormModal", "on_submit");
    await cancel(panel.reassign);
    await press("job-owner");
    await answer(0, {});
    expect(panel.reassign.shown).toBe(true);
    await modal("FormModal", "on_submit");
    await answer(1, {});
    expect(panel.reassign.shown).toBe(false);
  });

  test("a job changes its owner", async () => {
    await jobs();
    await press("job-owner");
    expect([panel.newOwner.value(), panel.newOwner.options.map((one: any) => one.label)]).toEqual(["1", ["Standalone", "Atlas", "Chats", "deckhand"]]);
    await modal("FormModal", "on_submit");
    await press("job-owner");
    panel.newOwner.set_value("atlas");
    await modal("FormModal", "on_submit");
    expect(take()).toEqual([{ type: "job_owner_reassign", job: "a1", project_id: 1 }, { type: "job_owner_reassign", job: "a1", owner: "atlas" }]);
  });

  test("no state and no id is in two places, whatever is shown", async () => {
    rig.answers = { job_runs: { runs: RUNS }, job_run_report: { summary: "x" } };
    await jobs();
    await press("jobs-new");
    for (const label of ["Morning review, Needs you", "Benchmark, Running", "Disk check, Passed"]) {
      await row(label);
      for (const tab of [0, 1]) {
        panel.tab = tab;
        expect([label, tab, sameStateTwice(), sameIdTwice()]).toEqual([label, tab, [], []]);
      }
    }
    await jobs({}, { jobs: {} });
    expect(texts()).toContain("No jobs yet");
    expect(sameIdTwice()).toEqual([]);
  });

  test("with no folder for jobs there is no place for one: the page goes to the setup, and offers none", async () => {
    // Jobs can have a folder of its own, and then needs no main one
    const main = (value?: string) => ({ items: [{ id: "main_folder", ...(value !== undefined && { value }) }] });
    await jobs({}, { jobs: { no_folder: false }, settings: main("") });
    expect(texts()).toContain("No jobs yet");
    const has = (id: string) => draw().some((one) => one.args[0] === id);
    expect(has("jobs-new")).toBe(true);
    // a released core does not say: then by the main folder, as far as that is known
    for (const [value, shown] of [[undefined, true], ["/Users/me/Deckhand", true], ["", false]] as const) {
      await jobs({}, { jobs: {}, settings: main(value) });
      expect([value, has("jobs-new"), texts().includes("No jobs yet")]).toEqual([value, shown, shown]);
    }
    await jobs({}, { jobs: { no_folder: true } });
    expect(texts()).not.toContain("No jobs yet");
    expect(has("jobs-new")).toBe(false);
    await press("jobs-setup");
    panel.create(cx); // from the palette
    expect([take(), panel.form.overlay.is_open()]).toEqual([[{ type: "setup_sheet", open: true }, { type: "setup_sheet", open: true }], false]);
  });
});

/** The part of Jobs and Services. That of Atlas, which is on the new core, is in atlas.test.ts. */
describe("Jobs, Services and Atlas over the same window", () => {
  /** Both, as they are in the window: Services above Jobs. */
  async function pages(ui: any = {}) {
    const core = desk();
    await open(Jobs, ui);
    await add(Services);
    /** What is on screen, the one on top last. */
    const seen = () => ["jobs", "services"].filter((_, i) => ((rig.panel = panels[i]), !isClosed())).join(" under ");
    return { core, seen };
  }
  const JOBS = { type: "set_left_tab", tab: "all_jobs", keep_layout: true };
  const SERVICES = { type: "set_left_tab", tab: "services", keep_layout: true };
  const SESSIONS = { type: "set_left_tab", tab: "sessions", keep_layout: true };

  test("one takes the place of the other, and neither is left under a page of Atlas", async () => {
    for (const [ui, way, there] of [[{ jobs_open: true }, SERVICES, "jobs"], [{}, JOBS, "jobs"], [{}, SERVICES, "services"]] as const) {
      const { core, seen } = await pages(ui);
      if (!("jobs_open" in ui)) await core(way);
      expect(seen()).toBe(there);
      setUi({ atlas_open: true });
      await core(SESSIONS); // what Atlas sends as it opens
      expect([ui, seen(), !!store.getState().ui.jobs_open]).toEqual([ui, "", false]);
      setUi({ atlas_open: false });
      await core(way);
      await core(way === JOBS ? SERVICES : JOBS);
      expect(seen()).toBe(way === JOBS ? "services" : "jobs");
    }
  });

  test("Fleet and Usage are over Jobs, which stays as it is; Atlas's chat is not over it", async () => {
    for (const widget of ["fleet", "usage"]) {
      const { core, seen } = await pages({ jobs_open: true });
      await core({ type: "set_focus", widget });
      expect([widget, seen(), store.getState().ui.jobs_open]).toEqual([widget, "jobs", true]);
    }
    const { core, seen } = await pages({ jobs_open: true });
    await core({ type: "set_focus", widget: "atlas:chat" });
    expect([seen(), store.getState().ui.jobs_open]).toEqual(["", false]);
  });

  test("early Close on optimistic Jobs cancels set_left_tab and ignores intermediate all_jobs echo", async () => {
    let finishCancel!: (v: any) => void;
    answers.set_left_tab = () => new Promise((r) => (finishCancel = r));
    await open(Jobs, { jobs_open: true, jobs_pending: true }, { navigation: { left_tab: "sessions" } });
    expect(isClosed()).toBe(false);
    await press("jobs-close");
    expect(take()).toEqual([SESSIONS]);
    // Core echoes the original optimistic all_jobs before our cancel runs
    slice("navigation", { left_tab: "all_jobs" });
    expect(isClosed()).toBe(true);
    slice("navigation", { left_tab: "sessions" });
    finishCancel({ ok: true });
    await settle();
    expect(isClosed()).toBe(true);
  });
});
