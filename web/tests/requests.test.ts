// What becomes of the commands a page sends (src/net/requests.ts), whatever happens to the link: each ends exactly once,
// none is done twice, and what nobody can tell is said to be unknown. The other end is the core's real engine.

import assert from "node:assert/strict";
import { test } from "node:test";
import fc from "fast-check";
import { asks, type Confirm } from "../src/net/asks.ts";
import { Core } from "../src/net/core.ts";
import type { AgentStart, AskRow, Command, DocOpen, Views } from "../src/net/protocol.ts";
import type { Ended } from "../src/net/requests.ts";
import { connected, docs, large, LATER, many, NOT_YET, refuse, StandInCore } from "./core.ts";

const BACK = 1030; // the next dial is after 1 s
const AGENT: AgentStart = { harness: "pi", place: { kind: "session" } };
const STARTED = { agent: "agt_1" } as const;
const TRASHED = { trashed: [], failed: [] };
const CONVERSATION = "conv_1";
const OPEN: DocOpen = { target: { kind: "path", path: "/a" } };
const OPENED = { doc: "doc_1", rev: 1, line_end: "lf", readonly: false, serial: "0", oldest_base: 0 } as const;
/** What became of it, as a word, and how often. */
function follow(run: Promise<Ended>): { is: string; times: number } {
  const it = { is: "open", times: 0 };
  void run.then((ended) => {
    it.times++;
    it.is = ended.end === "refused" ? ended.refusal.code : ended.end === "not_run" ? ended.why : ended.end;
  });
  return it;
}
/** What waits for a yes or a no. */
const confirms = (page: Core) => asks(page.shown.getState()).filter((it): it is Confirm => it.kind === "confirm");
const close = (page: Core, n = 1) => follow(page.run("tab.close", { tab: `tab_${n}` }));
/** For what has to end at once, without the core. */
async function atOnce(run: Promise<Ended>): Promise<string> {
  const it = follow(run);
  await new Promise(setImmediate);
  return it.is;
}
const states = (page: Core) => [...page.shown.getState().open.values()].map((it) => it.state);
const count = (list: readonly { type: string }[], type: string) => list.filter((it) => it.type === type).length;

test("a command ends with its reply or its refusal, and only one that the core takes is sent", async () => {
  const { core, page } = await connected({ views: { actions: { can: ["tab.close", "file.trash"] } } });
  const one = close(page);
  assert.deepEqual([states(page), one.is], [["sent"], "open"]);
  core.on("file.trash", () => refuse("busy"));
  const two = follow(page.run("file.trash", { paths: [] }));
  await core.clock.pass(5);
  assert.deepEqual([one, two, states(page)], [{ is: "ok", times: 1 }, { is: "busy", times: 1 }, []]);
  const heard = core.heard.length;
  assert.equal(page.can("tab.keep"), false);
  assert.equal(await atOnce(page.run("tab.keep", { tab: "tab_1" })), "not_allowed");
  assert.equal(await atOnce(page.run("file.trash", { paths: ["x".repeat(17 << 20)] })), "too_large");
  await core.clock.pass(5);
  assert.equal(core.heard.length, heard);
  core.check();
});

test("an answer waits for the view it speaks of", async () => {
  const { core, browser, page } = await connected({ views: docs(), largeView: 1000 });
  core.on("tab.close", () => (core.show(many("new")), {}));
  browser.holds("pieces");
  const it = close(page);
  await core.clock.pass(20);
  assert.equal(it.is, "open");
  browser.holds("nothing");
  await core.clock.pass(20);
  assert.equal(it.is, "ok");
  assert.deepEqual(page.shown.getState().views.docs, many("new").docs);
  core.check();
});

test("an answer that waits when its link goes is given out with the next link's view", async () => {
  const { core, browser, page } = await connected({ views: docs(), largeView: 1000 });
  core.on("tab.close", () => (core.show(many("new")), {}));
  browser.holds("pieces");
  const it = close(page);
  await core.clock.pass(20);
  browser.cut();
  await core.clock.pass(1001);
  browser.holds("nothing");
  assert.equal(it.is, "open");
  await core.clock.pass(20);
  assert.equal(it.is, "ok", "a view of the next link is later than any before");
});

