// How a command ended, in words for the user. (The screens have the same need: whoever joins the page keeps one of the two.)

import type { FileArg } from "../../net/protocol.ts";
import type { Ended, NotRun } from "../../net/requests.ts";

const NOT_RUN: { readonly [why in NotRun]: string } = {
  offline: "Nothing was done: there is no link to Deckhand.",
  link_lost: "Nothing was done: the link to Deckhand was lost.",
  not_allowed: "This browser may not do that.",
  too_large: "Nothing was done: this is too large to send.",
  changed: "Nothing was done: it has changed meanwhile.",
};
/** `null`: it is done, and there is nothing to say. */
export function words(ended: Ended): string | null {
  if (ended.end === "refused") return ended.refusal.message;
  if (ended.end === "not_run") return NOT_RUN[ended.why];
  return ended.end === "unknown" ? "Nobody can tell whether that was done: have a look." : null;
}
/** A file, as the user knows it. (The handle of its folder says nothing to them.) */
export const named = (path: FileArg): string => path.replace(/^@[0-9a-f]{32}\//, "");
