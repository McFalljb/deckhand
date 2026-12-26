// The frame of the new page (src/page/app): the link and pairing, approvals, the links of notifications, what stands over it, and
// what holds for every screen.

import assert from "node:assert/strict";
import { test } from "node:test";
import fc from "fast-check";
import type { AskRow, CommandName, Refusal, Views } from "../src/net/protocol.ts";
import { destination } from "../src/page/app/routes.ts";
import { inBrowser } from "./browser.ts";
import { LATER } from "./core.ts";
import { agentIn, asked, at, bell, crashed, desk, keyed, needs, onScreen, tab, type Hand, type OnScreen } from "./desk.ts";
import { FakeEvent, type FakeElement } from "./fakedom.ts";
import { seeded } from "./seeds.ts";

// ---- approvals

const wants = (n: number, summary: string, more: object = { token: "a".repeat(64), may_cancel: true }): AskRow => asked(`ask_${1000 + n}`, { kind: "confirm", command: "file.trash", summary, may_cancel: false, ...more }, { at: n });
const confirmations = (...rows: AskRow[]): Views => ({ confirmations: keyed("ask", rows) });
/** A finger or a mouse on this, and then off it. */
const puts = (it: FakeElement) => it.dispatchEvent(new FakeEvent("pointerdown", { bubbles: true }));
const lifts = (it: FakeElement) => it.dispatchEvent(new FakeEvent("click", { bubbles: true, detail: 1 }));

test("an approval: the oldest first and how many more; yes and no go to the core, and one that this browser can't answer holds up no other", async () => {
  await onScreen({}, async ({ hand, core, page }) => {
    core.asksFirst("file.trash", "3 files.");
    const [one, two] = ["/a", "/b"].map((path) => page.run("file.trash", { paths: [path] }));
    await hand.pass();
    core.show(confirmations(wants(-2, "Only there", { may_cancel: false })));
    await hand.pass();
    const bar = () => hand.dialog("Confirm");
    assert.match(bar()!.textContent, /3 files\..*1 more after this/s);
    assert.doesNotMatch(bar()!.textContent, /Only there/);
    await hand.press("Confirm");
    assert.equal((await one).end, "ok");
    assert.doesNotMatch(bar()!.textContent, /more after/);
    await hand.press("Cancel");
    const ended = await two;
    assert.equal(ended.end === "refused" && ended.refusal.code, "declined");
    assert.equal(bar(), null);
    // of this one there is only a no
    core.show(confirmations(wants(1, "Take it away?", { may_cancel: true })));
    await hand.pass();
    assert.match(bar()!.textContent, /Take it away\?.*itself can agree to this/s);
    assert.equal(hand.buttons("Confirm").length, 0);
  });
});

test("an approval agrees to what was shown when the finger went down: if the row changes under it, nothing is sent and the new words are there", async () => {
  await onScreen({}, async ({ hand, core }) => {
    const decided = () => core.heard.filter((it) => it.type === "command" && it.command.type.startsWith("confirm."));
    const show = (n: number, words: string) => (core.show(confirmations(wants(n, words))), hand.pass());
    const all = ["the same row with other words", "another row", "none"] as const;
    let id = 0;
    for (const options of seeded(9)) {
      await fc.assert(
        fc.asyncProperty(fc.constantFrom(...all), fc.constantFrom("Confirm", "Cancel"), fc.boolean(), async (becomes, name, hitsNew) => {
          const n = (id += 2), before = decided().length;
          await show(n, `Do ${n}?`);
          const button = hand.button(name);
          puts(button);
          if (becomes === "none") core.show(confirmations());
          else core.show(confirmations(wants(becomes === "another row" ? n + 1 : n, "Do something worse?")));
          await hand.pass();
          // (a browser gives the tap to what is there now, or to what was)
          lifts(hitsNew ? (hand.buttons(name)[0] ?? button) : button);
          await hand.pass();
          assert.equal(decided().length, before);
          assert.equal(hand.dialog("Confirm")?.textContent.includes("Do something worse?") ?? false, becomes !== "none");
          if (becomes === "none") return;
          // and what is read now can be decided
          puts(hand.button(name));
          lifts(hand.button(name));
          await hand.pass();
          assert.equal(decided().length, before + 1);
          core.show(confirmations());
          await hand.pass();
        }),
        options,
      );
    }
  });
});