test("an answer that waits for its view is given out when the pairing ends, and when the core has forgotten the page", async () => {
  for (const what of ["the pairing ends", "the core forgets"]) {
    const { core, browser, page } = await connected({ views: docs(), largeView: 1000 });
    for (let n = 0; n < 9; n++) core.show(docs(`${n}`)); // so its first views, once it is unknown, don't have a higher number than the last ones
    await core.clock.pass(20);
    core.on("tab.close", () => (core.show(many("new")), {}));
    browser.holds("pieces");
    const it = close(page);
    await core.clock.pass(20);
    assert.equal(it.is, "open");
    if (what === "the pairing ends") page.unpaired();
    else {
      await core.forgetPages();
      browser.holds("nothing");
      await core.clock.pass(15_020); // (it waits so long between two tries by now)
    }
    await core.clock.pass(BACK);
    assert.deepEqual([it, core.did.length], [{ is: "ok", times: 1 }, 1], what);
  }
});

// ---- the link goes at each step

test("a command that never arrived is sent again under its own id, and done once", async () => {
  const { core, browser, page } = await connected();
  const it = close(page);
  browser.cut();
  await core.clock.pass(BACK);
  assert.deepEqual([it, core.did.length], [{ is: "ok", times: 1 }, 1]);
  const sent = core.heard.filter((it) => it.type === "command");
  assert.deepEqual(sent.map((it) => it.command.type), ["request.outcome", "tab.close"]);
  core.check();
});

test("one that was done while its answer was lost is not done again", async () => {
  const { core, browser, page } = await connected();
  const it = close(page);
  await core.clock.pass(1);
  assert.equal(core.did.length, 1);
  browser.cut();
  await core.clock.pass(5);
  assert.deepEqual([it.is, states(page)], ["open", ["sent"]], "a lost link is no answer");
  await core.clock.pass(BACK);
  assert.deepEqual([it, core.did.length], [{ is: "ok", times: 1 }, 1]);
  core.check();
});

test("one that takes long goes on while the page is away, and its end is told on the next link", async () => {
  const { core, browser, page } = await connected();
  core.on("agent.start", () => LATER);
  const it = follow(page.run("agent.start", AGENT));
  await core.clock.pass(5);
  assert.deepEqual(states(page), ["pending"]);
  const id = core.running("agent.start");
  browser.cut();
  await core.clock.pass(5);
  core.finish(id, STARTED);
  await core.clock.pass(BACK);
  assert.deepEqual(it, { is: "ok", times: 1 });

  const next = follow(page.run("agent.start", AGENT));
  await core.clock.pass(5);
  browser.cut();
  await core.clock.pass(BACK);
  assert.deepEqual([next.is, states(page)], ["open", ["pending"]], "it still runs");
  core.finish(core.running("agent.start"), refuse("busy"));
  await core.clock.pass(5);
  assert.deepEqual(next, { is: "busy", times: 1 });
  core.check();
});

test("after a restart: what was done is known, what was running is unknown, and what never came is sent", async () => {
  const { core, browser, page } = await connected();
  core.on("agent.start", () => LATER);
  core.on("file.trash", () => NOT_YET);
  const running = follow(page.run("agent.start", AGENT)), waiting = follow(page.run("file.trash", { paths: ["/a"] }));
  await core.clock.pass(5);
  const done = close(page, 1);
  await core.clock.pass(1);
  const never = close(page, 2);
  core.restart();
  core.on("file.trash", () => TRASHED);
  await core.clock.pass(BACK);
  assert.deepEqual([done.is, running.is, waiting.is, never.is], ["ok", "unknown", "ok", "ok"]);
  assert.deepEqual(core.did.map((it) => it.command.type), ["agent.start", "tab.close", "file.trash", "tab.close"], "one that had only waited so far did nothing, and is sent again");
  assert.equal(browser.reloads, 0);
  core.check();
});

test("one whose reply is too large to be kept is said to be done, without it", async () => {
  const { core, page } = await connected();
  core.on("doc.open", () => ({ ...OPENED, text: large("x") }));
  const it = follow(page.run("doc.open", OPEN));
  await core.clock.pass(1);
  core.restart();
  await core.clock.pass(BACK);
  assert.deepEqual([it, core.did.length], [{ is: "done", times: 1 }, 1]);
  core.check();
});

test("when the core knows nothing any more, nothing is sent again", async () => {
  for (const forget of ["store", "pages"]) {
    const { core, page } = await connected();
    const it = close(page);
    await core.clock.pass(1);
    if (forget === "store") core.restart({ store: false });
    else await core.forgetPages();
    await core.clock.pass(15_020 + BACK);
    assert.deepEqual([it, core.did.length], [{ is: "unknown", times: 1 }, 1], forget);
    const next = close(page, 2);
    await core.clock.pass(5);
    assert.equal(next.is, "ok");
    core.check();
  }
});

