// The link's redial timing (#148): a fake socket and timers, no page.
import { test } from "node:test";
import assert from "node:assert/strict";

const timers: { id: number; fn: () => void; ms: number; cleared: boolean }[] = [];
let nextTimerId = 1;
const sockets: FakeSocket[] = [];
class FakeSocket {
  static CONNECTING = 0;
  static OPEN = 1;
  static CLOSING = 2;
  static CLOSED = 3;
  readyState = 0;
  binaryType = "";
  onopen: (() => void) | null = null;
  onmessage: ((ev: { data: ArrayBuffer }) => void) | null = null;
  onclose: ((ev: { code: number }) => void) | null = null;
  onerror: (() => void) | null = null;
  closed = false;
  url: string;
  constructor(url: string) {
    this.url = url;
    sockets.push(this);
  }
  sent: Uint8Array[] = [];
  send(b: Uint8Array) {
    this.sent.push(b);
  }
  close() {
    this.closed = true;
    this.readyState = FakeSocket.CLOSED;
  }
}
const g = globalThis as any;
g.WebSocket = FakeSocket;
// the listeners the links added (each link's, in order): a test calls the ones its link added
const listeners: { type: string; fn: (ev?: any) => void }[] = [];
const listen = (type: string, fn: (ev?: any) => void) => listeners.push({ type, fn });
const unlisten = (type: string, fn: (ev?: any) => void) => {
  const i = listeners.findIndex((l) => l.type === type && l.fn === fn);
  if (i >= 0) listeners.splice(i, 1);
};
g.window = {
  setTimeout: (fn: () => void, ms: number) => {
    const id = nextTimerId++;
    timers.push({ id, fn, ms, cleared: false });
    return id;
  },
  clearTimeout: (id: number) => {
    const t = timers.find((x) => x.id === id);
    if (t) t.cleared = true;
  },
  addEventListener: listen,
  removeEventListener: unlisten,
};
g.document = { addEventListener: listen, removeEventListener: unlisten, visibilityState: "visible" };
g.location = { protocol: "http:", host: "127.0.0.1:1", reload: () => {} };
g.localStorage = { getItem: () => "a".repeat(64), setItem: () => {}, removeItem: () => {} };
g.fetch = async () => ({ ok: true, status: 200, json: async () => ({ paired: true }) });

const { Link, PING_WAKE_TIMEOUT, HEARTBEAT_INTERVAL, HEARTBEAT_TIMEOUT } = await import("../src/link.ts");
const { jsonFrame, encodeFrame, decodeFrame, text, Kind } = await import("../src/wire.ts");

function deliver(ws: FakeSocket, msg: object) {
  const f = jsonFrame(msg);
  ws.onmessage!({ data: f.buffer.slice(f.byteOffset, f.byteOffset + f.byteLength) as ArrayBuffer });
}
function helloOk(ws: FakeSocket) {
  ws.readyState = 1;
  ws.onopen!();
  deliver(ws, { type: "result", id: "hello", result: { ok: true, data: { core: "c1" } } });
}

test("redial: fast only after a link that got its state and stayed up; else the back-off", async () => {
  const realNow = Date.now;
  let now = 1_000_000;
  Date.now = () => now;
  try {
    const link = new Link({ up: () => {}, status: () => {} } as any);
    link.start();
    // up a while with its state: a drop is a blip, the first redial comes soon
    helloOk(sockets.at(-1)!);
    deliver(sockets.at(-1)!, { type: "state.full", version: 1, state: {} });
    now += 5000;
    sockets.at(-1)!.onclose!({ code: 1006 });
    assert.equal(timers.at(-1)!.ms, 100);
    // the next connection says hello but closes before its state.full (the last one's time is old):
    // backs off, again and again
    timers.at(-1)!.fn();
    helloOk(sockets.at(-1)!);
    now += 5000;
    sockets.at(-1)!.onclose!({ code: 1006 });
    assert.equal(timers.at(-1)!.ms, 1000);
    timers.at(-1)!.fn();
    helloOk(sockets.at(-1)!);
    now += 5000;
    sockets.at(-1)!.onclose!({ code: 1006 });
    assert.equal(timers.at(-1)!.ms, 2000);
  } finally {
    Date.now = realNow;
  }
});

