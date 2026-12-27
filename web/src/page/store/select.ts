// What the screens read out of the views: rows, their order, and what belongs to what. Nothing here is kept.

import type { AgentId, AgentRow, JobRow, Line, MachineRow, PluginStyle, ProjectId, ProjectRow, SessionId, SessionRow, TabId, TabRow, TabShows, Views } from "../../net/protocol.ts";

type Rows<K extends string, R> = { readonly [key in K]?: R } | undefined;
export const rowsOf = <K extends string, R>(rows: Rows<K, R>): R[] => Object.values(rows ?? {}) as R[];

// ---- order

interface Used {
  readonly pinned?: number;
  readonly used?: number;
  readonly created?: number;
}
/** Those that are pinned in their own order, and then what was used last. */
const byUse = (a: Used, b: Used) => (a.pinned ?? Infinity) - (b.pinned ?? Infinity) || lastUse(b) - lastUse(a);
const lastUse = ({ used, created }: Used) => used ?? created ?? 0;

/** The core has its own order for them, of all machines. */
export function everyProject({ projects, workspaces }: Views): ProjectRow[] {
  const places = new Map(workspaces?.order.map((id, place) => [id, place]));
  const place = (it: ProjectRow) => places.get(it.project) ?? Infinity;
  return rowsOf(projects).sort((a, b) => place(a) - place(b) || 0);
}
export const projects = (views: Views): ProjectRow[] => everyProject(views).filter((it) => !it.hidden);

// ---- sessions

const isAtlas = (views: Views, id: SessionId) => views.atlas?.session === id;
/** Nothing from a previous package, a paused plugin or one waiting for approval. */
export const activePlugins = ({ plugins, settings }: Views) => !settings?.plugins_on || settings.plugins_paused ? [] : rowsOf(plugins).filter(({ about }) =>
  about.state === "running" && !about.archived && (!about.approved || about.approved === about.package));
// One index for every list and row reading this immutable view.
const bySession = new WeakMap<Views, ReadonlyMap<SessionId, PluginStyle>>();
export function sessionStyles(views: Views): ReadonlyMap<SessionId, PluginStyle> {
  const known = bySession.get(views);
  if (known) return known;
  const styles = new Map<SessionId, PluginStyle>();
  for (const { shown } of activePlugins(views)) for (const style of shown.styles) {
    if (style.on.kind === "session") styles.set(style.on.session, { ...styles.get(style.on.session), ...style });
  }
  bySession.set(views, styles);
  return styles;
}
/** A tab behind the one in front can be waiting too. Never let a plugin put it out of reach. */
function protectedRow(views: Views, row: SessionRow) {
  const needs = (mark: string) => ["waiting", "question", "error"].includes(mark);
  return needs(row.mark) || views.attention?.rows.some((it) => it.session === row.session) || row.tabs.some((id) => {
    const tab = views.tabs?.[id], activity = agentOf(views, id)?.activity;
    return !tab || needs(tab.mark) || activity?.state === "needs_user" || (activity?.state === "idle" && (activity.after === "question" || activity.after === "failed")) ||
      (activity?.state === "exited" && activity.outcome.result === "failed") ||
      (tab.shows.kind === "agent" && tab.shows.action_items?.some((it) => it.state.state === "open"));
  });
}
/** The open ones. Atlas has a page of its own. */
export function sessions(views: Views): SessionRow[] {
  const styles = sessionStyles(views), order = (it: SessionRow) => styles.get(it.session)?.order ?? 0;
  return rowsOf(views.sessions).filter((it) => !it.hidden && !isAtlas(views, it.session) &&
    (!views.settings?.plugins_hide_rows || !styles.get(it.session)?.hidden || protectedRow(views, it))).sort((a, b) => order(a) - order(b) || byUse(a, b));
}
/** A session without a project is a chat, and those are together in a place of their own. */
export const CHATS = "chats";
export type Space = ProjectId | typeof CHATS;
/** `revision`: as it was when the user chose it, so that nothing starts in another folder that has its name by then: the core refuses. */
export type Picked = { readonly space: Space; readonly revision?: Line };
export const spaceOf = ({ project }: { readonly project?: ProjectId }): Space => project ?? CHATS;
export const sessionsIn = (space: Space) => (views: Views): SessionRow[] => sessions(views).filter((it) => spaceOf(it) === space);
/** Those that aren't among what needs the user: at work, or not. */
export function atRest(views: Views, isWorking: boolean): SessionRow[] {
  const needing = new Set(views.attention?.rows.map((it) => it.session));
  return sessions(views).filter((it) => !needing.has(it.session) && (it.mark === "working") === isWorking);
}
export const canClose = (views: Views, { session }: SessionRow): boolean => !isAtlas(views, session);

