// The Jobs page: its list, its runs, and its v2 contracts. (What draws them: jobs.ts.)
import { describe, expect, test } from "bun:test";
import { readdirSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { last } from "./load";
import {
  Atlas, CAN, cancel, choose, connected, control, core, cx, draw, everything, goes, hold, isClosed, isOff, job, jobs, Jobs, LATER, modal, named, NOW, open, panel, press, put, read, redraws, refuse, REMOTE, resetRedraws, ROOT, row, rows, sameIdTwice, sameStateTwice, SEEN, sent, settle, setUi, show, sorted, store, take, texts, toasts,
} from "./jobs";

const V1_JOBS = /\b(job_run_now|job_runs|job_run_report|job_follow_up|job_mark_read|job_set_enabled|job_delete|job_open|job_owner_reassign|job_save|job_list|jobs_pause|jobs_resume|job_stop|set_focus|set_left_tab|setup_sheet|doc_open|doc_reload|doc_compare|open_file|focus_session|open_session|get_state)\b|\b(s|state)\.jobs\b|\b(s|state)\.navigation\b|\b(s|state)\.workspaces\b|\b(s|state)\.status\b|\bconfirm\.(accept|cancel)\b|\bask\.answer\b/;

describe("the panels' files", () => {
  const checkFiles = (name: string, order: number) => {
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
  };

  test("jobs: over the work area, beside the sidebar, and the kit's rules with no exception", () => checkFiles("jobs", 40));
  test("atlas: over the work area, beside the sidebar, and the kit's rules with no exception", () => checkFiles("atlas", 50));

  test("no script in panels/jobs reads v1 state or sends v1 or forbidden commands", () => {
    const dir = `${ROOT}panels/jobs`;
    const scripts = readdirSync(dir).filter((file) => file.endsWith(".js"));
    for (const file of scripts) {
      const code = read(`${dir}/${file}`).replace(/\/\/[^\n]*/g, "").replace(/\/\*[\s\S]*?\*\//g, "");
      expect([file, code.match(V1_JOBS)]).toEqual([file, null]);
    }
  });
});

test("closed, each is an empty box, and asks the core for nothing", async () => {
  for (const Panel of [Jobs, Atlas]) {
    for (const [desk, navigation] of [
      [{ left_tab: "sessions" }, {}],
      [{ left_tab: "sessions" }, { focus: "settings" }],
      [{ left_tab: "sessions" }, { focus: "palette" }],
    ]) {
      await open(Panel, { atlas_tab: "usage" }, { desk, navigation });
      expect([Panel.name, navigation, isClosed(), everything]).toEqual([Panel.name, navigation, true, []]);
    }
  }
});

describe("Jobs", () => {
  const RUNS = [
    {
      run: "run_2",
      status: "ok",
      started: NOW,
      ended: NOW + 9_000,
      read: true,
      turns: 12,
      tokens: 9000,
      cost_usd: 0.5,
      exit: { code: 0 },
      headline: "Fine",
      opened: [{ session: "ses_4" }],
    },
    {
      run: "run_1",
      status: "failed",
      started: NOW - 900_000,
      ended: NOW - 100_000,
      read: true,
      turns: 3,
      tokens: 84000,
      cost_usd: 0.04,
      exit: { code: 1 },
      headline: "No",
      handoff: [{ key: "item-1", status: "opened", folder: "~/work/deckhand", session: "ses_88", conversation: "conv_abc" }],
    },
  ];

  test("opens for each that asks for it, and takes all of it back when it closes", async () => {
    const asks: [Record<string, any>, Record<string, any>, any[]][] = [
      [{ jobs_open: true }, {}, []],
      [{}, { navigation: { focus: "jobs" } }, [{ type: "view.focus", widget: "" }]],
      [{}, { desk: { left_tab: "all_jobs" } }, [{ type: "view.left_tab", tab: "sessions", keep_layout: true }]],
      [{}, { desk: { left_tab: "jobs" } }, [{ type: "view.left_tab", tab: "sessions", keep_layout: true }]],
    ];
    for (const [uiState, views, undone] of asks) {
      await open(Jobs, uiState, views);
      expect(isClosed()).toBe(false);
      sent.length = 0;
      await press("jobs-close");
      expect(sent.splice(0)).toEqual(undone);
      expect(isClosed()).toBe(true);
    }
  });

  test("a project's Jobs start with its own, All jobs with everyone's, and what is chosen stays", async () => {
    await open(Jobs);
    const at = async (left_tab: string, navigation: Record<string, any> = { focus: undefined }) => {
      await show({ desk: { left_tab }, navigation });
      return panel.scope.value();
    };
    expect([await at("jobs"), await at("sessions"), await at("all_jobs")]).toEqual(["project", "project", "all"]);
    panel.scope.set_value("atlas");
    expect([await at("sessions"), await at("all_jobs"), await at("jobs", { focus: "jobs:new" })]).toEqual(["atlas", "atlas", "atlas"]);
    await at("sessions");
    await show({ desk: { project: undefined, session: undefined } });
    expect(await at("jobs")).toBe("atlas"); // there is no project
    // the session on screen is a chat's, or of another machine, whose jobs are not among the project's: none is hidden for that
    await show({
      sessions: {
        ...SEEN.sessions,
        ses_3: { session: "ses_3", title: "Quick chat", mark: "quiet", unseen: false, placement: "host", missing: false, hidden: false, tabs: [], created: 1, unsent_comments: 0 },
      },
    });
    const from = async (desk: Record<string, any>) => {
      await at("sessions");
      await show({ desk });
      return at("jobs");
    };
    expect([
      await from({ project: "prj_1", session: "ses_4" }),
      await from({ project: `prj_7@${REMOTE}`, session: `ses_5@${REMOTE}` }),
      await from({ project: undefined, session: "ses_3" }),
      await at("all_jobs"),
    ]).toEqual(["project", "all", "chats", "all"]);
  });

  test("the header: what is unread, paused, over a limit and elsewhere", async () => {
    await jobs();
    expect(texts()).toEqual(expect.arrayContaining(["2 unread", "Schedules on", "Spending limit reached", "1 on other machines"]));
    await press("jobs-pause");
    await press("jobs-stop");
    await show({ jobs: { paused: true } });
    expect(texts()).toContain("All jobs paused");
    expect(isOff("job-run")).toBe(true);
    await press("jobs-resume");
    expect(take()).toEqual([
      { type: "job.pause", which: { all: true } },
      { type: "job.stop", which: { all: true } },
      { type: "job.resume", which: { all: true } },
    ]);
  });

  test("the list: every machine's jobs, what each does, and the filters", async () => {
    await jobs();
    const names = () => rows().filter((label) => !/^(Hide|Edit step)/.test(label));
    expect(names()).toEqual(["Morning review, Needs you", "Benchmark, Running", "Digest, Failed", "Disk check, Passed"]);
    expect(rows()).toContain("Hide the jobs on build-box");
    const shown: Record<number, string[]> = { 1: ["Benchmark, Running"], 2: ["Morning review, Needs you", "Digest, Failed"], 3: ["Digest, Failed"] };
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
    expect(isOff("job-delete")).toBe(true);
    await press("job-stop");
    await press("job-note");
    expect(take()).toEqual([
      { type: "job.run", job: "a1" },
      { type: "job.pause", which: { job: "a1" } },
      { type: "job.trash", job: "a1" },
      { type: "job.set_enabled", job: "a1", on: false },
      { type: "job.mark_read", which: { job: "a1" }, handled: true },
      { type: "job.resume", which: { job: "a3" } },
      { type: "job.stop", which: { job: "a2" } },
      { type: "job.open", job: "a2", what: "note" },
    ]);
    expect(isClosed()).toBe(true); // the note is in the work area
  });

  test("a refusal is said, and what the core asks to confirm is left to the window", async () => {
    await jobs();
    core.on("job.run", () => refuse("not_now", "jobs are paused"));
    core.on("job.trash", () => refuse("declined"));
    core.on("job.set_owner", () => refuse("declined"));
    await press("job-run");
    await press("job-delete");
    expect([toasts, isOff("job-delete")]).toEqual([["jobs are paused"], false]);
    // declining Delete clears busy so retrying Delete works
    sent.length = 0;
    await press("job-delete");
    expect([sent, isOff("job-delete"), toasts]).toEqual([[{ type: "job.trash", job: "a1" }], false, ["jobs are paused"]]);
    // declining Change owner clears reassigning without toasting
    await press("job-owner");
    await modal("FormModal", "on_submit");
    expect([panel.reassigning, panel.reassign.shown, toasts]).toEqual([false, true, ["jobs are paused"]]);
  });

  test("runs sort by what they are, not by how it is written", async () => {
    await jobs({}, {}, () => {
      core.on("job.runs", () => ({ runs: RUNS as any }));
    });
    await choose("job-tabs", 1);
    expect(named("DataTable", panel.table)).toHaveLength(1);
    // 9s < 13m 20s, 12 > 3 turns, 9.0k < 84.0k, $0.50 > $0.04
    expect(["When", "Duration", "Turns", "Tokens", "Cost", "Exit"].map((column) => sorted(panel.table, column).join())).toEqual(["run_1,run_2", "run_2,run_1", "run_1,run_2", "run_2,run_1", "run_1,run_2", "run_2,run_1"]);
    expect(panel.table.rows[1].cells.slice(1).map((cell: any) => cell.text ?? cell)).toEqual(["Failed", "13m 20s", "3", "84.0k", "$0.04", "1", "No"]);
  });

  test("a run: its output, the way to its session, and Atlas", async () => {
    await jobs({}, {}, () => {
      core.on("job.runs", () => ({ runs: RUNS as any }));
      core.on("job.report", ({ run }) => ({ run: (RUNS.find((one) => one.run === run) ?? RUNS[0]) as any, text: `Said by ${run}`, truncated: false }));
    });
    await choose("job-tabs", 1);
    const select = async (run: string) => (last(named("DataTable")[0], "on_select")(run, cx), settle());
    await select("run_1");
    expect(texts()).toContain("Said by run_1");
    await press("run-session-0"); // it is closed: its project opens it again
    expect(take()).toEqual([
      { type: "job.runs", job: "a1", limit: 20 },
      { type: "job.report", job: "a1", run: "run_1" },
      { type: "job.mark_read", which: { job: "a1" }, run: "run_1" },
      { type: "session.open", conversation: "conv_abc", project: "prj_1" },
    ]);
    expect(isClosed()).toBe(true);
    setUi({ jobs_open: true });
    await settle();
    await select("run_2");
    await press("run-report");
    setUi({ jobs_open: true });
    await settle();
    await select("run_2");
    await press("run-session-0");
    setUi({ jobs_open: true });
    await settle();
    await select("run_2");
    sent.length = 0;
    await press("run-ask");
    expect(sent).toEqual([{ type: "job.follow_up", job: "a1", run: "run_2" }, { type: "view.focus", widget: "atlas:chat" }]);
    expect(everything).toContainEqual({ type: "session.focus", session: "ses_4" });
    expect(everything).toContainEqual({ type: "job.open", job: "a1", what: "report" });
  });

  test("the answer about a job that was left does not land on the next one", async () => {
    await jobs();
    const answer = hold("job.runs");
    await choose("job-tabs", 1);
    await row("Digest, Failed");
    await choose("job-tabs", 1);
    expect(take().map((one) => one.job)).toEqual(["a1", "a3"]);
    expect(texts()).toContain("Reading its runs…");
    await answer(1, { runs: [RUNS[1]] });
    await answer(0, { runs: [RUNS[0]] });
    expect(panel.table.rows.map((one: any) => one.id)).toEqual(["run_1"]);
    expect(named("DataTable", panel.table)).toHaveLength(1);
  });

  test("its runs are asked for once they are looked at, and no sooner", async () => {
    const asked = () => take().filter((one) => one.type === "job.runs");
    await jobs({}, {}, () => {
      core.on("job.runs", () => ({ runs: RUNS as any }));
    });
    await row("Digest, Failed");
    panel.search.set_value("morning");
    await show({ jobs: { unread: 0 } });
    expect(everything).toEqual([]); // opened on Overview, whatever is chosen there
    await choose("job-tabs", 1);
    expect(asked()).toEqual([{ type: "job.runs", job: "a1", limit: 20 }]);
    // what moves elsewhere asks for nothing; a new run of this job does, and what is shown stays until it is there
    await show({ jobs: { unread: 1 } });
    await choose("job-tabs", 0);
    await choose("job-tabs", 1);
    expect(asked()).toEqual([]);
    const answer = hold("job.runs");
    await show({
      jobs: {
        jobs: [job("a1", "Morning review", { last: { run: "run_3", status: "ok", started: NOW + 9000, read: true } })],
      },
    });
    expect([asked(), panel.table.rows.length, texts().includes("Reading its runs…")]).toEqual([[{ type: "job.runs", job: "a1", limit: 20 }], 2, false]);
    await answer(0, { runs: [{ run: "run_3", status: "ok", started: NOW + 9000, read: true }, ...RUNS] });
    expect(panel.table.rows.map((one: any) => one.id)).toEqual(["run_3", "run_2", "run_1"]);
    expect(control("runs-more")).toBeUndefined();
    // the last output is one of them
    await jobs({}, {}, () => {
      core.on("job.runs", () => ({ runs: RUNS as any }));
    });
    await press("job-last");
    expect(asked()).toEqual([{ type: "job.runs", job: "a1", limit: 20 }]);
  });

  test("where there can be more runs, more are asked for", async () => {
    const allRuns = Array.from({ length: 70 }, (_, i) => ({ run: `run_${i}`, status: "ok", started: NOW - i * 1000, read: true }));
    await jobs({}, {}, () => {
      core.on("job.runs", ({ limit }) => ({ runs: allRuns.slice(0, limit ?? 20) as any }));
    });
    await choose("job-tabs", 1);
    expect(panel.table.rows).toHaveLength(20);
    await press("runs-more");
    expect([take(), panel.table.rows.length, control("runs-more")]).toEqual([[{ type: "job.runs", job: "a1", limit: 20 }, { type: "job.runs", job: "a1", limit: 50 }], 50, undefined]);
  });

  test("runs that cannot be read are said, and are none", async () => {
    await jobs({}, {}, () => {
      core.on("job.runs", () => refuse("internal", "the disk is gone"));
    });
    await choose("job-tabs", 1);
    expect([toasts, named("DataTable", panel.table).length, texts().includes("The runs could not be read: the disk is gone"), texts().includes("No runs yet"), !!control("runs-retry")]).toEqual([
      ["The runs could not be read: the disk is gone"],
      0,
      true,
      false,
      true,
    ]);
    // returning to Runs after a failure retries instead of staying stuck on an empty table
    sent.length = 0;
    await choose("job-tabs", 0);
    core.on("job.runs", () => ({ runs: RUNS as any }));
    await choose("job-tabs", 1);
    expect([take(), named("DataTable", panel.table).length, panel.table.rows.map((one: any) => one.id)]).toEqual([
      [{ type: "job.runs", job: "a1", limit: 20 }],
      1,
      ["run_2", "run_1"],
    ]);
    // pressing Try again also retries directly
    await jobs({}, {}, () => {
      core.on("job.runs", () => refuse("internal", "disk busy"));
    });
    await choose("job-tabs", 1);
    expect(named("DataTable", panel.table)).toHaveLength(0);
    sent.length = 0;
    core.on("job.runs", () => ({ runs: [RUNS[0]] as any }));
    await press("runs-retry");
    expect([take(), named("DataTable", panel.table).length, panel.table.rows.map((one: any) => one.id)]).toEqual([
      [{ type: "job.runs", job: "a1", limit: 20 }],
      1,
      ["run_2"],
    ]);
  });

  test("while it is closed nothing the core says draws it", async () => {
    await open(Jobs);
    resetRedraws();
    put({ jobs: { unread: 7 } });
    put({ workspaces: { here: { machine: "00000000000000a1", name: "Other", state: "here", os: "macos", arch: "arm64" } } });
    put({ sessions: {} });
    await settle();
    expect([redraws, isClosed()]).toEqual([0, true]);
    setUi({ jobs_open: true });
    await settle();
    expect(texts()).toContain("7 unread");
    resetRedraws();
    await show({ jobs: { unread: 8 } });
    expect(redraws).toBe(1);
  });

  test("a run's output is the one that was opened last, though another job has a run of that name", async () => {
    await jobs({}, {}, () => {
      core.on("job.runs", () => ({ runs: RUNS as any }));
    });
    const answer = hold("job.report");
    await press("job-last");
    await row("Digest, Failed");
    await press("job-last");
    expect([panel.run, everything.filter((one) => one.type === "job.report").map((one) => one.job)]).toEqual(["run_2", ["a1", "a3"]]);
    await answer(1, { run: RUNS[0], text: "Of the digest", truncated: false });
    await answer(0, { run: RUNS[0], text: "Of the review", truncated: false });
    expect([texts().includes("Of the digest"), texts().includes("Of the review")]).toEqual([true, false]);
  });

  test("a note without an id of its own is only opened: a command by its id is another job's, or everyone's", async () => {
    const copy = "id a1 is also used by morning.md: give this note its own id";
    const brokenNotes = [
      { note: "~/notes/jobs/1.md", name: "Morning copy", why: copy },
      { note: "~/notes/jobs/2.md", name: "Nameless", why: "id: missing" },
      { note: "~/notes/jobs/3.md", name: "Nameless", why: "id: missing" },
    ];
    const items = [
      job("a1", "Morning review"),
      job("a4", "Unreadable", { broken: "schedule: no", path: "/Users/me/Deckhand/jobs/4.md" }),
    ];
    const cases: [string, number, string, string][] = [
      ["morning copy", 0, "~/notes/jobs/1.md", copy],
      ["nameless", 0, "~/notes/jobs/2.md", "id: missing"],
      ["nameless", 1, "~/notes/jobs/3.md", "id: missing"],
      ["unreadable", 0, "/Users/me/Deckhand/jobs/4.md", "schedule: no"],
    ];
    for (const [query, nth, expectedPath, why] of cases) {
      await jobs({}, { jobs: { ...SEEN.jobs, jobs: items, broken: brokenNotes } });
      panel.search.set_value(query);
      last(draw().filter((one) => one.component === "Row" && last(one, "label") && last(one, "on_click"))[nth], "on_click")({}, cx);
      await settle();
      expect(draw().filter((one) => one.component === "Row" && last(one, "selected")).length).toBe(1);
      const pressable = draw().filter((one) => ["Button", "IconButton", "Switch", "Tabs"].includes(one.component)).map((one) => one.args[0]);
      expect(pressable.filter((id) => !/^jobs-|^job-form-/.test(id))).toEqual(["job-fix"]);
      expect(texts().some((text) => text.startsWith("Its note "))).toBe(true);
      expect(texts()).toContain(why);
      sent.length = 0;
      await press("job-fix");
      expect(sent).toEqual([{ type: "file.open", path: expectedPath }]);
    }
    // the valid job that owns the id keeps its controls
    await jobs({}, { jobs: { ...SEEN.jobs, jobs: items, broken: brokenNotes } });
    take();
    await press("job-pause");
    expect(take()).toEqual([{ type: "job.pause", which: { job: "a1" } }]);
    // the note moved meanwhile: not_found gives the user-facing notice
    await row("Unreadable, Invalid note");
    core.on("file.open", () => refuse("not_found", "gone"));
    await press("job-fix");
    expect([take(), toasts]).toEqual([[{ type: "file.open", path: "/Users/me/Deckhand/jobs/4.md" }], ["The notes changed meanwhile. Choose the job again."]]);
  });

  test("a run that goes on can be stopped though its note is not right, by an id that is its own", async () => {
    const running = { run: "run_9", started: NOW - 5_000, turns: 1 };
    const items = [
      job("a4", "Unreadable", { broken: "schedule: no", current: running }),
      job("a5", "Idle", { broken: "schedule: no" }),
      job(`a4@${REMOTE}`, "Elsewhere"),
    ];
    const brokenNotes = [{ note: "~/notes/jobs/nameless.md", name: "Nameless", why: "id: missing" }];
    await jobs({}, { jobs: { ...SEEN.jobs, jobs: items, broken: brokenNotes } });
    const offered = () => draw().filter((one) => ["Button", "IconButton", "Switch", "Tabs"].includes(one.component) && /^job-(?!form-)/.test(one.args[0])).map((one) => one.args[0]);
    await row("Unreadable, Running");
    expect([offered(), texts().includes("schedule: no")]).toEqual([["job-stop", "job-fix"], true]);
    take();
    await press("job-stop");
    expect(take()).toEqual([{ type: "job.stop", which: { job: "a4" } }]);
    for (const label of ["Idle, Invalid note", "Nameless, Invalid note"]) {
      await row(label);
      expect([label, offered()]).toEqual([label, ["job-fix"]]);
    }
  });

  test("the answer about an owner closes the question it is of", async () => {
    await jobs();
    const answer = hold("job.set_owner");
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
    expect([panel.newOwner.value(), panel.newOwner.options.map((one: any) => one.label)]).toEqual(["prj_1", ["Standalone", "Atlas", "Chats", "deckhand"]]);
    await modal("FormModal", "on_submit");
    await press("job-owner");
    panel.newOwner.set_value("atlas");
    await modal("FormModal", "on_submit");
    await press("job-owner");
    panel.newOwner.set_value("none");
    await modal("FormModal", "on_submit");
    expect(take()).toEqual([
      { type: "job.set_owner", job: "a1", owner: { kind: "project", project: "prj_1" } },
      { type: "job.set_owner", job: "a1", owner: { kind: "atlas" } },
      { type: "job.set_owner", job: "a1", owner: { kind: "nobody" } },
    ]);
  });

  test("no state and no id is in two places, whatever is shown", async () => {
    await jobs({}, {}, () => {
      core.on("job.runs", () => ({ runs: RUNS as any }));
      core.on("job.report", () => ({ run: RUNS[0] as any, text: "x", truncated: false }));
    });
    await press("jobs-new");
    for (const label of ["Morning review, Needs you", "Benchmark, Running", "Disk check, Passed"]) {
      await row(label);
      for (const tab of [0, 1]) {
        panel.tab = tab;
        expect([label, tab, sameStateTwice(), sameIdTwice()]).toEqual([label, tab, [], []]);
      }
    }
    await jobs({}, { jobs: { jobs: [], broken: [], paused: false, unread: 0, limits: {} } });
    expect(texts()).toContain("No jobs yet");
    expect(sameIdTwice()).toEqual([]);
  });

  test("with no folder for jobs there is no place for one: the page goes to the setup, and offers none", async () => {
    const emptyJobs = { jobs: [], broken: [], paused: false, unread: 0, limits: {} };
    // Jobs can have a folder of its own, and then needs no main one
    await jobs({}, { jobs: { ...emptyJobs, no_folder: false }, settings: { folders: [] } });
    expect(texts()).toContain("No jobs yet");
    const has = (id: string) => draw().some((one) => one.args[0] === id);
    expect(has("jobs-new")).toBe(true);
    // without no_folder, falls back to settings.folders (main or jobs)
    for (const [folders, shown] of [
      [[{ folder: "main", path: "/Users/me/Deckhand", chosen: true }], true],
      [[{ folder: "jobs", path: "/Users/me/Jobs", chosen: true }], true],
      [[], false],
    ] as const) {
      await jobs({}, { jobs: emptyJobs, settings: { folders: [...folders] } });
      expect([folders.length, has("jobs-new"), texts().includes("No jobs yet")]).toEqual([folders.length, shown, shown]);
    }
    await jobs({}, { jobs: { ...emptyJobs, no_folder: true } });
    expect(texts()).not.toContain("No jobs yet");
    expect(has("jobs-new")).toBe(false);
    await press("jobs-setup");
    panel.create(cx); // from the palette
    await settle();
    expect([take(), panel.form.overlay.is_open()]).toEqual([[{ type: "setup.open", open: true }, { type: "setup.open", open: true }], false]);
  });

  test("offline and disallowed actions gate reads and mutations cleanly without sending forbidden commands", async () => {
    await jobs({}, { jobs: { ...SEEN.jobs, jobs: [job("a1", "Multi", { note: { access: "read", notify: "always", steps: 3, prompt: "First" } })] } });
    await connected(false);
    sent.length = 0;
    expect(texts()).toContain("Not connected: this is how it was.");
    for (const id of ["jobs-pause", "jobs-new", "job-run", "job-edit", "job-pause", "job-note", "job-owner", "job-delete", "job-enabled"]) {
      expect([id, isOff(id)]).toEqual([id, true]);
    }
    // Switching to Runs while offline sends no job.runs
    await choose("job-tabs", 1);
    expect(sent).toEqual([]);
    // Opening a report while offline sends no job.report or job.mark_read
    panel.open(cx, SEEN.jobs.jobs[0], "run_2");
    await settle();
    expect(sent).toEqual([]);
    // Reconnecting resumes reads automatically
    await connected(true);
    expect(sent.map((one) => one.type)).toContain("job.runs");

    // Disallowed by views.actions.can (even while online): sends nothing forbidden
    await jobs({}, { actions: { can: [] }, jobs: { ...SEEN.jobs, jobs: [job("a1", "Multi", { note: { access: "read", notify: "always", steps: 3, prompt: "First" } })] } });
    sent.length = 0;
    for (const id of ["jobs-pause", "jobs-new", "job-run", "job-edit", "job-pause", "job-note", "job-owner", "job-delete", "job-enabled"]) {
      expect([id, isOff(id)]).toEqual([id, true]);
    }
    await choose("job-tabs", 1);
    expect(sent).toEqual([]);

    // Closing while offline/disallowed hides both focus-opened AND left_tab-opened Jobs locally without sending forbidden commands
    for (const [label, views] of [
      ["focus", { navigation: { focus: "jobs" }, actions: { can: [] } }],
      ["left_tab all_jobs (offline)", { desk: { left_tab: "all_jobs" } }],
      ["left_tab jobs (offline)", { desk: { left_tab: "jobs" } }],
      ["left_tab all_jobs (disallowed)", { desk: { left_tab: "all_jobs" }, actions: { can: [] } }],
    ] as const) {
      await open(Jobs, {}, views);
      if (label.includes("offline")) await connected(false);
      expect([label, isClosed()]).toEqual([label, false]);
      sent.length = 0;
      await press("jobs-close");
      expect([label, isClosed(), sent, store.getState().ui.jobs_open, store.getState().ui.jobs_dismissed]).toEqual([label, true, [], false, true]);
      // stays dismissed across background view updates while still offline/disallowed
      await show({ jobs: { unread: 4 } });
      expect([label, isClosed(), store.getState().ui.jobs_dismissed]).toEqual([label, true, true]);
      // re-opening explicitly clears local dismissal
      setUi({ jobs_open: true });
      await settle();
      expect([label, isClosed(), store.getState().ui.jobs_dismissed]).toEqual([label, false, false]);
    }
    // Dismiss offline with left_tab=jobs, reconnect, then open via focus=jobs:new -> jobs_dismissed clears
    await open(Jobs, {}, { desk: { left_tab: "jobs" } });
    await connected(false);
    await press("jobs-close");
    expect([isClosed(), store.getState().ui.jobs_dismissed]).toEqual([true, true]);
    await connected(true);
    await show({ navigation: { focus: "jobs:new" } });
    await settle();
    expect([isClosed(), store.getState().ui.jobs_dismissed]).toEqual([false, false]);
  });

  test("View output does not send job.mark_read when job.report is denied or fails", async () => {
    // job.mark_read allowed, job.report denied by actions.can
    await jobs({}, { actions: { can: ["job.mark_read"] } });
    sent.length = 0;
    await press("job-output");
    expect([sent, texts().includes("That cannot be done from here.")]).toEqual([[], true]);

    // job.report allowed and fails
    await jobs({}, { actions: { can: ["job.report", "job.mark_read", "job.runs"] } }, () => {
      core.on("job.report", () => refuse("not_found", "report missing"));
    });
    sent.length = 0;
    await press("job-output");
    expect([sent.map((one) => one.type), texts().includes("report missing")]).toEqual([["job.report", "job.runs"], true]);

    // delayed job.report arriving after switching back to Overview does not send job.mark_read or leave output stuck loading on Runs
    await jobs({}, { actions: { can: ["job.report", "job.mark_read", "job.runs"] } });
    const answerReport = hold("job.report");
    sent.length = 0;
    await press("job-output");
    await choose("job-tabs", 0);
    await answerReport(0, { run: { run: "run_2", status: "ok", started: NOW, read: false }, text: "Late output", truncated: false });
    expect([sent.filter((one) => one.type !== "job.runs"), texts().includes("Late output")]).toEqual([[{ type: "job.report", job: "a1", run: "run_2" }], false]);
    await choose("job-tabs", 1);
    expect(texts().some((line) => line.includes("Loading its output"))).toBe(false);

    // job.report succeeds -> job.mark_read is sent after report succeeds
    await jobs({}, { actions: { can: ["job.report", "job.mark_read", "job.runs"] } }, () => {
      core.on("job.report", ({ run }) => ({ run: { run: run ?? "run_2", status: "ok", started: NOW, read: false }, text: "All good", truncated: false }));
    });
    sent.length = 0;
    await press("job-output");
    expect([sent.filter((one) => one.type !== "job.runs"), texts().includes("All good")]).toEqual([
      [{ type: "job.report", job: "a1", run: "run_2" }, { type: "job.mark_read", which: { job: "a1" }, run: "run_2" }],
      true,
    ]);
  });

  test("mutating actions deduplicate while in flight and re-enable on completion", async () => {
    await jobs();
    const answerRun = hold("job.run");
    const answerPause = hold("job.pause");
    await press("job-run");
    expect(isOff("job-run")).toBe(true);
    panel.act(cx, "job:a1:run", { type: "job.run", job: "a1" }); // duplicate while in flight
    await settle();
    expect(everything.filter((one) => one.type === "job.run")).toHaveLength(1);
    await press("jobs-pause");
    expect(isOff("jobs-pause")).toBe(true);
    await answerRun(0, { job: "a1" });
    await answerPause(0, {});
    expect([isOff("job-run"), isOff("jobs-pause")]).toEqual([false, false]);
  });

  test("unread jobs view shows Not read yet without firing actions, and Dry Dock owner scope filters accurately", async () => {
    await jobs({}, { jobs: undefined });
    expect(texts()).toContain("Not read yet");
    expect(control("jobs-new")).toBeUndefined();
    expect(everything).toEqual([]);

    await jobs(
      {},
      {
        projects: {
          ...SEEN.projects,
          prj_2: { project: "prj_2", name: "Yard", folder: "~/yard", repository: true, temporary: false, dock: "dock_1", mark: "quiet", unseen: false, missing: false, hidden: false },
        },
        jobs: {
          ...SEEN.jobs,
          jobs: [
            job("a1", "Project job", { owner: { kind: "project", project: "prj_1" }, owner_name: "deckhand", project: "prj_1" }),
            job("d1", "Dock job", { owner: { kind: "project", project: "prj_2" }, owner_name: "Yard", project: "prj_2" }),
            job("s1", "Solo job", { owner: { kind: "nobody" }, owner_name: undefined, project: undefined }),
          ],
        },
      },
    );
    const names = () => rows().filter((label) => !/^(Hide|Edit step)/.test(label));
    panel.scope.set_value("docks");
    expect(names()).toEqual(["Dock job, Passed"]);
    panel.scope.set_value("projects");
    expect(names()).toEqual(["Project job, Passed"]);
    panel.scope.set_value("other");
    expect(names()).toEqual(["Solo job, Passed"]);
  });
});

describe("Jobs, Services and Atlas over the same window", () => {
  const JOBS = { tab: "all_jobs", keep_layout: true };
  const SERVICES = { tab: "services", keep_layout: true };
  const SESSIONS = { tab: "sessions", keep_layout: true };

  test("one takes the place of the other, and neither is left under a page of Atlas", async () => {
    for (const [uiState, way, there] of [[{ jobs_open: true }, SERVICES, "jobs"], [{}, JOBS, "jobs"], [{}, SERVICES, ""]] as const) {
      await open(Jobs, uiState);
      const seen = () => (isClosed() ? "" : "jobs");
      if (!("jobs_open" in uiState)) await goes("view.left_tab", way);
      expect(seen()).toBe(there);
      setUi({ atlas_open: true });
      await goes("view.left_tab", SESSIONS); // what Atlas sends as it opens
      expect([uiState, seen(), !!store.getState().ui.jobs_open]).toEqual([uiState, "", false]);
      setUi({ atlas_open: false });
      await goes("view.left_tab", way);
      await goes("view.left_tab", way === JOBS ? SERVICES : JOBS);
      expect(seen()).toBe(way === JOBS ? "" : "jobs");
    }
  });

  test("Fleet and Usage are over Jobs, which stays as it is; Atlas's chat is not over it", async () => {
    for (const widget of ["fleet", "usage"]) {
      await open(Jobs, { jobs_open: true });
      await goes("view.focus", { widget });
      expect([widget, isClosed() ? "" : "jobs", store.getState().ui.jobs_open]).toEqual([widget, "jobs", true]);
    }
    await open(Jobs, { jobs_open: true });
    await goes("view.focus", { widget: "atlas:chat" });
    expect([isClosed() ? "" : "jobs", store.getState().ui.jobs_open]).toEqual(["", false]);
  });

  test("early Close on optimistic Jobs cancels set_left_tab and ignores intermediate all_jobs echo", async () => {
    await open(Jobs, { jobs_open: true, jobs_pending: true }, { desk: { left_tab: "sessions" } });
    const finishCancel = hold("view.left_tab");
    expect(isClosed()).toBe(false);
    await press("jobs-close");
    expect(take()).toEqual([{ type: "view.left_tab", tab: "sessions", keep_layout: true }]);
    // Core echoes the original optimistic all_jobs before our cancel runs
    await show({ desk: { left_tab: "all_jobs" } });
    expect(isClosed()).toBe(true);
    await show({ desk: { left_tab: "sessions" } });
    await finishCancel(0, {});
    expect(isClosed()).toBe(true);
  });
});
