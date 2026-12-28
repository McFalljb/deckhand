// The terminal of the tab on the screen, as the user has it: the page's own code over the real parser of xterm.js, with a hand on it
// (tests/desk.ts), against a core with terminals (tests/terminals.ts). How a finger scrolls, what a phone's keyboard does with
// a word and which keys the row has are held by the tests of those files: touch*, term* and phoneinput.

import assert from "node:assert/strict";
import { test } from "node:test";
import type { TabId, Views } from "../src/net/protocol.ts";
import { agentIn, desk, onScreen, tab, type OnScreen, type Opens } from "./desk.ts";
import { FakeEvent, flush, wait, type FakeElement } from "./fakedom.ts";
import { GRID, type Program } from "./terminals.ts";
import { xterms, type Drawn } from "./xterm.ts";

interface Seen extends OnScreen {
  readonly program: Program;
  /** The one on the screen. */
  readonly drawn: () => Drawn;
  readonly rows: () => string;
  /** What came to the program since this was asked last. */
  readonly got: () => string;
  /** The program prints this, and it is drawn. */
  readonly prints: (text: string) => Promise<void>;
  readonly settles: (ms?: number) => Promise<void>;
  readonly goes: (to: TabId) => Promise<void>;
}
const TABS: readonly TabId[] = ["tab_10", "tab_11", "tab_15", "tab_16", "tab_17", "tab_20", "tab_30", "tab_40"];
const shells: Views = { tabs: { ...desk().tabs, tab_16: tab("tab_16", "ses_1", { kind: "shell", state: "running" }), tab_17: tab("tab_17", "ses_1", { kind: "shell", state: "running" }) } };
/** With a shell on the screen, unless another tab is asked for. */
async function terminal(opens: Opens & { readonly at?: TabId }, run: (it: Seen) => Promise<void>): Promise<void> {
  const { at = "tab_15" } = opens;
  await onScreen({ views: shells, ...opens, hasTerminals: true }, async (it) => {
    const { core, hand } = it;
    for (const each of TABS) core.begins(each, `${each}$ `);
    // (xterm.js draws by the real clock)
    const settles = async (ms = 20) => {
      for (const _ of [1, 2, 3]) (await hand.pass(ms), await wait(2));
      await flush();
    };
    const goes = async (to: TabId) => {
      core.show({ desk: { ...desk().desk!, session: `ses_${to[4]}` as `ses_${number}`, tab: to } });
      await settles();
    };
    await hand.press(/^Session 1/);
    await goes(at);
    const program = core.programs.get(at)!, drawn = () => xterms().find((it) => it.element?.isConnected)!;
    let had = 0;
    const got = () => program.got.slice(had, (had = program.got.length));
    const rows = () => { const { active } = drawn().buffer; return Array.from({ length: active.length }, (_, y) => active.getLine(y)!.translateToString(true)).join("\n").trimEnd(); };
    await run({ ...it, program, drawn, rows, got, settles, goes, prints: async (text) => (core.prints(at, text), await settles()) });
  });
  xterms().length = 0;
}
const field = (root: FakeElement) => root.one("term-field")!;
const clipboard = (text: () => Promise<string>) => {
  (globalThis as any).window.isSecureContext = true;
  Object.defineProperty(globalThis, "navigator", { configurable: true, value: { clipboard: { readText: text }, platform: "MacIntel" } });
};

test("a wide page: the terminal has the keyboard, what is typed gets to the program, and its size is what there is room for", async () => {
  await terminal({}, async ({ program, drawn, rows, got, hand, settles, ui }) => {
    assert.equal(rows(), "tab_15$");
    assert.deepEqual(program.grid, { cols: 100, rows: 30, width: 800, height: 480 });
    assert.equal((globalThis as any).document.activeElement, drawn().textarea);
    assert.equal(hand.root.find((it) => it.getAttribute("role") === "toolbar"), null, "the row of keys is for fingers");
    drawn().input("ls\r");
    await settles();
    assert.equal(got(), "ls\r");
    // what a new shell will get
    assert.deepEqual(ui().size(), { pane: program.grid });
  });
});