/** Conversations of this place that aren't open, the last one first. */
export const earlier = (space: Space) => ({ history }: Views) => rowsOf(history).filter((it) => spaceOf(it) === space && !it.hidden && !it.gone).sort((a, b) => byUse({ ...a, used: a.changed }, { ...b, used: b.changed }));

// ---- tabs and their agents

export const tabsOf = (session: SessionId | null) => ({ sessions, tabs }: Views): TabRow[] => (sessions?.[session!]?.tabs ?? []).map((id) => tabs?.[id]).filter((it) => it !== undefined);
/** The main one goes only with its session, and one of Atlas's never. */
export const isClosable = ({ sessions }: Views, tab: TabRow): boolean => !tab.pinned && sessions?.[tab.session]?.main !== tab.tab;
export type AgentTab = Extract<TabShows, { kind: "agent" }>;
export const agentTab = ({ tabs }: Views, tab: TabId | null | undefined): AgentTab | null => {
  const shows = tabs?.[tab!]?.shows;
  return shows?.kind === "agent" ? shows : null;
};
export const agentOf = (views: Views, tab: TabId | null | undefined): AgentRow | undefined => views.agents?.[agentTab(views, tab)?.agent!];
/** The one that leads a session, and whether it doesn't run. */
export function leader(views: Views, row: SessionRow | undefined): { readonly agent: `agt_${string}` | null; readonly isOff: boolean } {
  const agent = (agentTab(views, row?.main)?.agent ?? null) as `agt_${string}` | null;
  return { agent, isOff: ["exited", "not_started"].includes(views.agents?.[agent as AgentId]?.activity.state ?? "") };
}
/** Whether a document that this tab shows has text that isn't in its file. */
export const hasUnsaved = ({ docs }: Views, { shows }: TabRow): boolean => {
  const row = shows.kind === "doc" ? docs?.[shows.doc!] : undefined;
  return row !== undefined && row.saved !== row.rev;
};

// ---- machines

/** Of something on another machine, which one. An id says it itself. */
export const machineIn = (id: string): string | null => id.split("@")[1] ?? null;
export const isOn = (machine: MachineRow | null) => ({ project }: ProjectRow): boolean => machineIn(project) === (machine?.machine ?? null);
export const machineName = ({ workspaces }: Views, id: string): string => {
  const machine = machineIn(id);
  return machine === null ? "" : (workspaces?.machines.find((it) => it.machine === machine)?.name ?? "Another machine");
};
export const spaceName = ({ projects }: Views, space: Space): string => (space === CHATS ? "Chats" : (projects?.[space]?.name ?? ""));

/** Another machine's jobs are read here, and changed there. */
export const jobsHere = ({ jobs }: Views): JobRow[] => (jobs?.jobs ?? []).filter((it) => machineIn(it.job) === null);

/** How many of these need the user. */
export function needing({ attention }: Views, of: readonly SessionRow[]): number {
  const those = new Set(attention?.rows.map((it) => it.session));
  return of.filter((it) => those.has(it.session)).length;
}