test("while one may have to be sent again, no answer to a later one is acknowledged: the core would forget that the first never came", async () => {
  const { core, browser, page } = await connected();
  const first = close(page, 1);
  browser.cut();
  let second = first;
  const stop = page.onLive(() => {
    second = close(page, 2);
    browser.stall(500); // what goes after it, the first one again, is still under way when that link goes too
  });
  while (second.is === "open") await core.clock.pass(1);
  stop();
  assert.deepEqual([first.is, second.is, core.did.length], ["open", "ok", 1]);
  browser.cut();
  await core.clock.pass(BACK);
  assert.deepEqual([first, core.did.length], [{ is: "ok", times: 1 }, 2]);
  core.check();
});

test("one that is only for its link is never sent on another", async () => {
  const { core, browser, page } = await connected();
  const { no } = page.shown.getState().link;
  const it = follow(page.run("terminal.send_text", { tab: "tab_1", text: "ls" }, { link: no }));
  browser.cut();
  await core.clock.pass(BACK);
  assert.deepEqual([it, core.did.length], [{ is: "link_lost", times: 1 }, 0]);
  assert.equal(await atOnce(page.run("terminal.send_text", { tab: "tab_1", text: "ls" }, { link: no })), "link_lost");
  core.check();
});

test("a core that refuses this build of the page ends the link, and nothing that was asked", async () => {
  const { core, browser, page } = await connected();
  core.on("agent.start", () => LATER);
  core.on("doc.edit", () => ({ rev: 2, rebased: false }));
  const running = follow(page.run("agent.start", AGENT));
  await core.clock.pass(5);
  const edit = follow(page.run("doc.edit", { doc: "doc_1", base_rev: 1, changes: [{ at: 0, delete: 0, insert: "a" }] }));
  browser.cut(); // before it arrives
  for (const [speaks, code] of [[1, "client_outdated"], [9, "core_outdated"]] as const) {
    browser.protocol = { speaks, accepts: speaks };
    page.start();
    await core.clock.pass(20);
    const { link } = page.shown.getState();
    assert.deepEqual([link.is, link.refusal?.code, browser.reloads], ["stopped", code, 0]);
    assert.deepEqual([edit.is, running.is, page.hasUnsent()], ["open", "open", true]);
  }
  core.finish(core.running("agent.start"), STARTED);
  browser.protocol = null;
  page.start();
  await core.clock.pass(20);
  assert.deepEqual([edit, running], [{ is: "ok", times: 1 }, { is: "ok", times: 1 }]);
  assert.equal(count(core.did.map((it) => it.command), "doc.edit"), 1);
  assert.equal(new Set(core.hellos.map((it) => it.run!.id)).size, 1, "it is one run of the page all the time");
  core.check();
});

test("another pairing gets nothing of the last one's: what is open ends as unknown", async () => {
  const { core, browser, page } = await connected();
  const it = close(page);
  browser.cut();
  browser.stored = browser.paired = "2".repeat(64);
  await core.clock.pass(BACK);
  assert.deepEqual([it, core.did.length], [{ is: "unknown", times: 1 }, 0]);
  assert.notEqual(core.hellos[0].run!.id, core.hellos[1].run!.id);
  core.check();
});

test("a missing answer isn't jumped over: nothing is acknowledged, and the link begins anew", async () => {
  const { core, browser, page } = await connected();
  const first = close(page);
  await core.clock.pass(5);
  const told = count(core.heard, "received");
  browser.loses("result");
  const lost = close(page, 2);
  await core.clock.pass(5);
  const next = close(page, 3);
  await core.clock.pass(5);
  assert.deepEqual([count(core.heard, "received"), browser.wires.length, first.is, lost.is, next.is], [told, 1, "ok", "open", "open"]);
  await core.clock.pass(BACK);
  assert.deepEqual([browser.wires.length, lost, next, core.did.length], [2, { is: "ok", times: 1 }, { is: "ok", times: 1 }, 3]);
  core.check();
});

test("a page doesn't wait for ever on a link that looks healthy: a pong proves that all before its ping was answered", async () => {
  for (const isBusy of [false, true]) {
    const { core, browser, page } = await connected({ views: docs() });
    browser.loses("result");
    const it = close(page);
    for (let s = 0; s < 30; s++) {
      if (isBusy) core.show(docs(`${s}`)); // so the link is never quiet
      await core.clock.pass(1000);
    }
    assert.deepEqual([it, browser.wires.length, core.did.length], [{ is: "ok", times: 1 }, 2, 1], isBusy ? "with much to see" : "with nothing to see");
    core.check();
  }
});

