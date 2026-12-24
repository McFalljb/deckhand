// What becomes of the commands a page sends (src/net/requests.ts), whatever happens to the link: each ends exactly once,
// none is done twice, and what nobody can tell is said to be unknown. The scripted core's own list is the judge.

import assert from "node:assert/strict";
import { test } from "node:test";
import fc from "fast-check";
import { asks, type Confirm } from "../src/net/asks.ts";
import type { Core } from "../src/net/core.ts";
import type { AskRow, CoreMessage, Views } from "../src/net/protocol.ts";
import type { Ended } from "../src/net/requests.ts";
import { connected, large, LATER, refuse } from "./core.ts";

const BACK = 1030; // the next dial is after 1 s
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
  assert.equal(await atOnce(page.run("tab.keep", { tab: "tab_1" } as never)), "not_allowed");
  assert.equal(await atOnce(page.run("file.trash", { paths: ["x".repeat(17 << 20)] } as never)), "too_large");
  await core.clock.pass(5);
  assert.equal(core.heard.length, heard);
  core.check();
});

test("an answer waits for the view it speaks of", async () => {
  const { core, page } = await connected({ views: { docs: {} } });
  core.on("tab.close", () => (core.show({ docs: { doc_1: { doc: "doc_1" } } } as unknown as Views), {}));
  core.roomForViews(false);
  const it = close(page);
  await core.clock.pass(20);
  assert.equal(it.is, "open");
  core.roomForViews(true);
  await core.clock.pass(5);
  assert.equal(it.is, "ok");
  assert.ok(page.shown.getState().views.docs!.doc_1);
  core.check();
});

test("an answer that waits when its link goes is given out with the next link's view", async () => {
  const { core, browser, page } = await connected({ views: { docs: {} } });
  core.roomForViews(false);
  const it = close(page);
  await core.clock.pass(20);
  browser.cut();
  await core.clock.pass(1001);
  assert.equal(it.is, "open");
  await core.clock.pass(20);
  assert.equal(it.is, "ok", "a view of the next link is later than any before");
});