// A Take back (or any redial) is a new socket: a terminal channel is the old socket's only. The
// link counts its sockets (termstream.ts: a stream attached on an older one is not attached, and
// attaches again: a fresh snapshot and this page's grid) and forgets the old socket's channels (a
// channel number on the new one is another stream's).
test("a new socket: the serial moves on and the old socket's channels are forgotten", () => {
  const link = new Link({ up: () => {}, status: () => {} } as any);
  link.start();
  helloOk(sockets.at(-1)!);
  deliver(sockets.at(-1)!, { type: "state.full", version: 1, state: {} });
  const first = link.serial;
  let old = 0;
  link.onChannel(3, () => old++);
  const frame = (ch: number) => {
    const f = encodeFrame(ch, Kind.Data, new Uint8Array([0x41]));
    sockets.at(-1)!.onmessage!({ data: f.buffer.slice(f.byteOffset, f.byteOffset + f.byteLength) as ArrayBuffer });
  };
  frame(3);
  assert.equal(old, 1);
  // displaced, then Take back
  link.takeBack();
  helloOk(sockets.at(-1)!);
  assert.ok(link.serial > first, "a new socket");
  frame(3); // channel 3 on the new socket: not the old stream's
  assert.equal(old, 1);
});

// The hello a socket said (its first message).
function helloOf(ws: FakeSocket): any {
  ws.readyState = 1;
  ws.onopen!();
  return JSON.parse(text(decodeFrame(ws.sent[0])!.payload));
}

// A browser's own connects (the page's start, a redial) never take the view from the Mac's window:
// their hello has no "take". Only its user's View here (or Take back), or the first connect after
// pairing, says "take": true; a redial after that says it again only until a hello was answered.
test("take: only on the user's action", async () => {
  timers.length = 0; // the earlier tests' links' redials
  const statuses: any[] = [];
  const link = new Link({ up: () => {}, status: (s: any) => statuses.push(s) } as any);
  link.start();
  let ws = sockets.at(-1)!;
  assert.equal(helloOf(ws).take, undefined, "the page's own connect");
  deliver(ws, { type: "result", id: "hello", result: { ok: true, data: { core: "c1" } } });
  // the Mac's window is attached: the core says the hello's result, then web.taken by the window
  deliver(ws, { type: "web.taken", by: "window", name: "" });
  assert.deepEqual(statuses.at(-1), { kind: "displaced", by: "" });
  const n = sockets.length;
  timers.splice(0).forEach((t) => t.fn());
  assert.equal(sockets.length, n, "displaced: no redial of its own");
  // View here
  link.takeBack();
  ws = sockets.at(-1)!;
  assert.equal(helloOf(ws).take, true, "View here takes");
  // it fails before its hello is answered: the redial still takes
  ws.onclose!({ code: 1006 });
  await new Promise((r) => setImmediate(r)); // refused before the hello: whoami, then the redial
  timers.at(-1)!.fn();
  ws = sockets.at(-1)!;
  assert.equal(helloOf(ws).take, true, "a redial of View here");
  deliver(ws, { type: "result", id: "hello", result: { ok: true, data: { core: "c1" } } });
  deliver(ws, { type: "state.full", version: 1, state: {} });
  // up: a later drop's redial is the browser's own again
  ws.onclose!({ code: 1006 });
  timers.at(-1)!.fn();
  assert.equal(helloOf(sockets.at(-1)!).take, undefined, "a redial after it was up");
  // the first connect after pairing is the user's own
  const paired = new Link({ up: () => {}, status: () => {} } as any);
  paired.start(true);
  assert.equal(helloOf(sockets.at(-1)!).take, true, "just paired");
});

