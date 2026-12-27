// What the sidebar lists, from the core's `sessions` and `workspaces` views: which rows, in which order
// and what they say. Nothing here draws or sends.

export { ago } from "../../lib/words.js";

export const machineOf = (id) => id.split("@")[1] ?? "";

/** @import { SessionRow, ProjectRow, MachineRow, WorktreeRow } from "../../lib/protocol.gen.js" */
export const pinned = (one) => one.pinned !== undefined;
export const harness = (one) => one.runs;
export const titleOf = (one) => one.title || "Untitled session";
/** @type {[string[], string[]]} */
export const SORTS = [["recent", "name", "created", "attention"], ["Recent", "Name", "Created", "Needs you"]];

/** Whether every word is in one of the texts. */
export function matches(query, ...texts) {
  if (!query) return true;
  const text = texts.filter(Boolean).join("\n").toLowerCase();
  return query.toLowerCase().split(/\s+/).every((word) => text.includes(word));
}

// ---- open sessions ----

export const isWaiting = (s) => s.mark === "waiting";
export const isWorking = (s) => s.mark === "working";
export const isAsking = (s, online = true) => online && (isWaiting(s) || s.mark === "question");
export const isUrgent = (s, online = true) => online && (isWaiting(s) || s.mark === "error");
export const needsUser = (s, online = true) => isAsking(s, online) || isUrgent(s, online);
/** @type {Record<import("../../lib/protocol.gen.js").Mark, [import("../modals/parts.js").Tone, string]>} */
const MARKS = { waiting: ["warning", "Waiting"], error: ["danger", "Error"], question: ["info", "Question"], working: ["success", "Running"], exited: ["neutral", "Exited"], unseen: ["accent", "Unread"], quiet: ["neutral", "Idle"] };
/** @returns {[import("../modals/parts.js").Tone, string]} */
export function statusOf(s, online = true) {
  if (!online) return ["neutral", "Offline"];
  if (["quiet", "unseen"].includes(s.mark) && s.agent?.activity.after === "finished") return s.unseen ? ["accent", "Finished"] : ["neutral", "Done"];
  return MARKS[s.mark === "quiet" && s.unseen ? "unseen" : s.mark];
}
export const markOf = (s, online = true) => online && (needsUser(s) || isWorking(s)) ? statusOf(s) : null;

/** The status in a sentence, for the menu of a session. */
const REASONS = {
  Offline: "Its machine is offline",
  Waiting: "It waits for your answer",
  Error: "It stopped with an error",
  Question: "It asked you something",
  Running: "It is at work",
  Finished: "It finished, and you have not looked yet",
  Unread: "It has something new",
  Exited: "Its agent has exited",
  Done: "It is done",
  Idle: "Nothing is running in it",
};
export const reasonOf = (s, online = true) => REASONS[statusOf(s, online)[1]];

/** Each project, under its own machine-qualified id. */
export function placesOf(projects = {}, docks = []) {
  const byId = new Map(docks.map((dock) => [dock.project, dock]));
  return new Map(Object.values(projects).map((project) => {
    const dock = byId.get(project.project);
    return [project.project, { project, dock, name: dock?.name ?? project.name }];
  }));
}

/** The open sessions the filters leave. Last known activity offline is no wait and no work. */
export function shownSessions({ open, places, machines, online, query, running, waiting, pinned: only, hidden }) {
  return open.filter((s) =>
    (!s.hidden || hidden || isUrgent(s, online(s))) && (!only || pinned(s)) &&
    (!(running || waiting) || (online(s) && ((running && isWorking(s)) || (waiting && isWaiting(s))))) &&
    matches(query, titleOf(s), places.get(s.project)?.name ?? "Chats", s.folder, machines.get(machineOf(s.session))?.name, harness(s)[1], statusOf(s, online(s))[1]));
}

/** What a list can be narrowed to, in the words of its filter. @type {[("attention" | "running" | "waiting" | "pinned"), string][]} */
export const FILTERS = [["attention", "Needs you"], ["running", "Running"], ["waiting", "Waiting"], ["pinned", "Pinned"]];
export const NO_FILTER = Object.freeze({ attention: false, running: false, waiting: false, pinned: false, hidden: false });
export const isNarrowed = (filter) => FILTERS.some(([id]) => filter[id]);

