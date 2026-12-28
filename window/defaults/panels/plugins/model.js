// What the Mods page says of a mod, from the core's `plugins`: a row has both versions there can be, the one the user
// approved (`approved`, `capabilities`, `adds`) and the one that is in its folder now (`package`, `asks_for`, `would_add`).
// An edit is a candidate and no more until it is approved. Nothing here draws or sends.

import { shellQuote } from "../../lib/paths.js";
import { machineOf } from "../overlays/model.js";

/** @typedef {import("../../lib/store.js").DeckhandState} State */
/** @typedef {import("../../lib/protocol.gen.js").PluginRow} Mod */
/** @typedef {import("../../lib/protocol.gen.js").PluginAdds} Adds */
/** @typedef {import("../../lib/protocol.gen.js").ManifestPane} Pane */
/** @typedef {import("../../lib/protocol.gen.js").PluginCapability} Capability */
/** @typedef {{ enabled: boolean, paused: boolean }} Power whether mods run at all: the switch, and the pause */
/** @typedef {"neutral" | "accent" | "info" | "success" | "warning" | "danger"} Tone */

/** Whether the page is asked for: by a panel, or by the left column. @param {State} s */
export const isOpen = ({ ui, views }) => ui.plugins_open === true || views.desk?.left_tab === "plugins";

/** The focuses that are a page of their own: Settings and its parts, Jobs, and Atlas with its pages. */
const PAGES = /^(settings\w*|jobs|atlas|fleet|services|usage)(:|$)/;

/** Where the window is, as far as it can leave the Mods page: compared at each change of the store. @param {State} s */
export const placeOf = ({ ui, views: { desk, navigation } }) => ({
  left: desk?.left_tab ?? "",
  focus: PAGES.test(navigation?.focus ?? "") ? navigation.focus : "",
  open: [desk?.atlas_open, ui.settings_open, ui.jobs_open, ui.atlas_open].map((one) => one === true),
});

/** Whether the window went on to something else than Mods between two places: its left column, a page that has the focus, or one that opened. */
export function elsewhere(was, now) {
  const column = Boolean(was.left && now.left) && now.left !== was.left && now.left !== "plugins";
  return column || (now.focus !== "" && now.focus !== was.focus) || now.open.some((open, i) => open && !was.open[i]);
}

/** So many errors in a row turn a mod off. */
export const STRIKES = 3;

/** @type {string[][]} */
export const FILTERS = [["all", "All mods"], ["running", "Running"], ["pending", "Pending"], ["disabled", "Disabled"], ["quarantined", "Quarantined"], ["archived", "Archived"]];

// ---- the mods ----

export const nameOf = (/** @type {Mod} */ mod) => mod.name || mod.plugin;
export const isWaiting = (/** @type {Mod} */ mod) => mod.state === "waiting_for_review";
/** Off until the user approves it again. */
export const isHeld = (/** @type {Mod} */ mod) => mod.state === "disabled" || mod.state === "quarantined";
/** Whether a version is there that waits for the user's review: also while the mod is off, or all are paused. */
export const isCandidate = (/** @type {Mod} */ mod) => mod.package !== mod.approved && (isWaiting(mod) || isHeld(mod) || mod.asks_for !== undefined);
/** Whether Deckhand has something to ask about it: a held mod's approved version, or one that is not approved. */
export const isReviewable = (/** @type {Mod} */ mod) => !mod.archived && (isHeld(mod) || isCandidate(mod));

const needsYou = (/** @type {Mod} */ mod) => !mod.archived && (isCandidate(mod) || ["changed", "broken", "quarantined"].includes(mod.state));

/** Those that need the user first, then by name; `undefined` while the core has not said. @param {State["views"]["plugins"]} plugins @returns {Mod[] | undefined} */
export const modsOf = (plugins) =>
  plugins &&
  Object.values(plugins)
    .map(({ about }) => about)
    .sort((a, b) => Number(needsYou(b)) - Number(needsYou(a)) || nameOf(a).localeCompare(nameOf(b)) || a.plugin.localeCompare(b.plugin));

/** The one filter a mod is under. A held mod with a new version is not pending: nothing asks about it. @param {Mod} mod */
export function groupOf(mod) {
  if (mod.archived) return "archived";
  if (mod.state === "waiting_for_review") return "pending";
  if (mod.state === "changed") return "running"; // (what runs is what was approved)
  return mod.state === "running" || mod.state === "quarantined" ? mod.state : "disabled";
}

/** @param {Mod[]} mods @returns {Record<string, number>} */
export const countsOf = (mods) => mods.reduce((counts, mod) => ({ ...counts, [groupOf(mod)]: (counts[groupOf(mod)] ?? 0) + 1 }), {});

/** Whether its approved version runs, a newer one waiting or not. @param {Mod} mod @param {Power} power */
export const runs = (mod, { paused, enabled }) => enabled && !paused && !mod.archived && !!mod.approved && ["running", "changed", "waiting_for_review"].includes(mod.state);

