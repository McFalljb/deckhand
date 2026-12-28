// What the user sees and does on the new page's screens (src/page/screens): what needs them, sessions and tabs, projects, notices.
// Looked at as they do, and at what then arrives at the core.

import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { test } from "node:test";
import type { ActionItemState, Command, Views } from "../src/net/protocol.ts";
import { LATER, refuse, type StandInCore } from "./core.ts";
import { agentIn, asked, at, bell, crashed, desk, keyed, LINUX, needs, onScreen, SAY_MORE, tab, type Hand } from "./desk.ts";
import { FakeEvent } from "./fakedom.ts";

const SIZE = { pane: { cols: 80, rows: 24, width: 640, height: 384 } };
const order = (text: string, ...words: string[]) => words.map((it) => text.indexOf(it));
const isSorted = (places: number[]) => places.every((it, n) => it >= 0 && (n === 0 || places[n - 1] < it));

// ---- what needs the user

test("Now: who needs the user comes first, in the core's order, and each is answered in place", async () => {
  await onScreen({ isPhone: true }, async ({ hand, core }) => {
    assert.ok(isSorted(order(hand.text, "Needs you", "Session 2", "Session 3", "Session 4", "Working", "Session 1")), hand.text);
    assert.doesNotMatch(hand.root.find((it) => it.localName === "main")!.textContent, /Put away|Atlas/, "hidden, and on a page of its own");
    await hand.press(/^Blue/);
    assert.deepEqual(hand.last(), { type: "ask.answer", ask: "ask_1003", chosen: [1] });
    await hand.types("Your answer to Say more", " because ");
    await hand.sends("Your answer to Say more");
    assert.deepEqual(hand.last(), { type: "action_item.answer", agent: "agt_3", item: "more", rev: 1, chosen: [], text: "because" });
    assert.equal(hand.field("Your answer to Say more").value, "", "it was taken");
    core.on("agent.send", () => ({ mail: "mail_1", state: "queued", waits: "its turn to end" }));
    await hand.types("Reply", "go on");
    await hand.sends("Reply");
    assert.deepEqual(hand.last(), { type: "agent.send", to: "agt_4", text: "go on", wake: true });
    assert.match(hand.text, /It gets that later: its turn to end/);
    // a permission is its terminal's, and that is the tab that waits
    await hand.press("Answer in its terminal");
    assert.deepEqual(hand.last(), { type: "tab.focus", tab: "tab_20" });
    assert.match(hand.text, /terminal of tab_20/);
  });
});

test("of several that can be picked none is sent before the user says so", async () => {
  const views: Views = { confirmations: keyed("ask", [asked("ask_1003", { kind: "question", question: "Which?", options: [{ label: "Red" }, { label: "Blue" }, { label: "Green" }, { label: "Red", about: "a dark one" }], several: true, free_text: true })]), attention: { rows: [needs(3, { ask: "ask_1003" })], proposals: 0, mail: 0 } };
  await onScreen({ views }, async ({ hand }) => {
    for (const it of ["Blue", "Red", "Blue", "Green"]) await hand.press(it);
    assert.equal(hand.button("Red").getAttribute("aria-pressed"), "true");
    assert.equal(hand.button(/a dark one/).getAttribute("aria-pressed"), "false", "another option that says the same");
    assert.deepEqual(hand.sent(), []);
    await hand.types("Your answer to Which?", "or none");
    await hand.press("Send answer");
    assert.deepEqual(hand.sent(), [{ type: "ask.answer", ask: "ask_1003", chosen: [0, 2], text: "or none" }]);
  });
});

