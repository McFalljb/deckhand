// What the inspector shows of the store, as plain functions of it: which rows, their words and tones.
// Field names are those of src/core/ui_view*.odin.

/** The tabs in their order: `ui.inspector_tab`, and its label. */
export const TABS = [["session", "Session"], ["peers", "Peers"], ["notifications", "Notifications"], ["mods", "Mods"]];

const HARNESSES = { pi: "pi", claude: "Claude Code", codex: "Codex", agy: "Antigravity", copilot: "Copilot" };
const HARNESS_ICONS = { pi: "pi", claude: "claude", codex: "codex", agy: "antigravity", copilot: "copilot" };
export const harnessName = (id) => HARNESSES[id] ?? (id || "Agent");
export const harnessIcon = (id) => HARNESS_ICONS[id] ?? "terminal";

const NONE = Object.freeze([]);
const capital = (word) => (word ? word[0].toUpperCase() + word.slice(1) : "");
const find = (rows, id, key = "id") => (id ? rows?.find((row) => row[key] === id) : undefined);

/** The tab that is shown; one that is not there is the first. */
export const tabOf = (s) => (TABS.some(([id]) => id === s.ui.inspector_tab) ? s.ui.inspector_tab : TABS[0][0]);

/** `select` while `tab` is shown, else nothing: what a hidden tab has never draws the panel again. */
export const on = (tab, select) => (s) => (tabOf(s) === tab ? select(s) : null);

// ---- the session ----

/** The session on screen: Atlas's own while Atlas is over another one. */
export const currentSession = (s) => (s.desk.atlas_focus && !s.desk.home_open ? s.sessions.home : (s.desk.current_session ?? s.sessions.current)) ?? 0;

/** The session on screen and its active tab in one flat record, for `shallow`; null without one. */
export function sessionOf(s) {
  const id = currentSession(s);
  const row = find(s.sessions.open, id);
  if (!row) return null;
  const tabId = (s.desk.current_session === id && s.desk.active_tab) || row.active_tab;
  const tab = find(s.tabs?.items, tabId);
  const agents = (s.agents?.items ?? NONE).filter((agent) => agent.session === id);
  const agent = find(agents, tabId, "tab") ?? agents[0];
  const harness = agent?.harness || row.harness || (row.agent === "files" ? "" : row.agent);
  const project = find(s.workspaces.items, row.project);
  const machine = find(s.workspaces.machines, row.machine, "no");
  const checkout = s.files?.worktrees?.find((one) => one.path === row.cwd);
  const changes = s.files?.changes;
  return {
    id,
    title: row.title || "Untitled session",
    home: row.home === true,
    harness,
    model: agent?.model ?? "",
    version: find(s.settings.harnesses, harness)?.version ?? "",
    project: project?.display || project?.label || "",
    dock: find(s.workspaces.docks, row.project, "project"),
    branch: checkout?.branch || (row.cwd && changes?.root === row.cwd ? changes.branch : "") || "",
    worktree: checkout ? !checkout.main : false,
    cwd: row.cwd ?? "",
    tabs: row.tabs ?? 0,
    tab: tabId ?? 0,
    tab_title: tab?.title ?? "",
    process: tab?.status ?? agent?.status ?? "",
    peer: tab?.peer_supported === true,
    muted: tab?.peer_muted === true,
    marks: Boolean(tab) && marksOf(s, id).includes(tab),
    machine: row.machine ? machine?.name || `Machine ${row.machine}` : "",
    offline: row.machine > 0 && machine?.status === "offline",
    waiting: row.waiting === true,
    question: row.question === true,
    error: row.error === true,
    working: row.working === true,
    unseen: row.unseen === true,
    done: row.done === true,
    handoff: row.handoff,
  };
}

/** The kinds of tabs that run in a terminal (`tab_is_terminal`, src/core/agent_status.odin). */
const TERMINALS = new Set(["pi", "claude", "shell"]);

/** The tabs of a session that can be marked unread: `set_unread` refuses the others, and Atlas's main tab, its first. */
function marksOf(s, session) {
  const tabs = (s.tabs?.items ?? NONE).filter((tab) => tab.session === session);
  const home = find(s.sessions.open, session)?.home === true;
  return tabs.filter((tab, i) => TERMINALS.has(tab.kind) && !(home && i === 0));
}

/** The unread tabs of the session on screen, by their ids: a session is unread while one of them is. */
export const unseenOf = (s) => marksOf(s, currentSession(s)).filter((tab) => tab.unseen).map((tab) => tab.id);

/** @typedef {"neutral" | "accent" | "success" | "warning" | "danger" | "info"} Tone */

/**
 * What a session, or an agent's tab, is doing: the strongest first.
 * @returns {[Tone, string]}
 */
export function statusOf(row) {
  if (row.process === "exited" || row.status === "exited") return ["neutral", "Stopped"];
  if (row.waiting) return ["warning", "Needs you"];
  if (row.error || row.state === "error") return ["danger", "Error"];
  if (row.working || row.state === "working") return ["info", "Working"];
  if (row.question) return ["warning", "Question"];
  if (row.unseen) return ["accent", "Finished"];
  return row.done ? ["success", "Done"] : ["neutral", "Idle"];
}

const PROCESS = { running: "Running", exited: "Stopped", not_started: "Not started" };
export const processName = (status) => PROCESS[status] ?? "";

