// What the agent sidebar shows of the store, as plain functions of it: which rows, their words and tones.
// Field names are those of src/core/ui_view*.odin.

const HARNESSES = { pi: "pi", claude: "Claude Code", codex: "Codex", agy: "Antigravity", copilot: "Copilot" };
const HARNESS_ICONS = { pi: "pi", claude: "claude", codex: "codex", agy: "antigravity", copilot: "copilot" };
export const harnessName = (id) => HARNESSES[id] ?? (id || "Agent");
export const harnessIcon = (id) => HARNESS_ICONS[id] ?? "terminal";

const NONE = Object.freeze([]);
const capital = (word) => (word ? word[0].toUpperCase() + word.slice(1) : "");
const find = (rows, id, key = "id") => (id ? rows?.find((row) => row[key] === id) : undefined);

// ---- the session ----

/** The session on screen: Atlas's own while Atlas is over another one. */
export const currentSession = (s) => (s.desk.atlas_focus && !s.desk.home_open ? s.sessions.home : (s.desk.current_session ?? s.sessions.current)) ?? 0;

/** What the sidebar needs of the session on screen in one flat record, for `shallow`; null without one. */
export function sessionOf(s) {
  const id = currentSession(s);
  const row = find(s.sessions.open, id);
  if (!row) return null;
  const machine = find(s.workspaces.machines, row.machine, "no");
  return {
    dock: find(s.workspaces.docks, row.project, "project"),
    tab: (s.desk.current_session === id && s.desk.active_tab) || row.active_tab || 0,
    machine: row.machine ? machine?.name || `Machine ${row.machine}` : "",
    offline: row.machine > 0 && machine?.status === "offline",
    handoff: row.handoff,
  };
}

/** The active tab of the session on screen. */
function activeTab(s) {
  const id = currentSession(s);
  const row = find(s.sessions.open, id);
  return find(s.tabs?.items, (s.desk.current_session === id && s.desk.active_tab) || row?.active_tab);
}

const DOCUMENTS = new Set(["editor", "markdown"]);

/** The document in front, of the session's files; null while there is none: over the changes the agents' work stays. Flat, for `shallow`. */
export function docOf(s) {
  const tab = activeTab(s);
  if (!DOCUMENTS.has(tab?.kind)) return null;
  const docs = (s.tabs?.items ?? NONE).filter((one) => one.session === tab.session && DOCUMENTS.has(one.kind) && one.set === tab.set);
  return { id: tab.id, kind: tab.kind, own: tab.set !== "ide", name: tab.title || "Untitled", dirty: tab.dirty === true, open: docs.length, unsaved: docs.filter((one) => one.dirty).length };
}

/** The tools that are on for the project of the document in front. */
export const toolsOf = (s) => (docOf(s) ? (s.tools?.catalog?.items ?? NONE).filter((tool) => tool.here?.on) : NONE);

/** @typedef {"neutral" | "accent" | "success" | "warning" | "danger" | "info"} Tone */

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

/** pi and Claude write the totals in the heading. One ticked line may stand for many earlier tasks. */
export function todosOf(panel) {
  const entries = entriesOf(panel);
  const open = entries.filter(({ row }) => !isDone(row) && !row.text?.startsWith("✓ "));
  const heading = panel.rows?.find((row) => row.head)?.text ?? "";
  const counts = /^Todos (\d+)\/(\d+)$/.exec(heading);
  if (counts && Number.isSafeInteger(+counts[2]) && +counts[1] <= +counts[2]) {
    return { entries, open, done: +counts[1], total: +counts[2] };
  }
  return { entries, open, done: entries.length - open.length, total: entries.length };
}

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
      // Background shells can move when another one starts. Their replies belong to the shell, not its position.
      last = { key: row.id ? `${panel.id}:shell:${row.id}` : `${panel.id}:${i}:`, row, notes: [], lines: [] };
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
