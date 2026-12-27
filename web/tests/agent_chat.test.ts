// The screen, including the phone sheet, on the real view stream. Never infer a terminal from an empty chat.

import assert from "node:assert/strict";
import { test } from "node:test";
import fc from "fast-check";
import type { ChatItem, ChatSaid, Views } from "../src/net/protocol.ts";
import { LATER, refuse } from "./core.ts";
import { agentIn, at, desk, onScreen, SAY_MORE, tab, type Hand } from "./desk.ts";
import { FakeEvent } from "./fakedom.ts";
import { seeded } from "./seeds.ts";

const item = (said: ChatSaid): ChatItem => ({ at: 1, said });
const reply = (text: string) => item({ kind: "agent", text });
const chat = (items: Record<string, ChatItem>): Views => ({ chat: { agt_1: items, agt_4: { 2: reply("somebody else's") } } });
const log = (hand: Hand) => hand.root.find((it) => it.getAttribute("role") === "log")!;
const entries = (hand: Hand) => log(hand).findAll((it) => it.localName === "article").map((it) => it.textContent);

test("a cut at every step of a streamed answer leaves one ordered chat and its draft", async () => {
  const tool = (running: boolean) => item({ kind: "tool", name: "read", title: "Opening", running, output: running ? "part" : "all" });
  const question = { 2: item({ kind: "user", text: "Read it" }) }, read = { ...question, 10: tool(false) };
  const steps = [{}, question, { ...question, 10: tool(true) }, read, { ...read, 11: reply("almost") }, { ...read, 11: reply("<img>finished") }];
  await onScreen({ isPhone: true, views: chat({}) }, async ({ hand, core, browser, page }) => {
    await hand.press(/^Session 1/);
    assert.doesNotMatch(hand.text, /terminal of/);
    await hand.types("Reply", "keep this");
    for (const cut of steps.keys()) {
      for (const [i, step] of steps.entries()) {
        if (i === cut) browser.cut();
        core.show(chat(step));
        await hand.pass(i === cut ? 1200 : 20);
        assert.equal(hand.field("Reply").value, "keep this");
        assert.doesNotMatch(hand.text, /Nobody waits/);
      }
      assert.equal(page.shown.getState().link.is, "live");
      assert.deepEqual(entries(hand).map((it) => it.match(/Read it|all|<img>finished/)?.[0]), ["Read it", "all", "<img>finished"]);
      assert.equal(log(hand).find((it) => it.localName === "img"), null);
    }
    assert.equal(browser.wires.length, 1 + steps.length);
  });
});

test("serials beyond safe integers survive random reordering, deletions and reconnects", async () => {
  await onScreen({ isPhone: true, views: chat({}) }, async ({ hand, core, browser }) => {
    await hand.press(/^Session 1/);
    log(hand).clientHeight = 1200; // Five articles fit even at the test DOM’s 200px per element.
    for (const seed of seeded(12)) await fc.assert(fc.asyncProperty(fc.shuffledSubarray([2n, 10n, 9007199254740993n, 9007199254740992n, 10000000000000000n], { minLength: 1 }), fc.boolean(), async (serials, cut) => {
      core.show(chat(Object.fromEntries(serials.map((n) => [n.toString(), reply(`[${n}]`)]))));
      if (cut) browser.cut();
      await hand.pass(cut ? 1200 : 20);
      assert.deepEqual(entries(hand).map((it) => BigInt(/\[(\d+)\]/.exec(it)![1])), [...serials].sort((a, b) => Number(a - b)));
    }), seed);
  });
});