test("a command that arrives late, over a link that the page gave up on, is done once, and all after it is answered", async () => {
  for (let late = 2499; late < 2510; late++) { // before, while and after the page says hello on its next link
    const { core, browser, page } = await connected();
    browser.stall(late);
    const first = close(page);
    browser.look(false);
    browser.look(true);
    await core.clock.pass(2600);
    assert.deepEqual([browser.wires.length, page.shown.getState().link.is], [2, "live"]);
    const second = close(page, 2);
    await core.clock.pass(20);
    assert.deepEqual([first, second, core.did.length], [{ is: "ok", times: 1 }, { is: "ok", times: 1 }, 2], `${late} ms late`);
    core.check();
  }
});

test("where the core counts from is the page's count too, also when that is less than it had", async () => {
  const { core, browser, page } = await connected();
  core.on("agent.start", () => LATER);
  const running = follow(page.run("agent.start", AGENT)); // so the next core knows this run of the page
  for (let n = 0; n < 5; n++) close(page, n);
  await core.clock.pass(20);
  core.restart();
  while (core.hellos.length < 2) await core.clock.pass(1);
  browser.cut(); // its welcome, which has no answers, is lost
  await core.clock.pass(2 * BACK);
  assert.deepEqual([core.hellos.map((it) => it.run!.received), running.is], [[0, 6, 6], "unknown"]);
  const next = close(page, 9);
  await core.clock.pass(20);
  assert.deepEqual([next, browser.wires.length], [{ is: "ok", times: 1 }, 3]);
  core.check();
});

test("answers that were let go are asked about, and the others are taken also without their `pending`", async () => {
  const { core, browser, page } = await connected();
  core.on("conversation.info", () => LATER);
  browser.holds("everything");
  const all = Array.from({ length: 50 }, () => follow(page.run("conversation.info", { conversation: CONVERSATION })));
  await core.clock.pass(60);
  browser.cut();
  browser.holds("nothing");
  for (const id of core.runningAll("conversation.info")) core.finish(id, { conversation: CONVERSATION, harness: "pi", title: "", folder: "/a", text: "x".repeat(100_000) }); // 5 MB, of which 4 are kept
  await core.clock.pass(BACK + 200);
  const kept = all.findIndex((it) => it.is === "ok");
  assert.ok(kept > 5 && kept < 15, `${kept} were let go`);
  all.forEach((it, n) => assert.deepEqual(it, { is: n < kept ? "unknown" : "ok", times: 1 }));
  assert.equal(core.did.length, 50);
  core.check();
});

test("an answer that is held back comes out with the next link's first views, also when those are of an earlier epoch", async () => {
  const core = new StandInCore({ views: docs(), largeView: 1000 });
  for (let n = 0; n < 60; n++) core.restart(); // its epochs are ahead of the clock by now
  const browser = core.browser(), page = new Core(browser);
  page.start();
  await core.clock.pass(20);
  core.on("tab.close", () => (core.show(many("new")), {}));
  core.on("agent.start", () => LATER);
  browser.holds("pieces");
  const held = close(page), running = follow(page.run("agent.start", AGENT));
  await core.clock.pass(10);
  const before = page.shown.getState().welcome!.core.epoch;
  assert.deepEqual([held.is, states(page)], ["open", ["pending", "pending"]]);
  core.restart({ store: false });
  while (core.hellos.length < 2) await core.clock.pass(1);
  await core.clock.pass(10);
  const { welcome, link } = page.shown.getState();
  assert.ok(Number(welcome!.core.epoch) < Number(before), `${welcome!.core.epoch} after ${before}`);
  assert.deepEqual([link.is, held.is, running.is], ["away", "open", "open"], "the views that are here are of the last core, and show nothing of what this one says");
  browser.holds("nothing");
  await core.clock.pass(20);
  assert.deepEqual([held, running], [{ is: "ok", times: 1 }, { is: "unknown", times: 1 }]);
  core.check();
});

test("what the core says was done already was done", async () => {
  const { core, page } = await connected();
  core.on("tab.close", () => refuse("already_done"));
  const it = close(page);
  await core.clock.pass(5);
  assert.deepEqual(it, { is: "done", times: 1 });
});

