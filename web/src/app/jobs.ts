// The Jobs tab's rules (src/ui_jobs.odin, src/core/jobs_owner.odin): the owner groups as the
// core's rows name them (Job_Row.owner, owner_name), the limits and safety stops
// (settings.job_limits: their labels, texts and preset values), why Run now is off, and a job's
// runs as job_runs answers them. Pure: Jobs.tsx and JobSheet.tsx draw from these.

export interface JobRow {
  id: string;
  name: string;
  path: string;
  project: string; // for_project as written
  folder: string;
  schedule: string;
  enabled: boolean;
  paused: boolean;
  paused_why: string;
  running: boolean;
  queued: boolean;
  err: string;
  warnings: string[];
  next_due: number;
  last_at: number;
  last_status: string;
  last_headline: string;
  last_run: string;
  unread: number;
  recent: string[];
  needs_you: string[];
  opened: OpenedLink[]; // the sessions its last run opened (this Mac's jobs)
  machine: number;
  owner: OwnerKind;
  owner_name: string;
  progress: string; // a running job's step (Job_Row.progress: "step 2/4: Prompt triage"; "" = none)
}

// A session a job's last run opened (Job_Opened_Link, src/core/jobs.odin): found again by its
// conversation id; its open session's id when the run ended (0 once the core restarted).
export interface OpenedLink {
  pi_session_id: string;
  cwd: string;
  session: number;
}

export type OwnerKind = "project" | "atlas" | "chats" | "other";
const OWNER_ORDER: OwnerKind[] = ["project", "atlas", "chats", "other"];

export interface JobGroup {
  key: string; // its fold key: "<machine>:<kind>:<label>"
  kind: OwnerKind;
  label: string; // "" = an older core's flat list (no group row)
  jobs: JobRow[];
  unread: boolean;
}

const str = (v: unknown): string => (typeof v === "string" ? v : "");
const num = (v: unknown): number => (typeof v === "number" && Number.isFinite(v) ? v : 0);
const list = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : []);

export function jobRows(raw: unknown): JobRow[] {
  if (!Array.isArray(raw)) return [];
  return raw
    .filter((j) => j && typeof j === "object")
    .map((j: any) => ({
      id: str(j.id),
      name: str(j.name),
      path: str(j.path),
      project: str(j.project),
      folder: str(j.folder),
      schedule: str(j.schedule),
      enabled: !!j.enabled,
      paused: !!j.paused,
      paused_why: str(j.paused_why),
      running: !!j.running,
      queued: !!j.queued,
      err: str(j.err),
      warnings: list(j.warnings),
      next_due: num(j.next_due),
      last_at: num(j.last_at),
      last_status: str(j.last_status),
      last_headline: str(j.last_headline),
      last_run: str(j.last_run),
      unread: num(j.unread),
      recent: list(j.recent),
      needs_you: list(j.needs_you),
      opened: Array.isArray(j.opened) ? j.opened.filter((o: any) => o && typeof o === "object").map((o: any) => ({ pi_session_id: str(o.pi_session_id), cwd: str(o.cwd), session: num(o.session) })) : [],
      machine: num(j.machine),
      owner: (OWNER_ORDER as string[]).includes(j.owner) ? j.owner : "other",
      owner_name: str(j.owner_name),
      progress: str(j.progress),
    }));
}

// The open session job's row link names (core: job_opened_session): this Mac's with its id while
// job opened it (its conversation id may have changed since: /new), else the one with its
// conversation id (after a restart its id is 0); undefined = closed or gone.
export function openedSession<S extends { id: number; machine?: number; pi_session_id: string; origin_job?: string }>(l: OpenedLink, open: S[], job: string): S | undefined {
  const byId = l.session ? open.find((s) => !s.machine && s.id === l.session && s.origin_job === job) : undefined;
  if (byId) return byId;
  return l.pi_session_id ? open.find((s) => !s.machine && s.pi_session_id === l.pi_session_id) : undefined;
}