// A View here that fails keeps saying "take" only for a while (TAKE_FOR, from the tap): a redial
// soon after it still takes, but the back-off's later redials, the network coming back or the
// phone waking an hour later never take the view without a tap; the page going hidden ends it.
test("take: only soon after the tap, and not after the page was hidden", async () => {
  const realNow = Date.now;
  let now = 2_000_000;
  Date.now = () => now;
  try {
    timers.length = 0;
    const from = listeners.length;
    const link = new Link({ up: () => {}, status: () => {} } as any);
    const fire = (type: string) => listeners.slice(from).filter((l) => l.type === type).forEach((l) => l.fn());
    link.start();
    let ws = sockets.at(-1)!;
    helloOf(ws);
    deliver(ws, { type: "result", id: "hello", result: { ok: true, data: { core: "c1" } } });
    deliver(ws, { type: "web.taken", by: "window", name: "" });
    const fail = async (s: FakeSocket) => {
      s.onclose!({ code: 1006 });
      await new Promise((r) => setImmediate(r)); // refused before the hello: whoami, then the redial
    };
    // View here, the socket fails: a redial within the window still takes
    link.takeBack();
    await fail(sockets.at(-1)!);
    now += 5000;
    timers.at(-1)!.fn();
    assert.equal(helloOf(sockets.at(-1)!).take, true, "a redial soon after the tap");
    // it fails again, and the back-off's redial comes after the window: a plain hello
    await fail(sockets.at(-1)!);
    now += 20_000;
    timers.at(-1)!.fn();
    assert.equal(helloOf(sockets.at(-1)!).take, undefined, "a redial long after the tap");
    // View here, it fails, the network comes back after the window: a plain hello
    link.takeBack();
    await fail(sockets.at(-1)!);
    now += 25_000;
    fire("online");
    assert.equal(helloOf(sockets.at(-1)!).take, undefined, "online, long after the tap");
    // View here, it fails, the page goes hidden and comes back at once: a plain hello
    link.takeBack();
    await fail(sockets.at(-1)!);
    (globalThis as any).document.visibilityState = "hidden";
    fire("visibilitychange");
    now += 1000;
    (globalThis as any).document.visibilityState = "visible";
    fire("visibilitychange");
    ws = sockets.at(-1)!;
    assert.equal(helloOf(ws).take, undefined, "woken: never the tap's take");
    link.dispose();
  } finally {
    Date.now = realNow;
  }
});

function sentJsons(ws: FakeSocket): any[] {
  return ws.sent.map((b) => JSON.parse(text(decodeFrame(b)!.payload)));
}

function activeTimers() {
  return timers.filter((t) => !t.cleared);
}

function fireTimer(t: (typeof timers)[number]) {
  t.cleared = true;
  t.fn();
}

