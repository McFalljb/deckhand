// What the sidebar lists, from the core's `sessions` and `workspaces` views: which rows, in which order
// and what they say. Nothing here draws or sends.

/** A harness by its name on the wire: its icon and its name. */
const HARNESSES = {
  pi: ["pi", "pi"],
  claude: ["claude", "Claude Code"],
  codex: ["codex", "Codex"],
  agy: ["antigravity", "Antigravity"],
  copilot: ["copilot", "Copilot"],
  files: ["folder", "Files"],
  browser: ["browser", "Browser"],
  terminal: ["terminal", "Terminal"],
};

/** The icon and the name of what runs in a session, open or saved. */
export const harness = (session) => HARNESSES[session.harness ?? session.agent] ?? HARNESSES.terminal;

/** The orders the core sorts by (`set_sort`): values, labels. @type {[string[], string[]]} */
export const SORTS = [["recent", "name", "created", "attention"], ["Recent", "Name", "Created", "Needs you"]];

export const titleOf = (session) => session.title || "Untitled session";

/** Whether every word is in one of the texts. */
export function matches(query, ...texts) {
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

/**
 * The open sessions the filters leave. One that waits for the user is shown though it is hidden.
 * @param {{ open: readonly any[], places: Map<number, any>, machines: Map<number, any>, query: string, machine: "all" | number, running?: boolean, waiting?: boolean, pinned?: boolean, hidden?: boolean }} given
 */
export function shownSessions({ open, places, machines, query, machine, running, waiting, pinned, hidden }) {
  return open.filter(
    (s) =>
      !s.home &&
      onMachine(s, machine) &&
      (!s.hidden || hidden || isWaiting(s) || s.error) &&
      (!pinned || s.pinned) &&
      (!(running || waiting) || (running && isWorking(s)) || (waiting && isWaiting(s))) &&
      matches(query, titleOf(s), places.get(s.project)?.name ?? "Chats", s.cwd, machines.get(s.machine)?.name, harness(s)[1], statusOf(s)[1]),
  );
}

/** By the core's own ranks, which it sends for each order. */
const ranked = (sessions, by) => [...sessions].sort((a, b) => (a.sort_order?.[by] ?? a.id) - (b.sort_order?.[by] ?? b.id));
const byPin = (a, b) => (a.pin_index ?? 0) - (b.pin_index ?? 0);

/** What needs the user, as `attention_rank` numbers it from 1. */
const TIERS = [["needs", "Needs you"], ["finished", "Finished"], ["working", "Working"], ["idle", "Idle"]];

/**
 * The sections of the session list: by what needs the user, or the pinned ones and then the others, in
 * one list or by project.
 * @returns {{ key: string, title: string, rows: any[] }[]}
 */
export function sessionSections(shown, { attention, sort, grouped, places }) {
  if (attention) {
    const all = ranked(shown, "attention");
    return TIERS.map(([key, title], i) => ({ key, title, rows: all.filter((s) => (s.attention_rank ?? 4) === i + 1) })).filter(({ rows }) => rows.length > 0);
  }
  const sections = new Map([["pinned", { key: "pinned", title: "Pinned", rows: shown.filter((s) => s.pinned).sort(byPin) }]]);
  for (const s of ranked(shown.filter((one) => !one.pinned), sort)) {
    const place = places.get(s.project);
    const [key, title] = grouped ? [`project-${place?.chats ? "chats" : s.project}`, place?.name ?? "Chats"] : place?.dock ? ["docks", "Dry Docks"] : ["active", "Active"];
    if (!sections.has(key)) sections.set(key, { key, title, rows: [] });
    sections.get(key).rows.push(s);
  }
  return [...sections.values()].filter(({ rows }) => rows.length > 0);
}

// ---- saved sessions ----

/** What a saved session is resumed and pinned by. */
export const savedId = (saved) => saved.resume_id ?? saved.id;

/** The saved sessions and chats that are not open, the pinned and then the newest first. */
export function savedSessions({ history, chats, places, query, machine, pinned, hidden }) {
  return [...history, ...chats]
    .filter((s) => {
      const place = places.get(s.project_id);
      return onMachine(place?.project ?? {}, machine) && (hidden || !s.hidden) && (!pinned || s.pinned) && matches(query, titleOf(s), place?.name, harness(s)[1]);
    })
    .sort((a, b) => Number(!!b.pinned) - Number(!!a.pinned) || (a.pinned ? byPin(a, b) : (b.updated_ts ?? 0) - (a.updated_ts ?? 0)));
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

/**
 * The projects, the pinned first, each with its open sessions and what they are up to. The core sends
 * its order only to its own picker, so `sort` is done here, over what the sessions say.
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

/** The command of a machine's one button, by the button's words (`machine_action_label`). */
const MACHINE_ACTIONS = {
  Connect: "machine_connect",
  "Try again": "machine_connect",
  "Take back": "machine_connect",
  "Log in…": "machine_login",
  "Keep running…": "machine_linger",
  "Install…": "machine_install",
  Update: "machine_install",
  Retry: "machine_install",
  Cancel: "machine_install",
};

/** @returns {import("deckhand").Command | null} */
export function machineCommand({ no, action }) {
  const type = MACHINE_ACTIONS[action];
  if (!type) return null;
  return action === "Cancel" ? { type, no, cancel: true } : { type, no };
}