// A path as the window shows it (core: path_tilde): ~/… under the home folder, which a browser
// learns from a project's ~/… label (as Changes does); else as it is.
export function tildePath(path: string, projects: { cwd: string; label?: string }[]): string {
  for (const p of projects) {
    if (!p.label?.startsWith("~/") || !p.cwd.endsWith(p.label.slice(1))) continue;
    const home = p.cwd.slice(0, p.cwd.length - p.label.length + 1);
    if (path === home) return "~";
    if (path.startsWith(home + "/")) return "~" + path.slice(home.length);
  }
  return path;
}

// jobRows of a list the store holds, parsed once per list (the sidebar asks for each open row).
const rowsOf = new WeakMap<object, JobRow[]>();
export function cachedJobRows(raw: unknown): JobRow[] {
  if (!raw || typeof raw !== "object") return jobRows(raw);
  let rows = rowsOf.get(raw);
  if (!rows) rowsOf.set(raw, (rows = jobRows(raw)));
  return rows;
}

// An open session's "from job X" (core: open_session_origin_label): the job's name from this
// Mac's rows, else its id; "" = no job opened it.
export function originLabel(s: { origin_job?: string; machine?: number }, jobs: { id: string; name: string; machine: number }[]): string {
  if (!s.origin_job || s.machine) return "";
  const j = jobs.find((x) => !x.machine && x.id === s.origin_job);
  return `from job ${(j?.name || s.origin_job).replace(/\s+/g, " ")}`;
}

// A machine's jobs by owner, in the Mac's order: projects by name, then Atlas, Chats, Other. A
// row with no owner name (an older core): one group with no label, drawn as a flat list.
export function jobGroups(jobs: JobRow[], machine = 0): JobGroup[] {
  const mine = jobs.filter((j) => j.machine === machine);
  if (!mine.length) return [];
  if (mine.some((j) => !j.owner_name)) return [{ key: `${machine}::`, kind: "other", label: "", jobs: mine, unread: mine.some((j) => j.unread > 0) }];
  const groups: JobGroup[] = [];
  for (const j of mine) {
    let g = groups.find((x) => x.kind === j.owner && x.label === j.owner_name);
    if (!g) groups.push((g = { key: `${machine}:${j.owner}:${j.owner_name}`, kind: j.owner, label: j.owner_name, jobs: [], unread: false }));
    g.jobs.push(j);
    if (j.unread > 0) g.unread = true;
  }
  return groups.sort((a, b) => {
    if (a.kind !== b.kind) return OWNER_ORDER.indexOf(a.kind) - OWNER_ORDER.indexOf(b.kind);
    const la = a.label.toLowerCase();
    const lb = b.label.toLowerCase();
    return la < lb ? -1 : la > lb ? 1 : 0;
  });
}

// What New job writes as for_project for a group's "+" ("" = no "+": a project the page cannot
// name by its folder): atlas, chats, none; a project always by the folder of one of this machine's
// listed projects, as the core's own rule finds a job's owner (jobs_owner.odin job_owner_resolve):
// the listed project a job's for_project names by its path, else the deepest listed project that
// holds the jobs the folder decided. A for_project that names no listed project (a project renamed
// or removed since) is never offered: the core grouped that job by its folder, and so does this.
export function groupOwnerValue(g: JobGroup, projects: { cwd: string; label?: string; machine?: number; group?: string }[]): string {
  if (g.kind === "atlas") return "atlas";
  if (g.kind === "chats") return "chats";
  if (g.kind === "other") return "none";
  const listed = projects.filter((p) => !p.machine && (!p.group || p.group === "projects") && !!p.cwd);
  // this machine's home folder, read off a project whose label is "~/…"
  let home = "";
  for (const p of listed) {
    if (p.label?.startsWith("~/") && p.cwd.endsWith(p.label.slice(1))) home = p.cwd.slice(0, p.cwd.length - p.label.length + 1);
    else if (p.label === "~") home = p.cwd;
    if (home) break;
  }
  const trim = (s: string) => (s.length > 1 ? s.replace(/\/+$/, "") : s);
  // the listed project a for_project path names ("" = none: a name, or a project not listed)
  const named = (v: string): string => {
    const t = trim(v.trim());
    if (t.startsWith("/")) return listed.find((p) => p.cwd === t)?.cwd ?? "";
    if (t !== "~" && !t.startsWith("~/")) return "";
    if (home) return listed.find((p) => p.cwd === home + t.slice(1))?.cwd ?? "";
    return listed.find((p) => p.label === t)?.cwd ?? "";
  };
  const byFolder: JobRow[] = [];
  for (const j of g.jobs) {
    const cwd = j.project ? named(j.project) : "";
    if (cwd) return cwd; // for_project decides, and every job of a group has the one owner
    byFolder.push(j);
  }
  // the folder decided: the deepest listed project holding every such job (the home folder and /
  // hold a job only when it runs exactly there)
  let best = "";
  for (const p of listed) {
    const container = p.cwd !== "/" && p.cwd !== home;
    if (byFolder.every((j) => j.folder === p.cwd || (container && j.folder.startsWith(p.cwd + "/"))) && p.cwd.length > best.length) best = p.cwd;
  }
  return best;
}

