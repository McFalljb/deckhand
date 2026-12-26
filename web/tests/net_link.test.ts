// The page's link (src/net/link.ts, src/net/core.ts) against the core's real engine: when it dials, when it gives a link up,
// what an old one may still do, and what comes in pieces.

import assert from "node:assert/strict";
import { test } from "node:test";
import { Core } from "../src/net/core.ts";
import type { DocOpen, TerminalAttached } from "../src/net/protocol.ts";
import type { Channel, Payload } from "../src/net/streams.ts";
import { BROWSERS_COMMANDS } from "./browser.ts";
import { connected, docs, large, LATER, many, refuse, type StandInCore } from "./core.ts";

const OPEN: DocOpen = { target: { kind: "path", path: "/a" } };
const DOC = { doc: "doc_1", rev: 1, line_end: "lf", readonly: false, serial: "0", oldest_base: 0 } as const;
const is = (page: Core) => page.shown.getState().link.is;
/** What the test showed. (Beside it are the views that the engine makes itself: `client` and `confirmations`.) */
const seen = ({ shown }: Core) => ({ docs: shown.getState().views.docs });
const subscribes = (core: StandInCore) => core.heard.filter((it) => it.type === "view.subscribe").length;
const text = (payload: Payload) => (payload.end === "whole" ? new TextDecoder().decode(payload.bytes) : payload.why);

test("the page says hello as this browser, shows the views, and follows what moves", async () => {
  const { core, page } = await connected({ views: docs("one") });
  const [hello] = core.hellos;
  assert.deepEqual([hello.client, hello.run!.received], [{ kind: "browser", key: "1".repeat(64) }, 0]);
  const { welcome } = page.shown.getState();
  assert.deepEqual([welcome!.core.version, welcome!.caller], ["2.0.0", { kind: "user_in_browser", device: "dev_1" }]);
  assert.deepEqual(seen(page), docs("one"));
  core.show(docs("one", "two"));
  await core.clock.pass(5);
  assert.deepEqual(seen(page), docs("one", "two"));
  core.show(docs("one"));
  await core.clock.pass(5);
  assert.deepEqual(seen(page), docs("one"));
  assert.equal(subscribes(core), 1, "it was all said as changes");
  core.check();
});

test("a page asks only for the views it shows, and for one at least", async () => {
  // @ts-expect-error: a page without views would wait for them for ever
  const none = () => new Core(undefined, []);
  assert.equal(typeof none, "function");
  const { page } = await connected({ views: { ...docs("one"), actions: { can: [] } }, names: ["docs"] });
  assert.deepEqual(Object.keys(page.shown.getState().views), ["docs"]);
});

test("a page can what the core takes from a browser, and nothing else", async () => {
  const { core, page } = await connected();
  assert.deepEqual([...page.shown.getState().welcome!.commands].sort(), [...BROWSERS_COMMANDS].sort());
  assert.deepEqual([page.can("tab.close"), page.can("worktree.remove"), page.can("web.set_access")], [true, true, false], "at once, after a yes at the machine, and never");
  assert.deepEqual(await page.run("web.set_access", {} as never), { end: "not_run", why: "not_allowed" });
  await core.clock.pass(5);
  assert.equal(core.heard.filter((it) => it.type === "command").length, 0);
  core.check();
});

// ---- when it dials

