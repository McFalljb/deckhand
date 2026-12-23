// The link's redial timing, take semantics, stale-while-reconnecting, single-view lock, and heartbeat (#148).
import { test } from "node:test";
import assert from "node:assert/strict";
import { Link, PING_WAKE_TIMEOUT, HEARTBEAT_INTERVAL, HEARTBEAT_TIMEOUT } from "../src/link.ts";
import { jsonFrame, encodeFrame, decodeFrame, text, Kind } from "../src/wire.ts";

interface Timer {
  id: number;
  fn: () => void;
  ms: number;
  cleared: boolean;
}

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
  sent: Uint8Array[] = [];
  constructor(url: string) {
    this.url = url;
    FakeSocket.onCreate?.(this);
  }
  static onCreate: ((ws: FakeSocket) => void) | null = null;
  send(b: Uint8Array) {
    this.sent.push(b);
  }
  close() {
    this.closed = true;
    this.readyState = FakeSocket.CLOSED;
  }
}

const toBuf = (f: Uint8Array) => f.buffer.slice(f.byteOffset, f.byteOffset + f.byteLength) as ArrayBuffer;
const deliver = (ws: FakeSocket, msg: object) => ws.onmessage!({ data: toBuf(jsonFrame(msg)) });
const deliverData = (ws: FakeSocket, ch: number, byte = 0x41) =>
  ws.onmessage!({ data: toBuf(encodeFrame(ch, Kind.Data, new Uint8Array([byte]))) });
const sentJsons = (ws: FakeSocket): any[] => ws.sent.map((b) => JSON.parse(text(decodeFrame(b)!.payload)));
const helloOf = (ws: FakeSocket): any => {
  ws.readyState = 1;
  ws.onopen!();
  return sentJsons(ws)[0];
};
const helloOk = (ws: FakeSocket) => {
  helloOf(ws);
  deliver(ws, { type: "result", id: "hello", result: { ok: true, data: { core: "c1" } } });
};

async function withLinkEnv(
  run: (ctx: {
    sockets: FakeSocket[];
    timers: Timer[];
    activeTimers: () => Timer[];
    fireTimer: (t: Timer) => void;
    latestWs: () => FakeSocket;
    fire: (type: string, ev?: any) => void;
    setVisibility: (v: string) => void;
    advance: (ms: number) => void;
    makeLink: () => { link: Link; statuses: any[] };
    checkInvariants: (link: Link, statuses: any[]) => void;
    listenerCount: () => number;
  }) => void | Promise<void>,
) {
  const g = globalThis as any;
  const cleanups: Array<() => void> = [];
  const save = (obj: any, key: string, val: any) => {
    const desc = Object.getOwnPropertyDescriptor(obj, key);
    Object.defineProperty(obj, key, { configurable: true, writable: true, value: val });
    cleanups.push(() => {
      if (desc) Object.defineProperty(obj, key, desc);
      else delete obj[key];
    });
  };

  let now = 1_000_000;
  let nextTimerId = 1;
  const timers: Timer[] = [];
  const sockets: FakeSocket[] = [];
  const listeners: Array<{ type: string; fn: (ev?: any) => void }> = [];
  const listen = (type: string, fn: (ev?: any) => void) => listeners.push({ type, fn });
  const unlisten = (type: string, fn: (ev?: any) => void) => {
    const i = listeners.findIndex((l) => l.type === type && l.fn === fn);
    if (i >= 0) listeners.splice(i, 1);
  };
  const doc = { addEventListener: listen, removeEventListener: unlisten, visibilityState: "visible" };
  const links: Link[] = [];

  let hasTeardownErr = false;
  let teardownErr: unknown;
  const runGuarded = (fn: () => void) => {
    try {
      fn();
    } catch (e) {
      if (!hasTeardownErr) {
        hasTeardownErr = true;
        teardownErr = e;
      }
    }
  };

  try {
    save(FakeSocket, "onCreate", (ws: FakeSocket) => sockets.push(ws));
    save(g, "WebSocket", FakeSocket);
    save(g, "window", {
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
    });
    save(g, "document", doc);
    save(g, "location", { protocol: "http:", host: "127.0.0.1:1", reload: () => {} });
    save(g, "localStorage", { getItem: () => "a".repeat(64), setItem: () => {}, removeItem: () => {} });
    save(g, "fetch", async () => ({ ok: true, status: 200, json: async () => ({ paired: true }) }));
    save(Date, "now", () => now);

    const activeTimers = () => timers.filter((t) => !t.cleared);
    const fireTimer = (t: Timer) => {
      t.cleared = true;
      t.fn();
    };
    const checkInvariants = (link: Link, statuses: any[]) => {
      if (link.up) {
        assert.ok(link.store.version > 0, "up implies store received state.full");
        assert.equal(link.store.stale, false, "up implies !store.stale");
      }
      if (statuses.at(-1)?.kind === "displaced") {
        assert.equal(activeTimers().length, 0, "displaced leaves zero timers");
      }
    };
    const makeLink = () => {
      const statuses: any[] = [];
      const link = new Link({ up: () => {}, status: (s: any) => statuses.push(s) } as any);
      links.push(link);
      return { link, statuses };
    };

    await run({
      sockets,
      timers,
      activeTimers,
      fireTimer,
      latestWs: () => sockets.at(-1)!,
      fire: (type, ev) => listeners.filter((l) => l.type === type).forEach((l) => l.fn(ev)),
      setVisibility: (v) => {
        doc.visibilityState = v;
      },
      advance: (ms) => {
        now += ms;
      },
      makeLink,
      checkInvariants,
      listenerCount: () => listeners.length,
    });
  } finally {
    for (const l of links) runGuarded(() => l.dispose());
    while (cleanups.length) {
      const fn = cleanups.pop()!;
      runGuarded(fn);
    }
  }
  if (hasTeardownErr) throw teardownErr;
}

