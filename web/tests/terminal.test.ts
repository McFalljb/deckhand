// The terminals of the new page, against a core that does with them what the real one does (tests/terminals.ts): what is drawn, what
// comes to the program, and what the user hears of what didn't. Here with a screen that only keeps the text; what xterm.js makes of
// it and the keys are in terminal_page.test.ts.

import assert from "node:assert/strict";
import { test } from "node:test";
import fc from "fast-check";
import { Core } from "../src/net/core.ts";
import type { Grid, TabId, Views } from "../src/net/protocol.ts";
import type { Draws, Terminal } from "../src/page/terminal/terminal.ts";
import { Terminals } from "../src/page/terminal/terminals.ts";
import type { Browser } from "./browser.ts";
import { keyed, tab } from "./desk.ts";
import { seeded } from "./seeds.ts";
import { GRID, TerminalsCore, type Program } from "./terminals.ts";

const encoder = new TextEncoder(), decoder = new TextDecoder();
const TABS = ["tab_1", "tab_2", "tab_3"] as const satisfies TabId[];
const shells = (tabs: readonly TabId[] = TABS): Views => ({ tabs: keyed("tab", tabs.map((it) => tab(it, "ses_1", { kind: "shell", state: "running" }))) }) as Views;

/** It draws when the test lets it. */
class Paper implements Draws {
  text = "";
  size: Grid = GRID;
  ends = 0;
  place: Grid | null = GRID;
  isSlow = false;
  private waits: (() => void)[] = [];
  private readonly reads = new TextDecoder();
  private does(what: () => void): void {
    this.waits.push(what);
    if (!this.isSlow) this.draws();
  }
  draws(most = Infinity): void {
    for (const what of this.waits.splice(0, most)) what();
  }
  shows = (grid: Grid, picture: Uint8Array, drawn: () => void) => this.does(() => (([this.text, this.size] = [decoder.decode(picture), grid]), drawn()));
  prints = (bytes: Uint8Array, drawn: () => void) => this.does(() => ((this.text += this.reads.decode(bytes, { stream: true })), drawn()));
  sizes = (grid: Grid) => this.does(() => void (this.size = grid));
  goesDown = () => this.does(() => void this.ends++);
  toEnd = () => void this.ends++;
  room = () => this.place;
  lacksRun = () => {};
  dispose = () => {};
}
interface Stage {
  readonly core: TerminalsCore;
  readonly browser: Browser;
  readonly page: Core;
  readonly terminals: Terminals<Paper>;
  /** What the page told the user by itself, and what the core did. */
  readonly said: string[];
  readonly toasts: string[];
  /** This tab comes to the screen, in the place of the one before. */
  looks(at: TabId): Terminal<Paper>;
  types(text: string): void;
  frames(kind: string): unknown[];
}
async function stage(run: (it: Stage) => Promise<void>, { kept = 6, tabs = TABS as readonly TabId[] } = {}): Promise<void> {
  const core = new TerminalsCore({ views: shells(tabs) }), browser = core.browser(), page = new Core(browser), said: string[] = [], toasts: string[] = [];
  page.hear("toast", ({ text }) => toasts.push(text));
  tabs.forEach((it) => core.begins(it));
  page.start();
  await core.clock.pass(20);
  const terminals = new Terminals<Paper>(page, { says: (words) => said.push(words), after: (ms, then) => void core.clock.after(ms, then) }, () => kept, () => new Paper());
  let shown: Terminal<Paper> | null = null;
  const looks = (at: TabId) => {
    if (shown) (shown.looked(false), terminals.hides(shown));
    terminals.shows((shown = terminals.of(at)));
    shown.looked(true);
    return shown;
  };
  await run({ core, browser, page, terminals, said, toasts, looks, types: (text) => shown!.types(encoder.encode(text)), frames: (kind) => core.frames.filter((it) => it.kind === kind) });
  page.dispose();
  core.check();
}
/** The link is lost, and is there again. */
const relinks = async ({ core, browser }: Stage) => {
  browser.cut();
  await core.clock.pass(3000);
};