test("a link that was up for a while is dialled again at once, and one that never was after 1, 2, 4 … 15 s", async () => {
  const { core, browser, page } = await connected({ views: docs("one") });
  await core.clock.pass(1000);
  browser.cut();
  await core.clock.pass(1);
  assert.equal(is(page), "away");
  assert.deepEqual(seen(page), docs("one"), "the last views stay to be read");
  await core.clock.pass(100 - 1);
  assert.equal(browser.wires.length, 1);
  await core.clock.pass(1);
  assert.equal(browser.wires.length, 2);
  await core.clock.pass(20);
  assert.equal(is(page), "live");

  core.isDown = true;
  browser.cut(); // it was up for less than a second
  const dials: number[] = [];
  for (let last = browser.wires.length, at = core.clock.now, n = 0; n < 60_000; n += 10) {
    await core.clock.pass(10);
    if (browser.wires.length === last) continue;
    dials.push(Math.round((core.clock.now - at) / 100) * 100);
    [last, at] = [browser.wires.length, core.clock.now];
  }
  assert.deepEqual(dials.slice(0, 6), [1000, 2000, 4000, 8000, 15_000, 15_000]);
  core.isDown = false;
  await core.clock.pass(15_000 + 20);
  assert.equal(is(page), "live");
  browser.cut();
  await core.clock.pass(1000 + 20);
  assert.equal(is(page), "live", "a whole view starts the waits anew");
  core.check();
});

test("a core that ends each link as soon as it is live is dialled a little later each time", async () => {
  const { core, browser, page } = await connected();
  const dials: number[] = [];
  for (let n = 0; n < 6; n++) {
    const at = core.clock.now, wires = browser.wires.length;
    core.endLinks(refuse("queue_full").refusal);
    while (browser.wires.length === wires) await core.clock.pass(100);
    dials.push(core.clock.now - at);
    await core.clock.pass(20);
    assert.equal(is(page), "live");
  }
  assert.deepEqual(dials.map((ms) => Math.floor(ms / 1000)), [1, 2, 4, 8, 15, 15]);
  await core.clock.pass(1000);
  core.endLinks(refuse("queue_full").refusal);
  await core.clock.pass(1000 + 20);
  assert.equal(is(page), "live", "one that was up for a while starts the waits anew");
  core.check();
});

test("a link on which nothing is heard is asked after 22 s and given up 3 s later", async () => {
  const { core, browser, page } = await connected({ views: docs("none") });
  await core.clock.pass(22_000 * 3);
  assert.equal(browser.wires.length, 1, "an answer is enough");
  assert.ok(core.heard.filter((it) => it.type === "ping").length >= 2);
  core.show(docs("one")); // heard now
  await core.clock.pass(1);
  browser.cut({ silently: true });
  await core.clock.pass(22_000 + 3000 - 1);
  assert.deepEqual([browser.wires.length, is(page)], [1, "live"]);
  await core.clock.pass(1);
  assert.deepEqual([browser.wires.length, is(page)], [2, "away"]);
  await core.clock.pass(20);
  assert.equal(is(page), "live");
  core.check();
});

test("a page that nobody looks at asks nothing, and asks at once when it is looked at again", async () => {
  const { core, browser, page } = await connected();
  browser.look(false);
  await core.clock.pass(22_000 * 5);
  assert.equal(core.heard.filter((it) => it.type === "ping").length, 0);
  browser.cut({ silently: true });
  browser.look(true);
  await core.clock.pass(2500 - 1);
  assert.equal(browser.wires.length, 1);
  await core.clock.pass(1);
  assert.equal(browser.wires.length, 2);
  await core.clock.pass(20);
  assert.equal(is(page), "live");
});

test("only its pong says that the link is alive: what was still on its way before it died doesn't", async () => {
  const { core, browser, page } = await connected({ views: docs("none") });
  browser.look(false);
  browser.look(true);
  core.show(docs("one"));
  await core.clock.pass(1);
  assert.deepEqual(seen(page), docs("one"), "it came after the ping");
  browser.cut({ silently: true });
  await core.clock.pass(2500 - 1);
  assert.equal(browser.wires.length, 1);
  await core.clock.pass(1);
  assert.equal(browser.wires.length, 2);
});

test("a pong gets more time while other things come, but no more than 30 s, however often the page asks again", async () => {
  const { core, browser } = await connected({ views: docs("none") });
  browser.stall(100_000); // no ping arrives, so no pong comes
  for (let s = 0; s < 30; s += 2) {
    browser.look(true); // (or the network is back once more)
    core.show(docs(`${s}`));
    await core.clock.pass(2000 - 1);
    assert.equal(browser.wires.length, 1);
    await core.clock.pass(1);
  }
  assert.equal(browser.wires.length, 2);
});