/** @param {Mod} mod @param {Power} power @returns {[Tone, string]} */
export function statusOf(mod, { paused, enabled }) {
  if (mod.archived) return ["neutral", "Archived"];
  if (mod.state === "quarantined") return ["danger", "Quarantined"];
  if (mod.state === "disabled") return ["neutral", "Disabled"];
  if (isWaiting(mod)) return ["warning", mod.approved ? "Update pending" : "Pending approval"];
  if (mod.state === "broken") return ["danger", "Error"];
  if (!enabled) return ["neutral", "Mods are off"];
  if (paused || mod.state === "paused") return ["warning", "Paused"];
  if (mod.state === "changed") return ["danger", "Changed on disk"];
  return mod.state === "running" ? ["success", "Running"] : ["neutral", "Off in plugin.toml"];
}

/** What it may do, and what a new version would: each once. @param {Mod} mod */
export const capsOf = (mod) => [...new Set([...mod.capabilities, ...(mod.asks_for ?? [])])];

/** @param {Mod[]} mods */
export function shownMods(mods, query, filter) {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  return mods.filter((mod) => {
    const text = [mod.name, mod.plugin, mod.description, mod.promise?.claim, ...capsOf(mod)].filter(Boolean).join("\n").toLowerCase();
    return (filter === "all" || groupOf(mod) === filter) && words.every((word) => text.includes(word));
  });
}

export const shortHash = (hash) => (hash ?? "").slice(0, 8);

/** What a new version has to be told apart by. @param {Mod} mod */
export const versionOf = (mod) => JSON.stringify([mod.plugin, mod.package, mod.approved, mod.state, mod.archived, mod.can_revert]);

// ---- what it may do ----

/** What a capability lets a mod do, and whether that is a warning: `capability_text`, window/src/protected.rs. @type {Record<Capability, [string, boolean]>} */
const CAPABILITIES = {
  display: ["Can change how Deckhand looks and is laid out", false],
  read_state: ["Can read your projects, sessions and Atlas's memory", false],
  focus: ["Can switch which session, tab or pane is shown", false],
  send_text: ["Can type into your terminals and send prompts to your agents", true],
  run_process: ["Can open and close sessions and tabs, and run or stop jobs", true],
  file_write: ["Can create, change, move and delete files in your projects", true],
  network: ["Can open web pages, and read and act on them in browser tabs", true],
  harness_rules: ["Can change the rules your agents follow", true],
  exec: ["Can run any command on this Mac", true],
  service: ["Can keep a program running on this Mac", true],
  ui_override: ["Can replace the status_bar on this Mac if you select it", true],
};

/** A capability this window does not know is a newer core's: it warns. `far`: the name of the other machine it is on. @param {string} name @returns {[string, boolean]} */
export function capability(name, far = "") {
  const [text, warns] = CAPABILITIES[name] ?? ["This window does not know what this allows", true];
  return [far ? text.replace("this Mac", far) : text, warns];
}

// ---- what it adds ----

/** What the approved version adds, with the actions its worker registered by itself; `undefined` when the core did not say. @param {Mod} mod @returns {Adds | undefined} */
export function addsOf({ adds, actions = [] }) {
  return adds && { ...adds, actions: [...adds.actions, ...actions.filter(({ id }) => !adds.actions.some((one) => one.id === id))] };
}

export const isEmpty = (/** @type {Adds} */ adds) => [adds.actions, adds.events, adds.panes, adds.link_handlers, adds.services, adds.themes, adds.layouts, adds.panel_overrides].every((list) => !list?.length);

/** What Open does, in Deckhand's words: "" when that is to show what is on screen already. @param {Mod} mod */
export function opensOf({ open = "details", adds }) {
  const [, kind, target] = /^(action|service|url):(.*)$/s.exec(open) ?? [];
  if (kind === "action") return `Runs its action: ${adds?.actions.find(({ id }) => id === target)?.title ?? target}`;
  return kind === "service" ? `Opens the page of its service ${target}` : kind === "url" ? `Opens ${target} in a browser tab` : "";
}

/** A word as a shell reads it back: whatever a manifest has in it is one word. */
const quoted = (word) => (/^[\w@%+:,./-]+$/.test(word) ? word : shellQuote(word));

/** The command of a pane that is a terminal, as it is typed into a shell: "" when a word has a control character, which a terminal takes for a key, as Return is. @param {Pane} pane */
export const commandLine = ({ argv = [] }) => (argv.some((word) => /[\x00-\x1f\x7f-\x9f]/.test(word)) ? "" : argv.map(quoted).join(" "));

/** Why a pane's command can't be typed at all, or "". @param {Pane} pane */
export const badCommand = (pane) => (commandLine(pane) ? "" : pane.argv?.length > 0 ? "Its command has a character that a terminal takes for a key" : "It names no command");

/** Why it can't be typed into a shell now, or "". @param {Mod} mod @param {Pane} pane @param {string | undefined} session the one on screen */
export function whyNoShell(mod, pane, session) {
  if (badCommand(pane)) return badCommand(pane);
  if (!session) return "Open a session first: its shell opens there";
  return machineOf(session) === machineOf(mod.plugin) ? "" : "Open a session on the mod's own machine first: its shell opens there";
}