test("an answer that waits for its view is given out when the pairing ends, and when the core has forgotten the page", async () => {
  for (const what of ["the pairing ends", "the core forgets"]) {
    const { core, browser, page } = await connected({ views: { docs: {} } });
    for (let n = 0; n < 9; n++) core.show({ docs: { doc_1: { doc: "doc_1", title: `${n}` } } } as unknown as Views);
    await core.clock.pass(20);
    core.roomForViews(false);
    const it = close(page);
    await core.clock.pass(20);
    assert.equal(it.is, "open");
    if (what === "the pairing ends") page.unpaired();
    else (browser.cut(), core.forgetPages());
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
  const it = follow(page.run("agent.start", {} as never));
  await core.clock.pass(5);
  assert.deepEqual(states(page), ["pending"]);
  const id = core.running("agent.start");
  browser.cut();
  await core.clock.pass(5);
  core.finish(id, { agent: "agent_1" } as never);
  await core.clock.pass(BACK);
  assert.deepEqual(it, { is: "ok", times: 1 });

  const next = follow(page.run("agent.start", {} as never));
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
  const running = follow(page.run("agent.start", {} as never));
  await core.clock.pass(5);
  const done = close(page, 1);
  await core.clock.pass(1);
  const never = close(page, 2);
  core.restart();
  await core.clock.pass(BACK);
  assert.deepEqual([done.is, running.is, never.is], ["ok", "unknown", "ok"]);
  assert.deepEqual(core.did.map((it) => it.command.type), ["agent.start", "tab.close", "tab.close"]);
  assert.equal(browser.reloads, 0);
  core.check();
});

test("one whose reply is too large to be kept is said to be done, without it", async () => {
  const { core, page } = await connected();
  core.on("doc.open", () => ({ text: large("x") }) as never);
  const it = follow(page.run("doc.open", {} as never));
  await core.clock.pass(1);
  core.restart();
  await core.clock.pass(BACK);
  assert.deepEqual([it, core.did.length], [{ is: "done", times: 1 }, 1]);
  core.check();
});

test("when the core knows nothing any more, nothing is sent again", async () => {
  for (const forget of ["store", "pages"]) {
    const { core, browser, page } = await connected();
    const it = close(page);
    await core.clock.pass(1);
    if (forget === "store") core.restart({ store: false });
    else (browser.cut(), core.forgetPages());
    await core.clock.pass(BACK);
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
  const it = follow(page.run("terminal.send_text", {} as never, { link: no }));
  browser.cut();
  await core.clock.pass(BACK);
  assert.deepEqual([it, core.did.length], [{ is: "link_lost", times: 1 }, 0]);
  assert.equal(await atOnce(page.run("terminal.send_text", {} as never, { link: no })), "link_lost");
  core.check();
});

test("another pairing gets nothing of the last one's: what is open ends as unknown", async () => {
  const { core, browser, page } = await connected();
  const it = close(page);
  browser.cut();
  browser.stored = "2".repeat(64);
  core.keys.add(browser.stored);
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
  const later = { type: "result", id: "req_0_0_9", serial: 3, needs: { epoch: "7", rev: 1 }, result: { state: "pending" } };
  core.say(later as unknown as CoreMessage);
  await core.clock.pass(5);
  assert.equal(count(core.heard, "received"), told);
  assert.equal(browser.wires.length, 1);
  await core.clock.pass(BACK);
  assert.equal(browser.wires.length, 2);
  const next = close(page, 2);
  await core.clock.pass(5);
  assert.deepEqual([first.is, next.is], ["ok", "ok"]);
  core.check();
});

test("a page doesn't wait for ever on a link that looks healthy: a pong proves that all before its ping was answered", async () => {
  for (const isBusy of [false, true]) {
    const { core, browser, page } = await connected({ views: { docs: {} } });
    browser.stall(2502);
    const first = close(page); // it arrives after the page gave up its link and dialled again, and claims this run of the page
    browser.look(false);
    browser.look(true);
    await core.clock.pass(2600);
    assert.deepEqual([browser.wires.length, page.shown.getState().link.is], [2, "live"]);
    const second = close(page, 2);
    for (let s = 0; s < 60; s++) {
      if (isBusy) core.show({ docs: { doc_1: { doc: "doc_1", title: `${s}` } } } as unknown as Views); // so the link is never quiet
      await core.clock.pass(1000);
    }
    assert.deepEqual([first, second, core.did.length], [{ is: "ok", times: 1 }, { is: "ok", times: 1 }, 2], isBusy ? "with much to see" : "with nothing to see");
    core.check();
  }
});

// ---- approvals

const row = (ask: string, at: number, token?: string, may_cancel = token !== undefined): AskRow => ({ ask, by: { kind: "user_in_browser", device: "dev_1" }, at, asked: { kind: "confirm", command: "file.trash", summary: "Sure?", may_cancel, ...(token && { token }) } }) as AskRow;

test("a command that asks first waits for the user, and ends once with what became of it", async () => {
  const { core, page } = await connected({ views: { confirmations: {} } });
  core.asksFirst("file.trash", "Move it to the trash?");
  for (const yes of [true, false]) {
    const it = follow(page.run("file.trash", { paths: [] }));
    await core.clock.pass(5);
    const [ask] = confirms(page), [open] = page.shown.getState().open.values();
    assert.deepEqual([open.state, open.ask, ask.may, it.is], ["asks_user", ask.row.ask, "yes_or_no", "open"]);
    const said = follow(page.decide(ask, yes));
    await core.clock.pass(5);
    assert.deepEqual([said.is, it, confirms(page)], ["ok", { is: yes ? "ok" : "declined", times: 1 }, []]);
  }
  assert.equal(count(core.did.map((it) => it.command), "file.trash"), 1);
  core.check();
});

test("the questions are shown oldest first, as the same objects, and each says what this browser can answer", async () => {
  const confirmations = { ask_10: row("ask_10", 5, "a"), ask_9: row("ask_9", 5), ask_1: row("ask_1", 7, undefined, true) } as Views["confirmations"];
  const { core, page } = await connected({ views: { confirmations } });
  const all = confirms(page);
  assert.deepEqual(all.map((it) => it.row.ask), ["ask_9", "ask_10", "ask_1"]);
  core.show({ docs: {} } as Views);
  await core.clock.pass(5);
  confirms(page).forEach((it, n) => assert.equal(it, all[n]));
  assert.deepEqual(all.map((it) => it.may), ["nothing_here", "yes_or_no", "only_no"]);
  assert.equal(await atOnce(page.decide(all[0], true)), "not_allowed");
  assert.equal(await atOnce(page.decide(all[0], false)), "not_allowed", "that one is answered at the machine");
  assert.equal(await atOnce(page.decide(all[2], true)), "not_allowed", "of that one there is only a no");
  const no = follow(page.decide(all[2], false));
  await core.clock.pass(5);
  assert.equal(no.is, "ok");
  core.check();
});

test("a yes is only for what was read: not for a changed row, nor on another link", async () => {
  const { core, browser, page } = await connected({ views: { confirmations: { ask_1: row("ask_1", 1, "a") } as Views["confirmations"] } });
  const [read] = confirms(page);
  core.show({ confirmations: { ask_1: row("ask_1", 1, "b") } } as Views);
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
  assert.deepEqual([yes.is, core.did.length], ["link_lost", 0], "and it isn't sent again later");
  core.check();
});

test("a yes or a no can't be sent but for a row, and a question that isn't a yes or a no has none", async () => {
  const question = { ask: "ask_2", by: { kind: "agent", agent: "agt_1", role: "worker" }, at: 1, asked: { kind: "question", question: "Which one?", options: [], several: false, free_text: true } };
  const { core, page } = await connected({ views: { confirmations: { ask_1: row("ask_1", 2, "a"), ask_2: question } as unknown as Views["confirmations"] } });
  const all = asks(page.shown.getState());
  assert.deepEqual(all.map((it) => it.kind), ["other", "confirm"], "it is shown all the same");
  // @ts-expect-error: only a row that waits for a yes or a no
  const wrong = () => page.decide(all[0], true);
  // @ts-expect-error: only by `decide`
  const past = page.run("confirm.accept", { ask: "ask_1", token: "a" });
  assert.deepEqual([typeof wrong, await atOnce(past), core.did.length], ["function", "not_allowed", 0]);
  core.check();
});

test("while no link is live nothing can be answered, and what was read then can't be later", async () => {
  const { core, browser, page } = await connected({ views: { confirmations: { ask_1: row("ask_1", 1, "a") } as Views["confirmations"] } });
  browser.cut();
  await core.clock.pass(1001); // the next link is dialled, and has no views yet
  const [read] = confirms(page);
  assert.deepEqual([read.may, await atOnce(page.decide(read, true))], ["not_now", "offline"]);
  await core.clock.pass(20);
  assert.equal(page.shown.getState().views.confirmations!.ask_1, read.row, "the row is the same");
  assert.equal(await atOnce(page.decide(read, true)), "link_lost");
  assert.equal(confirms(page)[0].may, "yes_or_no");
  assert.equal(core.did.length, 0);
});

test("a question is shown with its row, and a command that goes on after it is just pending", async () => {
  const { core, page } = await connected({ views: { confirmations: {} } });
  core.asksFirst("agent.start", "Start it?");
  core.on("agent.start", () => LATER);
  core.roomForViews(false);
  const it = follow(page.run("agent.start", {} as never));
  await core.clock.pass(5);
  assert.deepEqual([states(page), confirms(page)], [["pending"], []], "its row isn't here yet");
  core.roomForViews(true);
  await core.clock.pass(5);
  assert.deepEqual([states(page), confirms(page).length], [["asks_user"], 1]);
  const before = page.shown.getState().open;
  core.show({ docs: {} } as Views);
  await core.clock.pass(5);
  assert.equal(page.shown.getState().open, before, "nothing of the commands moved");
  core.userAnswers(confirms(page)[0].row.ask, true);
  await core.clock.pass(5);
  assert.deepEqual([it.is, states(page)], ["open", ["pending"]]);
  core.finish(core.running("agent.start"), {} as never);
  await core.clock.pass(5);
  assert.equal(it.is, "ok");
  core.check();
});

test("somebody else can answer first, also while the page is away", async () => {
  const { core, browser, page } = await connected({ views: { confirmations: {} } });
  core.asksFirst("file.trash", "Move it to the trash?");
  const it = follow(page.run("file.trash", { paths: [] }));
  await core.clock.pass(5);
  const [ask] = confirms(page);
  const late = follow(page.decide(ask, true));
  core.userAnswers(ask.row.ask, false);
  await core.clock.pass(5);
  assert.deepEqual([it, late.is], [{ is: "declined", times: 1 }, "already_answered"]);

  const next = follow(page.run("file.trash", { paths: [] }));
  await core.clock.pass(5);
  const [other] = confirms(page);
  browser.cut();
  core.userAnswers(other.row.ask, true);
  await core.clock.pass(BACK);
  assert.deepEqual([next, confirms(page)], [{ is: "ok", times: 1 }, []]);
  core.check();
});

// ---- whatever happens

test("every command ends exactly once or is shown as unknown, and none is done twice, in any order of things", async () => {
  const seen = new Map<string, number>();
  const saw = (what: string) => void seen.set(what, (seen.get(what) ?? 0) + 1);
  const step = fc.oneof(
    { weight: 6, arbitrary: fc.constant("run" as const) }, { weight: 2, arbitrary: fc.constantFrom("slow" as const, "asks" as const, "once" as const, "large" as const) },
    { weight: 6, arbitrary: fc.integer({ min: 1, max: 6 }) }, { weight: 2, arbitrary: fc.constant(1200) },
    { weight: 3, arbitrary: fc.constantFrom("cut" as const, "silent" as const, "stall" as const) }, { weight: 1, arbitrary: fc.constantFrom("restart" as const, "newStore" as const, "forget" as const) },
    { weight: 3, arbitrary: fc.constantFrom("finish" as const, "yes" as const, "no" as const, "show" as const, "large view" as const, "noRoom" as const, "room" as const, "gap" as const) },
  );
  await fc.assert(fc.asyncProperty(fc.array(step, { minLength: 5, maxLength: 60, size: "max" }), async (steps) => {
    const { core, browser, page } = await connected({ views: { confirmations: {}, docs: {} } });
    core.on("agent.start", () => LATER);
    core.on("doc.open", () => ({ text: large("x".repeat(70_000)) }) as never);
    core.asksFirst("file.trash", "Sure?");
    const all: { it: ReturnType<typeof follow>; tag: string }[] = [];
    let n = 0;
    const run = (type: "tab.close" | "agent.start" | "file.trash" | "doc.open", more = {}) => {
      const tag = `tag${++n}`, before = page.shown.getState().open.size;
      const it = follow(page.run(type, { tag } as never, more));
      if (page.shown.getState().open.size > before) all.push({ it, tag });
    };
    const finishAll = () => {
      for (;;) try {
        core.finish(core.running("agent.start"), {} as never);
      } catch {
        return;
      }
    };
    const answerAll = (yes: boolean) => {
      for (const ask of Object.keys(core.views.confirmations ?? {})) core.userAnswers(ask as never, yes);
    };
    for (const what of steps) {
      if (typeof what === "number") await core.clock.pass(what);
      else if (what === "run") run("tab.close");
      else if (what === "once") run("tab.close", { link: page.shown.getState().link.no });
      else if (what === "slow") run("agent.start");
      else if (what === "asks") run("file.trash");
      else if (what === "large") run("doc.open");
      else if (what === "cut" || what === "silent") browser.cut({ silently: what === "silent" });
      else if (what === "stall") browser.stall(500);
      else if (what === "restart") core.restart();
      else if (what === "newStore") core.restart({ store: false });
      else if (what === "forget") (browser.cut(), core.forgetPages());
      else if (what === "finish") finishAll();
      else if (what === "yes" || what === "no") answerAll(what === "yes");
      else if (what === "noRoom" || what === "room") core.roomForViews(what === "room");
      else if (what === "gap") core.say({ type: "view.delta", after: 9999, at: { epoch: "7", rev: 10_000 }, moved: {} } as CoreMessage);
      else core.show({ docs: { doc_1: { doc: "doc_1", title: `${n}${"y".repeat(what === "show" ? 0 : 70_000)}` } } } as unknown as Views, what === "show" ? "delta" : "large");
    }
    // then all is well again
    for (let round = 0; round < 3; round++) {
      core.roomForViews(true);
      finishAll();
      answerAll(true);
      await core.clock.pass(45_000);
    }
    assert.equal(page.shown.getState().link.is, "live");
    assert.equal(page.shown.getState().open.size, 0, "nothing stays open");
    const done = new Map<string, number>();
    for (const { command } of core.did) {
      const { tag } = command as unknown as { tag: string };
      if (tag) done.set(tag, (done.get(tag) ?? 0) + 1);
    }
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
  }), { numRuns: 400, seed: 11 });
  for (const what of ["ok 1", "unknown 1", "unknown 0", "link_lost 0", "declined 0"]) assert.ok(seen.get(what), `never saw: ${what} (${JSON.stringify([...seen])})`);
});
