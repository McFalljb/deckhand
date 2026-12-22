// Notifications, Shortcuts & Updates.

import { Kbd, Select } from "deckhand-ui";
import { run } from "deckhand";
import { facts, when } from "./model.js";
import { beside, button, group, pick, pill, row, said, toggle } from "./parts.js";
import { SHORTCUTS } from "./shortcuts.js";
import { setting } from "./switches.js";

const KINDS = {
  finished: ["Finished", "An agent is done."],
  waiting: ["Needs you", "An agent waits for an answer."],
  errors: ["Errors", "Something failed or quit."],
  jobs: ["Jobs", "A scheduled job ran."],
};
const WHEN = [["never", "Never"], ["background", "In the background"], ["always", "Always"]];

const notifications = (v) => [
  (v.s.notifications ?? []).map(({ kind, bell, os }) => {
    const [label, hint] = KINDS[kind] ?? [kind, ""];
    return group(
      label,
      hint,
      row(`bell-${kind}`, "In Deckhand's list", "", toggle(`bell-${kind}-on`, bell, (on, cx) => v.do(cx, { type: "set_notifications", [kind]: on }))),
      row(`os-${kind}`, "macOS notification", "", pick(`os-${kind}-when`, WHEN, os, (when, cx) => v.do(cx, { type: "set_notifications", macos: { [kind]: when } }))),
      v.selects[`sound_${kind}`] && row(`sound-${kind}`, "Sound", "", Select.new(v.selects[`sound_${kind}`]).label(`${label}: sound`).w(140).on_change((sound, cx) => v.do(cx, { type: "set_notifications", sound: { [kind]: sound } }))),
    );
  }),
  group(
    "All notifications",
    "",
    setting(v, "bell_dock"),
    setting(v, "agent_notify"),
    row(
      "os-all",
      "macOS notifications",
      "For every kind at once.",
      beside(
        button("os-all-off", "None", (cx) => v.do(cx, { type: "set_notifications", os: false }), { variant: "ghost" }),
        button("os-all-default", "The defaults", (cx) => v.do(cx, { type: "set_notifications", os: true }), { variant: "ghost" }),
      ),
    ),
    row("bell-open", "What came in", "", button("bell-show", "Show notifications", () => (v.leave(), run("notifications")))),
  ),
];

const PHASES = { checking: ["info", "Checking…"], downloading: ["info", "Downloading…"], ready: ["success", "Ready to install"], failed: ["danger", "Failed"], installed: ["success", "Installed"] };

function updates(v) {
  const u = v.s.updates ?? {};
  const busy = u.phase === "checking" || u.phase === "downloading";
  const offered = u.offered && !busy && u.phase !== "ready";
  const send = (type) => (cx) => v.do(cx, { type });
  const state = PHASES[u.phase] ?? (u.offered ? ["accent", "Update available"] : ["neutral", u.last_ok ? "Up to date" : "Not checked"]);
  const seal = u.latest && (u.signed ? "Signed" : "No signature seen");
  return group(
    "Updates",
    "",
    row("update-now", `Deckhand ${u.current || "development build"}`, facts(u.latest && `Latest: ${u.latest}`, seal, u.last_ok && `Checked ${when(u.last_ok)}`), beside(pill(state), button("update-check", "Check for Updates", send("update_check"), { disabled: busy, loading: u.phase === "checking" }))),
    u.phase === "failed" && u.message && said(u.message, "danger"),
    u.cannot && said(u.cannot),
    offered &&
      row(
        "update-offer",
        `Deckhand ${u.latest}`,
        "",
        beside(button("update-skip", "Skip this version", send("update_skip"), { variant: "ghost" }), button("update-later", "Later", send("update_later"), { variant: "ghost" }), button("update-download", "Download", send("update_download"), { variant: "primary" })),
      ),
    u.phase === "ready" && row("update-ready", `Deckhand ${u.latest} is ready`, u.effects, button("update-install", "Restart to Update", send("update_install"), { variant: "primary", disabled: !u.can_install })),
    setting(v, "update_checks"),
  );
}

const shortcuts = (v) => [
  group("Shortcuts", "The ones Deckhand comes with. keys.json in your UI folder changes them; Appearance & Layout opens it.", row("shortcuts-find", "Find an action", "Every action, with its keys.", button("shortcuts-open", "Open the palette", () => (v.leave(), run("palette"))))),
  SHORTCUTS.map(([title, rows]) => group(title, "", rows.map(([action, label, keys]) => row(`key-${action}`, label, "", Kbd.new(keys))))),
];

export const alerts = (v) => [updates(v), notifications(v), shortcuts(v)];