// The run's second line, as the window words it (job_line).
export function jobLine(j: JobRow, now: number): { text: string; tone: "error" | "running" | "waiting" | "muted" } {
  if (j.err) return { text: `Error: ${j.err}`, tone: "error" };
  if (j.running) return { text: j.progress ? `Running · ${j.progress}` : "Running…", tone: "running" };
  if (j.paused) return { text: `Paused: ${j.paused_why}`, tone: "waiting" };
  if (j.queued) return { text: "Queued (runs at once limit)", tone: "muted" };
  let next = "manual";
  if (j.schedule === "manual") next = "manual";
  else if (!j.enabled) next = "disabled";
  else if (j.next_due > 0) next = `next ${relFuture(j.next_due, now)}`;
  if (!j.last_status) return { text: `${next} · no runs yet`, tone: "muted" };
  return { text: `${next} · ${statusIcon(j.last_status)} ${j.last_headline}`, tone: "muted" };
}

// "now", "in 5m", "in 3h", "in 2d".
export function relFuture(t: number, now: number): string {
  const d = t - now;
  if (d < 60) return "now";
  if (d < 3600) return `in ${Math.floor(d / 60)}m`;
  if (d < 86400) return `in ${Math.floor(d / 3600)}h`;
  return `in ${Math.floor(d / 86400)}d`;
}

// A run's status as the note's Recent runs mark it (job_status_icon).
export function statusIcon(status: string): string {
  switch (status) {
    case "ok":
      return "✅";
    case "quiet":
      return "💤";
    case "unchanged":
      return "·";
    case "needs_you":
      return "🙋";
    case "failed":
    case "check_failed":
      return "❌";
    case "timeout":
      return "⏱";
    case "over_limit":
      return "💸";
    case "looping":
      return "🔁";
    case "stalled":
      return "⏸";
    case "folder_missing":
      return "📁";
  }
  return "•";
}

// Why Run now is off for a job here ("" = it may run): what the core would refuse, said before
// the click. The spending limits are the core's to know: their refusal comes back as its answer.
export function runBlocked(j: JobRow, all: JobRow[], settings: { jobs_paused?: boolean; job_limits?: { concurrency?: number } }): string {
  if (j.err) return "This job's note does not parse: fix it first (Edit…)";
  if (settings.jobs_paused) return "All jobs are paused: Resume all first";
  const limit = num(settings.job_limits?.concurrency);
  const running = all.filter((x) => x.running && !x.machine).length;
  if (limit > 0 && running >= limit) return `No free slot: ${running} of ${limit} running (the Runs at once limit)`;
  return "";
}

// ---- limits and safety stops (settings.job_limits; src/ui_jobs.odin JOB_LIMIT_*) ----

export type LimitKey = "max_cost" | "timeout" | "max_turns" | "day" | "week" | "month" | "concurrency" | "loop_calls" | "stall" | "fail_pause";
export type LimitUnit = "usd" | "seconds" | "turns" | "runs" | "calls" | "failures";
export interface LimitRow {
  key: LimitKey;
  label: string;
  unit: LimitUnit;
  steps: number[]; // the preset values (0 = off)
  floor: number; // the least value that is not off (a safety stop: it cannot be turned off)
  safety: boolean;
  fallback: number; // what 0 means for a safety stop (its default)
}