// ---- what is shown

test("a terminal says how large its place is and that it has the keyboard, and gives back what is drawn, not what came", async () => {
  await stage(async ({ core, looks, frames, ...it }) => {
    const one = looks("tab_1");
    await core.clock.pass(50);
    assert.equal(one.screen.text, "P1:");
    assert.deepEqual([frames("resize"), frames("focus")].map((all) => all.length), [1, 1]);
    one.screen.isSlow = true;
    core.prints("tab_1", "x".repeat(40_000));
    await core.clock.pass(200);
    assert.deepEqual(frames("credit"), [], "nothing is drawn yet");
    one.screen.draws(33);
    await core.clock.pass(5);
    assert.deepEqual(frames("credit").map((it: any) => it.bytes), [33_000], "32 KiB at once");
    one.screen.draws();
    await core.clock.pass(10);
    assert.equal(frames("credit").length, 1);
    await core.clock.pass(20);
    assert.deepEqual(frames("credit").map((it: any) => it.bytes), [33_000, 7_000], "and the rest 25 ms later");
    assert.equal(one.screen.text.length, 40_003);
    core.scrolls("tab_1");
    await core.clock.pass(5);
    one.screen.draws();
    assert.equal(one.screen.ends, 1, "Deckhand typed there for somebody");
    assert.deepEqual(it.said, []);
  });
});

test("one that isn't looked at takes output and says nothing; the one unseen longest goes, and a new link makes no other terminal", async () => {
  await stage(async (it) => {
    const { core, looks, terminals, frames } = it;
    const [one] = [looks("tab_1"), looks("tab_2")];
    await core.clock.pass(50);
    const before = core.frames.length;
    core.prints("tab_1", "more");
    one.screen.place = { ...GRID, cols: 40 };
    one.resized();
    await core.clock.pass(300);
    assert.equal(one.screen.text, "P1:more");
    assert.deepEqual(core.frames.slice(before).map(({ kind }) => kind), ["credit"]);
    const pictures = core.pictures;
    await relinks(it);
    core.prints("tab_1", "!");
    await core.clock.pass(50);
    assert.equal(terminals.of("tab_1"), one);
    assert.deepEqual([one.screen.text, core.pictures], ["P1:more!", pictures], "it had all that is before");
    looks("tab_3");
    assert.deepEqual([...terminals.all.keys()], ["tab_2", "tab_3"]);
    await core.clock.pass(50);
    assert.deepEqual(core.heard.filter((it) => it.type === "terminal.detach"), [{ type: "terminal.detach", tab: "tab_1" }]);
    assert.deepEqual(core.viewers.map((it) => it.tab).sort(), ["tab_2", "tab_3"]);
    assert.ok(frames("focus").length > 0);
  }, { kept: 1 });
});

test("its size is said once it has settled, and only when it is another one; before there are letters it is asked for again", async () => {
  await stage(async ({ core, looks, frames, terminals }) => {
    const one = looks("tab_1"), cols = () => frames("resize").map((it: any) => it.grid.cols);
    one.screen.place = null;
    assert.equal(terminals.gridOf("tab_1"), null);
    await core.clock.pass(150);
    assert.deepEqual(cols(), []);
    one.screen.place = { ...GRID, cols: 90 };
    await core.clock.pass(150);
    assert.deepEqual(cols(), [90]);
    for (const wide of [91, 92, 93]) {
      one.screen.place = { ...GRID, cols: wide };
      one.resized();
      await core.clock.pass(50);
    }
    await core.clock.pass(200);
    one.resized();
    await core.clock.pass(200);
    assert.deepEqual([cols(), one.screen.size.cols, terminals.gridOf("tab_3")?.cols], [[90, 93], 93, 93]);
  });
});