test("an answer to something that this page never sent ends the link", async () => {
  const { core, browser, page } = await connected();
  const it = close(page);
  await core.clock.pass(5);
  const { id } = core.heard.find((it) => it.type === "command")!;
  const answer = { type: "result", serial: 2, needs: { epoch: "1", rev: 1 }, result: { state: "pending" } };
  core.sayRaw({ ...answer, id });
  await core.clock.pass(5);
  assert.equal(browser.wires.length, 1, "one that is over can be answered once more");
  assert.equal(page.shown.getState().link.is, "live");
  core.sayRaw({ ...answer, serial: 3, id: id.replace(/1$/, "7") });
  await core.clock.pass(BACK + 10);
  assert.deepEqual([it.is, browser.wires.length, page.shown.getState().link.is], ["ok", 2, "live"]);
});

test("each number is of one answer: the same one twice ends the link", async () => {
  const { core, browser, page } = await connected();
  close(page);
  await core.clock.pass(5);
  const { id } = core.heard.find((it) => it.type === "command")!;
  core.sayRaw({ type: "result", id, serial: 1, needs: { epoch: "1", rev: 1 }, result: { state: "pending" } });
  await core.clock.pass(BACK + 10);
  assert.deepEqual([browser.wires.length, page.shown.getState().link.is], [2, "live"]);
});

// ---- approvals

/** A question that the test makes up: the engine's own begin with ask_1. */
const row = (ask: `ask_${number}`, at: number, token?: string): AskRow => ({ ask, by: { kind: "user_in_browser", device: "dev_1" }, at, asked: { kind: "confirm", command: "file.trash", summary: "Sure?", may_cancel: true, ...(token && { token }) } });
const rows = (...all: AskRow[]): Views => ({ confirmations: Object.fromEntries(all.map((row) => [row.ask, row])) });

test("a command that asks first waits for the user, and ends once with what became of it", async () => {
  const { core, page } = await connected();
  core.asksFirst("file.trash", "3 files.");
  core.on("file.trash", () => TRASHED);
  for (const yes of [true, false]) {
    const it = follow(page.run("file.trash", { paths: ["/a"] }));
    await core.clock.pass(5);
    const [ask] = confirms(page), [open] = page.shown.getState().open.values();
    assert.deepEqual([open.state, open.ask, ask.may, it.is], ["asks_user", ask.row.ask, "yes_or_no", "open"]);
    assert.match(ask.row.asked.summary, /3 files\./);
    const said = follow(page.decide(ask, yes));
    await core.clock.pass(5);
    assert.deepEqual([said.is, it, confirms(page)], ["ok", { is: yes ? "ok" : "declined", times: 1 }, []]);
  }
  assert.equal(count(core.did.map((it) => it.command), "file.trash"), 1);
  core.check();
});

test("a question that stays open is no dead link, however long", async () => {
  const { core, browser, page } = await connected();
  core.asksFirst("file.trash", "3 files.");
  core.on("file.trash", () => TRASHED);
  const it = follow(page.run("file.trash", { paths: ["/a"] }));
  await core.clock.pass(300_000);
  assert.ok(core.heard.filter((it) => it.type === "ping").length > 10);
  assert.deepEqual([it.is, states(page), browser.wires.length], ["open", ["asks_user"], 1]);
  page.decide(confirms(page)[0], true);
  await core.clock.pass(5);
  assert.deepEqual(it, { is: "ok", times: 1 });
  core.check();
});

test("each question says what this browser can answer", async () => {
  const { core, page } = await connected();
  const browser = core.browser();
  browser.device = "dev_2";
  const other = new Core(browser);
  other.start();
  core.asksFirst("file.trash", "3 files.");
  await core.clock.pass(20);
  const theirs = follow(other.run("worktree.remove", { path: "/b" })); // that one takes a yes at the machine itself
  await core.clock.pass(5);
  const mine = follow(page.run("worktree.remove", { path: "/a" }));
  await core.clock.pass(5);
  const trash = follow(other.run("file.trash", { paths: ["/c"] }));
  await core.clock.pass(5);
  const all = confirms(page);
  assert.deepEqual(all.map((it) => it.may), ["nothing_here", "only_no", "yes_or_no"]);
  assert.deepEqual(confirms(other).map((it) => it.may), ["only_no", "nothing_here", "yes_or_no"]);
  assert.equal(await atOnce(page.decide(all[0], true)), "not_allowed");
  assert.equal(await atOnce(page.decide(all[0], false)), "not_allowed", "that one is answered at the machine");
  assert.equal(await atOnce(page.decide(all[1], true)), "not_allowed", "of that one there is only a no");
  const said = [page.decide(all[1], false), page.decide(all[2], false)].map(follow);
  core.userAnswers(all[0].row.ask, true);
  await core.clock.pass(20);
  assert.deepEqual([said.map((it) => it.is), mine.is, trash.is, theirs.is, confirms(page)], [["ok", "ok"], "declined", "declined", "ok", []]);
  core.check();
});

