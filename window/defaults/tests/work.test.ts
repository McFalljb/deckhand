// The work area. (What draws them: work.ts.)
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { all, type Call, last, made, ROOT } from "./load";
import { ACTIONS, answers, begin, box, button, COMMANDS, createDeckhandStore, cx, draw, end, faults, has, HOST, iconOf, IDE, inFront, inIde, items, label, named, offered, ONE, PANEL, panesOf, pick, press, put, putPanes, putSession, putTab, ran, refreshed, rig, run, sent, SESSION, settle, setUi, showSet, SINCE, SPLIT, start, state, statusOf, store, submit, surfaceKindOf, tab, TABLE, TABS, targetsOf, toasted, took, WINDOWS, work, Work, wrong } from "./work";
beforeEach(begin);
afterEach(end);

describe("the panel's files", () => {
  test("the manifest names the work slot, which the layout has", () => {
    expect(JSON.parse(readFileSync(`${PANEL}/panel.json`, "utf8"))).toEqual({ slot: "work", order: 0, not_yet: true });
    expect(readFileSync(`${ROOT}layouts/main.json`, "utf8")).toContain('"work"');
  });

  test("every script keeps to the kit, with no exception", () => {
    const files = readdirSync(PANEL).filter((file) => file.endsWith(".js"));
    expect(files).toContain("main.js");
    for (const file of files) {
      const source = readFileSync(`${PANEL}/${file}`, "utf8");
      expect(lint(source, file)).toEqual([]);
      expect(source).not.toContain("kit-lint-allow");
    }
  });

  test("the check of the commands finds what is wrong with one", () => {
    expect(COMMANDS.size).toBeGreaterThan(200);
    expect(ACTIONS.size).toBeGreaterThan(50);
    expect(faults({ type: "close_tab", tab_id: 1 })).toEqual([]);
    expect(faults({ type: "no_such" })).toEqual(["no command no_such"]);
    expect(faults({ type: "close_tab", tab: 1 })).toEqual(["close_tab without tab_id", "close_tab with tab: 1"]);
    for (const [type, fields] of Object.entries(SINCE)) {
      const row = TABLE.find((line) => line.includes(`type = "${type}"`))!;
      expect([type, row.includes(type in WINDOWS ? "who = .Internal" : "who = .User_Here"), fields.every((name) => row.match(/args = "(.*?)"/)![1].includes(name))]).toEqual([type, true, true]);
    }
  });
});

describe("what a tab shows", () => {
  test("every kind of tab has its surface", () => {
    const kinds: [string, string, string | null][] = [
      ["pi", "x", "terminal"], ["claude", "x", "terminal"], ["shell", "x", "terminal"],
      ["editor", "main.odin", "editor"], ["editor", "main.odin ↔ HEAD", "diff"], ["editor", "logo.png ↔ disk", "diff"],
      ["changes", "Changes", "diff"], ["markdown", "PLAN.md", "markdown"], ["browser", "x", "browser"], ["app", "x", "app"], ["of a newer core", "x", null],
    ];
    for (const [kind, title, surface] of kinds) expect([kind, title, surfaceKindOf({ kind, title })]).toEqual([kind, title, surface]);
    // `is_image`, which decides what the window opens in the place that the panel names
    const [, taken] = readFileSync(`${ROOT}../src/surfaces.rs`, "utf8").match(/fn is_image[\s\S]*?matches!\((.*)\)/)!;
    const images = [...taken.matchAll(/"(\w+)"/g)].map(([, ext]) => ext);
    expect(images).toEqual(expect.arrayContaining(["png", "svg", "ico", "avif", "tif", "tiff"]));
    for (const ext of images) for (const title of [`logo.${ext}`, `Logo.${ext.toUpperCase()}`]) expect([title, surfaceKindOf({ kind: "editor", title })]).toEqual([title, "image"]);
    expect(surfaceKindOf({ kind: "editor", title: "svg" })).toBe("editor");
    kinds.push(["editor", "Logo.PNG", "image"]);
    const every = HOST.match(/type SurfaceKind = (.*);/)![1].match(/\w+/g)!;
    expect(new Set(kinds.map(([, , surface]) => surface).filter(Boolean))).toEqual(new Set(every));
  });

  test("the surface is the tab's: its id, its kind and its session", () => {
    expect(named("Surface").map((one) => one.args)).toEqual([["tab-70", { kind: "terminal", tab: 70, session: 7 }]]);
    for (const [title, kind] of [["main.odin", "editor"], ["main.odin ↔ HEAD", "diff"], ["logo.png", "image"]]) {
      showSet("files");
      putTab(80, { title });
      expect(named("Surface").map((one) => one.args)).toEqual([["tab-80", { kind, tab: 80, session: 7 }]]);
    }
  });

  test("a mod's tab is the mod's pane, and one without a surface says so", () => {
    for (const kind of ["mod", "gpui"]) {
      putTab(70, { kind, mod_id: "notes", pane_id: "board" });
      expect(named("ModSlot").map((one) => one.args)).toEqual([["mod-70", { mod: "notes", pane: "board" }]]);
      expect(named("Surface")).toEqual([]);
    }
    putTab(70, { kind: "of a newer core", mod_id: undefined });
    expect(named("ModSlot").length + named("Surface").length).toBe(0);
    expect(named("EmptyState", "Fix the release")).toHaveLength(1);
  });

  test("its id stays wherever the tab goes and whatever else changes", () => {
    const ids = () => named("Surface").map((one) => one.args[0]);
    putTab(70, { title: "Other", dirty: true, agent: "idle", pinned: true });
    expect(ids()).toEqual(["tab-70"]);
    putPanes(SPLIT);
    expect(ids()).toEqual(["tab-70", "tab-72", "tab-73"]);
    putTab(70, { pane: 2 });
    putPanes({ ...SPLIT, panes: [{ id: 1, active: 71 }, { id: 2, active: 70 }, { id: 3, active: 73 }] });
    expect(ids()).toEqual(["tab-71", "tab-70", "tab-73"]);
  });
});

