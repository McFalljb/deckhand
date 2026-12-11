// What a browser shows of mods (src/app/mods.ts): the mod panels of a session (its own and the
// global ones), the one command a panel button sends, and a row's colour from the core's style.

import { test } from "node:test";
import assert from "node:assert/strict";
import { Store } from "../src/state.ts";
import { buildModPanelAction, modPanelsForSession, modStyleCssColor } from "../src/app/mods.ts";

test("mod panels: the mods section's, a session's own and the global ones", () => {
  const s = new Store();
  const panel = (session_id: number, panel_id: string) => ({ mod_id: "fin", session_id, panel_id, kind: "markdown", markdown: "x" });
  s.applyFull({ version: 1, state: { mods: { mod_panels: [panel(0, "all"), panel(7, "seven"), panel(9, "nine")] } } });
  for (const [session, want] of [
    [7, ["all", "seven"]],
    [9, ["all", "nine"]],
    [0, ["all"]],
  ] as const) {
    assert.deepEqual(modPanelsForSession(s.modPanels, session).map((p) => p.panel_id), want, `session ${session}`);
  }
  assert.deepEqual(new Store().modPanels, [], "no mods section: none");
});

test("a mod panel's button sends mod_panel_action only, with its session when it has one", () => {
  for (const [session_id, want] of [
    [7, { type: "mod_panel_action", mod_id: "fin", panel_id: "p", action_id: "go", session_id: 7 }],
    [0, { type: "mod_panel_action", mod_id: "fin", panel_id: "p", action_id: "go" }],
  ] as const) {
    assert.deepEqual(buildModPanelAction({ mod_id: "fin", panel_id: "p", session_id }, "go"), want);
  }
});

test("a mod's row colour: the named tones and #rrggbb, nothing else reaches the style", () => {
  for (const [color, want] of [
    ["#112233", "#112233"],
    ["accent", "var(--accent)"],
    ["waiting", "var(--waiting)"],
    ["error", "var(--error)"],
    ["muted", "var(--text-muted)"],
    ["red; background:url(evil)", undefined],
    ["#12345", undefined],
    ["", undefined],
    [undefined, undefined],
  ] as const) {
    assert.equal(modStyleCssColor(color), want, String(color));
  }
});