export const LIMIT_ROWS: LimitRow[] = [
  { key: "max_cost", label: "Cost per run", unit: "usd", steps: [0, 0.1, 0.5, 1, 5], floor: 0, safety: false, fallback: 0 },
  { key: "timeout", label: "Time per run", unit: "seconds", steps: [0, 300, 600, 1200, 3600], floor: 0, safety: false, fallback: 0 },
  { key: "max_turns", label: "Turns per run", unit: "turns", steps: [0, 20, 40, 100], floor: 0, safety: false, fallback: 0 },
  { key: "day", label: "Spend per day", unit: "usd", steps: [0, 1, 5, 20], floor: 0, safety: false, fallback: 0 },
  { key: "week", label: "Spend per week", unit: "usd", steps: [0, 5, 20, 100], floor: 0, safety: false, fallback: 0 },
  { key: "month", label: "Spend per month", unit: "usd", steps: [0, 20, 50, 200], floor: 0, safety: false, fallback: 0 },
  { key: "concurrency", label: "Runs at once", unit: "runs", steps: [0, 1, 2, 4], floor: 0, safety: false, fallback: 0 },
  { key: "loop_calls", label: "Looping after (same call)", unit: "calls", steps: [5, 10, 20], floor: 2, safety: true, fallback: 5 },
  { key: "stall", label: "Stalled after (silence)", unit: "seconds", steps: [600, 1200, 3600], floor: 1, safety: true, fallback: 600 },
  { key: "fail_pause", label: "Pause after failures", unit: "failures", steps: [3, 5, 10], floor: 1, safety: true, fallback: 3 },
];

// A limit's value now: the setting's, a safety stop's default while it is not set.
export function limitValue(row: LimitRow, limits: Record<string, unknown> | undefined): number {
  const v = num(limits?.[row.key]);
  return row.safety && v <= 0 ? row.fallback : v;
}

// "off", "$0.50", "20m", "1h", "40 turns", "5 calls", "3 in a row", "2" (limit_text).
export function limitText(row: LimitRow, v: number): string {
  if (v === 0) return "off";
  switch (row.unit) {
    case "usd":
      return "$" + v.toFixed(2);
    case "seconds":
      return v >= 3600 ? `${trim(v / 3600)}h` : v >= 60 ? `${trim(v / 60)}m` : `${trim(v)}s`;
    case "turns":
      return `${trim(v)} turns`;
    case "calls":
      return `${trim(v)} calls`;
    case "failures":
      return `${trim(v)} in a row`;
  }
  return trim(v);
}
const trim = (v: number): string => String(Math.round(v * 100) / 100);

// What the custom field takes for a row: dollars, minutes (a time), or a count.
export function limitEntryHint(row: LimitRow): string {
  const off = row.safety ? "" : ", 0 = off";
  switch (row.unit) {
    case "usd":
      return `USD${off}`;
    case "seconds":
      return `minutes${off}`;
  }
  return `a whole number${off}`;
}

// The custom field's text as the value the command takes (seconds for a time), or why not.
export function limitParse(row: LimitRow, text: string): { ok: true; value: number } | { ok: false; error: string } {
  const t = text.trim().replace(/^\$/, "");
  if (!/^\d+(\.\d+)?$/.test(t)) return { ok: false, error: row.unit === "usd" ? "Enter an amount in USD, such as 2.50" : row.unit === "seconds" ? "Enter a number of minutes, such as 20" : "Enter a whole number" };
  let v = Number(t);
  if (row.unit === "seconds") v = Math.round(v * 60);
  else if (row.unit !== "usd") {
    if (!Number.isInteger(v)) return { ok: false, error: "Enter a whole number" };
  }
  if (!Number.isFinite(v) || v > 1e9) return { ok: false, error: "That is too large" };
  if (row.safety && v < row.floor) return { ok: false, error: `A safety stop cannot be turned off: at least ${limitText(row, row.floor)}` };
  return { ok: true, value: v };
}

