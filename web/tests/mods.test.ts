import { test } from "node:test";
import assert from "node:assert/strict";
import { Store } from "../src/state.ts";
import {
  buildModBarAction,
  buildModPaletteEntry,
  buildModPanelAction,
  modBarsForSession,
  modPanelsForSession,
  modStyleCssColor,
  resolveModStyle,
  RESTART_WITHOUT_MODS_CMD,
} from "../src/app/mods.ts";

test("Store reads mod_actions, mod_prompt, mod_panels, mod_bars, and mod_styles from the mods section", () => {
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
        mod_panels: [
          {
            mod_id: "fin",
            session_id: 0,
            panel_id: "finished",
            kind: "buttons",
            title: "Finished Sessions",
            buttons: [{ action_id: "focus_3", label: "Session 3", tone: "accent" }],
          },
          {
            mod_id: "fin",
            session_id: 7,
            panel_id: "stats",
            kind: "table",
            title: "Stats",
            columns: ["Metric", "Value"],
            rows: [["Turns", "4"]],
          },
          {
            mod_id: "fin",
            session_id: 9,
            panel_id: "notes",
            kind: "markdown",
            title: "Notes",
            markdown: "# Hello\nLine 2",
          },
        ],
        mod_bars: [
          {
            mod_id: "bell",
            session_id: 0,
            bar_id: "blocked",
            text: "Tab waiting 5m",
            tone: "waiting",
            action_id: "ack",
          },
          {
            mod_id: "bell",
            session_id: 7,
            bar_id: "only7",
            text: "Session 7 hint",
            tone: "accent",
          },
        ],
        mod_styles: [
          {
            mod_id: "styler",
            target_kind: "session",
            target_id: "7",
            color: "#33aa88",
            icon: "*",
            order: -10,
            has_order: true,
            hidden: false,
          },
        ],
      },
    },
  });

  assert.equal(s.modActions.length, 1);
  assert.equal(s.modActions[0].mod_id, "greet");
  assert.equal(s.modActions[0].action_id, "wave");
  assert.equal(s.modPrompt?.request_id, 42);
  assert.equal(s.modPrompt?.kind, "input");

  assert.equal(s.modPanels.length, 3);
  assert.equal(s.modBars.length, 2);
  assert.equal(s.modStyles.length, 1);

  // Session scoping for panels and bars (global 0 + matching session_id)
  const panels7 = modPanelsForSession(s.modPanels, 7);
  assert.deepEqual(panels7.map((p) => p.panel_id), ["finished", "stats"]);
  const panels9 = modPanelsForSession(s.modPanels, 9);
  assert.deepEqual(panels9.map((p) => p.panel_id), ["finished", "notes"]);

  const bars7 = modBarsForSession(s.modBars, 7);
  assert.deepEqual(bars7.map((b) => b.bar_id), ["blocked", "only7"]);
  const bars9 = modBarsForSession(s.modBars, 9);
  assert.deepEqual(bars9.map((b) => b.bar_id), ["blocked"]);

  // Clearing mod_prompt (kind: "none") returns null
  s.applyDelta({
    version: 2,
    sections: {
      mods: {
        mod_actions: s.modActions,
        mod_prompt: { request_id: 0, mod_id: "", kind: "none", prompt: "", placeholder: "", items: [] },
        mod_panels: s.modPanels,
        mod_bars: s.modBars,
        mod_styles: s.modStyles,
      },
    },
  });
  assert.equal(s.modPrompt, null);
});

test("buildModPaletteEntry, buildModPanelAction, and buildModBarAction dispatch safe mod commands", () => {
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

  const panelCmd = buildModPanelAction({ mod_id: "fin", panel_id: "finished", session_id: 7 }, "focus_3");
  assert.deepEqual(panelCmd, {
    type: "mod_panel_action",
    mod_id: "fin",
    panel_id: "finished",
    action_id: "focus_3",
    session_id: 7,
  });

  assert.deepEqual(buildModBarAction({ mod_id: "bell", action_id: "ack" }), {
    type: "mod.action",
    mod_id: "bell",
    action_id: "ack",
  });
  assert.equal(buildModBarAction({ mod_id: "bell", action_id: "" }), null);
});

test("modStyleCssColor validates colors and resolveModStyle resolves session/file styles", () => {
  assert.equal(modStyleCssColor("#112233"), "#112233");
  assert.equal(modStyleCssColor("accent"), "var(--accent)");
  assert.equal(modStyleCssColor("waiting"), "var(--waiting)");
  assert.equal(modStyleCssColor("error"), "var(--error)");
  assert.equal(modStyleCssColor("muted"), "var(--text-muted)");
  assert.equal(modStyleCssColor("red; background:url(evil)"), undefined);
  assert.equal(modStyleCssColor(""), undefined);

  const styles = [
    { mod_id: "a", target_kind: "session", target_id: "uuid-1", color: "accent", icon: "!" },
    { mod_id: "b", target_kind: "file", target_id: "src/main.odin", color: "#ff00aa", icon: "*" },
  ];
  const sStyle = resolveModStyle(styles, "session", "99", "uuid-1");
  assert.equal(sStyle?.color, "accent");
  assert.equal(sStyle?.icon, "!");
  const fStyle = resolveModStyle(styles, "file", "src/main.odin");
  assert.equal(fStyle?.color, "#ff00aa");
  assert.equal(fStyle?.icon, "*");
  assert.equal(resolveModStyle(styles, "file", "other.odin"), null);
});