test("the questions are shown oldest first, and as the same objects while nothing of them is another", async () => {
  const { core, page } = await connected({ views: rows(row("ask_1010", 5, "a"), row("ask_999", 5), row("ask_1001", 7)) });
  const all = confirms(page);
  assert.deepEqual(all.map((it) => it.row.ask), ["ask_999", "ask_1010", "ask_1001"]);
  core.show(docs());
  await core.clock.pass(5);
  assert.equal(confirms(page).length, 3);
  confirms(page).forEach((it, n) => assert.equal(it, all[n]));
});

test("a yes is only for what was read: not for a changed row, nor on another link", async () => {
  const { core, browser, page } = await connected({ views: rows(row("ask_1000", 1, "a")) });
  const [read] = confirms(page);
  core.show(rows(row("ask_1000", 1, "b")));
  await core.clock.pass(5);
  assert.equal(await atOnce(page.decide(read, true)), "changed");
  const [now] = confirms(page);
  browser.cut();
  await core.clock.pass(5);
  assert.equal(await atOnce(page.decide(now, true)), "offline");
  await core.clock.pass(BACK);
  assert.equal(await atOnce(page.decide(now, true)), "link_lost", "the row is the same, but it wasn't read on this link");
  const [again] = confirms(page);
  const yes = follow(page.decide(again, true));
  browser.cut();
  await core.clock.pass(BACK);
  assert.deepEqual([yes.is, count(core.heard.flatMap((it) => (it.type === "command" ? [it.command] : [])), "confirm.accept")], ["link_lost", 0], "and it isn't sent again later");
  core.check();
});

test("a row that was decided takes no second decision while the first is open", async () => {
  const { core, browser, page } = await connected();
  core.asksFirst("file.trash", "3 files.");
  core.on("file.trash", () => TRASHED);
  const decisions = () => core.heard.filter((it) => it.type === "command" && it.command.type.startsWith("confirm.")).length;
  for (const [yes, second] of [[true, true], [true, false], [false, true]]) {
    const before = decisions(), it = follow(page.run("file.trash", { paths: ["/a"] }));
    await core.clock.pass(5);
    const [ask] = confirms(page);
    const first = follow(page.decide(ask, yes));
    assert.equal(await atOnce(page.decide(ask, second)), "changed");
    await core.clock.pass(5);
    assert.deepEqual([first, it, decisions()], [{ is: "ok", times: 1 }, { is: yes ? "ok" : "declined", times: 1 }, before + 1]);
  }
  const it = follow(page.run("file.trash", { paths: ["/a"] }));
  await core.clock.pass(5);
  const lost = follow(page.decide(confirms(page)[0], true));
  browser.cut(); // before it arrives
  await core.clock.pass(BACK);
  assert.deepEqual([lost.is, it.is], ["link_lost", "open"]);
  const next = follow(page.decide(confirms(page)[0], true));
  await core.clock.pass(5);
  assert.deepEqual([next.is, it.is], ["ok", "ok"], "the first one is over, so the row can be decided");
  core.check();
});

test("a yes or a no can't be sent but for a row, and a question that isn't a yes or a no has none", async () => {
  const question: AskRow = { ask: "ask_2000", by: { kind: "agent", agent: "agt_1", role: "tab_agent" }, at: 1, asked: { kind: "question", question: "Which one?", options: [], several: false, free_text: true } };
  const { core, page } = await connected({ views: rows(row("ask_1000", 2, "a"), question) });
  const all = asks(page.shown.getState());
  assert.deepEqual(all.map((it) => it.kind), ["other", "confirm"], "it is shown all the same");
  // @ts-expect-error: only a row that waits for a yes or a no
  const wrong = () => page.decide(all[0], true);
  // @ts-expect-error: only by `decide`
  const yes = page.run("confirm.accept", { ask: "ask_1000", token: "a" });
  // @ts-expect-error: the same
  const no = page.run("confirm.cancel", { ask: "ask_1000" });
  assert.deepEqual([typeof wrong, await atOnce(yes), await atOnce(no)], ["function", "not_allowed", "not_allowed"]);
  await core.clock.pass(5);
  assert.equal(count(core.heard, "command"), 0);
  core.check();
});

