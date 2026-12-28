// The examples' actual workers and panes, over the host prelude and a desk that never runs a command.
import { beforeEach, expect, test } from "bun:test";
import { readdirSync } from "node:fs";
import { createContext, runInContext } from "node:vm";
import { lint } from "../../scripts/check-ui-kit.mjs";
import { COMPONENTS, last, load } from "../../window/defaults/tests/load";
import { begin, button, change, cx, draw, elements, gesture, make, named, press, read, REPO, said, settle, start, watch } from "../../window/defaults/tests/examples";

const root = `${REPO}examples/plugins`;
const bell = "blocked-permission-bell", finished = "finished-sessions-panel", fetchAll = "git-fetch-all", trees = "worktree-session";
const manifest = (id: string): any => Bun.TOML.parse(read(`${root}/${id}/plugin.toml`));
const prelude = read(`${REPO}crates/deckhand-plugin-host/src/sandbox/prelude.js`);
const refused = (message: string, code = "not_allowed") => ({ refusal: { code, message } });
const page = { projects: [], sessions: [], tabs: [], agents: [], asks: [], machines: [] };
beforeEach(begin);

async function worker(id: string, answer: (c: any) => any, data: any = {}) {
  const { events, actions = [] } = manifest(id);
  const calls: any[] = [], logs: string[] = [];
  const handlers = actions.map((a: any) => a.id);
  const context = createContext({});
  const driver = runInContext(prelude, context)({
    call(text: string) {
      const c = JSON.parse(text);
      calls.push(c);
      if (c.type === "plugin.register_action") handlers.push(c.action);
      if (c.type === "plugin.store") {
        Object.assign(data, c.set);
        return JSON.stringify({ reply: { values: data } });
      }
      const reply = answer(c) ?? {};
      return JSON.stringify(reply.refusal ? reply : { reply });
    },
    log: (line: string) => logs.push(line),
  }, { mode: "worker", handlers, events: events?.map((e: any) => e.event) });
  await runInContext(`(async () => {"use strict";${read(`${root}/${id}/worker/main.js`)}\n})()`, context);
  driver.loaded();
  async function send(event: string, fields: Record<string, unknown> = {}) {
    driver.dispatch(event, event === "missed" ? {} : { event, at: 1000, ...fields }, fields.action);
    await settle();
  }
  const act = (action: string, args?: object) => {
    expect(handlers).toContain(action);
    return send("plugin.action", { plugin: id, action, args });
  };
  return { send, act, data, logs, of: (type: string) => calls.filter(c => c.type === type) };
}

const state = (id: string, data: object) => ({ views: { plugins: { [id]: { data: structuredClone(data) } } } });
async function pane(id: string, data = {}, run = async (_: string): Promise<any> => ({ end: "done" })) {
  const asked: string[] = [];
  const action = (name: string) => {
    if (!gesture) throw Error("Not a click");
    asked.push(name);
    return run(name);
  };
  const kit = COMPONENTS.filter(name => !/Modal$|Sheet$|Shell$|Page$|^(CommandPalette|Select|Tooltip)$/.test(name));
  const [view] = await load({ "gpui-kit": { View: class {} }, "deckhand-ui": make(kit, elements(["tooltip", "on_mouse_down_out", "on_drop"])), deckhand: { watch, action } }, `${root}/${id}/ui/main.js`);
  start(view.default, state(id, data));
  return asked;
}

const repo = (i: number) => ({ project: `prj_${i}`, name: `R${i}`, folder: `/r/${i}`, repository: true });
const end = (n: number, extra = {}) => ({ plugin: fetchAll, status: { exec: `exec_${n}`, state: "done", exit: { code: 0 }, ...extra } });

