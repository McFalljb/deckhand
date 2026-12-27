// How the old core is asked, for the pages that are still on it: the memory (./memory.js) and Services. (goes with the old core)
// Everything else of Atlas sends by `Atlas.send` (./main.js).

import { command, toast } from "deckhand";

/**
 * The commands of the old core that its types leave out.
 * @typedef {{ type: "service_start" | "service_stop" | "service_restart" | "service_delete" | "service_logs"; id: string }
 *   | { type: "service_list"; id: string }
 *   | { type: "service_save"; id?: string; toml: string }} Unlisted
 */

/** One of those, as a command. */
export const unlisted = (/** @type {Unlisted} */ request) => /** @type {import("deckhand").Command} */ (/** @type {unknown} */ (request));

/**
 * Sends a command. `done` hears what it answered, with a `cx` that is valid by then. A refusal is a
 * toast, or goes to `refused`; what the core asks the user to confirm is the window's to show.
 * @param {import("gpui-kit").Context} cx
 * @param {import("deckhand").Command} request
 * @param {(data: import("deckhand").Result["data"], cx: import("gpui-kit").AsyncContext) => void} [done]
 * @param {(why: string) => void} [refused]
 */
export function ask(cx, request, done, refused = (why) => toast(why, "danger")) {
  cx.spawn(async (cx) => {
    const said = await command(request);
    if (said.ok) done?.(said.data ?? {}, cx);
    else if (!said.needs_confirmation) refused(said.error || "Deckhand did not answer.");
    cx.notify();
  });
}
