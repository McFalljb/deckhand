// The browser's link to its core: one WebSocket at /ws, one corewire frame per binary message.
// Channel 0 is JSON (the window's link, docs/PROTOCOL.md §5a); channels ≥ 1 are terminal streams
// (term.ts). The link says hello, subscribes to the state stream, runs commands, answers the few
// window.requests a browser can, and reconnects when the socket goes.

import { decodeFrame, encodeFrame, JSON_CHANNEL, jsonFrame, Kind, text, type Frame } from "./wire.ts";
import { Store } from "./state.ts";
import { forgetKey, pairKey, whoami } from "./api.ts";

export const PROTOCOL_VERSION = 1;

// The hello a browser says on the socket (docs/PROTOCOL.md §5b). The cookie got it through the
// upgrade (a bad one is refused there, 401 or 403); the hello carries this page's key, which the
// core checks before it attaches the link (a wrong one: close code CLOSE_KEY). The reply is a
// `result` with this id: data {core, version, generation, features, methods, name, machine,
// snapshot, build, web, framed}. take: its user asked for the view (View here, Take back, the
// first connect after pairing); without it the core leaves the Mac's window attached and says
// web.taken by the window instead.
export function helloMessage(key: string, take = false): object {
  const m = { v: PROTOCOL_VERSION, id: "hello", type: "hello", framed: true, peer: "web", snapshot: ["vt"], key };
  return take ? { ...m, take: true } : m;
}

// The core's close code for a hello without this browser's key: pair again.
export const CLOSE_KEY = 4401;

export interface Result {
  ok: boolean;
  error?: string;
  data?: any;
  created_id?: number;
  pending?: boolean;
  needs_confirmation?: { summary: string; by: string; token?: string };
}

export type LinkStatus =
  | { kind: "connecting" }
  | { kind: "up" }
  | { kind: "reconnecting"; why: string }
  | { kind: "displaced"; by: string } // another window, machine or browser took the core: Take back ("" = this machine's window)
  | { kind: "unpaired" }
  | { kind: "stopped"; why: string }; // the core ended on purpose

export interface WindowRequest {
  op: string;
  [k: string]: any;
}

export interface LinkHooks {
  status(s: LinkStatus): void;
  toast(text: string, err: boolean): void;
  // a window.request other than the ones the link handles; returns the reply's fields, or null
  request(req: WindowRequest): Record<string, any> | null;
  // the link came up again (after a state.full): re-attach what is shown
  up(): void;
}

const RECONNECT_FIRST = 100; // a link that was up a while dials again this soon once, then backs off from RECONNECT_MIN
const UP_STEADY = 1000; // up at least this long: a drop is a blip (shorter: a core dropping each link backs off)
const RECONNECT_MIN = 1000;
const RECONNECT_MAX = 15000;
export const PING_WAKE_TIMEOUT = 2500; // foreground/online/pageshow: wait this long for pong or any frame before reconnecting
export const HEARTBEAT_INTERVAL = 22000; // while visible and idle: send a heartbeat ping this often
export const HEARTBEAT_TIMEOUT = 3000; // periodic heartbeat deadline before forcing reconnect
const COMMAND_TIMEOUT = 30000;
const TAKE_FOR = 20000; // a View here's redials say take this long after the tap, then a plain hello

export class Link {
  readonly store = new Store();
  private ws: WebSocket | null = null;
  private helloDone = false;
  private awaitingFull = false; // hello succeeded on this socket, waiting for its state.full (stale snapshot kept in place)
  private core = ""; // the hello's core id this page was loaded against
  private nextId = 1;
  private waiting = new Map<string, { resolve: (r: Result) => void; timer: number }>();
  private finishing = new Map<number, (r: Result) => void>();
  private channels = new Map<number, (f: Frame) => void>();
  // each socket's number: a terminal channel is that socket's only (a channel number on the next
  // one is another stream's); termstream.ts attaches again on a new one
  serial = 0;
  private jsonHandlers = new Map<string, Set<(m: any) => void>>();
  private retryMs = RECONNECT_MIN;
  private upAt = 0; // when this connection's state.full came (0: not yet)
  private retryTimer = 0;
  private heartbeatTimer = 0;
  private pingTimer = 0;
  private pingDeadline = 0;
  private hold = false; // displaced, unpaired or stopped: no reconnect until asked
  // when the user asked for the view (View here, Take back, just paired; 0: not): each hello says
  // take until one is answered, for TAKE_FOR at most and not once the page was hidden, so a redial
  // of the back-off, the network coming back or the phone waking never takes it without a tap
  private takeAt = 0;
  private statusNow: LinkStatus = { kind: "connecting" };
  private readonly handleVisibility = () => this.onVisibility();
  private readonly handleOnline = () => this.wake();
  private readonly handlePageShow = (ev?: PageTransitionEvent) => {
    if (ev?.persisted || this.helloDone || this.store.ready) this.wake();
  };

