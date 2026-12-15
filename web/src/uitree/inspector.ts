// The phone's session Inspector (Phone Study 03, Deckhand-Handoff/Web-and-Phone.md "One
// inspector, two layouts") as data: what a session's side panels show, the drafts kept apart from
// the terminal's composer, the Questions list's groups, and the handoff guard. PhoneInspector.tsx
// draws it. Nothing here sends terminal input, takes focus or opens itself.

export type InspectorLevel = "collapsed" | "peek" | "expanded";
export const LEVELS: readonly InspectorLevel[] = ["collapsed", "peek", "expanded"];

export interface InspectorNote {
  id: string;
  author: string;
  text: string;
  fresh: boolean; // not read yet: the collapsed handle's dot
  pinned?: boolean;
}
export interface InspectorTodo {
  text: string;
  done: boolean;
}
export type WorkerState = "working" | "paused" | "stopped" | "waiting" | "idle" | "unknown" | "error";
export interface InspectorWorker {
  id: string;
  name: string;
  task: string;
  model: string;
  state: WorkerState;
  pinned?: boolean;
  sent?: readonly string[]; // what this page sent the worker (shown above its reply box)
}
export interface InspectorShell {
  id: string;
  title: string;
  status: string;
  output?: string | null; // undefined: not projected, null: fetching, "": confirmed empty
}
export interface InspectorUsage {
  name: string;
  pct: number;
}
export interface InspectorPanel {
  id: string;
  title: string;
  meta: string; // a short status ("Passed · Mod")
  provider: string; // who supplies it (a mod's id): shown as its origin
}
export interface Question {
  id: string;
  sessionId: number;
  sessionName: string;
  from: string; // the agent or Crew member asking
  title: string;
  body: string;
  choices: readonly string[];
  blocking: boolean | null; // null: whether the asker waits is not known
  answered?: string; // the harness says it was answered (with this)
  age?: string;
}
export interface InspectorModel {
  sessionId: number;
  sessionName: string;
  todos: readonly InspectorTodo[];
  crew: readonly InspectorWorker[];
  shells: readonly InspectorShell[];
  notes: readonly InspectorNote[];
  usage: readonly InspectorUsage[];
  panels: readonly InspectorPanel[];
  questions: readonly Question[]; // every session's: the list scopes them
}

export interface InspectorSummary {
  fresh: boolean;
  done: number;
  total: number;
  working: number;
  waiting: number;
  open: number; // open questions in this session
}

export function summary(m: InspectorModel): InspectorSummary {
  return {
    fresh: m.notes.some((n) => n.fresh),
    done: m.todos.filter((t) => t.done).length,
    total: m.todos.length,
    working: m.crew.filter((w) => w.state === "working").length,
    waiting: m.crew.filter((w) => w.state === "waiting").length,
    open: m.questions.filter((q) => !q.answered && q.sessionId === m.sessionId).length,
  };
}

export interface QuestionGroups {
  waiting: Question[]; // the asker waits for you (confirmed)
  continues: Question[];
  unknown: Question[];
  answered: Question[];
}

// The list's groups: one session's questions (sessionId) or every session's (null).
export function groupQuestions(qs: readonly Question[], sessionId: number | null): QuestionGroups {
  const g: QuestionGroups = { waiting: [], continues: [], unknown: [], answered: [] };
  for (const q of qs) {
    if (sessionId !== null && q.sessionId !== sessionId) continue;
    if (q.answered) g.answered.push(q);
    else if (q.blocking === true) g.waiting.push(q);
    else if (q.blocking === false) g.continues.push(q);
    else g.unknown.push(q);
  }
  return g;
}

// Drafts the Inspector and the Questions list keep: one per worker per session and one per
// question, never the terminal's own input.
export class SideDrafts {
  private m = new Map<string, string>();
  static worker(session: number, worker: string): string {
    return `w:${session}:${worker}`;
  }
  static question(id: string): string {
    return `q:${id}`;
  }
  get(k: string): string {
    return this.m.get(k) ?? "";
  }
  set(k: string, text: string): void {
    if (text) this.m.set(k, text);
    else this.m.delete(k);
  }
  clear(k: string): void {
    this.m.delete(k);
  }
  get size(): number {
    return this.m.size;
  }
  reset(): void {
    this.m.clear();
  }
}
export const sideDrafts = new SideDrafts();

