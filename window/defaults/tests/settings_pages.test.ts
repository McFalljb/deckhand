// Settings: appearance, layout, editor, files, sessions, notifications, updates. (What draws them: settings_core.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { all, type Drawn, last, ROOT, STATES } from "./load";
import { changes, copied, core, cx, draw, escape, field, fill, LATER, model, named, old, open, openFile, own, press, ran, refuse, SEEN, settle, setUi, show, start, store, SWITCHES, toasts, view } from "./settings_core";
const { index, placeFor, TABS } = model;

/** The editors, as the window keeps them. */
const EDITOR = { autosave: "off", trim_spaces: false, final_newline: false, wrap_code: false, wrap_markdown: true, line_numbers: true, indent_guides: true, tab_size: 4, hard_tabs: false };
const DATA = "/home/me/Library/Application Support/Deckhand";
/** The settings' own view, with another value of some. */
const having = (values: Record<string, unknown>) => ({ settings: { settings: SEEN.settings!.settings.map((one) => (one.name in values ? { ...one, value: values[one.name] } : one)) } });
const FOLDERS = [{ folder: "main", path: "/old", chosen: true }, { folder: "jobs", path: "/old/jobs", chosen: false }, { folder: "memory", path: "/notes", chosen: true }, { folder: "atlas", path: "/old/atlas", chosen: false }, { folder: "chats", path: "/chats", chosen: true }];
const NOTHING = Object.fromEntries(Object.keys(SEEN).map((name) => [name, undefined]));
async function begin(views: object = {}) {
  await start({ settings: { ...SEEN.settings, folders: FOLDERS }, ...views }, { editor: { ...EDITOR, path: `${DATA}/editor.json` } });
  for (const opens of ["file.open", "browser.open", "app.open"] as const) core.on(opens, () => ({ tab: "tab_1", session: "ses_1" }));
  for (const several of ["agent.reload", "agent.restart"] as const) core.on(several, () => ({ now: [], once_idle: [], cant: [] }));
  core.on("workspace.open", () => ({ session: "ses_1" }));
}
beforeEach(() => begin());

const set = (name: string, value: unknown) => ({ type: "setting.set", setting: { name, value } });
const flip = async (id: string, on: boolean) => (last(named("Switch", id)[0], "on_change")(on, cx), await settle());
/** Chooses a segment by its words. */
const choose = async (id: string, label: string) => {
  const [control] = named("SegmentedControl", id);
  last(control, "on_select")(control.args[1].indexOf(label), cx);
  await settle();
};
const select = async (key: string, value: string) => {
  view.selects[key].set_value(value); // (as the control does, before it says so)
  last(named("Select", view.selects[key])[0], "on_change")(value, cx);
  await settle();
};
const cards = () => named("Row").filter((one) => last(one, "label")?.endsWith(" theme"));
const chosen = () => cards().filter((one) => last(one, "selected")).map((one) => last(one, "label"));
const card = async (label: string) => (last(cards().find((one) => last(one, "label") === label), "on_click")({}, cx), await settle());
const ids = () => draw().filter((one) => ["Button", "IconButton", "Switch", "SegmentedControl", "Tabs", "SettingRow"].includes(one.component)).map((one) => one.args[0]);
const texts = () => named("Text").map(({ args }) => args[0]);
/** Opens a page, does one thing, and expects just these commands. */
const does = async (page: string, act: () => Promise<unknown>, ...commands: object[]) => (await open(page), await act(), expect(changes()).toEqual(commands));