describe("the panes", () => {
  test("one pane fills the area and has no controls of a split", () => {
    expect(box("pane-1")).toBeDefined();
    expect(draw().some((one) => String(last(one, "id")).startsWith("split-"))).toBe(false);
  });

  test("a session that never split has one pane, and one without tabs says so", async () => {
    put({ panes: {} });
    expect(named("Surface").map((one) => one.args[0])).toEqual(["tab-70"]);
    await pick("new-tab-0", "shell");
    expect(took()).toEqual([{ type: "new_shell_tab", session: 7 }]);
    put({ tabs: { items: [] } });
    await press("empty-shell");
    expect(took()).toEqual([{ type: "new_shell_tab", session: 7 }]);
    expect(panesOf(null, [], false)).toEqual([]);
  });

  test("the tree is drawn as the core has it: right beside, down below, by its shares", () => {
    putPanes(SPLIT);
    const calls = (id: string) => box(id).calls.map((call) => call.name);
    expect(calls("split-50")).not.toContain("flex_col");
    expect(calls("split-51")).toContain("flex_col");
    const shares = (id: string) => box(id).calls.filter((call) => call.name === "child").map((call) => last(call.args[0].drawn, "flex_grow")).filter((part) => part !== undefined);
    expect(shares("split-50")).toEqual([0.6, 0.4]);
    expect(shares("split-51")).toEqual([0.3, 0.7]);
    // each strip has the tabs of its own pane
    for (const [pane, titles] of [[1, ["Fix the release", "zsh"]], [2, ["localhost"]], [3, ["PLAN.md"]]] as const) {
      expect(last(box(`tabs-${pane}`), "children").map((one: any) => String(last(all(one).find((it) => last(it, "label"))!, "label")).replace(", in front", ""))).toEqual([...titles]);
    }
  });

  test("splitting, zooming and closing a pane name that pane", async () => {
    await pick("session-menu", "split-right");
    await pick("session-menu", "split-down");
    expect(took()).toEqual([{ type: "split_pane", direction: "right", pane: 1 }, { type: "split_pane", direction: "down", pane: 1 }]);
    expect(offered()).not.toContain("zoom"); // of one pane
    await press("tab-menu-1");
    expect(items().map((one) => one.id)).not.toContain("close-pane");
    putPanes({ ...SPLIT, focused: 2 });
    await pick("session-menu", "split-right");
    await pick("tab-menu-3", "split-down"); // its only tab stays: a shell goes beside it
    await pick("tab-menu-3", "zoom");
    await pick("tab-menu-2", "close-pane");
    expect(took()).toEqual([
      { type: "split_pane", direction: "right", pane: 2 }, { type: "split_pane", direction: "down", pane: 3 }, { type: "zoom_pane", pane: 3, zoom: true }, { type: "close_pane", pane: 2 },
    ]);
  });

  test("a zoomed pane is alone until it is not", async () => {
    putPanes({ ...SPLIT, focused: 3, zoomed: 3 });
    expect(named("Surface").map((one) => one.args[0])).toEqual(["tab-73"]);
    expect(named("Text", "Zoomed")).toHaveLength(1);
    await pick("tab-menu-3", "zoom");
    await press("session-menu");
    expect(items().find((one) => one.id === "zoom").label).toBe("Unzoom");
    await run("zoom");
    expect(took()).toEqual(Array(2).fill({ type: "zoom_pane", pane: 3, zoom: false }));
  });

  test("a press in another pane focuses it, one in the focused pane sends nothing", () => {
    putPanes(SPLIT);
    const down = (id: string) => box(id).calls.find((call) => call.name === "on_mouse_down");
    expect(down("pane-1")).toBeUndefined();
    down("pane-2")!.args[1]({}, cx);
    expect(took()).toEqual([{ type: "focus_pane", pane: 2 }]);
  });

  test("a divider follows the pointer, and the core hears where it was let go", async () => {
    putPanes(SPLIT);
    const on = (id: string, name: string) => box(id).calls.find((call) => call.name === name)?.args.at(-1);
    const share = () => last(box("split-51").calls.find((call) => call.name === "child")!.args[0].drawn, "flex_grow");
    expect(on("split-51", "on_mouse_move")).toBeUndefined();
    on("divider-51", "on_mouse_down")({}, cx);
    const move = (y: number, pressed_button: string | null = "left") => on("split-51", "on_mouse_move")({ local_position: { x: 0, y }, bounds: { width: 100, height: 200 }, pressed_button }, cx);
    move(100);
    expect(share()).toBe(0.5);
    move(20, null);
    expect(share()).toBe(0.5);
    move(1000);
    expect(share()).toBe(0.95);
    move(-5);
    expect(share()).toBe(0.05);
    expect(took()).toEqual([]);
    on("split-51", "on_window_mouse_up")({}, cx);
    await settle();
    expect(took()).toEqual([{ type: "set_split", split: 51, ratio: 0.05 }]);
    expect(share()).toBe(0.3); // the core's word again
    // twice: the two sides get the same, and the pointer has nothing in its hand
    on("divider-51", "on_mouse_down")({ click_count: 2 }, cx);
    expect(took()).toEqual([{ type: "set_split", split: 51, ratio: 0.5 }]);
    expect(on("split-51", "on_mouse_move")).toBeUndefined();
  });
});

describe("the session's files", () => {
  test("are a set of panes of their own, as the core decides", async () => {
    const s = (left_tab: string, more = {}) => inIde({ desk: { current_session: 7, left_tab }, sessions: { open: [{ ...SESSION, ...more }] }, tabs: { items: TABS } });
    expect([s("files"), s("sessions"), s("jobs"), s("jobs", { active_tab: 80 }), s("files", { home: true }), s("files", { machine: 2 }), s("sessions", { agent: "files" }), s("sessions", { active_tab: 80 })]).toEqual([true, false, false, true, false, false, true, false]);
    await press("mode-ide");
    expect([took(), (store.getState() as any).ui]).toEqual([[{ type: "set_left_tab", tab: "files", keep_layout: true }], { ide_open: true, ide_tab: "tree" }]);
    showSet("files");
    expect(last(button("mode-ide"), "selected")).toBe(true);
    expect(label("logo.png")).toBeDefined();
    expect(label("zsh")).toBeUndefined();
    await press("new-tab-5"); // a shell is no neighbour of a file
    expect(offered()).toEqual(["changes", "editor", "markdown"]);
    await press("mode-ide");
    expect([took(), (store.getState() as any).ui.ide_open]).toEqual([[{ type: "set_left_tab", tab: "sessions", keep_layout: true }], false]);
  });

  test("a split there takes the tab in front along, and needs another to stay", async () => {
    showSet("files");
    await pick("session-menu", "split-right");
    expect(took()).toEqual([{ type: "split_pane", direction: "right", pane: 5, tab_id: 80 }]);
    put({ tabs: { main_tab: 70, items: TABS.filter((one) => one.id !== 81) } });
    await press("session-menu");
    expect(offered()).not.toContain("split-right");
    put({ tabs: { main_tab: 70, items: [] }, panes: {} });
    await press("empty-explorer");
    expect((store.getState() as any).ui).toEqual({ ide_open: true, ide_tab: "tree" });
  });
});

describe("a folder that is no project", () => {
  // `files_ad_hoc`: the core leaves its session out of `sessions.open`, and shows its tabs and panes
  const FILE = { ...tab(10, "editor", "main.odin", { set: "ide", pane: 4 }), session: 9 };
  const FOLDER = {
    desk: { current_session: 9, back_session: 2, left_tab: "files", session_project: 0, workspace: "scratch" },
    sessions: { open: [] },
    files: {},
    tabs: { main_tab: 0, files_only: true, items: [FILE] },
    panes: { sessions: [{ session: 9, active: 0, focused: 0, zoomed: 0, panes: [], ide: { active: 10, focused: 4, zoomed: 0, panes: [{ id: 4, active: 10 }], layout: { pane: 4 } } }] },
  };

  test("has its header, its files and the way back, though it is in no list", async () => {
    start(FOLDER);
    expect(named("EmptyState")).toEqual([]);
    expect(named("Text", "Files")).toHaveLength(1);
    expect(last(button("project"), "label")).toBe("scratch");
    for (const [kind, title, surface] of [["editor", "main.odin", "editor"], ["editor", "main.odin ↔ HEAD", "diff"], ["markdown", "PLAN.md", "markdown"], ["editor", "logo.svg", "image"]]) {
      putTab(10, { kind, title });
      expect(named("Surface").map((one) => one.args)).toEqual([["tab-10", { kind: surface, tab: 10, session: 9 }]]);
      expect(label(title)).toBeDefined();
    }
    await press("back");
    await press("close-10");
    await pick("session-menu", "close-session");
    expect(took()).toEqual([{ type: "focus_session", session: 2 }, { type: "close_tab", tab_id: 10 }, { type: "close_session", session: 9 }]);
    expect(offered()).not.toContain("handoff");
    expect(has("rename")).toBe(false);
    await press("mode-ide"); // it has no panes of its own to show
    expect(took()).toEqual([{ type: "focus_session", session: 2 }]);
  });

  test("is there by its tabs alone", () => {
    start({ ...FOLDER, desk: { current_session: 9, back_session: 2 } });
    expect([named("Surface").length, has("back")]).toEqual([1, true]);
  });

  test("before a file of it is open it has no session", async () => {
    start({ ...FOLDER, desk: { ...FOLDER.desk, current_session: 0 }, tabs: { items: [] }, panes: { sessions: [] } });
    expect(named("EmptyState").map((one) => one.args[0])).toEqual(["No file is open"]);
    await press("session-menu");
    expect(offered()).not.toContain("close-session");
    await press("back");
    expect(took()).toEqual([{ type: "focus_session", session: 2 }]);
  });

  test("does not stand for Atlas, or for nothing", () => {
    start({ ...FOLDER, desk: { ...FOLDER.desk, home_open: true }, sessions: { home: 1, open: [] } });
    expect(named("EmptyState", "Nothing is open")).toHaveLength(1);
    start({ ...FOLDER, desk: { current_session: 0 } });
    expect(named("EmptyState", "Nothing is open")).toHaveLength(1);
  });
});