test("stale-while-reconnecting: cold connect shows connecting; reconnect preserves state until fresh state.full", () => {
  timers.length = 0;
  const statuses: any[] = [];
  const link = new Link({ up: () => {}, status: (s: any) => statuses.push(s) } as any);
  try {
    link.start();
    assert.deepEqual(statuses.at(-1), { kind: "connecting" });
    assert.equal(link.store.ready, false);
    assert.equal(link.store.stale, false);
    assert.equal(link.up, false);

    // hello alone does not flip link.up until state.full arrives
    const ws1 = sockets.at(-1)!;
    helloOk(ws1);
    assert.equal(link.up, false);
    assert.equal(link.store.ready, false);

    // initial state.full populates the store
    deliver(ws1, {
      type: "state.full",
      version: 1,
      state: { sessions: { open_sessions: [{ id: 7, title: "alpha", active_tab: 11 }], current_session: 7 } },
    });
    assert.equal(link.up, true);
    assert.equal(link.store.ready, true);
    assert.equal(link.store.stale, false);
    assert.equal(link.store.session(7)?.title, "alpha");

    // socket drops -> store stays ready & populated (marked stale), never wiped
    ws1.onclose!({ code: 1006 });
    assert.equal(link.up, false);
    assert.equal(statuses.at(-1).kind, "reconnecting");
    assert.equal(link.store.ready, true);
    assert.equal(link.store.stale, true);
    assert.equal(link.store.session(7)?.title, "alpha");

    // redial opens & completes hello -> STILL keeps last-known snapshot (no store.clear()!)
    const retry = activeTimers().find((t) => t.ms === 100 || t.ms === 1000)!;
    fireTimer(retry);
    const ws2 = sockets.at(-1)!;
    assert.notEqual(ws2, ws1);
    helloOk(ws2);
    assert.equal(link.store.ready, true);
    assert.equal(link.store.stale, true);
    assert.equal(link.store.session(7)?.title, "alpha");
    assert.equal(link.up, false);

    // stray state.delta arriving before the new state.full is ignored
    deliver(ws2, {
      type: "state.delta",
      version: 2,
      sections: { sessions: { open_sessions: [{ id: 7, title: "wrong-delta", active_tab: 11 }], current_session: 7 } },
    });
    assert.equal(link.store.session(7)?.title, "alpha");

    // fresh state.full reconciles in-place and clears stale
    deliver(ws2, {
      type: "state.full",
      version: 3,
      state: { sessions: { open_sessions: [{ id: 7, title: "beta", active_tab: 11 }], current_session: 7 } },
    });
    assert.equal(link.up, true);
    assert.equal(link.store.ready, true);
    assert.equal(link.store.stale, false);
    assert.equal(statuses.at(-1).kind, "up");
    assert.equal(link.store.session(7)?.title, "beta");
  } finally {
    link.dispose();
  }
});

test("single-view lock: Mac taking the view while disconnected still triggers View here (displaced)", () => {
  timers.length = 0;
  const statuses: any[] = [];
  const from = listeners.length;
  const link = new Link({ up: () => {}, status: (s: any) => statuses.push(s) } as any);
  const fire = (type: string, ev?: any) => listeners.slice(from).filter((l) => l.type === type).forEach((l) => l.fn(ev));
  try {
    link.start();
    const ws1 = sockets.at(-1)!;
    helloOk(ws1);
    deliver(ws1, { type: "state.full", version: 1, state: { sessions: { open_sessions: [{ id: 1, title: "s1" }] } } });
    // disconnect and reconnect automatically (without take)
    ws1.onclose!({ code: 1006 });
    fireTimer(activeTimers().find((t) => t.ms === 100 || t.ms === 1000)!);
    const ws2 = sockets.at(-1)!;
    assert.equal(helloOf(ws2).take, undefined, "reconnect never bypasses single-view lock");
    deliver(ws2, { type: "result", id: "hello", result: { ok: true, data: { core: "c1" } } });
    deliver(ws2, { type: "web.taken", by: "window", name: "" });

    assert.deepEqual(statuses.at(-1), { kind: "displaced", by: "" });
    assert.equal(activeTimers().length, 0, "no heartbeat or reconnect timers left when displaced");

    // waking the phone while displaced must NOT auto-reconnect or bypass View here
    const countBefore = sockets.length;
    (globalThis as any).document.visibilityState = "visible";
    fire("visibilitychange");
    fire("online");
    fire("pageshow", { persisted: true });
    assert.equal(sockets.length, countBefore);

    // explicit View here sends take: true
    link.takeBack();
    assert.equal(helloOf(sockets.at(-1)!).take, true);
  } finally {
    link.dispose();
  }
});

