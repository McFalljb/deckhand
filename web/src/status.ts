// Status dots and marks, as the core computes them (src/core/agent_status.odin tab_status_view,
// status_mark, session_row_status) and sends a browser (webst:<session>, src/core/web_view.odin):
// the page reads them, never works them out (Term.tsx PhoneTerm: a waiting tab's quick replies).

import type { Store, Tab } from "./state.ts";

export type Dot = "none" | "working" | "waiting" | "question" | "error" | "exited" | "unseen";

// The mark a status draws (status_mark): its dot, and while waiting what it waits for (OSC 7501's
// kind).
export type Mark = "idle" | "exited" | "working" | "progress" | "waiting" | "permission" | "question" | "auth" | "done" | "error";

export interface TabView {
  dot: Dot;
  mark: Mark;
  progress: number; // 0..1 while working with a reported progress, else -1
  msg: string; // what it asks (OSC 7501's message), untrusted text
  since: number; // ns when this status began (0: not known)
}

const NONE: TabView = { dot: "none", mark: "idle", progress: -1, msg: "", since: 0 };

export function tabView(store: Store, t: Tab): TabView {
  const m = store.tabMark(t.id);
  if (!m) return { ...NONE, since: t.status_since ?? 0 };
  const dot = m[0] as Dot;
  return { dot, mark: m[1] as Mark, progress: m[2] < 0 ? -1 : m[2] / 100, msg: m[3] ?? "", since: t.status_since ?? 0 };
}