describe("a session of another machine", () => {
  // `mirror_merge`: one pane, whose id is the session's own and means nothing over there
  const mirrored = () => {
    putSession({ machine: 2, pi_session_id: "m2:abc" });
    put({ tabs: { main_tab: 70, items: [tab(70, "claude", "Fix the release", { pane: 7, machine: 2 }), tab(71, "shell", "zsh", { pane: 7, machine: 2 })] } });
    putPanes({ session: 7, active: 70, focused: 7, zoomed: 0, panes: [{ id: 7, active: 70 }], layout: { pane: 7 }, ide: { panes: [] } });
  };

  test("a new shell names no pane, as the one here is made up", async () => {
    mirrored();
    await pick("new-tab-7", "shell");
    expect(took()).toEqual([{ type: "new_shell_tab", session: 7 }]);
  });

  test("nothing of it splits or moves", async () => {
    await press("session-menu");
    expect(offered()).toContain("split-right");
    mirrored();
    await press("session-menu");
    expect(items().map((one) => one.id)).toEqual(["handoff", "restart", "close-session"]);
    expect(draw().flatMap((one) => one.calls).filter((call) => call.name === "drag_paths")).toEqual([]);
    // the Finder's files are nothing to it, and the window, which opens what nothing takes, does not hear of them
    const drops = draw().filter((one) => last(one, "on_drop"));
    drops.forEach((one) => last(one, "on_drop")({ paths: ["/a.txt"] }, cx));
    expect([drops.map((one) => one.component), took()]).toEqual([["div"], []]);
    await press("tab-menu-7");
    expect(items().map((one) => one.id)).toEqual(["message", "restart", "close-session", "close-others"]);
  });

  test("it has no IDE: nothing leads to an unrelated project's files", async () => {
    expect(has("mode-ide")).toBe(true);
    mirrored();
    expect(has("mode-ide")).toBe(false);
    for (const mode of ["jobs", "tools", "settings"]) await press(`mode-${mode}`);
    expect([took(), ran]).toEqual([[], ["show_jobs", "show_tools", "show_project_settings"]]);
  });

  test("its machine is named, and one that is not connected says so over the panes", async () => {
    mirrored();
    const machine = (more: any) => put({ workspaces: { items: [{ id: 2, name: "deckhand", group: "projects" }], machines: [{ no: 2, name: "Studio", status: "online", label: "Online", action: "", ...more }] } });
    machine({});
    expect([named("Text", "Studio").length, named("Surface").length, has("machine-again")]).toEqual([1, 1, false]);
    for (const [status, label_, action, words, request] of [
      ["offline", "Offline", "Connect", "Reconnect", { type: "machine_connect", no: 2 }], ["taken", "In use there", "Take back", "Take Back", { type: "machine_connect", no: 2 }],
      ["needs_login", "Needs you to log in", "Log in…", "Log in…", { type: "machine_login", no: 2 }],
    ] as const) {
      machine({ status, label: label_, action });
      expect([named("Text", `On Studio · ${label_.toLowerCase()}`).length, named("EmptyState", "Output unavailable").length, named("Surface").length]).toEqual([1, 1, 0]);
      expect(last(button("machine-again"), "label")).toBe(words);
      await press("machine-again");
      expect(took()).toEqual([request]);
    }
    machine({ status: "connecting", label: "Connecting…" });
    expect(has("machine-again")).toBe(false);
  });
});

describe("the mods' panes", () => {
  // as `mod_contributes_write` (src/core/mod_host.odin) has them, without the files (`mods_slice`)
  const pane = (id: string, more = {}) => ({ id, title: id.toUpperCase(), kind: "gpui", placement: "tab", entry: `ui/${id}.js`, ...more });
  const mod = (id: string, ...panes: any[]) => ({ id, hash: "h", caps: ["display"], contributes: { actions: [], events: [], panes, link_handlers: [] } });
  const MODS = { items: [mod("notes", pane("board"), pane("side", { placement: "split" }), pane("ask", { placement: "modal" }), { id: "log", title: "Log", kind: "command", placement: "tab", command: "git", args: ["log"], cwd: "" }), { id: "quiet", hash: "h", caps: [] }] };
  const slots = () => named("ModSlot").map((one) => one.args);
  const click = (title: string) => last(label(title), "on_click")({ click_count: 1 }, cx);
  const selected = inFront;

  test("one that is made to be a tab is in the strip, and opens there", () => {
    expect(label("BOARD")).toBeUndefined();
    put({ mods: MODS });
    expect(["BOARD", "SIDE", "ASK", "Log"].filter(label)).toEqual(["BOARD"]);
    expect(last(label("BOARD"), "label")).toBe("BOARD, mod notes");
    expect(slots()).toEqual([]);
    click("BOARD");
    expect(slots()).toEqual([["mod-notes-board", { mod: "notes", pane: "board" }]]);
    expect([named("Surface"), selected()]).toEqual([[], ["BOARD, mod notes"]]);
    expect(took()).toEqual([]); // the core has no such tab
  });

  test("a tab of the core's comes back over it, by a click or by the core", () => {
    put({ mods: MODS });
    click("BOARD");
    click("Fix the release");
    expect(took()).toEqual([{ type: "focus_tab", tab_id: 70 }]);
    expect([slots(), selected()]).toEqual([[], ["Fix the release"]]);
    click("BOARD");
    putPanes({ ...ONE, active: 71, panes: [{ id: 1, active: 71 }] });
    expect([slots(), selected()]).toEqual([[], ["zsh"]]);
  });

  test("the core's tab that comes back does so without it, each time", () => {
    const front = (id: number) => putPanes({ ...ONE, active: id, panes: [{ id: 1, active: id }] });
    put({ mods: MODS });
    for (let i = 0; i < 2; i++) {
      click("BOARD");
      expect(selected()).toEqual(["BOARD, mod notes"]);
      front(71);
      front(70);
      expect([slots(), selected()]).toEqual([[], ["Fix the release"]]);
    }
    // nor does it when another session was on screen
    click("BOARD");
    put({ desk: { current_session: 8, left_tab: "sessions" } });
    put({ desk: { current_session: 7, left_tab: "sessions" } });
    expect([slots(), selected()]).toEqual([[], ["Fix the release"]]);
  });

  test("a change of the core's that leaves its tab in front leaves it there", () => {
    put({ mods: MODS });
    click("BOARD");
    putTab(71, { dirty: true });
    putPanes(SPLIT);
    putPanes({ ...SPLIT, focused: 2, panes: [{ id: 1, active: 70 }, { id: 2, active: 72 }, { id: 3, active: 0 }] });
    expect(slots()).toHaveLength(1);
  });

  test("the menu of its strip has nothing of the tab under it", async () => {
    put({ mods: MODS });
    putPanes(SPLIT);
    await press("tab-menu-1");
    expect(offered()).toContain("restart");
    click("BOARD");
    await run("restart"); // it was open meanwhile
    expect(took()).toEqual([]);
    await press("tab-menu-1");
    expect(offered()).toEqual(["zoom", "close-pane"]);
    click("Fix the release");
    await press("tab-menu-1");
    expect(offered()).toContain("restart");
    took();
  });

  test("it is in one pane only, and goes with its mod", () => {
    put({ mods: MODS });
    putPanes(SPLIT);
    const tabs = () => named("Row").filter((one) => String(last(one, "label")).startsWith("BOARD, mod notes")).length;
    click("BOARD");
    expect([tabs(), slots().length, named("Surface").map((one) => one.args[0])]).toEqual([1, 1, ["tab-72", "tab-73"]]);
    putPanes({ ...SPLIT, zoomed: 3 });
    expect([tabs(), slots(), named("Surface").map((one) => one.args[0])]).toEqual([1, [], ["tab-73"]]);
    putPanes(SPLIT);
    expect(slots()).toHaveLength(1);
    put({ mods: { items: [] } });
    expect([tabs(), slots(), named("Surface").length]).toEqual([0, [], 3]);
  });
});