test("an answer ends only what was asked before it: a second wake has a deadline of its own", async () => {
  const { core, browser, page } = await connected();
  browser.look(false);
  browser.look(true);
  await core.clock.pass(1000); // the pong is here
  browser.cut({ silently: true });
  browser.look(true);
  await core.clock.pass(2499);
  assert.equal(browser.wires.length, 1);
  await core.clock.pass(1);
  assert.equal(browser.wires.length, 2);
  await core.clock.pass(20);
  assert.equal(is(page), "live");
});

test("a page that waits for its next try dials as soon as it is looked at", async () => {
  const { core, browser, page } = await connected();
  core.isDown = true;
  browser.cut();
  await core.clock.pass(8000);
  core.isDown = false;
  const before = browser.wires.length;
  browser.look(true);
  assert.equal(browser.wires.length, before + 1);
  await core.clock.pass(20);
  assert.equal(is(page), "live");
});

// ---- the pairing, and the build

test("a refused key is forgotten, but not the one that another tab stored meanwhile", async () => {
  const { core, browser, page } = await connected({ views: docs("one") });
  browser.paired = "2".repeat(64);
  browser.cut();
  await core.clock.pass(1000 + 1); // dialled with the old key
  browser.stored = "2".repeat(64);
  await core.clock.pass(20);
  assert.equal(browser.stored, "2".repeat(64));
  assert.notEqual(is(page), "unpaired");
  await core.clock.pass(15_000);
  assert.equal(is(page), "live");

  browser.paired = null;
  browser.cut();
  await core.clock.pass(15_000);
  assert.deepEqual([is(page), browser.stored, page.shown.getState().views], ["unpaired", null, {}], "and nothing of the core's is shown");
  assert.equal(page.shown.getState().link.why, "Deckhand doesn't let this browser in any more.");
  const dials = browser.wires.length;
  browser.look(true);
  await core.clock.pass(60_000);
  assert.equal(browser.wires.length, dials, "it waits for the user");
  browser.stored = browser.paired = "3".repeat(64);
  page.start();
  await core.clock.pass(20);
  assert.equal(is(page), "live");
});

test("a key that another tab forgot already isn't said to be another one", async () => {
  const { core, browser, page } = await connected();
  browser.paired = null;
  browser.cut();
  await core.clock.pass(1001);
  browser.stored = null;
  await core.clock.pass(20);
  const { is: now, why } = page.shown.getState().link;
  assert.deepEqual([now, why, browser.wires.length], ["unpaired", "Deckhand doesn't let this browser in any more.", 2]);
});

test("when web access is turned off the page stops, says so, and keeps its pairing until the user tries again", async () => {
  const { core, browser, page } = await connected({ views: docs("one") });
  const off = refuse("switched_off", "Web access was turned off in Deckhand.").refusal;
  const { stored } = browser;
  const run = page.run("tab.close", { tab: "tab_1" });
  core.endLinks(off);
  await core.clock.pass(20);
  assert.deepEqual([is(page), page.shown.getState().link.refusal, browser.stored, seen(page)], ["stopped", off, stored, docs("one")]);
  browser.look(false);
  browser.look(true);
  await core.clock.pass(100_000);
  assert.equal(browser.wires.length, 1, "nothing but the user dials");
  page.start();
  await core.clock.pass(20);
  assert.deepEqual([is(page), (await run).end, core.did.length], ["live", "ok", 1], "and what was asked isn't lost");
  core.endLinks(refuse("not_accepting").refusal);
  await core.clock.pass(20);
  assert.deepEqual([is(page), browser.stored], ["unpaired", null], "at any time, not only at the hello");
  core.check();
});