test("fetch holds a paged batch until the first repo finishes last, even without notices", async () => {
  let count = 0;
  const git = await worker(fetchAll, c => {
    if (c.type === "state.get") return c.after ? { ...page, projects: [repo(2)] } : { ...page, after: "more", projects: [repo(1), { ...repo(3), missing: true }, { ...repo(4), project: "prj_4@0000000000000002" }, { ...repo(5), repository: false }, { ...repo(6), folder: "relative" }] };
    if (c.type === "plugin.exec") return { exec: `exec_${++count}`, state: "queued" };
    if (c.type === "notice.post") return refused("notifications off");
  });
  const asked = await pane(fetchAll, {}, async id => { await git.act(id); return { end: "ok", reply: {} }; });
  press("fetch-all");
  expect(asked).toEqual(["fetch"]);
  await settle();
  for (let batch = 0; batch < 6; batch++) {
    if (batch) await git.act("fetch");
    await git.send("plugin.exec_done", end(count, { exit: { code: 128 }, stderr: "\nfatal: no remote\nmore" }));
    await git.act("fetch");
    expect(count).toBe(2 * (batch + 1));
    expect(git.of("notice.post")).toHaveLength(batch);
    change(state(fetchAll, git.data));
    expect(last(button("fetch-all"), "label")).toBe("Fetching…");
    expect(said()).toMatch(/R1[\s\S]*R2[\s\S]*failed: fatal: no remote/);
    await git.send("plugin.exec_done", end(count - 1));
    expect(change(state(fetchAll, git.data))).toBe(1);
    expect(last(button("fetch-all"), "label")).toBe("Fetch all");
    expect(git.of("notice.post")[batch]).toMatchObject({ kind: "error", title: "Fetched 1 of 2 projects. R2 failed: fatal: no remote" });
  }
  expect(git.of("plugin.exec").slice(0, 2)).toEqual([1, 2].map(i => ({ type: "plugin.exec", timeout_ms: 300000, command: { kind: "argv", argv: ["git", "-C", `/r/${i}`, "fetch", "--all", "--prune"] } })));
  await pane(fetchAll, git.data);
  expect(said().match(/Fetched 1 of 2/g)).toHaveLength(5);
});

test("fetch limits, outcomes and interrupted work survive a reload without another start", async () => {
  let count = 0;
  const git = await worker(fetchAll, c => c.type === "state.get" ? { ...page, projects: Array.from({ length: 33 }, (_, i) => repo(i + 1)) }
    : c.type === "plugin.exec" ? ++count === 3 ? refused("no grant") : { exec: `exec_${count}`, state: "running" } : {});
  await git.act("fetch");
  expect(count).toBe(32);
  await git.send("plugin.exec_done", end(2, { timed_out: true }));
  await git.send("plugin.exec_done", end(1, { cancelled: true }));
  const next = await worker(fetchAll, c => c.type === "state.get" ? page : {}, git.data);
  expect(next.of("plugin.exec")).toEqual([]);
  await pane(fetchAll, next.data, async () => ({ end: "refused", ...refused("turned off") }));
  expect(said()).toMatch(/cancelled[\s\S]*timed out[\s\S]*no grant[\s\S]*interrupted/i);
  expect(said()).not.toMatch(/fetching/i);
  press("fetch-all");
  await settle();
  expect(said()).toContain("turned off");
  expect(last(button("fetch-all"), "label")).toBe("Fetch all");
  await next.act("fetch");
  expect(next.of("notice.post")[0].title).toContain("No project");
});

test("the five plugin packages have only JavaScript and ask only for their work", () => {
  for (const [id, capabilities] of Object.entries({ [bell]: ["display", "read_state"], [finished]: ["display", "read_state", "focus"], [fetchAll]: ["display", "read_state", "exec"], [trees]: ["display", "read_state", "focus", "run_process"], "lazygit-pane": ["exec"] })) {
    const { api, id: name, capabilities: caps, panes, open, actions } = manifest(id);
    expect([name, api, caps.sort()]).toEqual([id, 1, capabilities.sort()]);
    const files = readdirSync(`${root}/${id}`, { recursive: true }).filter(file => /\./.test(file)).sort();
    expect(files).toEqual(id === "lazygit-pane" ? ["plugin.toml"] : ["plugin.toml", "ui/main.js", "worker/main.js"]);
    if (open) expect(actions.map(a => `action:${a.id}`)).toContain(open);
    if (id !== "lazygit-pane") expect(panes).toMatchObject([{ kind: "panel", entry: "ui/main.js", placement: "split" }]);
  }
});

