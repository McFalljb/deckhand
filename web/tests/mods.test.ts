import { test } from "node:test";
import assert from "node:assert/strict";
import { Store } from "../src/state.ts";
import { buildModPaletteEntry, RESTART_WITHOUT_MODS_CMD } from "../src/app/mods.ts";

test("Store reads mod_actions and mod_prompt from the mods section", () => {
  const s = new Store();
  s.applyFull({
    v: 1,
    type: "state.full",
    version: 1,
    state: {
      mods: {
        mod_actions: [
          { mod_id: "greet", action_id: "wave", title: "Say Hi", subtitle: "Waves" },
        ],
        mod_prompt: {
          request_id: 42,
          mod_id: "greet",
          kind: "input",
          prompt: "Your name?",
          placeholder: "Alice",
          items: [],
        },
      },
    },
  });

  assert.equal(s.modActions.length, 1);
  assert.equal(s.modActions[0].mod_id, "greet");
  assert.equal(s.modActions[0].action_id, "wave");
  assert.equal(s.modPrompt?.request_id, 42);
  assert.equal(s.modPrompt?.kind, "input");

  // Clearing mod_prompt (kind: "none") returns null
  s.applyDelta({
    version: 2,
    sections: {
      mods: {
        mod_actions: s.modActions,
        mod_prompt: { request_id: 0, mod_id: "", kind: "none", prompt: "", placeholder: "", items: [] },
      },
    },
  });
  assert.equal(s.modPrompt, null);
});

test("buildModPaletteEntry formats [mod:<id>] and dispatches mod.action ONLY", () => {
  const entry = buildModPaletteEntry({
    mod_id: "helper",
    action_id: "ping",
    title: "Ping",
    subtitle: "Check status",
  });
  assert.equal(entry.key, "mod:helper:ping");
  assert.equal(entry.label, "Ping");
  assert.equal(entry.detail, "[mod:helper] Check status");
  assert.deepEqual(entry.command, { type: "mod.action", mod_id: "helper", action_id: "ping" });
  assert.deepEqual(RESTART_WITHOUT_MODS_CMD, { type: "restart_without_mods" });
});
