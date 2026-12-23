// The replica of the core's State (src/core/state_wire.odin): state.full{version, state} gives
// every section, state.delta{version, sections} the sections that changed (null: it went). The page
// draws from the view stream (net/view.ts); this keeps what only State carries: a waiting
// confirmation's token and command, the projects' and sessions' folders, open documents
// (net/doc.ts) and the New session picker's harnesses.

export type Json = any;

export interface Project {
  id: number;
  machine: number;
  group: string;
  name: string;
  cwd: string;
  label: string;
  missing?: boolean;
}

export interface SessionFolder {
  id: number;
  cwd: string;
}
// The checkout whose files are shown for a folder (files_set_root).
export interface Checkout {
  base: string;
  path: string;
}

export interface PendingConfirmation {
  id?: number;
  token: string;
  summary: string;
  command: Json;
}

export interface WebNewChoice {
  harness: "pi" | "claude" | "codex" | "agy" | "copilot";
  label: string;
  account?: string; // "" = the core's pick
}
export interface WebNewChoices {
  machine: number; // 0 = this machine
  projects: WebNewChoice[];
  chats: WebNewChoice[];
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

  get projects(): Project[] {
    return this.sections.get("projects")?.projects ?? [];
  }
  get sessions(): SessionFolder[] {
    return (this.sections.get("sessions")?.open_sessions ?? []).map((x: Json) => ({ id: x.id, cwd: x.cwd ?? "" }));
  }
  get checkouts(): Checkout[] {
    return this.sections.get("view")?.files?.checkouts ?? [];
  }
  get confirmations(): PendingConfirmation[] {
    return this.sections.get("confirmations")?.pending_confirmations ?? [];
  }
  get choices(): WebNewChoices[] {
    return this.sections.get("web")?.new ?? [];
  }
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