  // the hello's features (ui_tree_v1, doc_service_v1, …): what this core serves
  features: readonly string[] = [];
  uiProject = 0; // project containing the running development build’s ui/

  private hooks: LinkHooks;
  constructor(hooks: LinkHooks) {
    this.hooks = hooks;
    document.addEventListener("visibilitychange", this.handleVisibility);
    window.addEventListener("online", this.handleOnline);
    window.addEventListener("pageshow", this.handlePageShow);
  }

  get status(): LinkStatus {
    return this.statusNow;
  }

  get up(): boolean {
    return this.helloDone && !this.awaitingFull && this.ws?.readyState === WebSocket.OPEN;
  }

  dispose(): void {
    this.hold = true;
    window.clearTimeout(this.retryTimer);
    this.retryTimer = 0;
    this.dropSocket();
    document.removeEventListener?.("visibilitychange", this.handleVisibility);
    window.removeEventListener?.("online", this.handleOnline);
    window.removeEventListener?.("pageshow", this.handlePageShow);
  }

  // take: the user started it (just paired): the view comes here even from the Mac's window.
  start(take = false): void {
    this.hold = false;
    this.takeAt = take ? Date.now() : 0;
    this.connect();
  }

  // View here (Take back): a hello with take, so the core gives this browser the view, from the
  // Mac's window too. A connect of the link's own (a page load, a redial) never takes it from there.
  takeBack(): void {
    this.hold = false;
    this.takeAt = Date.now();
    this.retryMs = RECONNECT_MIN;
    this.connect();
  }

  // ---- sending ----

  sendJson(msg: object): boolean {
    return this.sendRaw(jsonFrame({ v: PROTOCOL_VERSION, ...msg }));
  }

  sendFrame(channel: number, kind: number, payload?: Uint8Array): boolean {
    return this.sendRaw(encodeFrame(channel, kind, payload));
  }

  private sendRaw(b: Uint8Array): boolean {
    if (!this.ws || this.ws.readyState !== WebSocket.OPEN) return false;
    this.ws.send(b);
    return true;
  }

  // Runs a command as the user. Resolves with its result, or for one that answered `pending`
  // with its `finished`. Never rejects: a link that goes answers {ok:false}.
  run(command: object): Promise<Result> {
    if (!this.up) return Promise.resolve({ ok: false, error: "not connected" });
    const id = "c" + this.nextId++;
    return new Promise<Result>((resolve) => {
      const timer = window.setTimeout(() => {
        this.waiting.delete(id);
        resolve({ ok: false, error: "no answer from Deckhand" });
      }, COMMAND_TIMEOUT);
      this.waiting.set(id, { resolve, timer });
      this.sendJson({ type: "command", id, now: true, command });
    });
  }

  onChannel(channel: number, fn: ((f: Frame) => void) | null): void {
    if (fn) this.channels.set(channel, fn);
    else this.channels.delete(channel);
  }

  // A JSON message type the link does not handle itself (term.attached, term.scroll): every
  // listener gets it. Returns the way to stop listening.
  onJson(type: string, fn: (m: any) => void): () => void {
    let set = this.jsonHandlers.get(type);
    if (!set) this.jsonHandlers.set(type, (set = new Set()));
    set.add(fn);
    return () => set!.delete(fn);
  }

  // ---- the socket ----