test("while no link is live nothing can be answered, and what was read then can't be later", async () => {
  const { core, browser, page } = await connected({ views: rows(row("ask_1000", 1, "a")) });
  browser.cut();
  await core.clock.pass(1001); // the next link is dialled, and has no views yet
  const [read] = confirms(page);
  assert.deepEqual([read.may, await atOnce(page.decide(read, true))], ["not_now", "offline"]);
  await core.clock.pass(20);
  assert.equal(page.shown.getState().views.confirmations!.ask_1000, read.row, "the row is the same");
  assert.equal(await atOnce(page.decide(read, true)), "link_lost");
  assert.equal(confirms(page)[0].may, "yes_or_no");
  assert.equal(count(core.heard, "command"), 0);
});

test("a question is shown with its row, and a command that goes on after it is just pending", async () => {
  const { core, browser, page } = await connected({ views: many("so much that a change of it comes in pieces"), largeView: 200 });
  await core.clock.pass(20);
  core.asksFirst("agent.start", "It costs something.");
  core.on("agent.start", () => LATER);
  browser.holds("pieces");
  const it = follow(page.run("agent.start", AGENT));
  await core.clock.pass(5);
  assert.deepEqual([states(page), confirms(page)], [["pending"], []], "its row isn't here yet");
  browser.holds("nothing");
  await core.clock.pass(20);
  assert.deepEqual([states(page), confirms(page).length], [["asks_user"], 1]);
  const before = page.shown.getState().open;
  core.show(docs());
  await core.clock.pass(5);
  assert.equal(page.shown.getState().open, before, "nothing of the commands moved");
  core.userAnswers(confirms(page)[0].row.ask, true);
  await core.clock.pass(5);
  assert.deepEqual([it.is, states(page)], ["open", ["pending"]]);
  core.finish(core.running("agent.start"), STARTED);
  await core.clock.pass(5);
  assert.equal(it.is, "ok");
  core.check();
});

test("somebody else can answer first, also while the page is away", async () => {
  const { core, browser, page } = await connected();
  core.asksFirst("file.trash", "3 files.");
  core.on("file.trash", () => TRASHED);
  const it = follow(page.run("file.trash", { paths: ["/a"] }));
  await core.clock.pass(5);
  const [ask] = confirms(page);
  const late = follow(page.decide(ask, true));
  core.userAnswers(ask.row.ask, false);
  await core.clock.pass(5);
  assert.deepEqual([it, late.is], [{ is: "declined", times: 1 }, "already_answered"]);

  const next = follow(page.run("file.trash", { paths: ["/a"] }));
  await core.clock.pass(5);
  const [other] = confirms(page);
  browser.cut();
  core.userAnswers(other.row.ask, true);
  await core.clock.pass(BACK);
  assert.deepEqual([next, confirms(page)], [{ is: "ok", times: 1 }, []]);
  core.check();
});

test("the judge of these tests finds two pages that use one run at the same time", async () => {
  const { core } = await connected();
  const copy = core.browser();
  copy.random = () => core.hellos[0].run!.id;
  new Core(copy).start();
  await core.clock.pass(20);
  assert.match(core.judge.wrong[0] ?? "", /^1: two pages/);
});

// ---- whatever happens

type Step = number | { late: number } | "run" | "slow" | "asks" | "once" | "large" | "cut" | "silent" | "stall" | "wake" | "no welcome" | "restart" | "newStore" | "forget" | "finish" | "yes" | "no" | "show" | "much" | "hold" | "read nothing" | "let go" | "gap";
/** The commands of the test, each with its own number in a field that the command has. */
const tagged = {
  "tab.close": (n: number) => ({ tab: `tab_${n}` }) as const,
  "agent.start": (n: number) => ({ ...AGENT, title: `${n}` }),
  "doc.open": (n: number): DocOpen => ({ target: { kind: "path", path: `${n}` } }),
  "file.trash": (n: number) => ({ paths: [`${n}`] }),
};
function tagOf(command: Command): number | null {
  if (command.type === "tab.close") return Number(command.tab.slice(4));
  if (command.type === "agent.start") return Number(command.title);
  if (command.type === "doc.open") return Number((command.target as { path: string }).path);
  return command.type === "file.trash" ? Number(command.paths[0]) : null;
}