/** What a filter is set to, in short; nothing while it leaves everything. */
export function filterLabel(filter) {
  const on = [...FILTERS.filter(([id]) => filter[id]).map(([, label]) => label), ...(filter.hidden ? ["Hidden too"] : [])];
  return on.length > 1 ? `${on[0]} +${on.length - 1}` : (on[0] ?? "");
}

export const KINDS = [["sessions", "Sessions"], ["chats", "Chats"], ["docks", "Dry Docks"]];

/** Each remote id includes its machine. An unowned session with only files isn't a chat. */
export function machineTree({ open, places, machines, host }) {
  const all = [{ machine: "", name: host, state: "here" }, ...machines.values()];
  const tree = new Map(all.map((machine) => [machine.machine, { machine, prefix: machine.machine ? `m${machine.machine}-` : "", kinds: { sessions: [], chats: [], docks: [] } }]));
  for (const s of open) {
    const kind = !s.project && s.main ? "chats" : places.get(s.project)?.dock || places.get(s.project)?.project.dock ? "docks" : "sessions";
    tree.get(machineOf(s.session))?.kinds[kind].push(s);
  }
  return [...tree.values()];
}

const tier = (s, online = true) => !online ? 4 : needsUser(s, online) ? 1 : s.unseen || s.mark === "unseen" ? 2 : isWorking(s) ? 3 : 4;
const byPin = (a, b) => (a.pinned ?? Infinity) - (b.pinned ?? Infinity);
/**
 * Prefer the core's ranks. Search also sees rows its list filters left out.
 * @param {readonly SessionRow[]} rows
 * @param {string} by
 * @param {readonly string[]} [order]
 * @param {(s: SessionRow) => boolean} [online]
 */
export function ranked(rows, by, order = [], online = () => true) {
  const rank = new Map(order.map((id, i) => [id, i]));
  const byRank = (s) => rank.get(s.session) ?? Infinity;
  const recent = (a, b) => (b.used ?? b.created) - (a.used ?? a.created);
  const sort = { name: (a, b) => titleOf(a).localeCompare(titleOf(b)), created: (a, b) => b.created - a.created, attention: (a, b) => tier(a, online(a)) - tier(b, online(b)) || recent(a, b) }[by] ?? recent;
  return rows.toSorted((a, b) => byRank(a) - byRank(b) || sort(a, b));
}

/** What needs the user, in order. */
const TIERS = [["needs", "Needs you"], ["finished", "Finished"], ["working", "Working"], ["idle", "Idle"]];
/** @typedef {{ key: string, title: string, rows: SessionRow[], project?: ProjectRow }} Group */

/**
 * The sessions of one machine in their groups: by what needs the user, or the pinned and then the others, by
 * their project or in one group. `project`: whose heading it is, to act on.
 * @param {readonly SessionRow[]} rows
 * @param {{ attention: boolean, sort: string, grouped: boolean, places: ReturnType<typeof placesOf>, prefix: string, v: import("../../lib/store.js").PanelViews, online?: (s: SessionRow) => boolean }} how
 * @returns {Group[]}
 */
export function groupsOf(rows, { attention, sort, grouped, places, prefix, v, online = () => true }) {
  const some = (groups) => groups.filter((group) => group.rows.length > 0);
  if (attention) {
    const all = ranked(rows, "attention", v.navigation?.attention, online);
    return some(TIERS.map(([key, title], i) => ({ key: prefix + key, title, rows: all.filter((s) => tier(s, online(s)) === i + 1) })));
  }
  const groups = new Map();
  for (const s of ranked(rows.filter((s) => !pinned(s)), sort, v.navigation?.open, online)) {
    const place = places.get(s.project);
    const [key, title, project] = grouped ? [`project-${s.project}`, place?.name ?? "Project", place?.project] : ["active", "Active"];
    if (!groups.has(key)) groups.set(key, { key: prefix + key, title, rows: [], project });
    groups.get(key).rows.push(s);
  }
  return some([{ key: `${prefix}pinned`, title: "Pinned", rows: rows.filter(pinned).sort(byPin) }, ...groups.values()]);
}

