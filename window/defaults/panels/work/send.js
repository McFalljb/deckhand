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

/**
 * Runs `effect` with what `selector` says whenever that changes. In the view's `init`: it ends with the
 * view, as a listener on the store would not. An effect may come twice for one change.
 */
export const follow = (selector, effect) => watch(selector, (was, now) => Object.is(was, now) || (effect(now), false));
