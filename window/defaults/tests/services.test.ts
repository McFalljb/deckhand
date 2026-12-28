// The Services page, on v2's core. (What draws it: pages_core.ts.)
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { last, ROOT } from "./load";
import { agree, click, connected, control, copied, core, draw, ids, isOff, LATER, named, noIcons, press, pressAll, redrawn, refuse, rows, said, sent, services, Services, setUi, settle, show, start, store, submit, tick, timers, toasts, twice, view } from "./pages_core";

const { append, GAP, offers, pageOf, TEMPLATE } = services;
const [BOX, MINI] = ["00000000000000a2", "00000000000000a3"];
const HASH = "ab".repeat(32), NEXT = "cd".repeat(32);
const service = (id: string, name: string, more: object = {}) => ({
  [id]: { service: id, name, status: "stopped", health: "none", restarts: 0, stopped_by_user: false, changed: false, start: "deckhand", restart: "on-failure", hash: HASH, placement: "host", ...more },
});
const WEB = service("u/web", "Web", { status: "running", health: "ok", ports: [5173], open: "http://127.0.0.1:5173/" });
const DB = service("u/db", "Database", { status: "failed", ports: [5432], note: "It exited 5 times", start: "manual", exit: { code: 3 } });
const FAR = `u/far@${BOX}`;
const THERE = service(FAR, "Far", { status: "running", ports: [8080], open: "http://127.0.0.1:8080/docs?a=1#b" });
const machine = (id: string, name: string, state = "online") => ({ machine: id, name, state, os: "linux", arch: "x86_64" });
const SETTINGS = {
  settings: [{ name: "keep_sessions", value: true }], policy: { level: "balanced", names: {}, within: [], unread: [] }, accounts: [], choices: [], folders: [], extensions: [], usage_sources: [], web: { on: false, listening: false, browsers: [], listen: { address: "127.0.0.1:7433" } },
  reachable: false, machines_on: true, memory_on: true, memory_days: 90, memory_links: [], plugins_on: true, plugins_paused: false, plugins_hide_rows: false, remote_panels: [], setup_done: true,
};
const CAN = ["browser.open", "machine.open_page", "plugin.set_enabled", "service.delete", "service.list", "service.logs", "service.restart", "service.save", "service.start", "service.stop", "setting.set", "view.focus", "view.left_tab"];
const SEEN = {
  desk: { atlas_open: false, left_tab: "services" },
  navigation: { left_open: true, right_open: true, left_width: 280, right_width: 320, drawer_width: 400, drawer_pinned: false, sidebar: "projects", folded: [], sort: {} },
  services: { ...WEB, ...DB },
  workspaces: { here: machine("00000000000000a1", "Studio", "here"), machines: [machine(BOX, "box"), machine(MINI, "mini", "offline")], order: [], recent: [], docks: [], recipes: [] },
  settings: SETTINGS,
  actions: { can: CAN },
};
const at = (n: number, run = "log1") => ({ run, offset: n });
/** A log that has these pieces, one for each time it is asked. */
const log = (...pieces: any[]) => () => {
  const { text = "", ...more } = pieces.shift() ?? {};
  return { text, from: at(0), next: at(9), gap: false, bytes: 9, ...more };
};
const open = (views: object = {}, ui: object = {}, before = () => {}) => start(Services, { ...SEEN, ...views }, ui, () => {
  for (const type of ["service.start", "service.stop", "service.restart"] as const) core.on(type, ({ service }) => ({ service, status: "stopping" }));
  for (const type of ["browser.open", "machine.open_page"] as const) core.on(type, () => ({ tab: "tab_9", session: "ses_1" }));
  before();
});
const isClosed = () => last(draw()[0], "hidden") !== undefined || draw()[0].calls.some(({ name }) => name === "hidden");
const left = () => show({ desk: { ...SEEN.desk, left_tab: "sessions" } });
const back = () => show({ desk: SEEN.desk });
const of = (type: string) => sent.filter((one) => one.type === type);
/** The form is left without a word. */
const cancel = async () => (view.editor.dismiss(), await show({}));
/** Its text as the core has it. */
const text = (approved: string, file?: string, row: object = WEB) => ({ services: Object.values(row), text: { approved, ...(file !== undefined && { file }) } }) as any;