// Explicit handoff (View here / Take Back): which page has the view. Only the user's tap takes it;
// a reconnect or a wake never does. Losing it stops input, drops decisions made before (their
// epoch is gone), keeps drafts here and never replays a send.
export class HandoffGuard {
  owner: boolean;
  epoch = 0;
  takeBackRequested = false; // the user tapped View here / Take Back: the link's next take is theirs
  private controlled: boolean;
  constructor(owner = true) {
    this.owner = owner;
    this.controlled = owner;
  }
  // The user's tap on View here / Take Back: the view comes back only once the link says this page
  // has it (the next follow(true) after the tap), never before the take succeeds.
  requestTakeBack(): void {
    if (!this.owner) this.takeBackRequested = true;
  }
  // The link's controlled flag, each render: losing it loses the view at once; having it regains
  // the view only after the user asked (a reconnect or a wake on its own never does). A take still
  // pending or refused (controlled stays false) keeps the request and sends nothing.
  follow(controlled: boolean): void {
    const was = this.controlled;
    this.controlled = controlled;
    if (was && !controlled) this.lose();
    if (controlled && this.takeBackRequested) {
      this.takeBackRequested = false;
      this.regain(true);
    }
  }
  // Another window, machine or browser has the view now.
  lose(): void {
    if (!this.owner) return;
    this.owner = false;
    this.epoch++;
  }
  // The link came back. byUser: the user tapped View here / Take Back; else (reconnect, wake,
  // a notification) the view stays where it is.
  regain(byUser: boolean): boolean {
    if (this.owner) return true;
    if (!byUser) return false;
    this.owner = true;
    this.epoch++;
    return true;
  }
  // A decision (an answer, an approval) shown at epoch: may it still go?
  current(epoch: number): boolean {
    return this.owner && epoch === this.epoch;
  }
}

// A reply to a Crew worker: its harness's own prompt command (a Claude tab's claude_prompt, a pi
// tab's pi_prompt), never the terminal's composer.
export function workerPrompt(worker: Pick<InspectorWorker, "id" | "model">, text: string): { type: "pi_prompt" | "claude_prompt"; tab_id: number; text: string } {
  return { type: worker.model === "Claude" ? "claude_prompt" : "pi_prompt", tab_id: Number(worker.id), text };
}

// What inspectorModel reads of the replica (state.ts Store): structural, so a test hands a plain
// object.
export interface InspectorSource {
  openSessions: readonly { id: number; title: string; home?: boolean }[];
  tabs(sessionId: number): readonly { id: number; kind: Record<string, unknown> | null; title: string; status: string; pinned?: boolean; agent: string; waiting: boolean; prog?: { title?: string } }[];
  modPanels: readonly { mod_id: string; session_id: number; panel_id: string; kind: string; title?: string }[];
  notices: { items?: readonly { id?: number | string; kind?: string; title?: string; read?: boolean; session?: number }[] } | undefined;
}

// A session's Inspector from the replica: its Crew (the agent tabs after the main one), its
// background shells, its unread updates and its mod panels. Todos, usage and questions have no
// source on the wire yet: empty, never invented.
export function inspectorModel(src: InspectorSource, sessionId: number): InspectorModel {
  const s = src.openSessions.find((x) => x.id === sessionId);
  const tabs = src.tabs(sessionId);
  const kindOf = (t: { kind: Record<string, unknown> | null }) => Object.keys(t.kind ?? {})[0] ?? "";
  const crew: InspectorWorker[] = tabs
    .slice(1)
    .filter((t) => ["pi", "claude", "pi_tab", "claude_tab"].includes(kindOf(t)))
    .map((t) => ({
      id: String(t.id),
      name: t.title || "Agent",
      task: t.prog?.title ?? "",
      model: kindOf(t).startsWith("claude") ? "Claude" : "pi",
      pinned: t.pinned,
      state: t.status === "exited" ? "stopped" : t.waiting ? "waiting" :
        t.agent === "working" || t.agent === "idle" || t.agent === "error" ? t.agent : "unknown",
    }));
  const shells: InspectorShell[] = tabs
    .filter((t) => ["shell", "shell_tab"].includes(kindOf(t)))
    .map((t) => ({ id: String(t.id), title: t.title || "Shell", status: ({ running: "Running", exited: "Stopped", not_started: "Not started" } as Record<string, string>)[t.status] ?? "Unknown" }));
  const notes: InspectorNote[] = (src.notices?.items ?? [])
    .filter((n) => n.session === sessionId)
    .map((n) => ({ id: String(n.id ?? ""), author: n.kind ?? "update", text: n.title ?? "", fresh: !n.read }));
  const panels: InspectorPanel[] = src.modPanels
    .filter((p) => p.session_id === sessionId)
    .map((p) => ({ id: `${p.mod_id}:${p.panel_id}`, title: p.title || p.panel_id, meta: p.kind, provider: p.mod_id }));
  return { sessionId, sessionName: s?.title ?? "", todos: [], crew, shells, notes, usage: [], panels, questions: [] };
}