test("heartbeat: foreground return (<30s) probes with ping; pong keeps socket; timeout forces fast reconnect", () => {
  const realNow = Date.now;
  let now = 5_000_000;
  Date.now = () => now;
  timers.length = 0;
  const from = listeners.length;
  const link = new Link({ up: () => {}, status: () => {} } as any);
  const fire = (type: string, ev?: any) => listeners.slice(from).filter((l) => l.type === type).forEach((l) => l.fn(ev));
  try {
    link.start();
    const ws1 = sockets.at(-1)!;
    helloOk(ws1);
    deliver(ws1, { type: "state.full", version: 1, state: { sessions: { open_sessions: [{ id: 2, title: "keep" }] } } });

    // hide for only 5s (<30s): heartbeat pauses while hidden
    (globalThis as any).document.visibilityState = "hidden";
    fire("visibilitychange");
    assert.equal(activeTimers().length, 0, "timers paused while hidden");

    // return to foreground: immediately sends ping and arms 2.5s deadline
    now += 5000;
    (globalThis as any).document.visibilityState = "visible";
    fire("visibilitychange");
    assert.equal(sentJsons(ws1).at(-1).type, "ping");
    const wakeTimer1 = activeTimers().find((t) => t.ms === PING_WAKE_TIMEOUT);
    assert.ok(wakeTimer1, "wake ping deadline armed");

    // server replies pong -> deadline cleared, socket stays open (no reconnect)
    const countBeforePong = sockets.length;
    deliver(ws1, { type: "pong" });
    assert.equal(wakeTimer1.cleared, true, "pong clears wake deadline");
    assert.equal(sockets.length, countBeforePong);
    assert.ok(activeTimers().some((t) => t.ms === HEARTBEAT_INTERVAL), "periodic idle heartbeat rescheduled");

    // any incoming server frame (e.g. terminal data) also clears a wake probe deadline
    fire("online");
    const wakeTimer2 = activeTimers().find((t) => t.ms === PING_WAKE_TIMEOUT);
    assert.ok(wakeTimer2);
    const dataFrame = encodeFrame(3, Kind.Data, new Uint8Array([0x41]));
    ws1.onmessage!({ data: dataFrame.buffer.slice(dataFrame.byteOffset, dataFrame.byteOffset + dataFrame.byteLength) as ArrayBuffer });
    assert.equal(wakeTimer2.cleared, true, "any incoming frame proves socket alive");

    // now simulate a dead socket on pageshow: no pong arrives -> forces immediate reconnect
    fire("pageshow", { persisted: true });
    const wakeTimer3 = activeTimers().find((t) => t.ms === PING_WAKE_TIMEOUT);
    assert.ok(wakeTimer3);
    now += PING_WAKE_TIMEOUT;
    fireTimer(wakeTimer3);
    assert.equal(ws1.closed, true, "dead socket closed");
    const ws2 = sockets.at(-1)!;
    assert.notEqual(ws2, ws1, "immediately dials a fresh socket");
    assert.equal(link.store.ready, true, "stale state preserved across heartbeat reconnect");
    assert.equal(link.store.stale, true);

    // periodic idle heartbeat while visible -> timeout forces reconnect
    helloOk(ws2);
    deliver(ws2, { type: "state.full", version: 2, state: { sessions: { open_sessions: [{ id: 2, title: "keep" }] } } });
    const idleTimer = activeTimers().find((t) => t.ms === HEARTBEAT_INTERVAL);
    assert.ok(idleTimer);
    now += HEARTBEAT_INTERVAL;
    fireTimer(idleTimer);
    assert.equal(sentJsons(ws2).at(-1).type, "ping");
    const hbDeadline = activeTimers().find((t) => t.ms === HEARTBEAT_TIMEOUT);
    assert.ok(hbDeadline);
    now += HEARTBEAT_TIMEOUT;
    fireTimer(hbDeadline);
    assert.equal(ws2.closed, true);
    assert.notEqual(sockets.at(-1), ws2, "periodic heartbeat timeout forces reconnect");

    // dispose cleans up all timers and listeners
    link.dispose();
    assert.equal(activeTimers().length, 0, "all timers cleared on dispose");
    assert.equal(listeners.slice(from).length, 0, "all event listeners removed on dispose");
  } finally {
    (globalThis as any).document.visibilityState = "visible";
    Date.now = realNow;
  }
});