describe("Services", () => {
  test("its file is over the work area, and keeps the kit's rules with no exception", () => {
    const source = readFileSync(`${ROOT}panels/services/main.js`, "utf8");
    expect(JSON.parse(readFileSync(`${ROOT}panels/services/panel.json`, "utf8"))).toEqual({ slot: "work", order: 47 });
    expect([lint(source, "main.js"), source.includes("kit-lint-allow")]).toEqual([[], false]);
  });

  test("is a page of its own: opened by the core, closed by its button, and nothing of Atlas's on it", async () => {
    for (const [views, undone] of [
      [{}, { type: "view.left_tab", tab: "sessions", keep_layout: true }],
      [{ desk: { ...SEEN.desk, left_tab: "sessions" }, navigation: { ...SEEN.navigation, focus: "services" } }, { type: "view.focus", widget: "" }],
    ]) {
      await open(views as object);
      expect([isClosed(), named("WorkspacePage")[0].args[1], named("Area"), control("atlas-tabs")]).toEqual([false, ["Services"], [], undefined]);
      expect(await press("services-close")).toEqual([undone]);
      expect(isClosed()).toBe(true);
    }
    // while it is closed nothing the core says draws it, and it asks for nothing
    await open({ desk: { ...SEEN.desk, left_tab: "sessions" }, services: undefined });
    await show({ services: WEB });
    expect([redrawn, sent, timers]).toEqual([0, [], []]);
  });

  test("Mods or a page of Atlas that was just asked for is not under it", async () => {
    await open();
    for (const flag of ["plugins_open", "jobs_open", "atlas_open"]) {
      setUi({ [flag]: true });
      expect([flag, isClosed()]).toEqual([flag, true]);
      setUi({ [flag]: false });
    }
    expect([isClosed(), sent]).toEqual([false, []]);
  });

  test("not read yet, couldn't be read, none and not connected are four things", async () => {
    await open({ services: undefined }, {}, () => core.on("service.list", () => LATER));
    expect([said().includes("Not read yet"), sent]).toEqual([true, [{ type: "service.list" }]]);
    core.finish(core.running("service.list"), refuse("not_now", "It is starting."));
    await show({});
    expect(said()).toEqual(expect.arrayContaining(["Services couldn't be read", "It is starting."]));
    core.on("service.list", () => ({ services: [] }));
    expect(await press("services-retry")).toEqual([{ type: "service.list" }]);
    expect(said()).toContain("Not read yet"); // the view says what there is, and it isn't here
    await show({ services: {} });
    expect([said().includes("No services"), ids()]).toEqual([true, ["services-close", "services-first"]]);

    await open({ services: undefined }, { core: { state: "offline" } }, () => core.on("service.list", () => ({ services: [] })));
    expect([said().includes("Not connected: this is how it was."), sent]).toEqual([true, []]);
    await connected(true);
    expect(sent).toEqual([{ type: "service.list" }]); // what was to be read is asked for then
  });

  test("what can be done in each status, and why not", () => {
    const v = { offline: false, workspaces: SEEN.workspaces, actions: { can: CAN } };
    const row = (status: string, more = {}) => ({ ...Object.values(WEB)[0], status, ...more });
    const able = (status: string, more = {}, state = {}) => Object.entries(offers(row(status, more), { ...v, ...state })).filter(([name, on]) => on && !["logs", "edit", "remove"].includes(name)).map(([name]) => name).join();
    expect(["stopped", "failed", "backoff", "waiting", "starting", "running", "unhealthy", "stopping", "away", "waiting_for_review"].map((one) => able(one))).toEqual(["start", "start", "start,stop", "stop", "stop,restart", "stop,restart,page", "stop,restart", "", "", "why"]);
    expect([able("stopped", { changed: true }), able("running", {}, { offline: true }), able("running", {}, { actions: { can: ["browser.open"] } }), able("running", { service: `u/web@${MINI}` })]).toEqual(["start,why", "", "page", ""]);
    const rest = (more: object, can = CAN) => (({ logs, edit, remove }) => [logs, edit, remove])(offers(row("running", more), { ...v, actions: { can } }));
    expect([rest({}), rest({ service: FAR }), rest({ plugin: "tidy" }), rest({}, ["service.list"])]).toEqual([[true, true, true], [true, true, false], [true, false, false], [false, false, false]]);
  });

  test("start, stop, restart, open: the ones to look at come first", async () => {
    await open();
    expect(rows()).toEqual(["Database", "Web"]);
    expect(said()).toEqual(expect.arrayContaining([":5432", "It exited 5 times", "Code 3"]));
    expect(await press("service-start")).toEqual([{ type: "service.start", service: "u/db" }]);
    await show({ services: { "u/db": { ...Object.values(DB)[0], status: "running" }, "u/web": { ...Object.values(WEB)[0], status: "failed" } } });
    expect(rows()).toEqual(["Database", "Web"]); // nothing moves under the pointer
    await show({ services: SEEN.services });
    await click("Web");
    expect([...(await press("service-restart")), ...(await press("service-stop"))]).toEqual([{ type: "service.restart", service: "u/web" }, { type: "service.stop", service: "u/web" }]);
    expect(await press("service-open")).toEqual([{ type: "view.left_tab", tab: "sessions", keep_layout: true }, { type: "browser.open", url: "http://127.0.0.1:5173/" }]);
  });

  test("a port of another machine is never an address of here", async () => {
    await open({ services: THERE });
    expect(said()).toContain("box");
    expect((await press("service-open")).at(-1)).toEqual({ type: "machine.open_page", machine: BOX, port: 8080, path: "/docs?a=1#b" });
    const page = (url?: string) => pageOf({ service: FAR, open: url });
    expect([page("http://localhost"), page("http://[::1]:90/a")]).toEqual([{ type: "machine.open_page", machine: BOX, port: 80 }, { type: "machine.open_page", machine: BOX, port: 90, path: "/a" }]);
    expect([undefined, "https://127.0.0.1:1/", "http://127.0.0.1.evil.com/", "http://10.0.0.1:80/", "file:///etc/passwd"].map(page)).toEqual([null, null, null, null, null]);
    // one that isn't reached: nothing can be done there, and its log is not read on
    await show({ workspaces: { ...SEEN.workspaces, machines: [machine(BOX, "box", "offline")] } });
    await back();
    expect([said().includes("Offline"), ids().filter((id) => id.startsWith("service-") && !isOff(id))]).toEqual([true, []]);
  });

  test("one command at a time for each, and what is refused goes by its code", async () => {
    await open();
    core.on("service.start", () => LATER);
    await press("service-start");
    expect(isOff("service-start")).toBe(true);
    view.act("u/db", { type: "service.stop", service: "u/db" }); // a press from before that was drawn
    await settle();
    expect(sent).toEqual([{ type: "service.start", service: "u/db" }]);
    await click("Web");
    expect(isOff("service-restart")).toBe(false); // another one's
    core.finish(core.running("service.start"), refuse("busy", "It is stopping."));
    await click("Database");
    expect([isOff("service-start"), toasts, control("service-allow")]).toEqual([false, ["It is stopping."], undefined]);
    core.on("service.start", () => refuse("declined"));
    await press("service-start");
    expect(toasts.length).toBe(1); // the user said no: that is no news to them
  });

  test("a refusal that a switch would lift offers that switch, and only the user's press sends it", async () => {
    await open({ services: service("p/tidy/watch", "Watcher", { plugin: "tidy" }) });
    const off = refuse("switched_off", "Mods are off.");
    const lift = (command: string) => Object.assign(off.refusal, { lift: { setting: { kind: "switch", command }, also: [] } });
    core.on("service.start", () => (lift("plugin.set_enabled"), off));
    expect(await press("service-start")).toEqual([{ type: "service.start", service: "p/tidy/watch" }]);
    expect([last(control("service-allow"), "label"), said().includes("Mods are off."), toasts]).toEqual(["Turn on mods", true, []]);
    expect(await press("service-allow")).toEqual([{ type: "plugin.set_enabled", on: true }]);
    expect(control("service-allow")).toBeUndefined();
    core.on("service.start", () => (lift("memory.set_enabled"), off)); // none that has a button here
    await press("service-start");
    expect([control("service-allow"), toasts]).toEqual([undefined, ["Mods are off."]]);
    expect([control("service-edit"), control("service-delete")]).toEqual([undefined, undefined]); // its text is the mod's
    // the page was left and opened again before the answer: that is said, and is no offer of this visit
    core.on("service.start", () => LATER);
    await press("service-start");
    await show({ desk: { atlas_open: false, left_tab: "sessions" } });
    await show({ desk: { atlas_open: false, left_tab: "services" } });
    core.finish(core.running("service.start"), (lift("plugin.set_enabled"), off));
    await settle();
    expect([control("service-allow"), toasts.length]).toEqual([undefined, 2]);
  });

  test("a log is followed while it is shown, and no longer", async () => {
    await open();
    core.on("service.logs", log({ text: "one\n", next: at(4) }, { text: "two\n", from: at(4), next: at(8) }, { next: at(8) }));
    await press("service-logs");
    await tick();
    await tick();
    expect(of("service.logs")).toEqual([{ type: "service.logs", service: "u/db" }, { type: "service.logs", service: "u/db", after: at(4) }, { type: "service.logs", service: "u/db", after: at(8) }]);
    await press("service-copy");
    expect([said().includes("one\ntwo"), copied]).toEqual([true, ["one\ntwo\n"]]);
    await left();
    await tick();
    expect([of("service.logs").length, timers]).toEqual([3, []]);
    await back();
    core.on("service.logs", () => refuse("not_permitted", "Logs are on your Mac"));
    await press("service-logs");
    expect(of("service.logs").at(-1)).toEqual({ type: "service.logs", service: "u/db" }); // another visit begins anew
    expect([said().includes("Logs are on your Mac"), timers]).toEqual([true, []]);
    core.on("service.logs", log({ text: "recovered\n", next: at(10) }));
    await press("service-retry");
    expect(said()).toContain("recovered");
  });

  test("a cursor is of one service and visit: what comes late for another is dropped", async () => {
    await open();
    core.on("service.logs", () => LATER);
    await press("service-logs");
    const first = core.running("service.logs");
    await click("Web");
    await press("service-logs");
    const second = core.runningAll("service.logs").find((id) => id !== first)!;
    core.finish(first, log({ text: "the database's\n", next: at(99) })());
    await show({});
    expect([said().includes("the database's"), said().includes("Loading service log…")]).toEqual([false, true]);
    await press("service-logs"); // hidden, and shown again: it is another reading of the same log
    await press("service-logs");
    core.finish(second, log({ text: "of before\n", next: at(50) })());
    await show({});
    expect(said()).not.toContain("of before");
    core.finish(core.running("service.logs"), log({ text: "the web's\n", next: at(7) })());
    await show({});
    expect(said()).toContain("the web's");
    core.on("service.logs", log());
    await tick();
    expect(of("service.logs").at(-1)).toEqual({ type: "service.logs", service: "u/web", after: at(7) });
    // the search takes it off the screen, or it is deleted: it isn't read on
    view.search.set_value("data");
    await show({});
    await tick();
    expect([rows(), of("service.logs").length, timers]).toEqual([["Database"], 4, []]);
  });

  test("what is gone of a log is said, and marked where it was", async () => {
    await open();
    core.on("service.logs", log({ text: "old\n", next: at(4) }, { text: "new\n", from: at(0, "log2"), next: at(4, "log2"), gap: true, after: at(4, "log2") }, { text: "more\n", from: at(4, "log2"), next: at(9, "log2") }));
    await press("service-logs");
    expect(said().some((one) => one.startsWith("Some of the log is gone"))).toBe(false);
    await tick(); // there is more now, so that is read at once
    expect(of("service.logs").map((one) => one.after)).toEqual([undefined, at(4), at(4, "log2")]);
    expect(said()).toEqual(expect.arrayContaining([`old\n${GAP}new\nmore`, expect.stringContaining("Some of the log is gone")]));
    const all: any = { text: null, part: false, gap: false };
    append(all, { text: Array.from({ length: 500 }, (_, i) => `${i}\n`).join(""), from: at(0), next: at(5), gap: false });
    expect([all.text.split("\n").length, all.text.startsWith("100\n"), all.part]).toEqual([401, true, true]);
  });

  test("while the link is gone nothing is sent, and the log goes on from where it was", async () => {
    await open();
    core.on("service.logs", log({ text: "one\n", next: at(4) }));
    await press("service-logs");
    await connected(false);
    await tick();
    expect(of("service.logs").length).toBe(1);
    expect([said().includes("one"), ids().filter((id) => !isOff(id))]).toEqual([true, ["services-close", "service-logs", "service-copy"]]);
    await connected(true);
    await tick();
    expect(of("service.logs").at(-1)).toEqual({ type: "service.logs", service: "u/db", after: at(4) });
  });

  test("its text: a new one, a changed one, a refusal that keeps the draft", async () => {
    await open();
    core.on("service.save", () => refuse("bad_message", "argv is missing"));
    await press("services-new");
    expect([view.editor.is_open(), view.editor.dirty, view.text.value()]).toEqual([true, false, TEMPLATE]);
    view.text.set_value('name = "New"');
    expect(view.editor.dirty).toBe(true);
    await left(); // it is over the page, which stays until it is done
    expect([view.editor.is_open(), isClosed()]).toEqual([true, false]);
    core.on("service.save", () => refuse("conflict", "argv is missing"));
    expect(await submit()).toEqual([{ type: "service.save", toml: 'name = "New"' }]);
    expect([view.editor.is_open(), view.text.value(), said().includes("argv is missing")]).toEqual([true, 'name = "New"', true]);
    core.on("service.save", () => ({ service: "u/new", hash: NEXT, note: "It starts at your next login." }));
    await submit();
    expect([view.editor.is_open(), isClosed(), toasts]).toEqual([false, true, ["Saved. It starts at your next login."]]);
    await back();
    core.on("service.save", ({ service = "" }) => ({ service, hash: NEXT }));
    await click("Web");
    for (const [reply, shown, hash] of [[text("mine", "changed"), "changed", undefined], [text("mine"), "mine", HASH]] as const) {
      core.on("service.list", () => reply);
      expect(await press("service-edit")).toEqual([{ type: "service.list", service: "u/web" }]);
      expect([view.text.value(), said().some((one) => one.startsWith("The file changed outside"))]).toEqual([shown, hash === undefined]);
      expect(await submit()).toEqual([{ type: "service.save", toml: shown, service: "u/web", ...(hash && { hash }) }]); // (of the text it was made from)
    }
  });

  test("a draft outlives the link, and an answer that never came is said", async () => {
    await open();
    await press("services-new");
    view.text.set_value("mine");
    await connected(false);
    expect([last(named("FormModal")[0], "submit_disabled"), said().includes("Not connected: your text stays here.")]).toEqual([true, true]);
    await connected(true);
    core.on("service.save", () => LATER);
    await submit();
    expect(last(named("FormModal")[0], "submitting")).toBe(true);
    core.finish(core.running("service.save"), refuse("timeout", "It took too long."));
    await show({});
    expect([view.text.value(), said().includes("It took too long."), last(named("FormModal")[0], "submitting")]).toEqual(["mine", true, false]);
  });

  test("a text or a save that is answered late is not for the draft that is open by then", async () => {
    await open();
    core.on("service.list", () => LATER);
    core.on("service.save", () => LATER);
    const answer = async (command: "service.list" | "service.save", said: any) => (core.finish(core.running(command), said), await show({}));
    const kept = () => [view.editor.is_open(), view.editor.dirty, view.text.value(), view.edited?.id, view.sending];
    const begin = async (text: string) => (await press("services-new"), view.text.set_value(text));
    await click("Web");
    await press("service-edit");
    await begin("mine");
    await answer("service.list", text("theirs"));
    expect(kept()).toEqual([true, true, "mine", "", false]);
    await cancel();

    for (const reply of [{ service: "u/web", hash: NEXT }, refuse("conflict", "argv is missing")]) {
      await press("service-edit");
      await answer("service.list", text("theirs"));
      await submit();
      await cancel();
      await begin("mine too");
      await answer("service.save", reply);
      expect([kept(), said().includes("argv is missing")]).toEqual([[true, true, "mine too", "", false], false]);
      await cancel();
    }

    // typed on: the rest is an edit of the one that was made
    await begin("one");
    await submit();
    view.text.set_value("two");
    await answer("service.save", { service: "u/one", hash: NEXT });
    expect(kept()).toEqual([true, true, "two", "u/one", false]);
    expect(await submit()).toEqual([{ type: "service.save", service: "u/one", toml: "two", hash: NEXT }]);
    await answer("service.save", { service: "u/one", hash: NEXT });
    expect(view.editor.is_open()).toBe(false);

    // the page is asked away while its form is sent: the answer is still for that form
    await begin("on its way");
    await submit();
    await left();
    await answer("service.save", refuse("conflict", "argv is missing"));
    expect([kept(), said().includes("argv is missing"), isClosed()]).toEqual([[true, true, "on its way", "", false], true, false]);
    await cancel();
    expect(isClosed()).toBe(true);

    // a text that comes once the page is gone does not open over what is there
    await back();
    await press("service-edit");
    await left();
    await answer("service.list", text("theirs"));
    expect(view.editor.is_open()).toBe(false);
  });

  test("a deletion is asked about first", async () => {
    await open();
    expect(await press("service-delete")).toEqual([]);
    expect(named("ConfirmModal")[0].args[1]).toBe("Delete Database?");
    await agree();
    expect(sent).toEqual([{ type: "service.delete", service: "u/db" }]);
  });

  test("none, and none that outlives Deckhand", async () => {
    const settings = { ...SETTINGS, settings: [{ name: "keep_sessions", value: false }] };
    await open({ services: {}, settings });
    expect(said()).toEqual(expect.arrayContaining(["No services", expect.stringContaining("services end with Deckhand")]));
    expect(await press("services-keep")).toEqual([{ type: "setting.set", setting: { name: "keep_sessions", value: true } }]);
    await show({ settings: { ...SETTINGS, settings: [] } });
    expect(control("services-keep")).toBeUndefined(); // it isn't known, so nothing is said of it
  });

  test("the core's own word for which one is shown is followed", async () => {
    await open({ navigation: { ...SEEN.navigation, page: "services", service: "u/web" } });
    expect(ids()).toContain("service-restart");
    await show({ navigation: { ...SEEN.navigation, page: "services", service: "u/db" } });
    expect(ids()).toContain("service-start");
  });

  test("a remote log pauses when its machine goes offline and resumes when it returns, and follows rotated after cursor", async () => {
    await open({ services: THERE });
    core.on(
      "service.logs",
      log(
        { text: "one\n", next: at(4), after: at(0, "log2") },
        { text: "two\n", from: at(0, "log2"), next: at(4, "log2") },
        { text: "three\n", from: at(4, "log2"), next: at(10, "log2") },
      ),
    );
    await press("service-logs");
    expect(of("service.logs")).toEqual([
      { type: "service.logs", service: FAR },
      { type: "service.logs", service: FAR, after: at(0, "log2") },
    ]);
    await show({ workspaces: { ...SEEN.workspaces, machines: [machine(BOX, "box", "offline")] } });
    await tick();
    expect(of("service.logs")).toHaveLength(2);
    await show({ workspaces: SEEN.workspaces });
    await tick();
    expect([of("service.logs").at(-1), said().includes("one\ntwo\nthree")]).toEqual([{ type: "service.logs", service: FAR, after: at(4, "log2") }, true]);
    expect(pageOf({ service: FAR, open: "http://127.0.0.1:0/" })).toBeNull();
    expect(pageOf({ service: FAR, open: "http://127.0.0.1:70000/" })).toBeNull();
  });

  test("the edit modal disables Save when its remote goes offline or service.save is disallowed", async () => {
    await open({ services: THERE });
    core.on("service.list", () => text("mine", undefined, THERE));
    await press("service-edit");
    await show({ workspaces: { ...SEEN.workspaces, machines: [machine(BOX, "box", "offline")] } });
    expect([last(named("FormModal")[0], "submit_disabled"), said().includes("Not connected: your text stays here.")]).toEqual([true, true]);
    await show({ workspaces: SEEN.workspaces, actions: { can: ["service.list"] } });
    expect(last(named("FormModal")[0], "submit_disabled")).toBe(true);
  });

  test("whatever is pressed is a command the protocol has, and no two controls or states are one", async () => {
    const { types, buttons } = await pressAll(async () => {
      await open({ services: { ...WEB, ...DB, ...THERE } });
      core.on("service.logs", log());
      core.on("service.list", () => text("mine"));
      expect([twice(), noIcons()]).toEqual([[], []]);
    });
    expect([buttons.length > 5, [...types]]).toEqual([true, ["view.left_tab", "service.start", "service.logs", "service.list"]]);
    expect(store.getState().views.confirmations).toBeUndefined();
  });
});
