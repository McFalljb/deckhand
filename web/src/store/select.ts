// What the views read out of the slices. Each returns the store's own objects, or a list for
// useApp(select, shallow).

import type { AgentRow, ProjectRow, SessionRow, State, TabRow } from "./types.ts";

export const currentSession = (s: State): number => s.ui.focus?.session ?? s.desk.current_session ?? 0;
export const currentTab = (s: State): number => s.ui.focus?.tab || s.desk.active_tab || 0;

const NO_ROWS: never[] = [];
export const openSessions = (s: State): SessionRow[] => s.sessions.open ?? NO_ROWS;
export const sessionRow = (id: number) => (s: State): SessionRow | undefined => openSessions(s).find((x) => x.id === id);
export const tabRow = (id: number) => (s: State): TabRow | undefined => s.tabs.items?.find((x) => x.id === id);
export const tabsOf = (session: number) => (s: State): TabRow[] => (s.tabs.items ?? NO_ROWS).filter((t) => t.session === session);
// A session's main tab goes only with the session (core session_main_tab: its first). tabs.main_tab
// is the core's current session's; until the core followed a tap, the first tab stands for it.
export const mainTab = (session: number) => (s: State): number => (session === s.desk.current_session ? s.tabs.main_tab : tabsOf(session)(s)[0]?.id) ?? 0;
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
// The folder the open session's files are under, as the core's own Files list has it
// (ui_view_files.odin uv_files_root): the session's, else (Atlas) the selected project's, and the
// checkout picked for that one. "": not on the core's machine, or not known.
export const filesRoot = (s: State): string => {
  const row = sessionRow(currentSession(s))(s);
  if (!row || row.machine !== 0) return "";
  const own = row.home ? { cwd: "" } : s.replica.sessions.find((x) => x.id === row.id);
  if (!own) return "";
  const base = own.cwd || (s.replica.projects.find((p) => p.id === s.workspaces.selected && p.machine === 0)?.cwd ?? "");
  return s.replica.checkouts.find((c) => c.base === base)?.path ?? base;
};
// The core lists Chats apart from its projects (listed: false); here they are one list.
export const pickable = (p: ProjectRow): boolean => p.group === "chats" || p.listed !== false;
export const machineName = (no: number) => (s: State): string => (no ? s.workspaces.machines?.find((m) => m.no === no)?.name ?? `Machine ${no}` : "");
export const pending = (key: string) => (s: State): boolean => (s.ui.pending[key] ?? 0) > 0;