test("redial: fast only after state.full and staying up; else back-off; new socket advances serial and forgets old channels", () =>
  withLinkEnv(({ latestWs, timers, fireTimer, advance, makeLink, checkInvariants }) => {
    const { link, statuses } = makeLink();
    link.start();
    helloOk(latestWs());
    deliver(latestWs(), { type: "state.full", version: 1, state: {} });
    checkInvariants(link, statuses);

    // Channel on socket 1 works, then drop after 5s -> fast 100ms redial.
    let oldHits = 0;
    link.onChannel(3, () => oldHits++);
    deliverData(latestWs(), 3);
    assert.equal(oldHits, 1);

    const firstSerial = link.serial;
    advance(5000);
    latestWs().onclose!({ code: 1006 });
    assert.equal(timers.at(-1)!.ms, 100);

    // Next two connections close before state.full -> exponential back-off (1000, 2000).
    for (const expectedMs of [1000, 2000]) {
      fireTimer(timers.at(-1)!);
      helloOk(latestWs());
      advance(5000);
      latestWs().onclose!({ code: 1006 });
      assert.equal(timers.at(-1)!.ms, expectedMs);
    }

    // Take back -> fresh socket serial advances and old channel 3 handler is forgotten.
    link.takeBack();
    helloOk(latestWs());
    assert.ok(link.serial > firstSerial, "new socket advances serial");
    deliverData(latestWs(), 3);
    assert.equal(oldHits, 1, "old socket's channels are forgotten");
  }));