  private connect(): void {
    window.clearTimeout(this.retryTimer);
    this.retryTimer = 0;
    this.dropSocket();
    this.serial++;
    this.channels.clear(); // the old socket's streams went with it
    if (this.store.ready) {
      this.store.markStale(true);
      this.setStatus({ kind: "reconnecting", why: "" });
    } else {
      this.setStatus({ kind: "connecting" });
    }
    const proto = location.protocol === "https:" ? "wss:" : "ws:";
    let ws: WebSocket;
    try {
      ws = new WebSocket(`${proto}//${location.host}/ws`);
    } catch {
      this.retry("could not open the connection");
      return;
    }
    ws.binaryType = "arraybuffer";
    this.ws = ws;
    this.helloDone = false;
    this.awaitingFull = false;
    this.upAt = 0; // per connection: one that closes before its state.full backs off
    ws.onopen = () => {
      if (this.ws !== ws) return;
      const key = pairKey();
      if (!key) {
        this.unpaired();
        return;
      }
      if (this.takeAt && Date.now() - this.takeAt > TAKE_FOR) this.takeAt = 0;
      ws.send(jsonFrame(helloMessage(key, this.takeAt > 0)));
    };
    ws.onmessage = (ev) => {
      if (this.ws !== ws || !(ev.data instanceof ArrayBuffer)) return;
      const f = decodeFrame(new Uint8Array(ev.data));
      if (!f) {
        this.retry("a broken frame from Deckhand");
        return;
      }
      this.clearPing();
      if (f.channel === JSON_CHANNEL) {
        if (f.kind === Kind.Data) this.onJsonFrame(f.payload);
      } else {
        this.channels.get(f.channel)?.(f);
      }
      if (this.ws === ws && this.helloDone && !this.hold) this.scheduleHeartbeat();
    };
    ws.onclose = (ev) => {
      if (this.ws !== ws) return;
      if (ev.code === CLOSE_KEY) {
        this.unpaired();
        return;
      }
      const wasUp = this.helloDone;
      this.clearHeartbeat();
      this.ws = null;
      this.helloDone = false;
      this.awaitingFull = false;
      this.failWaiting();
      if (this.hold) return;
      if (!wasUp) {
        // refused before the hello: maybe this browser is not paired (any more)
        whoami().then((w) => {
          if (w && !w.paired) {
            this.hold = true;
            this.store.clear();
            this.setStatus({ kind: "unpaired" });
          } else this.retry("Deckhand is not answering");
        });
        return;
      }
      const upAt = this.upAt;
      this.upAt = 0;
      this.retry("the connection dropped", upAt > 0 && Date.now() - upAt >= UP_STEADY);
    };
  }

  // Not paired (revoked, or no key here or the wrong one): the key goes, the pairing screen shows.
  private unpaired(): void {
    forgetKey();
    this.hold = true;
    window.clearTimeout(this.retryTimer);
    this.retryTimer = 0;
    this.dropSocket();
    this.store.clear();
    this.setStatus({ kind: "unpaired" });
  }

  private dropSocket(): void {
    this.clearHeartbeat();
    const ws = this.ws;
    this.ws = null;
    this.helloDone = false;
    this.awaitingFull = false;
    if (ws) {
      ws.onopen = ws.onmessage = ws.onclose = ws.onerror = null;
      try {
        ws.close();
      } catch {
        /* already closed */
      }
    }
    this.failWaiting();
  }

  // soon: the first try after a link that was up (most drops are a blip), the back-off unchanged
  private retry(why: string, soon = false): void {
    this.dropSocket();
    if (this.hold) return;
    if (this.store.ready) this.store.markStale(true);
    this.setStatus({ kind: "reconnecting", why });
    window.clearTimeout(this.retryTimer);
    this.retryTimer = window.setTimeout(() => this.connect(), soon ? RECONNECT_FIRST : this.retryMs);
    if (!soon) this.retryMs = Math.min(this.retryMs * 2, RECONNECT_MAX);
  }

  private clearPing(): void {
    if (this.pingTimer) {
      window.clearTimeout(this.pingTimer);
      this.pingTimer = 0;
    }
    this.pingDeadline = 0;
  }

  private clearHeartbeat(): void {
    if (this.heartbeatTimer) {
      window.clearTimeout(this.heartbeatTimer);
      this.heartbeatTimer = 0;
    }
    this.clearPing();
  }

  private scheduleHeartbeat(): void {
    if (this.heartbeatTimer) {
      window.clearTimeout(this.heartbeatTimer);
      this.heartbeatTimer = 0;
    }
    if (this.hold || !this.helloDone || this.ws?.readyState !== WebSocket.OPEN) return;
    if (document.visibilityState === "hidden") return;
    this.heartbeatTimer = window.setTimeout(() => {
      this.heartbeatTimer = 0;
      this.probe(HEARTBEAT_TIMEOUT);
    }, HEARTBEAT_INTERVAL);
  }

  // Verify the socket is alive: reconnect at once if closed, else send an application-level ping
  // (once hello is done) and force reconnect if no server frame arrives within timeoutMs.
  private probe(timeoutMs: number): void {
    if (this.hold) return;
    if (!this.ws || this.ws.readyState === WebSocket.CLOSED || this.ws.readyState === WebSocket.CLOSING) {
      this.retryMs = RECONNECT_MIN;
      this.connect();
      return;
    }
    const deadline = Date.now() + timeoutMs;
    if (this.helloDone && this.ws.readyState === WebSocket.OPEN && (!this.pingTimer || deadline < this.pingDeadline)) {
      this.sendJson({ type: "ping" });
    }
    if (this.pingTimer && this.pingDeadline <= deadline) return;
    this.clearPing();
    this.pingDeadline = deadline;
    this.pingTimer = window.setTimeout(() => {
      this.pingTimer = 0;
      this.pingDeadline = 0;
      if (this.hold) return;
      this.retryMs = RECONNECT_MIN;
      this.connect();
    }, timeoutMs);
  }

