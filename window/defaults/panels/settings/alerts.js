// Notifications, Keys & Updates.

import { Kbd, Row, Select, Stack, Text } from "deckhand-ui";
import { run } from "deckhand";
import { TABS, facts, when } from "./model.js";
import { beside, button, columns, dim, group, hero, line, note, parts, pill, row, said, slim, spot, toggle, wide } from "./parts.js";
import { CHANGE_KEYS, EDITOR_KEYS, LIST_KEYS, SHORTCUTS } from "./shortcuts.js";
import { setting } from "./switches.js";

const KINDS = {
  finished: ["Finished", "An agent is done."],
  waiting: ["Waiting", "An agent needs your answer."],
  errors: ["Errors", "Something failed or quit."],
  jobs: ["Jobs", "A scheduled job ran."],
};

/** Keep the labels with their controls when the selectors wrap below the event. */
const grid = (v) =>
  (v.s.notifications ?? []).map(({ kind, bell }) => {
    const [label, hint] = KINDS[kind] ?? [kind, ""];
    const choice = (way, name, change) => (v.selects[`${way}_${kind}`] ? Select.new(v.selects[`${way}_${kind}`]).label(`${label}: ${name}`).w_full().on_change((value, cx) => void v.do(cx, { type: "set_notifications", [change]: { [kind]: value } })) : Text.new(""));
    const one = Stack.new().inset("lg", "md").child(
      columns(272,
        Row.new().spacing("sm")
          .child(Stack.new().flex_1().min_w_0().child(Text.new(label).weight("medium")).child(dim(hint).wrap()))
          .child(toggle(`bell-${kind}-on`, bell, (on, cx) => v.do(cx, { type: "set_notifications", [kind]: on })).label("Bell")),
        columns(132,
          Stack.new().spacing("xs").child(dim("macOS")).child(choice("os", "macOS notification", "macos")),
          Stack.new().spacing("xs").child(dim("Sound")).child(choice("sound", "sound", "sound")),
        ),
      ),
    );
    return kind === "finished" ? spot("notify_grid", spot("sound-finished", one)) : one;
  });

const notifications = (v) => [
  group(
    "What you hear of",
    "",
    grid(v),
    row(
      "os-all",
      "macOS notifications",
      "For every kind at once.",
      beside(
        button("os-all-off", "None", (cx) => v.do(cx, { type: "set_notifications", os: false }), { variant: "ghost" }),
        button("os-all-default", "The defaults", (cx) => v.do(cx, { type: "set_notifications", os: true }), { variant: "ghost" }),
      ),
    ),
  ),
  group("Elsewhere", "", setting(v, "bell_dock"), setting(v, "agent_notify"), row("bell-open", "What came in", "", button("bell-show", "Show notifications", () => (v.leave(), run("notifications"))))),
];

const PHASES = { checking: ["info", "Checking…"], downloading: ["info", "Downloading…"], ready: ["success", "Ready to install"], failed: ["danger", "Failed"], installed: ["success", "Installed"] };

function updates(v) {
  const u = v.s.updates ?? {};
  const busy = u.phase === "checking" || u.phase === "downloading";
  const offered = u.offered && !busy && u.phase !== "ready";
  const send = (type) => (cx) => v.do(cx, { type });
  const state = PHASES[u.phase] ?? (u.offered ? ["accent", "Update available"] : ["neutral", u.last_ok ? "Up to date" : "Not checked"]);
  /** Of the release that was found, not of the one that runs. @type {["success" | "warning", string]} */
  const seal = u.signed ? ["success", "Signed"] : ["warning", "No signature seen"];
  return [
    group(
      "",
      "",
      hero(
        "update-now",
        { icon: "deckhand", title: `Deckhand ${u.current || "development build"}`, about: facts(!offered && u.phase !== "ready" && u.latest && `Latest: ${u.latest}, ${u.signed ? "signed" : "no signature seen"}`, u.last_ok && `Checked ${when(u.last_ok)}`), state },
        button("update-check", "Check for Updates", send("update_check"), { disabled: busy, loading: u.phase === "checking" }),
      ),
      u.phase === "failed" && u.message && said(u.message, "danger"),
      u.cannot && said(u.cannot),
      (offered || u.phase === "ready") && spot(
        offered ? "update-offer" : "update-ready",
        wide(
          line(Text.new(`Deckhand ${u.latest}${offered ? "" : " is ready"}`).wrap(), pill(seal)),
          !offered && u.effects && note(u.effects),
          line(
            offered && button("update-skip", "Skip this version", send("update_skip"), { variant: "ghost" }),
            offered && button("update-later", "Later", send("update_later"), { variant: "ghost" }),
            offered ? button("update-download", "Download", send("update_download"), { variant: "primary" }) : button("update-install", "Restart to Update", send("update_install"), { variant: "primary", disabled: !u.can_install }),
          ),
        ),
      ),
      setting(v, "update_checks"),
    ),
  ];
}

/** The shortcuts of each menu, in two columns that end about as low as each other. */
function shortcutColumns() {
  /** @type {[any[], any[]]} */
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

const shortcuts = (v) => [
  group("", "", row("shortcuts", "Find an action", "Every action with its keys, in the palette. keys.json in your UI folder changes them: Inspector & Layout opens it.", button("shortcuts-open", "Open the palette", () => (v.leave(), run("palette")), { icon: "search" }))),
  shortcutColumns(),
];

export const alerts = (v) => [parts("alert-kinds", TABS.alerts, v.tab, (tab, cx) => v.turn(cx, { tab })), [notifications, shortcuts, updates][v.tab](v)];
