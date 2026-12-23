// What a job's row says in words, and which rows a filter keeps.

/** @typedef {"neutral" | "accent" | "info" | "success" | "warning" | "danger"} Tone */

/** @type {Record<string, [Tone, string]>} */
const RESULTS = {
  ok: ["success", "Passed"],
  needs_you: ["warning", "Needs you"],
  failed: ["danger", "Failed"],
  check_failed: ["danger", "Check failed"],
  timeout: ["danger", "Timed out"],
  over_limit: ["danger", "Over limit"],
  looping: ["danger", "Looping"],
  stalled: ["danger", "Stalled"],
  folder_missing: ["danger", "Folder missing"],
  quiet: ["neutral", "Quiet"],
  unchanged: ["neutral", "Unchanged"],
  skipped: ["neutral", "Skipped"],
};

export const sentence = (word) => (word ? word[0].toUpperCase() + word.slice(1).replaceAll("_", " ") : "");

const stoppedByUser = (status, headline) => /^stopped/.test(status ?? "") || (status === "failed" && headline === "stopped by the user");

/** @returns {[Tone, string]} */
export function result(status, headline) {
  if (stoppedByUser(status, headline)) return ["neutral", "Stopped"];
  return RESULTS[status] ?? ["danger", sentence(status || "unknown")];
}

export const needsYou = (job) => !job.needs_you_handled && (job.last_status === "needs_you" || (job.needs_you ?? []).length > 0);

/** Whether the user should look at it. */
export function attention(job) {
  if (job.broken || needsYou(job)) return true;
  return !!job.last_status && !["ok", "needs_you"].includes(job.last_status) && result(job.last_status, job.last_headline)[0] === "danger";
}

/** What it is doing, else how its last run ended. @returns {[Tone, string]} */
export function status(job) {
  if (job.running) return ["accent", "Running"];
  if (job.broken) return ["danger", "Invalid note"];
  if (needsYou(job)) return ["warning", "Needs you"];
  if (job.last_status === "needs_you") return ["neutral", "Handled"];
  if (job.queued) return ["info", "Queued"];
  return job.last_status ? result(job.last_status, job.last_headline) : ["neutral", "Not run yet"];
}

/** Whether it will run by itself. @returns {[Tone, string]} */
export function schedule(job) {
  if (job.paused) return ["warning", "Paused"];
  return job.enabled ? ["success", "Enabled"] : ["neutral", "Disabled"];
}

export function duration(seconds) {
  const s = Math.max(0, Math.round(seconds || 0));
  if (s < 60) return `${s}s`;
  return s < 3600 ? `${Math.floor(s / 60)}m ${String(s % 60).padStart(2, "0")}s` : `${Math.floor(s / 3600)}h ${String(Math.floor((s % 3600) / 60)).padStart(2, "0")}m`;
}

/** The first line of a text that says something. A script's comments and its `set -e` say nothing of what it does. */
export function firstLine(text, script = false) {
  const lines = text.split("\n").map((line) => line.trim()).filter(Boolean);
  const line = (script && lines.find((line) => !/^(#|set\s+[-+])/.test(line))) || lines[0] || "";
  return (script ? line.replace(/\s*\\$/, "") : line.replace(/^#+\s+/, "")).slice(0, 200);
}

export const count = (n) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n));
export const plural = (n, word) => `${n} ${word}${n === 1 ? "" : "s"}`;

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const two = (n) => String(n).padStart(2, "0");
/** A moment on this Mac's clock: "Dec 20, 09:00". */
export function moment(seconds) {
  const at = new Date(seconds * 1000);
  return `${MONTHS[at.getMonth()]} ${at.getDate()}, ${two(at.getHours())}:${two(at.getMinutes())}`;
}

export function owner(job) {
  if (job.owner_kind === "other") return "Standalone";
  return job.owner || { atlas: "Atlas", chats: "Chats" }[job.owner_kind] || "Other";
}

/** What names a job here: an id is its machine's, and a note can have none, or that of another one (`nth`). */
export const keyOf = (job) => `${job.machine ?? 0}:${job.id}${job.nth ? `#${job.nth}` : ""}`;

/** Whether its id is its own: a command by it then reaches this job and no other, also while its note is not right. */
export const alone = (job) => !!job.id && job.twins === 1;

/**
 * Why nothing may be done to this job by its id, "" when it may. The core does what it is told to the
 * first job that has the id, and to every job when it is told none.
 */
export function unnamed(job) {
  if (!job.id) return "Its note has no id, so nothing can be done to this job alone. Give it an id of its own.";
  if (job.nth > 0) return "Its note has the id of another job: whatever is done to it would be done to that one. Give it an id of its own.";
  if (!job.broken) return "";
  return job.running && alone(job) ? "Its note is not right. The run that goes on can be stopped; nothing else can be done with the job until the note is." : "Its note is not right, so nothing can be done with the job until it is.";
}

export const SCOPES = [["all", "All owners"], ["project", "This project"], ["projects", "Projects"], ["docks", "Dry Docks"], ["other", "Standalone"], ["atlas", "Atlas"], ["chats", "Chats"]];
export const ACTIVITIES = ["All", "Running", "Attention", "Paused"];

const DOES = { All: () => true, Running: (job) => job.running, Attention: attention, Paused: (job) => job.paused };

/** The jobs each machine has, this Mac first, with what the filters leave; each knows which it is (`nth`) of those with its id (`twins`). `wanted`: {query, scope, activity, project}. */
export function machines(jobs, workspaces, wanted) {
  const docks = new Set((workspaces.items ?? []).filter((one) => one.kind === "dry_dock").map((one) => one.id));
  const listed = [{ no: 0, name: workspaces.host || "This Mac", jobs: [] }, ...(workspaces.machines ?? []).map(({ no, name }) => ({ no, name, jobs: [] }))];
  const words = wanted.query.toLowerCase().split(/\s+/).filter(Boolean);
  const all = [...(jobs.items ?? []).map((one) => ({ ...one, machine: 0 })), ...(jobs.remote ?? [])];
  for (const one of all) {
    const twins = all.filter((other) => other.machine === one.machine && other.id === one.id);
    const job = { ...one, nth: twins.indexOf(one), twins: twins.length };
    let machine = listed.find((one) => one.no === job.machine);
    if (!machine) listed.push((machine = { no: job.machine, name: `Machine ${job.machine}`, jobs: [] }));
    const kind = job.owner_kind === "project" ? (docks.has(job.owner_project) ? "docks" : "projects") : job.owner_kind;
    const owned = wanted.scope === "all" || (wanted.scope === "project" ? job.machine === 0 && !!wanted.project && job.owner_project === wanted.project : wanted.scope === kind);
    const text = [job.name, owner(job), machine.name, job.folder ?? ""].join(" ").toLowerCase();
    if (owned && DOES[wanted.activity](job) && words.every((word) => text.includes(word))) machine.jobs.push(job);
  }
  return listed.filter((one) => one.jobs.length > 0);
}