for (const id of [bell, finished, fetchAll, trees]) test(`${id} draws over an empty store and watches only its data`, async () => {
  const file = `${root}/${id}/ui/main.js`;
  expect(lint(read(file), file)).toEqual([]);
  await pane(id);
  expect(draw().length).toBeGreaterThan(0);
  expect(change({ views: { jobs: { unread: 4 } } })).toBe(0);
});

const session = (i: number, title: string, mark: string) => ({ session: `ses_${i}`, title, mark, unseen: mark === "unseen" });
const atlas = { role: "atlas", session: "ses_9" };
const home = session(9, "Home", "waiting");

test("bell shows waits now, rings once per tab at 300 s despite a new reason and clears on progress or missed exit", async () => {
  let tabs: any[] = [];
  const answer = (c: any) => c.type === "state.get" ? { ...page, tabs, sessions: [session(1, "Run", "waiting"), session(2, "Ask", "question"), home], agents: [atlas] } : {};
  const w = await worker(bell, answer);
  tabs = [1, 2, 9].map(i => ({ tab: `tab_${i}`, session: `ses_${i}`, mark: i === 2 ? "question" : "waiting" }));
  await w.send("tab.changed", { ...tabs[0], to: "waiting", waits_for: "permission" });
  await pane(bell, w.data);
  expect(named("Badge")[0].args[0]).toBe("2 blocked");
  expect(named("StatusPill").map(p => p.args[1])).toEqual(["Waiting", "Question"]);
  expect(said()).not.toContain("Home");
  tabs[0].mark = "question";
  await w.send("tab.changed", { ...tabs[0], to: "question", waits_for: "question", at: 300999 });
  expect(w.of("notice.post")).toHaveLength(0);
  await w.send("core.tick", { at: 301000 });
  await w.send("core.tick", { at: 401000 });
  expect(w.of("notice.post").map(c => c.session)).toEqual(["ses_1", "ses_2"]);
  expect(w.of("notice.post")[0]).toMatchObject({ title: expect.stringContaining("question"), kind: "waiting" });
  expect(w.of("plugin.bar_set")).toHaveLength(2);
  const again = await worker(bell, answer, w.data);
  expect(again.of("plugin.bar_set")).toHaveLength(2); // bars, unlike waits, belong to just one run
  tabs.splice(1, 1);
  await again.send("missed");
  await again.send("core.tick", { at: 501000 });
  expect(again.of("notice.post")).toEqual([]);
  tabs[0].mark = "working";
  await again.send("tab.changed", { ...tabs[0], to: "working" });
  expect(again.of("plugin.bar_remove").map(c => c.on.session)).toEqual(["ses_2", "ses_1"]);
});

test("a missed wait cannot ring after exit and refused notices and bars are quiet", async () => {
  const tab = { tab: "tab_3", session: "ses_3", mark: "waiting" };
  let tabs: any[] = [];
  const w = await worker(bell, c => c.type === "state.get" ? { ...page, sessions: [session(3, "Review", "waiting")], tabs } : refused("too many"));
  tabs = [tab];
  await w.send("tab.changed", { ...tab, to: "waiting" });
  tabs = [];
  await w.send("missed");
  await w.send("core.tick", { at: 301000 });
  expect(w.of("notice.post")).toEqual([]);
  tabs = [tab];
  await w.send("tab.changed", { ...tab, to: "waiting", at: 400000 });
  await w.send("core.tick", { at: 700000 });
  expect(w.logs.join(" ").match(/too many/g)).toHaveLength(2);
  tabs = [];
  await w.send("tab.exited", tab);
  expect(w.of("plugin.bar_remove")).toHaveLength(1);
});

