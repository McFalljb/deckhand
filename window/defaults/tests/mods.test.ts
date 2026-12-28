// The Mods page and the example mods, against a `deckhand-ui` that writes down what it is told. Every
// command the page sends is held to the core's own table as it is sent; the examples' workers run over
// the real `deck` (src/js_sandbox/prelude.js) with a core that answers from a list. The real runtime
// loads the page in `deckhand check`, and mod_surfaces_test.odin runs the examples in the real host.

import { beforeEach, describe, expect, test } from "bun:test";
import { AsyncLocalStorage } from "node:async_hooks";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { createContext, runInContext } from "node:vm";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { all, load } from "./load";

const ROOT = new URL("..", import.meta.url).pathname;
const REPO = `${ROOT}../../`;
const EXAMPLES = `${REPO}examples/mods`;
const read = (path: string) => readFileSync(path, "utf8");
const KIT = read(`${ROOT}types/deckhand-ui.d.ts`);
const COMPONENTS = [...KIT.matchAll(/export const (\w+): \{ new\(/g)].map(([, name]) => name);

// ---- the core's commands ----

const COMMANDS = new Map(
  [...read(`${REPO}src/core/command_table.odin`).matchAll(/^\t\{type = "([\w.]+)", (?:args = "([^"]*)", )?.*who = \.(\w+)[,}]/gm)].map(([, type, args = "", who]) => [
    type,
    { who, args: args.split(", ").filter(Boolean).map((arg) => ({ name: arg.replace("?", ""), optional: arg.endsWith("?") })) },
  ]),
);

/** Whether the handler of a click still runs, before its first `await`: `in_user_gesture` of gpui-shell. */
let gesture = false;
/** The page is the user's at this Mac: it may send what they may, and never what host.rs keeps to its own prompt. */
function assertCommand({ type, ...given }: any) {
  if (type === "review_mod") {
    // the window's own (provider.rs), and not in the core's table
    if (!gesture) throw new Error("review_mod is the user's to ask for");
    return expect(given).toEqual({ id: expect.stringMatching(/./) });
  }
  const known = COMMANDS.get(type);
  if (!known) throw new Error(`the core has no command ${type}`);
  if (["mod_approve", "mod_propose", "cancel_confirmation"].includes(type) || "confirm" in given || "confirm_token" in given) throw new Error(`a script may not send ${type}`);
  if (!["Anyone", "Query", "User", "User_Here", "User_Control"].includes(known.who)) throw new Error(`${type} is not the user's`);
  for (const [name, value] of Object.entries(given)) {
    if (!known.args.some((arg) => arg.name === name)) throw new Error(`${type} takes no ${name}`);
    if (value === undefined || value === "" || Number.isNaN(value)) throw new Error(`${type} was sent ${name}: ${value}`);
  }
  for (const { name, optional } of known.args) if (!optional && !(name in given)) throw new Error(`${type} needs ${name}`);
}

// ---- the window ----

/** Those of the library's icons (gpui-kit-assets' `default-icons.txt`) that are used here: another name draws nothing. */
const ICONS = ["arrow-left", "bell", "circle-check", "close", "copy", "external-link", "folder-open", "layout-dashboard", "play", "plus", "refresh-cw", "rotate-cw", ...readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", ""))];
const assertIcon = (name: string) => {
  if (!ICONS.includes(name)) throw new Error(`no icon ${name} is built in`);
};

/**
 * Whose turn it is (scope.rs of gpui-shell): a draw, a handler or a timer of the view, and nobody's in a
 * hook of the store. What is asked for goes on as whose it was, and `cx.notify()` as nobody does nothing.
 */
const turn = new AsyncLocalStorage<"draw" | "event" | undefined>();
/** What a draw may not do, nor a promise it made: that goes on in whichever panel's turn it is. */
const notInADraw = (what: string) => {
  if (turn.getStore() === "draw") throw new Error(`${what} in a draw`);
};
let due = false;
/** What the window drew last by itself, and no test did. */
let shown: Drawn[] = [];
/** The window draws the view again, once, when all that is under way is done. */
function invalidate() {
  if (due) return;
  due = true;
  setImmediate(() => {
    due = false;
    shown = draw();
  });
}

/** A handler as the window calls it: a promise from one is refused. */
const handler = (name: string, given: any) => (...args: any[]) => {
  gesture = name === "on_click";
  try {
    if (turn.run("event", () => given(...args)) instanceof Promise) throw new Error(`${name} answers a promise`);
  } finally {
    gesture = false;
  }
};

type Call = { name: string; args: any[] };
type Drawn = { component: string; args: any[]; calls: Call[] };

/** An element: every method is written down and gives it back; `when` runs its branch, as the real one. */
const elements = (refused: string[] = []) => (component: string, args: any[]): any => {
  const drawn: Drawn = { component, args, calls: [] };
  if (component === "Icon") assertIcon(args[0]);
  if (component === "IconButton") assertIcon(args[1]);
  const self: any = new Proxy({}, {
    get: (_, name: string) =>
      name === "drawn" ? drawn : (...given: any[]) => {
        if (refused.includes(name)) throw new TypeError(`${name} is not available to a mod`);
        if (name === "icon") assertIcon(given[0]);
        drawn.calls.push({ name, args: given.map((one) => (name.startsWith("on_") ? handler(name, one) : one)) });
        if (name === "when" && given[0]) given[1](self);
        return self;
      },
  });
  return self;
};

/** What was opened, in that order. */
let layers: State[] = [];
class State {
  text: string;
  shown = false;
  focus = () => {
    notInADraw("focus()");
    focused = this;
  };
  heard: any[] = [];
  constructor(public kind: string, args: any[]) {
    this.text = kind === "SelectState" ? args[2] : "";
  }
  value = () => this.text;
  set_value = (text: string) => {
    this.text = text;
    for (const hear of this.heard) hear({}, cx);
  };
  on = (_: string, hear: any) => this.heard.push(hear) > 0;
  open = () => void ((this.shown = true), layers.push(this));
  is_open = () => this.shown;
  dismiss = () => void (this.shown = false);
  /** With all that is over it. */
  close = () => layers.splice(layers.indexOf(this)).forEach((one) => one.dismiss());
}

let views: any;
/** What has the keyboard: a field, or a handle of the page's. */
let focused: any;
let sent: any[] = [];
let toasts: string[] = [];
let copied: string[] = [];
let answers: Record<string, (request: any) => any> = {};
let watchers: { select: any; equal: any; value: any }[] = [];
const cx: any = {
  notify: () => void (turn.getStore() && invalidate()),
  focus_handle: () => new State("FocusHandle", []),
  timer: { after: (_: number, work: any) => void setImmediate(turn.run.bind(turn, turn.getStore() && "event", work, cx)) },
  stop_propagation() {}, write_to_clipboard: (text: string) => void copied.push(text), spawn: (work: any) => void work(cx),
};

/** What a view watches changes as the window has it. Returns how many values did: each draws the view. */
function change(slices: any): number {
  views = { ...views, ...Object.fromEntries(Object.entries<any>(slices).map(([name, slice]) => [name, { ...views[name], ...slice }])) };
  const moved = watchers.filter((one) => {
    const next = one.select(views);
    if (one.equal(one.value, next)) return false;
    one.value = next;
    return true;
  }).length;
  if (moved > 0) invalidate();
  return moved;
}
function watch(select: any, equal = Object.is) {
  const one = { select, equal, value: select(views) };
  watchers.push(one);
  return one;
}

const make = (names: string[], of: (name: string, args: any[]) => any) => Object.fromEntries(names.map((name) => [name, { new: (...args: any[]) => of(name, args) }]));
const element = elements();
const WINDOW: Record<string, any> = {
  "gpui-kit": { View: class {}, div: () => element("div", []) },
  "deckhand-ui": { ...make(COMPONENTS, element), ...make(["InputState", "SelectState", "OverlayState"], (kind, args) => new State(kind, args)) },
  deckhand: {
    ...make(["ModSlot"], element),
    watch,
    store: { getState: () => views },
    setUi: (partial: any) => void change({ ui: partial }),
    toast: (text: string) => void toasts.push(text),
    async command(request: any) {
      notInADraw(request.type);
      assertCommand(request);
      sent.push(request);
      return (await answers[request.type]?.(request)) ?? { ok: true };
    },
  },
};

const [{ default: Mods }, model] = await load(WINDOW, "panels/mods/main.js", "panels/mods/model.js");

let view: any;
function start(View: any, slices: any = {}) {
  watchers = [];
  change(slices);
  view = new View();
  turn.run("event", () => view.init(undefined, cx));
  invalidate();
}

const draw = () => all(turn.run("draw", () => view.render(cx)));
const last = (one: Drawn | undefined, method: string) => one?.calls.findLast((call) => call.name === method)?.args[0];
const named = (component: string) => draw().filter((one) => one.component === component);
const said = () => draw().flatMap((one) => [...one.args, ...one.calls.filter((call) => call.name !== "when").flatMap((call) => call.args)]).filter((value) => typeof value === "string").join("\n");
const button = (id: string) => draw().find((one) => ["Button", "IconButton"].includes(one.component) && one.args[0] === id);
function press(id: string) {
  const one = button(id);
  if (!one) throw new Error(`no button ${id}`);
  expect([id, last(one, "disabled") ?? false]).toEqual([id, false]);
  last(one, "on_click")({}, cx);
}
const row = (name: string) => named("Row").find((one) => last(one, "label")?.startsWith(`${name},`))!;
const choose = (name: string) => last(row(name), "on_click")({}, cx);
const rows = () => named("Row").map((one) => last(one, "label")).filter(Boolean).map((label: string) => label.split(",")[0]);
/** All that is under way: a draw, what it asks for after it, the answers and the draw of those. */
const settle = async () => {
  for (let i = 0; i < 4; i++) await new Promise((done) => setImmediate(done));
};
const of = (type: string) => sent.filter((one) => one.type === type);
const confirm = () => last(named("ConfirmModal")[0], "on_confirm")(cx);

// ---- some mods ----

const HASH = (letter: string) => letter.repeat(64);
const mod = (id: string, name: string, more: any = {}) => ({
  id, name, version: "1.2.0", description: `${name} for everyone`, created_by: "user", status: "loaded", hold: "none", hash: HASH(id[0]), approved_hash: HASH(id[0]), waiting_approval: false, has_previous: false,
  caps: ["display"], pending_caps: [], errors: 0, last_error: "", archived: false, open: "details", open_label: "Opens its details", claim: "", use_count: 0, last_used: "", actions: [], ...more,
});
const ADDS = {
  actions: [{ id: "fetch", label: "Fetch it all", shortcut: "cmd-shift-f", description: "Fetches", handler: "fetch" }],
  events: ["tab.*"],
  panes: [
    { id: "main", title: "Results", kind: "gpui", placement: "split", entry: "ui/main.js" },
    { id: "tui", title: "Lazygit", kind: "command", placement: "tab", command: "lazygit", args: ["--path", "it's here"], cwd: "/w/app" },
  ],
  link_handlers: [{ id: "commit", pattern: "[0-9a-f]{40}", pane: "tui" }, { id: "pr", pattern: "/pull/", action: "fetch" }],
};
const GIT = mod("git", "Git Tools", { caps: ["display", "exec"], has_previous: true, use_count: 2, last_used: "2h", actions: [{ id: "fetch", title: "Fetch it all" }, { id: "extra", title: "Extra one" }] });
const NEW = mod("new", "New Thing", { status: "pending_approval", approved_hash: "", waiting_approval: true, caps: [], pending_caps: ["network", "time_travel"], created_by: "agent" });
const UPDATE = mod("up", "Updated", { status: "pending_approval", hash: HASH("v"), waiting_approval: true, pending_caps: ["display", "send_text"] });
const OFF = mod("off", "Off One", { status: "disabled", hold: "disabled" });
const BAD = mod("bad", "Bad One", { status: "disabled_blame", hold: "blamed", errors: 3, last_error: "TypeError: x is undefined" });
const OLD = mod("zold", "Old One", { status: "disabled", archived: true });
const ITEMS = [GIT, NEW, UPDATE, OFF, BAD, OLD];
const LIVE = [{ id: "git", hash: GIT.hash, caps: GIT.caps, contributes: ADDS }];
const LIST = [{ ...GIT, contributes: ADDS }, { ...NEW, pending_contributes: ADDS }, UPDATE, OFF, BAD, OLD];
const FOLDER = "/Users/me/data/mods";

const open = async (slices: any = {}) => {
  start(Mods, { ui: { mods_open: true }, ...slices });
  await settle();
};

beforeEach(() => {
  [sent, toasts, copied, watchers, shown, layers, focused] = [[], [], [], [], [], [], undefined];
  answers = { mod_list: () => ({ ok: true, data: { mods: LIST } }), atlas_overview: () => ({ ok: true, data: { paths: { mods_dir: FOLDER } } }), new_shell_tab: () => ({ ok: true, created_id: 41 }) };
  views = Object.fromEntries(["workspaces", "sessions", "navigation", "atlas", "ui"].map((name) => [name, {}]));
  change({ mods: { items: LIVE }, atlas: { mods: { enabled: true, paused: false, error: "", items: ITEMS } }, sessions: { current: 7 }, navigation: { left_tab: "sessions" } });
});

// ---- the page ----

describe("the files", () => {
  test("the core's table was read whole", () => {
    expect(COMMANDS.size).toBe([...read(`${REPO}src/core/command_table.odin`).matchAll(/^\t\{type = "/gm)].length);
  });

  test("the page is over the work area, between Jobs and Atlas, and leaves the sidebar beside it", () => {
    expect(JSON.parse(read(`${ROOT}panels/mods/panel.json`))).toEqual({ slot: "work", order: 45 });
    expect(read(`${ROOT}layouts/main.json`)).toContain('"slot": "work"');
  });

  for (const file of readdirSync(`${ROOT}panels/mods`).filter((one) => one.endsWith(".js"))) {
    test(`${file} keeps to the kit, and names no approval`, () => {
      const source = read(`${ROOT}panels/mods/${file}`);
      expect(lint(source, file)).toEqual([]);
      expect(source).not.toMatch(/kit-lint-allow|["'`]mod_(approve|propose)/);
    });
  }

  test("what a capability allows is said in the words of the window's own prompt", () => {
    const prompt = [...read(`${REPO}window/src/protected.rs`).matchAll(/^        "(\w+)" => \("([^"]+)", (true|false)\),$/gm)];
    expect(prompt).toHaveLength(9);
    for (const [, name, text, warns] of prompt) expect([name, ...model.capability(name)]).toEqual([name, text, warns === "true"]);
  });
});

describe("closed", () => {
  test("it draws nothing, asks for nothing, and no change draws it", () => {
    start(Mods);
    const drawn = draw();
    expect(drawn.map((one) => one.component)).toEqual(["div"]);
    expect(drawn[0].calls.map((call) => call.name)).toEqual(["hidden"]); // so the work area under it has the mouse
    const before = watchers.map((one) => one.value);

    const moved = change({
      mods: { items: [] }, atlas: { mods: { paused: true, items: [mod("other", "Other")] }, pending: 4 }, sessions: { current: 9, open: [{ id: 9 }] }, workspaces: { items: [{ id: 1 }] },
      navigation: { page_detail: { page: "mods", id: "other" } }, ui: { palette_open: true },
    });
    expect(moved).toBe(0);
    watchers.forEach((one, i) => expect(one.select(views)).toBe(before[i]));
    expect(sent).toEqual([]);
    expect(view.question.is_open()).toBe(false);
  });
});

describe("opening and closing", () => {
  test("a panel opens it, and closing gives back that alone", async () => {
    start(Mods);
    expect(change({ ui: { mods_open: true } })).toBeGreaterThan(0);
    await settle();
    expect(sent.map((one) => one.type)).toEqual(["mod_list", "atlas_overview"]);
    press("mods-close");
    expect(views.ui.mods_open).toBe(false);
    expect(of("set_left_tab")).toEqual([]);
    expect(named("WorkspacePage")).toEqual([]);
  });

  test("the core's left column opens it, and closing gives both back", async () => {
    await open({ ui: {}, navigation: { left_tab: "mods" } });
    expect(named("WorkspacePage")).toHaveLength(1);
    change({ ui: { mods_open: true } });
    press("mods-close");
    expect(views.ui.mods_open).toBe(false);
    expect(of("set_left_tab")).toEqual([{ type: "set_left_tab", tab: "sessions", keep_layout: true }]);
  });

  test("a question does not outlive the page", async () => {
    await open();
    choose("Git Tools");
    press("mod-disable");
    expect(view.question.is_open()).toBe(true);
    const over = new State("OverlayState", []); // another panel's
    over.open();
    change({ ui: { mods_open: false } });
    expect([view.question.is_open(), over.is_open()]).toEqual([false, true]);
    expect(draw()).toHaveLength(1);
  });
});

describe("the list", () => {
  test("counts what runs, waits, is off and is quarantined", async () => {
    await open();
    const status = last(named("WorkspacePage")[0], "status");
    expect(all(status).filter((one) => one.component === "Badge").map((one) => one.args[0])).toEqual(["1 running", "2 pending", "1 disabled", "1 quarantined"]);
  });

  test("what needs you comes first, by name, and what was used stays where it is until the page closes", async () => {
    const needing = (...ids: string[]) => ({ atlas: { mods: { enabled: true, items: ITEMS.map((one) => ({ ...one, needs_you: ids.includes(one.id) })) } } });
    await open(needing("up", "new", "zold"));
    const first = ["New Thing", "Updated", "Bad One", "Git Tools", "Off One", "Old One"]; // an archived one waits for nothing
    expect(rows()).toEqual(first);
    press("mod-review"); // of the first one, which nobody chose
    change(needing("up", "off"));
    expect([rows(), named("Row").filter((one) => last(one, "selected")).map((one) => last(one, "label"))]).toEqual([first, ["New Thing, Pending approval"]]);
    change({ ui: { mods_open: false } });
    await settle();
    change({ ui: { mods_open: true } });
    await settle();
    expect(rows()).toEqual(["Off One", "Updated", "Bad One", "Git Tools", "New Thing", "Old One"]);
  });

  test("a narrow Mods page preserves filters and selection, and follows a requested mod", async () => {
    await open();
    const resize = (width: number) => last(draw().find((one) => last(one, "on_size_change")), "on_size_change")({ width }, cx);
    resize(366);
    expect(button("mod-reload")).toBeUndefined();
    view.filter.set_value("pending");
    view.search.set_value("updated");
    choose("Updated");
    expect(rows()).toEqual([]);
    expect(button("mod-review")).toBeDefined();
    press("mods-back");
    expect(rows()).toEqual(["Updated"]);
    expect(view.filter.value()).toBe("pending");
    press("mods-clear");
    resize(900);
    expect(last(row("Updated"), "selected")).toBe(true);
    resize(366);
    change({ navigation: { page_detail: { page: "mods", id: "git" } } });
    expect(button("mod-revert")).toBeDefined();
    expect(rows()).toEqual([]);
  });

  test("each filter leaves its own, and every mod is under one of them", async () => {
    await open();
    const under = (filter: string) => (view.filter.set_value(filter), rows());
    expect(under("all")).toEqual(["Bad One", "Git Tools", "New Thing", "Off One", "Old One", "Updated"]);
    expect(under("running")).toEqual(["Git Tools"]);
    expect(under("pending")).toEqual(["New Thing", "Updated"]);
    expect(under("disabled")).toEqual(["Off One"]);
    expect(under("quarantined")).toEqual(["Bad One"]);
    expect(under("archived")).toEqual(["Old One"]);
  });

  test("a search is by name, id, words and capabilities; with nothing left it says so and can be cleared", async () => {
    await open();
    view.search.set_value("EXEC tools");
    expect(rows()).toEqual(["Git Tools"]);
    view.search.set_value("nothing like it");
    expect(rows()).toEqual([]);
    expect(named("ListDetailShell")[0].calls.find((call) => call.name === "empty_list")!.args[0]).toBe("No mods match");
    press("mods-clear");
    expect(rows()).toHaveLength(6);
  });

  test("a row has its version, hash, state, capabilities and strikes", async () => {
    await open();
    const words = (name: string) => all({ drawn: row(name) }).filter((one) => ["Text", "Badge", "StatusPill"].includes(one.component)).map((one) => one.args.at(-1));
    expect(words("Git Tools")).toEqual(["Git Tools", "Running", "git · v1.2.0 · gggggggg", "display", "exec"]);
    expect(words("Bad One")).toEqual(["Bad One", "Quarantined", "bad · v1.2.0 · bbbbbbbb", "display", "3 of 3 strikes"]);
  });

  test("without mods it says where they go and where to start from", async () => {
    await open({ atlas: { mods: { enabled: true, items: [] } }, mods: { items: [] } });
    expect(named("EmptyState")[0].args[0]).toBe("No mods installed");
    expect(said()).toContain(FOLDER);
    expect(said()).toContain("examples/mods");
  });

  test("before the core has its list, what runs is there already; without either it is reading", async () => {
    await open({ atlas: { mods: undefined } });
    expect(rows()).toEqual(["git"]);
    change({ mods: { items: [] } });
    expect(named("EmptyState")[0].args[0]).toBe("Reading the mods…");
  });

  test("mods that are off or paused are said to be, with the way back", async () => {
    await open({ atlas: { mods: { enabled: true, paused: true, items: [{ ...GIT, status: "disabled" }] } } });
    expect(said()).toContain("Paused");
    press("mods-resume");
    change({ atlas: { mods: { enabled: false, paused: false, items: [{ ...GIT, status: "disabled" }] } } });
    press("mods-enable");
    expect(sent.slice(-2)).toEqual([{ type: "set_mods_paused", paused: false }, { type: "set_mods_enabled", on: true }]);
  });

  test("no two controls share an id, and no state is in two places", async () => {
    await open();
    for (const name of rows()) {
      choose(name);
      const drawn = draw();
      const ids = drawn.filter((one) => ["Button", "IconButton", "ScrollArea", "ModSlot", "ListDetailShell", "WorkspacePage"].includes(one.component)).map((one) => one.args[0]);
      expect(ids.filter((id, i) => ids.indexOf(id) !== i)).toEqual([]);
      const states = drawn.flatMap((one) => one.args).filter((one) => one instanceof State);
      expect(states).toHaveLength(3);
      expect(new Set(states).size).toBe(3);
    }
  });
});

describe("a mod", () => {
  test("says what it is and what it may do, and warns of what reaches further", async () => {
    await open();
    choose("Git Tools");
    for (const text of ["Git Tools for everyone", GIT.hash, `${FOLDER}/git`, "0 of 3", "2 times, last 2h ago", "Can run any command on this Mac"]) expect(said()).toContain(text);
    const warned = named("Text").filter((one) => last(one, "ink") === "warning").map((one) => one.args[0]);
    expect(warned).toEqual(["Can run any command on this Mac"]);
    press("mod-copy-path");
    expect(copied).toEqual([`${FOLDER}/git`]);
  });

  test("a quarantined one has its error and what brings it back", async () => {
    await open();
    choose("Bad One");
    for (const text of ["failed 3 times in a row", BAD.last_error, "There is no reset", "Review & enable opens its prompt"]) expect(said()).toContain(text);
    expect(button("mod-disable")).toBeUndefined();
    expect(button("mod-reload")).toBeDefined();
  });

  test("one that is off says that turning it on is an approval", async () => {
    await open();
    choose("Off One");
    expect(said()).toContain("Turning it on is an approval");
    expect(draw().filter((one) => one.component === "Button").map((one) => last(one, "label")).filter((label) => /enable|approve/i.test(label ?? ""))).toEqual(["Review & enable…"]);
  });

  test("Deckhand's own prompt is a click away for each that it can ask about, and the click approves nothing", async () => {
    const HELD_NEW = mod("held", "Held New", { status: "disabled", hold: "disabled", approved_hash: "" });
    const HELD_UPDATE = mod("late", "Held Update", { ...UPDATE, id: "late", name: "Held Update", hold: "blamed" });
    await open({ atlas: { mods: { enabled: true, items: [...ITEMS, HELD_NEW, HELD_UPDATE] } } });
    for (const [{ id, name }, label] of [[OFF, "Review & enable…"], [BAD, "Review & enable…"], [HELD_NEW, "Review & enable…"], [HELD_UPDATE, "Review & enable…"], [NEW, "Review in Deckhand…"], [UPDATE, "Review in Deckhand…"]] as const) {
      choose(name);
      expect([name, last(button("mod-review"), "label")]).toEqual([name, label]);
      sent = [];
      press("mod-review");
      expect(sent).toEqual([{ type: "review_mod", id }]); // already, with nothing awaited: later the window refuses it
      expect(last(button("mod-review"), "loading")).toBe(true);
      await settle();
      expect([sent, last(button("mod-review"), "loading")]).toEqual([[{ type: "review_mod", id }], false]);
    }
  });

  test("there is nothing to review of one that runs, is archived, or has no version to ask about", async () => {
    const EMPTY = mod("empty", "Empty One", { status: "disabled", hold: "disabled", hash: "", approved_hash: "" });
    await open({ atlas: { mods: { enabled: true, items: [...ITEMS, EMPTY] } } });
    for (const name of ["Git Tools", "Old One", "Empty One"]) {
      choose(name);
      expect([name, button("mod-review")]).toEqual([name, undefined]);
    }
  });

  test("a review that the window refuses is said", async () => {
    answers.review_mod = () => ({ ok: false, error: "there is no mod off" });
    await open();
    choose("Off One");
    press("mod-review");
    await settle();
    expect(toasts).toEqual(["there is no mod off"]);
  });

  test("one that is off is not pending when a new version comes: nothing asks about it", async () => {
    await open({ atlas: { mods: { enabled: true, items: [{ ...UPDATE, hold: "disabled" }] } }, mods: { items: [] } });
    expect(rows()).toEqual(["Updated"]);
    expect(last(row("Updated"), "label")).toBe("Updated, Disabled");
    expect(said()).toContain("so Deckhand does not ask about this version");
    view.filter.set_value("pending");
    expect(rows()).toEqual([]);
  });

  test("a waiting one says what it asks for, what it would add, and where the answer is given", async () => {
    await open();
    choose("New Thing");
    for (const text of ["in its own prompt", "Never approved", "Can open web pages", "This window does not know what this allows", "It would add", "Fetch it all", "lazygit --path 'it'\\''s here'"]) expect(said()).toContain(text);
    expect(button("action-fetch")).toBeUndefined();
    expect(button("launch-tui")).toBeUndefined();
    choose("Updated");
    expect(said()).toContain("the version you approved goes on running");
    expect(named("StatusPill").filter((one) => one.args[1] === "New")).toHaveLength(1); // send_text; it has display already
    expect(button("mod-reject")).toBeUndefined();
    change({ atlas: { mods: { enabled: true, paused: true, items: [UPDATE] } } });
    expect(said()).not.toContain("goes on running");
    expect(button("mods-resume")).toBeDefined();
  });

  test("the core's own choice of a mod is followed, and the user's after it", async () => {
    await open({ navigation: { page_detail: { page: "mods", id: "off" } } });
    const selected = () => named("Row").filter((one) => last(one, "selected") === true).map((one) => last(one, "label"));
    expect(selected()).toEqual(["Off One, Disabled"]);
    choose("Bad One");
    expect(selected()).toEqual(["Bad One, Quarantined"]);
    change({ navigation: { page_detail: { page: "mods", id: "git" } } });
    expect(selected()).toEqual(["Git Tools, Running"]);
  });
});

describe("what can be done", () => {
  test("disabling, reverting and rejecting ask first; a refusal is said", async () => {
    await open();
    for (const [name, id, request] of [["Git Tools", "mod-disable", { type: "mod_disable", id: "git" }], ["Git Tools", "mod-revert", { type: "mod_revert", id: "git" }], ["New Thing", "mod-reject", { type: "mod_disable", id: "new" }]] as const) {
      choose(name);
      sent = [];
      press(id);
      expect(view.question.is_open()).toBe(true);
      expect(named("ConfirmModal")[0].args[1]).toContain(name);
      expect(sent).toEqual([]);
      answers[request.type] = () => ({ ok: false, error: "no mod directory to record" });
      confirm();
      await settle();
      expect(sent).toEqual([request]);
      expect(toasts.at(-1)).toBe("no mod directory to record");
    }
  });

  test("a yes is for the version it was asked of", async () => {
    await open();
    choose("Git Tools");
    press("mod-disable");
    change({ atlas: { mods: { enabled: true, items: [{ ...GIT, hash: HASH("x") }] } } });
    confirm();
    expect(of("mod_disable")).toEqual([]);
    expect(toasts.at(-1)).toContain("changed meanwhile");
  });

  test("reload, refresh and the folder are commands of the core's", async () => {
    await open();
    choose("Git Tools");
    sent = [];
    for (const id of ["mod-reload", "mods-refresh", "mods-reload", "mods-folder"]) {
      press(id);
      await settle();
    }
    expect(sent.filter((one) => !["mod_list", "atlas_overview"].includes(one.type))).toEqual([{ type: "mod_reload", id: "git" }, { type: "mod_check" }, { type: "mod_reload" }, { type: "open_workspace", path: FOLDER }]);
    expect(of("mod_list")).toHaveLength(3); // each may have changed what the mods add
    expect(views.ui.mods_open).toBe(false);
  });

  test("a card that does more than open its details has that as a button", async () => {
    await open({ atlas: { mods: { enabled: true, items: [{ ...GIT, open: "action:fetch", open_label: "Runs its action: Fetch it all" }, OFF] } } });
    press("mod-open");
    expect(of("mod_open")).toEqual([{ type: "mod_open", mod_id: "git" }]);
    choose("Off One");
    expect(button("mod-open")).toBeUndefined();
  });

  test("a button waits for its answer before it is pressed again", async () => {
    await open();
    choose("Git Tools");
    let answer: any;
    answers.mod_reload = () => new Promise((done) => (answer = done));
    press("mod-reload");
    press("mod-reload");
    expect(of("mod_reload")).toHaveLength(1);
    expect(last(button("mod-reload"), "loading")).toBe(true);
    answer({ ok: true, data: { warning: "May not stay disabled after restart." } });
    await settle();
    expect(last(button("mod-reload"), "loading")).toBe(false);
    expect(toasts.at(-1)).toBe("May not stay disabled after restart.");
  });
});

describe("what a mod adds", () => {
  test("its actions run as the mod, those its worker registered too", async () => {
    await open();
    choose("Git Tools");
    press("action-fetch");
    press("action-extra");
    expect(of("mod.action")).toEqual([{ type: "mod.action", mod_id: "git", action_id: "fetch" }, { type: "mod.action", mod_id: "git", action_id: "extra" }]);
  });

  test("its pane is live while it runs as approved", async () => {
    await open();
    choose("Git Tools");
    expect(named("ModSlot").map((one) => one.args)).toEqual([["mods-git-main", { mod: "git", pane: "main" }]]);
    change({ mods: { items: [] } });
    expect(named("ModSlot")).toEqual([]);
    expect(said()).toContain("It is shown while the mod runs.");
  });

  test("a command pane is typed into a new shell, each word quoted, and the user presses Return", async () => {
    await open();
    choose("Git Tools");
    press("launch-tui");
    press("launch-tui");
    await settle();
    expect(sent.slice(-2)).toEqual([{ type: "new_shell_tab", session: 7, cwd: "/w/app" }, { type: "send_text", tab_id: 41, text: "lazygit --path 'it'\\''s here'" }]);
    expect(of("send_text")[0].text).not.toContain("\n");
    expect(views.ui.mods_open).toBe(false);
    expect(toasts.at(-1)).toContain("Press Return");
  });

  test("a word of a manifest stays one word of the shell", () => {
    for (const word of ["a b", "$(id)", "`id`", "a;b", "A=1", "~", "*", "it's", '"', "\\", ""]) {
      const { stdout } = Bun.spawnSync(["/bin/sh", "-c", `printf '<%s>' ${model.commandLine({ command: word, args: [word] })}`]);
      expect(stdout.toString()).toBe(`<${word}><${word}>`);
    }
  });

  test("nothing runs without a session, or of a mod that does not run", async () => {
    await open({ sessions: { current: 0 } });
    choose("Git Tools");
    expect(last(button("launch-tui"), "disabled")).toBe(true);
    change({ sessions: { current: 7 }, atlas: { mods: { enabled: true, items: [{ ...GIT, hold: "disabled", status: "disabled" }] } } });
    expect(["action-fetch", "launch-tui"].map((id) => last(button(id), "disabled"))).toEqual([true, true]);
  });

  test("its links and events are listed", async () => {
    await open();
    choose("Git Tools");
    for (const text of ["[0-9a-f]{40}", "Opens its pane tui", "/pull/", "Runs its action fetch", "tab.*"]) expect(said()).toContain(text);
  });
});

describe("the keyboard", () => {
  const key = (keystroke: string) => draw().flatMap((one) => one.calls).filter((call) => call.name === "on_key_down").forEach((call) => call.args[0]({ keystroke }, cx));

  for (const [who, slices] of [["the core", { navigation: { left_tab: "mods" } }], ["a panel", { ui: { mods_open: true } }]] as const) {
    test(`goes to the search when ${who} opens the page, and once`, async () => {
      start(Mods);
      await settle();
      expect(focused).toBeUndefined();
      change(slices);
      await settle();
      expect(focused).toBe(view.search);
      focused = "a filter";
      change({ atlas: { mods: { enabled: true, items: [{ ...GIT, hash: HASH("x") }] } } });
      await settle();
      expect(focused).toBe("a filter");
    });
  }

  test("goes to the page itself while there is no search, which is where its keys are heard", async () => {
    await open({ atlas: { mods: { enabled: true, items: [] } }, mods: { items: [] } });
    expect(focused).toBe(view.keys);
    const [heard] = draw().filter((one) => one.calls.some((call) => call.name === "on_key_down"));
    expect(all({ drawn: heard }).filter((one) => last(one, "track_focus") === view.keys)).toHaveLength(1);
  });

  test("goes to it again the next time, and not to one that was closed at once", async () => {
    await open();
    change({ ui: { mods_open: false } });
    focused = "the terminal";
    change({ ui: { mods_open: true } });
    change({ ui: { mods_open: false } });
    await settle();
    expect(focused).toBe("the terminal");
    change({ ui: { mods_open: true } });
    await settle();
    expect(focused).toBe(view.search);
  });

  test("Escape closes the page whoever opened it, but not under a question", async () => {
    await open({ navigation: { left_tab: "mods" } });
    choose("Git Tools");
    press("mod-disable");
    key("escape");
    expect(views.ui.mods_open).toBe(true);
    view.question.close();
    key("a");
    expect(views.ui.mods_open).toBe(true);
    key("escape");
    expect(views.ui.mods_open).toBe(false);
    expect(of("set_left_tab")).toEqual([{ type: "set_left_tab", tab: "sessions", keep_layout: true }]);
  });
});

describe("the window goes on to something else", () => {
  /** What each does to the store. */
  const ELSEWHERE: Record<string, any> = {
    "Show Jobs": { navigation: { left_tab: "jobs" } },
    "All Jobs": { navigation: { left_tab: "all_jobs" } },
    Services: { navigation: { left_tab: "services" } },
    "Toggle Atlas": { atlas: { open: true } },
    "a page of Atlas's": { navigation: { focus_widget: "atlas", focus_target: "inbox" } },
    "a new job": { navigation: { focus_widget: "jobs", focus_target: "new" } },
    "a part of Settings": { navigation: { focus_widget: "settings_tools" } },
    "Settings, by a panel": { ui: { settings_open: true } },
    "Jobs, by a panel": { ui: { jobs_open: true } },
    "Atlas, by a panel": { ui: { atlas_open: true } },
  };
  for (const [name, slices] of Object.entries(ELSEWHERE)) {
    test(`${name} closes a page that a panel opened, and its question`, async () => {
      await open();
      choose("Git Tools");
      press("mod-disable");
      const over = new State("OverlayState", []); // what was opened there
      over.open();
      change(slices);
      expect([view.question.is_open(), over.is_open()]).toEqual([false, true]);
      await settle();
      expect(views.ui.mods_open).toBe(false);
      expect(shown).toHaveLength(1);
      // and it can be opened over that again
      change({ ui: { mods_open: true } });
      await settle();
      expect(named("WorkspacePage")).toHaveLength(1);
      expect(views.ui.mods_open).toBe(true);
    });
  }

  test("the core's own column going back to the sessions closes it too", async () => {
    await open({ navigation: { left_tab: "mods" } });
    change({ navigation: { left_tab: "sessions" } });
    await settle();
    expect(named("WorkspacePage")).toEqual([]);
  });

  test("a page that the core opened stays the core's, without its question", async () => {
    await open({ ui: {}, navigation: { left_tab: "mods" } });
    choose("Git Tools");
    press("mod-disable");
    change({ atlas: { open: true } });
    await settle();
    expect(view.question.is_open()).toBe(false);
    expect(of("set_left_tab")).toEqual([]);
  });

  test("what is no other page leaves it open", async () => {
    await open({ atlas: { open: true }, ui: { mods_open: true, jobs_open: true } });
    choose("Git Tools");
    press("mod-disable");
    for (const slices of [{ navigation: { left_tab: "mods" } }, { navigation: { focus_widget: "palette" } }, { atlas: { open: false } }, { ui: { jobs_open: false } }, { sessions: { current: 9 } }]) change(slices);
    await settle();
    expect([views.ui.mods_open, view.question.is_open()]).toEqual([true, true]);
  });
});

describe("answers that come late", () => {
  test("draw the page they are for, though a hook of the store opened it", async () => {
    const waiting: any = {};
    for (const type of ["mod_list", "atlas_overview"]) answers[type] = () => new Promise((done) => (waiting[type] = done));
    start(Mods);
    await settle();
    change({ navigation: { left_tab: "mods" } });
    await settle();
    const has = (id: string) => shown.some((one) => one.args[0] === id);
    expect([has("mods-page"), has("mods-folder")]).toEqual([true, false]);
    waiting.mod_list({ ok: false, error: "it is busy" });
    waiting.atlas_overview({ ok: true, data: { paths: { mods_dir: FOLDER } } });
    await settle(); // and nothing here draws it, nor does the store change
    expect(has("mods-folder")).toBe(true);
    expect(last(shown.find((one) => one.component === "Text" && one.args[0] === "Could not read the mods: it is busy"), "ink")).toBe("danger");
  });

  /** `mod_list` is answered by hand, in any order. */
  const byHand = () => {
    const waiting: ((mods: any[]) => Promise<void>)[] = [];
    answers.mod_list = () => new Promise((done) => waiting.push((mods) => (done({ ok: true, data: { mods } }), settle())));
    return waiting;
  };
  const adds = (label: string) => [{ ...GIT, contributes: { ...ADDS, actions: [{ id: "fetch", label }] } }];

  test("an older list never takes the place of a newer one", async () => {
    const waiting = byHand();
    await open({ mods: { items: [] } });
    choose("Git Tools");
    view.read();
    await waiting[1](adds("Newer"));
    await waiting[0](adds("Older"));
    expect(said()).toContain("Newer");
    expect(said()).not.toContain("Older");
  });

  test("one of an earlier visit is dropped", async () => {
    const waiting = byHand();
    await open({ mods: { items: [] } });
    change({ ui: { mods_open: false } });
    change({ ui: { mods_open: true } });
    await settle();
    expect(waiting).toHaveLength(2);
    await waiting[0](adds("older"));
    expect(view.adds).toBeNull();
    change({ ui: { mods_open: false } });
    await waiting[1](adds("older")); // while it is closed
    expect(view.adds).toBeNull();
    change({ ui: { mods_open: true } });
    await settle();
    await waiting[2](adds("newer"));
    choose("Git Tools");
    expect(said()).toContain("newer");
  });

  test("what was said of another version is not shown for this one", async () => {
    const waiting = byHand();
    await open({ mods: { items: [] } });
    choose("Git Tools");
    await waiting[0](adds("of the old version"));
    change({ atlas: { mods: { enabled: true, items: [{ ...GIT, hash: HASH("x"), approved_hash: HASH("x") }] } } });
    expect(said()).not.toContain("of the old version");
    await settle();
    expect(waiting).toHaveLength(2); // the new version was asked about
    await waiting[1]([{ ...GIT, hash: HASH("x"), approved_hash: HASH("x"), contributes: { ...ADDS, actions: [{ id: "fetch", label: "of the new version" }] } }]);
    expect(said()).toContain("of the new version");
  });

  test("a shell that opened after the page was closed and opened again gets its command, and leaves the page", async () => {
    await open();
    choose("Git Tools");
    let opened: any;
    answers.new_shell_tab = () => new Promise((done) => (opened = done));
    press("launch-tui");
    choose("Bad One");
    change({ ui: { mods_open: false } });
    change({ ui: { mods_open: true } });
    opened({ ok: true, created_id: 41 });
    await settle();
    expect(of("send_text")).toHaveLength(1);
    expect(views.ui.mods_open).toBe(true);
  });
});

// ---- the example mods ----

/** What a manifest's sections may have (`mod_action_key`, `mod_pane_key`, `mod_link_key`, src/core/mod_host.odin). */
const SECTIONS: Record<string, string[]> = {
  actions: ["id", "label", "shortcut", "description", "handler"],
  events: ["match"],
  panes: ["id", "title", "entry", "command", "args", "cwd", "kind", "placement"],
  link_handlers: ["id", "pattern", "action", "pane"],
};
const TOP = ["id", "version", "api", "name", "description", "created_by", "claim", "metric", "baseline_metric", "enabled", "icon", "open", "capabilities"];
const manifest = (id: string): any => Bun.TOML.parse(read(`${EXAMPLES}/${id}/mod.toml`));
const SCRIPTED = ["blocked-permission-bell", "finished-sessions-panel", "git-fetch-all", "worktree-session"];
const IDS = [...SCRIPTED, "lazygit-pane"].sort();
const files = (id: string) => (readdirSync(`${EXAMPLES}/${id}`, { recursive: true }) as string[]).filter((file) => /\.\w+$/.test(file)).sort();

describe("the example mods", () => {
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

/** A mod's worker over the real `deck`: `core` answers its commands. */
async function worker(id: string, core: (command: any) => any = () => ({})) {
  const calls: any[] = [];
  const logs: string[] = [];
  const said: any[] = [];
  const { events = [], actions = [], capabilities } = manifest(id);
  const context = createContext({});
  const host = {
    call(text: string) {
      const command = JSON.parse(text);
      const known = COMMANDS.get(command.type);
      if (!known) throw new Error(`no command ${command.type}`);
      for (const name of Object.keys(command)) if (name !== "type" && !known.args.some((arg) => arg.name === name || arg.name.split(" ").includes(name))) throw new Error(`${command.type} takes no ${name}`);
      if (command.type === "mod_register_action") return JSON.stringify({ ok: true, data: { actions: actions.filter((one: any) => (one.handler ?? one.id) === command.action_id).map((one: any) => one.id) } });
      calls.push(command);
      return JSON.stringify({ ok: true, ...core(command) });
    },
    log: (line: string) => void logs.push(line),
  };
  const driver = runInContext(read(`${REPO}src/js_sandbox/prelude.js`), context)(host, { mode: "mod", args: [], events: events.map((one: any) => one.match) });
  context.fail = (error: any) => said.push(error);
  await runInContext(`(async () => {"use strict";${read(`${EXAMPLES}/${id}/worker/main.js`)}\n})().catch(fail)`, context);
  await settle();
  driver.loaded();
  expect(said).toEqual([]);
  return {
    calls, logs, capabilities,
    async send(name: string, event: any = {}) {
      driver.dispatch(name, event, event.action_id);
      await settle();
    },
    act: async (action_id: string, more: any = {}) => (driver.dispatch("mod.action", { action_id, ...more }, action_id), await settle()),
    of: (type: string) => calls.filter((one) => one.type === type),
  };
}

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
let asked: string[] = [];
let reply: any = { ok: true };
const MOD: Record<string, any> = {
  "gpui-kit": { View: class {} },
  "deckhand-ui": make(FOR_MODS, elements(["tooltip", "on_mouse_down_out", "on_drop"])),
  deckhand: { watch, store: { getState: () => views }, action: async (id: string) => (asked.push(id), reply) },
};

describe("the examples' panes", () => {
  const pane = async (id: string, slices: any = {}) => {
    asked = [];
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
