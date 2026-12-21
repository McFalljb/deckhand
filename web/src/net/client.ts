// The page's one door to its core: the link, the view stream into the store, and running commands.
// A command goes only while this page has the view and only when the core takes it from a browser
// (the hello's methods: web_may_run), so no control can end in the Mac's own refusal. What a
// command does shows at once where that is certain (a focus), its button is busy until the answer,
// and a refusal is a toast.

import { pairKey } from "../api.ts";
import { Link, type LinkHooks, type LinkStatus, type Result, type WindowRequest } from "../link.ts";
import { canAct, connectionNext, stillMine, type ConnectionEvent } from "../store/connection.ts";
import { clearViews, patch, share, type AppStore } from "../store/store.ts";
import type { Drawer, Overlay, Page, PendingConfirmationRow, State } from "../store/types.ts";
import type { DocLink } from "./doc.ts";
import { ViewStream } from "./view.ts";

export interface Command {
  type: string;
  [arg: string]: unknown;
}
export interface RunOptions {
  key?: string; // the control's busy mark (default: the command's type)
  quiet?: boolean; // the caller says a failure itself
  focus?: State["ui"]["focus"]; // shown as focused until the answer
}

const TOAST_MS = 3500;
const TOAST_ERR_MS = 7000;
export const MAC_ONLY = "Only available in Deckhand's own window";

export class Client {
  readonly link: Link;
  readonly stream: ViewStream;
  // the documents' way to the core (net/doc.ts), past the same checks as run()
  readonly docs: DocLink;
  private toastId = 0;
  private offs: (() => void)[] = [];

  constructor(
    readonly store: AppStore,
    // a terminal's grid for the core (window.request term_fit), and tests' own link
    private fit: (tab: number | null) => Record<string, unknown> | null = () => null,
    makeLink: (hooks: LinkHooks) => Link = (hooks) => new Link(hooks),
  ) {
    this.link = makeLink({
      status: (s) => this.onStatus(s),
      toast: (text, err) => this.toast(text, err),
      request: (req) => this.onRequest(req),
      up: () => this.stream.start(),
    });
    this.stream = new ViewStream(this.link, store);
    this.docs = {
      run: async (c) => {
        const error = this.refusal((c as Command).type);
        return error ? { ok: false, error } : this.link.run(c);
      },
      onJson: (type, fn) => this.link.onJson(type, fn),
      store: this.link.store,
      can: (type) => this.can(type),
      live: () => canAct(this.state.connection),
      pairing: () => (this.state.connection.phase === "unpaired" ? null : pairKey()),
      parked: new Map(),
    };
    this.offs.push(this.link.store.subscribe(() => this.syncReplica()));
  }

  dispose(): void {
    for (const off of this.offs) off();
    this.stream.dispose();
    this.link.dispose();
  }

  get state(): State {
    return this.store.getState();
  }

  // ---- the view's owner ----

  private go(e: ConnectionEvent): void {
    const { connection } = this.state;
    const next = connectionNext(connection, e);
    if (next !== connection) this.store.setState({ connection: next });
  }

  private onStatus(s: LinkStatus): void {
    this.go(s);
    if (s.kind === "up") {
      patch(this.store, "connection", { host: this.link.host, methods: this.link.methods });
      return;
    }
    this.stream.stop();
    if (s.kind === "unpaired") {
      clearViews(this.store);
      this.docs.parked?.clear();
    }
  }

  // The user's own Take view here: the only way it comes back from another window.
  take(): void {
    this.go({ kind: "take" });
    this.link.takeBack();
  }
  // Leave it where it is: the last view stays, inert.
  wait(): void {
    this.go({ kind: "wait" });
  }
  // Just paired: the user wants the sessions here.
  paired(): void {
    this.go({ kind: "take" });
    this.link.start(true);
  }

  // The server says this browser is not paired.
  unpaired(): void {
    this.onStatus({ kind: "unpaired" });
  }

  // ---- commands ----

  can(type: string): boolean {
    return this.state.connection.methods.has(type);
  }

  // Why a command does not go ("": it does).
  private refusal(type: string): string {
    return !canAct(this.state.connection) ? "not connected" : this.can(type) ? "" : MAC_ONLY;
  }