test("a browser that lost its cookie is told so, and a core that doesn't answer unpairs nobody", async () => {
  const { core, browser, page } = await connected();
  core.isDown = true;
  browser.cut();
  await core.clock.pass(40_000);
  assert.equal(is(page), "away");
  core.isDown = false;
  browser.hasCookie = false;
  await core.clock.pass(15_000 + 20);
  assert.equal(is(page), "unpaired");
  assert.notEqual(browser.stored, null, "the key wasn't refused");
});

test("each word that a core ends a link with is followed", async () => {
  for (const [code, state, dials] of [
    ["switched_off", "stopped", false], ["not_deckhand", "stopped", false], ["bad_message", "stopped", false], ["hello_first", "stopped", false], ["too_large", "stopped", false],
    ["unknown_token", "unpaired", false], ["not_accepting", "unpaired", false],
    ["already_exists", "live", true], ["queue_full", "live", true], ["too_many_links", "live", true], ["timeout", "live", true], ["internal", "live", true],
  ] as const) {
    const { core, browser, page } = await connected();
    core.endLinks(refuse(code).refusal);
    await core.clock.pass(20_000);
    assert.deepEqual([is(page), browser.wires.length > 1], [state, dials], code);
    const [first, second] = core.hellos.map((hello) => hello.run!.id);
    if (dials) assert.equal(first !== second, code === "already_exists", `${code}: only a run that is somebody else's gets another`);
    core.check();
  }
});

test("a late `whoami` of an old try changes nothing on the new link", async () => {
  const { core, browser, page } = await connected();
  let say: (who: { paired: boolean }) => void = () => {};
  browser.whoami = () => new Promise((done) => (say = done));
  core.isDown = true;
  browser.cut();
  await core.clock.pass(1000 + 5);
  core.isDown = false;
  page.start();
  await core.clock.pass(20);
  say({ paired: false });
  await core.clock.pass(20);
  assert.equal(is(page), "live");
});

test("nothing that an old socket still says or does reaches the page", async () => {
  const { core, browser, page } = await connected({ views: docs("one") });
  const old = browser.wire as unknown as { page: { message(data: unknown): void; close(): void; open(): void } };
  browser.cut();
  await core.clock.pass(1000 + 20);
  assert.equal(is(page), "live");
  const [hellos, link] = [core.hellos.length, page.shown.getState().link];
  old.page.message(new Uint8Array([1, 2, 3]).buffer);
  old.page.open();
  old.page.close();
  await core.clock.pass(20);
  assert.deepEqual([core.hellos.length, page.shown.getState().link, browser.stored], [hellos, link, "1".repeat(64)]);
});

test("another version of the core loads the page anew, unless something would be lost", async () => {
  const one = await connected();
  one.core.restart({ version: "2.0.0" });
  await one.core.clock.pass(1000 + 20);
  assert.deepEqual([one.browser.reloads, is(one.page)], [0, "live"], "the same version, started again");
  one.core.restart({ version: "2.1.0" });
  await one.core.clock.pass(1000 + 20);
  assert.equal(one.browser.reloads, 1);

  const two = await connected();
  let typed = true;
  two.page.holdsUnsent(() => typed);
  two.core.restart({ version: "2.1.0" });
  await two.core.clock.pass(1000 + 20);
  assert.deepEqual([two.browser.reloads, is(two.page), two.page.shown.getState().otherVersion], [0, "live", true], "it goes on, and the page offers it");
  typed = false;
  assert.equal(two.page.hasUnsent(), false);
  two.page.reload();
  assert.equal(two.browser.reloads, 1);

  const three = await connected();
  three.core.on("agent.start", () => LATER);
  const run = three.page.run("agent.start", { harness: "pi", place: { kind: "session" } });
  await three.core.clock.pass(5);
  three.core.restart({ version: "2.1.0" });
  await three.core.clock.pass(1000 + 20);
  assert.deepEqual([three.browser.reloads, three.page.shown.getState().otherVersion, (await run).end], [0, true, "unknown"], "a command that hasn't ended would be lost, too");
});