test("an answer that is refused, or of which nobody knows, says so and is still there; it isn't sent twice", async () => {
  await onScreen({ isPhone: true }, async ({ hand, core, browser }) => {
    const answers = () => hand.sent().filter((it) => it.type === "action_item.answer").length;
    core.on("action_item.answer", () => LATER);
    await hand.types("Your answer to Say more", "because");
    await hand.sends("Your answer to Say more");
    await hand.sends("Your answer to Say more");
    assert.deepEqual([answers(), hand.field("Your answer to Say more").readOnly], [1, true], "it is on its way");
    core.finish(core.running("action_item.answer"), refuse("gone", "That question is gone."));
    await hand.pass();
    assert.match(hand.text, /That question is gone\./);
    assert.deepEqual([hand.field("Your answer to Say more").value, hand.field("Your answer to Say more").readOnly], ["because", false]);

    await hand.sends("Your answer to Say more");
    core.restart();
    await hand.pass(1100);
    assert.equal(browser.wires.length, 2);
    assert.match(hand.text, /Nobody can tell whether that was done: have a look\./);
    assert.deepEqual([answers(), hand.field("Your answer to Say more").value], [2, "because"]);
  });
});

test("an answer that is still on its way can be changed, and says which one it takes the place of", async () => {
  await onScreen({ isPhone: true }, async ({ hand, core }) => {
    for (const held of [false, true]) {
      const state: ActionItemState = { state: "answered", chosen: [], rev: 3, text: "no", ...(held ? { held } : {}) };
      core.show({ tabs: { ...desk().tabs, tab_30: tab("tab_30", "ses_3", agentIn(3, { action_items: [{ ...SAY_MORE, state }] })) } });
      await hand.pass();
      assert.match(hand.text, held ? /when the agent is back where it asked/ : /when its turn ends/);
      await hand.types("Your answer to Say more", "yes");
      await hand.sends("Your answer to Say more");
      assert.deepEqual(hand.last(), { type: "action_item.answer", agent: "agt_3", item: "more", rev: 1, changes: 3, chosen: [], text: "yes" });
    }
  });
});

/** `answered`: the question has this answer by now, from another window. `sends`: what is typed goes, in the place of that one. */
const twoWindows = (hand: Hand, core: StandInCore) => ({
  answered: (rev: number | null) => {
    const state: ActionItemState = rev === null ? { state: "open" } : { state: "answered", chosen: [], rev, text: "from another window" };
    core.show({ tabs: { ...desk().tabs, tab_30: tab("tab_30", "ses_3", agentIn(3, { action_items: [{ ...SAY_MORE, state }] })) } });
    return hand.pass();
  },
  sends: async (changes: number | undefined, text: string) => {
    await hand.sends("Your answer to Say more");
    assert.deepEqual(hand.last(), { type: "action_item.answer", agent: "agt_3", item: "more", rev: 1, ...(changes === undefined ? {} : { changes }), chosen: [], text });
  },
});

test("an answer that is refused since another one came meanwhile takes the place of that one when it is sent again", async () => {
  await onScreen({ isPhone: true }, async ({ hand, core }) => {
    const { answered, sends } = twoWindows(hand, core);
    for (const [before, code] of [[null, "already_answered"], [1, "stale"]] as const) {
      await answered(before);
      await hand.types("Your answer to Say more", "mine");
      core.on("action_item.answer", () => LATER);
      await sends(before ?? undefined, "mine");
      await answered(2);
      core.finish(core.running("action_item.answer"), refuse(code, "It has another answer by now."));
      await hand.pass();
      assert.match(hand.text, /It has another answer by now\./);
      core.on("action_item.answer", () => ({}));
      await sends(2, "mine");
      assert.equal(hand.field("Your answer to Say more").value, "", "it was taken");
    }
  });
});