  async run(command: Command, o: RunOptions = {}): Promise<Result> {
    const refused = this.refusal(command.type);
    if (refused) {
      if (refused === MAC_ONLY && !o.quiet) this.toast(MAC_ONLY, true);
      return { ok: false, error: refused };
    }
    const key = o.key ?? command.type;
    const focus = o.focus ?? null;
    this.busy(key, 1);
    if (focus) patch(this.store, "ui", { focus });
    const r = await this.link.run(command);
    this.busy(key, -1);
    // the delta came before the answer: the core's own focus shows now (or, refused, the old one)
    if (focus && this.state.ui.focus === focus) patch(this.store, "ui", { focus: null });
    const error = r.ok ? "" : r.error || "That did not work";
    this.store.setState((s) => ({ web_result: { seq: s.web_result.seq + 1, command: command.type, ok: r.ok, error } }));
    // a close with comments not sent yet: the user says what becomes of them (Sheets.tsx)
    if (error === "pending_comments") this.overlay({ closing: command });
    // needs_confirmation: it waits in the confirmation bar
    else if (error && !o.quiet && error !== "needs_confirmation" && error !== "not connected") this.toast(error, true);
    return r;
  }

  private busy(key: string, by: number): void {
    const { [key]: n = 0, ...rest } = this.state.ui.pending;
    patch(this.store, "ui", { pending: n + by > 0 ? { ...rest, [key]: n + by } : rest });
  }

  focusSession(id: number): void {
    const row = this.state.sessions.open?.find((x) => x.id === id);
    this.show();
    void this.run({ type: "focus_session", session: id, reopen: true }, { focus: { session: id, tab: row?.active_tab ?? 0 } });
  }

  focusTab(id: number, session: number): void {
    this.show();
    void this.run({ type: "focus_tab", tab_id: id }, { focus: { session, tab: id } });
  }

  // A command that makes or opens a session or a tab: shown once it did.
  async open(command: Command, key?: string): Promise<boolean> {
    const r = await this.run(command, { key });
    if (r.ok) this.show();
    return r.ok;
  }

  // Runs what the user read and confirmed, never what replaced it, and never once the view went.
  confirm(c: PendingConfirmationRow, epoch: number): void {
    const { connection, replica } = this.state;
    if (!stillMine(connection, epoch) || replica.confirmations[0]?.token !== c.token) return;
    if (!c.command || typeof c.command !== "object") return this.toast("Confirm this one at the Mac, or cancel it here", true);
    void this.run({ ...c.command, confirm: c.token });
  }

  // ---- the page ----

  page(page: Page): void {
    patch(this.store, "ui", { page, session: false, drawer: "", project: 0, job: "" });
  }
  space(project: number): void {
    patch(this.store, "ui", { page: "spaces", session: false, drawer: "", project });
  }
  job(job: string): void {
    patch(this.store, "ui", { page: "jobs", session: false, drawer: "", job });
  }
  // The open session on screen.
  show(): void {
    patch(this.store, "ui", { page: this.state.ui.page === "spaces" ? "spaces" : "now", session: true, files: false, drawer: "", palette: null });
  }
  toggle(side: "sidebar" | "inspector"): void {
    patch(this.store, "ui", { [side]: !this.state.ui[side] });
  }
  files(files: boolean): void {
    patch(this.store, "ui", { files, drawer: "" });
  }
  drawer(drawer: Drawer): void {
    patch(this.store, "ui", { drawer, palette: null });
  }
  palette(query: string | null): void {
    patch(this.store, "ui", { palette: query, drawer: "" });
  }
  overlay(o: Partial<Overlay>): void {
    patch(this.store, "ui", { overlay: { ...this.state.ui.overlay, ...o } });
  }

  toast(text: string, err = false): void {
    const id = ++this.toastId;
    patch(this.store, "ui", { toasts: [...this.state.ui.toasts.slice(-2), { id, text, err }] });
    const t = setTimeout(() => patch(this.store, "ui", { toasts: this.state.ui.toasts.filter((x) => x.id !== id) }), err ? TOAST_ERR_MS : TOAST_MS);
    (t as { unref?: () => void }).unref?.(); // node's: a test does not wait for it
  }

  // ---- what the core asks or says ----

  private onRequest(req: WindowRequest): Record<string, unknown> | null {
    switch (req.op) {
      case "term_fit":
        return this.fit(typeof req.tab_id === "number" ? req.tab_id : null);
      case "clipboard_set":
        if (typeof req.text === "string") this.overlay({ copy: req.text });
        return { ok: true };
      case "open_url":
        if (typeof req.text === "string") this.overlay({ link: req.text });
        return { ok: true };
      case "notify":
        this.toast([req.text, req.message].filter(Boolean).join(": "));
        return { ok: true };
    }
    return null; // not a browser's: answered {ok:false}
  }

  private syncReplica(): void {
    const s = this.link.store, cur = this.state.replica;
    const next = share(cur, { confirmations: s.confirmations, projects: s.projects, choices: s.choices, sessions: s.sessions, checkouts: s.checkouts });
    if (next !== cur) this.store.setState({ replica: next });
  }
}