test("the page is of the build that it was loaded with, also when it is paired again", async () => {
  const { core, browser, page } = await connected();
  page.unpaired();
  assert.equal(is(page), "unpaired");
  core.restart({ version: "2.1.0" });
  let typed = true;
  page.holdsUnsent(() => typed);
  page.start();
  await core.clock.pass(20);
  assert.deepEqual([browser.reloads, is(page), page.shown.getState().otherVersion], [0, "live", true]);
  typed = false;
  page.unpaired();
  page.start();
  await core.clock.pass(20);
  assert.equal(browser.reloads, 1);
});

test("a page of an old build loads anew once, and says so when that didn't help", async () => {
  const { core, browser, page } = await connected();
  browser.protocol = { speaks: 1, accepts: 1 };
  browser.cut();
  await core.clock.pass(1000 + 20);
  assert.equal(browser.reloads, 1);
  const again = new Core(browser);
  again.start();
  await core.clock.pass(20);
  const { link } = again.shown.getState();
  assert.deepEqual([browser.reloads, link.is, link.refusal?.message], [1, "stopped", "This client is older than Deckhand."]);
  browser.protocol = null;
  again.start();
  await core.clock.pass(20);
  assert.equal(is(again), "live");
  assert.equal(browser.wasReloaded(), false, "the next time it may load anew again");
  assert.notEqual(is(page), "live");
});

test("a second welcome ends the link", async () => {
  const { core, browser, page } = await connected();
  core.sayRaw({ type: "welcome", ...page.shown.getState().welcome });
  await core.clock.pass(5);
  assert.equal(is(page), "away");
  await core.clock.pass(1000 + 20);
  assert.deepEqual([is(page), browser.wires.length], ["live", 2]);
});

// ---- the views

test("a change after a gap is never shown: everything is asked for once, and nobody acts on the old views until it is here", async () => {
  const { core, browser, page } = await connected({ views: docs("one") });
  browser.loses("view.delta");
  for (const path of ["lost", "after the gap", "last"]) core.show(docs(path));
  await core.clock.pass(2);
  assert.deepEqual([is(page), seen(page)], ["away", docs("one")]);
  assert.deepEqual(await page.run("tab.close", { tab: "tab_1" }), { end: "not_run", why: "offline" });
  await core.clock.pass(20);
  assert.deepEqual([is(page), seen(page), subscribes(core)], ["live", docs("last"), 2]);
  core.check();
});

test("a view of everything can come in pieces, and one that is damaged is asked for again", async () => {
  const { core, browser, page } = await connected({ views: docs("one"), largeView: 1000 });
  core.show(many("two"));
  await core.clock.pass(3);
  assert.deepEqual(seen(page), docs("one"), "not before all of it is here");
  await core.clock.pass(20);
  assert.deepEqual([seen(page), subscribes(core)], [many("two"), 1]);
  browser.loses("piece");
  core.show(many("three"));
  await core.clock.pass(3);
  assert.deepEqual(seen(page), many("two"));
  await core.clock.pass(30);
  assert.deepEqual([is(page), seen(page), subscribes(core)], ["live", many("three"), 2]);
  core.check();
});

test("a link that goes in the middle of a large view leaves nothing of it", async () => {
  const { core, browser, page } = await connected({ views: docs("one"), largeView: 1000 });
  core.show(many("two"));
  await core.clock.pass(3);
  browser.cut();
  core.show(docs("three"));
  await core.clock.pass(1000 + 20);
  assert.deepEqual([is(page), seen(page)], ["live", docs("three")]);
  core.check();
});

// ---- what a reply announces

test("a document's text is taken in at once, though its answer still waits for its view", async () => {
  const { core, browser, page } = await connected({ views: docs("one"), largeView: 1000 });
  const long = "ä\r\n".repeat(60_000);
  core.on("doc.open", () => (core.show(many("two")), { ...DOC, text: large(long) }));
  browser.loses("piece"); // of the view: it has to come again, after the text
  let got: Payload | undefined, over = false;
  const run = page.run("doc.open", OPEN).then(async (ended) => {
    over = true;
    assert.ok(ended.end === "ok");
    got = await page.payload(ended.reply.text);
  });
  while (subscribes(core) < 2) await core.clock.pass(1);
  assert.equal(over, false);
  await core.clock.pass(50);
  await run;
  assert.equal(text(got!), long);
  core.check();
});