test("a press decides only what stands first when it ends: not what a key was put down on, nor a row that is second now, nor over another link", async () => {
  const [first, other] = [wants(2, "First question"), wants(1, "Different question")];
  for (const [how, then] of [["key", [other]], ["finger", [other, first]], ["key", [other, first]]] as const) {
    await onScreen({}, async ({ hand, core }) => {
      core.show(confirmations(first));
      await hand.pass();
      const button = hand.button("Confirm");
      if (how === "finger") puts(button);
      core.show(confirmations(...then));
      await hand.pass();
      assert.match(hand.dialog("Confirm")!.textContent, /Different question/);
      // (a key that comes up presses the button that still has the focus: one that is gone has none)
      if (how === "finger") lifts(button);
      else if (hand.button("Confirm") === button) button.click();
      await hand.pass();
      assert.deepEqual(hand.sent(), []);
    });
  }
  await onScreen({}, async ({ hand, core, browser }) => {
    core.show(confirmations(first));
    await hand.pass();
    const button = hand.button("Confirm");
    puts(button);
    browser.cut();
    await hand.pass(1100);
    lifts(hand.button("Confirm"));
    await hand.pass();
    assert.deepEqual([hand.sent(), hand.button("Confirm") === button], [[], false]);
    // what has no pointer counts as it is: a key, a screen reader
    await hand.press("Confirm");
    assert.equal(hand.sent().length, 1);
  });
});

// ---- the link

const refused = (code: Refusal["code"], message: string): Refusal => ({ code, message });

test("without a link the last views stay, and nothing can be done; each reason has its words and its one button", async () => {
  await onScreen({}, async ({ hand, core, browser }) => {
    const isInert = () => hand.root.find((it) => it.getAttribute("inert") !== null) !== null;
    assert.equal(isInert(), false);
    await hand.press(/^Notifications/);
    core.isDown = true;
    browser.cut();
    await hand.pass();
    assert.match(hand.text, /Reconnecting….*Session 1/s);
    assert.deepEqual([isInert(), hand.dialog("Notifications"), hand.buttons("Try again").length], [true, null, 1]);
    core.isDown = false;
    await hand.press("Try again");
    assert.deepEqual([isInert(), hand.buttons("Try again").length], [false, 0]);

    core.endLinks(refused("switched_off", "Web access is switched off."));
    await hand.pass(60_000);
    assert.match(hand.text, /Web access is switched off\..*Session 1/s);
    assert.equal(browser.wires.length, 2, "only the user tries again");
    await hand.press("Try again");
    assert.equal(isInert(), false);
  });
});

