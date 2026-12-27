// How the work area tells the core something, and hears of a change it has to act on.

import { command, store, toast, watch } from "deckhand";
import { isOffline } from "../modals/parts.js";
import { went, whyNot } from "../settings/model.js";

/** @import { DeckhandState, Ended, PanelCommand, PanelCommandName } from "../../lib/store.js" */

/** What the core asks the user before a tab or a session closes: closing.js does. */
const ASKED = ["unsent_comments", "unsaved_changes"];

/** Whether this window may send it now. @param {PanelCommandName} type @param {DeckhandState} [s] */
export const may = (type, s = store.getState()) => !isOffline(s) && s.views.actions?.can.includes(type) === true;

/**
 * Sends a command, and says why when it was not done. What the user has to agree to first Deckhand asks itself.
 * @template {PanelCommandName} T
 * @param {PanelCommand<T>} request
 * @param {() => boolean} [wanted] Whether who sent it is still there to hear why not.
 * @returns {Promise<Ended<T>>}
 */
export async function send(request, wanted = () => true) {
  const ended = may(request.type) ? await command(request) : /** @type {Ended<T>} */ ({ end: "not_run", why: isOffline(store.getState()) ? "offline" : "not_allowed" });
  const code = ended.end === "refused" ? ended.refusal.code : "";
  if (!went(ended) && code !== "declined" && !ASKED.includes(code) && wanted()) toast(whyNot(ended) || "Deckhand refused it", ended.end === "unknown" ? "warning" : "danger");
  return ended;
}

/**
 * Runs `effect` with what `selector` says whenever that changes. In the view's `init`: it ends with the
 * view, as a listener on the store would not. An effect may come twice for one change. `same` is
 * `watch`'s equality.
 * @template T @param {(s: DeckhandState) => T} selector @param {(now: T) => unknown} effect @param {(a: T, b: T) => boolean} [same]
 */
export const follow = (selector, effect, same = Object.is) => watch(selector, (was, now) => same(was, now) || (effect(now), false));
