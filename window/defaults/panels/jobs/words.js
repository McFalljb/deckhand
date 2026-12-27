// What a job's row says in words, and which rows a filter keeps.

import { machineOf } from "../modals/parts.js";

/** @typedef {"neutral" | "accent" | "info" | "success" | "warning" | "danger"} Tone */
/** @typedef {import("../../lib/protocol.gen.js").JobRow} JobRow */
/** @typedef {import("../../lib/protocol.gen.js").BrokenNote} BrokenNote */
/** @typedef {import("../../lib/protocol.gen.js").JobsView} JobsView */
/** @typedef {import("../../lib/protocol.gen.js").WorkspacesView} WorkspacesView */
/** @typedef {import("../../lib/protocol.gen.js").ProjectRow} ProjectRow */
/**
 * A row in the Jobs list: either a `JobRow` (local or remote, valid or broken) or a `BrokenNote`
 * (a local note without a valid unique id).
 * @typedef {{ kind: "job", job: JobRow, machine: string }} ListedJob
 * @typedef {{ kind: "broken", broken: BrokenNote, machine: "" }} ListedBroken
 * @typedef {ListedJob | ListedBroken} ListedItem
 */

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
export function result(status, headline = "") {
  if (stoppedByUser(status, headline)) return ["neutral", "Stopped"];
  return RESULTS[status] ?? ["danger", sentence(status || "unknown")];
}

/** @param {JobRow} job */
export const needsYou = (job) => !job.last?.handled && (job.last?.status === "needs_you" || (job.last?.needs_you ?? []).length > 0);

/** Whether the user should look at it. @param {ListedItem} item */
export function attention(item) {
  if (item.kind === "broken") return true;
  const { job } = item;
  if (job.broken || needsYou(job)) return true;
  const last = job.last?.status;
  return !!last && !["ok", "needs_you"].includes(last) && result(last, job.last?.headline)[0] === "danger";
}

/** What it is doing, else how its last run ended. @param {ListedItem} item @returns {[Tone, string]} */
export function status(item) {
  if (item.kind === "broken") return ["danger", "Invalid note"];
  const { job } = item;
  if (job.current) return ["accent", "Running"];
  if (job.broken) return ["danger", "Invalid note"];
  if (needsYou(job)) return ["warning", "Needs you"];
  if (job.last?.status === "needs_you") return ["neutral", "Handled"];
  if (job.queued) return ["info", "Queued"];
  return job.last?.status ? result(job.last.status, job.last.headline) : ["neutral", "Not run yet"];
}

/** Whether it will run by itself. @param {JobRow} job @returns {[Tone, string]} */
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

export { amount as count, plural } from "../../lib/words.js";

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const two = (n) => String(n).padStart(2, "0");
/** A moment on this Mac's clock from a protocol `Wall` (Unix milliseconds): "Dec 20, 09:00". */
export function moment(ms) {
  const at = new Date(ms);
  return `${MONTHS[at.getMonth()]} ${at.getDate()}, ${two(at.getHours())}:${two(at.getMinutes())}`;
}

/** @param {JobRow} job */
export function owner(job) {
  if (!job.owner || job.owner.kind === "nobody") return "Standalone";
  if (job.owner.kind === "atlas") return "Atlas";
  if (job.owner.kind === "chats") return "Chats";
  return job.owner_name || "Other";
}

/** @param {ListedItem} item */
export const nameOf = (item) => (item.kind === "broken" ? item.broken.name : item.job.name);

/** What names an item in the list. @param {ListedItem} item */
export const keyOf = (item) => (item.kind === "broken" ? `broken:${item.broken.note}` : item.job.job);

/** Whether a broken item has an id of its own (so a running run can still be stopped). @param {ListedItem} item */
export const alone = (item) => item.kind === "job" && !!item.job.job;

/**
 * Why nothing may be done to this item by its id, "" when it may.
 * @param {ListedItem} item
 */
export function unnamed(item) {
  if (item.kind === "broken") return "Its note has no id, so nothing can be done to this job alone. Give it an id of its own.";
  const { job } = item;
  if (!job.broken) return "";
  return job.current ? "Its note is not right. The run that goes on can be stopped; nothing else can be done with the job until the note is." : "Its note is not right, so nothing can be done with the job until it is.";
}

export const SCOPES = [["all", "All owners"], ["project", "This project"], ["projects", "Projects"], ["docks", "Dry Docks"], ["other", "Standalone"], ["atlas", "Atlas"], ["chats", "Chats"]];
export const ACTIVITIES = ["All", "Running", "Attention", "Paused"];

/** @type {Record<string, (item: ListedItem) => boolean>} */
const DOES = {
  All: () => true,
  Running: (item) => item.kind === "job" && !!item.job.current,
  Attention: attention,
  Paused: (item) => item.kind === "job" && item.job.paused,
};

/** @param {JobRow} job */
const ownerProject = (job) => (job.owner?.kind === "project" ? job.owner.project : job.project);

/**
 * The jobs each machine has, this Mac first, with what the filters leave.
 * @param {JobsView | undefined} jobs
 * @param {WorkspacesView | undefined} workspaces
 * @param {Record<string, ProjectRow> | undefined} projects
 * @param {{ query: string, scope: string, activity: string, project: string }} wanted
 */
export function machines(jobs, workspaces, projects, wanted) {
  const docks = new Set([
    ...Object.values(projects ?? {}).filter((one) => !!one.dock).map((one) => one.project),
    ...(workspaces?.docks ?? []).map((one) => one.project).filter(Boolean),
  ]);
  /** @type {{ machine: string, name: string, jobs: ListedItem[] }[]} */
  const listed = [
    { machine: "", name: workspaces?.here?.name || "This Mac", jobs: [] },
    ...(workspaces?.machines ?? []).map(({ machine, name }) => ({ machine, name, jobs: /** @type {ListedItem[]} */ ([]) })),
  ];
  const words = wanted.query.toLowerCase().split(/\s+/).filter(Boolean);
  /** @type {ListedItem[]} */
  const all = [
    ...(jobs?.jobs ?? []).map((one) => /** @type {ListedJob} */ ({ kind: "job", job: one, machine: machineOf(one.job) })),
    ...(jobs?.broken ?? []).map((one) => /** @type {ListedBroken} */ ({ kind: "broken", broken: one, machine: "" })),
  ];
  for (const item of all) {
    let group = listed.find((one) => one.machine === item.machine);
    if (!group) listed.push((group = { machine: item.machine, name: `Machine ${item.machine}`, jobs: [] }));
    const ownerKind =
      item.kind === "broken"
        ? "other"
        : item.job.owner?.kind === "project"
          ? docks.has(item.job.owner.project) ? "docks" : "projects"
          : item.job.owner?.kind === "atlas" || item.job.owner?.kind === "chats"
            ? item.job.owner.kind
            : "other";
    const owned =
      wanted.scope === "all" ||
      (wanted.scope === "project"
        ? item.kind === "job" && item.machine === "" && !!wanted.project && ownerProject(item.job) === wanted.project
        : wanted.scope === ownerKind);
    const searchable =
      item.kind === "broken"
        ? [item.broken.name, item.broken.why, item.broken.note, group.name]
        : [item.job.name, owner(item.job), group.name, item.job.folder ?? ""];
    const text = searchable.join(" ").toLowerCase();
    if (owned && DOES[wanted.activity](item) && words.every((word) => text.includes(word))) group.jobs.push(item);
  }
  return listed.filter((one) => one.jobs.length > 0);
}
