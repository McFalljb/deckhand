// The browser as the page's link sees it (src/net/world.ts): the real module, over made-up globals of a browser.

import assert from "node:assert/strict";
import { beforeEach, mock, test } from "node:test";
import { readFrame, textOf, writeMessage } from "../src/net/frames.ts";

const KEY = "ab".repeat(32);
/** `refuses`: as in a browser that keeps nothing for this site. */
class Storage {
  readonly kept = new Map<string, string>();
  refuses = false;
  private look(): Map<string, string> {
    if (this.refuses) throw new Error("SecurityError");
    return this.kept;
  }
  getItem = (key: string) => this.look().get(key) ?? null;
  setItem = (key: string, value: string) => void this.look().set(key, value);
  removeItem = (key: string) => void this.look().delete(key);
}
class Target {
  readonly listeners = new Map<string, Set<() => void>>();
  addEventListener = (type: string, listener: () => void) => void this.listeners.set(type, (this.listeners.get(type) ?? new Set()).add(listener));
  removeEventListener = (type: string, listener: () => void) => void this.listeners.get(type)?.delete(listener);
  say = (type: string) => this.listeners.get(type)?.forEach((listener) => listener());
  count = () => [...this.listeners.values()].reduce((n, all) => n + all.size, 0);
}
class FakeSocket {
  static readonly OPEN = 1;
  static all: FakeSocket[] = [];
  static refuses = false;
  readyState = 0;
  bufferedAmount = 0;
  binaryType = "";
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: unknown }) => void) | null = null;
  onclose: ((event: { code: number }) => void) | null = null;
  readonly sent: { type: string }[] = [];
  readonly url: string;
  constructor(url: string) {
    if (FakeSocket.refuses) throw new Error("SecurityError");
    this.url = url;
    FakeSocket.all.push(this);
  }
  send(bytes: Uint8Array) {
    const frame = readFrame(bytes);
    assert.ok(frame?.kind === "message");
    this.sent.push(JSON.parse(textOf(frame.bytes)));
  }
  close() {
    this.readyState = 3;
  }
  opens() {
    this.readyState = 1;
    this.onopen?.();
  }
  says(message: object) {
    this.onmessage?.({ data: writeMessage(message).buffer });
  }
  goes(code = 1006) {
    this.readyState = 3;
    this.onclose?.({ code });
  }
}

const [local, session, doc, win] = [new Storage(), new Storage(), Object.assign(new Target(), { visibilityState: "visible" }), new Target()];
let reloads = 0;
Object.assign(globalThis, {
  localStorage: local,
  sessionStorage: session,
  document: doc,
  window: Object.assign(win, { setTimeout: (then: () => void, ms: number) => setTimeout(then, ms), clearTimeout: (timer: never) => clearTimeout(timer) }),
  location: { protocol: "https:", host: "studio:7780", reload: () => void reloads++ },
  WebSocket: FakeSocket,
  fetch: async () => ({ ok: true, status: 200, json: async () => ({ paired: true }) }),
});
const { Core } = await import("../src/net/core.ts");

const WELCOME = { type: "welcome", protocol: 2, core: { machine: "0123456789abcdef", name: "Studio", epoch: "7", os: "macos", arch: "arm64", managed: true, version: "2.0.0" }, store_epoch: "0000000000000001", caller: { kind: "user_in_browser", device: "dev_1" }, commands: [] };
/** A page whose socket was let in, with its views. */
function live() {
  const page = new Core();
  page.start();
  const socket = FakeSocket.all.at(-1)!;
  socket.opens();
  socket.says(WELCOME);
  socket.says({ type: "view.full", at: { epoch: "7", rev: 1 }, views: {} });
  return { page, socket, is: () => page.shown.getState().link.is };
}

beforeEach(() => {
  mock.timers.reset();
  mock.timers.enable({ apis: ["setTimeout"] });
  [local.refuses, session.refuses, FakeSocket.refuses, FakeSocket.all, reloads, doc.visibilityState] = [false, false, false, [], 0, "visible"];
  [local, session].forEach((it) => it.kept.clear());
  local.kept.set("deckhand.key", KEY);
});

test("the page dials the core it came from, says its key, and is live with the first view", () => {
  const { page, socket, is } = live();
  assert.deepEqual([socket.url, socket.binaryType], ["wss://studio:7780/ws", "arraybuffer"]);
  const [hello, subscribe] = socket.sent as unknown as [{ type: string; client: object }, { type: string }];
  assert.deepEqual([hello.type, hello.client, subscribe.type, is()], ["hello", { kind: "browser", key: KEY }, "view.subscribe", "live"]);
  page.dispose();
  assert.deepEqual([doc.count(), win.count(), socket.readyState, socket.onmessage], [0, 0, 3, null], "and it leaves nothing behind");
});

test("a page that is shown again, or whose network is back, asks at once; one that goes out of sight asks nothing", () => {
  const { page, socket } = live();
  const pings = () => socket.sent.filter((it) => it.type === "ping").length;
  for (const [n, wake] of [() => win.say("pageshow"), () => win.say("online"), () => doc.say("visibilitychange")].entries()) {
    wake();
    assert.equal(pings(), n + 1);
    socket.says({ type: "pong", n: n + 1 });
  }
  doc.visibilityState = "hidden";
  doc.say("visibilitychange");
  mock.timers.tick(100_000);
  assert.deepEqual([pings(), FakeSocket.all.length], [3, 1]);
  doc.visibilityState = "visible";
  doc.say("visibilitychange");
  mock.timers.tick(2500);
  assert.equal(FakeSocket.all.length, 2, "no word came, and it dials again");
  page.dispose();
});

test("a socket that closes at once, and one that the browser won't open, are tried again later", async () => {
  const page = new Core();
  page.start();
  const [first] = FakeSocket.all;
  first.goes();
  assert.equal(page.shown.getState().link.is, "away");
  FakeSocket.refuses = true;
  mock.timers.tick(1000);
  assert.deepEqual([FakeSocket.all.length, page.shown.getState().link.is], [1, "away"]);
  FakeSocket.refuses = false;
  mock.timers.tick(2000);
  assert.equal(FakeSocket.all.length, 2);
  first.goes(); // nobody listens to it
  await new Promise(setImmediate);
  assert.equal(FakeSocket.all.length, 2);
  page.dispose();
  mock.timers.tick(100_000);
  assert.equal(FakeSocket.all.length, 2);
});

test("a browser that keeps nothing isn't paired, and doesn't load the page anew for ever", () => {
  local.refuses = true;
  const none = new Core();
  none.start();
  assert.deepEqual([none.shown.getState().link.is, FakeSocket.all.length], ["unpaired", 0]);
  none.dispose();

  local.refuses = false;
  const outdated = () => {
    const page = new Core();
    page.start();
    FakeSocket.all.at(-1)!.opens();
    FakeSocket.all.at(-1)!.says({ type: "refused", protocol: { speaks: 3, accepts: 3 }, refusal: { code: "client_outdated", message: "Load the page anew." } });
    const { is } = page.shown.getState().link;
    page.dispose();
    return [is, reloads];
  };
  session.refuses = true;
  assert.deepEqual(outdated(), ["stopped", 0], "it couldn't tell the next time that it had done so");
  session.refuses = false;
  outdated();
  assert.equal(reloads, 1);
  assert.deepEqual(outdated(), ["stopped", 1], "once is enough");
});
