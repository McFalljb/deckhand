// What the Mods page says of a mod, from the core's list (`atlas.mods`), the running mods
// (`mods.items`) and `mod_list`, which alone has what a mod adds. Nothing here draws or sends.

/** @typedef {"neutral" | "accent" | "info" | "success" | "warning" | "danger"} Tone */

/** Whether the page is asked for: by a panel, or by the core's left column. */
export const isOpen = (s) => s.ui.mods_open === true || s.navigation.left_tab === "mods";

/** The core's focuses that are a page of their own: Settings and its parts, Jobs, and Atlas with its pages. */
const PAGES = ["settings", "settings_tools", "settings_crew", "settings_mods", "settings_instructions", "jobs", "atlas", "fleet", "services", "usage"];

/** Where the window is, as far as it can leave the Mods page: compared at each change of the store. */
export const placeOf = ({ ui, navigation, atlas }) => ({
  left: navigation.left_tab,
  focus: PAGES.includes(navigation.focus_widget) ? `${navigation.focus_widget}:${navigation.focus_target ?? ""}` : "",
  open: [atlas.open, ui.settings_open, ui.jobs_open, ui.atlas_open].map((one) => one === true),
});

/** Whether the window went on to something else than Mods between two places: its left column, a page the core has its focus on, or one that opened. */
export function elsewhere(was, now) {
  const column = Boolean(was.left && now.left) && now.left !== was.left && now.left !== "mods";
  return column || (now.focus !== "" && now.focus !== was.focus) || now.open.some((open, i) => open && !was.open[i]);
}

const NONE = Object.freeze([]);

/** So many errors in a row turn a mod off (`MOD_BLAME_LIMIT`, src/core/mod_host.odin). */
export const STRIKES = 3;

/** @type {string[][]} */
export const FILTERS = [["all", "All mods"], ["running", "Running"], ["pending", "Pending"], ["disabled", "Disabled"], ["quarantined", "Quarantined"], ["archived", "Archived"]];

// ---- the mods ----

export const nameOf = (mod) => mod.name || mod.id;
export const isWaiting = (mod) => mod.waiting_approval === true || mod.status === "pending_approval";
export const isHeld = (mod) => mod.hold === "disabled" || mod.hold === "blamed";

const needsYou = (mod) => mod.needs_you === true && !mod.archived;

/** The core's list, those that need the user first, and what runs beside it: that is there while the core still gathers its own. */
export function modsOf(listed, live) {
  const known = listed ?? NONE;
  const extra = (live ?? NONE).filter((one) => !known.some((mod) => mod.id === one.id));
  return [...known, ...extra.map(({ id, hash, caps }) => ({ id, hash, approved_hash: hash, caps, status: "loaded", hold: "none" }))].sort((a, b) => Number(needsYou(b)) - Number(needsYou(a)) || nameOf(a).localeCompare(nameOf(b)) || a.id.localeCompare(b.id));
}

/** The one filter a mod is under. A held mod with a new version is not pending: nothing asks about it. */
export function groupOf(mod) {
  if (mod.archived) return "archived";
  if (mod.hold === "blamed" || mod.status === "disabled_blame") return "quarantined";
  if (mod.hold === "disabled") return "disabled";
  if (isWaiting(mod)) return "pending";
  return mod.status === "loaded" || mod.status === "out_of_band" ? "running" : "disabled";
}

export const countsOf = (mods) => mods.reduce((counts, mod) => ({ ...counts, [groupOf(mod)]: (counts[groupOf(mod)] ?? 0) + 1 }), { all: mods.length });

/** Whether its approved version runs, a newer one waiting or not. */
export const runs = (mod, { paused, enabled }) => enabled && !paused && !isHeld(mod) && !mod.archived && !!mod.approved_hash && ["loaded", "out_of_band", "pending_approval"].includes(mod.status);

