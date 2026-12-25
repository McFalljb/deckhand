// What the user is asked, as the page shows it. The rows of `view.confirmations` are the only list, and each says what this
// browser can do about it. A yes or a no is for the row that was read, on the link it was read on, and for nothing that
// took its place.

import type { Asked, AskRow } from "./protocol.ts";
import type { Shown } from "./core.ts";

/** Whether to do a command. */
export type ConfirmRow = AskRow & { readonly asked: Extract<Asked, { kind: "confirm" }> };
/** An agent's question, a terminal's or a plugin's. Each has its own way to be answered, and none is a yes or a no. */
export type OtherRow = AskRow & { readonly asked: Exclude<Asked, { kind: "confirm" }> };

/**
 * What this browser can answer: yes and no, only no, or nothing, for it is answered at the machine itself. `not_now`: no
 * link is live, so nobody knows whether it still waits.
 */
export type May = "yes_or_no" | "only_no" | "nothing_here" | "not_now";
/** `decide` takes this one. */
export interface Confirm {
  readonly kind: "confirm";
  readonly row: ConfirmRow;
  readonly may: May;
  readonly link: number;
}
export type AskShown = Confirm | { readonly kind: "other"; readonly row: OtherRow };

/** All that waits for the user, the oldest first. The same objects while nothing changes, so `shallow` can compare it. */
export function asks({ views, link }: Pick<Shown, "views" | "link">): readonly AskShown[] {
  const rows = Object.values(views.confirmations ?? {}).filter((row) => row !== undefined);
  rows.sort((a, b) => a.at - b.at || a.ask.length - b.ask.length || (a.ask < b.ask ? -1 : 1));
  return rows.map((row) => shownAs(row, link));
}

const shown = new WeakMap<AskRow, AskShown>();
function shownAs(row: AskRow, link: Shown["link"]): AskShown {
  const before = shown.get(row);
  let now: AskShown;
  if (isConfirm(row)) {
    const may = link.is === "live" ? mayAnswer(row) : "not_now";
    if (before?.kind === "confirm" && before.may === may && before.link === link.no) return before;
    now = { kind: "confirm", row, may, link: link.no };
  } else {
    if (before) return before;
    now = { kind: "other", row: row as OtherRow };
  }
  shown.set(row, now);
  return now;
}
const isConfirm = (row: AskRow): row is ConfirmRow => row.asked.kind === "confirm";
const mayAnswer = ({ asked }: ConfirmRow): May => (asked.token !== undefined ? "yes_or_no" : asked.may_cancel ? "only_no" : "nothing_here");
