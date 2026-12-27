// The example mods, their workers and their panes. (What runs them: examples.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { existsSync, readdirSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { all, COMPONENTS, last, load } from "./load";
import { asked, begin, button, change, COMMANDS, cx, draw, elements, EXAMPLES, files, make, manifest, named, press, read, REPO, rig, said, settle, shown, start, views, watch, worker } from "./examples";
beforeEach(begin);

// ---- the example mods ----

/** What a manifest's sections may have (`mod_action_key`, `mod_pane_key`, `mod_link_key`, src/core/mod_host.odin). */
const SECTIONS: Record<string, string[]> = {
  actions: ["id", "label", "shortcut", "description", "handler"],
  events: ["match"],
  panes: ["id", "title", "entry", "command", "args", "cwd", "kind", "placement"],
  link_handlers: ["id", "pattern", "action", "pane"],
};
const TOP = ["id", "version", "api", "name", "description", "created_by", "claim", "metric", "baseline_metric", "enabled", "icon", "open", "capabilities"];
const SCRIPTED = ["blocked-permission-bell", "finished-sessions-panel", "git-fetch-all", "worktree-session"];
const IDS = [...SCRIPTED, "lazygit-pane"].sort();
describe("the example mods", () => {
  test("are held to the old core's table, which was read whole", () => {
    expect(COMMANDS.size).toBe([...read(`${REPO}src/core/command_table.odin`).matchAll(/^\t\{type = "/gm)].length);
  });

  test("are these five, and none has Lua left", () => {
    expect(readdirSync(EXAMPLES).sort()).toEqual(IDS);
    for (const id of SCRIPTED) expect(files(id)).toEqual(["mod.toml", "ui/main.js", "worker/main.js"]);
    expect(files("lazygit-pane")).toEqual(["mod.toml"]);
  });

  for (const id of IDS) {
    test(`${id}'s manifest has what the core reads, and asks for what it uses`, () => {
      const { capabilities, ...given } = manifest(id);
      expect([given.id, given.api]).toEqual([id, 1]);
      expect(Object.keys(given).filter((key) => !TOP.includes(key) && !(key in SECTIONS))).toEqual([]);
      for (const [section, keys] of Object.entries(SECTIONS)) for (const one of given[section] ?? []) expect(Object.keys(one).filter((key) => !keys.includes(key))).toEqual([]);
      if (given.events) expect(capabilities).toContain("read_state");
      for (const pane of given.panes) {
        expect(["split", "tab", "modal"]).toContain(pane.placement);
        expect(capabilities).toContain(pane.kind === "gpui" ? "display" : "exec");
        if (pane.kind === "gpui") expect(existsSync(`${EXAMPLES}/${id}/${pane.entry}`)).toBe(true);
      }
      for (const link of given.link_handlers ?? []) expect([...(given.actions ?? []), ...given.panes].map((one: any) => one.id)).toContain(link.action ?? link.pane);
      if (given.open?.startsWith("action:")) expect(given.actions.map((one: any) => one.id)).toContain(given.open.slice(7));
    });
  }

  // The manifest alone: no window here clicks a link, nor opens the pane of one. That the core's parser
  // takes the file is mod_dogfood_examples_parse_and_validate's (mod_surfaces_test.odin).
  test("lazygit-pane's manifest names lazygit, and its link pattern matches commit hashes of 7 to 40 digits", () => {
    const { panes, link_handlers } = manifest("lazygit-pane");
    expect(panes).toMatchObject([{ kind: "command", command: "lazygit" }]);
    expect(link_handlers).toHaveLength(1);
    const found = (text: string) => new RegExp(link_handlers[0].pattern).exec(text)?.[0];
    const sha = "0a1b2c3d4e".repeat(4);
    for (let digits = 1; digits <= 41; digits++) {
      const hash = `${sha}5`.slice(0, digits);
      expect([digits, found(`see ${hash}.`)]).toEqual([digits, digits >= 7 && digits <= 40 ? hash : undefined]);
    }
    expect(found("a word, defacedly")).toBeUndefined();
    // what the core refuses in a pattern, as the window's engine has neither
    expect(link_handlers[0].pattern).not.toMatch(/\(\?<?[=!]|\\[1-9k]/);
  });
});

describe("the examples' workers", () => {
  test("the bell rings once after 5 minutes, and its bar goes when the tab goes on", async () => {
    const bell = await worker("blocked-permission-bell");
    const status = (to: string, ts_unix: number) => bell.send("tab.status_changed", { tab_id: 10, session_id: 5, to, reason: "permission", ts_unix });
    await status("permission", 1000);
    await bell.send("core.tick", { ts_unix: 1299 });
    expect(bell.calls).toEqual([]);
    await bell.send("core.tick", { ts_unix: 1300 });
    await bell.send("core.tick", { ts_unix: 1360 });
    expect(bell.of("notify_post")).toEqual([{ type: "notify_post", title: "Tab 10 blocked (permission) for 5m", kind: "waiting", session_id: 5 }]);
    expect(bell.of("bar.set")).toHaveLength(1);
    await status("working", 1400);
    expect(bell.of("bar.remove")).toEqual([{ type: "bar.remove", bar_id: "blocked_10", session_id: 5 }]);
    // one that never rang has no bar to take away
    await status("question", 2000);
    await bell.send("tab.exited", { tab_id: 10 });
    expect(bell.of("bar.remove")).toHaveLength(1);
  });

  test("a refused notice is no error of the mod's", async () => {
    const bell = await worker("blocked-permission-bell", () => ({ ok: false, error: "rate limit exceeded" }));
    await bell.send("tab.status_changed", { tab_id: 1, to: "waiting", ts_unix: 1 });
    await bell.send("core.tick", { ts_unix: 900 });
    expect(bell.logs).toEqual(["bar.set: rate limit exceeded", "notify_post: rate limit exceeded"]);
  });

  test("finished sessions are listed newest first by name, and one that was looked at goes", async () => {
    const panel = await worker("finished-sessions-panel", ({ type }) => (type === "get_state" ? { data: { open_sessions: [{ id: 12, title: "Fix tests" }] } } : {}));
    const labels = () => panel.of("mod_panel_set").at(-1).buttons.map((one: any) => one.label);
    await panel.send("turn.finished", { session_id: 12 });
    await panel.send("turn.finished", { session_id: 13 });
    expect(labels()).toEqual(["Session #13", "Fix tests"]);
    await panel.send("session.focused", { session_id: 13 });
    expect(labels()).toEqual(["Fix tests"]);
    await panel.act("jump_12"); // the panel's button, and the pane's row
    expect(panel.of("focus_session")).toEqual([{ type: "focus_session", session: 12 }]);
    expect(panel.of("mod_panel_remove")).toHaveLength(1);
    await panel.send("turn.finished", { session_id: 13 });
    await panel.act("jump_latest");
    expect(panel.of("focus_session").at(-1).session).toBe(13);
  });

  test("a fetch runs in each local repository, once at a time, and the bell says how it went", async () => {
    let next = 0;
    const projects = [{ cwd: "/r/a", name: "Alpha", repo: true }, { cwd: "/notes", label: "notes" }, { cwd: "/r/b", label: "b", repo: true }, { cwd: "/r/gone", repo: true, missing: true }, { cwd: "/far", repo: true, machine: "mini" }];
    const git = await worker("git-fetch-all", ({ type }) => (type === "get_state" ? { data: { projects } } : type === "mod_exec" ? { data: { exec_id: ++next } } : {}));
    const table = () => git.of("mod_panel_set").at(-1);
    await git.act("git_fetch_all");
    await git.act("git_fetch_all");
    expect(git.of("mod_exec").map((one) => one.argv)).toEqual([["git", "-C", "/r/a", "fetch", "--all", "--prune"], ["git", "-C", "/r/b", "fetch", "--all", "--prune"]]);
    expect(git.logs).toEqual(["still fetching"]);
    expect(table().title).toBe("Git fetch: 2 running");
    await git.send("mod.exec.done", { exec_id: 2, code: 128, stderr: "\nfatal: no remote\nmore" });
    await git.send("mod.exec.done", { exec_id: 1, code: 0 });
    expect(table()).toMatchObject({ title: "Git fetch: done", rows: [["Alpha", "fetched"], ["b", "failed: fatal: no remote"]] });
    expect(git.of("notify_post")).toEqual([{ type: "notify_post", title: "Fetched 1 of 2 projects. b failed: fatal: no remote", kind: "error" }]);
    await git.act("git_fetch_all");
    expect(git.of("mod_exec")).toHaveLength(4);
  });

  // `mod_ui_prompt` is answered here by the test: no window of today draws the question
  test("a session opens in the worktree that a mocked prompt picked, though its label was cut", async () => {
    const worktrees = [...Array(70)].map((_, i) => ({ path: `/r/${"long/".repeat(50)}${i}`, branch: `b${i}` }));
    let loading = true;
    const made = await worker("worktree-session", ({ type, items }) =>
      type === "get_state" ? { data: { selected_project: 1, projects: [{ id: 1, cwd: "/r" }] } }
      : type === "list_worktrees" ? { data: { loading, worktrees } }
      : type === "mod_ui_prompt" ? { data: { ok: true, value: items[62].slice(0, 200) } }
      : type === "worktree_session" ? { created_id: 77 }
      : {});
    await made.act("new_worktree_session");
    expect(made.of("bar.set")[0].text).toContain("Loading worktrees");
    expect(made.of("mod_ui_prompt")).toEqual([]);
    loading = false;
    await made.act("new_worktree_session");
    expect(made.of("mod_ui_prompt")[0].items).toHaveLength(64);
    expect(made.of("worktree_session")).toEqual([{ type: "worktree_session", project_id: 1, path: worktrees[62].path }]);
    expect(made.of("focus_session")).toEqual([{ type: "focus_session", session: 77 }]);
  });

  // the event is made here: `mod.action` has no field for either yet, so no pane or command line sends one
  for (const name of ["path", "worktree"]) {
    test(`a session opens in the worktree the event names as its ${name}, and nothing is asked`, async () => {
      const made = await worker("worktree-session", ({ type }) => (type === "get_state" ? { data: { selected_project: 1 } } : type === "worktree_session" ? { created_id: 78 } : {}));
      await made.act("new_worktree_session", { [name]: "/r-x" });
      expect(made.calls.slice(1)).toEqual([
        { type: "worktree_session", project_id: 1, path: "/r-x" },
        { type: "focus_session", session: 78 },
        { type: "bar.remove", bar_id: "wt_status", session_id: 0 },
      ]);
    });
  }

  test("a refusal is said in the hint, and is no error of the mod's", async () => {
    const made = await worker("worktree-session", ({ type }) => (type === "get_state" ? { data: { selected_project: 1 } } : type === "list_worktrees" ? { ok: false, error: "not a repository" } : {}));
    await made.act("new_worktree_session");
    expect(made.of("bar.set")).toEqual([{ type: "bar.set", session_id: 0, bar_id: "wt_status", text: "list_worktrees: not a repository", tone: "error" }]);
  });
});

/** What a mod's pane gets (AGENTS.md, "Mods"): no commands, dialogs, page shells, selects or tooltips. */
const FOR_MODS = COMPONENTS.filter((name) => !/Modal$|Sheet$|Shell$|Page$|^(CommandPalette|Select|Tooltip)$/.test(name));
let reply: any = { ok: true };
const MOD: Record<string, any> = {
  "gpui-kit": { View: class {} },
  "deckhand-ui": make(FOR_MODS, elements(["tooltip", "on_mouse_down_out", "on_drop"])),
  deckhand: { watch, store: { getState: () => views }, action: async (id: string) => (asked.push(id), reply) },
};

describe("the examples' panes", () => {
  const pane = async (id: string, slices: any = {}) => {
    rig.asked = [];
    reply = { ok: true };
    start((await load(MOD, `${EXAMPLES}/${id}/ui/main.js`))[0].default, slices);
  };
  const OPEN = [{ id: 1, title: "Port it", waiting: true }, { id: 2, title: "Ask me", question: true }, { id: 3, title: "Docs", done: true, unseen: true }, { id: 4, title: "Seen", done: true }, { id: 5, title: "Atlas", waiting: true, home: true }];

  for (const id of SCRIPTED) {
    test(`${id} keeps to the kit and draws over an empty store`, async () => {
      expect(lint(read(`${EXAMPLES}/${id}/ui/main.js`), `${id}/ui/main.js`)).toEqual([]);
      await pane(id, { sessions: { open: undefined }, notifications: {} });
      expect(draw().length).toBeGreaterThan(0);
      expect(change({ jobs: { unread: 4 }, sessions: { current: 2 } })).toBe(0);
    });
  }

  test("the bell's lists who waits", async () => {
    await pane("blocked-permission-bell", { sessions: { open: OPEN } });
    expect(named("Badge")[0].args[0]).toBe("2 blocked");
    expect(named("StatusPill").map((one) => one.args[1])).toEqual(["Waiting", "Question"]);
  });

  test("a finished session is a click away, and a refusal is said", async () => {
    await pane("finished-sessions-panel", { sessions: { open: OPEN } });
    expect(named("Section").map((one) => [one.args[0], last(one, "count")])).toEqual([["Waiting for you", 2], ["Finished", 1]]);
    reply = { ok: false, error: "the mod is off" };
    last(named("Row").find((one) => last(one, "label") === "Go to Docs"), "on_click")({}, cx);
    expect(asked).toEqual(["jump_3"]);
    await settle();
    expect(said()).toContain("the mod is off");
  });

  test("a fetch is asked for at once, and its notices are the results", async () => {
    await pane("git-fetch-all", { notifications: { items: [{ title: "[mod:other] Fetched", kind: "finished" }] } });
    press("fetch-all");
    expect(asked).toEqual(["git_fetch_all"]);
    expect(last(button("fetch-all"), "label")).toBe("Fetching…");
    change({ notifications: { items: [{ title: "[mod:git-fetch-all] Fetched 2 of 2 projects", kind: "finished" }] } });
    expect(last(button("fetch-all"), "label")).toBe("Fetch all");
    expect(said()).toContain("\nFetched 2 of 2 projects");
  });

  const FETCHED = (id: number) => ({ id, title: "[mod:git-fetch-all] Fetched 2 of 2 projects", kind: "finished" });
  const label = () => last(shown.find((one) => one.args[0] === "fetch-all"), "label");

  test("a fetch whose notice the bell does not keep does not go on for ever", async () => {
    await pane("git-fetch-all", { notifications: { items: [] } });
    for (const [answered, refused] of [[{ ok: true }, false], [{ ok: false, error: "the mod is off" }, true]] as const) {
      reply = answered;
      press("fetch-all");
      expect(last(button("fetch-all"), "label")).toBe("Fetching…");
      await settle();
      expect(label()).toBe("Fetch all");
      expect(said().includes("the mod is off")).toBe(refused);
    }
    reply = Promise.reject(new Error("the window closed"));
    press("fetch-all");
    await settle();
    expect(label()).toBe("Fetch all");
    expect(said()).toContain("the window closed");
  });

  test("the same words again are another result, also when as many are shown", async () => {
    const items = [6, 5, 4, 3, 2].map(FETCHED);
    await pane("git-fetch-all", { notifications: { items } });
    reply = new Promise(() => {}); // the notice alone ends it
    press("fetch-all");
    expect(last(button("fetch-all"), "label")).toBe("Fetching…");
    expect(change({ notifications: { items: items.map((one) => ({ ...one, read: true })) } })).toBe(0);
    expect(change({ notifications: { items: [FETCHED(7), ...items] } })).toBe(1);
    await settle();
    expect(label()).toBe("Fetch all");
    expect(shown.filter((one) => one.component === "StatusPill")).toHaveLength(5);
  });

  test("the worktrees are listed, and the button asks the worker", async () => {
    await pane("worktree-session", { files: { worktrees: [{ path: "/r", branch: "main", main: true, current: true }, { path: "/r-x", branch: "x" }, { path: "/gone", missing: true }] } });
    expect(named("Text").map((one) => one.args[0])).toEqual(["main", "/r", "x", "/r-x"]);
    press("new-session");
    expect(asked).toEqual(["new_worktree_session"]);
  });
});