describe("what can be done with a tab", () => {
  /** A right click on the tab, then the entry. */
  const choose = async (id: number, entry: string) => {
    const [button_, open] = box(`strip-tab-${id}`).calls.find((call) => call.name === "on_mouse_down")!.args;
    expect(button_).toBe("right");
    open({}, cx);
    expect([work.menus.palette.shown, offered()]).toEqual([true, expect.arrayContaining([entry])]);
    await run(entry);
    return took();
  };
  const FOUR = [70, 71, 74, 75].map((id) => tab(id, id === 70 ? "claude" : "shell", `t${id}`));

  test("the menu's commands are the core's own", async () => {
    put({ tabs: { main_tab: 70, items: FOUR } });
    expect(await choose(74, "split-right")).toEqual([{ type: "split_pane", direction: "right", pane: 1, tab_id: 74 }]);
    expect(await choose(74, "split-down")).toEqual([{ type: "split_pane", direction: "down", pane: 1, tab_id: 74 }]);
    expect(await choose(74, "move-left")).toEqual([{ type: "move_tab", tab_id: 74, pane: 1, index: 1 }]);
    expect(await choose(74, "move-right")).toEqual([{ type: "move_tab", tab_id: 74, pane: 1, index: 3 }]);
    expect(await choose(74, "close")).toEqual([{ type: "close_tab", tab_id: 74 }]);
    expect(await choose(74, "close-others")).toEqual([{ type: "close_tab", tab_id: 71 }, { type: "close_tab", tab_id: 75 }]);
    putTab(74, { preview: true });
    expect(await choose(74, "keep")).toEqual([{ type: "keep_tab", tab_id: 74 }]);
  });

  test("a tab goes to the pane beside its own", async () => {
    // each pane's neighbours, as `uv_view_panes` (src/core/ui_view_desk.odin) has them
    putPanes({ ...SPLIT, panes: [{ id: 1, active: 70, right: 2 }, { id: 2, active: 72, left: 1, down: 3 }, { id: 3, active: 73, left: 1, up: 2 }] });
    expect(await choose(71, "pane-right")).toEqual([{ type: "move_tab", tab_id: 71, pane: 2 }]);
    expect(await choose(72, "pane-down")).toEqual([{ type: "move_tab", tab_id: 72, pane: 3 }]);
    expect(items().map((one) => one.id)).not.toContain("keep");
    expect(offered()).toEqual(["split-right", "split-down", "move-next", "pane-left", "pane-down", "close"]);
    expect(await choose(72, "move-next")).toEqual([{ type: "move_tab", tab_id: 72, pane: 3 }]);
    expect(await choose(73, "move-next")).toEqual([{ type: "move_tab", tab_id: 73, pane: 1 }]); // round again
    // alone in its pane it stays there, and a shell is beside it
    expect(await choose(72, "split-right")).toEqual([{ type: "split_pane", direction: "right", pane: 2 }]);
  });

  test("an agent's tab restarts, and hears other agents or not", async () => {
    putTab(70, { peer_supported: true, peer_muted: false });
    expect(await choose(70, "mute")).toEqual([{ type: "peer_set_mute", tab_id: 70, muted: true }]);
    putTab(70, { peer_muted: true });
    expect(await choose(70, "mute")).toEqual([{ type: "peer_set_mute", tab_id: 70, muted: false }]);
    expect(await choose(70, "restart")).toEqual([{ type: "restart_session", session: 7, tab_id: 70 }]);
    expect([await choose(70, "message"), store.getState().ui]).toMatchObject([[], { message_open: true, message_to: { tab: 70 } }]);
    putTab(70, { harness: "agy" }); // the core types nothing into it
    box("strip-tab-70").calls.find((call) => call.name === "on_mouse_down")!.args[1]({}, cx);
    expect(items().find((one) => one.id === "message")).toMatchObject({ disabled: true, detail: "Antigravity takes none" });
    await choose(71, "close");
    expect(items().map((one) => one.id).filter((id) => ["message", "mute", "restart"].includes(id))).toEqual([]);
  });

  test("the main tab and a pinned one stay first and open", async () => {
    put({ tabs: { main_tab: 70, items: FOUR } });
    putTab(71, { pinned: true });
    await press("tab-menu-1"); // of the tab in front
    expect(offered()).toEqual(["split-right", "split-down", "message", "restart", "close-session", "close-others"]);
    await run("close-session"); // which is how the main tab closes
    expect(took()).toEqual([{ type: "close_session", session: 7 }]);
    expect(await choose(70, "close-others")).toEqual([{ type: "close_tab", tab_id: 74 }, { type: "close_tab", tab_id: 75 }]);
    await choose(74, "move-right");
    expect(offered()).not.toContain("move-left");
    await choose(75, "move-left");
    expect(offered()).not.toContain("move-right");
  });

  test("it goes by what is so when it is chosen", async () => {
    put({ tabs: { main_tab: 70, items: FOUR } });
    box("strip-tab-74").calls.find((call) => call.name === "on_mouse_down")!.args[1]({}, cx);
    put({ tabs: { main_tab: 70, items: [FOUR[0], FOUR[2], FOUR[3]] } });
    await run("move-right");
    expect(took()).toEqual([{ type: "move_tab", tab_id: 74, pane: 1, index: 2 }]);
    put({ tabs: { main_tab: 70, items: [FOUR[0]] } });
    await run("close");
    expect(took()).toEqual([]);
  });

  test("closing others goes on past a question of the window's, but asks about comments one at a time", async () => {
    put({ tabs: { main_tab: 70, items: FOUR } });
    answers.close_tab = { ok: false, needs_confirmation: { summary: "It works", by: "", token: "" } };
    expect(await choose(70, "close-others")).toHaveLength(3);
    answers.close_tab = { ok: false, error: "pending_comments" };
    expect(await choose(70, "close-others")).toEqual([{ type: "close_tab", tab_id: 71 }]);
    expect(toasted).toEqual([]);
  });

  test("files dropped on a pane are typed into what runs there, and open in any other", async () => {
    putPanes(SPLIT);
    const drop = async (pane: number) => (last(named("DropArea", `drop-${pane}`)[0], "on_drop")(["/work/a b.rs", "/work/c.rs"], false, cx), await settle(), took());
    putTab(70, { kind: "shell", status: "running" });
    expect(await drop(1)).toEqual([{ type: "send_text", tab_id: 70, text: "'/work/a b.rs' '/work/c.rs' " }]);
    putTab(70, { kind: "claude" });
    expect(await drop(1)).toEqual([{ type: "send_text", tab_id: 70, text: "'/work/a b.rs' '/work/c.rs' ", generated: true }]);
    // the Finder's (`copy` is true): whole, also in the agent's folder, as Claude and pi take an image by its path
    const own = `${SESSION.cwd}/shot.png`;
    const dropped = async (outside: boolean) => (last(named("DropArea", "drop-1")[0], "on_drop")([own], outside, cx), await settle(), took()[0].text);
    expect([await dropped(true), await dropped(false)]).toEqual([`'${own}' `, "shot.png "]);
    putTab(70, { status: "exited" });
    expect(await drop(1)).toEqual([]);
    putTab(72, { kind: "editor", title: "x.rs" });
    expect(await drop(2)).toEqual([{ type: "focus_pane", pane: 2 }, { type: "open_file", path: "/work/a b.rs" }, { type: "open_file", path: "/work/c.rs" }]);
  });

  test("a tab is dragged to a place in a strip and to another pane", () => {
    putPanes(SPLIT);
    const drag = (id: number) => last(box(`strip-tab-${id}`), "drag_paths");
    const drop = (id: string, paths: string[]) => (id.startsWith("drop-") ? last(named("DropArea", id)[0], "on_drop")(paths, false, cx) : last(box(id), "on_drop")({ paths }, cx), took());
    putTab(71, { title: "src/zsh" });
    expect(drag(71)[0].split("/").at(-1)).toBe("src∕zsh"); // what is seen under the pointer
    expect(drop("strip-tab-70", drag(71))).toEqual([{ type: "move_tab", tab_id: 71, pane: 1, index: 0 }]);
    expect(drop("strip-tab-72", drag(71))).toEqual([{ type: "move_tab", tab_id: 71, pane: 2, index: 0 }]);
    expect(drop("tabs-3", drag(71))).toEqual([{ type: "move_tab", tab_id: 71, pane: 3 }]);
    expect(drop("drop-2", drag(71))).toEqual([{ type: "move_tab", tab_id: 71, pane: 2 }]);
    // on itself, where it is, one that is gone, and a file from the desktop
    expect([drop("strip-tab-71", drag(71)), drop("drop-1", drag(71)), drop("tabs-1", ["/deckhand-tab/999/x"]), drop("tabs-1", ["/Users/me/71/a.txt"])]).toEqual([[], [], [], []]);
  });
});

