// The work area, on the new core. (What draws it, and what it sends to: work.ts.)
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { all, last, ROOT } from "./load";
import {
  agent, agentTab, begin, box, BOX, button, by, can, CAN, change, checkout, click, core, cx, doc, document_, does, draw, end, FILES, form, front, harness, has, inFront, inUi, isOff, item, items, label, LATER, machine, menuOf, model, named, NEVER,
  nothings, OFF, offered, ON, one, page, pick, plugin as modOf, press, project, proposals, ran, read, redrawn, refuse, run, says, SEEN, sent, SESSION, session, setUi, settle, shell, show, showAgent, showPanes, showSession, showTab, split, start, start_,
  starts, store, submit, surfaces, tab, TABS, toasted, tools, took, tree, work, workspaces,
} from "./work";
beforeEach(begin);
afterEach(end);

const PANEL = `${ROOT}panels/work`;
const FILES_OF_IT = readdirSync(PANEL).filter((file) => file.endsWith(".js"));
/** A handler of a box, by its name. */
const on = (id: string, name: string) => box(id).calls.find((call) => call.name === name)?.args.at(-1);

/** What of the old core, or of what no panel may send, a script has. */
function faults(source: string): string[] {
  const code = source.replace(/\/\*[^]*?\*\//g, "").replace(/(^|\s)\/\/.*$/gm, "");
  const slices = ["desk", "sessions", "projects", "settings", "navigation", "jobs", "atlas", "notifications", "status", "usage", "tabs", "panes", "agents", "files", "docs", "mods"];
  const types = [...code.matchAll(/\btype:\s*([^,}]*)/g)].flatMap(([, given]) => [...given.matchAll(/"([\w.]+)"/g)].map(([, type]) => type));
  return [
    ...types.filter((type) => !CAN.includes(type)).map((type) => (NEVER.has(type) ? `never from a panel: ${type}` : `no command: ${type}`)),
    ...[...code.matchAll(/["']([a-z]+(?:\.[a-z_]+)+)["']/g)].map(([, name]) => name).filter((name) => NEVER.has(name)).map((name) => `names ${name}`),
    ...[...code.matchAll(new RegExp(`\\b(?:s|state|getState\\(\\))\\??\\.(${slices.join("|")})\\b`, "g"))].map(([read]) => `reads ${read}`),
    ...[...code.matchAll(/\{([^{}]*)\}\s*=\s*(?:s|state|store\.getState\(\))\s*[;,]/g)].filter(([, names]) => names.split(",").some((name) => !["views", "ui"].includes(name.split(":")[0].trim()))).map(([taken]) => `takes ${taken}`),
    ...[...code.matchAll(/\b(tab_id|created_id|needs_confirmation|comments_ask|pi_session_id|main_tab|current_session)\b/g)].map(([, name]) => `the old core's ${name}`),
  ];
}

describe("the panel's files", () => {
  test("the manifest names the work slot, which the layout has", () => {
    expect(JSON.parse(read("panels/work/panel.json"))).toEqual({ slot: "work", order: 0 });
    expect(read("layouts/main.json")).toContain('"work"');
  });

  test("every script keeps to the kit, with no exception, and says no `any`", () => {
    expect(FILES_OF_IT).toContain("main.js");
    for (const file of FILES_OF_IT) {
      const source = read(`panels/work/${file}`);
      expect([file, lint(source, file), source.includes("kit-lint-allow"), /[{<|(,]\s*any\b/.test(source)]).toEqual([file, [], false, false]);
    }
  });

  test("no script reads the old core's views, or sends what is the old core's or never a panel's", () => {
    for (const file of FILES_OF_IT) expect([file, faults(read(`panels/work/${file}`))]).toEqual([file, []]);
    // each of them is found
    for (const planted of [
      "const id = s.desk.current_session;", "watch((s) => s.tabs?.items)", "store.getState().settings.harnesses", "const { sessions } = s;", 'send({ type: "close_tab", tab })', 'send({ type: open ? "tab.keep" : "focus_tab", tab })',
      'send({ type: "confirm.accept", ask })', 'const answer = "ask.answer";', "opened.created_id",
    ]) expect([planted, faults(planted).length > 0]).toEqual([planted, true]);
    expect(faults('const { views, ui } = s; const { desk } = s.views; send({ type: "tab.close", tab }); // s.desk')).toEqual([]);
  });
});

describe("what a tab shows", () => {
  test("every kind of tab has its surface", () => {
    const kinds: [object, string | null][] = [
      [{ kind: "agent" }, "terminal"], [{ kind: "shell" }, "terminal"], [{ kind: "doc", view: "editor" }, "editor"], [{ kind: "doc", view: "diff" }, "diff"], [{ kind: "doc", view: "image" }, "image"], [{ kind: "doc", view: "page" }, "markdown"],
      [{ kind: "changes" }, "diff"], [{ kind: "browser" }, "browser"], [{ kind: "app" }, "app"], [{ kind: "of a newer core" }, null], [{ kind: "doc", view: "of a newer core" }, null],
    ];
    for (const [shows, surface] of kinds) expect([shows, model.surfaceKindOf({ shows })]).toEqual([shows, surface]);
    const every = read("types/deckhand.d.ts").match(/type SurfaceKind = (.*);/)![1].match(/\w+/g)!;
    expect(new Set(kinds.map(([, surface]) => surface).filter(Boolean))).toEqual(new Set(every));
    const newer = all(work.surface(work.session.value, { shows: { kind: "of a newer core" }, title: "Board" }));
    expect(newer.map((it) => [it.component, it.args[0], last(it, "description")])).toEqual([["EmptyState", "Board", "This tab has a page of its own."]]);
  });

  test("the surface is the tab's: its id, its kind and its session, as the core writes them", async () => {
    expect(named("Surface").map((it) => it.args)).toEqual([["tab-tab_70", { kind: "terminal", tab: "tab_70", session: "ses_7" }]]);
    await front(80);
    for (const [view, kind] of [["editor", "editor"], ["diff", "diff"], ["image", "image"]]) {
      await showTab(80, { shows: { view } });
      expect(named("Surface").map((it) => it.args)).toEqual([["tab-tab_80", { kind, tab: "tab_80", session: "ses_7" }]]);
    }
  });

  test("its id stays wherever the tab goes and whatever else changes", async () => {
    await showTab(70, { title: "Other", mark: "error", pinned: true });
    expect(surfaces()).toEqual(["tab-tab_70"]);
    await showPanes(split());
    expect(surfaces()).toEqual(["tab-tab_70", "tab-tab_72", "tab-tab_73"]);
    await showPanes(split({}, { 1: 71, 2: 70 }, { 1: [71], 2: [72, 70] }));
    expect(surfaces()).toEqual(["tab-tab_71", "tab-tab_70", "tab-tab_73"]);
  });
});

describe("the panes", () => {
  test("one pane fills the area and has no controls of a split", () => {
    expect(box("pane-pane_1")).toBeDefined();
    expect(draw().some((it) => String(last(it, "id")).startsWith("split-"))).toBe(false);
  });

  test("one without tabs says so, and a shell is at hand", async () => {
    await showPanes({ main: { nodes: [{ kind: "pane", pane: "pane_1", tabs: [] }], focused: "pane_1" } });
    expect(nothings()).toEqual(["No tab is open"]);
    await press("empty-shell");
    expect(took()).toEqual([{ type: "shell.open", session: "ses_7" }]);
  });

  test("while the core's word on the panes is not there the tabs are, and nothing can be moved", async () => {
    await start({ panes: undefined });
    expect([surfaces(), nothings()]).toEqual([["tab-tab_70"], []]);
    await press("session-menu");
    expect(offered()).toEqual(["handoff", "restart", "close-session"]);
    expect(draw().flatMap((it) => it.calls).filter((call) => call.name === "drag_paths")).toEqual([]);
    await pick("new-tab-", "shell");
    expect(took()).toEqual([{ type: "shell.open", session: "ses_7" }]);
  });

  test("the tree is drawn as the core has it: right beside, down below, by its shares", async () => {
    await showPanes(split());
    const calls = (id: string) => box(id).calls.map((call) => call.name);
    expect(calls("split-split_50")).not.toContain("flex_col");
    expect(calls("split-split_51")).toContain("flex_col");
    const shares = (id: string) => box(id).calls.filter((call) => call.name === "child").map((call) => last(call.args[0].drawn, "flex_grow")).filter((part) => part !== undefined);
    expect(shares("split-split_50")).toEqual([0.6, 0.4]);
    expect(shares("split-split_51")).toEqual([0.3, 0.7]);
    // each strip has the tabs of its own pane
    for (const [pane, titles] of [["pane_1", ["Fix the release", "zsh"]], ["pane_2", ["localhost"]], ["pane_3", ["PLAN.md"]]] as const)
      expect(last(box(`tabs-${pane}`), "children").map((it: any) => String(last(all(it).find((row) => last(row, "label"))!, "label")).replace(", in front", ""))).toEqual([...titles]);
  });

  test("splitting, zooming and closing a pane name that pane", async () => {
    await pick("session-menu", "split-right");
    await pick("session-menu", "split-down");
    const beside = (direction: string, pane: string) => ({ type: "pane.split", pane, direction, content: { shell: {} } });
    expect(took()).toEqual([beside("right", "pane_1"), beside("down", "pane_1")]);
    expect(offered()).not.toContain("zoom"); // of one pane
    await press("tab-menu-pane_1");
    expect(items().map((it) => it.id)).not.toContain("close-pane");
    await showPanes(split({ focused: "pane_2" }));
    await pick("session-menu", "split-right");
    await pick("tab-menu-pane_3", "split-down"); // its only tab stays: a shell goes beside it
    await pick("tab-menu-pane_3", "zoom");
    await pick("tab-menu-pane_2", "close-pane");
    expect(took()).toEqual([beside("right", "pane_2"), beside("down", "pane_3"), { type: "pane.zoom", pane: "pane_3", zoom: true }, { type: "pane.close", pane: "pane_2" }]);
  });

  test("a zoomed pane is alone until it is not", async () => {
    await showPanes(split({ focused: "pane_3", zoomed: "pane_3" }));
    expect([surfaces(), says("Zoomed")]).toEqual([["tab-tab_73"], true]);
    await pick("tab-menu-pane_3", "zoom");
    await press("session-menu");
    expect(item("zoom").label).toBe("Unzoom");
    await run("zoom");
    expect(took()).toEqual(Array(2).fill({ type: "pane.zoom", pane: "pane_3", zoom: false }));
  });

  test("a press in another pane focuses it, one in the focused pane sends nothing", async () => {
    await showPanes(split());
    expect(on("pane-pane_1", "on_mouse_down")).toBeUndefined();
    await does(on("pane-pane_2", "on_mouse_down"), {});
    expect(took()).toEqual([{ type: "pane.focus", pane: "pane_2" }]);
  });

  test("a divider follows the pointer, and the core hears where it was let go", async () => {
    await showPanes(split());
    const share = () => last(box("split-split_51").calls.find((call) => call.name === "child")!.args[0].drawn, "flex_grow");
    expect(on("split-split_51", "on_mouse_move")).toBeUndefined();
    await does(on("divider-split_51", "on_mouse_down"), {});
    const move = (y: number, pressed_button: string | null = "left") => does(on("split-split_51", "on_mouse_move"), { local_position: { x: 0, y }, bounds: { width: 100, height: 200 }, pressed_button });
    await move(100);
    expect(share()).toBe(0.5);
    await move(20, null);
    expect(share()).toBe(0.5);
    await move(1000);
    expect(share()).toBe(0.95);
    await move(-5);
    expect(share()).toBe(0.05);
    expect(took()).toEqual([]);
    // it stays there until the core has an answer, whose share it is then
    core.on("pane.resize", () => LATER);
    await does(on("split-split_51", "on_window_mouse_up"), {});
    expect([took(), share()]).toEqual([[{ type: "pane.resize", split: "split_51", per_mille: 50 }], 0.05]);
    core.finish(core.running("pane.resize"), {});
    await settle();
    expect(share()).toBe(0.3);
    // twice: the two sides get the same, and the pointer has nothing in its hand
    core.on("pane.resize", () => ({}));
    await does(on("divider-split_51", "on_mouse_down"), { click_count: 2 });
    expect(took()).toEqual([{ type: "pane.resize", split: "split_51", per_mille: 500 }]);
    expect(on("split-split_51", "on_mouse_move")).toBeUndefined();
  });

  test("the pane beside one is the one behind its edge, at its middle", () => {
    const { main } = split() as any;
    const beside = (layout: any, pane: string) => Object.fromEntries(["left", "right", "up", "down"].map((side) => [side, model.paneBeside(layout, pane, side)]).filter(([, id]) => id));
    // (the middle of the first is at 0.5, and the third begins at 0.3)
    expect(["pane_1", "pane_2", "pane_3"].map((pane) => beside(main, pane))).toEqual([{ right: "pane_3" }, { left: "pane_1", down: "pane_3" }, { left: "pane_1", up: "pane_2" }]);
    // whatever the tree is: each way back from a neighbour that is as wide leads home, and there is none past an edge
    const node = (kind: string, id: string, within?: string, more: object = {}) => ({ kind, [kind === "pane" ? "pane" : "split"]: id, ...(within && { within }), ...(kind === "pane" ? { tabs: [] } : { side_by_side: true, per_mille: 500 }), ...more });
    const grid = { focused: "pane_1", nodes: [node("split", "split_1"), node("split", "split_2", "split_1", { side_by_side: false }), node("pane", "pane_1", "split_2"), node("pane", "pane_2", "split_2"), node("split", "split_3", "split_1", { side_by_side: false }), node("pane", "pane_3", "split_3"), node("pane", "pane_4", "split_3")] };
    expect(["pane_1", "pane_2", "pane_3", "pane_4"].map((pane) => beside(grid, pane))).toEqual([{ right: "pane_3", down: "pane_2" }, { right: "pane_4", up: "pane_1" }, { left: "pane_1", down: "pane_4" }, { left: "pane_2", up: "pane_3" }]);
  });
});

describe("the session's files", () => {
  test("are a set of panes of their own, as the core decides", async () => {
    await press("mode-ide");
    // (the core shows the set that the tab in front is in, so that comes to the front)
    expect([took(), inUi()]).toEqual([[{ type: "view.left_tab", tab: "files", keep_layout: true }, { type: "tab.focus", tab: "tab_80" }], { ide_open: true, ide_tab: "tree" }]);
    await show({ desk: { ...SEEN.desk, left_tab: "files", tab: "tab_80" } });
    expect([last(button("mode-ide"), "selected"), Boolean(label("logo.png")), Boolean(label("zsh"))]).toEqual([true, true, false]);
    await press("new-tab-pane_5"); // a shell is no neighbour of a file
    expect(offered()).toEqual(["changes", "editor", "markdown"]);
    await press("mode-ide");
    expect([took(), inUi().ide_open]).toEqual([[{ type: "view.left_tab", tab: "sessions", keep_layout: true }, { type: "tab.focus", tab: "tab_70" }], false]);
  });

  test("without one open the IDE is beside the session, and goes again", async () => {
    await start({ desk: { ...SEEN.desk, left_tab: "files" }, panes: { ses_7: { main: one().main } } });
    expect([last(button("mode-ide"), "selected"), surfaces()]).toEqual([true, ["tab-tab_70"]]);
    await press("mode-ide");
    expect(took()).toEqual([{ type: "view.left_tab", tab: "sessions", keep_layout: true }]);
    // refused, nothing else moves
    core.on("view.left_tab", () => refuse("not_now", "Not now."));
    await press("mode-ide");
    expect([took().length, toasted]).toEqual([1, [["Not now.", "danger"]]]);
  });

  test("the drawer stays through pending navigation from Files and closes when the page arrives", async () => {
    await start({ desk: { ...SEEN.desk, left_tab: "files", tab: "tab_80" } }, { ide_open: true });
    setUi({ plugins_open: true, plugins_pending: true });
    await settle();
    expect(inUi().ide_open).toBe(true);
    await show({ desk: { ...SEEN.desk, left_tab: "plugins", tab: "tab_80" } });
    expect(inUi().ide_open).toBe(false);
  });

  test("a split there takes the tab in front along, and needs another to stay", async () => {
    await front(80);
    await pick("session-menu", "split-right");
    expect(took()).toEqual([{ type: "pane.split", pane: "pane_5", direction: "right", content: { move: "tab_80" } }]);
    await showPanes({ ...one(), files: { nodes: [{ kind: "pane", pane: "pane_5", tabs: ["tab_80"], active: "tab_80" }], focused: "pane_5" } });
    await press("session-menu");
    expect(offered()).not.toContain("split-right");
  });
});

describe("a folder that is no project", () => {
  // of a folder that was opened by itself there are only files, so its session has no main tab
  const FOLDER = {
    desk: { atlas_open: false, left_tab: "files", session: "ses_9", tab: "tab_10", back_to: "ses_7" },
    sessions: { ...SEEN.sessions, ses_9: { ...session(9, "", ["tab_10"], { folder: "/me/scratch" }), main: undefined } },
    tabs: { ...SEEN.tabs, tab_10: doc(10, "main.rs", "editor", { session: "ses_9" }) },
    docs: by("doc", document_(10)),
    panes: { ses_9: { main: { nodes: [{ kind: "pane", pane: "pane_3", tabs: [] }], focused: "pane_3" }, files: { nodes: [{ kind: "pane", pane: "pane_4", tabs: ["tab_10"], active: "tab_10" }], focused: "pane_4" } } },
  };

  test("has its header, its files and the way back", async () => {
    await start(FOLDER);
    expect([nothings(), says("Files"), last(button("project"), "label")]).toEqual([[], true, "scratch"]);
    expect(named("Surface").map((it) => it.args)).toEqual([["tab-tab_10", { kind: "editor", tab: "tab_10", session: "ses_9" }]]);
    await press("back");
    await press("close-tab_10");
    await pick("session-menu", "close-session");
    expect(took()).toEqual([{ type: "session.focus", session: "ses_7" }, { type: "tab.close", tab: "tab_10" }, { type: "session.close", session: "ses_9" }]);
    expect(offered()).not.toContain("handoff");
    expect([has("rename"), has("pin")]).toEqual([false, false]);
    await press("mode-ide"); // it has no panes of its own to show
    expect(took()).toEqual([{ type: "session.focus", session: "ses_7" }]);
    await show({ desk: { ...FOLDER.desk, back_to: undefined } });
    await press("mode-ide");
    expect([has("back"), took()]).toEqual([false, [{ type: "session.show_none" }]]);
  });

  test("before a file of it is open it says that, and leads to the explorer", async () => {
    await start({ ...FOLDER, sessions: { ses_9: { ...FOLDER.sessions.ses_9, tabs: [], active: undefined } }, panes: { ses_9: { main: FOLDER.panes.ses_9.main } } });
    expect(nothings()).toEqual(["No file is open"]);
    await press("empty-explorer");
    expect(inUi()).toEqual({ ide_open: true, ide_tab: "tree" });
  });

  test("does not stand for Atlas, or for nothing", async () => {
    for (const desk of [{ ...FOLDER.desk, atlas_open: true }, { atlas_open: false, left_tab: "files" }]) {
      await start({ ...FOLDER, desk, sessions: {}, atlas: { ...SEEN.atlas, session: undefined } });
      expect([nothings(), named("Surface")]).toEqual([["Nothing is open"], []]);
    }
  });
});

describe("a session of another machine", () => {
  const at = (id: string) => `${id}@${BOX}`;
  const FAR = {
    desk: { atlas_open: false, left_tab: "sessions", session: at("ses_7"), tab: at("tab_70") },
    sessions: { [at("ses_7")]: { ...session(7, "Far away", [at("tab_70"), at("tab_71")], { conversation: at("conv_abc"), project: at("prj_2") }), session: at("ses_7") } },
    tabs: by("tab", agentTab(at("70"), "Far away", {}, { session: at("ses_7") }), shell(at("71"), "zsh", { session: at("ses_7") })),
    agents: by("agent", agent(at("70"), "claude")),
    projects: by("project", project(at("prj_2"), "server", { launch_revision: "rev-1" })),
    panes: { [at("ses_7")]: { main: { nodes: [{ kind: "pane", pane: at("pane_7"), tabs: [at("tab_70"), at("tab_71")], active: at("tab_70") }], focused: at("pane_7") } } },
    workspaces: workspaces({ machines: [machine(BOX, "Studio")] }),
  };
  const is = (state: string) => show({ workspaces: workspaces({ machines: [machine(BOX, "Studio", state)] }) });
  beforeEach(() => start(FAR));

  test("a new shell names no pane, as those are the other machine's", async () => {
    await pick(`new-tab-${at("pane_7")}`, "shell");
    expect(took()).toEqual([{ type: "shell.open", session: at("ses_7") }]);
    expect(offered()).toEqual(["shell"]); // its files and pages are over there
  });

  test("nothing of it splits or moves", async () => {
    await press("session-menu");
    expect(items().map((it) => it.id)).toEqual(["handoff", "restart", "close-session"]);
    expect(draw().flatMap((it) => it.calls).filter((call) => call.name === "drag_paths")).toEqual([]);
    // the Finder's files are nothing to it, and the window, which opens what nothing takes, does not hear of them
    const drops = draw().filter((it) => last(it, "on_drop"));
    for (const it of drops) await does(last(it, "on_drop"), { paths: ["/a.txt"] });
    expect([drops.map((it) => it.component), took()]).toEqual([["div"], []]);
    await press(`tab-menu-${at("pane_7")}`);
    expect(items().map((it) => it.id)).toEqual(["message", "mute", "restart", "close-session", "close-others"]);
  });

  test("it has no IDE: nothing leads to an unrelated project's files", async () => {
    expect([has("mode-ide"), has("rename")]).toEqual([false, false]);
    for (const mode of ["jobs", "tools", "settings"]) await press(`mode-${mode}`);
    expect([took(), ran]).toEqual([[], ["show_jobs", "show_tools", "show_project_settings"]]);
  });

  test("its machine is named, and one that is not connected says so over the panes", async () => {
    expect([says("Studio"), surfaces().length, has("machine-again")]).toEqual([true, 1, false]);
    for (const [state, words] of [["offline", "offline"], ["stale", "not heard of for a while"]]) {
      await is(state);
      expect([says(`On Studio · ${words}`), nothings(), surfaces()]).toEqual([true, ["Output unavailable"], []]);
      await press("machine-again");
      expect(took()).toEqual([{ type: "machine.connect", machine: BOX }]);
    }
    for (const state of ["needs_login", "not_installed", "refused"]) {
      await is(state);
      setUi({ machines_open: null });
      expect(has("machine-again")).toBe(false);
      await press("machine-show"); // what is asked for there is not asked here
      expect([state, inUi().machines_open, took()]).toEqual([state, true, []]);
    }
    await is("connecting");
    expect([says("On Studio · connecting…"), has("machine-again"), has("machine-show")]).toEqual([true, false, false]);
    // one that is on no list any more is not taken for this machine
    await show({ workspaces: workspaces() });
    expect([says("On another machine · not connected"), surfaces()]).toEqual([true, []]);
  });
});

describe("the mods' panes", () => {
  const pane = (id: string, more = {}) => ({ id, title: id.toUpperCase(), kind: "panel", placement: "tab", entry: `ui/${id}.js`, ...more });
  const MODS = { notes: modOf("notes", [pane("board"), pane("side", { placement: "split" }), pane("ask", { placement: "modal" }), { id: "log", title: "Log", kind: "terminal", placement: "tab", argv: ["git", "log"] }]), quiet: modOf("quiet", [pane("still")], "disabled") };
  const slots = () => named("ModSlot").map((it) => it.args);

  test("one that is made to be a tab is in the strip, and opens there", async () => {
    expect(label("BOARD")).toBeUndefined();
    await show({ plugins: MODS });
    expect(["BOARD", "SIDE", "ASK", "Log", "STILL"].filter(label)).toEqual(["BOARD"]);
    expect([last(label("BOARD"), "label"), slots()]).toEqual(["BOARD, mod notes", []]);
    await click("BOARD");
    expect([slots(), surfaces(), inFront()]).toEqual([[["mod-notes-board", { mod: "notes", pane: "board" }]], [], ["BOARD, mod notes"]]);
    expect(took()).toEqual([]); // the core has no such tab
  });

  test("a tab of the core's comes back over it, by a click or by the core", async () => {
    await show({ plugins: MODS });
    await click("BOARD");
    await click("Fix the release");
    expect([took(), slots(), inFront()]).toEqual([[{ type: "tab.focus", tab: "tab_70" }], [], ["Fix the release"]]);
    await click("BOARD");
    await showPanes(one(71));
    expect([slots(), inFront()]).toEqual([[], ["zsh"]]);
  });

  test("the core's tab that comes back does so without it, each time", async () => {
    await show({ plugins: MODS });
    for (let i = 0; i < 2; i++) {
      await click("BOARD");
      expect(inFront()).toEqual(["BOARD, mod notes"]);
      await showPanes(one(71));
      await showPanes(one(70));
      expect([slots(), inFront()]).toEqual([[], ["Fix the release"]]);
    }
    // nor does it when another session was on screen
    await click("BOARD");
    await show({ desk: { ...SEEN.desk, session: "ses_8", tab: "tab_90" } });
    await show({ desk: SEEN.desk });
    expect([slots(), inFront()]).toEqual([[], ["Fix the release"]]);
  });

  test("a change of the core's that leaves its tab in front leaves it there", async () => {
    await show({ plugins: MODS });
    await click("BOARD");
    await showTab(71, { title: "make" });
    await showPanes(split({ focused: "pane_2" }));
    expect(slots()).toHaveLength(1);
  });

  test("the menu of its strip has nothing of the tab under it", async () => {
    await show({ plugins: MODS });
    await showPanes(split());
    await press("tab-menu-pane_1");
    expect(offered()).toContain("restart");
    await click("BOARD");
    await run("restart"); // it was open meanwhile
    expect(took()).toEqual([]);
    await press("tab-menu-pane_1");
    expect(offered()).toEqual(["zoom", "close-pane"]);
    await click("Fix the release");
    await press("tab-menu-pane_1");
    expect(offered()).toContain("restart");
  });

  test("it is in one pane only, and goes with its mod", async () => {
    await show({ plugins: MODS });
    await showPanes(split());
    const tabs = () => named("Row").filter((it) => String(last(it, "label")).startsWith("BOARD, mod notes")).length;
    await click("BOARD");
    expect([tabs(), slots().length, surfaces()]).toEqual([1, 1, ["tab-tab_72", "tab-tab_73"]]);
    await showPanes(split({ zoomed: "pane_3" }));
    expect([tabs(), slots(), surfaces()]).toEqual([1, [], ["tab-tab_73"]]);
    await showPanes(split());
    expect(slots()).toHaveLength(1);
    await show({ plugins: {} });
    expect([tabs(), slots(), surfaces().length]).toEqual([0, [], 3]);
  });
});

describe("what can be done with a tab", () => {
  /** A right click on the tab, then the entry. */
  const choose = async (n: number, entry: string) => {
    await menuOf(n);
    expect([work.menus.palette.shown, offered()]).toEqual([true, expect.arrayContaining([entry])]);
    await run(entry);
    return took();
  };
  /** The main tab and three shells, in one pane. */
  const four = async (views: object = {}, ids = [70, 71, 74, 75]) =>
    show({ tabs: { ...SEEN.tabs, ...by("tab", ...[70, 71, 74, 75].map((n) => (n === 70 ? agentTab(n, `t${n}`) : shell(n, `t${n}`)))) }, sessions: { ...SEEN.sessions, ses_7: { ...SESSION, tabs: ids.map((n) => `tab_${n}`) } }, panes: { ses_7: { main: one(70, ids).main } }, ...views });
  const move = (id: number, pane: string, index?: number) => ({ type: "tab.move", tab: `tab_${id}`, pane, ...(index !== undefined && { index }) });

  test("the menu's commands are the core's own", async () => {
    await four();
    const moved = (direction: string) => [{ type: "pane.split", pane: "pane_1", direction, content: { move: "tab_74" } }];
    expect(await choose(74, "split-right")).toEqual(moved("right"));
    expect(await choose(74, "split-down")).toEqual(moved("down"));
    expect(await choose(74, "move-left")).toEqual([move(74, "pane_1", 1)]);
    expect(await choose(74, "move-right")).toEqual([move(74, "pane_1", 3)]);
    expect(await choose(74, "close")).toEqual([{ type: "tab.close", tab: "tab_74" }]);
    expect(await choose(74, "close-others")).toEqual([{ type: "tab.close", tab: "tab_71" }, { type: "tab.close", tab: "tab_75" }]);
    await showTab(74, { preview: true });
    expect(await choose(74, "keep")).toEqual([{ type: "tab.keep", tab: "tab_74" }]);
  });

  test("a tab goes to the pane beside its own", async () => {
    await showPanes(split());
    expect(await choose(71, "pane-right")).toEqual([move(71, "pane_3")]);
    expect(await choose(72, "pane-down")).toEqual([move(72, "pane_3")]);
    expect(items().map((it) => it.id)).not.toContain("keep");
    expect(offered()).toEqual(["split-right", "split-down", "move-next", "pane-left", "pane-down", "close"]);
    expect(await choose(72, "move-next")).toEqual([move(72, "pane_3")]);
    expect(await choose(73, "move-next")).toEqual([move(73, "pane_1")]); // round again
    // alone in its pane it stays there, and a shell is beside it
    expect(await choose(72, "split-right")).toEqual([{ type: "pane.split", pane: "pane_2", direction: "right", content: { shell: {} } }]);
  });

  test("an agent's tab restarts, and hears other agents or not", async () => {
    expect(await choose(70, "mute")).toEqual([{ type: "agent.mute", agent: "agt_70", muted: true }]);
    await showAgent({ muted: true });
    expect(await choose(70, "mute")).toEqual([{ type: "agent.mute", agent: "agt_70", muted: false }]);
    expect(await choose(70, "restart")).toEqual([{ type: "agent.restart", which: { kind: "one", agent: "agt_70" } }]);
    expect([await choose(70, "message"), inUi()]).toEqual([[], { message_open: true, message_to: { tab: "tab_70" } }]);
    for (const [more, why] of [[{ harness: "antigravity" }, "Antigravity takes none"], [{ harness: "codex", activity: { state: "exited", outcome: { result: "done", warnings: [] } } }, "Its agent is not running"]] as const) {
      await showAgent(more);
      await menuOf(70);
      expect(item("message")).toMatchObject({ disabled: true, detail: why });
    }
    await choose(71, "close");
    expect(items().map((it) => it.id).filter((id) => ["message", "mute", "restart"].includes(id))).toEqual([]);
    // of one that only starts nothing is known yet
    await show({ agents: {} });
    await menuOf(70);
    expect(items().map((it) => it.id).filter((id) => ["mute", "restart"].includes(id))).toEqual([]);
  });

  test("the main tab and a pinned one stay first and open", async () => {
    await four();
    await showTab(71, { pinned: true });
    await press("tab-menu-pane_1"); // of the tab in front
    expect(offered()).toEqual(["split-right", "split-down", "message", "mute", "restart", "close-session", "close-others"]);
    await run("close-session"); // which is how the main tab closes
    expect(took()).toEqual([{ type: "session.close", session: "ses_7" }]);
    expect(await choose(70, "close-others")).toEqual([{ type: "tab.close", tab: "tab_74" }, { type: "tab.close", tab: "tab_75" }]);
    await choose(74, "move-right");
    expect(offered()).not.toContain("move-left");
    await choose(75, "move-left");
    expect(offered()).not.toContain("move-right");
  });

  test("it goes by what is so when it is chosen", async () => {
    await four();
    await menuOf(74);
    await four({}, [70, 74, 75]);
    await run("move-right");
    expect(took()).toEqual([move(74, "pane_1", 2)]);
    await four({}, [70]);
    await run("close");
    expect(took()).toEqual([]);
    // one that can't be chosen any more does nothing, and has nothing to say about it
    await four();
    await menuOf(74);
    setUi(OFF);
    await settle();
    await run("move-right");
    expect([took(), toasted]).toEqual([[], []]);
  });

  test("closing others goes on past one that the user keeps, leaves out what is gone, and stops where something would be lost", async () => {
    await four();
    core.on("tab.close", ({ tab }) => (tab === "tab_71" ? refuse("declined") : {}));
    expect(await choose(70, "close-others")).toHaveLength(3);
    core.on("tab.close", ({ tab }) => (tab === "tab_71" && core.show({ tabs: { tab_70: SEEN.tabs.tab_70, tab_75: shell(75) } } as any), {}));
    expect(await choose(70, "close-others")).toEqual([{ type: "tab.close", tab: "tab_71" }, { type: "tab.close", tab: "tab_75" }]);
    await four();
    core.on("tab.close", () => refuse("unsent_comments"));
    expect(await choose(70, "close-others")).toEqual([{ type: "tab.close", tab: "tab_71" }]);
    expect(toasted).toEqual([]);
  });

  test("files dropped on a pane are typed into what runs there, and open in any other", async () => {
    await start({ sessions: { ses_7: { ...SESSION, folder: "/w/deckhand" } }, panes: { ses_7: split({}, { 1: 71 }) } });
    const drop = async (pane: string, paths = ["/work/a b.rs", "/work/c.rs"], finder = false) => (await does(last(named("DropArea", `drop-${pane}`)[0], "on_drop"), paths, finder), took());
    expect(await drop("pane_1")).toEqual([{ type: "terminal.send_text", tab: "tab_71", text: "'/work/a b.rs' '/work/c.rs' " }]);
    await showPanes(split());
    expect(await drop("pane_1")).toEqual([{ type: "terminal.send_text", tab: "tab_70", text: "'/work/a b.rs' '/work/c.rs' ", generated: true }]);
    // the Finder's: whole, also in the agent's folder, as Claude and pi take an image by its path
    const own = "/w/deckhand/shot.png";
    expect([(await drop("pane_1", [own], true))[0].text, (await drop("pane_1", [own]))[0].text]).toEqual([`'${own}' `, "shot.png "]);
    expect([await drop("pane_1", ["/a\u0007b"]), toasted.splice(0)]).toEqual([[], [["A name has a character that cannot be typed", "warning"]]]);
    await showAgent({ activity: { state: "exited", outcome: { result: "done", warnings: [] } } });
    expect([await drop("pane_1"), toasted.splice(0)]).toEqual([[], [["Its program is not running", "warning"]]]);
    const opens = (path: string) => ({ type: "file.open", session: "ses_7", path });
    expect(await drop("pane_3")).toEqual([{ type: "pane.focus", pane: "pane_3" }, opens("/work/a b.rs"), opens("/work/c.rs")]);
    core.on("pane.focus", () => refuse("not_found", "It is gone."));
    expect([await drop("pane_3"), toasted]).toEqual([[{ type: "pane.focus", pane: "pane_3" }], [["It is gone.", "danger"]]]);
  });

  test("a tab is dragged to a place in a strip and to another pane", async () => {
    await showPanes(split());
    await showTab(71, { title: "src/zsh" });
    const drag = (n: number) => last(box(`strip-tab-tab_${n}`), "drag_paths");
    const drop = async (id: string, paths: string[]) => (id.startsWith("drop-") ? await does(last(named("DropArea", id)[0], "on_drop"), paths, false) : await does(last(box(id), "on_drop"), { paths }), took());
    expect(drag(71)[0].split("/").at(-1)).toBe("src∕zsh"); // what is seen under the pointer
    expect(await drop("strip-tab-tab_70", drag(71))).toEqual([move(71, "pane_1", 0)]);
    expect(await drop("strip-tab-tab_72", drag(71))).toEqual([move(71, "pane_2", 0)]);
    expect(await drop("tabs-pane_3", drag(71))).toEqual([move(71, "pane_3")]);
    expect(await drop("drop-pane_2", drag(71))).toEqual([move(71, "pane_2")]);
    // on itself, where it is, one that is gone, and a file from the desktop
    expect([await drop("strip-tab-tab_71", drag(71)), await drop("drop-pane_1", drag(71)), await drop("tabs-pane_1", ["/deckhand-tab/tab_999/x"]), await drop("tabs-pane_1", ["/Users/me/tab_71/a.txt"])]).toEqual([[], [], [], []]);
  });
});

describe("the strip", () => {
  test("a click focuses a tab; a second one keeps a preview", async () => {
    const focus = { type: "tab.focus", tab: "tab_71" };
    await click("zsh");
    await click("zsh", 2);
    await showTab(71, { preview: true });
    await click("zsh");
    await click("zsh", 2);
    expect(took()).toEqual([focus, focus, focus, { type: "tab.keep", tab: "tab_71" }]);
  });

  test("the tab in front has a line under it, and follows the core", async () => {
    const lines = () => TABS.filter((it) => box(`strip-tab-${it.tab}`)).filter((it) => all({ drawn: box(`strip-tab-${it.tab}`) }).some((part) => part.component === "Divider" && part.calls.some((call) => call.name === "accent"))).map((it) => it.title);
    expect([inFront(), lines()]).toEqual([["Fix the release"], ["Fix the release"]]);
    await showPanes(one(71));
    expect([inFront(), lines(), surfaces()]).toEqual([["zsh"], ["zsh"], ["tab-tab_71"]]);
    expect(named("Row").filter((it) => last(it, "selected"))).toEqual([]); // no pill
  });

  test("what is known of a tab is on it, or under the pointer", async () => {
    const inside = (n: number) => all({ drawn: box(`strip-tab-tab_${n}`) });
    const badges = (n: number) => inside(n).filter((it) => it.component === "Badge").map((it) => it.args[0]);
    const tip = (n: number) => inside(n).find((it) => it.component === "Tooltip")!.args[0];
    expect([badges(70), badges(71), tip(71)]).toEqual([["Primary"], [], "zsh"]);
    await showAgent({ muted: true, model: "gpt-5" });
    expect([badges(70), tip(70)]).toEqual([["Primary", "Muted"], "Codex · model gpt-5"]);
    await showAgent({ activity: { state: "exited", outcome: { result: "failed", code: "program_failed", message: "code 1" } } });
    expect([tip(70), last(label("Fix the release"), "label")]).toEqual(["Codex failed: code 1", "Fix the release, exited, peer messages muted, in front"]);
    await showTab(71, { opened_by_plugin: "clock" });
    expect([tip(71), last(label("zsh"), "label")]).toEqual(["zsh · Opened by mod clock", "zsh, opened by mod clock"]);
  });

  test("unsaved, preview and pinned are seen and said", async () => {
    await front(80);
    const inside = () => all({ drawn: label("main.rs") });
    const title = () => inside().find((it) => it.component === "Text" && it.args[0] === "main.rs")!;
    const seen = () => [inside().some((it) => it.args[0] === "●"), title().calls.some((call) => call.name === "italic"), inside().some((it) => it.args[0] === "star-fill"), last(label("main.rs"), "label").replace(", in front", "")];
    expect(seen()).toEqual([false, false, false, "main.rs"]);
    await change("docs", "doc_80", { rev: 2 });
    expect(seen()).toEqual([true, false, false, "main.rs, unsaved changes"]);
    await change("docs", "doc_80", { rev: 2, saved: 2 });
    await showTab(80, { preview: true });
    expect([seen(), last(title(), "ink")]).toEqual([[false, true, false, "main.rs, preview"], "secondary"]);
    await showTab(80, { preview: false, pinned: true });
    expect(seen()).toEqual([false, false, true, "main.rs, pinned"]);
  });

  test("what a tab wants of the user is said, in the core's one word for it", async () => {
    const said = async (mark: string, unseen = false) => (await showTab(71, { mark, unseen }), last(label("zsh"), "label"));
    expect([await said("waiting", true), await said("error"), await said("question"), await said("unseen"), await said("working", true), await said("working"), await said("quiet")]).toEqual([
      "zsh, waiting for you", "zsh, stopped with an error", "zsh, asked a question", "zsh, unread", "zsh, unread", "zsh", "zsh",
    ]);
  });

  test("a tab closes from its own button, but not the main or a pinned one", async () => {
    await press("close-tab_71");
    expect(took()).toEqual([{ type: "tab.close", tab: "tab_71" }]);
    expect(has("close-tab_70")).toBe(false);
    await showTab(71, { pinned: true });
    expect(has("close-tab_71")).toBe(false);
  });

  test("the + adds a shell, a page or a file to the session; an agent starts from its project or from Chats", async () => {
    await showPanes(split());
    await press("new-tab-pane_1");
    expect(items().map((it) => it.label)).toEqual(["Shell", "Browser", "App…", "Changes", "Editor…", "Markdown…"]);
    await pick("new-tab-pane_2", "shell");
    await pick("new-tab-pane_1", "browser");
    await pick("new-tab-pane_1", "changes");
    const browser = { type: "browser.open", session: "ses_7", url: "about:blank" }, focus = { type: "pane.focus", pane: "pane_2" };
    expect(took()).toEqual([{ type: "shell.open", session: "ses_7", pane: "pane_2" }, browser, { type: "changes.open", session: "ses_7" }]);
    // it opens where the keyboard is, so that goes first; and not at all when that is refused
    await pick("new-tab-pane_2", "browser");
    expect(took()).toEqual([focus, browser]);
    core.on("pane.focus", () => refuse("not_found", "It is gone."));
    await pick("new-tab-pane_2", "browser");
    expect([took(), toasted]).toEqual([[focus], [["It is gone.", "danger"]]]);
  });

  test("the changes say how many files they are, once the core has counted them for the menu that is open", async () => {
    await start({ sessions: { ...SEEN.sessions, ses_7: { ...SESSION, folder: "/w/deckhand" } } });
    const detail = () => item("changes").detail;
    const counted = (n: number, loading = false) => ({
      root: "/w/deckhand", loading, truncated: false,
      files: [...Array.from({ length: n }, (_, i) => `f${i}`), "f0"].map((path, i) => ({ file: { path, state: i === n ? "deleted" : "modified" }, scope: "uncommitted", staged: "none", binary: false, credential: false })),
    }) as any;
    core.on("changes.list", () => LATER);
    await press("new-tab-pane_1");
    expect([sent.at(-1), detail()]).toEqual([{ type: "changes.list", path: "/w/deckhand" }, undefined]);
    core.finish(core.running("changes.list"), counted(3)); // (a file that is there twice is one)
    await settle();
    expect([detail(), items().length]).toEqual(["3 changed", 6]);
    // a menu that is shut is left alone, and an answer that comes late counts for nothing
    await press("new-tab-pane_1");
    await press("new-tab-pane_1");
    const [first, second] = core.runningAll("changes.list");
    work.menus.palette.shown = false;
    core.finish(second, counted(4));
    core.finish(first, counted(9));
    await settle();
    expect(detail()).toBe("3 changed");
    core.on("changes.list", () => counted(7, true)); // it is still counting
    await press("new-tab-pane_1");
    expect(detail()).toBe("4 changed");
  });

  test("an editor and a Markdown page ask for a path first", async () => {
    for (const [entry, title, type] of [["editor", "Open in an editor", "file.open"], ["markdown", "Open as Markdown", "doc.open_markdown"]] as const) {
      await pick("new-tab-pane_1", entry);
      expect([work.adding.fileForm.is_open(), took(), last(form(title), "submit_disabled")]).toEqual([true, [], true]);
      work.adding.path.set_value(" docs/A.md ");
      core.on(type, () => refuse("not_found", "No such file."));
      await submit(title);
      expect([work.adding.fileForm.is_open(), work.adding.path.value(), toasted.splice(0)]).toEqual([true, " docs/A.md ", [["No such file.", "danger"]]]);
      core.on(type, () => ({ tab: "tab_99", session: "ses_7" }));
      await submit(title);
      expect([work.adding.fileForm.is_open(), took()]).toEqual([false, Array(2).fill({ type, session: "ses_7", path: "docs/A.md" })]);
    }
  });

  test("an answer to a file form that was left does not close the one after it", async () => {
    core.on("file.open", () => LATER);
    await pick("new-tab-pane_1", "editor");
    work.adding.path.set_value("a.md");
    await submit("Open in an editor");
    work.adding.fileForm.dismiss();
    await settle();
    await pick("new-tab-pane_1", "editor");
    work.adding.path.set_value("a.md"); // the very same words
    core.finish(core.running("file.open"), { tab: "tab_99", session: "ses_7" });
    await settle();
    expect([work.adding.fileForm.is_open(), work.adding.path.value()]).toEqual([true, "a.md"]);
  });
});

describe("the header", () => {
  test("says the harness, the project with its branch, and how the panes are split", async () => {
    const tip = () => last(button("project"), "tooltip");
    expect(named("Icon")[0].args).toEqual(["codex"]);
    expect([last(button("project"), "label"), tip(), says("3 panes")]).toEqual(["deckhand", "Worktree feat/x", false]);
    await showPanes(split());
    expect(says("3 panes")).toBe(true);
    await show({ file_tree: tree({ checkouts: [checkout("/w/deckhand", undefined, true)] }) });
    expect(tip()).toBe("Branch Detached HEAD");
    // what this window looks at may be another repository's: then the project's own word counts, and of a worktree nobody's
    await show({ file_tree: tree({ root: "/w/other", checkouts: [checkout("/w/other", "nope", true)] }) });
    expect(tip()).toBe("Branch main");
    await showSession({ folder: "/w/wt" });
    expect(tip()).toBe("deckhand");
  });

  test("the project's name leads to its other sessions, and to the last one of the others", async () => {
    await show({
      projects: by("project", project("prj_2", "deckhand"), project("prj_3", "site"), project("prj_4", "empty")),
      sessions: { ...SEEN.sessions, ...by("session", session(9, "Old", [], { project: "prj_3", used: 1 }), session(10, "New", [], { project: "prj_3", used: 2 }), session(11, "A chat", ["tab_110"], { used: 1 })) },
    });
    await press("project");
    expect(items().map(({ id, label }) => [id, label])).toEqual([["session-ses_7", "Fix the release"], ["session-ses_8", "Docs"], ["session-ses_10", "site"], ["session-ses_11", "Chats"], ["new", "New session…"], ["open", "Open project…"]]);
    await run("session-ses_10");
    expect(took()).toEqual([{ type: "session.focus", session: "ses_10" }]);
    await run("new");
    await run("open");
    expect([inUi().new_menu_open, ran]).toEqual([true, ["add_project"]]);
  });

  test("the modes of the project are there without a file open, with the counts the core has", async () => {
    const tool = (id: string, more: object) => ({ tool: id, name: id, kind: "skill", on: true, managed: false, locked: false, state: "loaded", everywhere: "on", here: "inherit", applies: "live", ...more });
    const job = (id: string, more: object) => ({ job: id, name: id, schedule: "0 9 * * *", schedule_words: "Daily at 9:00", enabled: true, paused: false, queued: false, unread: 0, placement: "host", ...more });
    await show({ jobs: { jobs: [job("a", { project: "prj_2" }), job("b", { project: "prj_3" })], broken: [], paused: false, unread: 0, limits: {} }, tools: tools({ tools: [tool("a", { project: "prj_2" }), tool("b", { project: "prj_2" }), tool("c", {})] }) });
    const modes = () => ["ide", "jobs", "tools", "settings"].map((mode) => button(`mode-${mode}`).args[2]);
    expect(modes()).toEqual(["Open IDE", "Jobs 1", "Tools 2", "Project settings"]);
    for (const mode of ["jobs", "tools", "settings"]) await press(`mode-${mode}`);
    expect(ran).toEqual(["show_jobs", "show_tools", "show_project_settings"]);
  });

  test("back is there when there is a session to go back to", async () => {
    expect(has("back")).toBe(false);
    await show({ desk: { ...SEEN.desk, back_to: "ses_8" } });
    await press("back");
    expect(took()).toEqual([{ type: "session.focus", session: "ses_8" }]);
  });

  test("the inspection, the pin and the handoff", async () => {
    await press("inspect-ui");
    expect(ran).toEqual(["inspect_ui"]);
    await press("pin");
    await showSession({ pinned: 0 }); // (its place: the first)
    expect(last(button("pin"), "selected")).toBe(true);
    await press("pin");
    expect(took()).toEqual([true, false].map((pinned) => ({ type: "session.pin", what: { kind: "session", session: "ses_7" }, pinned })));
    await pick("session-menu", "handoff");
    expect(inUi().handoff_open).toBe(true);
  });

  test("an agent is stopped, restarted or resumed by what it does now", async () => {
    const chosen = async (words: string) => {
      await press("session-menu");
      expect(item("restart").label).toBe(words);
      await run("restart");
      return took()[0];
    };
    const [again, resume] = [{ type: "agent.restart", which: { kind: "one", agent: "agt_70" } }, { type: "agent.resume", what: { kind: "agent", agent: "agt_70" } }];
    expect(await chosen("Stop and restart")).toEqual(again);
    await showAgent({ activity: { state: "idle" } });
    expect(await chosen("Restart session")).toEqual(again);
    await showAgent({ activity: { state: "exited", outcome: { result: "failed", code: "not_installed" } } });
    expect(await chosen("Resume session")).toEqual(resume);
    expect(items().map((it) => it.id)).not.toContain("restart-model"); // no model helps where the program isn't there
    await showAgent({ activity: { state: "exited", outcome: { result: "failed", code: "program_failed" } } });
    await pick("session-menu", "restart-model");
    expect(took()).toEqual([{ ...resume, pick_model: true }]);
    // the session's own agent is meant while a shell is in front
    await showPanes(one(71));
    await front(71);
    expect(await chosen("Resume session")).toEqual(resume);
  });

  test("a loading page is stopped, an app restarted and its boxes shown", async () => {
    await press("session-menu");
    expect(offered().filter((id) => ["stop", "restart-app", "inspect-app"].includes(id))).toEqual([]);
    const only = (row: any) => start({ tabs: { ...SEEN.tabs, tab_71: row }, panes: { ses_7: one(71) }, desk: { ...SEEN.desk, tab: "tab_71" } });
    await only(page(71, "localhost", {}, { loading: true }));
    await pick("session-menu", "stop");
    expect(took()).toEqual([{ type: "browser.stop", tab: "tab_71" }]);
    await only(tab(71, { kind: "app", state: "running", argv: ["board"] }, "board"));
    await pick("session-menu", "restart-app");
    await pick("session-menu", "inspect-app");
    await showTab(71, { shows: { inspected: true } });
    await pick("session-menu", "inspect-app");
    expect(took()).toEqual([{ type: "app.restart", tab: "tab_71" }, { type: "app.inspect", tab: "tab_71", on: true }, { type: "app.inspect", tab: "tab_71", on: false }]);
  });

  const rename = (title: string) => ({ type: "conversation.rename", conversation: "conv_abc", title });
  test("a rename goes to the session it was asked of", async () => {
    await press("rename");
    expect([work.renaming.is_open(), work.name.value(), work.renaming.dirty]).toEqual([true, "Fix the release", false]);
    work.name.set_value("  ");
    expect([work.renaming.dirty, last(form("Rename session"), "submit_disabled")]).toEqual([true, true]);
    work.name.set_value(" Ship it ");
    await show({ desk: { atlas_open: false, left_tab: "sessions" } });
    core.on("conversation.rename", () => refuse("busy", "It is at work."));
    await submit("Rename session");
    expect([work.renaming.is_open(), toasted]).toEqual([true, [["It is at work.", "danger"]]]); // and the name is not lost
    core.on("conversation.rename", () => ({}));
    await submit("Rename session");
    expect([work.renaming.is_open(), took()]).toEqual([false, [rename("Ship it"), rename("Ship it")]]);
  });

  test("an answer to a rename that was left is not for the one after it", async () => {
    for (const said of [{}, refuse("busy")]) {
      core.on("conversation.rename", () => LATER);
      await press("rename");
      work.name.set_value("First");
      await submit("Rename session");
      expect(last(form("Rename session"), "submitting")).toBe(true);
      await does(last(form("Rename session"), "on_submit")); // a second Enter before the reply
      work.renaming.dismiss();
      await settle();
      await press("rename");
      work.name.set_value("Second");
      core.finish(core.running("conversation.rename"), said);
      await settle();
      expect([work.renaming.is_open(), work.renaming.dirty, work.name.value(), toasted]).toEqual([true, true, "Second", []]);
      core.on("conversation.rename", () => ({}));
      await submit("Rename session");
      expect([work.renaming.is_open(), took()]).toEqual([false, [rename("First"), rename("Second")]]);
    }
  });

  test("only a conversation whose harness can is renamed", async () => {
    expect(has("rename")).toBe(true);
    await showAgent({ harness: "antigravity" });
    expect(has("rename")).toBe(false);
    await showAgent({ harness: "pi" });
    await showSession({ conversation: undefined });
    expect(has("rename")).toBe(false);
  });

  test("the menu of a session that closed under it has nothing to offer", async () => {
    await press("session-menu");
    await show({ desk: { atlas_open: false, left_tab: "sessions" }, sessions: {}, tabs: {}, panes: {} });
    expect(work.sessionActions(work.session.value)).toEqual([]);
    await run("close-session"); // it was on screen still
    expect(took()).toEqual([]);
  });

  test("a Dry Dock is known by its colour and its mark, Atlas by its own, and no other project by any", async () => {
    const area = () => [named("Area")[0].args[0], named("Icon", "dry-dock").length];
    expect(area()).toEqual(["none", 0]);
    await show({ projects: by("project", project("prj_2", "checkout", { dock: "dock_a" })) });
    expect(area()).toEqual(["dock", 1]);
    await show({ desk: { ...SEEN.desk, atlas_open: true } });
    expect(area()).toEqual(["atlas", 0]);
  });
});

describe("Atlas's chat", () => {
  const at = (n: number, which: string) => tab(n, { kind: "atlas", page: which }, which, { session: "ses_5", pinned: true });
  const home = (active = 50, more: any[] = []) => {
    const ids = [50, 54, 55, 56, ...more.map((it) => Number(it.tab.slice(4)))];
    return {
      desk: { ...SEEN.desk, atlas_open: true, session: "ses_7" },
      sessions: { ...SEEN.sessions, ses_5: session(5, "Atlas", ids.map((n) => `tab_${n}`), { active: `tab_${active}` }) },
      tabs: { ...SEEN.tabs, ...by("tab", at(54, "inbox"), at(55, "memory"), at(56, "log"), ...more) },
      panes: { ses_5: { main: one(active, ids).main } },
      attention: proposals(2),
    };
  };
  const bar = () => named("HeaderTabs", "atlas-tabs")[0];
  const go = (which: string) => does(last(bar(), "on_select"), bar().args[1].indexOf(which));

  test("its pages are in its bar, with what waits, and not in the strip", async () => {
    await start(home());
    expect([bar().args.slice(1), last(bar(), "index")]).toEqual([[["Chat", "Inbox", "Memory", "Activity & Audit"], [0, 2, 0, 0]], 0]);
    expect([surfaces(), box("tabs-pane_1"), has("mode-jobs"), has("back"), has("rename"), has("pin")]).toEqual([["tab-tab_50"], undefined, false, false, false, false]); // no strip with nothing in it
    for (const [which, atlas_tab] of [["Inbox", "inbox"], ["Memory", "memory"], ["Activity & Audit", "log"]]) {
      await go(which);
      expect(inUi()).toEqual({ atlas_open: true, atlas_tab });
    }
    expect(took()).toEqual([]);
    await press("session-menu");
    expect(items().map((it) => it.id)).toEqual(["restart"]);
    await press("atlas-back");
    expect(took()).toEqual([{ type: "atlas.show", open: false }]);
  });

  test("the strip has what Atlas has open, and Chat is the way back from it", async () => {
    await start(home(51, [shell(51, "zsh", { session: "ses_5" })]));
    expect([inFront(), label("Atlas"), label("inbox"), last(bar(), "index")]).toEqual([["zsh"], undefined, undefined, -1]);
    await go("Chat");
    await pick("atlas-new-tab", "shell");
    expect(took()).toEqual([{ type: "tab.focus", tab: "tab_50" }, { type: "shell.open", session: "ses_5", pane: "pane_1" }]);
  });

  test("a page's tab that the core has in front shows the chat under that page", async () => {
    await start(home(55));
    expect([surfaces(), last(bar(), "index")]).toEqual([["tab-tab_50"], 0]);
  });
});

describe("closing", () => {
  const CLOSE = { type: "tab.close", tab: "tab_71" };
  const [SEND, DROP, SAVE] = ["Send this tab's comments first?", "Drop this session's comments?", "Save what you changed?"];
  const isOpen = () => work.closing.form.is_open();

  test("a refusal is said, unless the user said no themselves", async () => {
    core.on("session.close", () => refuse("declined"));
    await pick("session-menu", "close-session");
    expect([took(), toasted]).toEqual([[{ type: "session.close", session: "ses_7" }], []]);
    core.on("session.close", () => refuse("not_now", "Not now."));
    await pick("session-menu", "close-session");
    expect(toasted).toEqual([["Not now.", "danger"]]);
  });

  test("the user is asked by Deckhand itself before what runs there ends, and nothing is said twice", async () => {
    core.asksFirst("tab.close", "It is at work.");
    start_("close-tab_71");
    await settle();
    expect([core.asks().length, isOpen()]).toEqual([1, false]);
    core.userAnswers(core.asks()[0], false);
    await settle();
    expect([took(), toasted, isOpen()]).toEqual([[CLOSE], [], false]);
  });

  test("a session with unsent comments asks first", async () => {
    core.on("session.close", ({ comments }) => (comments ? {} : refuse("unsent_comments")));
    await pick("session-menu", "close-session");
    expect([isOpen(), toasted, has("close-drop")]).toEqual([true, [], false]); // its agent ends with it: there is nobody to send them to
    took();
    await submit(DROP);
    expect([took(), isOpen()]).toEqual([[{ type: "session.close", session: "ses_7", comments: "drop" }], false]);
  });

  test("a tab with unsent comments sends or drops them, and one that is left stays as it was", async () => {
    core.on("tab.close", ({ comments }) => (comments ? {} : refuse("unsent_comments")));
    for (const [comments, go] of [["send", () => submit(SEND)], ["drop", () => press("close-drop")]] as const) {
      await press("close-tab_71");
      expect([isOpen(), took(), toasted]).toEqual([true, [CLOSE], []]);
      await go();
      expect([took(), isOpen()]).toEqual([[{ ...CLOSE, comments }], false]);
    }
    await press("close-tab_71");
    took();
    work.closing.form.dismiss();
    await settle();
    expect([took(), work.closing.asks]).toEqual([[], null]);
    // the tab closes by itself: its question goes, and leaves what was opened over it
    await press("close-tab_71");
    work.startRename(work.session.value);
    await show({ tabs: { ...SEEN.tabs, tab_71: undefined } });
    expect([isOpen(), work.renaming.is_open()]).toEqual([false, true]);
  });

  test("text that is in no file is saved or discarded, for the revision that was seen", async () => {
    await front(80);
    await change("docs", "doc_80", { path: "/w/deckhand/src/main.rs", rev: 4, saved: 2 });
    await change("docs", "doc_81", { rev: 9, saved: 1, tabs: ["tab_81"] }); // (another tab's, so nothing is asked of it)
    core.on("tab.close", ({ unsaved }) => (unsaved ? {} : refuse("unsaved_changes")));
    for (const [then, go] of [["save", () => submit(SAVE)], ["discard", () => press("close-drop")]] as const) {
      await press("close-tab_80");
      expect([isOpen(), says("main.rs"), says("81"), toasted]).toEqual([true, true, false, []]);
      took();
      await go();
      expect([took(), isOpen()]).toEqual([[{ type: "tab.close", tab: "tab_80", unsaved: [{ doc: "doc_80", rev: 4, then }] }], false]);
    }
  });

  test("each kind is asked about in its turn, and what was decided stays decided", async () => {
    await front(80);
    await change("docs", "doc_80", { rev: 4, saved: 2 });
    core.on("tab.close", ({ comments, unsaved }) => (!comments ? refuse("unsent_comments") : unsaved?.[0].rev !== store.getState().views.docs!.doc_80.rev ? refuse("unsaved_changes") : {}));
    await press("close-tab_80");
    await press("close-drop");
    expect(says("80")).toBe(true);
    await change("docs", "doc_80", { rev: 5 }); // it is typed in while they are asked: what they decide is about the text before
    await submit(SAVE);
    expect(isOpen()).toBe(true);
    await submit(SAVE);
    const by_ = { type: "tab.close", tab: "tab_80" }, save = (rev: number) => ({ ...by_, comments: "drop", unsaved: [{ doc: "doc_80", rev, then: "save" }] });
    expect([took(), isOpen(), toasted]).toEqual([[by_, { ...by_, comments: "drop" }, save(4), save(5)], false, []]);
  });

  test("text that this window doesn't see is not passed over in silence", async () => {
    core.on("tab.close", () => refuse("unsaved_changes", "main.rs isn't saved."));
    await press("close-tab_71");
    expect([isOpen(), toasted]).toEqual([false, [["main.rs isn't saved.", "danger"]]]);
  });

  test("what a key or a menu of the window's closed is asked about here, also from before the panel was there", async () => {
    const refuses = () => core.on("tab.close", ({ comments }) => (comments ? {} : refuse("unsent_comments")));
    refuses();
    setUi({ close_ask: { tab: "tab_71", n: 1 } });
    await settle();
    expect([took(), isOpen(), inUi()]).toEqual([[CLOSE], true, {}]);
    await submit(SEND);
    expect(took()).toEqual([{ ...CLOSE, comments: "send" }]);
    await start({}, { close_ask: { session: "ses_7", n: 1 } }, () => {
      core.on("session.close", ({ comments }) => (comments ? {} : refuse("unsent_comments")));
    });
    expect([took(), isOpen()]).toEqual([[{ type: "session.close", session: "ses_7" }], true]);
  });

  test("an earlier close refusal does not overwrite a newer close dialog", async () => {
    core.on("tab.close", () => LATER);
    void work.closing.close({ tab: "tab_71" });
    void work.closing.close({ tab: "tab_80" });
    await settle();
    const [first, second] = core.runningAll("tab.close");
    core.finish(second, refuse("unsent_comments"));
    await settle();
    core.finish(first, refuse("unsent_comments"));
    await settle();
    expect(isOpen()).toBe(true);
    took();
    core.on("tab.close", () => ({}));
    await press("close-drop");
    expect(took()).toEqual([{ type: "tab.close", tab: "tab_80", comments: "drop" }]);
  });
});

describe("nothing on screen", () => {
  const NONE = { desk: { atlas_open: false, left_tab: "sessions" } };

  test("offers a session, a project and the palette while nothing is open", async () => {
    await start({ ...NONE, sessions: { ses_5: SEEN.sessions.ses_5 } }); // Atlas's own is none
    expect([nothings(), surfaces()]).toEqual([["Nothing is open"], []]);
    expect(named("BrandMark").map((it) => last(it, "size"))).toEqual(["lg"]);
    // three buttons do not fit side by side in a narrow window
    const actions = last(named("EmptyState")[0], "action").drawn;
    expect([actions.component, all({ drawn: actions }).filter((it) => it.component === "Button").length]).toEqual(["Stack", 3]);
    await press("home-chat");
    await press("home-palette");
    expect(inUi()).toEqual({ new_menu_open: true, palette_open: true });
    await press("home-project");
    expect(ran).toEqual(["add_project"]);
  });

  test("why the IDE cannot show a change is said in its place, and leads to the files", async () => {
    await start(NONE, { ide_open: true, ide_tab: "changes", ide_note: { title: "site has no session yet", text: "Open a file" } });
    expect(nothings()).toEqual(["site has no session yet"]);
    await press("note-explorer");
    expect(inUi().ide_tab).toBe("tree");
  });

  test("what a commit did to a file is over the tabs, until it is closed", async () => {
    await start(NONE, { ide_open: true, ide_tab: "history", ide_commit: { root: "/r", hash: "abc", short: "a", subject: "why", path: "src/a.rs", from: "b.rs" } });
    expect(named("Surface").map((it) => it.args)).toEqual([["commit-diff", { kind: "diff", root: "/r", commit: "abc", path: "src/a.rs", from: "b.rs" }]]);
    await press("commit-close");
    expect([inUi().ide_commit, surfaces()]).toEqual([undefined, []]);
  });

  test("what the core has not said yet is not nothing", async () => {
    for (const missing of [Object.keys(SEEN), ["desk"], ["sessions"], ["tabs"]]) {
      await start(Object.fromEntries(missing.map((name) => [name, undefined])));
      expect([missing, nothings()]).toEqual([missing, ["Not read yet"]]);
    }
    await start({ atlas: undefined, desk: { ...SEEN.desk, atlas_open: true } });
    expect(nothings()).toEqual(["Not read yet"]);
    await start({ ...NONE, tabs: undefined, sessions: {} });
    expect(nothings()).toEqual(["Nothing is open"]);
  });

  const DECK = {
    ...NONE,
    sessions: by("session",
      SEEN.sessions.ses_5, session(3, "Idle", ["tab_30"], { project: "prj_2" }), session(4, "Busy", ["tab_40"], { project: "prj_2", mark: "working", pinned: 0 }), session(6, "", ["tab_60"], { project: "prj_2", mark: "unseen", unseen: true, used: 1 }),
      { ...session(8, "Asks", [`tab_80@${BOX}`], { mark: "waiting", used: 2 }), session: `ses_8@${BOX}` }),
    tabs: by("tab", SEEN.tabs.tab_50, agentTab(30, "x"), agentTab(40, "x"), agentTab(60, "x"), agentTab(`80@${BOX}`, "x")),
    agents: by("agent", SEEN.agents.agt_50, agent(30, "pi"), agent(40, "claude"), agent(60, "pi"), agent(`80@${BOX}`, "codex")),
    workspaces: workspaces({ machines: [machine(BOX, "Studio")] }),
  };

  test("the open sessions are the deck, each once, those that need the user first", async () => {
    await start(DECK);
    expect(nothings()).toEqual([]);
    const groups = () => named("Section").map((it) => [it.args[0], last(it, "count"), all({ drawn: it }).filter((row) => row.component === "Row" && last(row, "label")).map((row) => last(row, "label"))]);
    expect(groups()).toEqual([["Needs you", 2, ["Asks, Chats · Studio, Waiting", "Untitled session, deckhand, Unread"]], ["Working", 1, ["Busy, deckhand, Running"]], ["Other sessions", 1, ["Idle, deckhand, Idle"]]]);
    expect(named("Icon").map((it) => it.args[0])).toEqual(["codex", "pi", "claude", "pi"]);
    expect(named("Badge").map((it) => it.args[0])).toEqual(["Unread"]);
    // one whose machine is off is of before
    await show({ workspaces: workspaces({ machines: [machine(BOX, "Studio", "offline")] }) });
    expect(groups()[0][2]).toContain("Asks, Chats · Studio, Offline");
    // it goes once one of them is on screen
    await show({ desk: { ...NONE.desk, session: "ses_3" } });
    expect(named("Section")).toEqual([]);
  });

  test("a card says how its session is, in one word", async () => {
    const words = [["waiting", "Waiting"], ["error", "Error"], ["question", "Question"], ["unseen", "Unread"], ["working", "Running"], ["exited", "Exited"], ["quiet", "Idle"]];
    for (const [mark, word] of words) {
      await start({ ...DECK, sessions: by("session", session(3, "One", ["tab_30"], { project: "prj_2", mark })) });
      expect([mark, named("StatusPill").map((it) => it.args[1]), last(label("One"), "label")]).toEqual([mark, [word], `One, deckhand, ${word}`]);
    }
    await start({ ...DECK, sessions: by("session", session(3, "One", ["tab_30"], { project: "prj_2", missing: true })) });
    expect(last(label("One"), "label")).toBe("One, deckhand, Missing");
  });

  test("a card focuses, pins and closes its session, and a new one is at hand", async () => {
    await start(DECK);
    await click("Busy");
    await press("deck-focus-ses_3");
    await press("deck-pin-ses_4");
    await press(`deck-close-ses_8@${BOX}`);
    expect(took()).toEqual([
      { type: "session.focus", session: "ses_4" }, { type: "session.focus", session: "ses_3" }, { type: "session.pin", what: { kind: "session", session: "ses_4" }, pinned: false }, { type: "session.close", session: `ses_8@${BOX}` },
    ]);
    await press("deck-new");
    expect(inUi().new_menu_open).toBe(true);
    // unsent comments are asked about here too
    core.on("session.close", () => refuse("unsent_comments"));
    await press("deck-close-ses_4");
    expect(work.closing.form.is_open()).toBe(true);
  });
});

describe("without a link, or without leave", () => {
  /** Every control and row that sends a command of the core's when it is pressed, in all that is on screen. */
  const views = async () => {
    await show({ panes: { ses_7: split() }, desk: { ...SEEN.desk, back_to: "ses_8" } });
    await showTab(70, { shows: { banner: { kind: "silent", text: "Its hooks do not run.", revision: "42" }, held: [{ text: "a", at: 1, from: { kind: "script" }, maybe_there: false }], held_revision: 1, needs: [{ restart: true, state: "open" }] } });
  };
  const live = () => draw().filter((it) => /Button$/.test(it.component) && !last(it, "disabled")).map((it) => it.args[0]);
  /** What is the window's own, so it works without the core. */
  const OWN = /^(project|inspect-ui|session-menu|tab-menu-|new-tab-|empty-explorer)/;

  test("offline the last there was is shown, and nothing of it can be pressed", async () => {
    await views();
    expect(live().filter((id) => !OWN.test(id)).length).toBeGreaterThan(10);
    setUi(OFF);
    await settle();
    expect([surfaces().length, live().filter((id) => !OWN.test(id))]).toEqual([3, []]);
    expect(["Fix the release", "zsh"].map((title) => last(label(title), "disabled"))).toEqual([true, true]);
    for (const id of ["session-menu", "tab-menu-pane_1", "new-tab-pane_1", "project"]) {
      await press(id);
      expect([id, offered().filter((entry) => !["handoff", "message", "new", "open"].includes(entry))]).toEqual([id, []]);
    }
    expect(draw().flatMap((it) => it.calls).filter((call) => call.name === "drag_paths")).toEqual([]);
    expect(on("pane-pane_2", "on_mouse_down")).toBeUndefined();
    await does(on("divider-split_51", "on_mouse_down"), {});
    expect([on("split-split_51", "on_mouse_move"), took()]).toEqual([undefined, []]);
    // what was held in the hand when it went is not sent, and that is said
    await does(last(named("DropArea", "drop-pane_1")[0], "on_drop"), ["/a.rs"], false);
    expect([took(), toasted]).toEqual([[], [["Deckhand is not connected, so nothing was done.", "danger"]]]);
    setUi(ON);
    await settle();
    expect(live().filter((id) => !OWN.test(id)).length).toBeGreaterThan(10);
  });

  test("a form that was open when the link went keeps what it has, and is sent once it is back", async () => {
    await press("rename");
    work.name.set_value("Ship it");
    setUi(OFF);
    await settle();
    expect(last(form("Rename session"), "submit_disabled")).toBe(true);
    setUi(ON);
    await settle();
    expect(work.name.value()).toBe("Ship it");
    await submit("Rename session");
    expect(took()).toHaveLength(1);
  });

  test("each button goes by its own command, and none is offered before the core said what may be sent", async () => {
    for (const [name, id] of [["session.pin", "pin"], ["conversation.rename", "rename"], ["tab.close", "close-tab_71"], ["view.left_tab", "mode-ide"], ["session.focus", "back"], ["agent.dismiss_banner", "warning-dismiss"], ["agent.held", "held-send"]]) {
      await start();
      await views();
      await can(name);
      expect([name, isOff(id), live().filter((one) => !OWN.test(one)).length > 5]).toEqual([name, true, true]);
    }
    const entries = [["pane.split", "split-right"], ["agent.restart", "restart"], ["session.close", "close-session"]];
    await can(...entries.map(([name]) => name));
    await press("session-menu");
    expect(entries.map(([, id]) => item(id).disabled)).toEqual([true, true, true]);
    await show({ actions: null });
    expect(live().filter((id) => !OWN.test(id))).toEqual([]);
  });

  test("a command whose end nobody knows is said to be that, and is not sent again", async () => {
    core.on("session.pin", () => LATER);
    start_("pin");
    await settle();
    core.restart();
    for (let i = 0; i < 40 && toasted.length === 0; i++) await settle();
    expect([toasted, sent.filter(({ type }) => type === "session.pin").length]).toEqual([[["It may have been done or not: look before you do it again.", "warning"]], 1]);
  });
});

describe("the handoff", () => {
  const isOpen = () => work.handoff.sheet.is_open();
  const open = async (to?: string, note = "") => {
    setUi({ handoff_open: true });
    await settle();
    if (to) work.handoff.target.set_value(to);
    work.handoff.note.set_value(note);
  };
  const begins = (harness: string, more: object = {}) => ({ type: "agent.start", harness, place: { kind: "tab", session: "ses_7" }, ...more });

  test("the sheet follows `ui.handoff_open`, and closing it clears that", async () => {
    expect(isOpen()).toBe(false);
    await open(undefined, "half a note");
    expect([isOpen(), work.handoff.sheet.dirty]).toEqual([true, true]);
    work.handoff.sheet.dismiss();
    await settle();
    expect([inUi().handoff_open, work.handoff.note.value()]).toEqual([false, ""]);
    // it goes when it is told to, with the note that was begun, and without what is over it
    await open(undefined, "half a note");
    work.startRename(work.session.value);
    setUi({ handoff_open: false });
    await settle();
    expect([isOpen(), work.handoff.note.value(), work.renaming.is_open()]).toEqual([false, "", true]);
    await start({}, { handoff_open: true });
    expect(isOpen()).toBe(true); // it was asked for before the panel was there
  });

  const options = () => work.handoff.target.options.map((it: any) => it.value);
  test("offers the agents that are ready here, another than this one first", async () => {
    await start({ agents: { ...SEEN.agents, agt_70: agent(70, "pi") } });
    await open();
    expect([options(), work.handoff.target.value()]).toEqual([["pi", "claude", "codex"], "claude"]);
    // a project may have others, and those of another machine are its own
    await start({ start: { everywhere: starts("pi"), projects: [{ project: "prj_2", rows: starts("claude").filter((it) => it.harness === "claude") }] } });
    await open();
    expect(options()).toEqual(["pi", "claude"]);
  });

  test("an agent beside this one gets the note as its first prompt, in one command", async () => {
    await open("claude", " Look at x ");
    await submit("Hand off");
    expect([took(), isOpen(), inUi().handoff_open]).toEqual([[begins("claude", { prompt: "Look at x" })], false, false]);
    await open("codex");
    await submit("Hand off");
    expect([took(), toasted]).toEqual([[begins("codex")], []]);
    // what it did not get is said
    core.on("agent.start", () => ({ agent: "agt_99", warnings: ["It did not get your note."] }));
    await open("pi", "Look");
    await submit("Hand off");
    expect([took(), isOpen(), toasted]).toEqual([[begins("pi", { prompt: "Look" })], false, [["pi is open, but: It did not get your note.", "warning"]]]);
  });

  const FAR = `prj_9@${BOX}`;
  test("a pi conversation goes to another machine whole", async () => {
    await start({
      agents: { ...SEEN.agents, agt_70: agent(70, "pi", { conversation: "conv_abc" }) },
      projects: by("project", project("prj_2", "deckhand", { elsewhere: [FAR] }), project(FAR, "deckhand", { folder: "/srv/deckhand" })),
      workspaces: workspaces({ machines: [{ ...machine(BOX, "studio"), core: "run-1" }] }),
    });
    await open(`machine:${FAR}`);
    expect(named("CodeEditor")).toEqual([]); // it takes no note
    await submit("Hand off");
    expect(took()).toEqual([{ type: "conversation.resume_copy", conversation: "conv_abc", to: BOX, project: FAR, core: "run-1", folder: "/srv/deckhand" }]);
    await open("claude");
    expect(named("CodeEditor").map((it) => it.args[0] === work.handoff.note)).toEqual([true]);
    // one that is off takes nothing
    await start({ projects: SEEN.projects, workspaces: workspaces({ machines: [machine(BOX, "studio", "offline")] }) });
    await open();
    expect(options()).toEqual(["pi", "claude", "codex"]);
  });

  test("a refusal keeps the sheet and the note, and it is sent once", async () => {
    core.on("agent.start", () => LATER);
    await open("claude", "Look");
    const sheet = form("Hand off");
    last(sheet, "on_submit")(cx);
    last(sheet, "on_submit")(cx);
    await settle();
    expect([took(), last(form("Hand off"), "submitting")]).toEqual([[begins("claude", { prompt: "Look" })], true]);
    core.finish(core.running("agent.start"), refuse("too_many_tabs", "Too many tabs."));
    await settle();
    expect([isOpen(), work.handoff.note.value(), last(form("Hand off"), "submitting"), toasted]).toEqual([true, "Look", false, [["Too many tabs.", "danger"]]]);
  });

  test("an answer to one that was left is not for the sheet that is open now", async () => {
    for (const said of [{ agent: "agt_99" } as const, refuse("too_many_tabs")]) {
      core.on("agent.start", () => LATER);
      const shows = () => [isOpen(), inUi().handoff_open, work.handoff.note.value(), last(form("Hand off"), "submitting"), toasted];
      const leave = async () => (work.handoff.sheet.dismiss(), await settle());
      await open("claude", "First");
      await submit("Hand off");
      const first = core.running("agent.start");
      await leave();
      await open("claude", "Second");
      expect(shows()).toEqual([true, true, "Second", false, []]);
      core.finish(first, said);
      await settle();
      expect(shows()).toEqual([true, true, "Second", false, []]);
      // nor does it end the wait of one that is sent meanwhile
      await submit("Hand off");
      const second = core.running("agent.start");
      await leave();
      await open("claude", "Third");
      await submit("Hand off");
      const third = core.runningAll("agent.start").find((id) => id !== second)!;
      core.finish(second, said);
      await settle();
      expect(shows()).toEqual([true, true, "Third", true, []]);
      core.finish(third, { agent: "agt_98" });
      await settle();
      expect(shows()).toEqual([false, false, "", false, []]);
      expect(took().map(({ prompt }) => prompt)).toEqual(["First", "Second", "Third"]);
    }
  });

  test("goes on from the session it was opened for", async () => {
    await open("claude");
    await show({ desk: { atlas_open: false, left_tab: "sessions" } });
    await submit("Hand off");
    expect(took()).toEqual([begins("claude")]);
  });

  test("without a session nobody can take it, nor while nothing can be sent", async () => {
    await open("claude");
    setUi(OFF);
    await settle();
    expect(last(form("Hand off"), "submit_disabled")).toBe(true);
    await start({ desk: { atlas_open: false, left_tab: "sessions" } });
    await open();
    expect([options(), last(form("Hand off"), "submit_disabled")]).toEqual([[], true]);
  });
});

describe("what draws it again", () => {
  const again = async (change: () => unknown) => {
    const before = redrawn;
    await change();
    await settle();
    return redrawn - before;
  };

  test("nothing of the other panels", async () => {
    await showPanes(split());
    expect(await again(() => show({ usage: { rows: [], roles: [] } }))).toBe(0);
    expect(await again(() => show({ navigation: { ...SEEN.navigation, left_width: 300 } }))).toBe(0);
    expect(await again(() => show({ notifications: { unread: 1, rows: [{ notice: "ntc_1", kind: "finished", title: "x", at: 1, read: false }] } }))).toBe(0);
    expect(await again(() => setUi({ palette_open: true, dry_dock_open: true, ide_tab: "search" }))).toBe(0);
  });

  test("nothing of other sessions, or of what it does not show of its own", async () => {
    expect(await again(() => showSession({ title: "Other", used: 99 }, "ses_8"))).toBe(0);
    expect(await again(() => showSession({ used: 99 }))).toBe(0);
    expect(await again(() => showTab(90, { title: "changed" }))).toBe(0);
    expect(await again(() => showAgent({ context: { used: 5, window: 10, estimated: false, at: 1 }, last_message: "Done" }))).toBe(0);
    expect(await again(() => change("panes", "ses_8", { files: FILES }))).toBe(0);
  });

  test("what it does show", async () => {
    for (const change of [() => showSession({ title: "New" }), () => showTab(71, { title: "make" }), () => showAgent({ muted: true }), () => showPanes(split()), () => show({ actions: { can: [] } }), () => setUi(OFF)]) expect(await again(change)).toBeGreaterThan(0);
  });
});

test("each harness has Deckhand's own icon", async () => {
  const own = readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", ""));
  for (const id of ["pi", "claude", "codex", "antigravity", "copilot"]) expect(own).toContain(model.iconOf({ shows: { kind: "agent" }, harness: id }));
  await show({ tools: tools({ harnesses: [harness("codex", "Codex"), harness("own", "My own")] }), agents: { ...SEEN.agents, agt_70: agent(70, "own", { model: "m" }) } });
  expect(named("Tooltip").map((it) => it.args[0])).toContain("My own · model m"); // one of the user's own has its name, and draws
});

test("ids are said once, so no two controls share a state", async () => {
  await showPanes(split());
  const ids = draw().flatMap((it) => (it.component === "div" ? [last(it, "id")] : ["Button", "IconButton", "Surface", "SegmentedControl"].includes(it.component) ? [it.args[0]] : [])).filter(Boolean);
  expect(ids.filter((id, i) => ids.indexOf(id) !== i)).toEqual([]);
});