test("take: only on explicit user action, bounded by TAKE_FOR window, and cleared on visibility change", () =>
  withLinkEnv(async ({ sockets, latestWs, timers, activeTimers, fireTimer, fire, setVisibility, advance, makeLink, checkInvariants }) => {
    const { link, statuses } = makeLink();
    link.start();
    let ws = latestWs();
    assert.equal(helloOf(ws).take, undefined, "page's own connect never takes");
    deliver(ws, { type: "result", id: "hello", result: { ok: true, data: { core: "c1" } } });
    deliver(ws, { type: "web.taken", by: "window", name: "" });
    assert.deepEqual(statuses.at(-1), { kind: "displaced", by: "" });
    checkInvariants(link, statuses);

    // Displaced: no redial timers and wake events never bypass single-view lock.
    const n = sockets.length;
    setVisibility("visible");
    fire("visibilitychange");
    fire("online");
    fire("pageshow", { persisted: true });
    assert.equal(sockets.length, n, "displaced: no auto-reconnect");

    const failPreHello = async (s: FakeSocket) => {
      s.onclose!({ code: 1006 });
      await new Promise((r) => setImmediate(r)); // whoami check before scheduling redial
    };

    // View here takes, keeps take across pre-hello failure within window, resets once up.
    link.takeBack();
    ws = latestWs();
    assert.equal(helloOf(ws).take, true, "View here takes");
    await failPreHello(ws);
    advance(5000);
    fireTimer(activeTimers().at(-1)!);
    ws = latestWs();
    assert.equal(helloOf(ws).take, true, "redial soon after tap still takes");

    // Failing again past TAKE_FOR window drops take.
    await failPreHello(ws);
    advance(20_000);
    fireTimer(activeTimers().at(-1)!);
    assert.equal(helloOf(latestWs()).take, undefined, "redial long after tap drops take");

    // Online event long after tap drops take.
    link.takeBack();
    await failPreHello(latestWs());
    advance(25_000);
    fire("online");
    assert.equal(helloOf(latestWs()).take, undefined, "online long after tap drops take");

    // Hiding then showing the page ends take immediately even within 1s.
    link.takeBack();
    await failPreHello(latestWs());
    setVisibility("hidden");
    fire("visibilitychange");
    advance(1000);
    setVisibility("visible");
    fire("visibilitychange");
    assert.equal(helloOf(latestWs()).take, undefined, "woken after hidden never keeps tap's take");

    // Once a taking connect completes state.full, a later drop redials without take.
    link.takeBack();
    ws = latestWs();
    assert.equal(helloOf(ws).take, true);
    deliver(ws, { type: "result", id: "hello", result: { ok: true, data: { core: "c1" } } });
    deliver(ws, { type: "state.full", version: 1, state: {} });
    ws.onclose!({ code: 1006 });
    fireTimer(timers.at(-1)!);
    assert.equal(helloOf(latestWs()).take, undefined, "redial after up does not take");

    // First connect immediately after pairing sends take: true.
    const { link: paired } = makeLink();
    paired.start(true);
    assert.equal(helloOf(latestWs()).take, true, "just paired takes");
  }));

test("stale-while-reconnecting and single-view lock across automatic reconnect", () =>
  withLinkEnv(({ latestWs, activeTimers, fireTimer, makeLink, checkInvariants }) => {
    const { link, statuses } = makeLink();
    link.start();
    assert.deepEqual(statuses.at(-1), { kind: "connecting" });
    assert.equal(link.store.ready, false);
    assert.equal(link.store.stale, false);
    assert.equal(link.up, false);

    // Hello alone does not flip link.up until state.full arrives.
    const ws1 = latestWs();
    helloOk(ws1);
    assert.equal(link.up, false);
    assert.equal(link.store.ready, false);

    deliver(ws1, {
      type: "state.full",
      version: 1,
      state: { sessions: { open_sessions: [{ id: 7, title: "alpha", active_tab: 11 }], current_session: 7 } },
    });
    checkInvariants(link, statuses);
    assert.equal(link.up, true);
    assert.equal(link.store.sections.get("sessions").open_sessions[0]?.title, "alpha");

    // Drop -> store stays ready & populated (stale), never wiped across redial + hello.
    ws1.onclose!({ code: 1006 });
    assert.equal(link.up, false);
    assert.equal(statuses.at(-1).kind, "reconnecting");
    assert.equal(link.store.ready, true);
    assert.equal(link.store.stale, true);
    assert.equal(link.store.sections.get("sessions").open_sessions[0]?.title, "alpha");

    fireTimer(activeTimers().find((t) => t.ms === 100 || t.ms === 1000)!);
    const ws2 = latestWs();
    assert.notEqual(ws2, ws1);
    assert.equal(helloOf(ws2).take, undefined, "reconnect never bypasses single-view lock");
    deliver(ws2, { type: "result", id: "hello", result: { ok: true, data: { core: "c1" } } });
    assert.equal(link.store.ready, true);
    assert.equal(link.store.stale, true);
    assert.equal(link.store.sections.get("sessions").open_sessions[0]?.title, "alpha");
    assert.equal(link.up, false);

    // Stray state.delta before new state.full is ignored.
    deliver(ws2, {
      type: "state.delta",
      version: 2,
      sections: { sessions: { open_sessions: [{ id: 7, title: "wrong-delta", active_tab: 11 }], current_session: 7 } },
    });
    assert.equal(link.store.sections.get("sessions").open_sessions[0]?.title, "alpha");

    // Fresh state.full reconciles in-place and clears stale.
    deliver(ws2, {
      type: "state.full",
      version: 3,
      state: { sessions: { open_sessions: [{ id: 7, title: "beta", active_tab: 11 }], current_session: 7 } },
    });
    checkInvariants(link, statuses);
    assert.equal(statuses.at(-1).kind, "up");
    assert.equal(link.store.sections.get("sessions").open_sessions[0]?.title, "beta");

    // Disconnect + automatic reconnect displaced by Mac window triggers displaced cleanly.
    ws2.onclose!({ code: 1006 });
    fireTimer(activeTimers().find((t) => t.ms === 100 || t.ms === 1000)!);
    const ws3 = latestWs();
    assert.equal(helloOf(ws3).take, undefined);
    deliver(ws3, { type: "result", id: "hello", result: { ok: true, data: { core: "c1" } } });
    deliver(ws3, { type: "web.taken", by: "window", name: "" });
    assert.deepEqual(statuses.at(-1), { kind: "displaced", by: "" });
    checkInvariants(link, statuses);
  }));