test("where output is missing it is asked for anew, three times, and then the user hears of it", async () => {
  await stage(async (it) => {
    const { core, looks } = it, one = looks("tab_1");
    await core.clock.pass(50);
    core.skips("tab_1", 0);
    core.prints("tab_1", "abc");
    core.viewers[0].at = 0; // (three bytes come twice)
    core.prints("tab_1", "def");
    await core.clock.pass(100);
    assert.deepEqual([one.screen.text, one.state.getState().is], ["P1:abcdef", "on"]);
    // from now on each channel is closed as soon as it is there
    const asked = core.attaches;
    const closes = async () => {
      core.viewers.forEach(({ wire, channel }) => wire.reply({ bytes: closed(channel) }, true));
      await core.clock.pass(20);
    };
    for (let n = 0; n < 6; n++) await closes();
    assert.equal(core.attaches - asked, 3);
    assert.deepEqual(one.state.getState(), { is: "gone", why: "Some of this terminal's output didn't get here." });
    const { pictures } = core;
    one.again();
    await core.clock.pass(50);
    assert.deepEqual([one.state.getState().is, core.pictures], ["on", pictures + 1], "the user asked for a picture");
  });
});
const closed = (channel: number) => {
  const bytes = new Uint8Array(9);
  new DataView(bytes.buffer).setUint32(0, channel, true);
  bytes[4] = 5;
  return bytes;
};

test("while the views have to come whole again a terminal goes on: what is drawn is given back, and a new one is asked for", async () => {
  await stage(async ({ core, browser, page, looks }) => {
    const one = looks("tab_1");
    await core.clock.pass(50);
    core.credit = 1;
    one.screen.isSlow = true;
    core.prints("tab_1", "x");
    await core.clock.pass(10);
    browser.loses("view.delta");
    for (const tabs of [TABS.slice(0, 2), TABS]) core.show(shells(tabs));
    await core.clock.pass(2);
    assert.equal(page.shown.getState().link.is, "away");
    browser.holds("everything");
    one.screen.isSlow = false;
    one.screen.draws();
    const two = looks("tab_2");
    await core.clock.pass(30);
    core.draws("tab_1");
    core.prints("tab_1", "!");
    browser.holds("nothing");
    await core.clock.pass(200);
    assert.deepEqual([page.shown.getState().link.is, browser.wires.length], ["live", 1]);
    assert.deepEqual([one.screen.text, two.screen.text], ["P1:x!", "P2:"]);
  });
});

test("a tab without a terminal says so, and has one as soon as something runs there; a tab that is closed takes its own along", async () => {
  await stage(async ({ core, looks, terminals, said }) => {
    const one = looks("tab_1");
    await core.clock.pass(50);
    core.ends("tab_1");
    await core.clock.pass(50);
    assert.deepEqual(one.state.getState(), { is: "gone", why: "This tab's terminal closed." });
    const { attaches } = core;
    core.show({ tabs: { ...shells().tabs, tab_1: tab("tab_1", "ses_1", { kind: "shell", state: "running" }, { title: "Other" }) } });
    await core.clock.pass(50);
    assert.equal(core.attaches, attaches, "only its name is another");
    core.show({ tabs: { ...shells().tabs, tab_1: tab("tab_1", "ses_1", { kind: "shell", state: "exited" }) } });
    await core.clock.pass(50);
    assert.deepEqual([core.attaches - attaches, one.state.getState()], [1, { is: "gone", why: "No terminal for this tab yet." }]);
    core.begins("tab_1");
    core.show(shells());
    await core.clock.pass(50);
    assert.deepEqual([one.screen.text, one.state.getState().is], ["P4:", "on"]);
    // the next one runs before this one is gone
    for (const state of ["exited", "running"] as const) core.show({ tabs: { ...shells().tabs, tab_1: tab("tab_1", "ses_1", { kind: "shell", state }) } });
    await core.clock.pass(20);
    core.ends("tab_1");
    core.begins("tab_1");
    await core.clock.pass(50);
    assert.deepEqual([one.screen.text, one.state.getState().is], ["P5:", "on"]);
    core.show(shells(["tab_2", "tab_3"]));
    await core.clock.pass(50);
    assert.deepEqual([terminals.all.size, core.viewers.length, said], [0, 0, []]);
  });
});