describe("what is changed", () => {
  test("the look", async () => {
    await does("appearance", () => press("choose-ui"));
    expect(old).toEqual([{ type: "choose_ui" }]);
    await does("appearance", () => card("Warm theme"), set("theme", "warm"));
    await does("appearance", () => choose("appearance-mode", "Light"), set("appearance", "light"));
    await does("appearance", () => choose("appearance-mode", "Dark")); // it is that already
    await does("appearance", () => choose("text-size", "Large"), set("text_size", "large"));
    await does("appearance", () => press("term-text-more"), set("terminal_text_size", 15));
    await does("appearance", () => press("term-text-reset"), set("terminal_text_size", 0));
    await does("appearance", () => flip("reduce_motion-switch", true), set("reduce_motion", true));
    await does("appearance", () => flip("dim_panes-switch", false), set("dim_panes", false));
    expect(cards().map((one) => last(one, "label"))).toEqual(["Deckhand Signature theme", "Standard theme", "Ghostty theme", "Warm theme"]);
    // the user's own is there as well
    show(having({ theme: "my_own", terminal_text_size: 0 }));
    await settle();
    expect([chosen(), cards().length, texts().includes("The theme's")]).toEqual([["My own theme"], 5, true]);
  });

  test("the editor: the window's own, asked for before the press is over", async () => {
    own.answers.set_editor = { end: "ok", reply: {} };
    const edits = async (act: () => unknown, settings: object) => (old.length = 0, await open("editor"), await act(), expect([old, changes(), toasts]).toEqual([[{ type: "set_editor", ...settings }], [], []]));
    await open("editor");
    // (nothing is waited for: later the window refuses it)
    last(named("Switch", "trim_spaces-toggle")[0], "on_change")(true, cx);
    expect(old).toEqual([{ type: "set_editor", trim_spaces: true }]);
    await settle();
    for (const id of ["final_newline", "wrap_code", "wrap_markdown", "line_numbers", "indent_guides"] as const) {
      expect(last(named("Switch", `${id}-toggle`)[0], "checked")).toBe(EDITOR[id]);
      await edits(() => flip(`${id}-toggle`, !EDITOR[id]), { [id]: !EDITOR[id] });
    }
    await edits(() => choose("autosave-when", "After a pause"), { autosave: "pause" });
    await edits(() => choose("hard_tabs-with", "Tabs"), { hard_tabs: true });
    await edits(() => choose("tab_size-width", "2"), { tab_size: 2 });
    // a width of the user's own file is one to choose too
    setUi({ editor: { ...EDITOR, tab_size: 3 } });
    expect(named("SegmentedControl", "tab_size-width")[0].args[1]).toEqual(["2", "4", "8", "3"]);

    for (const [error, said] of [["editor.json cannot be read", "editor.json cannot be read"], ["", "The setting was not saved"]]) {
      toasts.length = 0;
      own.answers.set_editor = { end: "refused", refusal: { code: "not_now", message: error } };
      await flip("wrap_code-toggle", true);
      expect(toasts).toEqual([[said, "danger"]]);
    }
    // a file that is wrong is said here, with the way to it
    const path = `${DATA}/editor.json`;
    setUi({ editor: { ...EDITOR, problem: "editor.json cannot be read", path } });
    await does("editor", () => press("editor-file"), { type: "file.open", path });
    expect(view.shell.is_open()).toBe(false);
    // it is opened in Atlas's session when there is no other
    show({ desk: { session: undefined } });
    await does("editor", () => press("editor-file"), { type: "file.open", path, background: true });
    expect(toasts).toEqual([["editor.json is open in Atlas's tabs"]]);
  });

  test("a file that isn't there is told by its code, never by the words", async () => {
    const path = `${DATA}/editor.json`;
    setUi({ editor: { ...EDITOR, problem: "torn", path } });
    for (const [code, words, said] of [["not_found", "Nothing by that name.", `There is no ${path} yet. Its agent makes it, or you can in a shell.`], ["no_access", "no such file", "no such file"]] as const) {
      await open("editor");
      core.on("file.open", () => refuse(code, words));
      await press("editor-file");
      expect([toasts.map(([words]) => words), view.shell.is_open(), view.form]).toEqual([[said], true, null]);
    }
    // when creation is offered, it creates and opens the file — even when the reply has no path (already_done)
    for (const [reply, opened] of [[() => ({ path: "/code/one/REAL.md" }), "/code/one/REAL.md"], [() => refuse("already_done"), "/code/one/NEW.md"]] as const) {
      await open("editor");
      let created = false;
      core.on("file.open", () => (created ? { tab: "tab_1", session: "ses_1" } : refuse("not_found", "missing")));
      core.on("file.create", () => ((created = true), reply()));
      openFile(view, cx, "/code/one/NEW.md", true);
      await settle();
      expect(view.form?.title).toBe("Create NEW.md?");
      await fill({});
      expect([changes(), view.shell.is_open()]).toEqual([[{ type: "file.open", path: "/code/one/NEW.md" }, { type: "file.create", path: "/code/one/NEW.md" }, { type: "file.open", path: opened }], false]);
    }
  });

  test("the layout and the window's own files", async () => {
    await open("layout");
    await press("kit-gallery-open");
    expect([store.getState().ui.kit_gallery, view.shell.is_open()]).toEqual([true, false]);
    // it is beside the editor's own file, which the window says
    await does("layout", () => press("ui-folder-open"), { type: "workspace.open", path: `${DATA}/ui` });
    expect(view.shell.is_open()).toBe(false);
    await does("layout", () => press("panel-problems-open"), { type: "workspace.open", path: `${DATA}/ui` });
    setUi({ editor: EDITOR });
    await does("layout", () => press("ui-folder-open"));
    expect([copied, toasts.length]).toEqual([["~/Library/Application Support/Deckhand/ui"], 1]);
    await does("layout", () => press("inspector-reset-go"), { type: "view.layout", right_open: true, right_width: 320 }); // and nothing else of the window
    await does("layout", () => flip("inspector-toggle", false), { type: "view.layout", right_open: false });
    await does("layout", () => select("width", "400"), { type: "view.layout", right_width: 400 });
    const first = (slot: string) => JSON.parse(readFileSync(`${ROOT}layouts/main.json`, "utf8")).root.column[1].row.find((one: { slot: string }) => one.slot === slot).size.default;
    await does("layout", () => press("layout-reset-go"), { type: "view.layout", left_open: true, right_open: true, left_width: first("sidebar"), right_width: first("inspector"), drawer_width: 420, drawer_pinned: false });
    expect(named("Kbd").map((one) => one.args[0])).toContain("ctrl-alt-shift-escape");
  });

  test("how fast the window draws is measured when the page is opened and when it is asked for, never by drawing", async () => {
    const stats = (max_ms: number, more: object = {}) => ({ count: 9, last_ms: 1, p50_ms: 1.25, p95_ms: 4, max_ms, slow_count: 0, ...more });
    /** The times on the page, those that hold up a frame marked. */
    const times = () => named("Text").filter(({ args }) => /^[\d.]+ ms$/.test(args[0])).map((one) => `${one.args[0]}${last(one, "ink") === "warning" ? "!" : ""}`);
    const said = (which: RegExp) => texts().filter((text) => which.test(text));
    await open("layout");
    expect(named("Text", "Telemetry available in the desktop window.")).toHaveLength(1);
    expect(ids()).not.toContain("perf-refresh");
    own.perf = { frames: stats(12), panels: [stats(16, { name: "rail" }), stats(40, { name: "settings" })], commands: [3, 9, 1, 7, 5, 8].map((ms) => stats(ms, { type: `c${ms}` })) };
    await open("layout");
    expect(times()).toEqual(["1.3 ms", "4.0 ms", "12.0 ms", "40.0 ms!", "16.0 ms", "9.0 ms", "8.0 ms", "7.0 ms", "5.0 ms", "3.0 ms"]);
    expect([said(/^(rail|settings)$/), said(/^c\d$/)]).toEqual([["settings", "rail"], ["c9", "c8", "c7", "c5", "c3"]]); // the slowest first
    own.measured = 0;
    draw();
    show({ ...having({ theme: "warm" }), navigation: { right_width: 400 } });
    await settle();
    expect(own.measured).toBe(0);
    own.perf = { frames: stats(99), panels: [], commands: [] };
    await press("perf-refresh");
    expect([own.measured, times(), changes()]).toEqual([1, ["1.3 ms", "4.0 ms", "99.0 ms!"], []]);
  });

  test("the agents' own files and folders", async () => {
    // where they are is the window's to say: PI_CODING_AGENT_DIR and CLAUDE_CONFIG_DIR may put them elsewhere
    for (const [id, action] of [["pi-settings", "edit_pi_settings"], ["pi-models", "edit_pi_models"], ["pi-agents", "edit_pi_agents_md"], ["claude-settings", "edit_claude_settings"], ["claude-md", "edit_claude_md"]]) {
      ran.length = 0;
      await does("sessions", () => press(`file-${id}-open`)); // no path is sent
      expect([ran, view.shell.is_open()]).toEqual([[action], false]);
    }
    await open("sessions");
    expect(old).toEqual([]); // the old core is asked for nothing
    // one that is where it is by default has nothing to reset
    expect(ids().filter((id) => /^folder-\w+-reset$/.test(id))).toEqual(["folder-memory-reset", "folder-chats-reset"]);
    expect(ids().filter((id) => /^folder-\w+-(reveal|change)$/.test(id))).toHaveLength(8);
    await does("sessions", () => press("folder-memory-reset"), { type: "folder.set", folder: "memory" });
    await does("sessions", async () => (await press("folder-jobs-change"), await fill({ path: "/j" })), { type: "folder.set", folder: "jobs", path: "/j" });
    // the folder before is still said to be there
    await open("sessions");
    await press("main-folder-change");
    for (const [chosen, now] of [[null, "/old"], ["/chosen", "/chosen"]]) {
      own.folder = chosen;
      await press("browse-path");
      expect(field("path").value()).toBe(now); // it is in the form, to be saved
    }
    await fill({ path: "notes" });
    expect([changes(), view.missing()]).toEqual([[], "Path: the whole one is needed, from its first /."]);
    await fill({ path: "/new", create: "yes" });
    expect(changes()).toEqual([{ type: "folder.set", folder: "main", path: "/new", create: true }]);
    show({ settings: { folders: [{ ...FOLDERS[0], path: "/new" }, ...FOLDERS.slice(1)] } });
    await settle();
    await press("main-folder-former-reveal");
    expect(changes().at(-1)).toEqual({ type: "file.reveal_outside", path: "/old" });
    // and it can be given up
    await does("sessions", async () => (await press("main-folder-change"), await fill({ path: "" })), { type: "folder.set", folder: "main" });
  });

  test("what puts things right, and what is opened in a tab", async () => {
    const all = (type: string, harness: string) => ({ type, which: { kind: "all", harness } });
    for (const [id, command] of [["rescan-go", { type: "project.rescan" }], ["shell-env-go", { type: "setup.refresh_shell_env" }], ["reload-pi-go", all("agent.reload", "pi")], ["restart-claude-go", all("agent.restart", "claude")], ["setup-open", { type: "setup.open", open: true }]] as const)
      await does("sessions", () => press(id), command);
    expect(view.shell.is_open()).toBe(false);
    await does("sessions", async () => (await press("open-page-go"), await fill({})), { type: "browser.open", url: "about:blank" });
    await does("sessions", async () => (await press("open-app-go"), await fill({ name: "board" })), { type: "app.open", app: { kind: "listed", name: "board" } });
  });

  test("notifications and updates", async () => {
    const { finished, waiting, errors, jobs } = SEEN.settings!.settings.find(({ name }) => name === "notifications")!.value;
    // what is said of a kind is all of it, and nothing is said of another
    await does("alerts", () => flip("bell-errors-on", false), set("notifications", { errors: { ...errors, bell: false } }));
    await does("alerts", () => select("os_jobs", "always"), set("notifications", { jobs: { ...jobs, system: "always" } }));
    await does("alerts", () => select("sound_waiting", "tink"), set("notifications", { waiting: { ...waiting, sound: "tink" } }));
    const every = (system: string, ofFinished = system) => set("notifications", { finished: { ...finished, system: ofFinished }, waiting: { ...waiting, system }, errors: { ...errors, system }, jobs: { ...jobs, system } });
    await does("alerts", () => press("os-all-off"), every("never"));
    await does("alerts", () => press("os-all-default"), every("background", "never")); // as the core has them at first
    const first = readFileSync(`${ROOT}../../crates/deckhand-protocol/src/settings.rs`, "utf8");
    expect([...first.matchAll(/^\s+(\w+): by\(NotifyWhen::(\w+),/gm)].map(([, kind, system]) => [kind, system.toLowerCase()])).toEqual([["finished", "never"], ["waiting", "background"], ["errors", "background"], ["jobs", "background"]]);
    // while one change is still in flight, the notification controls wait so a second change cannot revert the first
    await open("alerts");
    core.on("setting.set", () => LATER);
    last(named("Switch", "bell-errors-on")[0], "on_change")(false, cx);
    await settle();
    expect([
      last(named("Switch", "bell-errors-on")[0], "disabled"),
      last(named("Select", view.selects.os_errors)[0], "disabled"),
      last(named("Button", "os-all-off")[0], "disabled"),
    ]).toEqual([true, true, true]);
    last(named("Select", view.selects.os_errors)[0], "on_change")("always", cx);
    core.finish(core.running("setting.set"), {});
    await settle();
    expect([changes().length, last(named("Switch", "bell-errors-on")[0], "disabled")]).toEqual([1, false]);

    const update = async (update: object) => (show({ status: { update: { checks: true, later: false, signed: true, ...update } } }), await open("alerts/Updates"));
    const offers = () => ids().filter((id) => /^update-(skip|later|download|install)$/.test(id));
    const pills = () => named("StatusPill").map((one) => one.args[1]);
    await update({ state: "up_to_date" });
    expect([pills(), offers()]).toEqual([["Not checked"], []]);
    await does("alerts/Updates", () => press("update-check"), { type: "update.check" });
    await does("alerts/Updates", () => flip("update_checks-switch", false), { type: "update.set_check", on: false });
    await update({ state: "up_to_date", checked: 1_700_000_000_000 });
    expect([pills(), texts().includes(`Checked ${new Date(1_700_000_000_000).toLocaleString()}`)]).toEqual([["Up to date"], true]);
    await update({ state: "available", version: "2.1.0", later: true }); // put off, it is still here
    expect([pills(), offers()]).toEqual([["Update available", "Signed"], ["update-skip", "update-later", "update-download"]]);
    for (const what of ["skip", "later", "download"]) await does("alerts/Updates", () => press(`update-${what}`), { type: `update.${what}` });
    await update({ state: "failed", version: "2.1.0", problem: "The disk is full" });
    expect([texts().includes("The disk is full"), offers()]).toEqual([true, ["update-skip", "update-later", "update-download"]]);
    await update({ state: "ready", version: "2.1.0" });
    await does("alerts/Updates", () => press("update-install"), { type: "update.install" });
    for (const cannot of [{ signed: false }, { cannot: "It runs from a disk image" }]) {
      await update({ state: "ready", version: "2.1.0", ...cannot });
      expect(last(named("Button", "update-install")[0], "disabled")).toBe(true);
    }
  });

  test("what the core refuses is said, and the controls go back to what is set", async () => {
    await open("layout");
    core.on("view.layout", () => refuse("busy", "Not now"));
    await select("width", "400");
    expect([toasts, view.selects.width.value()]).toEqual([[["Not now", "danger"]], "320"]);
    // what the core asks the user itself is no refusal
    core.asksFirst("view.layout", "Sure?");
    await select("width", "400");
    expect(view.selects.width.value()).toBe("400"); // (until they answer)
    core.userAnswersAll(false);
    await settle();
    expect([toasts.length, view.selects.width.value()]).toEqual([1, "320"]);
  });

  test("the controls follow the core", async () => {
    await open("atlas");
    show({ settings: { memory_days: 0 }, atlas: { name: "Ada" }, jobs: { limits: { day_usd: 12 } } });
    await settle();
    expect([view.edits.agent_name.value(), view.selects.retention.value(), view.edits.day.value()]).toEqual(["Ada", "0", "12"]);
    await open("appearance");
    show(having({ theme: "ghostty" }));
    await settle();
    expect(chosen()).toEqual(["Ghostty theme"]);
  });

  test("a late answer to a form leaves what was typed since", async () => {
    await open("sessions");
    core.on("folder.set", () => LATER);
    await press("folder-jobs-change");
    await fill({ path: "/first" });
    field("path").set_value("/second");
    core.finish(core.running("folder.set"), refuse("no_access", "Not that one"));
    await settle();
    expect([view.dialog.is_open(), field("path").value(), view.problem, toasts]).toEqual([true, "/second", "", [["Not that one", "danger"]]]);
  });

  test("what only looks leaves Undo as it is", async () => {
    core.on("agent.configure", () => (show({ atlas: { last_change: "chg_7" } }), { change: "chg_7" }));
    await open("sessions");
    view.do(cx, { type: "agent.configure", harness: "claude", set: { kind: "skip_permissions", on: true }, place: { default: true } });
    await settle();
    for (const id of ["rescan-go", "main-folder-reveal"]) {
      await press(id);
      expect([id, named("Button", "undo").length]).toEqual([id, 1]);
    }
  });
});

describe("the pages of these", () => {
  const MOVED = ["appearance", "layout", "sessions", "editor", "alerts"];
  const SCENES: string[] = MOVED.flatMap((page) => (TABS[page] ? TABS[page].map((tab: string) => `${page}/${tab}`) : [page]));
  const marked = () => named("Row").filter((one) => last(one, "label") === "The setting you looked for");

  test("before anything is read they say so: nothing is shown as chosen, off or empty", async () => {
    await start(NOTHING);
    for (const [scene, unread] of [["appearance", 4], ["layout", 1], ["editor", 3], ["sessions", 5], ["alerts/Updates", 0]] as const) {
      await open(scene);
      expect([scene, named("SegmentedControl"), texts().filter((text) => text === "Not read yet").length]).toEqual([scene, [], unread]);
      expect(named("Switch").filter((one) => !last(one, "disabled"))).toEqual([]);
      if (scene === "layout") expect(named("Select")).toEqual([]);
    }
    expect([named("StatusPill")[0].args[1], last(named("Button", "update-check")[0], "disabled")]).toEqual(["Not read yet", true]);
    await open("appearance");
    expect([chosen(), last(named("Button", "term-text-more")[0], "disabled")]).toEqual([[], true]);
    await open("alerts/Notifications");
    expect([named("Select").length, last(named("Button", "os-all-off")[0], "disabled")]).toEqual([0, true]);
    await open("sessions"); // an empty form of what isn't known would take the folder away
    expect(ids().filter((id) => /-change$/.test(id)).map((id) => last(named("Button", id)[0], "disabled"))).toEqual([true, true, true, true, true]);
    // read, and there is none
    await start();
    await open("sessions");
    expect([texts().filter((text) => text === "Choose a main folder first").length, texts().includes("Not set. Jobs, memory, Atlas and chats live in it.")]).toEqual([4, true]);
  });

  test("each switch is on one of them, once, and all that is found is there to be marked, whatever the core has", async () => {
    const seen: string[] = [];
    for (const scene of SCENES) (await open(scene), seen.push(...ids()));
    for (const id of Object.keys(SWITCHES).filter((id) => MOVED.includes(placeFor(id)?.page))) expect([id, seen.filter((one) => one === `${id}-switch`).length]).toEqual([id, 1]);
    for (const [name, views] of [["all", undefined], ["nothing yet", NOTHING]] as const) {
      if (views) await start(views);
      await open();
      for (const one of index().filter(({ id, place }: { id: string; place: string }) => id && MOVED.includes(place.split(".")[0]))) {
        view.go(cx, one);
        expect([name, one.id, marked().length]).toEqual([name, one.id, 1]);
      }
    }
  });

  test("ids are said once, and a state is drawn in one place", async () => {
    for (const scene of SCENES) {
      await open(scene);
      const [said, states] = [ids(), draw().flatMap((one) => [one.args, ...one.calls.map((call) => call.args)].flat()).filter((given) => STATES.includes(given?.kind))];
      expect([scene, said.filter((id, i) => said.indexOf(id) !== i), states.filter((one, i) => states.indexOf(one) !== i).length]).toEqual([scene, [], 0]);
    }
  });

  test("whatever is pressed is a command that the core takes", async () => {
    own.answers.set_editor = { end: "ok", reply: {} };
    const types = new Set<string>();
    const given: Record<string, (one: Drawn) => unknown[]> = { on_click: () => [{}, cx], on_change: (one) => [one.component === "Select" ? one.args[0].options.at(-1).value : true, cx], on_select: () => [1, cx] };
    const handlers = () => {
      const drawn = draw(), rail = new Set(drawn.find(({ component }) => component === "ListDetailShell")!.calls.filter(({ name }) => name === "row").flatMap(({ args }) => all(args[0])));
      return drawn.filter((one) => !rail.has(one) && !last(one, "disabled")).flatMap((one) => one.calls.filter(({ name }) => given[name]).map(({ name, args }) => () => args[0](...given[name](one))));
    };
    for (const scene of SCENES) {
      await begin({ status: { ...SEEN.status, update: { state: "available", version: "2.1.0", checks: true, later: false, signed: true } } });
      await open(scene);
      for (let i = 0, all = handlers().length; i < all; i++) {
        await open(scene);
        expect(typeof handlers()[i]()?.then).toBe("undefined"); // the runtime takes no promise from a callback
        await settle(); // (fails for a command that the protocol doesn't have)
        if (view.form) await fill(Object.fromEntries(view.form.fields.filter(({ state, optional }: any) => !optional && !state.value()).map(({ key }: { key: string }) => [key, "/x"])));
        for (const { type } of [...changes(), ...old]) types.add(type);
        await escape();
      }
    }
    expect([...types].sort()).toEqual(["agent.reload", "agent.restart", "app.open", "browser.open", "choose_ui", "file.reveal_outside", "folder.set", "project.rescan", "set_editor", "setting.set", "setup.open", "setup.refresh_shell_env", "update.check", "update.download", "update.later", "update.set_check", "update.skip", "view.layout", "workspace.open"]);
  });
});
