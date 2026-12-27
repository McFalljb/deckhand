// What the rail counts, read from the old core's slices: moved here as it was in the inspector's model, which is on the
// new core. It goes with T5, which puts the work area on the new one, too.

const NONE = Object.freeze([]);
const capital = (word) => (word ? word[0].toUpperCase() + word.slice(1) : "");

/** @typedef {"neutral" | "accent" | "success" | "warning" | "danger" | "info"} Tone */

/** The session on screen: Atlas's own while Atlas is over another one. */
export const currentSession = (s) => (s.desk.atlas_focus && !s.desk.home_open ? s.sessions.home : (s.desk.current_session ?? s.sessions.current)) ?? 0;

/** The agents of the session on screen, with their action items and panels. */
export const agentsOf = (s) => (s.agents?.items ?? NONE).filter((agent) => agent.session === currentSession(s));

/** Those whose panels are shown: the one in front alone, or all of them while a shell is in front. */
export const inFront = (agents, tab) => {
  const active = agents.filter((agent) => agent.tab === tab);
  return active.length > 0 ? active : agents;
};

/** What an agent's panel is called: the core's ids, else its own title. */
const PANELS = { subagents: "Crew", crew: "Crew", todos: "Todos", todo: "Todos", background: "Background shells", shells: "Background shells" };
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
