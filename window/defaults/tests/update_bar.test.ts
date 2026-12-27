// The update bar, and the status bar beside it. (What draws them: inspector.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import type { StatusView } from "../lib/protocol.gen.js";
import { all, last, ROOT } from "./load";
import { badIcons, begin, change, control, draw, element, ids, named, open, panel, press, ran, read, REPO, rig, said, sends, StatusBar, told, UpdateBar } from "./inspector";
beforeEach(begin);

describe("the update bar", () => {
  const status = (update: object, more = {}): any => ({ views: { status: { version: "1.0", holder: "connected", offers: [], update: { state: "up_to_date", checks: true, later: false, signed: true, ...update }, ...more } satisfies StatusView } });
  const update = (update: object) => open(UpdateBar, { ui: { core: { state: "connected" } }, ...status(update) });
  beforeEach(() => (rig.answer = { end: "ok", reply: {} }));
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
    for (const state of ["up_to_date", "checking"]) {
      update({ state });
      empty();
    }
  });

  test("says that the link is lost, and only that", async () => {
    const titles = { reconnecting: "Reconnecting to Deckhand's core…", offline: "Not connected to Deckhand's core", disconnected: "Not connected to Deckhand's core", viewed_elsewhere: "Viewed elsewhere" };
    for (const [state, title] of Object.entries(titles)) {
      open(UpdateBar, { ui: { core: { state, detail: "why" } }, views: { ...status({ state: "ready" }, { holder: "lost" }).views, atlas: { notes_problem: "x" } } });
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
    open(UpdateBar, status({}, { holder: "lost" }));
    expect(said()).toContain("Session holder disconnected");
    expect(await sends("holder.recover")).toEqual({ type: "holder.recover" });
    // (what becomes of one from another build is asked by Deckhand's own prompt)
    open(UpdateBar, status({}, { holder: "from_another_build" }));
    empty();
  });

  test("an update is offered, downloaded, and installed", async () => {
    update({ state: "available", version: "1.2" });
    expect(said()).toContain("Deckhand 1.2 is available");
    for (const type of ["update.download", "update.later", "update.skip"]) expect(await sends(type)).toEqual({ type });
    expect(last(control("update.later"), "label")).toBe("Later"); // it is offered again
    change(status({ state: "downloading", version: "1.2", later: true }));
    expect(said()).toContain("Downloading Deckhand 1.2…");
    expect(ids()).toEqual([]);
    change(status({ state: "ready", version: "1.2", effects: "2 agents stop" }));
    expect(said()).toEqual(expect.arrayContaining(["Deckhand 1.2 is ready", "2 agents stop", "Restart to Update"]));
    expect(await sends("update.install")).toEqual({ type: "update.install" });
    for (const [why, words] of [[{ cannot: "Move it to Applications" }, "Move it to Applications"], [{ signed: false }, "It isn't signed by Deckhand"]] as const) {
      change(status({ state: "ready", ...why }));
      expect(said()).toContain(words);
      expect(last(control("update.install"), "disabled")).toBe(true);
    }
    change(status({ state: "failed", problem: "No space" }));
    expect(said()).toEqual(expect.arrayContaining(["The update failed", "No space", "Retry"]));
    change(status({ state: "ready", later: true }));
    empty();
  });

  test("why it wasn't done is said, but not to who said no", async () => {
    update({ state: "ready" });
    const refused = (code: string) => ({ end: "refused", refusal: { code, message: "Busy" } });
    for (const [ended, words] of [[refused("busy"), "Busy"], [refused("declined"), undefined], [{ end: "unknown" }, "It may have been done or not: look before you do it again."], [{ end: "not_run", why: "offline" }, "Deckhand could not do that. Try it again."], [{ end: "done" }, undefined]] as const) {
      rig.answer = ended;
      expect((await press("update.install")).slice(1).map(({ what, args }) => [what, args[0]])).toEqual(words ? [["toast", words]] : []);
    }
  });

  test("a warning leads to its page, and is gone once dismissed, until it says something else", async () => {
    open(UpdateBar, { views: { settings: { choices_problem: "bad JSON" }, atlas: { notes_problem: "Notes are not saved" } } });
    expect(await ran("open-harnesses")).toEqual(["settings"]);
    expect(await ran("open-notes")).toEqual(["atlas_tab_chat"]);
    await press("dismiss-notes");
    expect(said()).not.toContain("Notes are not saved");
    await press("dismiss-harnesses");
    empty();
    change({ views: { atlas: { notes_problem: "The folder is gone" } } });
    expect(said()).toContain("The folder is gone");
  });

  test("other settings, and the same update again, do not draw it again", () => {
    const now = status({ state: "available" });
    open(UpdateBar, now);
    expect(change({ views: { status: { ...now.views.status, offers: [{ harness: "pi", offer: "restart", later: false }] }, settings: { setup_done: true }, usage: {} } })).toBe(false);
  });
});

// (last: it is of all that was drawn above)
test("every icon drawn is one the window has", () => expect([...badIcons]).toEqual([]));

describe("the status bar", () => {
  const pills = () => named("StatusPill").map(({ args }) => args);
  const empty = () => expect(draw().map((one) => [one.component, one.calls])).toEqual([["Stack", []]]);

  test("is one element with no size while all is well", () => {
    open(StatusBar, { ui: { core: { state: "connected", detail: "1.2.3" } }, views: { status: { holder: "connected" }, jobs: { unread: 4 } } });
    empty();
    expect(change({ views: { jobs: { unread: 5 }, notifications: { unread: 1 } } })).toBe(false);
  });

  test("says what is wrong with the link, and why, until it is well again", () => {
    for (const [state, tone, word] of [["connecting", "accent", "Connecting"], ["reconnecting", "warning", "Reconnecting"], ["offline", "danger", "Disconnected"], ["viewed_elsewhere", "info", "Viewed elsewhere"], ["new_one", "neutral", "New_one"]]) {
      open(StatusBar, { ui: { core: { state, detail: "why" } }});
      expect(pills()).toEqual([[tone, word]]);
      expect(said()).toContain("why");
      expect([named("Divider").length, ids()]).toEqual([1, []]);
    }
    change({ ui: { core: { state: "connected", detail: "1.2.3" } } });
    empty();
  });

  test("leaves a lost session holder to the update bar while connected", () => {
    open(StatusBar, { ui: { core: { state: "connected", detail: "1.2.3" } }, views: { status: { holder: "lost" } } });
    empty();
  });
});
