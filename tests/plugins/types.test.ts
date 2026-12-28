// Check the examples and small scripts in the same two environments, without running any plugin.
import { expect, test } from "bun:test";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const worker = `
deck.call({ type: "plugin.approve", plugin: "bell", package: "hash" }); // error
deck.call({ type: "ui.look.set", reset_epoch: 1, change: { emergency_reset: true } }); // error
deck.call({ type: "plugin.report", ended: { how: "well" } }); // error
deck.call({ type: "setting.set", setting: { name: "keep_sessions", value: false } }); // error
deck.call({ type: "setting.set", setting: { name: "reduce_motion", value: false } });
deck.call({ type: "agent.restart", which: { kind: "one", agent: "atlas" } }); // error
deck.panel.remove("finished", 0); // error
deck.on("tab.status_changed", () => {}); // error
deck.on("tab.changed", e => {
  deck.log(e.tab, e.to, new Date(e.at));
  deck.log(e.ts_unix); // error
  deck.log(e.at.seconds); // error
  deck.log(e.what); // error
  /** @type {typeof e.at} */
  const seconds = e.at / 1000; // error
});
deck.on("tab.*", e => deck.log(e.tab));
deck.on("plugin.exec_done", e => deck.log(e.status.code));
deck.on("missed", () => deck.state());
deck.action("jump", async ({ action, args }) => {
  const match = /^jump_(\\d+)$/.exec(action);
  if (match) await deck.call({ type: "session.focus", session: Number(match[1]) }); // error
  const page = await deck.state();
  deck.log(page.open_sessions); // error
  deck.log(page.sessions.ses_1); // error
  if (page.after) await deck.call({ type: "state.get", after: page.after });
  for (const { session } of page.sessions) await deck.call({ type: "session.focus", session });
  await deck.store.set({ args, previous: (await deck.store.get("previous")).previous });
});
deck.action({ id: "fetch", title: "Fetch", async handler() {
  const fetch = deck.exec("git", ["fetch"], { timeout_s: 300 });
  deck.log(await fetch.started, (await fetch).code, await deck.ui.pick({ prompt: "Which?", items: ["one"] }));
  await deck.bar.set({ id: "fetch", text: "Done", on: { all: true } });
  await deck.style.set({ on: { kind: "file", path: "log" }, order: 1 });
}});
import { action } from "deckhand"; // error
`;

const manifest = Bun.TOML.parse(readFileSync(join(import.meta.dir, "../../examples/plugins/next-up/plugin.toml"), "utf8"));
const panel = `
import { store, watch, action } from "deckhand";
import { command } from "deckhand"; // error
import { run } from "deckhand"; // error
import { Surface } from "deckhand"; // error
import { ModSlot } from "deckhand"; // error
import { View } from "gpui-kit";
import { Button } from "deckhand-ui";
deck.state(); // error
store.getState().views.confirmations; // error
watch(s => s.views.chat); // error
action("fetch", "other-plugin"); // error
const result = watch(s => s.views.plugins?.fetch?.data.result);
store.subscribe(s => s.views.sessions); // error
watch(s => s.views.desk); // error
watch(s => s.ui); // error
watch(s => s.mods); // error
/** @type {import("deckhand").PluginManifest & Required<Pick<import("deckhand").PluginAdds, "themes" | "layouts" | "panel_overrides">>} */
const adds = ${JSON.stringify(manifest)};
const pin = { plugin: adds.id, package: "a".repeat(64) };
/** @type {import("deckhand").UiLook} */
const look = {
  theme: { kind: "plugin", ...pin, id: adds.themes[0].id }, layout: { kind: "plugin", ...pin, id: adds.layouts[0].id },
  panels: { status_bar: { kind: "plugin", ...pin, pane: adds.panel_overrides[0].pane } }, reset_epoch: 1,
};
/** @type {import("deckhand").UiLookSet} */
const change = { reset_epoch: look.reset_epoch, change: { panel: { panel: "status_bar", source: look.panels.status_bar } } };
look.theme = { kind: "plugin", plugin: "sample", id: "sea" }; // error
look.layout = { kind: "plugin", ...pin, pane: "small" }; // error
look.panels.status_bar = { kind: "plugin", plugin: "sample", pane: "bar" }; // error
export default class extends View {
  render() {
    return Button.new("fetch").label(String(result.value)).on_click(async () => {
      const end = await action("fetch");
      if (end.end === "refused") return end.refusal.message;
    });
  }
}
`;

for (const [kind, source] of Object.entries({ worker, panel })) {
  test(`tsc checks every ${kind} and rejects only the marked lines`, () => {
    const dir = mkdtempSync(join(tmpdir(), "plugin-types-"));
    try {
      const project = join(import.meta.dir, `../../examples/plugins/tsconfig.${kind}.json`);
      const config = join(dir, "tsconfig.json");
      writeFileSync(config, JSON.stringify({ extends: project, files: ["probe.js"] }));
      writeFileSync(join(dir, "probe.js"), source);
      const check = Bun.spawnSync(["bunx", "--package", "typescript@5.9.3", "tsc", "--pretty", "false", "-p", config]);
      const output = check.stdout.toString() + check.stderr.toString();
      const failures = output.split("\n").filter(line => line.includes("error TS"));
      const lines = source.split("\n").flatMap((line, i) => line.endsWith("// error") ? [i + 1] : []);
      expect(check.exitCode, output).not.toBe(0);
      expect(failures.map(line => Number(/probe\.js\((\d+),/.exec(line)?.[1])), output).toEqual(lines);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
}
