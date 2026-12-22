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

/** The active tab of the session on screen. */
export function activeTab(s) {
  const id = currentSession(s);
  const row = find(s.sessions.open, id);
  return find(s.tabs?.items, (s.desk.current_session === id && s.desk.active_tab) || row?.active_tab);
}

const DOCUMENTS = { editor: "file-text", markdown: "book-open", changes: "replace" };

/**
 * What the header says, whatever tab of the inspector is shown: what is in front, what it is doing, and
 * how many other sessions wait for the user. Flat, for `shallow`.
 */
export function headOf(s) {
  const id = currentSession(s);
  const row = find(s.sessions.open, id);
  const tab = activeTab(s);
  const agent = tab && (s.agents?.items ?? NONE).find((one) => one.tab === tab.id);
  const count = s.attention?.needing_you ?? s.attention?.waiting ?? 0;
  const others = Math.max(0, count - (row && (row.waiting || row.error || row.question) ? 1 : 0));
  /** @param {string} icon @param {string[]} words @param {[Tone, string]} [status] */
  const says = (icon, words, status = ["neutral", ""]) => ({ icon, title: words.filter(Boolean).join(" · "), tone: status[0], status: status[1], others });
  const machine = row?.machine ? find(s.workspaces.machines, row.machine, "no") : null;
  if (machine?.status === "offline") return says(harnessIcon(row.harness || row.agent), [tab?.title || row.title, machine.name], ["neutral", "Offline"]);
  if (row?.home || s.desk.home_open) return says("bot", ["Atlas"], agent && statusOf({ ...agent, unseen: tab.unseen }));
  if (agent) {
    const harness = harnessName(agent.harness);
    const named = tab.title && tab.title.toLowerCase() !== harness.toLowerCase() ? tab.title : "";
    return says(harnessIcon(agent.harness), [named, harness, agent.model], statusOf({ ...agent, waiting: agent.waiting || tab.waiting, question: agent.question || tab.question, unseen: tab.unseen, done: tab.done }));
  }
  if (DOCUMENTS[tab?.kind]) return says(DOCUMENTS[tab.kind], [tab.kind === "changes" ? "Changes" : "Document"], tab.dirty ? ["accent", "Modified"] : undefined);
  if (tab?.kind === "shell") return says("terminal", ["Shell", tab.title], [tab.status === "running" ? "success" : "neutral", processName(tab.status)]);
  const dock = row && find(s.workspaces.docks, row.project, "project");
  if (dock) return says("dry-dock", ["Dry Dock", dock.name]);
  return says(row ? "layout-dashboard" : "panel-right", [row ? tab?.title || row.title || "Session details" : "Inspector"]);
}

/** The document in front, of the session's files; null while there is none. Flat, for `shallow`. */
export function docOf(s) {
  const tab = activeTab(s);
  if (!DOCUMENTS[tab?.kind]) return null;
  const docs = (s.tabs?.items ?? NONE).filter((one) => one.session === tab.session && (one.kind === "editor" || one.kind === "markdown") && one.set === tab.set);
  const change = tab.kind === "changes" ? s.files?.changes?.files?.find((file) => file.selected)?.path || "Select a changed file" : "";
  return { id: tab.id, kind: tab.kind, own: tab.set !== "ide", name: change || tab.title || "Untitled", dirty: tab.dirty === true, open: docs.length, unsaved: docs.filter((one) => one.dirty).length };
}

/** The headings, or the symbols, of the document in front. */
export const outlineOf = (s) => (docOf(s) ? (s.files?.outline_symbols ?? NONE) : NONE);

/** The tools that are on for the project of the document in front. */
export const toolsOf = (s) => (docOf(s) ? (s.tools?.catalog?.items ?? NONE).filter((tool) => tool.here?.on) : NONE);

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
  return row.done || row.state === "done" ? ["success", "Done"] : ["neutral", "Idle"];
}

const PROCESS = { running: "Running", exited: "Stopped", not_started: "Not started" };
export const processName = (status) => PROCESS[status] ?? "";

/** The agents of the session on screen, with their action items and panels. */
export const agentsOf = (s) => (s.agents?.items ?? NONE).filter((agent) => agent.session === currentSession(s));

/** Those whose panels are shown: the one in front alone, or all of them while a shell is in front. */
export const inFront = (agents, tab) => {
  const active = agents.filter((agent) => agent.tab === tab);
  return active.length > 0 ? active : agents;
};

