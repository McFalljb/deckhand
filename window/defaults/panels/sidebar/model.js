// What the sidebar lists, from the core's `sessions` and `workspaces` views: which rows, in which order
// and what they say. Nothing here draws or sends.

/**
 * A harness by its name on the wire: its icon, its name and its ink. No agent has the inks of a warning
 * or of a failure, which are for what needs the user.
 * @type {Record<string, [string, string, "accent" | "info" | "success" | "link" | "primary" | "secondary"]>}
 */
const HARNESSES = {
  pi: ["pi", "pi", "info"],
  claude: ["claude", "Claude Code", "accent"],
  codex: ["codex", "Codex", "success"],
  agy: ["antigravity", "Antigravity", "link"],
  copilot: ["copilot", "Copilot", "primary"],
  files: ["folder", "Files", "secondary"],
  browser: ["browser", "Browser", "secondary"],
  terminal: ["terminal", "Terminal", "secondary"],
};

/** The icon, the name and the ink of what runs in a session, open or saved. */
export const harness = (session) => HARNESSES[session.harness ?? session.agent] ?? HARNESSES.terminal;

/** The orders the core sorts by (`set_sort`): values, labels. @type {[string[], string[]]} */
export const SORTS = [["recent", "name", "created", "attention"], ["Recent", "Name", "Created", "Needs you"]];

export const titleOf = (session) => session.title || "Untitled session";

/** Whether every word is in one of the texts. */
export function matches(query, ...texts) {
  if (!query) return true;
  const text = texts.filter(Boolean).join("\n").toLowerCase();
  return query.toLowerCase().split(/\s+/).every((word) => text.includes(word));
}

// ---- open sessions ----

/** `quick` counts some questions as waits; a question alone is none. */
export const isWaiting = (s) => !!s.waiting || (s.quick === "waiting" && !s.question);
export const isWorking = (s) => !isWaiting(s) && (!!s.working || s.quick === "running");

/**
 * What a session's pill says, the most urgent first.
 * @returns {["neutral" | "accent" | "success" | "warning" | "danger" | "info", string]}
 */
export function statusOf(s, online = true) {
  if (!online) return ["neutral", "Offline"];
  if (isWaiting(s)) return ["warning", "Waiting"];
  if (s.error) return ["danger", "Error"];
  if (s.question) return ["info", "Question"];
  if (isWorking(s)) return ["success", "Running"];
  if (s.unseen) return ["accent", s.done ? "Finished" : "Unread"];
  if (s.quick === "exited") return ["neutral", "Exited"];
  return ["neutral", s.done ? "Done" : "Idle"];
}

/** What a row is marked with: only what waits for the user, runs or went wrong. An idle or a finished one says nothing. */
const MARKED = new Set(["Waiting", "Error", "Question", "Running"]);
export function markOf(s, online = true) {
  const status = statusOf(s, online);
  return MARKED.has(status[1]) ? status : null;
}

/** A session's number, for the ids of its buttons: each machine counts its own. */
export const sessionKey = ({ machine, id }) => (machine ? `m${machine}-${id}` : String(id));

/** Whether a row has the `!`: it waits for the user, or asked something. */
export const isAsking = (s, online = true) => online && (isWaiting(s) || !!s.question);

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

/** Whose projects the lists are of: `all`, or a machine's number (0 is this one). */
const onMachine = (row, machine) => machine === "all" || (row.machine ?? 0) === machine;

/** A project's name, as the core tells two of the same name apart. */
export const projectName = (project) => project.name || project.display || project.label?.split("/").findLast(Boolean) || "Project";

/**
 * Projects by id, each with its name, whether it is Chats, and its Dry Dock.
 * @param {readonly any[]} [items]
 * @param {readonly any[]} [docks]
 * @returns {Map<number, any>}
 */
export function placesOf(items = [], docks = []) {
  const dockOf = new Map(docks.filter((dock) => dock.project > 0).map((dock) => [dock.project, dock]));
  return new Map(
    items.map((project) => {
      const [chats, dock] = [project.group === "chats", dockOf.get(project.id)];
      return [project.id, { project, chats, dock, name: chats ? "Chats" : (dock?.name ?? projectName(project)) }];
    }),
  );
}

/** Whether a session is shown though it is hidden: it waits for the user, or failed. */
export const isUrgent = (s, online = true) => online && (isWaiting(s) || !!s.error);

/**
 * The open sessions the filters leave. What was last heard of one that is not `online` is no wait and no work.
 * @param {{ open: readonly any[], places: Map<number, any>, machines: Map<number, any>, enabled: boolean, online: (s: any) => boolean, query: string, running?: boolean, waiting?: boolean, pinned?: boolean, hidden?: boolean }} given
 */
