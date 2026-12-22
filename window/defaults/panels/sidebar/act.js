// What the sidebar, the Dry Dock sheet and the status bar share: how they send, and how they follow.

import { command, toast, watch } from "deckhand";

/**
 * Sends a command, and says why when the core refuses it. What the core wants confirmed is no refusal:
 * the window asks that itself.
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

/** `1 folder`, `3 folders`. */
export const count = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

/** A number as a badge has room for it. */
export const short = (n) => (n > 99 ? "99+" : String(n));