test("an image comes in as many pieces as it needs", async () => {
  const { core, page } = await connected();
  const image = Uint8Array.from({ length: 200_000 }, (_, n) => n % 251);
  core.on("doc.image", () => ({ kind: "png", image: large(image) }));
  const run = page.run("doc.image", { doc: "doc_1", source: "a.png" });
  await core.clock.pass(50);
  const ended = await run;
  assert.ok(ended.end === "ok");
  const got = await page.payload(ended.reply.image);
  assert.ok(got.end === "whole", "it is lost");
  assert.ok(Buffer.from(got.bytes).equals(image)); // (`deepEqual` would write out every byte)
  core.check();
});

test("what comes with a new answer is taken in on a new link too, before its first whole view", async () => {
  const { core, browser, page } = await connected({ views: docs("one") });
  core.on("doc.open", () => LATER);
  const run = page.run("doc.open", OPEN);
  await core.clock.pass(5);
  browser.cut();
  while (core.hellos.length < 2) await core.clock.pass(1);
  assert.notEqual(is(page), "live");
  core.finish(core.running("doc.open"), { ...DOC, text: large("the text") });
  await core.clock.pass(50);
  const ended = await run;
  assert.ok(ended.end === "ok");
  assert.equal(text(await page.payload(ended.reply.text)), "the text");
  core.check();
});

test("a text whose link went is lost, and says so, also when its answer comes again on the next link", async () => {
  for (const [ms, hears] of [[4, 1], [1, 0]]) {
    const { core, browser, page } = await connected();
    core.on("doc.open", () => ({ ...DOC, text: large("x".repeat(300_000)) }));
    let got = 0;
    const run = page.run("doc.open", OPEN).finally(() => got++);
    await core.clock.pass(ms);
    assert.deepEqual([core.did.length, got], [1, hears]);
    browser.cut();
    await core.clock.pass(1000 + 20);
    const ended = await run;
    assert.ok(ended.end === "ok");
    assert.equal(text(await page.payload(ended.reply.text)), "link");
    assert.deepEqual([core.did.length, is(page)], [1, "live"]);
    core.check();
  }
});

// ---- the rest

test("what the core asks of a client gets one answer: a browser can't", async () => {
  const { core, page } = await connected();
  core.sayRaw({ type: "call", call: 7, what: "something" });
  await core.clock.pass(5);
  const answers = core.heard.filter((it) => it.type === "answer");
  assert.deepEqual(answers.map(({ call, answer }) => [call, answer.end === "refused" && answer.refusal.code]), [[7, "unsupported"]]);
  assert.equal(is(page), "live");
});

test("what the core says by itself is heard until nobody listens, and what a later build says is passed over", async () => {
  const { core, page } = await connected();
  const heard: string[] = [];
  const stop = page.hear("toast", (toast) => heard.push(toast.text));
  core.say({ type: "toast", text: "one", tone: "info" });
  core.sayRaw({ type: "something.new", text: "?" });
  await core.clock.pass(5);
  stop();
  core.say({ type: "toast", text: "two", tone: "info" });
  await core.clock.pass(5);
  assert.deepEqual([heard, is(page)], [["one"], "live"]);
});

const ATTACHED = { type: "terminal.attached", tab: "tab_1", to: { attach: 1 }, channel: 1077, run: "0", output: 0, input: 0, refused: 0, takes: true, grid: { cols: 80, rows: 24, width: 720, height: 444 } } as const;

