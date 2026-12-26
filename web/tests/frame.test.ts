// The frame of the new page (src/page/app): the link and pairing, approvals, the links of notifications, what stands over it, and
// what holds for every screen.

import assert from "node:assert/strict";
import { test } from "node:test";
import fc from "fast-check";
import type { AskRow, CommandName, Refusal, Views } from "../src/net/protocol.ts";
import { destination } from "../src/page/app/routes.ts";
import { inBrowser } from "./browser.ts";
import { agentIn, asked, at, bell, crashed, desk, keyed, onScreen, tab, type Hand, type OnScreen } from "./desk.ts";
import { FakeEvent, type FakeElement } from "./fakedom.ts";
import { seeded } from "./seeds.ts";

// ---- approvals

const wants = (n: number, summary: string, more: object = { token: "a".repeat(64), may_cancel: true }): AskRow => asked(`ask_${1000 + n}`, { kind: "confirm", command: "file.trash", summary, may_cancel: false, ...more }, { at: n });
const confirmations = (...rows: AskRow[]): Views => ({ confirmations: keyed("ask", rows) });
const puts = (it: ReturnType<Hand["button"]>) => it.dispatchEvent(new FakeEvent("pointerdown", { bubbles: true }));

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
          (hitsNew ? (hand.buttons(name)[0] ?? button) : button).click();
          await hand.pass();
          assert.equal(decided().length, before);
          assert.equal(hand.dialog("Confirm")?.textContent.includes("Do something worse?") ?? false, becomes !== "none");
          if (becomes === "none") return;
          // and what is read now can be decided
          puts(hand.button(name));
          await hand.press(name);
          assert.equal(decided().length, before + 1);
          core.show(confirmations());
          await hand.pass();
        }),
        options,
      );
    }
  });
});

// ---- the link

const refused = (code: Refusal["code"], message: string): Refusal => ({ code, message });

test("without a link the last views stay, and nothing can be done; each reason has its words and its one button", async () => {
  await onScreen({}, async ({ hand, core, browser }) => {
    const isInert = () => hand.root.find((it) => it.getAttribute("aria-busy") === "true") !== null;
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
      assert.match(hand.text, /Deckhand was updated/);
      assert.equal(hand.field("Reply").value, "a thought");
      await hand.press("Reload page");
      assert.equal(browser.reloads, 1);
    });
  }
  await onScreen({}, async ({ hand, core, browser }) => {
    await hand.types("Reply", "a thought");
    core.endLinks(refused("client_outdated", "This page is too old."));
    await hand.pass();
    assert.match(hand.text, /This page is too old\./);
    await hand.press("Reload page");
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

// ---- the links of notifications

test("a notification's link is a session or none, and anything else is no place", () => {
  const to = (session: string) => ({ session, tab: null });
  const cases = [["#s/ses_5", to("ses_5")], [`#s/ses_5@${"1".repeat(16)}`, to(`ses_5@${"1".repeat(16)}`)], ["#deck", null], ["", undefined], ["#s/5", undefined], ["#s/ses_0", undefined], ["#s/ses_1.5", undefined], ["#s/tab_5", undefined], ["#s/ses_5/x", undefined], ["#jobs", undefined]] as const;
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
    for (const [url, opens] of [["https://a.b/c", true], ["mailto:a@b.c", true], ["javascript:x()", false], ["file:///etc/passwd", false]] as const) {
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
  "an approval": async ({ hand, core }) => (core.show(confirmations(wants(1, "Sure?"))), await hand.pass()),
  "a link": async ({ hand, ui }) => (await hand.press(/^Session 1/), ui().asks({ is: "link", url: "https://a.b" }), await hand.pass()),
  "an action": async ({ hand, core }) => (core.show({ tabs: { ...desk().tabs, tab_10: tab("tab_10", "ses_1", agentIn(1, { panels: [{ panel: "p", title: "P", rows: [{ id: "r", text: "R", actions: [{ id: "a", label: "Act" }] }] }] })) } }), await hand.press(/^Session 1/)),
};
/** What c1's screens send. What else a browser may do belongs to the screens that come. */
const SENDS: readonly CommandName[] = [
  "action_item.answer", "agent.restart", "agent.resume", "agent.send", "ask.answer", "confirm.accept", "confirm.cancel", "machine.connect", "notice.clear", "notice.mark_read", "panel.action", "session.close", "session.focus", "session.mark_unread",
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

test("no dead end: each button of each screen does something that a browser may do, and for one that may do nothing it isn't there", async () => {
  const sent = new Set<string>(), pressed = new Set<string>(), FEW: CommandName[] = ["session.focus", "session.show_none", "tab.focus", "session.open", "confirm.accept", "confirm.cancel"];
  for (const isPhone of [true, false]) {
    for (const [name, goes] of Object.entries(EVERY)) {
      for (const views of [{}, { actions: { can: FEW } }] as Views[]) {
        // (each on a page of its own, as a tap may go elsewhere, and once: it is the same button on the next screen)
        for (let isMore = true; isMore; ) {
          await onScreen({ isPhone, views }, async (it) => {
            const { hand, core } = it;
            await goes(it);
            for (const field of hand.root.findAll((it) => it.localName === "input")) field.typeIn("words");
            await hand.pass();
            const id = (it: FakeElement) => `${hand.nameOf(it)} ${it.className} ${Boolean(views.actions)}`, button = hand.buttons().find((it) => !pressed.has(id(it)));
            isMore = button !== undefined;
            if (!button) return;
            pressed.add(id(button));
            const what = `${name}, ${isPhone ? "phone" : "wide"}: ${hand.nameOf(button)}`;
            button.click();
            await hand.pass();
            for (const said of core.heard) if (said.type === "command") sent.add(said.command.type);
            assert.doesNotMatch(hand.text, /This browser may not do that/, what);
            if (views.actions) assert.deepEqual(hand.sent().filter((it) => !FEW.includes(it.type)), [], what);
          });
        }
      }
    }
  }
  // (fields send with Enter: screens.test.ts)
  assert.deepEqual([...sent].filter((it) => inBrowser(it) === "refuse"), []);
  assert.deepEqual(SENDS.filter((it) => !sent.has(it)), []);
  assert.deepEqual([...sent].filter((it) => !SENDS.includes(it as CommandName)), []);
});
