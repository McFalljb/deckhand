// Notifications, Keys & Updates.

import { Kbd, Row, Select, Stack, Text } from "deckhand-ui";
import { run } from "deckhand";
import { TABS, facts, lacking, valueOf, when } from "./model.js";
import { beside, button, columns, dim, group, hero, parts, pill, row, said, slim, spot, toggle } from "./parts.js";
import { CHANGE_KEYS, EDITOR_KEYS, LIST_KEYS, SHORTCUTS } from "./shortcuts.js";
import { setting } from "./switches.js";

/** @typedef {import("./main.js").default} Settings */
/** @typedef {import("gpui-kit").Context} Context */
/** @typedef {import("../../lib/protocol.gen.js").NotifyBy} NotifyBy */

/** What there are notifications of: its name, what it is, and when macOS shows it unless the user says otherwise. @type {Record<"finished" | "waiting" | "errors" | "jobs", [string, string, NotifyBy["system"]]>} */
const KINDS = {
  finished: ["Finished", "An agent is done.", "never"],
  waiting: ["Waiting", "An agent needs your answer.", "background"],
  errors: ["Errors", "Something failed or quit.", "background"],
  jobs: ["Jobs", "A scheduled job ran.", "background"],
};
const EACH = /** @type {(keyof typeof KINDS)[]} */ (Object.keys(KINDS));

/** @param {Settings} v */
const noticesOf = ({ views: { settings } }) => valueOf(settings, "notifications");

/** Changes how the user hears of some kinds. What is said of a kind is all there is of it, so the rest is said again. @param {Settings} v @param {Context} cx @param {(kind: keyof typeof KINDS) => Partial<NotifyBy>} change */
function hear(v, cx, change, kinds = EACH) {
  const now = noticesOf(v);
  if (!now || v.sending > 0 || v.views.offline) return;
  return v.do(cx, { type: "setting.set", setting: { name: "notifications", value: Object.fromEntries(kinds.map((kind) => [kind, { ...now[kind], ...change(kind) }])) } });
}

/** A line of the grid: what it is about, then a cell for each way to hear of it, as wide as the heading of that. */
const cells = (what, list, desk, sound) =>
  Row.new()
    .spacing("md")
    .inset("lg", "sm")
    .child(Stack.new().flex_1().min_w_0().children(what))
    .children([[list, 88], [desk, 150], [sound, 130]].map(([cell, width]) => Row.new().flex_none().w(width).child(cell)));

/** Every kind of notification on one line: whether it is listed, when macOS shows it, and what it sounds like. @param {Settings} v */
const grid = (v) => {
  const busy = v.sending > 0 || v.views.offline;
  return [
    cells([dim("When")], dim("In Deckhand"), dim("macOS"), dim("Sound")),
    EACH.map((kind) => {
      const [label, hint] = KINDS[kind];
      const now = noticesOf(v)?.[kind];
      const choice = (/** @type {"os" | "sound"} */ way, /** @type {string} */ name, /** @type {(value: string) => Partial<NotifyBy>} */ change) =>
        now ? Select.new(v.selects[`${way}_${kind}`]).label(`${label}: ${name}`).w_full().disabled(busy).on_change((value, cx) => void hear(v, cx, () => change(value), [kind])) : Text.new("");
      const one = cells(
        [Text.new(label).weight("medium"), dim(facts(lacking(v.views.settings, now), hint))],
        toggle(`bell-${kind}-on`, now?.bell, (bell, cx) => hear(v, cx, () => ({ bell }), [kind]), busy),
        choice("os", "macOS notification", (system) => ({ system: /** @type {NotifyBy["system"]} */ (system) })),
        choice("sound", "sound", (sound) => ({ sound: /** @type {NotifyBy["sound"]} */ (sound) })),
      );
      return kind === "finished" ? spot("notify_grid", spot("sound-finished", one)) : one;
    }),
  ];
};

/** @param {Settings} v */
function notifications(v) {
  const unread = !EACH.every((kind) => noticesOf(v)?.[kind]);
  const busy = v.sending > 0 || v.views.offline;
  const every = (/** @type {string} */ id, /** @type {string} */ label, /** @type {(kind: keyof typeof KINDS) => NotifyBy["system"]} */ system) =>
    button(id, label, (cx) => hear(v, cx, (kind) => ({ system: system(kind) })), { variant: "ghost", disabled: unread || busy });
  return [
    group(
      "What you hear of",
      "",
      grid(v),
      row("os-all", "macOS notifications", "For every kind at once.", beside(every("os-all-off", "None", () => "never"), every("os-all-default", "The defaults", (kind) => KINDS[kind][2]))),
    ),
    group("Elsewhere", "", setting(v, "bell_dock"), setting(v, "agent_notify"), row("bell-open", "What came in", "", button("bell-show", "Show notifications", () => (v.leave(), run("notifications"))))),
  ];
}

