// The update bar, and the status bar beside it. (What draws them: inspector.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { all } from "./load";
import { badIcons, begin, change, control, draw, element, ids, last, named, open, panel, press, ran, read, REPO, rig, ROOT, said, sends, StatusBar, told, UpdateBar } from "./inspector";
beforeEach(begin);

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
    rig.answer = { ok: false, error: "No" };
    expect((await press("update_install")).map(({ what }) => what)).toEqual(["command", "toast"]);
    rig.answer = { ok: false, needs_confirmation: true };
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
    for (const [state, tone, word] of [["connecting", "accent", "Connecting"], ["reconnecting", "warning", "Reconnecting"], ["offline", "danger", "Disconnected"], ["viewed_elsewhere", "info", "Viewed elsewhere"], ["new_one", "neutral", "New_one"]]) {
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