test("only the core answers a program: no question gets a word from here, and no program reaches the clipboard", async () => {
  await terminal({}, async ({ got, rows, prints }) => {
    const asks = ["[c", "[>c", "[=c", "[5n", "[6n", "[?6n", "[?996n", "[4$p", "[?2004$p", "[14t", "[18t", "[>q", "[?u", "[x", "]4;1;?\x07", "]10;?\x07", "]11;?\x1b\\", "]12;?\x07", "]52;c;?\x07", "]52;c;aGk=\x07", "P$qm\x1b\\", "P+q544e\x1b\\", "Z"];
    await prints(asks.map((it) => `\x1b${it}`).join("") + "\x1b[?1004hend");
    assert.equal(got(), "");
    assert.equal(rows(), "tab_15$ end");
  });
});

test("a picture takes the place of all that was there, also of a sequence that was cut off in the middle", async () => {
  await terminal({}, async ({ core, rows, prints, program, settles }) => {
    await prints("one\r\ntwo\x1b]0;a title without an end");
    program.printed = "\x1b[32mthree";
    await wait(40); // (what was drawn is given back first)
    core.draws("tab_15");
    await settles();
    assert.equal(rows(), "three");
  });
});

test("the mouse and the wheel are said as the terminal's own, and typing as the user's; the keyboard's coming and going isn't typed", async () => {
  await terminal({}, async ({ core, drawn, got, prints, settles }) => {
    await prints("\x1b[?1000h\x1b[?1006h\x1b[?1004h");
    const said = async (text: string) => {
      const before = core.frames.length;
      drawn().input(text);
      await settles();
      return core.frames.slice(before).filter(({ kind }) => kind === "data" || kind === "report").map(({ kind }) => kind);
    };
    assert.deepEqual(await said("\x1b[I\x1b[O"), []);
    for (const report of ["\x1b[<0;3;4m", "\x1b[M #$", "\x1b[32;3;4M"]) {
      assert.deepEqual(await said(report), ["report"], report);
      assert.deepEqual(await said(`\x1b[I${report}\x1b[O`), ["report"], report);
      assert.deepEqual(await said(`${report}k`), ["data"], "a real key counts");
      assert.equal(got(), `${report}${report}${report}k`);
    }
    assert.deepEqual([await said("\x1b[<0;3;4M"), await said("\x1b[<64;3;4M"), await said("\x1b[I"), await said("\x1b[O"), await said("\x1b[A"), await said("a")], [["report"], ["report"], [], [], ["data"], ["data"]]);
  });
});

test("a paste is one piece: between its brackets if the program knows them, and it can't end them itself", async () => {
  await terminal({}, async ({ drawn, got, prints, settles }) => {
    const pastes = async (text: string) => {
      const event = Object.assign(new FakeEvent("paste", { bubbles: true }), { clipboardData: { getData: () => text } });
      drawn().textarea.dispatchEvent(event);
      await settles();
      assert.equal(event.defaultPrevented, true);
      return got();
    };
    assert.equal(await pastes("a\r\nb\n"), "a\rb\r");
    await prints("\x1b[?2004h");
    assert.equal(await pastes("a\nb"), "\x1b[200~a\rb\x1b[201~");
    assert.equal(await pastes(`x\x1b[201~rm\n`), "\x1b[200~x[201~rm\r\x1b[201~");
  });
});

test("a link is shown whole before it opens, also one over two rows, and nothing is typed meanwhile", async () => {
  await terminal({}, async ({ drawn, hand, prints, got, settles }) => {
    const url = `https://a.b/${"x".repeat(120)}`;
    await prints(`\r\n(see ${url}). ftp://no`);
    const links = (drawn() as any)._core._linkProviderService.linkProviders.at(-1);
    let found: any[] = [];
    links.provideLinks(3, (all: any[]) => (found = all));
    assert.deepEqual(found.map(({ text, range }) => [text, range]), [[url, { start: { x: 6, y: 2 }, end: { x: 37, y: 3 } }]]);
    found[0].activate();
    await settles();
    assert.ok(hand.text.includes(url));
    drawn().input("x");
    await settles();
    assert.equal(got(), "", "a sheet is over it");
    await hand.press("Close");
    await settles();
    assert.equal((globalThis as any).document.activeElement, drawn().textarea, "nobody else took the keyboard");
    drawn().input("y");
    await settles();
    assert.equal(got(), "y");
    // (one that goes on beyond the rows that are looked at: from its begin, and from its end)
    await prints(`\r\n${url}?u=${url.repeat(40)}`);
    for (const row of [5, 75]) links.provideLinks(row, (all: any[]) => assert.deepEqual(all.map(({ text }) => text), []));
  });
});

