// Plugin contributions belong to the displayed package; a service tells us its state, not a line to interpret.

import assert from "node:assert/strict";
import { test } from "node:test";
import type { PluginView, ServiceRow, Views } from "../src/net/protocol.ts";
import { LATER, refuse } from "./core.ts";
import { agentIn, asked, desk, needs, onScreen, settings, tab, type Hand } from "./desk.ts";
import { FakeEvent } from "./fakedom.ts";

const plugin = (hash = "a", state: PluginView["about"]["state"] = "running"): PluginView => ({
  about: { plugin: "timer", name: "Timer", version: "1", package: hash.repeat(64), state, capabilities: ["display"], errors: 0 }, data: {},
  shown: { actions: [{ id: "go", title: "Count down" }], bars: [{ id: "time", text: "Start timer", on: { session: "ses_1" }, action: "go" }], styles: [{ on: { kind: "session", session: "ses_1" }, icon: "clock", color: "#ff0000", hidden: true }] },
});
const views: Views = { plugins: { timer: plugin() } };
const open = async (hand: Hand, name: string) => { await hand.press("Search"); await hand.press(new RegExp(`^${name}Go`)); };

test("a replacement under a finger cannot run the new package, even through the palette", async () => {
  await onScreen({ views }, async ({ hand, core }) => {
    await hand.press(/^Session 1/);
    const first = hand.button("Start timer");
    await hand.press("Search");
    await hand.types("Search sessions and commands", "Count down");
    const picked = hand.button(/^Count down/);
    core.show({ plugins: { timer: plugin("b") } });
    await hand.pass();
    hand.puts(picked, hand.button(/^Count down/));
    hand.field("Search sessions and commands").dispatchEvent(new FakeEvent("keydown", { bubbles: true, key: "Enter" }));
    hand.puts(first, hand.button("Start timer"));
    first.click();
    await hand.pass();
    assert.deepEqual(hand.sent(), []);
    await hand.press(/^Count down/);
    assert.deepEqual(hand.last(), { type: "plugin.action", plugin: "timer", package: "b".repeat(64), action: "go", session: "ses_1" });
    for (const plugins of [{ timer: plugin("b", "disabled") }, { timer: plugin("c", "changed") }, {}]) {
      core.show({ plugins });
      await hand.pass();
      assert.doesNotMatch(hand.text, /Start timer|clock/);
      await hand.press("Search");
      assert.doesNotMatch(hand.text, /Count down/);
      await hand.press(/^Session 1/);
      core.show(views);
      await hand.pass();
      assert.match(hand.text, /Start timer/);
    }
  });
});

test("row hiding is opt-in and never hides a session needing the user in a second tab", async () => {
  await onScreen({ views }, async ({ hand, core }) => {
    assert.match(hand.text, /clock/);
    core.show({ settings: settings({ plugins_hide_rows: true }) });
    await hand.pass();
    assert.doesNotMatch(hand.text, /Session 1/);
    for (const other of [tab("tab_11", "ses_1", { kind: "shell", state: "running" }, { mark: "waiting" }), tab("tab_11", "ses_1", agentIn(2))]) {
      core.show({ tabs: { ...desk().tabs, tab_11: other }, agents: { ...desk().agents, agt_2: { ...desk().agents!.agt_2!, tab: "tab_11", activity: { state: "needs_user", ask: "ask_1002" } } } });
      await hand.pass();
      assert.match(hand.text, /Session 1/);
    }
  });
});

test("a browser can pause plugins and turn one off; questions stay at your Mac", async () => {
  await onScreen({ views, isPhone: true }, async ({ hand, core }) => {
    core.show({ confirmations: { ask_1004: asked("ask_1004", { kind: "plugin", plugin: "timer", question: "How long?" }) }, attention: { rows: [needs(1, { ask: "ask_1004" })], proposals: 0, mail: 0 } });
    await hand.pass();
    assert.match(hand.text, /How long\? · Answer at your Mac/);
    core.on("plugin.disable", () => ({ warnings: [] }));
    await open(hand, "Plugins");
    assert.match(hand.dialog("Plugins")!.textContent, /at your Mac/);
    await hand.press("Turn off");
    await hand.press("Pause plugins");
    assert.deepEqual(hand.sent(), [{ type: "plugin.disable", which: { plugin: "timer" } }, { type: "plugin.pause_all", paused: true }]);
    core.show({ settings: settings({ plugins_paused: true }) });
    await hand.pass();
    assert.doesNotMatch(hand.text, /Count down/);
    await hand.press("Resume plugins");
    assert.deepEqual(hand.last(), { type: "plugin.pause_all", paused: false });
  });
});

const service: ServiceRow = { service: "u/app", name: "App", description: "Running", status: "stopped", health: "none", restarts: 0, changed: false, stopped_by_user: false, start: "manual", restart: "never", hash: "a".repeat(64), placement: "host" };
test("service controls follow the reported status; creating and reading logs stay at your Mac", async () => {
  await onScreen({ views: { services: { "u/app": service } } }, async ({ hand, core }) => {
    for (const cmd of ["service.start", "service.stop", "service.restart"] as const) core.on(cmd, ({ service }) => ({ service, status: "starting" }));
    await open(hand, "Services");
    assert.match(hand.dialog("Services")!.textContent, /Stopped/);
    assert.match(hand.text, /at your Mac/);
    await hand.press("Start");
    core.show({ services: { "u/app": { ...service, status: "unhealthy" } } });
    await hand.pass();
    assert.match(hand.text, /Unhealthy/);
    assert.equal(hand.buttons("Start").length, 0);
    await hand.press("Restart");
    await hand.press("Stop");
    assert.deepEqual(hand.sent(), ["start", "restart", "stop"].map((name) => ({ type: `service.${name}`, service: "u/app" })));
  });
});

test("services distinguish not yet read, failed to read, unavailable and empty", async () => {
  await onScreen({ isPhone: true }, async ({ hand, core }) => {
    core.on("service.list", () => LATER);
    await open(hand, "Services");
    assert.match(hand.text, /Reading…/);
    core.finish(core.running("service.list"), refuse("not_readable", "Could not read services."));
    await hand.pass();
    assert.match(hand.text, /Could not read services/);
    core.show({ actions: { can: [] } });
    await hand.pass();
    assert.match(hand.text, /not available yet/);
    core.show({ services: {} });
    await hand.pass();
    assert.match(hand.text, /No services/);
  });
});