describe("the strip", () => {
  test("a click focuses a tab; a second one keeps a preview", () => {
    const click = (title: string, click_count = 1) => last(label(title), "on_click")({ click_count }, cx);
    click("zsh");
    click("zsh", 2);
    putTab(71, { preview: true });
    click("zsh");
    click("zsh", 2);
    expect(took()).toEqual([{ type: "focus_tab", tab_id: 71 }, { type: "focus_tab", tab_id: 71 }, { type: "focus_tab", tab_id: 71 }, { type: "keep_tab", tab_id: 71 }]);
  });

  test("the tab in front has a line under it, and follows the core", () => {
    const lines = () => TABS.filter((one) => box(`strip-tab-${one.id}`)).filter((one) => all({ drawn: box(`strip-tab-${one.id}`) }).some((it) => it.component === "Divider" && it.calls.some((call) => call.name === "accent"))).map((one) => one.title);
    expect([inFront(), lines()]).toEqual([["Fix the release"], ["Fix the release"]]);
    putPanes({ ...ONE, active: 71, panes: [{ id: 1, active: 71 }] });
    expect([inFront(), lines()]).toEqual([["zsh"], ["zsh"]]);
    expect(named("Surface").map((one) => one.args[0])).toEqual(["tab-71"]);
    expect(named("Row").filter((one) => last(one, "selected"))).toEqual([]); // no pill
  });

  test("what is known of a tab is on it, or under the pointer", () => {
    const inside = (id: number) => all({ drawn: box(`strip-tab-${id}`) });
    const badges = (id: number) => inside(id).filter((one) => one.component === "Badge").map((one) => one.args[0]);
    const tip = (id: number) => inside(id).find((one) => one.component === "Tooltip")!.args[0];
    expect([badges(70), badges(71), tip(71)]).toEqual([["Primary"], [], "zsh"]);
    putTab(70, { peer_muted: true, model: "gpt-5" });
    expect([badges(70), tip(70)]).toEqual([["Primary", "Muted"], "Codex · model gpt-5"]);
    putTab(71, { opened_by_mod: "clock", exit_message: "It ended" });
    expect([tip(71), last(label("zsh"), "label")]).toEqual(["It ended · Opened by mod clock", "zsh, opened by mod clock"]);
    putTab(71, { done: true });
    expect(inside(71).filter((one) => one.component === "Icon").map((one) => [one.args[0], last(one, "ink")])).toContainEqual(["check", "success"]);
  });

  test("unsaved, preview and pinned are seen and said", () => {
    const inside = () => all({ drawn: label("zsh") });
    const title = () => inside().find((one) => one.component === "Text" && one.args[0] === "zsh")!;
    const seen = () => [inside().some((one) => one.args[0] === "●"), title().calls.some((call) => call.name === "italic"), inside().some((one) => one.args[0] === "star-fill"), last(label("zsh"), "label").replace(", in front", "")];
    expect(seen()).toEqual([false, false, false, "zsh"]);
    putTab(71, { dirty: true });
    expect(seen()).toEqual([true, false, false, "zsh, unsaved changes"]);
    putPanes({ ...ONE, panes: [{ id: 1, active: 71 }] });
    putTab(71, { dirty: false, preview: true });
    expect(seen()).toEqual([false, true, false, "zsh, preview"]);
    expect(last(title(), "ink")).not.toBe("primary");
    putTab(71, { preview: false, pinned: true });
    expect(seen()).toEqual([false, false, true, "zsh, pinned"]);
  });

  test("what a tab wants of the user is said, the most pressing first", () => {
    const said = (more: any) => (putTab(71, { waiting: false, question: false, unseen: false, agent: "idle", ...more }), last(label("zsh"), "label"));
    expect([said({ waiting: true, unseen: true }), said({ agent: "error" }), said({ question: true }), said({ unseen: true })]).toEqual(["zsh, waiting for you", "zsh, stopped with an error", "zsh, asked a question", "zsh, unread"]);
  });

  test("a tab closes from its own button, but not the main or a pinned one", async () => {
    await press("close-71");
    expect(took()).toEqual([{ type: "close_tab", tab_id: 71 }]);
    expect(has("close-70")).toBe(false);
    putTab(71, { pinned: true });
    expect(has("close-71")).toBe(false);
  });

  test("the + adds a shell, a page or a file to the session; an agent starts from its project or from Chats", async () => {
    putPanes(SPLIT);
    await press("new-tab-1");
    expect(items().map((one) => one.label)).toEqual(["Shell", "Browser", "App…", "Changes", "Editor…", "Markdown…"]);
    await pick("new-tab-2", "shell");
    await pick("new-tab-1", "browser");
    await pick("new-tab-1", "changes");
    expect(took()).toEqual([
      { type: "new_shell_tab", session: 7, pane: 2 }, { type: "browser_open", session: 7, url: "" }, { type: "changes_open", session: 7 },
    ]);
    // it opens where the focus is, so the focus goes first; and not at all when that is refused
    await pick("new-tab-2", "browser");
    expect(took()).toEqual([{ type: "focus_pane", pane: 2 }, { type: "browser_open", session: 7, url: "" }]);
    answers.focus_pane = { ok: false, error: "gone" };
    await pick("new-tab-2", "browser");
    expect(took()).toEqual([{ type: "focus_pane", pane: 2 }]);
    expect(toasted).toEqual([["gone", "danger"]]);
  });

  test("the changes say how many files they are, once the core has counted them for the menu that is open", async () => {
    const detail = () => items().find((one) => one.id === "changes").detail;
    await press("new-tab-1");
    expect([sent.at(-1), detail()]).toEqual([{ type: "changes_list" }, undefined]);
    put({ files: { changes: { count: 3 } } });
    await settle();
    expect([detail(), items().length]).toEqual(["3 changed", 6]);
    // a menu that is shut is left alone
    work.menus.palette.shown = false;
    put({ files: { changes: { count: 4 } } });
    await settle();
    expect(detail()).toBe("3 changed");
  });

  test("an editor and a Markdown page ask for a path first", async () => {
    for (const [entry, title, type] of [["editor", "Open in an editor", "open_file"], ["markdown", "Open as Markdown", "markdown_open"]]) {
      await pick("new-tab-1", entry);
      expect([work.adding.fileForm.shown, took()]).toEqual([true, []]);
      expect(last(named("FormModal").find((one) => one.args[1] === title)!, "submit_disabled")).toBe(true);
      work.adding.path.set_value(" docs/A.md ");
      answers[type] = { ok: false, error: "no such file" };
      await submit("FormModal", title);
      expect([work.adding.fileForm.shown, work.adding.path.value()]).toEqual([true, " docs/A.md "]);
      rig.answers = {};
      await submit("FormModal", title);
      expect(work.adding.fileForm.shown).toBe(false);
      expect(took()).toEqual(Array(2).fill({ type, session: 7, path: "docs/A.md" }));
    }
  });
});

