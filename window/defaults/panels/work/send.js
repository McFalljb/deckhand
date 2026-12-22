// How the work area tells the core something, and hears of a change it has to act on.

import { command, toast, watch } from "deckhand";

/**
 * Sends a command and says so when it is refused. What the core asks to confirm, the window asks.
 * @param {import("deckhand").Command} request
 * @param {() => boolean} wanted Whether who sent it is still there to hear of a refusal.
 */
export async function send(request, wanted = () => true) {
  const result = await command(request);
  // unsent comments: the core asks about them in the store (CommentsAsk)
  if (!result.ok && !result.needs_confirmation && result.error !== "pending_comments" && wanted()) toast(result.error || "Deckhand refused it", "danger");
  return result;
}

/** Shows a session the user chose: one whose agent has exited starts again. */
export function reopen(session) {
  // `reopen` is the window's own, and so not in the table that the types are made of (Focus_Session, commands.odin)
  void send(/** @type {any} */ ({ type: "focus_session", session, reopen: true }));
}

/**
 * Runs `effect` with what `selector` says whenever that changes. In the view's `init`: it ends with the
 * view, as a listener on the store would not. An effect may come twice for one change. `same` is
 * `watch`'s equality.
 */
export const follow = (selector, effect, same = Object.is) => watch(selector, (was, now) => same(was, now) || (effect(now), false));
