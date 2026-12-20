// The replica of the core's State (src/core/state_wire.odin): state.full{version, state} gives
// every section, state.delta{version, sections} the sections that changed (null: it went). A
// section is plain JSON in State's own shape: field names as in the Odin structs, enums as
// lowercased names, unions as {"<variant>": value}.
//
// Sections read by the browser shell: projects, sessions, docs, settings, confirmations, machines,
// web (New session harness choices for InspectUI), per open session "tabs:<id>" and "webst:<id>".

export type Json = any;

export interface Project {
  id: number;
  machine: number;
  group: string;
  name: string;
  cwd: string;
  label: string;
  missing?: boolean;
  temp?: boolean;
  repo?: boolean;
  parent?: number;
}

export interface ProgSummary {
  state: string;
  kind: string;
  progress?: number;
  title?: string;
  msg?: string;
  at?: number;
}

export interface AtlasViewTabKind {
  view: string;
}

export interface Tab {
  id: number;
  machine: number;
  kind: (Record<string, Json> & { atlas_view_tab?: AtlasViewTabKind }) | null;
  title: string;
  pinned?: boolean;
  pane?: number;
  exit?: { known: boolean; code: number; signal: number };
  live?: Json;
  reload?: Json;
  status: string; // running | exited | not_started
  agent: string; // unknown | idle | working | error
  waiting: boolean;
  question: boolean;
  unseen: boolean;
  prog?: ProgSummary;
  status_since?: number;
  has_term?: boolean;
  output_recent?: boolean;
}

export interface OpenSession {
  id: number;
  machine: number;
  agent: string; // pi | claude | files (a project's open files, no agent)
  pi_session_id: string;
  project_id: number;
  cwd: string;
  active_tab: number;
  missing?: boolean;
  home?: boolean;
  title: string;
  shown_at?: number;
  comments?: { id: number; what: string; text: string; resolved?: boolean }[];
  origin_job?: string; // a job run opened it (its id; "" = none)
  origin_run?: string; // ...and that run
}

export interface PendingConfirmation {
  token: string;
  summary: string;
  command: Json;
  class: string;
  caller: Json;
}

export interface MachineView {
  no: number;
  name: string;
  status: string;
  error?: string;
  version?: string;
  os?: string;
}

export interface WebView {
  new?: WebNewChoices[]; // the New session picker's harnesses, per machine (web_view_new_choices)
}
export interface WebNewChoice {
  harness: "pi" | "claude" | "codex" | "agy" | "copilot";
  label: string;
  account?: string; // "" = the core's pick
}
export interface WebNewTab {
  account: string; // "" = the core's pick
  name: string; // the account's label while there are several, else ""
}
export interface WebNewChoices {
  machine: number; // 0 = this machine
  projects: WebNewChoice[];
  chats: WebNewChoice[];
  claude_tab?: WebNewTab[]; // New Claude tab there ([] = not installed)
  codex_tab?: WebNewTab[];
  copilot_tab?: WebNewTab[];
  note: string; // why a list is empty
  project_rows?: { project: number; rows: WebNewChoice[] }[]; // a project whose picker is not its kind's list (its last used account first)
}

export class Store {
  version = 0;
  stale = false;
  sections = new Map<string, Json>();
  private listeners = new Set<() => void>();

  // state.full: every section, replacing what was there.
  applyFull(msg: Json): boolean {
    if (!msg || typeof msg.state !== "object" || msg.state === null) return false;
    this.sections = new Map(Object.entries(msg.state));
    this.marksStamp++;
    this.version = Number(msg.version) || 0;
    this.stale = false;
    this.changed();
    return true;
  }

  // state.delta: the changed sections, null for one that went. False: not taken (no state.full yet,
  // or a malformed message), and the caller asks for state.full again.
  applyDelta(msg: Json): boolean {
    if (!msg || typeof msg.sections !== "object" || msg.sections === null) return false;
    if (this.sections.size === 0) return false;
    for (const [k, v] of Object.entries(msg.sections)) {
      if (k.startsWith("webst:")) this.marksStamp++;
      if (v === null) this.sections.delete(k);
      else this.sections.set(k, v);
    }
    this.version = Number(msg.version) || this.version;
    this.changed();
    return true;
  }

  markStale(v: boolean): void {
    const next = v && this.ready;
    if (this.stale === next) return;
    this.stale = next;
    this.changed();
  }

  clear(): void {
    this.sections.clear();
    this.marksStamp++;
    this.version = 0;
    this.stale = false;
    this.changed();
  }