export function shownSessions({ open, places, machines, enabled, online, query, running, waiting, pinned, hidden }) {
  return open.filter(
    (s) =>
      !s.home &&
      (enabled || !s.machine) &&
      (!s.hidden || hidden || isUrgent(s, online(s))) &&
      (!pinned || s.pinned) &&
      (!(running || waiting) || (online(s) && ((running && isWorking(s)) || (waiting && isWaiting(s))))) &&
      matches(query, titleOf(s), places.get(s.project)?.name ?? "Chats", s.cwd, machines.get(s.machine)?.name, harness(s)[1], statusOf(s, online(s))[1]),
  );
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

/** Whether the user is what a session waits for: the first of the core's ranks. */
export const needsUser = (s, online = true) => online && (s.attention_rank ? s.attention_rank === 1 : isAsking(s) || !!s.error);

/** The sections of a machine, in their order: a key, and its name. */
export const KINDS = [["sessions", "Sessions"], ["chats", "Chats"], ["docks", "Dry Docks"]];

/** Which of them a session is in. One outside of any project is a chat. */
function kindOf(s, places) {
  const place = places.get(s.project);
  return !place || place.chats ? "chats" : place.dock ? "docks" : "sessions";
}

/**
 * The open sessions as a tree: this Mac and then each other machine, with its sessions by their kind.
 * @param {{ open: readonly any[], places: Map<number, any>, machines: Map<number, any>, host: string }} given
 * @returns {{ machine: any, prefix: string, kinds: Record<string, any[]> }[]} `prefix`: what the keys of its parts start with, none for this Mac
 */
export function machineTree({ open, places, machines, host }) {
  const all = [{ no: 0, name: host, label: "This Mac", status: "online" }, ...machines.values()];
  const tree = new Map(all.map((machine) => [machine.no, { machine, prefix: machine.no ? `m${machine.no}-` : "", kinds: { sessions: [], chats: [], docks: [] } }]));
  for (const s of open) if (!s.home) tree.get(s.machine ?? 0)?.kinds[kindOf(s, places)].push(s);
  return [...tree.values()];
}

/** By the core's own ranks, which it sends for each order. */
export const ranked = (sessions, by) => [...sessions].sort((a, b) => (a.sort_order?.[by] ?? a.id) - (b.sort_order?.[by] ?? b.id));
const byPin = (a, b) => (a.pin_index ?? 0) - (b.pin_index ?? 0);

/** What needs the user, as `attention_rank` numbers it from 1. */
const TIERS = [["needs", "Needs you"], ["finished", "Finished"], ["working", "Working"], ["idle", "Idle"]];
/** @typedef {{ key: string, title: string, rows: any[], project?: any }} Group */

/**
 * The sessions of one machine in their groups: by what needs the user, or the pinned and then the others, by
 * their project or in one group. `project`: whose heading it is, to act on.
 * @param {readonly any[]} rows
 * @param {{ attention: boolean, sort: string, grouped: boolean, places: Map<number, any>, prefix: string }} how
 * @returns {Group[]}
 */
export function groupsOf(rows, { attention, sort, grouped, places, prefix }) {
  const some = (groups) => groups.filter((group) => group.rows.length > 0);
  if (attention) {
    const all = ranked(rows, "attention");
    return some(TIERS.map(([key, title], i) => ({ key: prefix + key, title, rows: all.filter((s) => (s.attention_rank ?? 4) === i + 1) })));
  }
  const groups = new Map();
  for (const s of ranked(rows.filter((s) => !s.pinned), sort)) {
    const place = places.get(s.project);
    const [key, title, project] = grouped ? [`project-${s.project}`, place?.name ?? "Project", place?.project] : ["active", "Active"];
    if (!groups.has(key)) groups.set(key, { key: prefix + key, title, rows: [], project });
    groups.get(key).rows.push(s);
  }
  return some([{ key: `${prefix}pinned`, title: "Pinned", rows: rows.filter((s) => s.pinned).sort(byPin) }, ...groups.values()]);
}

// ---- saved sessions ----

/** What a saved session is resumed and pinned by. */
export const savedId = (saved) => saved.resume_id ?? saved.id;

/** Saved sessions or chats that match the filters, without sorting (for folded counts). */
export function matchingSaved(saved, { places, query, pinned, hidden }) {
  return saved.filter((s) => (hidden || !s.hidden) && (!pinned || s.pinned) && matches(query, titleOf(s), places.get(s.project_id)?.name, harness(s)[1]));
}

/** Saved sessions or chats that are not open: the pinned first, and then in the order `sort`, else the newest. */
export function savedSessions(saved, { places, query, pinned, hidden, sort = "recent" }) {
  const order = {
    name: (a, b) => titleOf(a).toLowerCase().localeCompare(titleOf(b).toLowerCase()),
    created: (a, b) => (b.created ?? "").localeCompare(a.created ?? ""),
  }[sort] ?? ((a, b) => (b.updated_ts ?? 0) - (a.updated_ts ?? 0));
  return matchingSaved(saved, { places, query, pinned, hidden })
    .sort((a, b) => Number(!!b.pinned) - Number(!!a.pinned) || (a.pinned ? byPin(a, b) : order(a, b)));
}

/** How long ago, in the one unit that says it. */
export function ago(seconds, now = Date.now() / 1000) {
  if (!seconds) return "";
  const minutes = Math.floor(Math.max(0, now - seconds) / 60);
  if (minutes < 1) return "now";
  if (minutes < 60) return `${minutes}m`;
  if (minutes < 60 * 24) return `${Math.floor(minutes / 60)}h`;
  return `${Math.floor(minutes / 60 / 24)}d`;
}

// ---- projects ----

/** Whether a project is in the list. Tidying takes one out of it, but not out of a search. */
function listed(project, searching, hidden) {
  if (project.group === "chats" || project.kind === "chat") return false;
  if (hidden) return true;
  return searching ? !project.hidden : (project.listed ?? !(project.hidden || project.tidied));
}

/** How many listed non-chat projects exist in `places`, without sorting them. */
export function projectCount(places, hidden = false) {
  let n = 0;
  for (const { project, chats } of places.values()) {
    if (!chats && listed(project, false, hidden)) n++;
  }
  return n;
}

/**
 * The projects, the pinned first, each with its open sessions and what they are up to. While its focus is on
 * the Projects dialog the core sends its own order (`rank`), which knows every saved session; else `sort` is
 * done here, over what the sessions say.
 */
export function projectRows({ places, open, history, query, machine, hidden, sort }) {
  const rows = [];
  const byId = new Map();
  for (const { project, chats, dock, name } of places.values()) {
    if (chats || !listed(project, query !== "", hidden) || !onMachine(project, machine) || !matches(query, name, project.label, project.cwd)) continue;
    const row = { project, dock, name, sessions: [], needs: 0, recent: 0 };
    rows.push(row);
    byId.set(project.id, row);
  }
  for (const s of open) {
    const row = !s.home && byId.get(s.project);
    if (!row) continue;
    row.sessions.push(s);
    if (s.attention_rank === 1) row.needs++;
    row.recent = Math.max(row.recent, s.shown_at ?? 0);
  }
  for (const s of history) {
    const row = byId.get(s.project_id);
    if (row) row.recent = Math.max(row.recent, s.updated_ts ?? 0);
  }
  const rank = (row) => Math.min(5, ...row.sessions.map((s) => s.attention_rank ?? 4));
  const recent = (a, b) => b.recent - a.recent;
  const order = {
    name: (a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()),
    created: (a, b) => b.project.id - a.project.id,
    attention: (a, b) => rank(a) - rank(b) || recent(a, b),
  }[sort] ?? recent;
  if (rows.some(({ project }) => project.rank > 0)) return rows.sort((a, b) => (a.project.rank || Infinity) - (b.project.rank || Infinity) || recent(a, b));
  return rows.sort((a, b) => Number(!!b.project.pinned) - Number(!!a.project.pinned) || (a.project.pinned ? byPin(a.project, b.project) : order(a, b)));
}

/** What a checkout has on. */
export const branchOf = (checkout) => checkout.branch || (checkout.bare ? "bare" : checkout.head ? `detached ${checkout.head.slice(0, 7)}` : "detached");

/** What there is to say of a checkout besides its branch: `3 changed`, `↑2 ↓1`. */
export function gitNotes(checkout) {
  const { dirty, ahead, behind } = checkout;
  const apart = [ahead > 0 && `↑${ahead}`, behind > 0 && `↓${behind}`].filter(Boolean).join(" ");
  return [dirty > 0 && `${dirty} changed`, apart].filter(Boolean);
}

// ---- machines ----

/** What a machine's one button does, by the core's words for it (`machine_action_label`): its command, and its icon. */
const MACHINE_ACTIONS = {
  Connect: { type: "machine_connect", icon: "plug" },
  "Try again": { type: "machine_connect", icon: "refresh-cw" },
  "Take back": { type: "machine_connect", icon: "undo-2" },
  "Log in…": { type: "machine_login", icon: "log-in" },
  "Keep running…": { type: "machine_linger", icon: "play" },
  "Install…": { type: "machine_install", icon: "download" },
  Update: { type: "machine_install", icon: "download" },
  Retry: { type: "machine_install", icon: "refresh-cw" },
  Cancel: { type: "machine_install", icon: "circle-x" },
};

/** @returns {import("deckhand").Command | null} */
export function machineCommand({ no, action }) {
  const type = MACHINE_ACTIONS[action]?.type;
  if (!type) return null;
  return action === "Cancel" ? { type, no, cancel: true } : { type, no };
}

/** The icon of that button. */
export const machineIcon = ({ action }) => MACHINE_ACTIONS[action]?.icon ?? "refresh-cw";

/** The tone of a machine's state. @returns {"success" | "info" | "neutral" | "warning" | "danger"} */
export function machineTone({ status, action }) {
  if (action === "Retry") return "danger";
  if (action === "Cancel") return "info"; // it is being installed or updated
  return { online: "success", connecting: "info", offline: "neutral", taken: "neutral" }[status] ?? "warning";
}

/** What is typed to open a machine's page, `3000/docs`: its port and path. `null`: it is none. */
export function pageOf(typed) {
  const [, digits, path = ""] = /^:?(\d{1,5})([/?#].*)?$/.exec(typed.trim()) ?? [];
  const port = Number(digits);
  return port >= 1 && port <= 65535 ? { port, path } : null;
}
