// Check the current link and rights again at dispatch, including continuations
// (open then select, each file of a group, or a save after a question).
import { command, store, toast } from "deckhand";
import { isOffline, whyNot } from "../settings/model.js";

/** @import { Ended, PanelCommand, PanelCommandName } from "../../lib/store.js" */
/** @param {PanelCommandName} type */
export function can(type) {
  const state = store.getState();
  return !isOffline(state) && state.views.actions?.can.includes(type) === true;
}

/** @template {PanelCommandName} T @param {PanelCommand<T>} request @returns {Promise<Ended<T>>} */
export async function ask(request) {
  if (!can(request.type)) return { end: "not_run", why: isOffline(store.getState()) ? "offline" : "not_allowed" };
  return command(request);
}

/** @template {PanelCommandName} T @param {PanelCommand<T>} request */
export async function send(request) {
  const ended = await ask(request);
  // Explorer offers to save and try the move again, in the press itself.
  if (request.type === "file.move" && ended.end === "refused" && ended.refusal.code === "unsaved_changes") return ended;
  const why = whyNot(ended);
  if (why) toast(why, ended.end === "unknown" ? "warning" : "danger");
  return ended;
}

/** The window's own command: saves unsaved files first, then does file.move.
 * @param {string} from @param {string} to @returns {Promise<Ended<"file.move">>} */
export async function saveAndRename(from, to) {
  if (!can("file.move")) return send({ type: "file.move", from, to });
  const move = /** @type {(request: { type: "save_and_rename", from: string, to: string }) => Promise<Ended<"file.move">>} */ (/** @type {unknown} */ (command));
  const ended = await move({ type: "save_and_rename", from, to });
  const why = whyNot(ended);
  if (why) toast(why, ended.end === "unknown" ? "warning" : "danger");
  return ended;
}