describe("the header", () => {
  test("says the harness, the project with its branch, and how the panes are split", () => {
    expect(named("Icon")[0].args).toEqual(["codex"]);
    expect([last(button("project"), "label"), last(button("project"), "tooltip")]).toEqual(["deckhand", "Worktree feat/x"]);
    expect(named("Text", "3 panes")).toEqual([]);
    putPanes(SPLIT);
    expect(named("Text", "3 panes")).toHaveLength(1);
    put({ files: {} });
    expect(last(button("project"), "tooltip")).toBe("deckhand");
  });

  test("the project's name leads to its other sessions, and to the last one of the others", async () => {
    put({
      workspaces: { items: [{ id: 2, name: "deckhand" }, { id: 3, name: "site" }, { id: 4, name: "empty" }] },
      sessions: { open: [SESSION, { id: 8, title: "Docs", project: 2 }, { id: 9, title: "Old", project: 3, shown_at: 1 }, { id: 10, title: "New", project: 3, shown_at: 2 }, { id: 11, home: true, project: 2 }] },
    });
    await press("project");
    expect(items().map(({ id, label }) => [id, label])).toEqual([["session-7", "Fix the release"], ["session-8", "Docs"], ["session-10", "site"], ["new", "New session…"], ["open", "Open project…"]]);
    await run("session-10");
    expect(took()).toEqual([{ type: "focus_session", session: 10, reopen: true }]); // its agent may have exited
    await run("new");
    await run("open");
    expect([(store.getState() as any).ui.new_menu_open, ran]).toEqual([true, ["add_project"]]);
  });

  test("the modes of the project are there without a file open, with the counts the core has", async () => {
    put({ tabs: { main_tab: 70, items: TABS.filter((one) => one.set !== "ide"), project_sessions: 3, project_jobs: 0, project_tools: 2 } });
    expect(["ide", "jobs", "tools", "settings"].map((mode) => button(`mode-${mode}`).args[2])).toEqual(["Open IDE", "Jobs", "Tools 2", "Project settings"]);
    for (const mode of ["jobs", "tools", "settings"]) await press(`mode-${mode}`);
    expect(ran).toEqual(["show_jobs", "show_tools", "show_project_settings"]);
  });

  test("the most pressing state wins", () => {
    const flags = ["waiting", "error", "question", "working", "done"];
    const words = flags.map((_, i) => statusOf(Object.fromEntries(flags.slice(i).map((flag) => [flag, true])))[1]);
    expect([...words, statusOf({})[1]]).toEqual(["Waiting", "Error", "Blocked", "Running", "Done", "Idle"]);
  });

  test("back is there when there is a session to go back to", async () => {
    expect(has("back")).toBe(false);
    put((s: any) => ({ desk: { ...s.desk, back_session: 3 } }));
    await press("back");
    expect(took()).toEqual([{ type: "focus_session", session: 3 }]);
  });

  test("the inspection, the pin and the handoff", async () => {
    await press("inspect-ui");
    expect(ran).toEqual(["inspect_ui"]);
    await press("pin");
    putSession({ pinned: true });
    await press("pin");
    expect(took()).toEqual([{ type: "set_pinned", pi_session_id: "abc", pinned: true }, { type: "set_pinned", pi_session_id: "abc", pinned: false }]);
    await pick("session-menu", "handoff");
    expect((store.getState() as any).ui.handoff_open).toBe(true);
  });

  test("an agent is stopped, restarted or resumed by what it does now", async () => {
    const press_ = async (words: string) => {
      await press("session-menu");
      expect(items().find((one) => one.id === "restart").label).toBe(words);
      await run("restart");
      return took()[0];
    };
    expect(await press_("Stop and restart")).toEqual({ type: "restart_session", session: 7, tab_id: 70 });
    putTab(70, { agent: "idle" });
    expect(await press_("Restart session")).toEqual({ type: "restart_session", session: 7, tab_id: 70 });
    putTab(70, { status: "exited" });
    expect(await press_("Resume session")).toEqual({ type: "claude_restart", tab_id: 70 });
    putTab(70, { kind: "pi" });
    expect(await press_("Resume session")).toEqual({ type: "pi_restart", tab_id: 70 });
    expect(items().map((one) => one.id)).not.toContain("restart-model");
    putTab(70, { pick_model: true });
    await pick("session-menu", "restart-model");
    expect(took()).toEqual([{ type: "pi_restart", tab_id: 70, pick_model: true }]);
  });

  test("a loading page is stopped, an app restarted and its boxes shown", async () => {
    await press("session-menu");
    expect(offered().filter((id) => ["stop", "restart-app", "inspect-app"].includes(id))).toEqual([]);
    putTab(70, { kind: "browser", loading: true });
    await pick("session-menu", "stop");
    putTab(70, { kind: "app" });
    await pick("session-menu", "restart-app");
    await pick("session-menu", "inspect-app");
    expect(took()).toEqual([{ type: "browser_stop", tab_id: 70 }, { type: "app_restart", tab_id: 70 }, { type: "app_inspect", tab_id: 70, on: true }]);
  });

  test("a rename goes to the session it was asked of", async () => {
    await press("rename");
    expect([work.renaming.shown, work.name.value(), work.renaming.dirty]).toEqual([true, "Fix the release", false]);
    work.name.set_value("  ");
    expect(work.renaming.dirty).toBe(true);
    expect(last(named("FormModal").find((one) => one.args[1] === "Rename session")!, "submit_disabled")).toBe(true);
    work.name.set_value(" Ship it ");
    put({ desk: { current_session: 0 } });
    answers.claude_rename = { ok: false, error: "busy" };
    await submit("FormModal", "Rename session");
    expect([work.renaming.shown, toasted]).toEqual([true, [["busy", "danger"]]]); // and the name is not lost
    rig.answers = {};
    await submit("FormModal", "Rename session");
    expect(work.renaming.shown).toBe(false);
    const rename = { type: "claude_rename", claude_session_id: "abc", title: "Ship it" };
    expect(took()).toEqual([rename, rename]);
  });

  test("an answer to a rename that was left is not for the one after it", async () => {
    for (const said of [{ ok: true }, { ok: false, error: "busy" }]) {
      let answer!: (said: any) => void;
      answers.claude_rename = new Promise((done) => (answer = done));
      await press("rename");
      work.name.set_value("First");
      last(named("FormModal").find((one) => one.args[1] === "Rename session")!, "on_submit")(cx);
      draw();
      work.renaming.dismiss();
      await press("rename");
      work.name.set_value("Second");
      answer(said);
      await settle();
      expect([work.renaming.shown, work.renaming.dirty, work.name.value(), toasted]).toEqual([true, true, "Second", []]);
      rig.answers = {};
      await submit("FormModal", "Rename session");
      expect(work.renaming.shown).toBe(false);
      expect(took().map((one) => one.title)).toEqual(["First", "Second"]);
    }
  });

  test("a pi session is renamed by pi, and only when it can be", async () => {
    putSession({ agent: "pi", harness: "", pi_rename: true });
    await press("rename");
    work.name.set_value("Ship it");
    await submit("FormModal", "Rename session");
    expect(took()).toEqual([{ type: "pi_rename", pi_session_id: "abc", name: "Ship it" }]);
    for (const more of [{ agent: "pi", pi_rename: false }, { machine: 2 }, { home: true }, { pi_session_id: "" }]) {
      putSession(more);
      expect([more, has("rename")]).toEqual([more, false]);
    }
  });

  test("the menu of a session that closed under it has nothing to offer", async () => {
    await press("session-menu");
    put({ desk: { current_session: 0 }, sessions: { open: [] }, tabs: { items: [] }, panes: { sessions: [] } });
    expect(work.sessionActions(work.session.value)).toEqual([]);
    await run("close-session"); // it was on screen still
    expect(took()).toEqual([]);
  });

  test("a Dry Dock is known by its colour and its mark, Atlas by its own, and no other project by any", () => {
    const area = () => [named("Area")[0].args[0], named("Icon", "dry-dock").length];
    expect(area()).toEqual(["none", 0]);
    put({ workspaces: { items: [{ id: 2, name: "checkout", kind: "dry_dock" }] } });
    expect(area()).toEqual(["dock", 1]);
    put({ desk: { home_open: true }, sessions: { home: 7, open: [{ ...SESSION, project: 0, home: true }] } });
    expect(area()).toEqual(["atlas", 0]);
  });
});

describe("Atlas's chat", () => {
  const VIEW = (id: number, title: string) => tab(id, "atlas_view", title, { pinned: true });
  const VIEWS = [VIEW(74, "Inbox"), VIEW(75, "Memory"), VIEW(76, "Activity & Audit")];
  const home = (active = 70, more: any[] = []) => ({
    desk: { home_open: true, current_session: 3 },
    sessions: { home: 7, open: [{ ...SESSION, agent: "pi", harness: "", home: true, active_tab: active }] },
    tabs: { main_tab: 70, items: [tab(70, "pi", "Atlas", { pinned: true }), ...VIEWS, ...more] },
    panes: { sessions: [{ ...ONE, active, panes: [{ id: 1, active }], ide: undefined }] },
    atlas: { name: "Atlas", inbox: { items: [{ id: "p1", kind: "customization" }, { id: "p2", kind: "customization" }] } },
  });
  const bar = () => named("HeaderTabs", "atlas-tabs")[0];
  const go = async (page: string) => (last(bar(), "on_select")(bar().args[1].indexOf(page), cx), settle());

  test("its pages are in its bar, with what waits, and not in the strip", async () => {
    start(home());
    expect([bar().args.slice(1), last(bar(), "index")]).toEqual([[["Chat", "Inbox", "Memory", "Activity & Audit"], [0, 2, 0, 0]], 0]);
    expect(named("Surface").map((one) => one.args[0])).toEqual(["tab-70"]);
    expect([box("tabs-1"), has("mode-jobs"), has("back"), has("rename"), has("pin")]).toEqual([undefined, false, false, false, false]); // no strip with nothing in it
    for (const [page, atlas_tab] of [["Inbox", "inbox"], ["Memory", "memory"], ["Activity & Audit", "log"]]) {
      await go(page);
      expect((store.getState() as any).ui).toEqual({ atlas_open: true, atlas_tab });
    }
    expect(took()).toEqual([]);
    await press("session-menu");
    expect(items().map((one) => one.id)).toEqual(["restart"]);
    await press("atlas-back");
    expect(took()).toEqual([{ type: "set_home", open: false }]);
  });

  test("the strip has what Atlas has open, and Chat is the way back from it", async () => {
    start(home(71, [tab(71, "shell", "zsh")]));
    expect(inFront()).toEqual(["zsh"]);
    expect([label("Atlas"), label("Inbox"), last(bar(), "index")]).toEqual([undefined, undefined, -1]);
    await go("Chat");
    expect(took()).toEqual([{ type: "focus_tab", tab_id: 70 }]);
    await pick("atlas-new-tab", "shell");
    expect(took()).toEqual([{ type: "new_shell_tab", session: 7, pane: 1 }]);
  });

  test("a page's tab that the core has in front shows the chat under that page", () => {
    start(home(75));
    expect([named("Surface").map((one) => one.args[0]), last(bar(), "index")]).toEqual([["tab-70"], 0]);
  });
});