/** @returns {[Tone, string]} */
export function statusOf(mod, { paused, enabled }) {
  const group = groupOf(mod);
  if (group === "archived") return ["neutral", "Archived"];
  if (group === "quarantined") return ["danger", "Quarantined"];
  if (group === "disabled" && isHeld(mod)) return ["neutral", "Disabled"];
  if (group === "pending") return ["warning", mod.approved_hash ? "Update pending" : "Pending approval"];
  if (mod.status === "error") return ["danger", "Error"];
  if (!enabled) return ["neutral", "Mods are off"];
  if (paused) return ["warning", "Paused"];
  if (mod.status === "out_of_band") return ["danger", "Changed on disk"];
  return mod.status === "loaded" ? ["success", "Running"] : ["neutral", "Off in mod.toml"];
}

export function shownMods(mods, query, filter) {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  return mods.filter((mod) => {
    const text = [mod.name, mod.id, mod.description, mod.claim, ...(mod.caps ?? NONE), ...(mod.pending_caps ?? NONE)].filter(Boolean).join("\n").toLowerCase();
    return (filter === "all" || groupOf(mod) === filter) && words.every((word) => text.includes(word));
  });
}

export const shortHash = (hash) => (hash ?? "").slice(0, 8);

/** What a new version has to be told apart by: another of these is other contributions to ask for. */
export const versionOf = (mod) => `${mod.id} ${mod.hash ?? ""} ${mod.approved_hash ?? ""}`;

// ---- what it may do ----

/** What a capability lets a mod do, and whether that is a warning: `capability_text`, window/src/protected.rs. @type {Record<string, [string, boolean]>} */
const CAPABILITIES = {
  display: ["Can change how Deckhand looks and is laid out", false],
  read_state: ["Can read your projects, sessions and Atlas's memory", false],
  focus: ["Can switch which session, tab or pane is shown", false],
  send_text: ["Can type into your terminals and send prompts to your agents", true],
  run_process: ["Can open and close sessions and tabs, and run or stop jobs", true],
  file_write: ["Can create, change, move and delete files in your projects", true],
  network: ["Can open web pages, and read and act on them in browser tabs", true],
  harness_overlay: ["Can change the rules your agents follow", true],
  exec: ["Can run any command on this Mac", true],
};

/** A capability this window does not know is a newer core's: it warns. */
export const capability = (name) => CAPABILITIES[name] ?? ["This window does not know what this allows", true];

// ---- what it adds ----

const EMPTY = Object.freeze({ actions: NONE, panes: NONE, link_handlers: NONE, events: NONE });
/** What `contributes` leaves out when it is empty; with the actions the worker registered by itself. */
function contributions(given, registered = NONE) {
  const all = { ...EMPTY, ...given };
  const own = registered.map(({ id, action_id = id, title }) => ({ id: action_id, label: title })).filter(({ id }) => !all.actions.some((one) => one.id === id));
  return { ...all, actions: [...all.actions, ...own] };
}

/**
 * What the approved version adds and what the waiting one would, each `null` while it is not known. What
 * `mod_list` said is of this mod only while both speak of the same versions.
 */
export function addsOf(mod, listed, live) {
  const found = (listed ?? NONE).find((one) => versionOf(one) === versionOf(mod));
  const running = (live ?? NONE).find((one) => one.id === mod.id && one.hash === mod.approved_hash);
  const now = found ?? running;
  return {
    now: mod.approved_hash && now ? contributions(now.contributes, mod.actions) : null,
    next: isWaiting(mod) && found ? contributions(found.pending_contributes) : null,
  };
}

export const isEmpty = (adds) => Object.keys(EMPTY).every((key) => adds[key].length === 0);

/** A word as a shell reads it back: whatever a manifest has in it is one word. */
export const quoted = (word) => (/^[\w@%+:,./-]+$/.test(word) ? word : `'${word.replaceAll("'", "'\\''")}'`);

/** A command pane's command, as it is typed into a shell. */
export const commandLine = ({ command, args = NONE }) => [command, ...args].map(quoted).join(" ");