/** What an agent's panel is called: the core's ids, else its own title. */
const PANELS = { subagents: "Crew", crew: "Crew", todos: "Todos", todo: "Todos", background: "Background shells", shells: "Background shells" };
export const panelTitle = (panel) => PANELS[panel.id] ?? (panel.title || panel.id);
/** @returns {"todos" | "crew" | "shells" | "other"} */
export const panelKind = (panel) => (/** @type {any} */ ({ Todos: "todos", Crew: "crew", "Background shells": "shells" })[PANELS[panel.id]] ?? "other");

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

/** A number of tokens as the chips write it: 950, 12k, 1.2M. */
const count = (n) => (n >= 1e6 ? `${(n / 1e6).toFixed(1).replace(/\.0$/, "")}M` : n >= 1e3 ? `${Math.round(n / 1e3)}k` : String(n));

const tokensOf = (row) => [[row.tokens_in, "in"], [row.tokens_out, "out"], [row.tokens_cache, "cached"]].filter(([n]) => n > 0).map(([n, what]) => `${count(n)} ${what}`).join(" · ");
const exitOf = (row) => (row.exit_code === undefined ? "" : String(row.exit_code));

/** What is known of a row besides its line: names and values, only those there are. */
export function factsOf(row) {
  const context = row.context_tokens > 0 ? count(row.context_tokens) + (row.context_limit > 0 ? ` of ${count(row.context_limit)}` : "") : "";
  const facts = [
    ["Details", (row.chips ?? NONE).join(" · ")], ["Thinking", row.thinking], ["Context", context], ["Tokens", tokensOf(row)], ["Cost", row.cost],
    ["Skills", (row.skills ?? NONE).join(", ")], ["Started", row.started_at], ["Folder", row.cwd], ["Exit code", exitOf(row)],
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

// ---- the crew ----

/** A run's time as its panel writes it: pi "45s", "12m05s"; Claude Code "1m 05s", "1h 02m". */
export const elapsedOf = (row) => /\d+h\s*\d+m|\d+m\s*\d+s|\b\d+s\b/.exec(row.text ?? "")?.[0] ?? "";

export const nameOf = (row) => [row.title, row.text].find((name) => name?.trim()) ?? "Worker";

/**
 * What a card calls a worker, and what kind it is: pi's "deckhand.worker · Fix the list" is told from its
 * like by the label, which a narrow card would cut off. A run with steps has no kind.
 * @returns {[string, string]}
 */
export function calledOf({ row, steps }) {
  const name = nameOf(row);
  const [, kind, label] = (steps.length === 0 && /^(\S+) · (.+)$/.exec(name)) || [];
  return label ? [label, kind.replace(/^.*\./, "")] : [name, ""];
}

/**
 * What a worker is doing, by its badge: Paused, Partial and Needs attention have the ink of a wait too.
 * @returns {[Tone, string]}
 */
export function crewState(row) {
  const badge = (row.badge ?? "").toLowerCase();
  if (badge === "running" || badge === "working") return ["info", "Working"];
  if (badge === "waiting" || badge === "waiting for you") return ["warning", "Waiting for you"];
  if (badge === "waiting on supervisor") return ["warning", row.badge];
  if (badge === "done") return ["success", "Done"];
  return [badge === "failed" ? "danger" : rowTone(row), badgeText(row)];
}

const THINKING = new Set(["off", "minimal", "low", "medium", "high", "xhigh", "max"]);
const tokens = (text) => {
  const [, n, unit] = /^(\d+\.?\d*)([kM]?)$/.exec(text) ?? [];
  return Number(n ?? 0) * (unit === "k" ? 1e3 : unit === "M" ? 1e6 : 1);
};

/**
 * What a worker's chips say. A panel sends them as labels in an order of its own, so each is read by its
 * shape; the tool in use is the one its line ends with too, and the first that is nothing else is the model.
 */
export function crewFacts(row) {
  /** @type {{ model?: string, thinking?: string, used?: string, limit?: string, ratio?: number, nested?: string, steps?: string, tools?: string, todos?: string, tool?: string, other: string[] }} */
  const facts = { other: [] };
  const tool = /·([^·]+)$/.exec((row.text ?? "").replace(/ — .*$/, ""))?.[1].trim();
  for (const [i, given] of (row.chips ?? NONE).entries()) {
    const chip = String(given?.label ?? given).trim();
    const [, used, limit] = /^(\d[\d.]*[kM]?)\s*\/\s*(\d[\d.]*[kM]?)$/.exec(chip) ?? [];
    if (chip === "") continue;
    if (THINKING.has(chip.toLowerCase()) && !facts.thinking) facts.thinking = chip;
    else if (used && tokens(limit) > 0) Object.assign(facts, { used, limit, ratio: Math.min(1, tokens(used) / tokens(limit)) });
    else if (/^\d[\d.]*[kM]? tok$/.test(chip)) facts.used = chip.split(" ")[0];
    else if (/^\+\d+ nested$/.test(chip)) facts.nested = chip.slice(1);
    else if (/^\d+ (active|steps?)$/.test(chip)) facts.steps = chip;
    else if (/^\d+ tools?$/.test(chip)) facts.tools = chip;
    else if (/^Todos \d+\/\d+$/.test(chip)) facts.todos = chip.slice(6);
    else if (chip === tool) facts.tool = chip;
    else if (i === 0) facts.model = chip;
    else facts.other.push(chip);
  }
  // Claude Code says its context and its thinking in the row's details alone
  if (!facts.used && row.context_tokens > 0) {
    facts.used = count(row.context_tokens);
    if (row.context_limit > 0) Object.assign(facts, { limit: count(row.context_limit), ratio: Math.min(1, row.context_tokens / row.context_limit) });
  }
  if (!facts.thinking && row.thinking) facts.thinking = row.thinking;
  return facts;
}

/** A context that fills up: amber from 80%, red from 95%, as the meters of Usage. */
export const fillTone = (ratio) => (ratio >= 0.95 ? "danger" : ratio >= 0.8 ? "warning" : "info");

/** The line under a worker's name. "on" is what Claude Code says of thinking: it has no level. */
export function metaOf(row) {
  const facts = crewFacts(row);
  const thinking = facts.thinking && (facts.thinking.toLowerCase() === "on" ? "thinking" : `${facts.thinking} thinking`);
  return [facts.model, thinking, facts.steps, facts.nested, facts.tools, facts.todos && `todos ${facts.todos}`, facts.used && !facts.ratio && `${facts.used} tokens`, row.cost].filter(Boolean).join(" · ");
}

/** The facts of a worker's details. */
export function crewDetails({ row, notes, steps }) {
  const facts = crewFacts(row);
  const context = facts.used && (facts.limit ? `${facts.used} of ${facts.limit} tokens · ${Math.round(facts.ratio * 100)}%` : `${facts.used} tokens`);
  const known = [
    ["Model", facts.model], ["Thinking", facts.thinking?.toLowerCase() === "on" ? "On" : facts.thinking], ["Context", context], ["Tokens", tokensOf(row)], ["Cost", row.cost],
    ["Skills", (row.skills ?? NONE).join(", ")], ["Started", row.started_at], ["Folder", row.cwd], ["Current tool", facts.tool], ["Tool calls", facts.tools], ["Todos", notes.length === 0 && facts.todos],
    ["Steps", steps.length === 0 && facts.steps], ["Nested", facts.nested], ...facts.other.map((chip) => ["Also", chip]),
  ];
  return known.filter(([, value]) => value);
}

/**
 * The runs of a Crew panel, each with its steps and the lines about it. A worker has an id or a badge; a
 * line with neither is of the one above it (the todos of Claude Code's subagents), or of the panel ("+2
 * more"). pi repeats the action that stops a whole run on every step of it: `parent_stop` marks those.
 */
export function crewOf(panel) {
  const runs = [];
  const more = [];
  const parents = [];
  let stops = false;
  for (const [i, row] of (panel.rows ?? NONE).entries()) {
    if (row.head) continue;
    const indent = row.indent ?? 0;
    const owner = indent > 0 ? (parents[indent - 1] ?? parents[0]) : undefined;
    if (!row.id && !row.badge) {
      if (owner) owner.notes.push((row.text ?? "").trim());
      else if (row.text) more.push(row.text);
      continue;
    }
    if (indent === 0) stops = (row.actions ?? NONE).some((action) => action.id === "stop-run");
    const entry = { key: `${panel.id}:${i}:${row.id ?? ""}`, row, notes: [], steps: [], parent_stop: stops && indent > 0 };
    if (owner) owner.steps.push(entry);
    else runs.push(entry);
    parents.length = indent;
    parents[indent] = entry;
  }
  return { runs, more };
}

/** "2 working · 1 waiting", or how many runs there are. */
export function crewCount(runs) {
  const tones = runs.map(({ row }) => crewState(row)[0]);
  const of = (tone, badge) => runs.filter(({ row }, i) => tones[i] === tone && badge.test(row.badge ?? "")).length;
  const [working, waiting] = [of("info", /^(running|working)$/i), of("warning", /^waiting/i)];
  return [working > 0 && `${working} working`, waiting > 0 && `${waiting} waiting`].filter(Boolean).join(" · ") || String(runs.length);
}

/** A worker is watched and stopped here; its session directs the work, so nothing is written to it. */
const CREW_ACTIONS = new Set(["open", "open-diff", "toggle-group", "stop", "stop-run", "interrupt", "kill"]);
export function crewActions({ row, steps, parent_stop }) {
  const own = (row.actions ?? NONE).filter((action) => CREW_ACTIONS.has(action.id) && !action.prompt && !(parent_stop && action.id === "stop-run"));
  // (the default of a run with steps folds them)
  return row.clickable && steps.length === 0 && !own.some((action) => action.id === "open") ? [{ id: "default", label: "Open output", prompt: "" }, ...own] : own;
}

// ---- background shells ----

/** Claude Code's mark: a task that runs, or one that ended. */
const MARK = /^([●✓]) /;

/**
 * The shells of a panel. pi sends "<id> <status>" and then the command on a row with the same id; Claude
 * Code sends "● bash · <command>" without an id. The rows that are neither are in `rest`, as entries.
 */
export function shellsOf(panel) {
  const shells = [];
  const rest = [];
  let last = null;
  for (const [i, row] of (panel.rows ?? NONE).entries()) {
    if (row.head) {
      last = null;
    } else if (row.id && row.id === last?.row.id) {
      last.lines.push((row.text ?? "").trim());
    } else {
      last = { key: `${panel.id}:${i}:${row.id ?? ""}`, row, notes: [], lines: [] };
      if (row.id || MARK.test(row.text ?? "")) shells.push(last);
      else {
        rest.push(last);
        last = null;
      }
    }
  }
  return { shells, rest };
}

/**
 * What a shell runs and how it is.
 * @returns {{ command: string, status: string, tone: Tone, runtime: string, watching: string, kind: string, notes: string[] }}
 */
export function shellFacts({ row, lines }) {
  const text = row.text ?? "";
  if (!row.id) {
    const running = MARK.exec(text)?.[1] === "●";
    const said = text.replace(MARK, "");
    const [, kind = "", command = said] = /^(.*?) · (.*)$/.exec(said) ?? [];
    return { command, kind, status: running ? "Running" : "Done", tone: running ? "info" : "success", runtime: "", watching: "", notes: [] };
  }
  const said = lines.length === 0 ? "" : text.startsWith(`${row.id} `) ? text.slice(row.id.length + 1).trim() : text;
  const ended = ["warning", "error", "success"].includes(row.tone);
  const working = !ended && !said.startsWith("wakes in") && (row.tone === "accent" || said !== "");
  const running = working && !row.badge;
  return {
    command: lines[0] || row.title || text,
    kind: "",
    status: row.badge ? badgeText(row) : running ? "Running" : capital(said),
    tone: working ? "info" : ended ? rowTone(row) : "neutral",
    runtime: running ? (/^(\d+h\s*)?(\d+m\s*)?\d+s|^\d+h\s*\d+m/.exec(said)?.[0] ?? "") : "",
    watching: running ? (/· (watching .*)$/.exec(said)?.[1] ?? "") : "",
    notes: lines.slice(1),
  };
}

/** The facts of a shell's details. */
export function shellDetails(entry) {
  const { status, runtime, watching, kind, notes } = shellFacts(entry);
  const { row } = entry;
  const known = [
    ["Status", status], ["Running for", runtime], ["Output", capital(watching)], ["Exit code", exitOf(row)], ["Started", row.started_at], ["Folder", row.cwd], ["Tool", kind], ["Shell", row.id],
    ...notes.map((note) => ["Note", note]),
  ];
  return known.filter(([, value]) => value);
}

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
