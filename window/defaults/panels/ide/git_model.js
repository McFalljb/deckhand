// What the panel makes of git's word on a checkout (`window/src/git/`): no elements and nothing asked.

import { ago } from "../../lib/words.js";
import { withinDir } from "./model.js";

// Goes with the old core when the IDE moves.
const isWaiting = (s) => !!s.waiting || (s.quick === "waiting" && !s.question);
const isWorking = (s) => !isWaiting(s) && (!!s.working || s.quick === "running");

/**
 * How a checkout stands, as `look({ type: "git_state" })` has it. `seen` goes back to the window with whatever is
 * asked about it: when that is not so any more, nothing is done.
 * @typedef {{ root: string, branch: string | null, head: string | null, upstream: string | null, ahead: number, behind: number, target: string | null, unpushed: number | null, remotes: string[], why: string | null, doing: string | null, conflicts: number, seen: { remote: string | null, upstream: { at: string | null } | null, [part: string]: unknown } }} GitState
 * `ref` and `upstream` are whole names (`refs/remotes/origin/main`), `own` is the name without the remote.
 * @typedef {{ name: string, ref: string, commit: string, remote: string | null, own: string, here: boolean, tree: string | null, upstream: string | null, at: number, subject: string, merged: boolean }} Branch
 */

export const counted = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** How long ago; more than two months in months, and in years. */
export function age(at, now = Date.now() / 1000) {
  const days = Math.floor((now - at) / 86400);
  if (days < 60) return ago(at, now);
  return days < 365 ? `${Math.floor(days / 30)}mo` : `${Math.floor(days / 365)}y`;
}

/** 2026-12-22 21:40, as the clock here has it. */
export function dateOf(at) {
  const date = new Date(at * 1000);
  const two = (n) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${two(date.getMonth() + 1)}-${two(date.getDate())} ${two(date.getHours())}:${two(date.getMinutes())}`;
}

/** What each does, for its menu, its button and what is said of it. `on`: while it runs. */
export const WAYS = {
  push: { icon: "arrow-up", label: "Push", on: "Pushing" },
  publish: { icon: "cloud-upload", label: "Publish", on: "Publishing" },
  pull: { icon: "arrow-down", label: "Pull", on: "Pulling" },
  fetch: { icon: "refresh-cw", label: "Fetch", on: "Fetching" },
};

/**
 * Which of those can be done, and what each would do; the first is the next step.
 * @param {GitState} state @param {boolean} [pullFirst] the other side refused a push for what it has
 * @returns {{ way: keyof typeof WAYS, count: number, tip: string }[]}
 */
export function waysOf(state, pullFirst = false) {
  const { branch, head, upstream, ahead, behind, target, unpushed, seen, doing } = state;
  if (doing) return []; // first that has to end
  const own = Boolean(branch && head);
  const pull = own && upstream ? [{ way: /** @type {const} */ ("pull"), count: behind, tip: behind > 0 ? `Pull ${counted(behind, "commit")} from ${upstream}` : `Fetch ${upstream}, and take what is new` }] : [];
  const push = !own || !target ? [] : unpushed === null ? [{ way: /** @type {const} */ ("publish"), count: 0, tip: `Push it to ${target}, a new branch there` }] : unpushed > 0 ? [{ way: /** @type {const} */ ("push"), count: unpushed, tip: `Push ${counted(unpushed, "commit")} to ${target}` }] : [];
  const fetch = seen.remote ? [{ way: /** @type {const} */ ("fetch"), count: 0, tip: `See what is new on ${seen.remote}, and change nothing here` }] : [];
  if (behind > 0 || pullFirst) return [...pull, ...push, ...fetch];
  // (one that follows another branch is published once it has something of its own, or follows none)
  if (push.length > 0) return [...push, ...pull, ...fetch];
  return [...fetch, ...pull];
}

/** How far it is from the branch it follows, but for what the button beside it says. */
export function distance({ upstream, ahead, behind }, next) {
  if (!upstream) return "";
  return [ahead > 0 && next !== "push" && `↑${ahead}`, behind > 0 && next !== "pull" && `↓${behind}`].filter(Boolean).join(" ");
}

/** What the checkout is on. */
export const headOf = ({ branch, head }) => branch || (head ? `Detached at ${head}` : "Detached HEAD");

/** The branches to switch to: not one that another checkout is on, and of the other side's only those that have none here. */
export function branchesOf(/** @type {Branch[]} */ branches) {
  const followed = new Set(branches.filter((one) => !one.remote).map((one) => one.upstream));
  const names = new Set(branches.filter((one) => !one.remote).map((one) => one.name));
  return {
    here: branches.filter((one) => !one.remote && !one.here && !one.tree),
    there: branches.filter((one) => one.remote && !followed.has(one.ref) && !names.has(one.own)),
    /** Those that may go. */
    merged: branches.filter((one) => !one.remote && !one.here && !one.tree && one.merged),
  };
}

/** The agents at work in a checkout, whose files are about to be others. @param {import("../../lib/store.js").DeckhandState} state */
export function agentsIn({ views: { sessions, file_tree, agents } }, root) {
  const trees = [root, ...(file_tree?.checkouts ?? []).map((one) => one.path)];
  // (one checkout may be inside another: the deepest is meant)
  const treeOf = (cwd) => trees.filter((tree) => withinDir(cwd, tree)).reduce((best, one) => (one.length > best.length ? one : best), "");
  return Object.values(sessions ?? {}).filter((one) => {
    if (one.session.includes("@") || !one.folder || treeOf(one.folder) !== root) return false;
    return one.mark === "working" || Object.values(agents ?? {}).some((agent) => agent.session === one.session && agent.activity.state === "working");
  });
}

/** The first of them, and how many more there are. */
export const fileWords = (files, most = 8) => [...files.slice(0, most), ...(files.length > most ? [`and ${files.length - most} more`] : [])];