test("finished puts waits first and unseen newest first, with stable clicks, latest and refusal", async () => {
  const sessions = [session(1, "Ask", "question"), session(2, "Docs", "unseen"), session(3, "", "unseen"), session(4, "Read", "quiet"), home];
  const w = await worker(finished, c => c.type === "state.get" ? c.after ? { ...page, agents: [atlas] } : { ...page, sessions, after: "agents" } : {});
  for (const i of [3, 2, 1, 3]) await w.send("turn.finished", { session: `ses_${i}` });
  const restarted = await worker(finished, c => c.type === "state.get" ? { ...page, sessions, agents: [atlas] } : {}, structuredClone(w.data));
  await restarted.act("jump_latest");
  expect(restarted.of("session.focus")[0].session).toBe("ses_3");
  let off = true;
  const asked = await pane(finished, w.data, async id => {
    if (off) return { end: "refused", ...refused("off now") };
    await w.act(id);
    return { end: "done" };
  });
  expect(named("Section").map(s => [s.args[0], last(s, "count")])).toEqual([["Waiting for you", 1], ["Finished", 2]]);
  expect(named("Row").map(r => last(r, "label")).filter(Boolean)).toEqual(["Go to Ask", "Go to Session ses_3", "Go to Docs"]);
  const docs = last(named("Row").find(r => last(r, "label") === "Go to Docs"), "on_click");
  docs({}, cx);
  expect(asked).toHaveLength(1);
  await settle();
  expect(said()).toContain("off now");
  off = false;
  await w.act("jump_latest");
  sessions[2].unseen = false;
  await w.send("session.focused", { session: "ses_3" });
  docs({}, cx);
  await settle();
  expect(w.of("session.focus").map(c => c.session)).toEqual(["ses_3", "ses_2"]);
  const old = w.send("turn.finished", { session: "ses_2" });
  sessions.splice(1, 1);
  await w.send("session.closed", { session: "ses_2" });
  await old;
  change(state(finished, w.data));
  expect(said()).not.toMatch(/Docs|ses_3/);
  docs({}, cx);
  await settle();
  expect(w.of("session.focus")).toHaveLength(2);
  sessions.length = 0;
  await w.send("missed");
  change(state(finished, w.data));
  expect(named("Section")).toHaveLength(0);
});

const project = { ...page, projects: [repo(1), repo(2)], project: "prj_1" };
const list = Array.from({ length: 70 }, (_, i) => ({ path: `/r/${"long/".repeat(100)}${i}`, git: { branch: `b${i}` } }));

test("worktree click distinguishes loading, numbers 64 eligible choices, and rechecks the full path in the original project", async () => {
  let loading = true;
  const checkouts = [{ path: "/gone", git: { missing: true } }, { path: "/bare", git: { bare: true } }, ...list];
  const w = await worker(trees, c => {
    if (c.type === "state.get") return project;
    if (c.type === "worktree.list") return { loading, worktrees: checkouts };
    if (c.type === "plugin.prompt") return { accepted: true, value: c.items[62] };
    if (c.type === "worktree.session") return { session: "ses_12" };
  });
  const asked = await pane(trees, w.data, async id => { await w.act(id); return { end: "done" }; });
  expect(said()).toContain("Loading worktrees");
  press("new-session");
  expect(asked).toEqual(["new_session"]);
  await settle();
  expect(w.of("plugin.prompt")).toEqual([]);
  loading = false;
  press("new-session");
  await settle();
  change(state(trees, w.data));
  expect(said()).toContain("b62");
  expect(said()).not.toMatch(/gone|bare/);
  const { items } = w.of("plugin.prompt")[0];
  expect(new Set(items).size).toBe(64);
  expect(items[62]).toMatch(/^63\. b62/);
  expect(items[62].length).toBeLessThan(list[62].path.length);
  expect(w.of("worktree.session")).toEqual([{ type: "worktree.session", project: project.project, path: list[62].path }]);
  expect(w.of("session.focus")).toEqual([{ type: "session.focus", session: "ses_12" }]);
});