describe("closing", () => {
  test("a refusal is said, unless the window asks about it", async () => {
    await pick("session-menu", "close-session");
    expect(took()).toEqual([{ type: "close_session", session: 7 }]);
    answers.close_session = { ok: false, needs_confirmation: { summary: "It works", by: "", token: "" } };
    await pick("session-menu", "close-session");
    expect(toasted).toEqual([]);
    answers.close_session = { ok: false, error: "not now" };
    await pick("session-menu", "close-session");
    expect(toasted).toEqual([["not now", "danger"]]);
  });

  test("a session with unsent comments asks first", async () => {
    answers.close_session = { ok: false, error: "pending_comments" };
    await pick("session-menu", "close-session");
    expect([work.unsent.shown, toasted]).toEqual([true, []]);
    rig.answers = {};
    took();
    await submit("FormModal", "Drop this session's comments?");
    expect(took()).toContainEqual({ type: "close_session", session: 7, comments: "drop" });
    expect(work.unsent.shown).toBe(false);
  });

  test("a tab with unsent comments asks whoever closed it, and sends or drops them", async () => {
    for (const [answer, go] of [["send", () => submit("FormModal", "Send this tab's comments first?")], ["drop", () => press("drop-comments")]] as const) {
      putTab(71, { comments_ask: true });
      expect(work.unsent.shown).toBe(true);
      await go();
      expect(took()).toEqual([{ type: "close_tab", tab_id: 71, comments: answer }]);
      putTab(71, { comments_ask: false });
      expect(work.unsent.shown).toBe(false);
    }
    // the tab is gone by itself: its question goes, and leaves what was opened over it
    putTab(71, { comments_ask: true });
    work.startRename(SESSION);
    putTab(71, { comments_ask: false });
    expect([work.unsent.shown, work.renaming.shown]).toEqual([false, true]);
    took();
    // cancelled: the core stops asking
    putTab(71, { comments_ask: true });
    draw();
    work.unsent.dismiss();
    expect(took()).toEqual([{ type: "comments_ask_cancel" }]);
  });
});

describe("nothing on screen", () => {
  test("offers a session, a project and the palette while nothing is open", async () => {
    start({ desk: {}, sessions: { open: [{ id: 5, home: true, shown_at: 20 }] } });
    expect(named("EmptyState", "Nothing is open")).toHaveLength(1);
    expect(named("Surface")).toEqual([]);
    expect(named("BrandMark").map((one) => last(one, "size"))).toEqual(["lg"]);
    // three buttons do not fit side by side in a narrow window
    const actions = last(named("EmptyState")[0], "action").drawn;
    expect([actions.component, actions.calls.some((call: Call) => call.name === "flex_wrap"), all({ drawn: actions }).filter((one) => one.component === "Button").length]).toEqual(["Row", true, 3]);
    await press("home-chat");
    await press("home-palette");
    expect((store.getState() as any).ui).toEqual({ new_menu_open: true, palette_open: true });
    await press("home-project");
    expect(ran).toEqual(["add_project"]);
  });

  test("why the IDE cannot show a change is said in its place, and leads to the files", async () => {
    start({ desk: {}, ui: { ide_open: true, ide_tab: "changes", ide_note: { title: "site has no session yet", text: "Open a file" } } });
    expect(named("EmptyState").map((one) => one.args[0])).toEqual(["site has no session yet"]);
    await press("note-explorer");
    expect((store.getState() as any).ui.ide_tab).toBe("tree");
  });

  test("what a commit did to a file is over the tabs, until it is closed", async () => {
    const commit = { root: "/r", hash: "abc", short: "a", subject: "why", path: "src/a.rs", from: "b.rs" };
    start({ desk: {}, ui: { ide_open: true, ide_tab: "history", ide_commit: commit } });
    expect(named("Surface").map((one) => one.args)).toEqual([["commit-diff", { kind: "diff", root: "/r", commit: "abc", path: "src/a.rs", from: "b.rs" }]]);
    await press("commit-close");
    expect((store.getState() as any).ui.ide_commit ?? null).toBeNull();
    expect(named("Surface")).toHaveLength(0);
  });

  test("an empty store draws", () => {
    rig.store = createDeckhandStore();
    rig.watching = [];
    rig.work = new Work();
    work.init(undefined, cx);
    expect(named("EmptyState", "Nothing is open")).toHaveLength(1);
  });

  const DECK = [
    { id: 1, home: true, title: "Atlas" }, { id: 3, title: "Idle", project: 2, agent: "pi" }, { id: 4, title: "Busy", project: 2, agent: "claude", working: true, question: true, pi_session_id: "b", pinned: true },
    { id: 5, title: "Asks", agent: "claude", harness: "codex", waiting: true, machine: 1 }, { id: 6, title: "", project: 2, agent: "pi", unseen: true, done: true },
  ];
  const open = () => start({ desk: { current_session: 0, home_open: false }, sessions: { open: DECK }, workspaces: { items: [{ id: 2, name: "deckhand" }], machines: [{ no: 1, name: "Studio" }] } });

  test("the open sessions are the deck, each once, those that need the user first", () => {
    open();
    expect(named("EmptyState")).toEqual([]);
    const groups = named("Section").map((one) => [one.args[0], last(one, "count"), all({ drawn: one }).filter((it) => it.component === "Row" && last(it, "label")).map((it) => last(it, "label"))]);
    expect(groups).toEqual([
      ["Needs you", 2, ["Asks, Chats · Studio, Waiting", "Untitled session, deckhand, Done"]], ["Working", 1, ["Busy, deckhand, Blocked"]], ["Other sessions", 1, ["Idle, deckhand, Idle"]],
    ]);
    expect(named("Icon").map((one) => one.args[0])).toEqual(["codex", "pi", "claude", "pi"]);
    expect(named("Badge").map((one) => one.args[0])).toEqual(["Unread"]);
    // it goes once one of them is on screen, or Atlas is
    put({ desk: { current_session: 3 } });
    expect(named("Section")).toEqual([]);
  });

  test("a card focuses, pins and closes its session, and a new one is at hand", async () => {
    open();
    last(label("Busy"), "on_click")({}, cx);
    await press("deck-focus-3");
    await press("deck-pin-4");
    await press("deck-close-5");
    expect(took()).toEqual([
      { type: "focus_session", session: 4, reopen: true }, { type: "focus_session", session: 3, reopen: true }, { type: "set_pinned", pi_session_id: "b", pinned: false }, { type: "close_session", session: 5 },
    ]);
    expect(has("deck-pin-3")).toBe(false); // it has nothing to be pinned by
    await press("deck-new");
    expect((store.getState() as any).ui.new_menu_open).toBe(true);
    // unsent comments are asked about here too
    answers.close_session = { ok: false, error: "pending_comments" };
    await press("deck-close-4");
    expect(work.unsent.shown).toBe(true);
  });
});