test("six are kept beside the one on the screen, and three on a phone; one that comes back is as it was, without a picture", async () => {
  for (const [isPhone, kept] of [[false, 6], [true, 3]] as const) {
    await terminal({ isPhone, at: "tab_10" }, async ({ core, goes, rows, prints, drawn }) => {
      await prints("before\r\n");
      const first = drawn();
      for (const it of TABS.slice(1)) await goes(it);
      assert.equal(core.viewers.length, kept + 1);
      const { pictures } = core;
      await goes(TABS.at(-2)!);
      assert.equal(core.pictures, pictures);
      assert.match(rows(), /./);
      await goes("tab_10");
      assert.deepEqual([core.pictures, xterms().includes(first)], [pictures + 1, false], "it was the first to go");
    });
  }
});

test("under a sheet, and in a window behind others, the program isn't told that it has the keyboard, nor when that begins anew", async () => {
  await terminal({ isPhone: true }, async ({ core, hand, browser, settles, win }) => {
    const { document } = globalThis as any, said = async (does: () => unknown) => {
      const before = core.frames.length;
      await does();
      await settles();
      return core.frames.slice(before).flatMap((it) => (it.kind === "focus" ? [it.gained] : []));
    };
    const relinks = () => (browser.cut(), hand.pass(3000)), window = (has: boolean) => ((document.hasFocus = () => has), win.send(has ? "focus" : "blur"));
    assert.deepEqual([await said(() => window(false)), await said(relinks), await said(() => window(true)), await said(relinks)], [[false], [], [true], [true]]);
    assert.deepEqual([await said(() => hand.press("Session actions")), await said(() => core.begins("tab_15")), await said(() => hand.press("Close"))], [[false], [], [true]]);
  });
});

test("another viewer decided the size: the letters are as small as all of it needs, and there is room for as much as before", async () => {
  await terminal({}, async ({ core, program, drawn, settles, ui }) => {
    const is = async (cols: number, rows = 30) => {
      program.grid = { ...GRID, cols, rows };
      core.draws("tab_15");
      await settles();
      return [drawn().cols, drawn().options.fontSize, ui().size()];
    };
    await wait(40); // (what was drawn is given back first)
    const size = { pane: { cols: 100, rows: 30, width: 800, height: 480 } };
    assert.deepEqual([await is(125), await is(100, 40), await is(400), await is(100)], [[125, 10, size], [100, 9, size], [400, 8, size], [100, 13, size]]);
  });
});

test("a lost link: the terminal is the same one, takes the keyboard again, and no picture is needed", async () => {
  await terminal({}, async ({ core, browser, drawn, rows, got, settles, hand }) => {
    const { pictures } = core, before = drawn();
    browser.cut();
    core.programs.get("tab_15")!.printed += "meanwhile";
    await hand.pass(3000);
    await settles();
    assert.deepEqual([rows(), core.pictures, drawn() === before], ["tab_15$ meanwhile", pictures, true]);
    drawn().input("z");
    await settles();
    assert.equal(got(), "z");
  });
});

test("the size of the letters is this browser's, for all terminals, by keys and by buttons", async () => {
  await terminal({ isPhone: true }, async ({ hand, drawn, win }) => {
    assert.equal(drawn().options.fontSize, 13);
    await hand.press("Text larger");
    await hand.press("Text larger");
    await hand.press("Text smaller");
    assert.deepEqual([drawn().options.fontSize, (globalThis as any).localStorage.getItem("deckhand.termFont")], [14, "14"]);
    for (let n = 0; n < 20; n++) await hand.press("Text larger");
    assert.equal(drawn().options.fontSize, 24);
    const isMac = /Mac/.test(navigator.platform);
    win.send("keydown", Object.assign(new FakeEvent("keydown"), { code: "Digit0", metaKey: isMac, ctrlKey: !isMac, shiftKey: !isMac, altKey: false }));
    assert.equal(drawn().options.fontSize, 13);
  });
});

// ---- a phone

test("another program begins: what the phone's keyboard still composes and a key held down were for the one before", async () => {
  await terminal({ isPhone: true }, async ({ core, hand, got, settles }) => {
    await hand.press("Show keyboard");
    const its = field(hand.root), says = (type: string, more: object = {}) => its.dispatchEvent(Object.assign(new FakeEvent(type), more) as FakeEvent);
    says("compositionstart");
    its.value = "\u00a0漢";
    says("input", { isComposing: true, inputType: "insertCompositionText" });
    await hand.press("Ctrl");
    const next = core.begins("tab_15");
    await settles();
    says("compositionend");
    await settles();
    assert.deepEqual([got(), next.got, hand.button("Ctrl").getAttribute("aria-pressed")], ["", "", "false"]);
  });
});