// ---- where typed text goes

test("what the core never heard of goes once more, what it took doesn't, and the page isn't loaded anew meanwhile", async () => {
  await stage(async (it) => {
    const { core, browser, page, types, looks, said } = it;
    looks("tab_1");
    await core.clock.pass(50);
    types("a");
    await core.clock.pass(10);
    assert.equal(page.hasUnsent(), false);
    types("b");
    await core.clock.pass(1); // (it is there, and its credit is on its way)
    types("c");
    assert.equal(page.hasUnsent(), true);
    browser.cut();
    await core.clock.pass(3000);
    assert.deepEqual([core.programs.get("tab_1")!.got, page.hasUnsent(), said], ["abc", false, []]);
  });
});

test("what goes once more is what it was, at its place among the bytes; and what a terminal says by itself waits only behind so much", async () => {
  await stage(async (it) => {
    const { core, browser, looks, types, page, toasts } = it, one = looks("tab_1"), kinds = (from: number) => core.frames.slice(from).flatMap((it) => (it.kind === "data" || it.kind === "report" ? [[it.kind, it.offset, it.bytes.length]] : []));
    await core.clock.pass(50);
    types("é");
    await core.clock.pass(20);
    assert.equal(page.hasUnsent(), false);
    const { attaches } = core;
    for (const text of ["é", "!"]) core.prints("tab_1", text);
    await core.clock.pass(100);
    assert.deepEqual([one.screen.text, core.attaches, toasts], ["P1:é!", attaches, []]);
    browser.stall(1000);
    one.reports(encoder.encode("\x1b[A"));
    for (const text of ["b", "p".repeat(65_536)]) types(text);
    one.reports(encoder.encode("\x1b[B"));
    const before = core.frames.length;
    await relinks(it);
    assert.deepEqual(kinds(before), [["report", 2, 3], ["data", 5, 1], ["data", 6, 65_536]]);
    assert.ok(core.programs.get("tab_1")!.got.startsWith("é\x1b[Abpp"));
  });
});

test("another program gets no key that was meant for the one before, and the user hears of it", async () => {
  await stage(async ({ core, browser, types, looks, said }) => {
    const one = looks("tab_1"), first = core.programs.get("tab_1")!;
    await core.clock.pass(50);
    browser.stall(1000);
    types("rm -r build\r");
    const second = core.begins("tab_1");
    one.screen.isSlow = true;
    await core.clock.pass(50);
    types("y"); // (the old picture is still there)
    one.screen.draws();
    assert.equal(one.screen.text, "P4:");
    types("ls\r");
    await core.clock.pass(5000);
    assert.deepEqual([first.got, second.got], ["", "ls\r"]);
    assert.match(said[0], /^Another program runs in this terminal now/);
    assert.match(said[1], /^Nothing was typed/);
    assert.equal(said.length, 2);
  });
});

test("what a program has no room for is never sent again; one that reads no more is typed nothing, and both are said", async () => {
  await stage(async (it) => {
    const { core, types, looks, said, toasts } = it, one = looks("tab_1"), program = core.programs.get("tab_1")!;
    await core.clock.pass(50);
    core.reads("tab_1", "full");
    types("a");
    types("b");
    await core.clock.pass(50);
    core.reads("tab_1", "yes");
    await relinks(it);
    types("c");
    await core.clock.pass(50);
    assert.deepEqual([program.got, toasts.length, said], ["c", 1, []], "the core has the words for that");
    core.reads("tab_1", "over");
    await core.clock.pass(50);
    types("d"); // (it hears of it with this)
    await core.clock.pass(50);
    types("e");
    types("f");
    await core.clock.pass(50);
    assert.equal(program.got, "c");
    assert.deepEqual([one.canType(), said], [false, ["This terminal takes nothing any more. The end of what you typed didn't get there.", "This terminal takes nothing that is typed."]]);
  });
});

