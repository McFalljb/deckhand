// What the sidebar, the Dry Docks and the modals share: how they send, and how they follow.

import { command, setUi, store, toast, watch } from "deckhand";
import { went, whyNot } from "../settings/model.js";
import { machineOf } from "./model.js";

const isOffline = (ui) => (ui.core?.state ?? "connected") !== "connected";

/** @import { PanelCommand, PanelCommandName, Ended } from "../../lib/store.js" */
/** @import { ProjectRow, WorktreeRow } from "../../lib/protocol.gen.js" */

/** @param {PanelCommandName} type */
export function canSend(type) {
  const { views, ui } = store.getState();
  return !isOffline(ui) && views.actions?.can.includes(type) === true;
}

/** The authority at click time, never that of the draw. @template {PanelCommandName} T @param {PanelCommand<T>} request @returns {Promise<Ended<T>>} */
export async function send(request) {
  if (!canSend(request.type)) return { end: "not_run", why: isOffline(store.getState().ui) ? "offline" : "not_allowed" };
  const ended = await command(request);
  const why = whyNot(ended);
  if (why || (ended.end === "refused" && ended.refusal.code !== "declined")) toast(why || "Deckhand could not do that", ended.end === "unknown" ? "warning" : "danger");
  return ended;
}

/** Rows that haven't moved stay the same object. Never resolve a retained click through today's selection. */
export function current(row) {
  const { views: v } = store.getState();
  if (row.machine) return v.settings?.machines_on && v.workspaces?.machines.includes(row);
  const id = row.session ?? row.conversation ?? row.project;
  if (!id) return v.workspaces?.recent.includes(row);
  const machine = machineOf(id);
  if (machine && !(v.settings?.machines_on && v.workspaces?.machines.some((m) => m.machine === machine && m.state === "online" && (!row.raw || m.core === row.core)))) return false;
  const now = row.session ? v.sessions?.[id] : row.conversation ? v.history?.[id] : v.projects?.[id];
  return now === (row.raw ?? row) && (!row.raw || v.projects?.[row.project] === row.place);
}

/**
 * A `watch` that also calls `changed` with each new value: for what a panel keeps outside of the store,
 * as the text of a field. It ends with its view, as a listener of the store would not.
 * @template T
 * @param {(state: import("@lib/store.js").DeckhandState) => T} selector
 * @param {(now: T) => void} changed
 */
export function follow(selector, changed) {
  return watch(selector, (was, now) => {
    if (Object.is(was, now)) return true;
    changed(now);
    return false;
  });
}

/** The click of a button that is in a row with a click of its own. */
export const inner = (act) => (_, cx) => {
  cx.stop_propagation();
  act(cx);
};

/** The IDE can only take a path on this machine. */
export async function browse(project, path = project.folder) {
  if (machineOf(project.project) || !current(project) || project.missing) return;
  const request = path === project.folder ? /** @type {const} */ ({ type: "project.select", project: project.project }) : /** @type {const} */ ({ type: "file_tree.set_root", path, base: project.folder });
  if (!went(await send(request)) || !current(project)) return;
  if (path === project.folder && store.getState().views.desk?.project !== project.project) return;
  setUi({ ide_open: true, ide_tab: "explorer", ide_root: path });
}

/** Until git has finished, or this is no longer the checkout we were asked about.
 * @param {import("gpui-kit").AsyncContext} cx @param {ProjectRow} project @param {() => boolean} wanted @param {(rows: WorktreeRow[]) => void} told */
export async function lookAt(cx, project, wanted, told) {
  if (machineOf(project.project) || project.missing || !project.repository) return;
  for (let tries = 0; tries < 20 && wanted() && canSend("worktree.list"); tries++) {
    const ended = await command({ type: "worktree.list", path: project.folder });
    if (ended.end !== "ok" || !wanted()) return;
    told(ended.reply.worktrees);
    if (!ended.reply.loading) return;
    await cx.sleep(250);
  }
}

export { plural as count } from "../../lib/words.js";

/** A number as a badge has room for it. */
export const short = (n) => (n > 99 ? "99+" : String(n));