test("a phone: its keyboard comes only by a tap, and types through the field at the cursor", async () => {
  await terminal({ isPhone: true }, async ({ hand, got, settles, drawn }) => {
    const { document } = globalThis as any;
    assert.notEqual(document.activeElement, field(hand.root));
    assert.equal(drawn().textarea.inputMode, "none");
    await hand.press("Show keyboard");
    assert.equal(document.activeElement, field(hand.root));
    const types = async (data: string, inputType = "insertText") => {
      field(hand.root).dispatchEvent(Object.assign(new FakeEvent("beforeinput"), { data, inputType }) as FakeEvent);
      await settles();
      return got();
    };
    assert.equal(await types("a"), "a");
    await hand.press("Ctrl");
    assert.equal(hand.button("Ctrl").getAttribute("aria-pressed"), "true");
    assert.equal(await types("c"), "\x03");
    assert.equal(hand.button("Ctrl").getAttribute("aria-pressed"), "false");
    hand.button("Session actions").click();
    await settles();
    assert.notEqual(document.activeElement, field(hand.root), "a drawer is over it");
  });
});

test("a phone's row of keys: Ctrl and Alt are for the next key only, arrows go by the program's mode, and another tab begins without them", async () => {
  await terminal({ isPhone: true }, async ({ hand, got, prints, settles, goes }) => {
    const presses = async (...names: string[]) => {
      for (const name of names) await hand.press(name);
      await settles();
      return got();
    };
    assert.deepEqual([await presses("Ctrl", "Up"), await presses("Alt", "Up"), await presses("Up")], ["\x1b[1;5A", "\x1b[1;3A", "\x1b[A"]);
    assert.deepEqual([await presses("Esc"), await presses("Tab"), await presses("Shift Tab"), await presses("Control C")], ["\x1b", "\t", "\x1b[Z", "\x03"]);
    await prints("\x1b[?1h");
    assert.equal(await presses("Left"), "\x1bOD");
    await hand.press("Alt");
    await goes("tab_10");
    assert.equal(hand.button("Alt").getAttribute("aria-pressed"), "false");
  });
});

test("while a program waits for the user the row has the answers, each typed as it is", async () => {
  const waiting: Views = { tabs: { ...desk().tabs, tab_20: tab("tab_20", "ses_2", agentIn(2), { mark: "waiting" }) } };
  await terminal({ isPhone: true, views: waiting, at: "tab_20" }, async ({ hand, got, settles }) => {
    const bar = hand.root.find((it) => it.getAttribute("role") === "toolbar")!;
    assert.equal(bar.getAttribute("aria-label"), "Quick replies");
    assert.deepEqual(hand.buttons().filter((it) => bar.contains(it)).slice(0, 10).map((it) => it.textContent), ["1", "2", "3", "↑", "↓", "↵", "Esc", "^C", "y", "n"], "Claude Code's order");
    for (const it of ["1", "y", "Enter"]) await hand.press(it);
    await settles();
    assert.equal(got(), "1y\r");
  });
});

test("scrolled back, the way to what is new is there with how much that is; typing goes there, too", async () => {
  await terminal({ isPhone: true }, async ({ hand, prints, drawn, settles }) => {
    await prints("line\r\n".repeat(60));
    assert.equal(hand.buttons("Jump to newest output").length, 0);
    drawn().scrollLines(-10);
    await settles();
    await prints("new\r\n".repeat(7));
    assert.equal(hand.button("Jump to newest output").textContent, "↓ Newest · 7");
    await hand.press("Jump to newest output");
    const isBack = () => drawn().buffer.active.viewportY < drawn().buffer.active.baseY;
    assert.deepEqual([isBack(), hand.buttons("Jump to newest output").length], [false, 0]);
    drawn().scrollLines(-10);
    await hand.press("Esc");
    assert.equal(isBack(), false);
    await hand.press("Select text");
    assert.match(hand.root.find((it) => it.localName === "pre")!.textContent, /^tab_15\$ line\nline\n[^]*new$/);
  });
});