test("a large paste goes in pieces, and one that is too large not at all", async () => {
  await stage(async ({ core, types, looks, said, frames }) => {
    looks("tab_1");
    await core.clock.pass(50);
    types("p".repeat(150_000));
    await core.clock.pass(50);
    assert.deepEqual(frames("data").map((it: any) => [it.offset, it.bytes.length]), [[0, 65536], [65536, 65536], [131072, 18928]]);
    assert.equal(core.programs.get("tab_1")!.got.length, 150_000);
    types("p".repeat((8 << 20) + 1));
    await core.clock.pass(50);
    assert.deepEqual([core.programs.get("tab_1")!.got.length, said], [150_000, ["Nothing was typed: this is too much at once for a terminal."]]);
  });
});

test("a terminal whose tab goes, or whose pairing ends, says it if something typed there may be lost", async () => {
  for (const ends of [({ core }: Stage) => core.show(shells(["tab_2"])), ({ page }: Stage) => page.unpaired(), ({ core }: Stage) => core.restart({ store: false })]) {
    await stage(async (it) => {
      it.looks("tab_1");
      await it.core.clock.pass(50);
      it.browser.stall(1000);
      it.types("x");
      ends(it);
      await it.core.clock.pass(3000);
      assert.deepEqual([it.said, it.terminals.all.size], [["This terminal is gone. Not all that you typed last may have got there."], 0]);
    });
  }
});

// ---- any history

type Step = { readonly do: "print" | "type" | "report" | "draw" | "pass" | "look" | "hold"; readonly n: number } | { readonly do: "cut" | "replace" | "skip" | "draw anew" | "scroll" | "full" | "read" | "over" | "slow" | "forget" | "stall" | "resize" | "again"; readonly n: number };
const often = ["print", "type", "type", "report", "draw", "pass", "pass", "look", "hold"] as const;
const seldom = ["cut", "replace", "skip", "draw anew", "scroll", "full", "read", "over", "slow", "forget", "stall", "resize", "again"] as const;
const step: fc.Arbitrary<Step> = fc.record({ do: fc.oneof({ weight: 3, arbitrary: fc.constantFrom(...often) }, { weight: 1, arbitrary: fc.constantFrom(...seldom) }), n: fc.nat(60) });