test("an answer takes the place of the one there was when the user began to write, and of no newer one before they are told", async () => {
  await onScreen({ isPhone: true }, async ({ hand, core }) => {
    const { answered, sends } = twoWindows(hand, core);
    for (const [before, code] of [[null, "already_answered"], [1, "stale"]] as const) {
      await answered(before);
      await hand.types("Your answer to Say more", "mine");
      await answered(2);
      await hand.types("Your answer to Say more", "mine, longer");
      // that it is refused for something else says nothing of the other answer
      core.on("action_item.answer", () => refuse("bad_arguments", "The answer is too long."));
      await sends(before ?? undefined, "mine, longer");
      core.on("action_item.answer", () => refuse(code, "It has another answer by now."));
      await sends(before ?? undefined, "mine, longer");
      assert.match(hand.text, /It has another answer by now\./);
      assert.equal(hand.field("Your answer to Say more").value, "mine, longer");
      core.on("action_item.answer", () => ({}));
      await sends(2, "mine, longer");
      assert.equal(hand.field("Your answer to Say more").value, "", "it was taken");
    }
  });
});

test("what was typed for one question never goes to another, and stays on the page until the user doesn't need it", async () => {
  await onScreen({ isPhone: true }, async ({ hand, core, page }) => {
    const ask = (rev: number | null) => {
      const shows = agentIn(3, { action_items: rev === null ? [] : [{ ...SAY_MORE, rev }] });
      core.show({ tabs: { ...desk().tabs, tab_30: tab("tab_30", "ses_3", shows) } });
      return hand.pass();
    };
    await hand.types("Your answer to Say more", "for the first");
    assert.ok(page.hasUnsent(), "so the page isn't loaded anew by itself");
    await ask(1);
    assert.equal(hand.field("Your answer to Say more").value, "for the first");
    assert.equal(hand.dialog("Unsent text for Say more"), null);
    await ask(2);
    assert.equal(hand.field("Your answer to Say more").value, "", "it asks something else now");
    assert.equal(hand.field("Your text for Say more").value, "for the first");
    await hand.types("Your answer to Say more", "for the second");
    await ask(null);
    assert.equal(hand.root.findAll((it) => it.getAttribute("role") === "alertdialog").length, 2, "both have lost their place");
    for (const _ of [1, 2]) await hand.press("I don't need it");
    assert.equal(page.hasUnsent(), false);

    // a screen that goes takes nothing with it, and an id of another store is another agent's
    await hand.types("Reply", "to four");
    await hand.press("Spaces");
    await hand.press(/^Now/);
    assert.equal(hand.field("Reply").value, "to four");
    core.restart({ store: false });
    await hand.pass(1100);
    core.show({ ...desk(), ...at() });
    await hand.pass();
    assert.deepEqual([hand.field("Reply").value, hand.field("Your text for Session 4").value], ["", "to four"]);
    assert.deepEqual(hand.sent(), []);
  });
});