/** The agents of the session on screen, with their action items and panels. */
export const agentsOf = (s) => (s.agents?.items ?? NONE).filter((agent) => agent.session === currentSession(s));

/** What an agent's panel is called: the core's ids, else its own title. */
const PANELS = { subagents: "Crew", crew: "Crew", todos: "Todos", todo: "Todos", background: "Background shells", shells: "Background shells" };
export const panelTitle = (panel) => PANELS[panel.id] ?? (panel.title || panel.id);
export const isTodos = (panel) => PANELS[panel.id] === "Todos";

/**
 * A panel's rows as things: its headings left out (the section has one), and a line that goes on about
 * the row before it (pi's command after its shell's id, a subagent's todos) with that row.
 */
export function entriesOf(panel) {
  const entries = [];
  for (const [i, row] of (panel.rows ?? NONE).entries()) {
    if (row.head) continue;
    const last = entries.at(-1);
    const more = last && (row.id ? row.id === last.row.id : !row.badge && (row.indent ?? 0) > (last.row.indent ?? 0));
    if (more) last.notes.push(row.text ?? "");
    else entries.push({ key: `${panel.id}:${i}:${row.id ?? ""}`, row, notes: [] });
  }
  return entries;
}

export const isDone = (row) => row.tone === "success" || (row.badge ?? "").toLowerCase() === "done";

/** @type {Record<string, Tone>} */
const ROW_TONES = { accent: "info", warning: "warning", success: "success", error: "danger" };
/** @returns {Tone} */
export const rowTone = (row) => ROW_TONES[row.tone] ?? "neutral";
export const badgeText = (row) => capital(row.badge);

const count = (n) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1e3 ? `${Math.round(n / 1e3)}k` : String(n));

/** What is known of a row besides its line: names and values, only those there are. */
export function factsOf(row) {
  const tokens = [[row.tokens_in, "in"], [row.tokens_out, "out"], [row.tokens_cache, "cached"]].filter(([n]) => n > 0).map(([n, what]) => `${count(n)} ${what}`);
  const context = row.context_tokens > 0 ? count(row.context_tokens) + (row.context_limit > 0 ? ` of ${count(row.context_limit)}` : "") : "";
  const facts = [
    ["Details", (row.chips ?? NONE).join(" · ")], ["Thinking", row.thinking], ["Context", context], ["Tokens", tokens.join(" · ")], ["Cost", row.cost],
    ["Skills", (row.skills ?? NONE).join(", ")], ["Started", row.started_at], ["Folder", row.cwd], ["Exit code", row.exit_code === undefined ? "" : String(row.exit_code)],
  ];
  return facts.filter(([, value]) => value);
}

/** A row's own actions, with the one its click has when none of them opens it. */
export function actionsOf(row) {
  const own = row.actions ?? NONE;
  return row.clickable && !own.some((action) => action.id === "open") ? [{ id: "default", label: "Open output", prompt: "" }, ...own] : own;
}

/** Those that end something. */
export const ENDS = new Set(["stop", "stop-run", "kill", "interrupt"]);

// ---- peers ----

/** The live tabs that can be written to, and any with a message held for it. */
export const peersOf = (s) => (s.tabs?.items ?? NONE).filter((tab) => tab.peer_supported || tab.peer_notices?.length > 0);

/** The messages that wait on the user or on their tab, with the tab they are for: those to approve first. */
export const noticesOf = (tabs) => tabs.flatMap((to) => (to.peer_notices ?? NONE).map((notice) => ({ notice, to }))).sort((a, b) => Number(b.notice.awaiting) - Number(a.notice.awaiting));

export const bytesText = (n) => (n >= 1024 ? `${(n / 1024).toFixed(1)} KB` : `${n ?? 0} B`);

// ---- notifications ----

/** `Notice_Kind` of src/core/notify.odin. @type {Record<string, [Tone, string]>} */
const KINDS = {
  finished: ["success", "Finished"],
  waiting: ["warning", "Needs you"],
  error: ["danger", "Error"],
  exited: ["neutral", "Exited"],
  job_finished: ["success", "Job finished"],
  job_needs_you: ["warning", "Job needs you"],
  job_failed: ["danger", "Job failed"],
};
/** @returns {[Tone, string]} */
export const kindOf = (notice) => KINDS[notice.kind] ?? ["neutral", "Notification"];

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** A moment as this Mac's clock has it, never an age: that would be wrong a minute later. */
export function clock(seconds, now = new Date()) {
  if (!seconds) return "";
  const at = new Date(seconds * 1000);
  const time = `${String(at.getHours()).padStart(2, "0")}:${String(at.getMinutes()).padStart(2, "0")}`;
  return at.toDateString() === now.toDateString() ? time : `${MONTHS[at.getMonth()]} ${at.getDate()}, ${time}`;
}

// ---- mods ----

/** The panes of the running mods that go beside the work. One made to be a tab or a dialog is not for here. */
export const panesOf = (mods) =>
  mods.flatMap((mod) => (mod.contributes?.panes ?? NONE).filter((pane) => pane.kind === "gpui" && pane.placement !== "tab" && pane.placement !== "modal").map((pane) => ({ mod: mod.id, pane: pane.id, title: pane.title || pane.id })));
