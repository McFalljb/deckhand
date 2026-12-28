// The inspector, the update bar and the status bar against a `deckhand-ui` that writes down what it is told, and a
// store whose watchers are counted: what is drawn of the views, which commands the controls send,
// and which changes draw again. The real runtime loads them in `cargo test -p deckhand-shell`.

import { beforeEach, describe, expect, test } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { Background, all, load } from "./load";

const ROOT = new URL("..", import.meta.url).pathname;
const REPO = `${ROOT}../../`;
const PANELS = ["inspector", "update_bar", "status_bar"];
const read = (path: string) => readFileSync(path, "utf8");
const DECLARED = read(`${ROOT}types/deckhand-ui.d.ts`);
const API = read(`${ROOT}types/deckhand.d.ts`);
const COMPONENTS = [...DECLARED.matchAll(/export const (\w+): \{ new\(/g)].map(([, name]) => name);

type Call = { name: string; args: any[] };
type Drawn = { component: string; args: any[]; calls: Call[] };

/**
 * The icons of the library's that the panels use, each one of `default-icons.txt` of gpui-kit-assets:
 * the window has only those built in, and draws nothing for another name.
 */
const LIBRARY_ICONS = ["arrow-down", "arrow-right", "bell", "book-open", "bot", "check", "chevron-down", "chevron-right", "circle-check", "circle-x", "close", "copy", "external-link", "eye", "file-text", "folder-open", "inbox", "layout-dashboard", "list-checks", "network", "panel-right", "refresh-cw", "replace", "square", "triangle-alert", "users"];
const OWN_ICONS = readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", ""));
const badIcons = new Set<string>();

/** A handler as the window calls it: a promise from one is refused. */
const handler = (name: string, given: any) => (...args: any[]) => {
  // (the status bar's "Reconnect" still gives one)
  if (given(...args) instanceof Promise && panel instanceof Inspector) throw new Error(`${name} answers a promise`);
};

/** An element: every method is written down and gives it back; `when` runs its branch, as the real one. */
function element(component: string, args: any[]): any {
  const drawn: Drawn = { component, args, calls: [] };
  const icon = (name: string) => void ([...LIBRARY_ICONS, ...OWN_ICONS].includes(name) || badIcons.add(name));
  if (component === "Icon") icon(args[0]);
  if (component === "IconButton") icon(args[1]);
  const self: any = new Proxy({}, {
    get: (_, name) =>
      name === "drawn" ? drawn : (...given: any[]) => {
        drawn.calls.push({ name: String(name), args: given.map((one) => (String(name).startsWith("on_") ? handler(String(name), one) : one)) });
        if (name === "icon") icon(given[0]);
        if (name === "when" && given[0]) given[1](self);
        return self;
      },
  });
  return self;
}

function input() {
  let text = "";
  const heard: Record<string, (event: any, cx: any) => void> = {};
  return { value: () => text, set_value: (value: string) => void (text = value), focus: () => {}, on: (event: string, handler: any) => void (heard[event] = handler), submit: () => heard.submit({}, cx) };
}

/** A dialog's state: `commit` and `close` say so to nobody, as nothing here draws it. */
function overlay() {
  let open = false;
  return { is_open: () => open, open: () => void (open = true), close: () => void (open = false), commit: () => void (open = false), set_dirty() {} };
}

let views: any;
let told: { what: string; args: any[] }[] = [];
let answer: any = { ok: true };
let watchers: { select: any; equal: any; value: any }[] = [];
let listeners: { select: any; hear: any; value: any }[] = [];
let spawned: Promise<void>[] = [];
const tell = (what: string, result?: () => any) => (...args: any[]) => (told.push({ what, args }), result?.());
const cx: any = { notify() {}, spawn: (work: any) => void spawned.push(work(cx)), theme: () => ({ colors: { border: "border", primary: "primary", surface: "surface" } }) };

const make = (names: string[], of: (name: string, args: any[]) => any) => Object.fromEntries(names.map((name) => [name, { new: (...args: any[]) => of(name, args) }]));
const MODULES: Record<string, any> = {
  "gpui-kit": { Background, View: class {}, div: () => element("div", []) },
  "deckhand-ui": { ...make(COMPONENTS, element), ...make(["InputState", "TextAreaState"], input), ...make(["OverlayState"], overlay) },
  deckhand: {
    ...make(["ModSlot"], element),
    setUi: (partial: any) => (told.push({ what: "setUi", args: [partial] }), void change({ ui: partial })),
    store: {
      getState: () => views,
      subscribeWithSelector: (select: any, hear: any) => void listeners.push({ select, hear, value: select(views) }),
    },
    toast: tell("toast"),
    run: tell("run"),
    command: tell("command", () => Promise.resolve(answer)),
    watch(select: any, equal = Object.is) {
      const watcher = { select, equal, value: select(views) };
      watchers.push(watcher);
      return watcher;
    },
  },
};

// (Rail: the agent sidebar while it is shut)
const [{ default: Inspector }, { default: UpdateBar }, { default: StatusBar }, Rail] = await load(MODULES, "panels/inspector/main.js", "panels/update_bar/main.js", "panels/status_bar/main.js", "panels/work/rail.js");

/** The views change as deltas do: only the slices given are new. True when the panel would draw again. */
function change(slices: any): boolean {
  views = { ...views };
  for (const [name, slice] of Object.entries<any>(slices)) views[name] = { ...views[name], ...slice };
  for (const one of listeners) {
    const value = one.select(views);
    if (Object.is(one.value, value)) continue;
    one.value = value;
    one.hear(value);
  }
  return watchers.filter((one) => {
    const next = one.select(views);
    const same = one.equal(one.value, next);
    if (!same) one.value = next;
    return !same;
  }).length > 0;
}

let panel: any;
function open(Panel: any, slices: any = {}) {
  [watchers, listeners] = [[], []];
  change(slices);
  panel = new Panel();
  panel.init(undefined, cx);
}

const draw = () => all(panel.render(cx));
const last = (one: Drawn, method: string) => one?.calls.findLast((call) => call.name === method)?.args[0];
const named = (component: string) => draw().filter((one) => one.component === component);
/** Everything that is said: texts, titles, labels, pills. */
const said = () => draw().flatMap((one) => [...one.args, ...one.calls.flatMap((call) => call.args)]).filter((value) => typeof value === "string");
const controlId = (one: Drawn) => one.component === "Row" ? last(one, "id") : ["Button", "IconButton", "Switch", "Checkbox", "Tabs", "ScrollArea", "ModSlot"].includes(one.component) ? one.args[0] : undefined;
const control = (id: string) => draw().find((one) => controlId(one) === id)!;
const ids = () => draw().map(controlId).filter(Boolean);
const settle = async () => void (await Promise.all(spawned.splice(0)));

/** Presses a control that can be pressed, and gives what that did. */
async function press(id: string) {
  const one = control(id);
  if (!one) throw new Error(`no control ${id} among ${ids().join(", ")}`);
  expect([id, last(one, "disabled") ?? false]).toEqual([id, false]);
  told = [];
  last(one, "on_click")({}, cx);
  await settle();
  return told;
}
/** The one command a press sends. */
async function sends(id: string) {
  const commands = (await press(id)).filter(({ what }) => what === "command");
  expect(commands).toHaveLength(1);
  return commands[0].args[0];
}
const ran = async (id: string) => (await press(id)).filter(({ what }) => what === "run").map(({ args }) => args[0]);
async function write(id: string, text: string) {
  await press(id);
  told = [];
  panel.field.set_value(text);
  panel.field.submit();
  await settle();
  return told.find(({ what }) => what === "command")?.args[0];
}

const SESSION = { id: 7, title: "Fix the parser", project: "p1", harness: "claude", cwd: "/work/app-fix", tabs: 2, active_tab: 70, unseen: true };
const TABS = [
  { id: 70, session: 7, kind: "claude", title: "Claude", status: "running", unseen: true, harness: "claude", model: "opus" },
  { id: 80, session: 8, kind: "pi", title: "pi", status: "running", harness: "pi" },
];
const AGENT = { session: 7, tab: 70, harness: "claude", model: "opus-5", state: "idle", status: "running" };

beforeEach(() => {
  told = [];
  spawned = [];
  answer = { ok: true };
  views = Object.fromEntries(["workspaces", "sessions", "tabs", "agents", "files", "usage", "settings", "desk", "navigation", "atlas", "mods", "notifications", "attention", "ui"].map((name) => [name, {}]));
  change({
    workspaces: { items: [{ id: "p1", label: "App" }] },
    sessions: { open: [SESSION, { id: 8, title: "Review", project: "p1" }] },
    desk: { current_session: 7, active_tab: 70 },
    tabs: { items: TABS },
    agents: { items: [AGENT] },
    settings: { harnesses: [{ id: "claude", version: "2.1.0" }] },
    files: { worktrees: [{ path: "/work/app-fix", branch: "fix/parser", main: false }] },
  });
});

describe("the panels' files", () => {
  const layout = JSON.parse(read(`${ROOT}layouts/main.json`));

  test("each manifest names its slot, which the layout has and draws", () => {
    for (const name of PANELS) {
      expect(JSON.parse(read(`${ROOT}panels/${name}/panel.json`))).toEqual({ slot: name, order: 0 });
      expect(layout.slots).toContain(name);
      expect(JSON.stringify(layout.root)).toContain(`{"slot":"${name}"`);
    }
  });

  for (const name of PANELS) {
    for (const file of readdirSync(`${ROOT}panels/${name}`).filter((one) => one.endsWith(".js"))) {
      test(`${name}/${file} keeps to the kit, with no exception`, () => {
        const source = read(`${ROOT}panels/${name}/${file}`);
        expect(lint(source, file)).toEqual([]);
        expect(source).not.toContain("kit-lint-allow");
      });
    }
  }

  test("every command they name is declared", () => {
    const sources = PANELS.flatMap((name) => readdirSync(`${ROOT}panels/${name}`).filter((one) => one.endsWith(".js")).map((file) => read(`${ROOT}panels/${name}/${file}`))).join("\n");
    const types = new Set([...sources.matchAll(/type: "([\w.]+)"|does\("(\w+)"/g)].map((found) => found[1] ?? found[2]));
    expect(types.size).toBeGreaterThan(5);
    expect([...types].filter((type) => !API.includes(`"${type}": {`))).toEqual([]);
    const actions = [...sources.matchAll(/\brun\("(\w+)"\)/g)].map(([, id]) => id);
    expect([...actions, "settings", "atlas_tab_chat"].filter((id) => !API.includes(`| "${id}"`))).toEqual([]);
  });
});

describe("the inspector", () => {
  test("has a way to shut it", async () => {
    open(Inspector);
    expect(await ran("inspector-close")).toEqual(["toggle_right"]);
  });

  test("takes a file that is dropped on it for nothing, so the window does not open it", () => {
    open(Inspector);
    const { drawn } = panel.render(cx);
    expect(drawn.component).toBe("div");
    expect(last(drawn, "on_drop")({ paths: ["/tmp/a.txt"] }, cx)).toBeUndefined();
  });

  test("draws before the first view, and drawing does nothing but draw", () => {
    for (const slice of Object.keys(views)) views[slice] = {};
    open(Inspector);
    expect(named("EmptyState").map((one) => one.args[0])).toEqual(["No session on screen"]);
    expect([told, listeners]).toEqual([[], []]); // a listener on the store would outlive the panel
  });

  test("what it has no use for does not draw it again", () => {
    open(Inspector);
    expect(change({ usage: { items: [1] }, files: { entries: [{ path: "a" }] }, settings: { theme: "x" }, notifications: { unread: 2 } })).toBe(false);
    // a view that comes again with the same rows, and what the session's own row says of it
    expect(change({ sessions: { open: views.sessions.open.map((row: any) => ({ ...row, working: true, title: "Other" })) }, tabs: { items: [...TABS] }, desk: { left_width: 9 } })).toBe(false);
    expect(change({ agents: { items: [{ ...AGENT, state: "error" }] } })).toBe(true);
    expect(change({ agents: { items: [...views.agents.items, { session: 8, tab: 80 }] } })).toBe(false); // another session's
  });
});

describe("the session on screen", () => {
  test("of a machine that is offline nothing is shown as if it ran", () => {
    const panels = [{ id: "todos", rows: [{ id: "1", text: "Write" }] }];
    const machines = (status: string) => open(Inspector, { workspaces: { machines: [{ no: 1, name: "Studio", status }] }, sessions: { open: [{ ...SESSION, machine: 1 }] }, agents: { items: [{ ...AGENT, panels }] } });
    machines("connected");
    expect(said()).toContain("Write");
    machines("offline");
    expect(said()).not.toContain("Write");
    expect(said().some((text) => text.startsWith("Studio is offline."))).toBe(true);
  });

  test("continues on another machine, where that can take it", async () => {
    const to = { label: "Studio", project_id: "p1", pi_session_id: "s", to_project_id: "p9", run: true, folder: "/w" };
    open(Inspector, { sessions: { open: [{ ...SESSION, handoff: [to, { label: "Old: offline" }] }] } });
    const { label, ...rest } = to;
    expect(await sends("handoff-0")).toEqual({ type: "pi_handoff", ...rest });
    expect(last(control("handoff-1"), "disabled")).toBe(true);
  });

  const item = (more: any) => ({ id: "q", rev: 2, title: "Which one?", mode: "single", status: "open", options: [{ label: "A" }, { label: "B" }], ...more });
  const asked = (more: any) => open(Inspector, { agents: { items: [{ ...AGENT, action_items: [item(more)] }] } });
  const answered = { type: "action_item_answer", tab_id: 70, item_id: "q", rev: 2 };

  test("an action item takes a choice, several, or words", async () => {
    asked({});
    expect(await sends("answer-70-q-2-1")).toEqual({ ...answered, selected: [1] });
    expect(await sends("item-tab-70-q-2")).toEqual({ type: "focus_tab", tab_id: 70 });

    asked({ mode: "multi" });
    expect(last(control("answer-70-q-2"), "disabled")).toBe(true);
    for (const i of [1, 0]) last(control(`choose-70-q-2-${i}`), "on_change")(true, cx);
    expect(await sends("answer-70-q-2")).toEqual({ ...answered, selected: [0, 1] });

    asked({ mode: "open", options: [] });
    expect(await write("write-item-70-q-2", " neither ")).toMatchObject({ ...answered, text: "neither" });
  });

  const waits = (mode: string, given: any, more: any = {}) => {
    asked({ mode, status: "answered_pending", free_text: true, ...more });
    change({ queued_answers: { "70:q:2": given } });
  };

  test("a note on a queued answer goes with what was chosen before", async () => {
    waits("multi", { selected: [0, 1], text: "" });
    expect([0, 1].map((i) => last(control(`choose-70-q-2-${i}`), "checked"))).toEqual([true, true]);
    expect(await write("write-item-70-q-2", "in that order")).toEqual({ ...answered, selected: [0, 1], text: "in that order" });
    waits("single", { selected: [1], text: "" });
    expect([0, 1].map((i) => last(control(`answer-70-q-2-${i}`), "selected"))).toEqual([false, true]);
    expect(await write("write-item-70-q-2", "for now")).toEqual({ ...answered, selected: [1], text: "for now" });
  });

  test("a choice on a queued answer goes with the note written before", async () => {
    waits("multi", { selected: [0], text: "later" });
    expect(said()).toContain("later");
    last(control("choose-70-q-2-1"), "on_change")(true, cx);
    expect(await sends("answer-70-q-2")).toEqual({ ...answered, selected: [0, 1], text: "later" });
    // what was drafted is done with: now the core says what waits
    change({ queued_answers: { "70:q:2": { selected: [1], text: "sooner" } } });
    expect([0, 1].map((i) => last(control(`choose-70-q-2-${i}`), "checked"))).toEqual([false, true]);
    waits("single", { selected: [0], text: "later" });
    expect(await sends("answer-70-q-2-1")).toEqual({ ...answered, selected: [1], text: "later" });
  });

  test("the field begins with the queued words, and keeps those of a draft", async () => {
    waits("open", { selected: [], text: "Use B" }, { options: [] });
    await press("write-item-70-q-2");
    expect(panel.field.value()).toBe("Use B");
    panel.field.set_value("Use B, please");
    await press("cancel-item-70-q-2");
    await press("write-item-70-q-2");
    expect(panel.field.value()).toBe("Use B, please");
    await press("send-item-70-q-2");
    change({ queued_answers: { "70:q:2": { selected: [], text: "Use B, please" } } });
    await press("write-item-70-q-2");
    expect(panel.field.value()).toBe("Use B, please");
    panel.field.set_value(" ");
    expect(await press("send-item-70-q-2")).toEqual([]); // nothing to say
  });

  test("a single choice and a note are one answer", async () => {
    asked({ free_text: true });
    await press("write-item-70-q-2");
    panel.field.set_value("but slowly");
    expect(await press("answer-70-q-2-0")).toEqual([]); // chosen, and sent with the note
    expect(await press("answer-70-q-2-1")).toEqual([]);
    expect([0, 1].map((i) => last(control(`answer-70-q-2-${i}`), "selected"))).toEqual([false, true]);
    expect(await sends("send-item-70-q-2")).toEqual({ ...answered, selected: [1], text: "but slowly" });
    // and the note can be taken back
    waits("single", { selected: [1], text: "but slowly" });
    expect(await write("write-item-70-q-2", "")).toEqual({ ...answered, selected: [1] });
  });

  test("a refused answer stays as it was drafted; one hidden in part is not changed here", async () => {
    waits("multi", { selected: [0], text: "" });
    last(control("choose-70-q-2-1"), "on_change")(true, cx);
    answer = { ok: false, error: "The agent changed this question" };
    await write("write-item-70-q-2", "both");
    expect(panel.field.value()).toBe("both");
    expect(last(control("choose-70-q-2-1"), "checked")).toBe(true);
    waits("multi", { selected: [0], text: "See PLAN.md", redacted: true });
    expect(["choose-70-q-2-0", "answer-70-q-2"].map((id) => last(control(id), "disabled"))).toEqual([true, true]);
    expect(ids()).not.toContain("write-item-70-q-2");
  });

  test("todos: the open ones, the others on request; a row's own actions", async () => {
    const rows = [{ head: true, text: "Todos" }, { id: "1", text: "Write", actions: [{ id: "done", label: "Mark done" }, { id: "dismiss", label: "Dismiss" }] }, { id: "2", text: "Read", badge: "done", tone: "success" }];
    open(Inspector, { desk: { allowed: { "panel.action": true } }, agents: { items: [{ ...AGENT, panels: [{ id: "todos", rows }] }] } });
    expect(said()).toContain("1/2");
    expect(named("Text").find((one) => one.args[0] === "Write")!.calls.some((call) => call.name === "wrap")).toBe(true);
    expect(named("div").map((one) => last(one, "w"))).toContain("50%"); // the bar
    expect(said()).not.toContain("Read");
    await press("all-panel-70-todos");
    expect(said()).toContain("Read");
    last(named("Row").find((one) => last(one, "label") === "Write")!, "on_click")({}, cx);
    const act = { type: "panel.action", tab_id: 70, panel: "todos", row: "1" };
    expect(await sends("row-70:todos:1:1-done")).toEqual({ ...act, action: "done" });
    expect(await sends("row-70:todos:1:1-dismiss")).toEqual({ ...act, action: "dismiss" });
    // what the core refuses from here is not offered
    change({ desk: { allowed: { "panel.action": false } } });
    expect(last(control("row-70:todos:1:1-done"), "disabled")).toBe(true);
  });

  test("a folded todo summary counts the completed tasks, not the visible lines, in both layouts", async () => {
    const rows = [{ head: true, text: "Todos 31/33" }, { text: "○ Publish" }, { text: "▸ Reviewing", tone: "accent" }, { text: "✓ Build", tone: "dim" }, { text: "✓ 30 done", tone: "dim" }];
    open(Inspector, { desk: { right_open: false }, agents: { items: [{ ...AGENT, panels: [{ id: "todos", rows }] }] } });
    expect(Rail.railOf(views)).toMatchObject({ todos: 33, done: 31 });
    expect(said()).toEqual(expect.arrayContaining(["31/33", "○ Publish", "▸ Reviewing"]));
    expect(said()).not.toContain("✓ Build");
    await press("all-panel-70-todos");
    expect(said()).toEqual(expect.arrayContaining(["✓ Build", "✓ 30 done"]));
  });

  /** Presses the row that is called `label`. */
  const pick = (label: string) => last(draw().findLast((one) => one.component === "Row" && last(one, "label") === label)!, "on_click")({}, cx);
  const modal = () => named("FormModal").find((one) => one.calls.some((call) => call.name === "submit_label" && ["Done", "Send"].includes(call.args[0])))!;

  test("the panels are those of the agent in front; of all of them, beside a shell", () => {
    const agent = (tab: number, text: string) => ({ ...AGENT, tab, panels: [{ id: "todos", rows: [{ id: "1", text }] }] });
    open(Inspector, { agents: { items: [agent(70, "Mine"), agent(71, "Other's")] } });
    expect([said().includes("Mine"), said().includes("Other's")]).toEqual([true, false]);
    change({ desk: { active_tab: 71 } });
    expect([said().includes("Mine"), said().includes("Other's")]).toEqual([false, true]);
    change({ desk: { active_tab: 72 }, tabs: { items: [...TABS, { id: 72, session: 7, kind: "shell", title: "zsh" }] } });
    expect([said().includes("Mine"), said().includes("Other's")]).toEqual([true, true]);
  });

  const stop = { id: "stop-run", label: "Stop run" };
  const RUN = { id: "a", title: "Scout", text: "Scout · 2m14s", badge: "running", chips: ["sonnet-5", "high", "3 steps", "18 tools", "168k/200k"].map((label) => ({ label })), subtitle: "Reads", task: "Read it all", output: "line 1", cost: "$0.42", actions: [stop] };
  const STEP = { id: "a1", title: "Reader", badge: "done", indent: 1, actions: [stop, { id: "open", label: "Open" }] };
  const crew = (rows: any[], more: any = {}) => open(Inspector, { agents: { items: [{ ...AGENT, harness: "pi", panels: [{ id: "subagents", rows }] }] }, desk: { allowed: { "panel.action": true } }, ...more });

  test("the crew: a run with its steps, its time, its context, and how many there are", async () => {
    crew([RUN, STEP, { id: "b", title: "Critic", badge: "waiting", chips: [{ label: "opus-5" }, { label: "196k/200k" }] }]);
    expect(said()).toEqual(expect.arrayContaining(["Crew", "1 working · 1 waiting", "Scout", "2m14s", "sonnet-5 · high thinking · 3 steps · 18 tools · $0.42", "168k / 200k", "Reader"]));
    const ink = (text: string) => last(named("Text").find((one) => one.args[0] === text)!, "ink");
    expect([ink("168k / 200k"), ink("196k / 200k")]).toEqual(["warning", "danger"]);
    expect(named("div").map((one) => last(one, "w")).filter((width) => /%$/.test(width))).toEqual(["84%", "98%"]);
    expect(ids().filter((id) => id.startsWith("all-"))).toEqual([]);
    expect(said()).not.toContain("Reads"); // the start of its prompt: its details have it
    // by its label, which a narrow card would cut off after its kind
    crew([{ id: "w", title: "deckhand.worker · Fix the list", badge: "running", chips: [{ label: "opus-5" }] }, { id: "g", title: "workflow · 2 agents", badge: "running" }, { ...STEP, title: "worker" }]);
    expect(said()).toEqual(expect.arrayContaining(["Fix the list", "worker · opus-5", "workflow · 2 agents", "worker"]));
    // Claude Code's few words for one
    open(Inspector, { agents: { items: [{ ...AGENT, harness: "claude", panels: [{ id: "crew", rows: [{ id: "c", title: "Explore", subtitle: "Find the parser", badge: "Running", context_tokens: 52_000 }] }] }] } });
    expect(said()).toEqual(expect.arrayContaining(["Explore", "Find the parser", "52k tokens"]));

    crew([1, 2, 3, 4, 5].map((n) => ({ id: `r${n}`, title: `Run ${n}`, badge: n > 3 ? "done" : "running" })));
    expect(said()).not.toContain("Run 4");
    expect(last(control("all-panel-70-subagents"), "label")).toBe("View all 5 · 2 done");
    await press("all-panel-70-subagents");
    expect(said()).toContain("Run 5");
  });

  test("a worker opens its details; the action of the whole run is on the run alone", async () => {
    crew([RUN, STEP]);
    pick("Details for Scout");
    expect(modal().args[1]).toBe("Scout");
    expect(said()).toEqual(expect.arrayContaining(["Task", "Read it all", "Latest output", "line 1", "168k of 200k tokens · 84%", "Steps"]));
    expect(ids()).toContain("detail-70:subagents:0:a-stop-run");
    pick("Details for Reader"); // its step, in the dialog
    expect(modal().args[1]).toBe("Reader");
    expect(ids().filter((id) => id.startsWith("detail-"))).toEqual(["detail-70:subagents:1:a1-open"]);
    expect(await sends("detail-70:subagents:1:a1-open")).toEqual({ type: "panel.action", tab_id: 70, panel: "subagents", row: "a1", action: "open" });
    expect(panel.details.is_open()).toBe(false);
    // it went while it was looked at
    pick("Details for Scout");
    change({ agents: { items: [{ ...AGENT, panels: [] }] } });
    expect(modal().args[1]).toBe("No longer listed");
    // and nothing is stopped from where that is refused
    crew([RUN], { desk: { allowed: {} } });
    pick("Details for Scout");
    expect(last(control("detail-70:subagents:0:a-stop-run"), "disabled")).toBe(true);
  });

  test("background shells: pi's two rows are one, and Claude Code's marks are read", () => {
    const rows = [{ id: "sh1", text: "sh1 45s · watching ready|error", tone: "accent" }, { id: "sh1", text: "npm run dev" }, { text: "● bash · cargo build" }, { text: "✓ bash · ls" }];
    open(Inspector, { agents: { items: [{ ...AGENT, panels: [{ id: "background", title: "Background shells", rows }] }] } });
    expect(said()).toEqual(expect.arrayContaining(["npm run dev", "Running · 45s · watching ready|error", "cargo build", "Running", "ls", "Done"]));
    const inks = named("Icon").filter((one) => one.args[0] === "terminal").map((one) => last(one, "ink"));
    expect(inks).toEqual(["info", "info", "success"]);
    pick("Details for npm run dev");
    expect(modal().args[1]).toBe("Background shell");
    expect(Object.fromEntries(named("KeyValueRow").map((one) => one.args))).toMatchObject({ Status: "Running", "Running for": "45s", Output: "Watching ready|error", Shell: "sh1" });
  });

  test("a shell reply has one Send action and follows its shell through reordering", async () => {
    const shell = { id: "sh1", text: "sh1 running", title: "run checks", actions: [{ id: "write", label: "Write", prompt: "Reply" }] };
    const agents = (rows: any[]) => ({ items: [{ ...AGENT, panels: [{ id: "background", title: "Background shells", rows }] }] });
    open(Inspector, { desk: { allowed: { "panel.action": true } }, agents: agents([shell]) });
    pick("Details for run checks");
    await press(ids().find((id) => id.startsWith("write-detail-"))!);
    expect(last(modal(), "submit_disabled")).toBe(true);
    panel.field.set_value("continue");
    change({ agents: agents([{ id: "sh2", text: "sh2 running" }, shell]) });
    expect([last(modal(), "submit_label"), last(modal(), "submit_disabled")]).toEqual(["Send", false]);
    expect(named("Button").filter((one) => last(one, "label") === "Send")).toHaveLength(0);
    last(modal(), "on_submit")(cx);
    await settle();
    expect(told.filter(({ what }) => what === "command").map(({ args }) => args[0])).toEqual([{ type: "panel.action", tab_id: 70, panel: "background", row: "sh1", action: "write", text: "continue" }]);
  });

  const form = () => named("FormModal").find((one) => one.calls.some((call) => call.name === "submit_label" && /Submit|answer/.test(call.args[0])))!;

  test("Answer… shows all of a question, and sends nothing before Submit", async () => {
    asked({ free_text: true, context: "Both pass.", fallback: " ", default_plan: "I keep A." });
    expect(await press("open-70-q-2")).toEqual([]);
    expect(form().args[1]).toBe("Which one?");
    expect(said()).toEqual(expect.arrayContaining(["Both pass.", "If you don't answer", "I keep A.", "Sends when idle", "1", "2"]));
    expect(last(form(), "submit_disabled")).toBe(true);
    pick("1. A");
    pick("2. B"); // one choice: the last
    expect([told, last(form(), "submit_disabled")]).toEqual([[], false]);
    panel.answer.text.set_value("but slowly");
    last(form(), "on_submit")(cx);
    await settle();
    expect(told.filter(({ what }) => what === "command").map(({ args }) => args[0])).toEqual([{ ...answered, selected: [1], text: "but slowly" }]);
    expect([panel.answer.overlay.is_open(), panel.answer.text.value()]).toEqual([false, ""]);
  });

  test("the palette's way to it opens the first that waits, and says when there is none", async () => {
    asked({ free_text: true });
    change({ ui: { answer_open: true } });
    draw();
    await settle();
    expect([panel.answer.overlay.is_open(), form().args[1], views.ui.answer_open]).toEqual([true, "Which one?", null]);
    change({ agents: { items: [AGENT] }, ui: { answer_open: true } });
    draw();
    await settle();
    expect(told.filter(({ what }) => what === "toast").map(({ args }) => args[0])).toEqual(["No question is open here"]);
  });

  test("an answer's words are as long as the core takes them, in bytes", async () => {
    asked({ mode: "open", options: [] });
    change({ agents: { items: [{ ...AGENT, state: "working", action_items: [item({ mode: "open", options: [] })] }] } });
    await press("open-70-q-2");
    expect(said()).toContain("Queues for the next turn");
    for (const [text, refused] of [["é".repeat(2048), false], ["é".repeat(2048) + "a", true], ["  ", true]] as const) {
      panel.answer.text.set_value(text);
      expect(last(form(), "submit_disabled")).toBe(refused);
    }
    // the agent took it back meanwhile
    change({ agents: { items: [AGENT] } });
    expect(form().args[1]).toBe("This question is gone");
  });

  test("a document: its name and state, how many are open, and the project's tools", async () => {
    const page = { id: 90, session: 7, kind: "markdown", set: "ide", title: "README.md", dirty: true };
    open(Inspector, {
      desk: { active_tab: 90 },
      tabs: { items: [...TABS, page, { id: 91, session: 7, kind: "editor", set: "ide", title: "a.js" }] },
      agents: { items: [{ ...AGENT, panels: [{ id: "todos", rows: [{ id: "1", text: "Mine" }] }] }] },
    });
    change({ tools: { catalog: { items: [{ id: "t", name: "Search", here: { on: true } }, { id: "u", name: "Off", here: { on: false } }] } } });
    expect(said()).toEqual(expect.arrayContaining(["README.md", "Modified", "2 open · 1 unsaved", "Project tools", "Search"]));
    expect(said()).not.toContain("Off");
    expect(said()).not.toContain("Mine"); // an agent's workers are not a file's
    change({ tabs: { items: [...views.tabs.items, { id: 92, session: 7, kind: "changes", set: "ide", title: "Changes" }] }, desk: { active_tab: 92 } });
    expect(said()).toContain("Mine"); // but its changes are looked at while it works
    change({ desk: { active_tab: 90 } });
    expect(await ran("tools-manage")).toEqual(["show_tools"]);
  });

  test("the panes of mods that go beside the work are under it", () => {
    const panes = [{ id: "main", title: "Clock", kind: "gpui" }, { id: "page", kind: "gpui", placement: "tab" }, { id: "old", kind: "lua" }];
    open(Inspector, { mods: { items: [{ id: "clock", contributes: { panes } }, { id: "quiet" }] } });
    expect(named("ModSlot").map((one) => one.args)).toEqual([["mod-clock-main", { mod: "clock", pane: "main" }]]);
  });
});

test("no two of its controls share an id", () => {
  const items = [{ ...AGENT, panels: [{ id: "todos", rows: [{ id: "1", text: "a" }, { id: "1", text: "b", badge: "x" }] }], action_items: [{ id: "q", rev: 1, title: "?", mode: "multi", status: "open", options: [{ label: "A" }] }] }];
  open(Inspector, { agents: { items } });
  const drawn = ids();
  expect(drawn.filter((id, i) => drawn.indexOf(id) !== i)).toEqual([]);
});

describe("the rail, while the agent sidebar is shut", () => {
  const NOTICES = [{ id: 3, kind: "waiting", title: "Which one?", session: 7, tab: 71 }, { id: 2, kind: "finished", title: "Done", session: 7, tab: 70, read: true }, { id: 1, kind: "error", title: "It broke", session: 8, tab: 80 }];
  const rows = (tones: any) => Object.entries<string>(tones).map(([id, badge]) => ({ id, title: id, badge }));
  const panels = [{ id: "todos", rows: [{ id: "1", text: "Write" }, { id: "2", text: "Read", badge: "done" }] }, { id: "subagents", rows: rows({ a: "running", b: "waiting", c: "done" }) }, { id: "background", rows: [{ text: "● bash · cargo build" }, { text: "✓ bash · ls" }] }];
  const agent = { ...AGENT, panels, action_items: [{ id: "q", status: "open" }, { id: "p", status: "answered_pending" }] };
  const other = { session: 8, tab: 80, action_items: [{ id: "z", status: "open" }] };

  test("is there while the sidebar is shut and there is a session, and counts that session's alone", () => {
    change({ notifications: { items: NOTICES, unread: 2 }, agents: { items: [agent, other] } });
    expect(Rail.railOf(views)).toEqual({ unread: 1, asks: 1, todos: 2, done: 1, crew: 3, working: 1, waiting: 1, shells: 2, running: 1 });
    change({ desk: { right_open: true } });
    expect(Rail.railOf(views)).toBeNull();
    change({ desk: { right_open: false, current_session: 0 } });
    expect(Rail.railOf(views)).toBeNull();
  });

  test("the bell opens its menu; everything else opens the sidebar", () => {
    let bells = 0;
    const drawn = all(Rail.rail(Rail.railOf(views), () => void bells++));
    const presses = drawn.map((one) => last(one, "on_click")).filter(Boolean);
    const did = presses.map((go) => {
      [told, bells] = [[], 0];
      go({}, cx);
      return bells > 0 ? "bell" : told[0].args[0];
    });
    expect(did).toEqual(["toggle_right", "bell", "toggle_right", "toggle_right", "toggle_right", "toggle_right"]);
  });

  test("a notification of the session shows its tab and is read; the others are in their window", () => {
    change({ notifications: { items: NOTICES } });
    const items = Rail.railNotices(views);
    expect(items.map((one: any) => one.id)).toEqual(["notice-3", "notice-2", "all"]);
    const does = (at: number) => {
      told = [];
      items[at].on();
      return told.map(({ args }) => args[0]);
    };
    expect(does(0)).toEqual([{ type: "notifications_mark_read", id: 3 }, { type: "focus_tab", tab_id: 71 }]);
    expect(does(1)).toEqual([{ type: "focus_tab", tab_id: 70 }]);
    expect(does(2)).toEqual(["notifications"]);
    change({ notifications: { items: [] } });
    expect(Rail.railNotices(views).map((one: any) => [one.id, one.disabled === true])).toEqual([["none", true], ["all", false]]);
  });
});

describe("the update bar", () => {
  const update = (updates: any) => open(UpdateBar, { ui: { core: { state: "connected" } }, settings: { updates } });
  /** One element with no children, no padding and no height: all it was told is that there are none. */
  const empty = () => expect(draw().map((one) => [one.component, one.calls])).toEqual([["Stack", [{ name: "children", args: [[]] }]]]);

  test("takes the height of what is in it: neither the layout nor its manifest gives it one", () => {
    const nodes = (node: any): any[] => [node, ...[...(node.row ?? []), ...(node.column ?? [])].flatMap(nodes)];
    const layout = JSON.parse(read(`${ROOT}layouts/main.json`));
    const places = [layout.root, ...layout.layers].flatMap(nodes).filter((node) => node.slot === "update_bar");
    expect(places).toHaveLength(1);
    // not a share of what is left (`grow`) either
    for (const field of ["size", "height", "grow"]) expect(places[0]).not.toHaveProperty(field);
    expect(layout.root.column).toContain(places[0]); // in a column, where a size is a height
    expect(JSON.parse(read(`${ROOT}panels/update_bar/panel.json`))).not.toHaveProperty("height");
    open(UpdateBar);
    empty();
  });

  test("is one element with nothing in it and no size when all is well", () => {
    for (const state of [undefined, "connecting", "connected"]) {
      open(UpdateBar, { ui: { core: state && { state } } });
      empty();
    }
    for (const phase of ["none", "checking", "installed"]) {
      update({ phase, current: "1.0" });
      empty();
    }
  });

  test("says that the link is lost, and only that", async () => {
    const titles = { reconnecting: "Reconnecting to Deckhand's core…", offline: "Not connected to Deckhand's core", disconnected: "Not connected to Deckhand's core", viewed_elsewhere: "Viewed elsewhere" };
    for (const [state, title] of Object.entries(titles)) {
      open(UpdateBar, { ui: { core: { state, detail: "why" } }, desk: { holder_lost: true }, atlas: { notes_warning: "x" }, settings: { updates: { phase: "ready" } } });
      expect(said()).toContain(title);
      expect(said().some((text) => text.startsWith("why"))).toBe(true);
      expect(named("Divider")).toHaveLength(1);
      if (state === "reconnecting") expect(ids()).toEqual([]);
      else expect(await ran("quit")).toEqual(["quit"]);
      expect(ids().includes("connect-again")).toBe(["offline", "disconnected"].includes(state));
      if (state === "offline") expect(await ran("connect-again")).toEqual(["connect_again"]);
      expect(ids().includes("take-back")).toBe(state === "viewed_elsewhere");
      if (state === "viewed_elsewhere") expect(await ran("take-back")).toEqual(["take_back"]);
    }
    expect(change({ ui: { core: { state: "connected" } } })).toBe(true);
    expect(named("Divider")).toHaveLength(3);
  });

  test("every state the window writes says something, but those where all is well", () => {
    const states = [...read(`${REPO}window/src/app.rs`).matchAll(/Self::\w+\(\w+\) => \("(\w+)", /g)].map(([, state]) => state);
    expect(states).toContain("connected");
    const silent = states.filter((state) => {
      open(UpdateBar, { ui: { core: { state } } });
      return named("Divider").length === 0;
    });
    expect(silent.sort()).toEqual(["connected", "connecting", "snapshot"]);
  });

  test("a lost session holder can be started again", async () => {
    open(UpdateBar, { desk: { holder_lost: true } });
    expect(said()).toContain("Session holder disconnected");
    expect(await sends("holder_recover")).toEqual({ type: "holder_recover" });
  });

  test("an update is offered, downloaded, and installed", async () => {
    update({ phase: "none", offered: true, latest: "1.2" });
    expect(said()).toContain("Deckhand 1.2 is available");
    for (const type of ["update_download", "update_later", "update_skip"]) expect(await sends(type)).toEqual({ type });
    expect(last(control("update_later"), "label")).toBe("Later"); // it is offered again
    change({ settings: { updates: { phase: "downloading", latest: "1.2", dismissed: true } } });
    expect(said()).toContain("Downloading Deckhand 1.2…");
    expect(ids()).toEqual([]);
    change({ settings: { updates: { phase: "ready", latest: "1.2", can_install: true, effects: "2 agents stop" } } });
    expect(said()).toEqual(expect.arrayContaining(["Deckhand 1.2 is ready", "2 agents stop", "Restart to Update"]));
    expect(await sends("update_install")).toEqual({ type: "update_install" });
    change({ settings: { updates: { phase: "ready", can_install: false, cannot: "Move it to Applications" } } });
    expect(said()).toContain("Move it to Applications");
    expect(last(control("update_install"), "disabled")).toBe(true);
    change({ settings: { updates: { phase: "failed", offered: true, message: "No space" } } });
    expect(said()).toEqual(expect.arrayContaining(["The update failed", "No space", "Retry"]));
    change({ settings: { updates: { phase: "ready", offered: true, dismissed: true } } });
    empty();
  });

  test("a refusal is said; a question of the window's is not one", async () => {
    update({ phase: "ready" });
    answer = { ok: false, error: "No" };
    expect((await press("update_install")).map(({ what }) => what)).toEqual(["command", "toast"]);
    answer = { ok: false, needs_confirmation: true };
    expect((await press("update_install")).map(({ what }) => what)).toEqual(["command"]);
  });

  test("a warning leads to its page, and is gone once dismissed, until it says something else", async () => {
    open(UpdateBar, { settings: { project_harnesses_invalid: true }, atlas: { notes_warning: "Notes are not saved" } });
    expect(await ran("open-harnesses")).toEqual(["settings"]);
    expect(await ran("open-notes")).toEqual(["atlas_tab_chat"]);
    await press("dismiss-notes");
    expect(said()).not.toContain("Notes are not saved");
    await press("dismiss-harnesses");
    empty();
    change({ atlas: { notes_warning: "The folder is gone" } });
    expect(said()).toContain("The folder is gone");
  });

  test("other settings, and the same update again, do not draw it again", () => {
    update({ phase: "none" });
    expect(change({ settings: { theme: "x", updates: { phase: "none" } }, desk: { left_width: 1 }, usage: { items: [] } })).toBe(false);
  });
});

// (last: it is of all that was drawn above)
test("every icon drawn is one the window has", () => expect([...badIcons]).toEqual([]));

describe("the status bar", () => {
  const pills = () => named("StatusPill").map(({ args }) => args);
  const empty = () => expect(draw().map((one) => [one.component, one.calls])).toEqual([["Stack", []]]);

  test("is one element with no size while all is well", () => {
    open(StatusBar, { ui: { core: { state: "connected", detail: "1.2.3" } }, desk: { holder_lost: false }, jobs: { unread: 4 }, settings: { theme: "warm" } });
    empty();
    expect(change({ jobs: { unread: 5 }, notifications: { unread: 1 }, desk: { left_open: false }, settings: { theme: "ghostty" } })).toBe(false);
  });

  test("says what is wrong with the link, and why, until it is well again", () => {
    for (const [state, tone, word] of [["connecting", "accent", "Connecting"], ["reconnecting", "warning", "Reconnecting"], ["offline", "danger", "Disconnected"], ["viewed_elsewhere", "info", "Viewed elsewhere"], ["new_one", "neutral", "New one"]]) {
      open(StatusBar, { ui: { core: { state, detail: "why" } }, desk: { holder_lost: false } });
      expect(pills()).toEqual([[tone, word]]);
      expect(said()).toContain("why");
      expect([named("Divider").length, ids()]).toEqual([1, []]);
    }
    change({ ui: { core: { state: "connected", detail: "1.2.3" } } });
    empty();
  });

  test("leaves a lost session holder to the update bar while connected", () => {
    open(StatusBar, { ui: { core: { state: "connected", detail: "1.2.3" } }, desk: { holder_lost: true } });
    empty();
  });
});