  get ready(): boolean {
    return this.sections.size > 0;
  }

  subscribe(fn: () => void): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }

  private changed(): void {
    for (const fn of this.listeners) fn();
  }

  // ---- readers ----

  private sec(name: string): Json {
    return this.sections.get(name) ?? {};
  }

  get projects(): Project[] {
    return this.sec("projects").projects ?? [];
  }
  get docs(): { id: number; path: string; tabs: number[] }[] {
    return this.sec("docs").docs ?? [];
  }
  get openSessions(): OpenSession[] {
    return this.sec("sessions").open_sessions ?? [];
  }
  get currentSession(): number {
    return this.sec("sessions").current_session ?? 0;
  }
  get confirmations(): PendingConfirmation[] {
    return this.sec("confirmations").pending_confirmations ?? [];
  }
  get machines(): MachineView[] {
    const m = this.sections.get("machines");
    return (m && m.machines) ?? [];
  }
  get settings(): Json {
    return this.sec("settings").settings ?? {};
  }
  get web(): WebView | null {
    return this.sections.get("web") ?? null;
  }

  tabs(sessionId: number): Tab[] {
    return this.sections.get("tabs:" + sessionId) ?? [];
  }

  // A tab's status mark as the core computed it (webst:<session>: [dot, mark, progress %, what it waits for]).
  tabMark(tabId: number): [string, string, number, string?] | undefined {
    if (this.marksAt !== this.marksStamp) {
      this.marks.clear();
      for (const [k, v] of this.sections) if (k.startsWith("webst:") && v?.tabs) for (const [id, m] of Object.entries(v.tabs)) this.marks.set(Number(id), m as [string, string, number, string?]);
      this.marksAt = this.marksStamp;
    }
    return this.marks.get(tabId);
  }
  private marks = new Map<number, [string, string, number, string?]>();
  private marksAt = -1;
  private marksStamp = 0;

  session(id: number): OpenSession | undefined {
    return this.openSessions.find((s) => s.id === id);
  }

  project(id: number): Project | undefined {
    const ps = this.projects;
    if (ps !== this.byIdOf) {
      this.byIdOf = ps;
      this.byId = new Map(ps.map((p) => [p.id, p]));
    }
    return this.byId.get(id);
  }
  private byIdOf: Project[] | null = null;
  private byId = new Map<number, Project>();

  tab(id: number): { session: OpenSession; tab: Tab } | undefined {
    for (const s of this.openSessions) {
      const t = this.tabs(s.id).find((x) => x.id === id);
      if (t) return { session: s, tab: t };
    }
    return undefined;
  }
}

export type AgentTabKind = "pi" | "claude" | "codex" | "agy" | "copilot";

// The variant name of a tab's kind union: "pi_tab", "shell_tab", "claude_tab", "agy_tab", "copilot_tab", "editor_tab", …
export function tabKind(t: Tab): string {
  if (!t.kind || typeof t.kind !== "object") return "";
  return Object.keys(t.kind)[0] ?? "";
}

export function agentTabKind(t: Tab | undefined | null): AgentTabKind | null {
  if (!t) return null;
  const k = tabKind(t);
  if (k === "pi_tab") return "pi";
  if (k === "agy_tab") return "agy";
  if (k === "copilot_tab") return "copilot";
  if (k === "claude_tab") return (t.kind as any)?.claude_tab?.codex ? "codex" : "claude";
  return null;
}

// A pane's stream the core closed (Kind.Close: its tab's process went). When the tab runs again
// (Restart: a new process, a new terminal) the pane attaches to it. Bounded: a stream attached and
// closed again with no bytes (another machine's terminal that is not there) is tried at most
// REOPEN_TRIES times; bytes on the new channel (live) or the tab leaving running (a new process
// to come) start the count again, so a reattach that failed never blocks the next Restart. A tab
// still exited keeps its last output under the exit bar.
export const REOPEN_TRIES = 3;
export class ReopenGuard {
  private tries = 0;
  // the tab's status now (and on each change): not running gives the next process its tries
  status(s: string | undefined): void {
    if (s !== "running") this.tries = 0;
  }
  // bytes came on the attached channel: the stream works
  live(): void {
    this.tries = 0;
  }
  // after a close or a status change: attach again now?
  want(status: string | undefined, attachable: boolean): boolean {
    this.status(status);
    if (status !== "running" || !attachable || this.tries >= REOPEN_TRIES) return false;
    this.tries++;
    return true;
  }
}
