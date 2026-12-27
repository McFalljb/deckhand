// Sending commands to the core from Jobs, gated on link status and caller authority.

import { command, store, toast } from "deckhand";
import { isOffline, may } from "../modals/parts.js";
import { went, whyNot } from "../settings/model.js";

/** @typedef {import("../../lib/store.js").DeckhandState} State */
/** @typedef {import("../../lib/store.js").PanelCommandName} CommandName */
/** @template {CommandName} T @typedef {import("../../lib/store.js").PanelCommand<T>} PanelCommand */
/** @template {CommandName} T @typedef {import("../../lib/store.js").Ended<T>} Ended */
/** @template {CommandName} T @typedef {import("../../lib/protocol.gen.js").Commands[T]["reply"]} Reply */
/** @typedef {import("gpui-kit").Context | import("gpui-kit").AsyncContext} AnyContext */

/** Whether this window may send `type` now. @param {CommandName} type @param {State} [s] */
export function canSend(type, s = store.getState()) {
  return may({ offline: isOffline(s), actions: s.views.actions }, type);
}

/**
 * Sends a command when allowed and online. `done` hears the reply when `end` is `"ok"` (or `undefined` for `"done"`),
 * with an `AsyncContext` that is valid by then. A refusal or failure is a toast, or goes to `refused`;
 * when the user declines a confirmation prompt, `whyNot` is empty and nothing is toasted.
 * @template {CommandName} T
 * @param {AnyContext} cx
 * @param {PanelCommand<T>} request
 * @param {(reply: Reply<T> | undefined, cx: import("gpui-kit").AsyncContext) => void} [done]
 * @param {(why: string, ended: Ended<T>) => void} [refused]
 */
export function ask(cx, request, done, refused = (why, ended) => toast(why, ended.end === "unknown" ? "warning" : "danger")) {
  const s = store.getState();
  if (!canSend(request.type, s)) {
    const ended = /** @type {Ended<T>} */ ({ end: "not_run", why: isOffline(s) ? "offline" : "not_allowed" });
    const why = whyNot(ended);
    if (why) refused(why, ended);
    return;
  }
  cx.spawn(async (cx) => {
    const ended = await command(request);
    if (went(ended)) done?.(ended.end === "ok" ? ended.reply : undefined, cx);
    else {
      const why = whyNot(ended);
      if (why) refused(why, ended);
    }
    cx.notify();
  });
}