describe("the handoff", () => {
  const ui = () => (store.getState() as any).ui;
  const options = () => work.handoff.target.options.map((one: any) => one.value);
  const handOff = async (to: string, note = "") => {
    setUi({ handoff_open: true });
    work.handoff.target.set_value(to);
    work.handoff.note.set_value(note);
    await submit("FormSheet", "Hand off");
    return took();
  };

  test("the sheet follows `ui.handoff_open`, and closing it clears that", () => {
    expect(work.handoff.sheet.args).toEqual(["sheet"]);
    expect(work.handoff.sheet.shown).toBe(false);
    setUi({ handoff_open: true });
    expect(work.handoff.sheet.shown).toBe(true);
    work.handoff.note.set_value("half a note");
    expect(work.handoff.sheet.dirty).toBe(true);
    draw();
    work.handoff.sheet.dismiss();
    expect([ui().handoff_open, work.handoff.note.value()]).toEqual([false, ""]);
    // it goes when it is told to, with the note that was begun, and without what is over it
    setUi({ handoff_open: true });
    work.handoff.note.set_value("half a note");
    work.startRename(SESSION);
    draw();
    setUi({ handoff_open: false });
    expect([work.handoff.sheet.shown, work.handoff.note.value(), work.renaming.shown]).toEqual([false, "", true]);
    start({ ui: { handoff_open: true } });
    expect(work.handoff.sheet.shown).toBe(true); // it was asked for before the panel was there
  });

  test("offers the agents installed here, another than this one first", () => {
    setUi({ handoff_open: true });
    expect(options()).toEqual(["pi", "claude", "codex"]);
    expect(work.handoff.target.value()).toBe("pi");
    const harnesses = [{ id: "pi", installed: true }, { id: "claude", installed: true }, { id: "new", installed: true }];
    const to = (session: any) => targetsOf(session, harnesses).map((one: any) => one.value);
    expect([to(SESSION), to({ ...SESSION, machine: 2 }), to({ ...SESSION, home: true }), to(null)]).toEqual([["pi", "claude"], ["claude"], [], []]);
  });

  test("an agent beside this one gets the note as its first prompt", async () => {
    answers.new_claude_tab = { ok: true, created_id: 99 };
    expect(await handOff("claude", " Look at x ")).toEqual([{ type: "new_claude_tab", session: 7 }, { type: "claude_prompt", tab_id: 99, text: "Look at x" }]);
    expect([work.handoff.sheet.shown, ui().handoff_open]).toEqual([false, false]);
    expect(await handOff("codex")).toEqual([{ type: "new_claude_tab", session: 7, harness: "codex" }]);
    answers.pi_tab_open = { ok: true, created_id: 98 };
    expect(await handOff("pi", "Look")).toEqual([{ type: "pi_tab_open", cwd: "/w/deckhand", title: "Fix the release", prompt: "Look" }, { type: "focus_tab", tab_id: 98 }]);
  });

  test("a pi conversation goes to another machine whole", async () => {
    const copy = { project_id: 2, pi_session_id: "abc", to_project_id: 9, run: true, folder: "/w" };
    putSession({ agent: "pi", harness: "", handoff: [{ ...copy, label: "studio" }] });
    expect(await handOff("machine:9")).toEqual([{ type: "pi_handoff", ...copy }]);
    setUi({ handoff_open: true });
    work.handoff.target.set_value("machine:9");
    expect(named("CodeEditor")).toEqual([]); // it takes no note
    work.handoff.target.set_value("claude");
    expect([named("CodeEditor").map((one) => one.args[0] === work.handoff.note), work.handoff.note.args[0]]).toEqual([[true], "markdown"]);
  });

  test("a refusal keeps the sheet and the note, and it is sent once", async () => {
    answers.new_claude_tab = { ok: false, error: "too many tabs" };
    setUi({ handoff_open: true });
    work.handoff.target.set_value("claude");
    work.handoff.note.set_value("Look");
    const sheet = named("FormSheet")[0];
    last(sheet, "on_submit")(cx);
    last(sheet, "on_submit")(cx);
    await settle();
    expect(took()).toEqual([{ type: "new_claude_tab", session: 7 }]);
    expect([work.handoff.sheet.shown, work.handoff.note.value(), toasted]).toEqual([true, "Look", [["too many tabs", "danger"]]]);
  });

  test("an answer to one that was left is not for the sheet that is open now", async () => {
    for (const said of [{ ok: true, created_id: 99 }, { ok: false, error: "too many tabs" }]) {
      const waiting: ((said: any) => void)[] = [];
      const go = () => {
        answers.new_claude_tab = new Promise((done) => waiting.push(done));
        last(named("FormSheet")[0], "on_submit")(cx);
      };
      const open = (note: string) => {
        setUi({ handoff_open: true });
        work.handoff.target.set_value("claude");
        work.handoff.note.set_value(note);
      };
      const shows = () => [work.handoff.sheet.shown, ui().handoff_open, work.handoff.note.value(), last(named("FormSheet")[0], "submitting"), toasted];
      open("");
      go();
      draw();
      work.handoff.sheet.dismiss();
      open("Second");
      expect(shows()).toEqual([true, true, "Second", false, []]);
      waiting[0](said);
      await settle();
      expect(shows()).toEqual([true, true, "Second", false, []]);
      // nor does it end the wait of one that is sent meanwhile
      go();
      work.handoff.sheet.dismiss();
      open("Third");
      go();
      waiting[1](said);
      await new Promise((done) => setTimeout(done, 0));
      expect(shows()).toEqual([true, true, "Third", true, []]);
      waiting[2]({ ok: true, created_id: 98 });
      await settle();
      expect(shows()).toEqual([false, false, "", false, []]);
      // and what was left goes no further: its tab gets no note
      const opens = { type: "new_claude_tab", session: 7 };
      expect(took()).toEqual([opens, opens, opens, { type: "claude_prompt", tab_id: 98, text: "Third" }]);
    }
  });

  test("a pi tab that opens after its sheet was left is not focused", async () => {
    for (const again of [false, true]) {
      let answer!: (said: any) => void;
      answers.pi_tab_open = new Promise((done) => (answer = done));
      setUi({ handoff_open: true });
      work.handoff.target.set_value("pi");
      last(named("FormSheet")[0], "on_submit")(cx);
      draw();
      work.handoff.sheet.dismiss();
      if (again) setUi({ handoff_open: true });
      answer({ ok: true, created_id: 98 });
      await settle();
      expect(took().map((one) => one.type)).toEqual(["pi_tab_open"]);
      expect(work.handoff.sheet.shown).toBe(again);
    }
  });

  test("goes on from the session it was opened for", async () => {
    setUi({ handoff_open: true });
    put({ desk: { current_session: 0 } });
    work.handoff.target.set_value("claude");
    await submit("FormSheet", "Hand off");
    expect(took()).toEqual([{ type: "new_claude_tab", session: 7 }]);
  });

  test("without a session nobody can take it", () => {
    start({ desk: {} });
    setUi({ handoff_open: true });
    expect(last(named("FormSheet")[0], "submit_disabled")).toBe(true);
  });
});

describe("what draws it again", () => {
  const again = (change: () => void) => ((rig.refreshed = 0), change(), refreshed);

  test("nothing of the other panels", () => {
    putPanes(SPLIT);
    for (const slice of ["jobs", "notifications", "atlas", "navigation", "status", "mods"]) expect([slice, again(() => put({ [slice]: { items: [1] } }))]).toEqual([slice, 0]);
    expect(again(() => put({ settings: { theme: "warm", harnesses: [] } }))).toBe(0);
    expect(again(() => setUi({ palette_open: true, dry_dock_open: true, ide_tab: "search" }))).toBe(0);
  });

  test("nothing of other sessions, or of what it does not show of its own", () => {
    const other = { id: 8, title: "Other" };
    expect(again(() => put({ sessions: { open: [{ ...SESSION, shown_at: 99, tokens: 5 }, other] } }))).toBe(0);
    expect(again(() => putTab(90, { title: "changed" }))).toBe(0);
    expect(again(() => put((s: any) => ({ panes: { sessions: [...s.panes.sessions, { ...ONE, session: 8 }] } })))).toBe(0);
  });

  test("what it does show", () => {
    for (const change of [() => putSession({ title: "New" }), () => putTab(71, { dirty: true }), () => putPanes(SPLIT), () => setUi({ ide_open: true })]) expect(again(change)).toBeGreaterThan(0);
  });
});

test("each harness has Deckhand's own icon", () => {
  const own = readdirSync(`${ROOT}assets/icons`).map((file) => file.replace(".svg", ""));
  for (const harness of ["pi", "claude", "codex", "agy", "copilot"]) expect(own).toContain(iconOf({ kind: "claude", harness }));
});

test("ids are said once, so no two controls share a state", () => {
  putPanes(SPLIT);
  const ids = draw().flatMap((one) => (one.component === "div" ? [last(one, "id")] : ["Button", "IconButton", "Surface", "SegmentedControl"].includes(one.component) ? [one.args[0]] : [])).filter(Boolean);
  expect(ids.filter((id, i) => ids.indexOf(id) !== i)).toEqual([]);
});