/** @type {Partial<Record<import("../../lib/protocol.gen.js").UpdateState, [string, string]>>} */
const STATES = {
  checking: ["info", "Checking…"], available: ["accent", "Update available"], downloading: ["info", "Downloading…"], ready: ["success", "Ready to install"], installing: ["info", "Installing…"], failed: ["danger", "Failed"],
};

/** @param {Settings} v */
function updates(v) {
  const { status } = v.views;
  /** @type {Partial<import("../../lib/protocol.gen.js").UpdateView>} */
  const u = status?.update ?? {};
  const busy = ["checking", "downloading", "installing"].includes(u.state);
  const offered = Boolean(u.version) && ["available", "failed"].includes(u.state);
  const send = (/** @type {"update.check" | "update.skip" | "update.later" | "update.download" | "update.install"} */ type) => (/** @type {Context} */ cx) => v.do(cx, { type });
  /** Of the release that was found, not of the one that runs. @type {["success" | "warning", string]} */
  const seal = u.signed ? ["success", "Signed"] : ["warning", "No signature seen"];
  return [
    group(
      "",
      "",
      hero(
        "update-now",
        {
          icon: "deckhand",
          title: `Deckhand ${status?.version ?? ""}`.trim(),
          about: facts(u.version && `Latest: ${u.version}, ${u.signed ? "signed" : "no signature seen"}`, u.checked && `Checked ${when(u.checked / 1000)}`),
          state: STATES[u.state] ?? ["neutral", !status ? "Not read yet" : u.checked ? "Up to date" : "Not checked"],
        },
        button("update-check", "Check for Updates", send("update.check"), { disabled: busy || !status, loading: u.state === "checking" }),
      ),
      u.state === "failed" && u.problem && said(u.problem, "danger"),
      u.cannot && said(u.cannot),
      offered &&
        row(
          "update-offer",
          `Deckhand ${u.version}`,
          "",
          beside(pill(seal), button("update-skip", "Skip this version", send("update.skip"), { variant: "ghost" }), button("update-later", "Later", send("update.later"), { variant: "ghost" }), button("update-download", "Download", send("update.download"), { variant: "primary" })),
        ),
      u.state === "ready" && row("update-ready", `Deckhand ${u.version} is ready`, u.effects, beside(pill(seal), button("update-install", "Restart to Update", send("update.install"), { variant: "primary", disabled: !u.signed || Boolean(u.cannot) }))),
      setting(v, "update_checks"),
    ),
  ];
}

/** The shortcuts of each menu, in two columns that end about as low as each other. */
function shortcutColumns() {
  /** @type {import("gpui-kit").Element[][]} */
  const sides = [[], []];
  const rows = [0, 0];
  /** @type {typeof SHORTCUTS} */
  const groups = [...SHORTCUTS, ["While you edit text", EDITOR_KEYS]];
  for (const [title, all] of groups) {
    const side = rows[0] <= rows[1] ? 0 : 1;
    rows[side] += all.length + 2;
    sides[side].push(group(title, "", all.map(([action, label, keys]) => slim(`key-${action}`, label, null, Kbd.new(keys)))));
  }
  // the keys of a list, which no action has
  for (const [title, name, all] of /** @type {const} */ ([["In the Explorer's list", "list", LIST_KEYS], ["In the list of changes", "change", CHANGE_KEYS]])) {
    const side = rows[0] <= rows[1] ? 0 : 1;
    rows[side] += all.length + 2;
    sides[side].push(group(title, "", all.map(([label, ...keys]) => slim(`${name}-${keys[0]}`, label, null, ...keys.map((one) => Kbd.new(one))))));
  }
  return columns(320, sides.map((cards) => Stack.new().spacing("lg").children(cards)));
}

/** @param {Settings} v */
const shortcuts = (v) => [
  group("", "", row("shortcuts", "Find an action", "Every action with its keys, in the palette. keys.json in your UI folder changes them: Inspector & Layout opens it.", button("shortcuts-open", "Open the palette", () => (v.leave(), run("palette")), { icon: "search" }))),
  shortcutColumns(),
];

/** @param {Settings} v */
export const alerts = (v) => [parts("alert-kinds", TABS.alerts, v.tab, (tab, cx) => v.turn(cx, { tab })), [notifications, shortcuts, updates][v.tab](v)];
