// What the views read out of the slices. Each returns the store's own objects, or a list for
// useApp(select, shallow).

import type { AgentRow, SessionRow, State, TabRow } from "./types.ts";

export const currentSession = (s: State): number => s.ui.focus?.session ?? s.desk.current_session ?? 0;
export const currentTab = (s: State): number => s.ui.focus?.tab || s.desk.active_tab || 0;

const NO_ROWS: never[] = [];
export const openSessions = (s: State): SessionRow[] => s.sessions.open ?? NO_ROWS;
export const sessionRow = (id: number) => (s: State): SessionRow | undefined => openSessions(s).find((x) => x.id === id);
export const tabRow = (id: number) => (s: State): TabRow | undefined => s.tabs.items?.find((x) => x.id === id);
export const tabsOf = (session: number) => (s: State): TabRow[] => (s.tabs.items ?? NO_ROWS).filter((t) => t.session === session);
export const agentOf = (tab: number) => (s: State): AgentRow | undefined => s.agents.items?.find((a) => a.tab === tab);

const byAttention = (a: SessionRow, b: SessionRow) => a.sort_order.attention - b.sort_order.attention;
// Atlas is its own page, but one waiting for the user is listed with the rest.
export const tier = (name: SessionRow["attention_tier"]) => (s: State): SessionRow[] =>
  openSessions(s).filter((x) => x.attention_tier === name && (!x.home || name === "needs_you")).sort(byAttention);

// The agent tab a session's row speaks for: the one that needs the user, else its first.
export const leadAgent = (session: number) => (s: State): AgentRow | undefined => {
  const all = (s.agents.items ?? NO_ROWS).filter((a) => a.session === session);
  return all.find((a) => a.waiting) ?? all.find((a) => a.action_items?.length) ?? all.find((a) => a.question || a.state === "error") ?? all[0];
};

export const projectName = (id: number) => (s: State): string => s.workspaces.items?.find((p) => p.id === id)?.display ?? "";
export const projectCwd = (id: number) => (s: State): string => s.replica.projects.find((p) => p.id === id)?.cwd ?? "";
export const machineName = (no: number) => (s: State): string => (no ? s.workspaces.machines?.find((m) => m.no === no)?.name ?? `Machine ${no}` : "");
export const pending = (key: string) => (s: State): boolean => (s.ui.pending[key] ?? 0) > 0;