test("heartbeat: visibility pause, wake ping/pong & incoming frame clear, dead-socket & idle timeout reconnect, dispose cleanup", () =>
  withLinkEnv(({ sockets, latestWs, activeTimers, fireTimer, fire, setVisibility, advance, makeLink, listenerCount }) => {
    const { link } = makeLink();
    link.start();
    const ws1 = latestWs();
    helloOk(ws1);
    deliver(ws1, { type: "state.full", version: 1, state: { sessions: { open_sessions: [{ id: 2, title: "keep" }] } } });

    // Hidden pauses heartbeat; foreground return (<30s) probes with ping + PING_WAKE_TIMEOUT.
    setVisibility("hidden");
    fire("visibilitychange");
    assert.equal(activeTimers().length, 0, "timers paused while hidden");
    advance(5000);
    setVisibility("visible");
    fire("visibilitychange");
    assert.equal(sentJsons(ws1).at(-1).type, "ping");
    const wake1 = activeTimers().find((t) => t.ms === PING_WAKE_TIMEOUT)!;
    assert.ok(wake1);

    // Pong clears wake deadline and reschedules HEARTBEAT_INTERVAL without reconnecting.
    const countBefore = sockets.length;
    deliver(ws1, { type: "pong" });
    assert.equal(wake1.cleared, true);
    assert.equal(sockets.length, countBefore);
    assert.ok(activeTimers().some((t) => t.ms === HEARTBEAT_INTERVAL));

    // Any incoming frame also clears an armed wake probe deadline.
    fire("online");
    const wake2 = activeTimers().find((t) => t.ms === PING_WAKE_TIMEOUT)!;
    assert.ok(wake2);
    deliverData(ws1, 3);
    assert.equal(wake2.cleared, true, "any incoming frame proves socket alive");

    // Dead socket on pageshow times out -> closes ws1 and dials ws2 preserving stale state.
    fire("pageshow", { persisted: true });
    const wake3 = activeTimers().find((t) => t.ms === PING_WAKE_TIMEOUT)!;
    advance(PING_WAKE_TIMEOUT);
    fireTimer(wake3);
    assert.equal(ws1.closed, true);
    const ws2 = latestWs();
    assert.notEqual(ws2, ws1);
    assert.equal(link.store.ready, true);
    assert.equal(link.store.stale, true);

    // Periodic idle heartbeat timeout forces reconnect.
    helloOk(ws2);
    deliver(ws2, { type: "state.full", version: 2, state: { sessions: { open_sessions: [{ id: 2, title: "keep" }] } } });
    const idleTimer = activeTimers().find((t) => t.ms === HEARTBEAT_INTERVAL)!;
    advance(HEARTBEAT_INTERVAL);
    fireTimer(idleTimer);
    assert.equal(sentJsons(ws2).at(-1).type, "ping");
    const hbDeadline = activeTimers().find((t) => t.ms === HEARTBEAT_TIMEOUT)!;
    advance(HEARTBEAT_TIMEOUT);
    fireTimer(hbDeadline);
    assert.equal(ws2.closed, true);
    assert.notEqual(latestWs(), ws2);

    // Dispose removes every active timer and event listener.
    link.dispose();
    assert.equal(activeTimers().length, 0);
    assert.equal(listenerCount(), 0);
  }));