test("whatever happens: what is drawn is what the program wrote, and the program reads what was typed for it, once, in order, or the user hears of it", async () => {
  const seen = { cut: 0, typed: 0, lost: 0, replaced: 0, pictures: 0, wentOn: 0 };
  const history = async (steps: Step[]) => stage(async (it) => {
    const { core, browser, terminals, looks, said, toasts } = it, all = [...core.programs].map(([tab, program]) => ({ tab, program }));
    core.credit = 60;
    let shown = looks("tab_1"), n = 0;
    /** What was typed, with the program that the user saw then, and how much they had heard. */
    const typed: { readonly key: string; readonly to: Program; readonly heard: number; readonly isTold: boolean; readonly isReport: boolean }[] = [];
    const heard = () => said.length + toasts.length;
    /** (Of this tab: what another one shows is no place for its keys.) */
    const shownIn = (its: TabId, text: string) => all.find(({ tab, program }) => tab === its && text.startsWith(`P${program.number}:`))?.program;
    const seenBy = () => shownIn(shown.tab, shown.screen.text)!;
    /** (The core says once that a program doesn't read, and not again until that has taken something.) */
    const isTold = () => !!core.programs.get(shown.tab)!.typists.get(shown.run!)?.wasRefused;
    const isRight = () => {
      for (const [tab, { screen }] of terminals.all) {
        assert.ok(screen.text === "" || shownIn(tab, screen.text)?.printed.startsWith(screen.text), `${tab} shows ${screen.text}`);
      }
    };
    const does: { readonly [S in Step["do"]]: (n: number) => unknown } = {
      print: (n) => core.prints(shown.tab, `${n % 10}`.repeat(n)),
      type: () => {
        if (!shown.canType()) return;
        const key = `<${++n}>`;
        typed.push({ key, to: seenBy(), heard: heard(), isTold: isTold(), isReport: false });
        shown.types(encoder.encode(key));
      },
      report: () => {
        const key = `(${++n})`;
        if (shown.canType()) typed.push({ key, to: seenBy(), heard: 0, isTold: true, isReport: true });
        shown.reports(encoder.encode(key));
      },
      draw: (n) => shown.screen.draws(n),
      pass: (n) => core.clock.pass(n),
      look: (n: number) => (shown = looks(TABS[n % 3])),
      hold: (n) => browser.holds(n % 2 ? "nothing" : "everything"),
      cut: () => (browser.wires.at(-1)!.isOpen() && seen.cut++, browser.cut()),
      replace: () => (seen.replaced++, all.push({ tab: shown.tab, program: core.begins(shown.tab) })),
      skip: (n) => core.skips(shown.tab, n),
      "draw anew": () => core.draws(shown.tab),
      scroll: () => core.scrolls(shown.tab),
      full: () => core.programs.get(shown.tab)!.reads === "yes" && core.reads(shown.tab, "full"),
      read: () => core.programs.get(shown.tab)!.reads === "full" && core.reads(shown.tab, "yes"),
      over: (n) => n % 4 === 0 && core.reads(shown.tab, "over"),
      slow: () => (shown.screen.isSlow = !shown.screen.isSlow),
      forget: () => (core.forgets(), browser.cut()),
      stall: (n) => browser.stall(n * 5),
      resize: (n) => ((shown.screen.place = { ...GRID, cols: 20 + n }), shown.resized()),
      again: () => shown.again(),
    };
    for (const { do: what, n } of steps) {
      await (does[what] as (n: number) => unknown)(n);
      isRight();
    }
    // all that is under way comes to its end
    browser.holds("nothing");
    browser.stall(0);
    for (const tab of core.programs.keys()) core.prints(tab, "."); // (that the last bytes are missing shows with the next)
    for (const { screen } of terminals.all.values()) ((screen.isSlow = false), screen.draws());
    await core.clock.pass(20_000);
    isRight();
    for (const [tab, { screen, state }] of terminals.all) {
      const program = core.programs.get(tab)!;
      if (state.getState().is === "gone") ((terminals.of(tab).again()), await core.clock.pass(2000));
      assert.equal(screen.text, program.printed, `${tab} shows all of it`);
      assert.deepEqual(screen.size, program.grid);
    }
    for (const { program, program: { number, got } } of all) {
      const its: string[] = got.match(/<\d+>|\(\d+\)/g) ?? [], meant = typed.filter(({ to }) => to === program).map(({ key }) => key);
      assert.equal(its.join(""), got, "whole keys, and nothing else");
      assert.deepEqual(its, meant.filter((key) => its.includes(key)), `program ${number} reads only what was meant for it, once and in order`);
    }
    for (const { key, to, heard: before, isTold, isReport } of typed) {
      const isRead = to.got.includes(key);
      seen.typed += Number(isRead);
      seen.lost += Number(!isRead && !isReport);
      assert.ok(isRead || isTold || heard() > before, `${key} is lost, and nobody said so`);
    }
    assert.equal(it.page.hasUnsent(), false);
    seen.pictures += core.pictures;
    seen.wentOn += core.wentOn;
  }, { kept: 1 });
  for (const run of seeded(150)) await fc.assert(fc.asyncProperty(fc.array(step, { minLength: 5, maxLength: 60 }), history), run);
  for (const [what, times] of Object.entries(seen)) assert.ok(times > 5, `${what} happened ${times} times`);
});