test("every command ends exactly once or is shown as unknown, and none is done twice, in any order of things", async () => {
  const seen = new Map<string, number>();
  const saw = (what: string) => void seen.set(what, (seen.get(what) ?? 0) + 1);
  const step: fc.Arbitrary<Step> = fc.oneof(
    { weight: 6, arbitrary: fc.constant("run" as const) }, { weight: 2, arbitrary: fc.constantFrom("slow", "asks", "once", "large") },
    { weight: 6, arbitrary: fc.integer({ min: 1, max: 6 }) }, { weight: 2, arbitrary: fc.constant(1200) },
    { weight: 3, arbitrary: fc.constantFrom("cut", "silent", "stall", "wake", "no welcome") }, { weight: 1, arbitrary: fc.constantFrom("restart", "newStore", "forget") },
    { weight: 1, arbitrary: fc.record({ late: fc.integer({ min: 2498, max: 2506 }) }) },
    { weight: 3, arbitrary: fc.constantFrom("finish", "yes", "no", "show", "much", "hold", "read nothing", "let go", "gap") },
  );
  await fc.assert(fc.asyncProperty(fc.array(step, { minLength: 5, maxLength: 60, size: "max" }), async (steps) => {
    const { core, browser, page } = await connected({ views: docs(), largeView: 20_000 });
    core.on("agent.start", ({ title }) => (Number(title) % 2 ? LATER : NOT_YET));
    core.on("doc.open", () => ({ ...OPENED, text: large("x".repeat(70_000)) }));
    core.on("file.trash", () => TRASHED);
    core.asksFirst("file.trash", "3 files.");
    const all: { it: ReturnType<typeof follow>; tag: number }[] = [];
    let n = 0;
    const run = (type: keyof typeof tagged, more = {}) => {
      const tag = ++n, before = page.shown.getState().open.size;
      const it = follow(page.run(type, tagged[type](tag) as never, more));
      if (page.shown.getState().open.size > before) all.push({ it, tag });
    };
    const wake = () => (browser.look(false), browser.look(true));
    const finishAll = () => core.runningAll("agent.start").forEach((id) => core.finish(id, STARTED));
    for (const what of steps) {
      if (typeof what === "number") await core.clock.pass(what);
      else if (typeof what === "object") {
        // a command is under way when the page gives its link up, and arrives around the hello of the next one
        browser.stall(what.late);
        run("tab.close");
        wake();
        await core.clock.pass(2520);
      } else if (what === "run") run("tab.close");
      else if (what === "once") run("tab.close", { link: page.shown.getState().link.no });
      else if (what === "slow") run("agent.start");
      else if (what === "asks") run("file.trash");
      else if (what === "large") run("doc.open");
      else if (what === "cut" || what === "silent") browser.cut({ silently: what === "silent" });
      else if (what === "stall") browser.stall(500);
      else if (what === "wake") wake();
      else if (what === "restart") core.restart();
      else if (what === "newStore") core.restart({ store: false });
      else if (what === "forget") await core.forgetPages();
      else if (what === "finish") finishAll();
      else if (what === "yes" || what === "no") core.userAnswersAll(what === "yes");
      else if (what === "hold" || what === "let go") browser.holds(what === "hold" ? "pieces" : "nothing");
      else if (what === "read nothing") browser.holds("everything");
      else if (what === "no welcome") browser.loses("welcome");
      else {
        if (what === "gap") browser.loses("view.delta");
        core.show(what === "much" ? many(`${n}`, 20) : docs(`${n}`));
      }
    }
    // then all is well again
    browser.holds("nothing");
    browser.losesNothing();
    for (let round = 0; round < 3; round++) {
      await core.clock.pass(20_000); // (so that what is under way is there, and what a new core hasn't begun is sent again)
      finishAll();
      core.userAnswersAll(true);
      core.show(docs(`round ${round}`));
      await core.clock.pass(25_000);
    }
    assert.equal(page.shown.getState().link.is, "live");
    assert.equal(page.shown.getState().open.size, 0, "nothing stays open");
    const done = new Map<number | null, number>();
    for (const { command } of core.did) done.set(tagOf(command), (done.get(tagOf(command)) ?? 0) + 1);
    const forgot = steps.some((it) => it === "restart" || it === "newStore" || it === "forget");
    for (const { it, tag } of all) {
      const times = done.get(tag) ?? 0;
      assert.equal(it.times, 1, `${tag} ended ${it.times} times`);
      assert.ok(times <= 1, `${tag} was done ${times} times`);
      if (it.is === "ok" || it.is === "done") assert.equal(times, 1, `${tag} is said to be done`);
      else if (it.is !== "unknown") assert.equal(times, 0, `${tag} ended as ${it.is}`);
      assert.ok(forgot || it.is !== "unknown", `${tag} is unknown, though the core knows it`);
      saw(`${it.is} ${times}`);
    }
    core.check();
    page.dispose();
  }), { numRuns: 200, seed: 11 });
  for (const what of ["ok 1", "unknown 1", "unknown 0", "link_lost 0", "declined 0"]) assert.ok(seen.get(what), `never saw: ${what} (${JSON.stringify([...seen])})`);
});