// The custom field's text for a value (minutes for a time).
export function limitEntryText(row: LimitRow, v: number): string {
  if (row.unit === "seconds") return trim(v / 60);
  return row.unit === "usd" ? (v === 0 ? "0" : v.toFixed(2)) : trim(v);
}

// ---- a job's runs (job_runs: newest first) ----

export interface JobRun {
  run: string; // its folder's name
  status: string;
  scheduled_at: number;
  started: number;
  ended: number;
  exit: number;
  cost: number;
  turns: number;
  tokens: number;
  headline: string;
  needs_you: string[];
  blocked: number; // commands a guard blocked
  read: boolean;
}

export function jobRuns(data: unknown): JobRun[] {
  const runs = (data as any)?.runs;
  if (!Array.isArray(runs)) return [];
  return runs
    .filter((r) => r && typeof r === "object")
    .map((r: any) => {
      const m = r.meta && typeof r.meta === "object" ? r.meta : {};
      return {
        run: str(r.run),
        status: str(m.status) || "unknown",
        scheduled_at: num(m.scheduled_at),
        started: num(m.started),
        ended: num(m.ended),
        exit: num(m.exit),
        cost: num(m.cost),
        turns: num(m.turns),
        tokens: num(m.tokens),
        headline: str(m.headline),
        needs_you: list(m.needs_you),
        blocked: Array.isArray(m.blocked) ? m.blocked.length : 0,
        read: m.read !== false,
      };
    });
}

// "42s", "3m 05s", "1h 04m" from seconds ("" for none).
export function runDuration(r: JobRun): string {
  const s = r.ended - r.started;
  if (r.started <= 0 || s < 0) return "";
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m ${String(s % 60).padStart(2, "0")}s`;
  return `${Math.floor(s / 3600)}h ${String(Math.floor((s % 3600) / 60)).padStart(2, "0")}m`;
}

// "2026-11-16 07:30", local (Unix seconds; "" for none).
export function runWhen(t: number): string {
  if (t <= 0) return "";
  const d = new Date(t * 1000);
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

// A note's Recent runs line as the open row shows it: no list dash, no link to the report.
export function recentLine(line: string): string {
  let t = line.startsWith("- ") ? line.slice(2) : line;
  const i = t.indexOf(" · [run](");
  if (i >= 0) t = t.slice(0, i);
  return t;
}

// ---- the job sheet's steps (src/core/jobs_form.odin Job_Form_Step, job_form_step_add/_move/_remove) ----

export type StepKind = "script" | "prompt" | "follow-up" | "handoff";
export const STEP_KINDS: [StepKind, string][] = [
  ["script", "Script"],
  ["prompt", "Prompt"],
  ["follow-up", "Follow-up"],
  ["handoff", "Handoff"],
];
export const STEPS_MAX = 12; // JOB_STEPS_MAX

// A step of the sheet's list: from is the note's step it was read from (0 = a new one), so the
// core rewrites only what changed.
export interface JobStep {
  kind: StepKind;
  name: string;
  text: string;
  from: number;
}

// The list with an empty step of kind added: after the others, before a Handoff that ends it
// (unless it is one); at = its index (-1: the list is full).
export function stepAdd(steps: JobStep[], kind: StepKind): { steps: JobStep[]; at: number } {
  if (steps.length >= STEPS_MAX) return { steps, at: -1 };
  let at = steps.length;
  if (kind !== "handoff" && at > 0 && steps[at - 1].kind === "handoff") at--;
  const out = steps.slice();
  out.splice(at, 0, { kind, name: "", text: "", from: 0 });
  return { steps: out, at };
}

// The list with step i moved up (-1) or down (1); the same list when it cannot move.
export function stepMove(steps: JobStep[], i: number, by: -1 | 1): JobStep[] {
  const to = i + by;
  if (i < 0 || i >= steps.length || to < 0 || to >= steps.length) return steps;
  const out = steps.slice();
  [out[i], out[to]] = [out[to], out[i]];
  return out;
}

export function stepRemove(steps: JobStep[], i: number): JobStep[] {
  return steps.filter((_, k) => k !== i);
}
