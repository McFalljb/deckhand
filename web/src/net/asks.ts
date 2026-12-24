// What the user is asked, as the page shows it. The rows of `view.confirmations` are the only list. Whoever draws one
// holds an `AskShown`, which is that row and the link it was read on: an answer is for what was read, and for nothing
// that took its place.

import type { AskRow } from "./protocol.ts";
import type { Shown } from "./core.ts";

export interface AskShown {
  readonly row: AskRow;
  readonly link: number;
}

const shown = new WeakMap<AskRow, AskShown>();
function of(row: AskRow, link: number): AskShown {
  const before = shown.get(row);
  if (before?.link === link) return before;
  const now = { row, link };
  shown.set(row, now);
  return now;
}

/** All that waits for the user, the oldest first. The same objects while nothing changes, so `shallow` can compare it. */
export function asks({ views, link }: Pick<Shown, "views" | "link">): readonly AskShown[] {
  const rows = Object.values(views.confirmations ?? {}).filter((row) => row !== undefined);
  rows.sort((a, b) => a.at - b.at || a.ask.length - b.ask.length || (a.ask < b.ask ? -1 : 1));
  return rows.map((row) => of(row, link.no));
}

/** Whether this browser may say yes. Else there is only a no. */
export const mayAccept = ({ row }: AskShown): boolean => row.asked.kind === "confirm" && row.asked.token !== undefined;