test("another version: the page loads itself anew, but not while something typed isn't sent; then a bar offers it", async () => {
  for (const types of [false, true]) {
    await onScreen({}, async ({ hand, core, browser }) => {
      if (types) await hand.types("Reply", "a thought");
      core.restart({ version: "2.1.0" });
      await hand.pass(1100);
      assert.equal(browser.reloads, types ? 0 : 1);
      if (!types) return;
      assert.match(hand.text, /Deckhand was updated.*haven't sent is lost/);
      assert.equal(hand.field("Reply").value, "a thought");
      // once nothing is unsent, there is nothing to warn of
      await hand.types("Reply", "");
      assert.doesNotMatch(hand.text, /haven't sent/);
      await hand.press("Reload page");
      assert.equal(browser.reloads, 1);
    });
  }
  await onScreen({}, async ({ hand, core, browser }) => {
    await hand.types("Reply", "a thought");
    core.endLinks(refused("client_outdated", "This page is too old."));
    await hand.pass();
    assert.match(hand.text, /This page is too old\..*haven't sent is lost/);
    assert.deepEqual([hand.field("Reply").value, browser.reloads], ["a thought", 0]);
    await hand.press("Reload anyway");
    assert.equal(browser.reloads, 1);
  });
});

test("unpaired: nothing of what was shown or typed is left, the page says why and asks for a code; then it begins with Now", async () => {
  await onScreen({}, async ({ hand, core, browser, page }) => {
    await hand.types("Reply", "a secret");
    await hand.press(/^Session 1/);
    core.endLinks(refused("not_accepting", "It takes nobody."));
    await hand.pass();
    assert.match(hand.text, /doesn't let this browser in any more/);
    assert.doesNotMatch(hand.text, /Session|secret/);
    assert.ok(hand.field("Pairing code") && hand.buttons("Pair").length === 1);
    assert.deepEqual([page.hasUnsent(), browser.stored], [false, null]);

    browser.stored = browser.paired;
    core.show(at("ses_1", "tab_10"));
    page.start();
    await hand.pass();
    assert.match(hand.text, /Needs you/);
    assert.equal(hand.field("Reply").value, "");
  });
});

test("with a pairing go its messages, where the user was going and what it still ran: nothing of them shows over the next one", async () => {
  await onScreen({}, async ({ hand, core, browser, page, win, ui }) => {
    core.on("shell.open", () => LATER);
    await hand.press(/^Session 1/);
    await hand.press("New shell");
    core.say({ type: "toast", text: "Private project finished", tone: "success" });
    await hand.pass();
    assert.match(hand.text, /Private project finished/);
    core.isDown = true;
    browser.cut();
    await hand.pass();
    win.location.hash = "#s/ses_4";
    win.send("hashchange");
    page.unpaired();
    await hand.pass();
    assert.doesNotMatch(hand.text, /Private project finished|Nobody can tell/);
    assert.deepEqual(ui().ui.getState().toasts, []);
    browser.stored = browser.paired = "2".repeat(64);
    core.isDown = false;
    page.start();
    await hand.pass();
    assert.deepEqual(hand.last(), { type: "session.show_none" });
    assert.match(hand.text, /Needs you/);
  });
});

test("another store has other ids: the page begins on Now, wherever the user was or a notification led", async () => {
  for (const taps of [false, true]) {
    await onScreen({}, async ({ hand, core, win }) => {
      await hand.press(/^Session 1/);
      await hand.press("Session actions");
      core.restart({ store: false });
      if (taps) {
        await hand.pass();
        win.location.hash = "#s/ses_4";
        win.send("hashchange");
      }
      await hand.pass(1100);
      assert.deepEqual([hand.last(), hand.dialog("Session")], [{ type: "session.show_none" }, null]);
      assert.match(hand.text, /Needs you/);
    });
  }
});

// ---- the links of notifications

test("a notification's link is a session or none, and anything else is no place", () => {
  const to = (session: string) => ({ session, tab: null });
  const cases = [["#s/ses_5", to("ses_5")], [`#s/ses_5@${"1".repeat(16)}`, to(`ses_5@${"1".repeat(16)}`)], ["#deck", null], ["", undefined], ["#s/5", undefined], ["#s/ses_0", undefined], ["#s/ses_1.5", undefined], ["#s/tab_5", undefined], ["#s/ses_5/x", undefined],
    ["#s/ses_1234567890123456789", to("ses_1234567890123456789")], ["#s/ses_12345678901234567890", undefined], ["#s/ses_1@bad", undefined], [`#s/ses_1@${"A".repeat(16)}`, undefined], [`#s/ses_1@${"0".repeat(17)}`, undefined], ["#jobs", undefined]] as const;
  for (const [hash, is] of cases) assert.deepEqual(destination(hash), is, hash);
});

test("a notification that is tapped goes there once: when the page opens, while it is open, and after a lost link the last one", async () => {
  await onScreen({ isPhone: true, hash: "#s/ses_4" }, async ({ hand, core, browser, win }) => {
    const goes = () => core.heard.flatMap((it) => (it.type === "command" && /^session\.(focus|show_none)$/.test(it.command.type) ? [it.command] : []));
    const taps = (hash: string) => ((win.location.hash = hash), win.send("hashchange"));
    assert.deepEqual([goes(), win.location.hash], [[{ type: "session.focus", session: "ses_4" }], ""], "loaded anew, it goes there no more");
    assert.match(hand.text, /terminal of tab_40/);
    taps("#nowhere");
    core.isDown = true;
    browser.cut();
    await hand.pass();
    taps("#s/ses_1");
    taps("#s/ses_2");
    await hand.pass();
    assert.equal(goes().length, 1);
    core.isDown = false;
    await hand.pass(30_000);
    assert.deepEqual(goes().slice(1), [{ type: "session.focus", session: "ses_2" }]);
    taps("#deck");
    await hand.pass();
    assert.match(hand.text, /Needs you/);
  });
});

// ---- over the page, and around it

test("the core's messages show for a while, and it hears whether the page is looked at", async () => {
  await onScreen({}, async ({ hand, core }) => {
    core.say({ type: "toast", text: "The build is done.", tone: "success" });
    await hand.pass();
    assert.match(hand.text, /The build is done\./);
    assert.deepEqual(core.heard.find((it) => it.type === "facts"), { type: "facts", focused: true, hidden: false, light: false });
  });
});

test("a terminal's link, text to copy and text to select stand in a sheet; what covers a terminal is known to it", async () => {
  await onScreen({}, async ({ hand, ui }) => {
    await hand.press(/^Session 1/);
    const isShown = () => hand.root.one("a-terminal")!.getAttribute("data-shown");
    assert.equal(isShown(), "true");
    for (const [url, opens] of [["https://a.b/c", true], ["mailto:a@b.c", false], ["javascript:x()", false], ["file:///etc/passwd", false]] as const) {
      ui().asks({ is: "link", url });
      await hand.pass();
      const link = hand.root.find((it) => it.localName === "a");
      assert.deepEqual([hand.text.includes(url), link?.getAttribute("href") ?? null, isShown()], [true, opens ? url : null, "false"]);
      if (link) assert.equal(link.getAttribute("rel"), "noopener noreferrer");
    }
    await hand.press("Copy");
    assert.equal(hand.field("Text to copy").value, "file:///etc/passwd");
    ui().asks({ is: "select", text: "all of it" });
    await hand.pass();
    await hand.press("Copy");
    assert.equal(hand.field("Text to copy").value, "all of it");
    await hand.press("Close");
    assert.equal(isShown(), "true");
  });
});

// ---- every screen

const drawer = (name: string | RegExp) => async (it: OnScreen) => (await it.hand.press(/^Session 1/), await it.hand.press(name));
const EVERY: { readonly [name: string]: (it: OnScreen) => Promise<unknown> } = {
  now: async () => {}, spaces: ({ hand }) => hand.press("Spaces"),
  chats: async ({ hand }) => (await hand.press("Spaces"), await hand.press(/^Chats/)),
  "a project": async ({ hand }) => (await hand.press("Spaces"), await hand.press(/^app/)),
  "a session": ({ hand }) => hand.press(/^Session 1/),
  "an agent that has ended": async ({ hand, core }) => (core.show(crashed()), await hand.press(/^Session 1/)),
  "a program that has ended": async ({ hand, core }) => (core.show(at("ses_1", "tab_11")), await hand.pass()),
  "a page of a browser": async ({ hand, core }) => (core.show(at("ses_1", "tab_14")), await hand.pass()),
  "session's drawer": drawer("Session actions"),
  tabs: async (it) => it.isPhone && (await drawer(/^Tabs/)(it)),
  sessions: async (it) => it.isPhone && (await drawer("Switch session")(it)),
  notices: async ({ hand, core }) => (core.show(bell({ notice: "ntc_1", kind: "finished", title: "Session 4 is done", at: 1, read: false, session: "ses_4", tab: "tab_40" })), await hand.pass(), await hand.press(/^Notifications/)),
  "an approval": async ({ hand, core }) => (core.show({ ...confirmations(wants(1, "Sure?")), attention: { rows: [needs(1, { mark: "waiting", ask: "ask_1001" })], proposals: 0, mail: 0 } }), await hand.pass()),
  "a link": async ({ hand, ui }) => (await hand.press(/^Session 1/), ui().asks({ is: "link", url: "https://a.b" }), await hand.pass()),
  "an action": async ({ hand, core }) => (core.show({ tabs: { ...desk().tabs, tab_10: tab("tab_10", "ses_1", agentIn(1, { panels: [{ panel: "p", title: "P", rows: [{ id: "r", text: "R", actions: [{ id: "a", label: "Act" }] }] }] })) } }), await hand.press(/^Session 1/)),
};
/** What c1's screens send. What else a browser may do belongs to the screens that come. */
const SENDS: readonly CommandName[] = [
  "action_item.answer", "agent.restart", "agent.resume", "agent.send", "ask.answer", "confirm.accept", "confirm.cancel", "machine.connect", "notice.clear", "notice.mark_read", "panel.action", "project.select", "session.close", "session.focus", "session.mark_unread",
  "session.open", "session.pin", "session.show_none", "shell.open", "tab.close", "tab.focus",
];

test("every control on every screen has a name and is at least 44 x 44 px, and smaller only for a fine pointer on a wide page", async () => {
  let seen = 0;
  for (const isPhone of [true, false]) {
    for (const [name, goes] of Object.entries(EVERY)) {
      await onScreen({ isPhone }, async (it) => {
        await goes(it);
        for (const control of it.hand.root.findAll((it) => ["button", "input", "textarea", "a"].includes(it.localName))) {
          const all = control.className.split(/\s+/), what = `${name}, ${isPhone ? "phone" : "wide"}: <${control.localName}> ${it.hand.nameOf(control)}`;
          assert.ok((all.includes("min-h-11") || all.includes("min-h-14")) && all.includes("min-w-11"), `${what} is too small`);
          for (const size of all.flatMap((it) => /^(?:h-|w-|size-|min-h-|min-w-)(\d+)$/.exec(it)?.[1] ?? [])) assert.ok(Number(size) >= 11, `${what} has ${size}`);
          assert.ok(it.hand.nameOf(control), `${what} has no name`);
          seen++;
        }
      });
    }
  }
  assert.ok(seen > 200, `${seen}`);
});

/** One of the screens, with something in each field. */
const visits = (name: string, isPhone: boolean, views: Views, run: (it: OnScreen) => Promise<void>) =>
  onScreen({ isPhone, views }, async (it) => {
    await EVERY[name](it);
    for (const field of it.hand.root.findAll((it) => it.localName === "input")) field.typeIn("words");
    await it.hand.pass();
    await run(it);
  });
const idOf = (hand: Hand, it: FakeElement) => `${hand.nameOf(it)} ${it.className}`;
/** Presses the one with this id, and says what the core then heard. */
async function presses({ hand, core }: OnScreen, id: string, what: string): Promise<CommandName[]> {
  const before = core.heard.length;
  hand.buttons().find((it) => idOf(hand, it) === id)!.click();
  await hand.pass();
  assert.doesNotMatch(hand.text, /This browser may not do that/, what);
  return core.heard.slice(before).flatMap((it) => (it.type === "command" ? [it.command.type] : []));
}
const without = (command: CommandName): Views => ({ actions: { can: SENDS.filter((it) => it !== command) } });
/** What the user reads, whether or not they can press it. */
const READS = /Session \d|Title tab_\d+|An earlier one|Say more|Which one\?|Run rm -rf build\?|Sure\?|app|far/g;

test("no dead end: each button does something that a browser may do, and without the right to one command nothing leads to it and all can still be read", async () => {
  const does = new Map<string, CommandName[]>(), screens = [true, false].flatMap((isPhone) => Object.keys(EVERY).map((name) => ({ name, isPhone, says: `${name}, ${isPhone ? "phone" : "wide"}` })));
  for (const { name, isPhone, says } of screens) {
    // (each on a page of its own, as a tap may go elsewhere, and once: it is the same button on the next screen)
    for (let isMore = true; isMore; ) {
      await visits(name, isPhone, {}, async (it) => {
        const id = it.hand.buttons().map((button) => idOf(it.hand, button)).find((id) => !does.has(id));
        if ((isMore = id !== undefined)) does.set(id!, await presses(it, id!, `${says}: ${id}`));
      });
    }
  }
  // (fields send with Enter: screens.test.ts. Whoever begins says where they are)
  const sent = new Set<CommandName>(["session.show_none", ...[...does.values()].flat()]);
  assert.deepEqual([...sent].filter((it) => inBrowser(it) === "refuse"), []);
  assert.deepEqual([...sent].sort(), [...SENDS].sort());

  const left = new Map<string, { command: CommandName; name: string; isPhone: boolean; id: string }>();
  for (const { name, isPhone, says } of screens) {
    await visits(name, isPhone, {}, async ({ hand, core }) => {
      const reads = new Set(hand.text.match(READS));
      for (const command of SENDS) {
        core.show(without(command));
        await hand.pass();
        for (const it of reads) assert.ok(hand.text.includes(it), `${says} without ${command}: ${it} can't be read`);
        for (const id of hand.buttons().map((it) => idOf(hand, it))) if (does.get(id)?.includes(command) ?? true) left.set(`${command} ${id}`, { command, name, isPhone, id });
      }
    });
  }
  // what is still there does without it, and so does a page that begins
  for (const { command, name, isPhone, id } of left.values()) {
    await visits(name, isPhone, {}, async (it) => {
      it.core.show(without(command));
      await it.hand.pass();
      assert.ok(!(await presses(it, id, `${name} without ${command}: ${id}`)).includes(command), `${name}: ${id} sends ${command}`);
    });
  }
  await visits("now", true, without("session.show_none"), async ({ hand, core }) => {
    assert.match(hand.text, /Needs you/);
    assert.doesNotMatch(hand.text, /This browser may not do that/);
    assert.deepEqual(core.heard.filter((it) => it.type === "command"), []);
  });
});