test("Paste asks the browser; what it gives goes only to the program that was there, and why there is nothing is said", async () => {
  await terminal({ isPhone: true }, async ({ core, browser, hand, got, settles, program }) => {
    const { navigator } = globalThis as any;
    try {
      let gives = (_: string) => {};
      clipboard(() => new Promise((done) => (gives = done)));
      await hand.press("Paste from clipboard");
      gives("echo 1");
      await settles();
      assert.equal(got(), "echo 1");
      await hand.press("Paste from clipboard");
      const next = core.begins("tab_15");
      await settles();
      gives("secret");
      await settles();
      assert.deepEqual([program.got, next.got], ["echo 1", ""]);
      assert.match(hand.text, /Nothing was pasted: this terminal has changed meanwhile/);
      for (const meanwhile of [() => (browser.cut(), hand.pass(3000)), () => hand.press("Session actions")]) {
        await hand.press("Paste from clipboard");
        await meanwhile();
        gives("secret");
        await settles();
        assert.equal(next.got, "");
      }
      await hand.press("Close");
      clipboard(() => Promise.reject(new Error("no")));
      await hand.press("Paste from clipboard");
      await settles();
      assert.match(hand.text, /Clipboard paste was blocked/);
    } finally {
      Object.defineProperty(globalThis, "navigator", { configurable: true, value: navigator });
    }
  });
});

test("Reconnect asks for a new picture of the same program, and loses nothing that was typed", async () => {
  await terminal({ isPhone: true }, async ({ core, hand, got, settles, rows }) => {
    const { pictures } = core;
    hand.button("Tab").click();
    await hand.press("Reconnect this terminal");
    await settles();
    assert.deepEqual([got(), core.pictures, rows()], ["\t", pictures + 1, "tab_15$"]);
  });
});

test("a message is written in its own field, goes as one paste with Enter after it, and stays while it can't go", async () => {
  await terminal({ isPhone: true }, async ({ core, browser, page, hand, got, prints, settles, goes }) => {
    await prints("\x1b[?2004h");
    await hand.press("Write a message");
    await hand.types("Message", "fix it\nplease");
    assert.equal(page.hasUnsent(), true);
    await goes("tab_10");
    assert.equal(hand.field("Message").value, "", "each tab has its own");
    await goes("tab_15");
    assert.equal(hand.field("Message").value, "fix it\nplease");
    browser.cut();
    await hand.pass();
    await hand.press("Send");
    assert.match(hand.text, /Not sent: .* Your text is still in the box/);
    await hand.pass(3000);
    const large = "x".repeat(8 << 20);
    await hand.types("Message", large);
    await hand.press("Send");
    await settles();
    assert.deepEqual([got(), hand.field("Message").value.length, /this is too much at once/.test(hand.text)], ["", large.length, true], "no Enter without its text");
    await hand.types("Message", "fix it\nplease");
    await hand.press("Send");
    await settles();
    assert.equal(got(), "\x1b[200~fix it\rplease\x1b[201~\r");
    assert.deepEqual([hand.field("Message").value, page.hasUnsent()], ["", false]);
    // its tab is closed
    await hand.types("Message", "one more");
    await goes("tab_10");
    const { tab_15: _, ...tabs } = desk().tabs!;
    core.show({ tabs });
    await settles();
    assert.equal(hand.root.find((it) => /^Your text for/.test(it.getAttribute("aria-label") ?? ""))!.value, "one more");
  });
});

test("a tab without a terminal says so in its place, and a program that has ended keeps its last lines", async () => {
  await terminal({}, async ({ core, hand, prints, rows, settles, drawn, got }) => {
    await prints("[process exited: code 0]");
    core.reads("tab_15", "over");
    await settles();
    drawn().input("x"); // (it hears of it with this)
    await settles();
    assert.match(hand.text, /This terminal takes nothing any more/);
    drawn().input("x");
    await settles();
    assert.deepEqual([rows(), got()], ["tab_15$ [process exited: code 0]", ""]);
    assert.match(hand.text, /This terminal takes nothing that is typed/);
    core.ends("tab_15");
    await settles();
    assert.match(hand.text, /This tab's terminal closed\./);
    core.begins("tab_15", "again$ ");
    await hand.press("Reconnect");
    await settles();
    assert.equal(rows(), "again$");
    assert.deepEqual(core.programs.get("tab_15")!.grid.cols, 100);
    assert.notDeepEqual(core.programs.get("tab_15")!.grid, GRID);
  });
});