test("an answer whose store is gone while it was on its way is still there, and the page doesn't say that it wasn't sent", async () => {
  await onScreen({ isPhone: true }, async ({ hand, core, page }) => {
    core.on("action_item.answer", () => LATER);
    core.on("ask.answer", () => LATER);
    await hand.types("Your answer to Say more", "not disposable");
    await hand.sends("Your answer to Say more");
    await hand.press(/^Blue/);
    core.restart({ store: false });
    await hand.pass(1100);
    core.show({ ...desk(), ...at() });
    await hand.pass();
    assert.deepEqual([hand.field("Your text for Say more").value, hand.field("Your text for Which one?").value, hand.field("Your answer to Say more").value], ["not disposable", "Blue", ""]);
    assert.match(hand.dialog("Unsent text for Say more")!.textContent, /isn't known whether this was sent/);
    assert.equal(hand.sent().filter((it) => it.type === "action_item.answer").length, 1);
    for (const _ of [1, 2]) await hand.press("I don't need it");
    assert.equal(page.hasUnsent(), false);
  });
});

test("nobody knows of an answer, and then its question is gone: the page doesn't say that it wasn't sent, but does of one typed anew", async () => {
  await onScreen({ isPhone: true }, async ({ hand, core }) => {
    const gone = () => (core.show({ tabs: { ...desk().tabs, tab_30: tab("tab_30", "ses_3", agentIn(3)) } }), hand.pass());
    const says = () => hand.dialog("Unsent text for Say more")!.textContent;
    core.on("action_item.answer", () => LATER);
    await hand.types("Your answer to Say more", "because");
    await hand.sends("Your answer to Say more");
    core.restart();
    await hand.pass(1100);
    await gone();
    assert.match(says(), /isn't known whether this was sent/);
    core.show({ tabs: desk().tabs });
    await hand.pass();
    // that a second try was refused says nothing of the first
    core.on("action_item.answer", () => refuse("gone", "That question is gone."));
    await hand.sends("Your answer to Say more");
    await gone();
    assert.match(says(), /isn't known whether this was sent/);
    core.show({ tabs: desk().tabs });
    await hand.pass();
    await hand.types("Your answer to Say more", "because of that");
    await gone();
    assert.match(says(), /wasn't sent/);
  });
});

// ---- where the user is

test("a page begins with Now, whatever the window shows, and is where it was if the core forgot it", async () => {
  await onScreen({ isPhone: true }, async ({ hand, core }) => {
    assert.deepEqual(hand.last(), { type: "session.show_none" });
    assert.match(hand.text, /Needs you/);
    await hand.press(/^Session 1/);
    assert.match(hand.text, /terminal of tab_10/);
    core.show(at("ses_4", "tab_40")); // (as the window has it by now, and this page once it is a new one to the core)
    await hand.pass();
    assert.match(hand.text, /terminal of tab_40/);
    await hand.press("Back");
    assert.deepEqual(hand.last(), { type: "session.show_none" }, "so what ends there now is something new to the user");
    core.show(at("ses_4", "tab_40"));
    await hand.pass();
    await hand.press("Switch session");
    await hand.press(/^Session 1/);
    await core.forgetPages();
    core.show(at("ses_4", "tab_40"));
    await hand.pass(15_100);
    assert.deepEqual(hand.last(), { type: "tab.focus", tab: "tab_10" });
    assert.match(hand.text, /terminal of tab_10/);
  });
});

test("a tap on a session shows at once; a refusal goes back, and only that of the last tap", async () => {
  await onScreen({}, async ({ hand, core }) => {
    await hand.press(/^Session 1/);
    core.on("session.focus", () => LATER);
    hand.button(/^Session 4/).click();
    await hand.pass(0);
    assert.match(hand.text, /terminal of tab_40/, "before the core has said anything");
    await hand.pass();
    const first = core.running("session.focus");
    await hand.press(/^Session 2/);
    core.finish(first, refuse("not_found", "No such session."));
    await hand.pass();
    assert.match(hand.text, /No such session\./);
    assert.match(hand.text, /terminal of tab_20/);
    core.finish(core.running("session.focus"), refuse("not_found"));
    await hand.pass();
    assert.match(hand.text, /terminal of tab_10/);
  });
});

// ---- sessions and tabs

test("the v2 page has no v1 session, close or theme commands", () => {
  const page = new URL("../src/page/", import.meta.url);
  const files = readdirSync(page, { recursive: true, encoding: "utf8" }).filter((name) => /\.tsx?$/.test(name));
  const sources = files.map((name) => readFileSync(new URL(name, page), "utf8")).join("\n");
  assert.doesNotMatch(sources, /\b(open_session|close_tab|set_theme)\b/);
  for (const type of ["session.open", "tab.close", "setting.set"]) assert.ok(sources.includes(`"${type}"`), type);
});

test("on a phone the sheet stays mounted from a shell to Files before any diff", async () => {
  await onScreen({ isPhone: true }, async ({ hand }) => {
    await hand.press(/^Session 1/);
    await hand.press("Tabs, 6 open");
    await hand.press(/^Title tab_15/);
    assert.match(hand.text, /terminal of tab_15/);
    await hand.press("Tabs, 6 open");
    const sheet = hand.dialog("Tabs");
    assert.ok(sheet);
    await hand.press("Files");
    assert.ok(hand.dialog("Files") === sheet, "switching drawers must not replace the sheet");
    await hand.press("Close");
    assert.match(hand.text, /terminal of tab_15/);
  });
});

test("a session's main tab and a pinned one have no way to be closed, also when they have ended; the others do", async () => {
  for (const isPhone of [true, false]) {
    await onScreen({ isPhone, views: crashed() }, async ({ hand, core }) => {
      const closes = () => hand.buttons(/^Close (?!session)./).map((it) => hand.nameOf(it));
      await hand.press(/^Session 1/);
      if (isPhone) await hand.press("Tabs, 6 open");
      assert.deepEqual(closes(), ["11", "12", "13", "14", "15"].map((it) => `Close Title tab_${it}`));
      const main = hand.root.find((it) => it.getAttribute("role") === "tab" && it.textContent === "Title tab_10");
      main?.dispatchEvent(new FakeEvent("auxclick", { button: 1, bubbles: true }));
      await hand.pass();
      assert.deepEqual(hand.sent(), []);
      assert.match(hand.text, /It crashed\./);
      if (isPhone) await hand.press("Close");
      await hand.press("Start again");
      assert.deepEqual(hand.last(), { type: "agent.resume", what: { kind: "agent", agent: "agt_1" }, size: SIZE });
      core.show(at("ses_5", "tab_50"));
      await hand.pass();
      if (isPhone) await hand.press("Tabs, 1 open");
      assert.deepEqual(closes(), []);
    });
  }
});

test("tabs: one is shown as what it is, a new shell comes to the front, and a middle click closes", async () => {
  await onScreen({}, async ({ hand, core }) => {
    await hand.press(/^Session 1/);
    assert.ok(hand.root.find((it) => it.getAttribute("aria-label") === "Unsaved changes"));
    for (const [name, words] of [["Title tab_12", /document of tab_12/], ["Title tab_14", /Open on Studio|Open on /], ["Title tab_11", /This tab's program ended/]] as const) {
      const it = hand.root.find((it) => it.getAttribute("role") === "tab" && it.textContent.startsWith(name))!;
      it.click();
      await hand.pass();
      assert.match(hand.text, words);
    }
    assert.ok(hand.buttons("Close tab").length);
    await hand.press("New shell");
    assert.deepEqual(hand.sent(), [{ type: "shell.open", session: "ses_1", size: SIZE }]);
    assert.match(hand.text, /terminal of tab_40/);
    await hand.press(/^Session 1/);
    hand.root.find((it) => it.getAttribute("role") === "tab" && it.textContent === "Title tab_15")!.dispatchEvent(new FakeEvent("auxclick", { button: 1, bubbles: true }));
    await hand.pass();
    assert.deepEqual(hand.last(), { type: "tab.close", tab: "tab_15" });
  });
});

test("closing: unsent comments and unsaved texts are decided about, each for what the user saw, until the core has no question", async () => {
  await onScreen({}, async ({ hand, core }) => {
    const { docs } = desk(), said = (type: Command["type"]) => hand.sent().filter((it) => it.type === type);
    const row = docs!.doc_1!;
    let rev = 3;
    core.on("tab.close", ({ comments, unsaved }) => (!comments ? refuse("unsent_comments") : unsaved?.[0]?.rev === rev ? {} : refuse("unsaved_changes")));
    await hand.press(/^Session 1/);
    await hand.press("Close Title tab_12");
    await hand.press("Cancel");
    assert.deepEqual([hand.dialog("Unsent comments"), said("tab.close").length], [null, 1]);
    await hand.press("Close Title tab_12");
    assert.match(hand.dialog("Unsent comments")!.textContent, /Title tab_12/);
    await hand.press("Send and close");
    assert.match(hand.dialog("Unsaved changes")!.textContent, /a\.txt/);
    // somebody types on while it is asked: the decision is for the text that was there, so it is asked again
    core.show({ docs: { doc_1: { ...row, rev: (rev = 4) } } });
    await hand.pass();
    await hand.press("Discard and close");
    assert.deepEqual(hand.last(), { type: "tab.close", tab: "tab_12", comments: "send", unsaved: [{ doc: "doc_1", rev: 3, then: "discard" }] });
    await hand.press("Save and close");
    assert.deepEqual(hand.last(), { type: "tab.close", tab: "tab_12", comments: "send", unsaved: [{ doc: "doc_1", rev: 4, then: "save" }] });
    assert.equal(hand.root.find((it) => it.getAttribute("role") === "dialog"), null);

    // with a session goes its agent, so nothing can be sent any more
    core.on("session.close", ({ comments }) => (comments ? {} : refuse("unsent_comments")));
    await hand.press("Session actions");
    await hand.press(/^Close session/);
    assert.equal(hand.buttons("Send and close").length, 0);
    await hand.press("Drop and close");
    assert.deepEqual(hand.last(), { type: "session.close", session: "ses_1", comments: "drop" });
    assert.doesNotMatch(hand.text, /is unsent_comments|is unsaved_changes/, "the core's word for it isn't the user's");
  });
});

test("a close that waited for a document closes nothing in another store, and asks nothing there", async () => {
  await onScreen({}, async ({ hand, core, documents }) => {
    core.on("doc.open", () => LATER);
    const leaves = documents.open("doc_1", "tab_12").enters("tab_12", true);
    await hand.press(/^Session 1/);
    await hand.press("Close Title tab_12");
    assert.deepEqual(hand.sent().filter((it) => it.type === "tab.close"), [], "it waits");
    core.restart({ store: false });
    await hand.pass(1100);
    core.on("doc.open", () => refuse("not_found"));
    await hand.pass(1100);
    leaves();
    assert.deepEqual(hand.sent().filter((it) => it.type === "tab.close"), []);
    assert.doesNotMatch(hand.text, /stays open/);
  });
});

test("the whole session: pinned, marked as not seen, its agent started anew; Atlas can't be closed", async () => {
  await onScreen({}, async ({ hand, core }) => {
    await hand.press(/^Session 1/);
    for (const name of ["Pin", "Mark as not seen", /^Restart its agent/]) {
      await hand.press("Session actions");
      await hand.press(name);
      assert.equal(hand.dialog("Session"), null);
    }
    assert.deepEqual(hand.sent(), [
      { type: "session.pin", what: { kind: "session", session: "ses_1" }, pinned: true }, { type: "session.mark_unread", session: "ses_1", unread: true }, { type: "agent.restart", which: { kind: "one", agent: "agt_1" } },
    ]);
    core.show(at("ses_5", "tab_50"));
    await hand.pass();
    await hand.press("Session actions");
    assert.equal(hand.buttons(/^Close session/).length, 0);
  });
});

test("beside the work stands what its agent says, and an action that wants words asks for them", async () => {
  await onScreen({ views: { attention: { rows: [], proposals: 0, mail: 0 } } }, async ({ hand, core }) => {
    await hand.press(/^Session 1/);
    assert.ok(isSorted(order(hand.text, "Agent", "pi · m", "Tasks", "Build", "Stop it")));
    await hand.press("Stop it");
    assert.deepEqual(hand.last(), { type: "panel.action", agent: "agt_1", panel: "tasks", rev: 7, row: "r1", action: "stop" });
    const shows = agentIn(1, { panels: [{ panel: "tasks", title: "Tasks", rev: 7, rows: [{ id: "r1", text: "Build", actions: [{ id: "tell", label: "Tell it", prompt: "What?" }] }] }] });
    core.show({ tabs: { ...desk().tabs, tab_10: tab("tab_10", "ses_1", shows) } });
    await hand.pass();
    const n = hand.sent().length, answers = [null, "faster"];
    (globalThis as any).window.prompt = () => answers.shift();
    await hand.press("Tell it");
    assert.equal(hand.sent().length, n, "the user thought better of it");
    await hand.press("Tell it");
    assert.deepEqual(hand.last(), { type: "panel.action", agent: "agt_1", panel: "tasks", rev: 7, row: "r1", action: "tell", text: "faster" });
  });
});

test("an agent that has ended is resumed and not restarted, also from the menu, and the user hears if one can't be restarted", async () => {
  await onScreen({ views: crashed() }, async ({ hand }) => {
    await hand.press(/^Session 1/);
    await hand.press("Session actions");
    assert.equal(hand.buttons(/^Restart its agent/).length, 0);
    await hand.press(/^Start its agent again/);
    assert.deepEqual(hand.sent(), [{ type: "agent.resume", what: { kind: "agent", agent: "agt_1" }, size: SIZE }]);
  });
  await onScreen({}, async ({ hand, core }) => {
    core.on("agent.restart", () => ({ now: [], once_idle: [], cant: ["agt_1"] }));
    await hand.press(/^Session 1/);
    await hand.press("Session actions");
    await hand.press(/^Restart its agent/);
    assert.match(hand.text, /couldn't restart/);
  });
});

test("what v1's page had, too: an agent that waits elsewhere, a tab that hasn't started, one without a title, a stale machine, a hidden project's session, a number on the bell", async () => {
  const { tabs, agents, workspaces, sessions, projects } = desk(), notice = { notice: "ntc_1", kind: "finished", title: "Done", at: 1, read: false } as const;
  const views: Views = {
    agents: { ...agents, agt_1: { ...agents!.agt_1!, activity: { state: "not_started" } } },
    tabs: { ...tabs, tab_10: { ...tabs!.tab_10!, title: "" }, tab_15: tab("tab_15", "ses_1", { kind: "shell", state: "not_started" }) },
    sessions: { ...sessions, ses_4: { ...sessions!.ses_4!, project: "prj_2" } },
    workspaces: { ...workspaces!, machines: workspaces!.machines.map((it) => ({ ...it, state: "stale" as const })) },
    attention: { rows: [needs(2, { mark: "waiting" })], proposals: 0, mail: 0 },
  };
  assert.ok(projects!.prj_2!.hidden);
  await onScreen({ views, isPhone: true }, async ({ hand, core }) => {
    await hand.press("Spaces");
    await hand.press("Connect");
    assert.deepEqual(hand.last(), { type: "machine.connect", machine: LINUX });
    await hand.press(/^Now/);
    await hand.press("Answer in its terminal");
    assert.deepEqual(hand.last(), { type: "tab.focus", tab: "tab_20" });
    core.show(at("ses_1", "tab_10"));
    await hand.pass();
    assert.match(hand.button("Switch session").textContent, /pi$/, "its harness");
    assert.match(hand.text, /Not started yet\./);
    await hand.press("Start again");
    assert.deepEqual(hand.last(), { type: "agent.resume", what: { kind: "agent", agent: "agt_1" }, size: SIZE });
    core.show({ tabs: { ...views.tabs, tab_10: { ...tabs!.tab_10!, title: "Named" } } });
    await hand.pass();
    assert.match(hand.button("Switch session").textContent, /Named$/);
    core.show(at("ses_1", "tab_15"));
    await hand.pass();
    assert.match(hand.text, /Not started yet\./);
  });
  await onScreen({ views }, async ({ hand, core }) => {
    assert.match(hand.text, /secret.*Session 4/s);
    core.show(bell(notice));
    await hand.pass();
    assert.equal(hand.button(/^Notifications/).textContent, "1");
  });
});

// ---- projects and notices

test("the project that is looked into is the core's: it is told, says which one it is, and a refusal goes back", async () => {
  await onScreen({ isPhone: true }, async ({ hand, core }) => {
    await hand.press("Spaces");
    core.on("project.select", () => LATER);
    await hand.press(/^app/);
    assert.deepEqual(hand.sent(), [{ type: "project.select", project: "prj_1" }]);
    assert.match(hand.text, /Open sessions.*Session 1/s, "at once");
    core.finish(core.running("project.select"), refuse("not_found", "No such project."));
    await hand.pass();
    assert.match(hand.text, /No such project\./);
    assert.ok(hand.buttons(/^Chats/).length, "the list");
    core.on("project.select", () => (core.show({ desk: { ...at().desk!, project: "prj_1" } }), {}));
    await hand.press(/^app/);
    core.show({ desk: { ...at().desk!, project: `prj_3@${LINUX}` } });
    await hand.pass();
    assert.match(hand.text, /far/);
    assert.doesNotMatch(hand.text, /Session 1/);
  });
});

test("Spaces: the projects of each machine in the core's order, the chats, and none that is hidden; one of them has its sessions, open and earlier", async () => {
  await onScreen({ isPhone: true }, async ({ hand, core }) => {
    await hand.press("Spaces");
    assert.ok(isSorted(order(hand.text, "Chats", "app", "Linux box", "Offline", "far")), hand.text);
    assert.doesNotMatch(hand.text, /secret|0000/, "nor the handle of a folder");
    await hand.press("Connect");
    assert.deepEqual(hand.last(), { type: "machine.connect", machine: LINUX });
    await hand.press(/^Chats/);
    assert.match(hand.text, /Session 4/);
    assert.doesNotMatch(hand.text, /Session 1/);
    await hand.press("Back");
    await hand.press(/^app/);
    assert.match(hand.text, /Session 1/);
    assert.doesNotMatch(hand.text, /Session 4|Lost/);
    await hand.press(/^An earlier one/);
    assert.deepEqual(hand.sent().at(-1), { type: "session.open", conversation: "conv_old", size: SIZE });
    assert.match(hand.text, /terminal of tab_40/);
    await hand.press("Back");
    assert.match(hand.text, /An earlier one/, "and back is where the user was");
  });
});

test("a notice is read and goes where it is about, and its drawer closes: a tab, a session whose tab is gone, or a conversation", async () => {
  await onScreen({ isPhone: true }, async ({ hand, core }) => {
    const notice = (n: number, more: object) => ({ notice: `ntc_${n}` as const, kind: "finished" as const, title: `Notice ${n}`, at: n, read: false, ...more });
    const opens = async (hand: Hand) => {
      core.show(bell(notice(1, { session: "ses_1", tab: "tab_15" }), notice(2, { session: "ses_4", tab: "tab_99", read: true }), notice(3, { session: "ses_99", conversation: "conv_old", project: "prj_1" })));
      await hand.pass();
      await hand.press("Notifications, 2 not read");
    };
    const goes: [string, Command[], RegExp][] = [
      ["Notice 1", [{ type: "notice.mark_read", which: { notice: "ntc_1" } }], /terminal of tab_15/],
      ["Notice 2", [], /terminal of tab_40/],
      ["Notice 3", [{ type: "notice.mark_read", which: { notice: "ntc_3" } }, { type: "session.open", conversation: "conv_old", size: SIZE }], /terminal of tab_40/],
    ];
    for (const [name, sent, shows] of goes) {
      const n = hand.sent().length;
      await opens(hand);
      assert.ok(isSorted(order(hand.text, "Notice 3", "Notice 2", "Notice 1")), "the newest first");
      await hand.press(new RegExp(`^${name}`));
      assert.deepEqual(hand.sent().slice(n), sent);
      assert.match(hand.text, shows);
      assert.equal(hand.dialog("Notifications"), null);
      await hand.press("Back");
    }
    await opens(hand);
    await hand.press("Mark all as read");
    assert.deepEqual(hand.last(), { type: "notice.mark_read", which: { all: true } });
    assert.match(hand.text, /No notifications/, "(the engine's own mark took them)");
    core.show(bell(notice(1, {})));
    await hand.pass();
    await hand.press("Clear");
    assert.deepEqual(hand.last(), { type: "notice.clear" });
  });
});