for (const problem of ["cancel", "changed", "gone", "refused", "uncertain"]) test(`worktree: ${problem} never focuses or retries`, async () => {
  let picked = false;
  const w = await worker(trees, c => {
    if (c.type === "state.get") return picked && problem === "changed" ? { ...project, project: "prj_2" } : project;
    if (c.type === "worktree.list") return { worktrees: picked && problem === "gone" ? [] : list };
    if (c.type === "plugin.prompt") {
      picked = true;
      return { accepted: problem !== "cancel", value: c.items[0] };
    }
    if (c.type === "worktree.session") return refused(problem, problem === "uncertain" ? "interrupted" : "not_allowed");
  });
  await w.act("new_session");
  expect(picked).toBe(true);
  expect(w.of("session.focus")).toEqual([]);
  const attempted = ["refused", "uncertain"].includes(problem);
  expect(w.of("worktree.session")).toHaveLength(attempted ? 1 : 0);
  if (attempted) expect(w.of("plugin.bar_set").at(-1).bar).toMatchObject({ text: expect.stringContaining(problem), tone: "danger" });
});

test("worktree accepts a path in action args only after checking membership, with no prompt", async () => {
  const w = await worker(trees, c => c.type === "state.get" ? project : c.type === "worktree.list" ? { worktrees: list } : { session: "ses_4" });
  for (const path of ["/outside", list[1].path]) await w.act("new_session", { path });
  expect(w.of("plugin.prompt")).toEqual([]);
  expect(w.of("worktree.session")).toEqual([{ type: "worktree.session", path: list[1].path, project: "prj_1" }]);
  expect(w.of("session.focus")[0].session).toBe("ses_4");
});

test("fetch releases the button when dispatch loses its answer", async () => {
  await pane(fetchAll, {}, async () => { throw Error("window closed"); });
  press("fetch-all");
  await settle();
  expect(last(button("fetch-all"), "label")).toBe("Fetch all");
  expect(said()).toContain("window closed");
});

test("finished never reuses a slot for another session and the latest still works when full", async () => {
  const sessions = [session(1, "First", "unseen")];
  const w = await worker(finished, c => c.type === "state.get" ? { ...page, sessions } : {});
  await pane(finished, w.data, async id => { await w.act(id); return { end: "done" }; });
  const oldClick = last(named("Row")[0], "on_click");
  sessions.splice(0, 1, ...Array.from({ length: 48 }, (_, i) => session(i + 2, `Later ${i}`, "unseen")));
  await w.send("session.closed", { session: "ses_1" });
  await w.send("turn.finished", { session: "ses_49" });
  oldClick({}, cx);
  await settle();
  expect(w.of("session.focus")).toEqual([]);
  change(state(finished, w.data));
  press("jump_latest");
  await settle();
  expect(w.of("session.focus")).toEqual([{ type: "session.focus", session: "ses_49" }]);
});

test("worktree list refusal explains the problem without offering stale choices", async () => {
  let denied = false;
  const w = await worker(trees, c => c.type === "state.get" ? project : c.type === "worktree.list" ? denied ? refused("Not a repository") : { worktrees: list } : {});
  denied = true;
  await w.act("new_session");
  await pane(trees, w.data);
  expect(said()).toContain("Not a repository");
  expect(said()).not.toContain("b62");
  expect(w.of("plugin.prompt")).toEqual([]);
  expect(w.of("plugin.bar_set").at(-1).bar).toMatchObject({ text: "Not a repository", tone: "danger" });
});
