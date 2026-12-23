import { command, toast } from "deckhand";

/**
 * The commands of the core that `types/deckhand.d.ts` does not list yet: it is generated from
 * schema/released-v1.json, which is behind. Take a line out once the types have it.
 * @typedef {{ type: "job_run_report"; job: string; run: string }
 *   | { type: "job_follow_up"; job: string; run?: string }
 *   | { type: "job_mark_read"; job: string; dismiss: true }} Unlisted
 */

/** One of those, as a command. */
export const unlisted = (/** @type {Unlisted} */ request) => /** @type {import("deckhand").Command} */ (/** @type {unknown} */ (request));

/**
 * Sends a command. `done` hears what it answered, with a `cx` that is valid by then. A refusal is a
 * toast, or goes to `refused`; what the core asks the user to confirm is the window's to show.
 * @param {import("gpui-kit").Context} cx
 * @param {import("deckhand").Command} request
 * @param {(data: any, cx: import("gpui-kit").AsyncContext) => void} [done]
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