test("only the visible part of a long chat is drawn and following output stops when reading back", async () => {
  const many = (n: number) => chat(Object.fromEntries(Array.from({ length: n }, (_, i) => [i + 1, reply(`line ${i + 1}.`)])));
  await onScreen({ views: many(500) }, async ({ hand, core }) => {
    await hand.press(/^Session 1/);
    const box = log(hand);
    assert.ok(entries(hand).length < 50);
    assert.match(box.textContent, /line 500\./);
    const scroll = async (top: number) => { box.scrollTop = top; box.dispatchEvent(new FakeEvent("scroll")); await hand.pass(); };
    box.scrollHeight = 50000;
    await scroll(0);
    core.show(many(501));
    await hand.pass();
    assert.match(box.textContent, /line 1\./);
    assert.doesNotMatch(box.textContent, /line 501\./);
    assert.equal(box.scrollTop, 0);
    await scroll(box.scrollHeight - box.clientHeight);
    box.scrollHeight += 100;
    core.show(many(502));
    await hand.pass();
    assert.match(box.textContent, /line 502\./);
    assert.ok(box.scrollTop >= box.scrollHeight - box.clientHeight);
  });
});

test("a reply stays with its agent across sheets and refusals, and a late yes clears only what was sent", async () => {
  await onScreen({ isPhone: true, views: chat({}) }, async ({ hand, core }) => {
    await hand.press(/^Session 1/);
    await hand.press(/^Tabs,/);
    const field = hand.dialog("Tabs")!.find((it) => it.getAttribute("aria-label") === "Reply")!;
    field.typeIn("first");
    await hand.press("Close");
    core.on("agent.send", () => refuse("busy", "Wait for me."));
    await hand.sends("Reply");
    assert.match(hand.text, /Wait for me/);
    assert.equal(hand.field("Reply").value, "first");
    core.on("agent.send", () => LATER);
    await hand.sends("Reply");
    assert.deepEqual(hand.last(), { type: "agent.send", to: "agt_1", text: "first", wake: true });
    assert.equal(hand.field("Reply").readOnly, false);
    await hand.types("Reply", "second");
    core.show(at("ses_4", "tab_40"));
    await hand.pass();
    assert.equal(hand.field("Reply").value, "");
    await hand.types("Reply", "another");
    core.finish(core.running("agent.send"), { mail: "mail_1", state: "delivered" });
    await hand.pass();
    assert.equal(hand.field("Reply").value, "another");
    core.show(at("ses_1", "tab_10"));
    await hand.pass();
    assert.equal(hand.field("Reply").value, "second");
  });
});

test("Tabs and the inspector show activity, child agents, tasks, todos, questions and Read", async () => {
  const agent = { ...desk().agents!.agt_1!, last_message: "short", activity: { state: "waiting_on_background", what: ["task_1"] }, tasks: [{ task: "task_1", title: "Compile", kind: "command", started: 1 }], context: { used: 21, window: 90, estimated: false, at: 1 } } satisfies NonNullable<Views["agents"]>["agt_1"];
  const views: Views = { agents: { agt_1: agent, agt_2: { ...desk().agents!.agt_2!, parent: "agt_1", title: "Helper" } }, tabs: { tab_10: tab("tab_10", "ses_1", agentIn(1, { todos: [{ state: "working", text: "Check docs" }], action_items: [SAY_MORE], banner: { kind: "silent", text: "No report", revision: "1" } })) } };
  for (const isPhone of [true, false]) await onScreen({ isPhone, views }, async ({ hand, core }) => {
    core.on("agent.status", () => ({ agent, tail: [{ turn: 1, speaker: "agent", text: "**complete**\n\nresponse" }, { turn: 2, speaker: "tool", text: "irrelevant" }] }));
    await hand.press(/^Session 1/);
    if (isPhone) await hand.press(/^Tabs,/);
    const text = (isPhone ? hand.dialog("Tabs") : hand.root.find((it) => it.getAttribute("aria-label") === "Inspector"))!.textContent;
    for (const word of ["Waiting on background", "Helper", "Compile", "Check docs", "Say more", "No report", "21 / 90"]) assert.ok(text.includes(word), text);
    await hand.press("Dismiss banner");
    await hand.press("Stop agent");
    await hand.press("Read");
    assert.deepEqual(hand.sent().map((it) => [it.type, "agent" in it && it.agent]), ["agent.dismiss_banner", "agent.stop", "agent.status"].map((it) => [it, "agt_1"]));
    assert.match(hand.dialog("Read")!.textContent, /complete.*response/s);
    assert.doesNotMatch(hand.dialog("Read")!.textContent, /short|irrelevant|\*\*/);
  });
});