// ---- saved sessions ----

export function savedSessions(saved, { places, query, pinned: only, hidden, sort = "recent" }) {
  const order = { name: (a, b) => titleOf(a).localeCompare(titleOf(b)), created: (a, b) => (b.created ?? 0) - (a.created ?? 0) }[sort] ?? ((a, b) => b.changed - a.changed);
  return saved.filter((s) => (hidden || !s.hidden) && (!only || pinned(s)) && matches(query, titleOf(s), places.get(s.project)?.name, harness(s)[1])).sort((a, b) => byPin(a, b) || order(a, b));
}

// ---- projects ----

export const projectCount = (places, hidden = false) => [...places.values()].filter(({ project }) => hidden || !(project.hidden || project.temporary)).length;

export function projectRows({ places, open, query, hidden, sort, v, online }) {
  const rows = new Map();
  for (const { project, dock, name } of places.values()) {
    if (!hidden && project.hidden || !matches(query, name, project.folder, project.branch)) continue;
    rows.set(project.project, { project, dock, name, sessions: [], needs: 0 });
  }
  for (const s of open) {
    const row = rows.get(s.project);
    if (!row || (s.hidden && !hidden && !isUrgent(s, online(s)))) continue;
    row.sessions.push(s);
    if (needsUser(s, online(s))) row.needs++;
  }
  const rank = new Map((v.navigation?.projects ?? v.workspaces?.order ?? []).map((id, i) => [id, i]));
  const byRank = (row) => rank.get(row.project.project) ?? Infinity;
  const recent = (a, b) => (b.project.used ?? 0) - (a.project.used ?? 0);
  const order = { name: (a, b) => a.name.localeCompare(b.name), created: (a, b) => (b.project.created ?? 0) - (a.project.created ?? 0), attention: (a, b) => b.needs - a.needs || recent(a, b) }[sort] ?? recent;
  return [...rows.values()].filter((row) => hidden || query || !row.project.temporary || row.sessions.length).sort((a, b) => byPin(a.project, b.project) || byRank(a) - byRank(b) || order(a, b));
}

/** @param {WorktreeRow} checkout */
export const branchOf = ({ git }) => git?.branch ?? (git?.bare ? "bare" : git?.commit ? `detached ${git.commit.slice(0, 7)}` : git ? "detached" : "Checkout");

/** What there is to say of a checkout besides its branch: `3 changed`, `↑2 ↓1`. */
export function gitNotes(checkout) {
  const { dirty, ahead, behind } = checkout;
  const apart = [ahead > 0 && `↑${ahead}`, behind > 0 && `↓${behind}`].filter(Boolean).join(" ");
  return [dirty > 0 && `${dirty} changed`, apart].filter(Boolean);
}

// ---- machines ----

/** A repair replaces a key, so it goes through the same question as Machines. */
const MACHINE_ACTIONS = {
  offline: ["Connect", "plug", "machine.connect"], stale: ["Connect", "plug", "machine.connect"], refused: ["Try again", "refresh-cw", "machine.connect"],
  needs_login: ["Log in…", "log-in", "machine.repair"], not_installed: ["Install…", "download", "machine.repair"],
  needs_update: ["Update", "download", "machine.update"], updating: ["Cancel", "circle-x", "machine.update"],
};
export const machineAction = ({ state }) => MACHINE_ACTIONS[state];
/** @returns {"success" | "info" | "neutral" | "warning" | "danger"} */
export const machineTone = ({ state }) => ({ here: "success", online: "success", connecting: "info", reconnecting: "info", updating: "info", offline: "neutral", refused: "danger" })[state] ?? "warning";

/** What is typed to open a machine's page, `3000/docs`: its port and path. `null`: it is none. */
export function pageOf(typed) {
  const [, digits, path = ""] = /^:?(\d{1,5})([/?#].*)?$/.exec(typed.trim()) ?? [];
  const port = Number(digits);
  return port >= 1 && port <= 65535 ? { port, path } : null;
}
