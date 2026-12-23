// What the sidebar, the Dry Docks and the modals share: how they send, and how they follow.

import { command, setUi, toast, watch } from "deckhand";

/**
 * Sends a command, and says why when the core refuses it. What the core wants confirmed is no refusal:
 * the window asks that itself. A handler that calls this answers nothing (`void`): the window refuses a
 * promise from one.
 * @param {import("deckhand").Command} request
 */
export async function send(request) {
  const result = await command(request);
  if (!result.ok && !result.needs_confirmation) toast(result.error || "Deckhand could not do that", "danger");
  return result;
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

/** Shows a folder in the Explorer, over whatever project is on screen. `base`: the project it is another checkout of. */
export function browse(path, base = path) {
  if (path !== base) void send({ type: "files_set_root", path, base });
  setUi({ ide_open: true, ide_tab: "explorer", ide_root: path });
}

/**
 * Asks for the checkouts of a project here, and tells each answer: the core says what it knows, and
 * whether git is still running. It ends when `told` says `false`.
 * @param {any} cx one that is good across an `await`
 * @param {(worktrees: any[]) => boolean | void} told
 */
export async function lookAt(cx, project, told) {
  if (project.machine || !project.cwd || project.repo === false) return;
  for (let tries = 0; tries < 20; tries++) {
    const { ok, data } = await command({ type: "list_worktrees", path: project.cwd });
    if (!ok || told(data.worktrees) === false || !data.loading) return;
    await cx.sleep(250);
  }
}

/** What binds a session on another machine to its folder as it is listed now. */
export const placement = ({ id, launch_revision }) => ({ project_id: id, ...(launch_revision && { launch_revision }) });

/**
 * Shows the form for a new session on a project: it opens on the one that is selected. The form has this Mac's
 * alone: on another machine pi starts, as from the Projects dialog.
 */
export async function startIn(project) {
  if (project.machine) return void (await send({ type: "new_chat", ...placement(project) }));
  const { ok } = await send({ type: "select_project", project_id: project.id });
  if (ok) setUi({ new_menu_open: true });
}

/** `1 folder`, `3 folders`. */
export const count = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** A number as a badge has room for it. */
export const short = (n) => (n > 99 ? "99+" : String(n));