test("each link says once that it is live, and a terminal's channel is dead with its link", async () => {
  const { core, browser, page } = await connected();
  let lives = 0;
  const frames: string[] = [], channels: Channel[] = [], told: TerminalAttached[] = [];
  page.onLive(() => lives++);
  page.hear("terminal.attached", (on) => {
    told.push(on);
    channels.push(page.channel(on, { frame: (frame) => frames.push(frame.kind), lost: () => frames.push("lost") }));
  });
  const credit = { kind: "credit", bytes: 3 } as const;
  core.say(ATTACHED);
  core.frame({ kind: "data", channel: 1077, offset: 0, bytes: new Uint8Array(3) });
  await core.clock.pass(5);
  assert.equal(channels[0].send(credit), true);
  await core.clock.pass(5);
  browser.cut();
  await core.clock.pass(5);
  assert.deepEqual([channels[0].send(credit), page.tell({ type: "terminal.detach", tab: "tab_1" })], [false, false]);
  await core.clock.pass(1000 + 20);
  assert.equal(page.channel(told[0], { frame: () => frames.push("wrong") }).send(credit), false, "it was another link's terminal");
  core.say(ATTACHED); // the same number is another stream's now
  core.show(docs("one")); // (it comes whole, for there were no documents)
  await core.clock.pass(5);
  assert.deepEqual([channels[0].send(credit), channels[1].send(credit)], [false, true]);
  channels[0].stop();
  assert.equal(channels[1].send(credit), true);
  // @ts-expect-error: a browser never sends a picture of a terminal
  const picture = () => channels[1].send({ kind: "snapshot", offset: 0, bytes: new Uint8Array(0) });
  assert.equal(typeof picture, "function");
  await core.clock.pass(5);
  assert.deepEqual([lives, frames, core.frames.length], [1, ["data", "lost"], 3]);
  core.check();
});

test("a terminal is taken while it is told, each time anew: what was given out for it before stays dead", async () => {
  const { core, browser, page } = await connected();
  const channels: Channel[] = [], told: TerminalAttached[] = [], frames: string[] = [];
  const listener = { frame: ({ kind }: { kind: string }) => void frames.push(kind) }; // the same one each time
  page.hear("terminal.attached", (on) => {
    told.push(on);
    channels.push(page.channel(on, listener));
  });
  const focus = { kind: "focus", gained: true } as const;
  const sends = () => channels.map((channel) => channel.send(focus));
  core.say(ATTACHED);
  await core.clock.pass(5);
  assert.equal(page.channel(told[0], listener).send(focus), false, "that is over, and the number may be another terminal's");
  assert.deepEqual(sends(), [true]);
  core.frame({ kind: "close", channel: 1077 });
  await core.clock.pass(5);
  core.say(ATTACHED); // another terminal has the number now
  await core.clock.pass(5);
  assert.deepEqual(sends(), [false, true]);
  channels[0].stop();
  assert.deepEqual(sends(), [false, true]);
  browser.cut();
  await core.clock.pass(1000 + 20);
  core.say(ATTACHED);
  await core.clock.pass(5);
  channels[1].stop();
  assert.deepEqual([sends(), frames], [[false, false, true], ["close"]]);
  core.check();
});

test("a listener that ends the link leaves no terminal of it for the next one", async () => {
  const { core, page } = await connected();
  const channels: Channel[] = [];
  page.hear("terminal.attached", () => page.unpaired());
  page.hear("terminal.attached", (on) => channels.push(page.channel(on, { frame: () => {} })));
  core.say(ATTACHED);
  await core.clock.pass(5);
  page.start();
  await core.clock.pass(20);
  assert.deepEqual([is(page), channels.map((channel) => channel.send({ kind: "focus", gained: true }))], ["live", [false]]);
  core.check();
});

test("a page that is disposed leaves nothing behind", async () => {
  const { core, browser, page } = await connected();
  const run = page.run("tab.close", { tab: "tab_1" });
  page.dispose();
  assert.equal((await run).end, "unknown");
  await core.clock.pass(100_000);
  assert.equal(browser.timers, 0);
});