  // Back in front, network came back, or bfcache restore: dial now or probe for a half-open socket.
  private wake(): void {
    if (this.hold) return;
    this.probe(PING_WAKE_TIMEOUT);
  }

  private onVisibility(): void {
    if (document.visibilityState === "hidden") {
      this.takeAt = 0; // a tap's take ends with the page out of sight
      this.clearHeartbeat();
      return;
    }
    this.wake();
  }

  private failWaiting(): void {
    for (const [, w] of this.waiting) {
      window.clearTimeout(w.timer);
      w.resolve({ ok: false, error: "the connection to Deckhand dropped" });
    }
    this.waiting.clear();
    for (const [, fn] of this.finishing) fn({ ok: false, error: "the connection to Deckhand dropped" });
    this.finishing.clear();
  }

  private setStatus(s: LinkStatus): void {
    this.statusNow = s;
    this.hooks.status(s);
  }

  private displaced(by: string): void {
    this.hold = true;
    window.clearTimeout(this.retryTimer);
    this.retryTimer = 0;
    this.dropSocket();
    this.setStatus({ kind: "displaced", by });
  }

  // ---- channel 0 ----

  private onJsonFrame(payload: Uint8Array): void {
    let m: any;
    try {
      m = JSON.parse(text(payload));
    } catch {
      return;
    }
    if (!m || typeof m !== "object") return;
    switch (m.type) {
      case "pong":
        return;
      case "result":
        if (m.id === "hello" && !this.helloDone) this.onHello(m.result ?? {});
        else this.onResult(m);
        return;
      case "finished": {
        const fn = this.finishing.get(Number(m.request_id));
        if (fn) {
          this.finishing.delete(Number(m.request_id));
          fn(m.result ?? { ok: false });
        }
        return;
      }
      case "state.full":
        if (this.store.applyFull(m)) {
          this.awaitingFull = false;
          this.retryMs = RECONNECT_MIN;
          this.upAt = Date.now();
          this.setStatus({ kind: "up" });
          this.hooks.up();
        }
        return;
      case "state.delta":
        if (this.awaitingFull) return;
        if (!this.store.applyDelta(m)) this.sendJson({ type: "state.subscribe" }); // ask for state.full again
        return;
      case "toast":
        this.hooks.toast(String(m.text ?? ""), !!m.err);
        return;
      case "window.request":
        this.onWindowRequest(String(m.id ?? ""), m.request ?? {});
        return;
      case "web.taken": {
        // another window, machine or browser took the core: Take back dials again
        const by = String(m.by ?? ""), name = String(m.name ?? "");
        this.displaced(by === "machine" ? `Viewed from ${name || "another machine"}` : by === "browser" ? `Viewed in ${name || "another browser"}` : "");
        return;
      }
      case "web.revoked":
        // this browser was unpaired at the Mac: pair again
        this.unpaired();
        return;
      case "web.closed":
        this.hold = true;
        window.clearTimeout(this.retryTimer);
        this.retryTimer = 0;
        this.dropSocket();
        this.setStatus({ kind: "stopped", why: "Web access was turned off at the Mac." });
        return;
    }
    this.jsonHandlers.get(m.type)?.forEach((fn) => fn(m));
  }

  private onHello(r: any): void {
    if (!r.ok) {
      this.hold = true;
      window.clearTimeout(this.retryTimer);
      this.retryTimer = 0;
      this.dropSocket();
      this.setStatus({ kind: "stopped", why: String(r.error ?? "Deckhand refused this browser") });
      return;
    }
    const core = String(r.data?.core ?? "");
    if (this.core && core && core !== this.core) {
      // a new core (an update or a restart): its page may differ, so load it again
      location.reload();
      return;
    }
    if (core) this.core = core;
    this.uiProject = Number(r.data?.ui_project) || 0;
    this.features = Array.isArray(r.data?.features) ? r.data.features.map(String) : [];
    this.helloDone = true;
    this.awaitingFull = true;
    this.takeAt = 0; // answered: the view is here (or the Mac kept it: web.taken follows)
    this.sendJson({ type: "state.subscribe" });
  }

  private onResult(m: any): void {
    const id = String(m.id ?? "");
    const w = this.waiting.get(id);
    if (!w) return;
    this.waiting.delete(id);
    window.clearTimeout(w.timer);
    const r: Result = m.result ?? { ok: false };
    const rid = Number(m.request_id ?? 0);
    if (r.ok && r.pending && rid) {
      this.finishing.set(rid, w.resolve);
      return;
    }
    w.resolve(r);
  }

  private onWindowRequest(id: string, req: WindowRequest): void {
    const reply = this.hooks.request(req);
    if (id) this.sendJson({ type: "window.reply", id, reply: reply ?? { ok: false } });
  }
}
