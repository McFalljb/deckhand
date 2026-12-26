// A document as the user sees it (src/page/doc/Document.tsx): the editor, the page to read, and what is asked when a file, a
// link or an edit went another way. Typing goes to the core's real documents; what a disk has is each test's.

import assert from "node:assert/strict";
import { test } from "node:test";
import type { Commands, DocId, DocOpenReply, DocRow, TabShows, Views } from "../src/net/protocol.ts";
import { connected, large, LATER, refuse, type StandInCore } from "./core.ts";
import { FakeEvent, flush, loadBundle, withDom, type Bundle, type FakeElement } from "./fakedom.ts";
import { DOC, FILE, shows, TAB, tab, tabs, textAt, Writer, writers } from "./writers.ts";

const bundle = () => loadBundle(`export { Document, FileToRead, Unsent } from "../page/doc/Document.tsx";\nexport { Documents } from "../page/doc/documents.ts";`);
const mod = /Mac|iPhone|iPad/.test(globalThis.navigator?.platform ?? "") ? { metaKey: true } : { ctrlKey: true };
const isButton = (it: FakeElement) => it.localName === "button";
const names = (root: FakeElement) => root.findAll(isButton).map((it) => it.textContent.trim());

interface Screen {
  readonly root: FakeElement;
  readonly b: Bundle;
  readonly draw: (more?: object) => Promise<void>;
  readonly area: () => FakeElement;
  /** Time goes on, and all is drawn. */
  readonly pass: (ms?: number) => Promise<void>;
  /** The user has the field as this now, with the caret there. */
  readonly types: (value: string, caret?: number) => Promise<void>;
  readonly key: (key: string, shiftKey?: boolean) => Promise<FakeEvent>;
  readonly press: (name: string) => Promise<void>;
}
async function onScreen(core: StandInCore, page: object, run: (screen: Screen) => Promise<void>): Promise<void> {
  const b = await bundle();
  await withDom(b, async ({ root }) => {
    const draw = async (more: object = {}) => (b.render(b.h(b.Document, { core: page, tab: TAB, doc: DOC, isPhone: false, ...more }), root as unknown as Element), await flush());
    const area = () => root.one("ed-code")!;
    const pass = async (ms = 20) => (await flush(), await core.clock.pass(ms), await flush(), await flush());
    await draw();
    await pass();
    await run({
      root, b, draw, area, pass,
      types: async (value, caret = value.length) => {
        area().value = value;
        area().setSelectionRange(caret, caret);
        area().dispatchEvent(new FakeEvent("input", { bubbles: true }));
        await flush();
      },
      key: async (key, shiftKey = false) => {
        const event = new FakeEvent("keydown", { key, shiftKey, ...mod, bubbles: true });
        area().dispatchEvent(event);
        await pass();
        return event;
      },
      press: async (name) => {
        const button = root.button(name);
        assert.ok(button && !button.disabled, `no button ${name} in ${JSON.stringify(names(root))}`);
        button.click();
        await pass();
      },
    });
  });
}
/** One page with this file of the core's own on its screen, and a second writer in it. */
async function editing(text: string, run: (screen: Screen & { readonly core: StandInCore; readonly page: Writer["page"]; readonly browser: Writer["browser"]; readonly other: Writer }) => Promise<void>): Promise<void> {
  const { core, all: [first, other] } = await writers(2, text);
  first.leaves();
  await core.clock.pass(20);
  await onScreen(core, first.page, (screen) => run({ ...screen, core, page: first.page, browser: first.browser, other }));
  core.check();
}
const ROW: DocRow = { doc: DOC, path: FILE, rev: 1, saved: 1, disk: "same", line_end: "lf", readonly: false, tabs: [TAB], recovery: "kept" };
const row = (more: Partial<DocRow> = {}): Views => ({ docs: { [DOC]: { ...ROW, ...more } } });
/** One page, and a core that does what the test says. */
async function madeUp({ text = "ab\n", views = {}, tabShows = shows, opens = {} }: { text?: string; views?: Views; tabShows?: TabShows; opens?: Partial<DocOpenReply> }, run: (screen: Screen & Awaited<ReturnType<typeof connected>>) => Promise<void>): Promise<void> {
  const rig = await connected({ views: { ...tabs(tab(tabShows)), ...row(), ...views } });
  rig.core.on("doc.open", () => ({ doc: DOC, rev: 1, line_end: "lf", readonly: false, serial: "5", oldest_base: 0, saved: 1, ...opens, text: large(text) }));
  await onScreen(rig.core, rig.page, (screen) => run({ ...screen, ...rig }));
  rig.core.check();
}
const sent = <C extends keyof Commands>(core: StandInCore, type: C) => core.did.flatMap(({ command: { type: is, ...args } }) => (is === type ? [args as unknown as Commands[C]["arguments"]] : []));

test("what is typed is there at once, goes to the core, and what others write comes in without moving the caret from its text", async () => {
  await editing("alpha\nbeta\ngamma", async ({ root, area, pass, types, core, other }) => {
    assert.deepEqual([area().value, area().getAttribute("aria-label"), area().readOnly], ["alpha\nbeta\ngamma", FILE, false]);
    assert.deepEqual(root.all("ed-ln").map((it) => it.textContent), ["1", "2", "3"]);
    assert.equal(root.one("ed-dirty"), null);
    assert.equal(root.button("Save")!.disabled, true, "there is nothing to save");
    await types("alpha\nbeXta\ngamma", 9);
    assert.ok(root.one("ed-dirty"), "at once");
    assert.match(root.one("ed-editor-status")!.textContent, /^Ln 2, Col 4 · LF · .*UTF-8$/);
    other.goes(0);
    other.types(">> \n");
    await pass();
    assert.equal(area().value, ">> \nalpha\nbeXta\ngamma");
    assert.deepEqual([area().selectionStart, area().selectionEnd], [13, 13]);
    assert.equal(root.all("ed-ln").length, 4);
    assert.equal(other.text, area().value);
    // an undo is of what this page wrote
    area().dispatchEvent(new FakeEvent("keydown", { key: "z", ...mod, bubbles: true }));
    await pass();
    assert.equal(area().value, ">> \nalpha\nbeta\ngamma");
    area().dispatchEvent(new FakeEvent("keydown", { key: "Z", shiftKey: true, ...mod, bubbles: true }));
    await pass();
    assert.equal(await textAt(core), ">> \nalpha\nbeXta\ngamma");
  });
});

test("a file with \\r\\n shows one line end for each, and keeps them all through any edit", async () => {
  await editing("one\r\ntwo👩\r\nthree\r\n", async ({ root, area, pass, types, core }) => {
    assert.equal(area().value, "one\ntwo👩\nthree\n");
    assert.match(root.one("ed-editor-status")!.textContent, /CRLF/);
    const steps: [string, number, string][] = [
      ["one\n\ntwo👩\nthree\n", 4, "one\r\n\r\ntwo👩\r\nthree\r\n"],
      ["one\ntwo👩\nthree\n", 3, "one\r\ntwo👩\r\nthree\r\n"],
      ["onetwo👩\nthree\n", 3, "onetwo👩\r\nthree\r\n"],
      ["onetwo🧔\nthree\n", 8, "onetwo🧔\r\nthree\r\n"],
      ["a\nb\nc\nthree\n", 5, "a\r\nb\r\nc\r\nthree\r\n"],
      ["a\nb\nc\nthree", 11, "a\r\nb\r\nc\r\nthree"],
    ];
    for (const [value, caret, is] of steps) {
      await types(value, caret);
      await pass();
      assert.deepEqual([area().value, area().selectionStart, await textAt(core)], [value, caret, is]);
    }
  });
  // (v1's case: Enter after a `\r` that stands alone is a new line, and doesn't become one line end with it)
  await editing("a\rb", async ({ area, pass, types, core }) => {
    await types("a\n\nb", 3);
    await pass(100);
    assert.deepEqual([area().value, await textAt(core)], ["a\n\nb", "a\n\nb"]);
  });
});

test("what an input method marks isn't sent and isn't disturbed, and is where it belongs when it is done", async () => {
  await editing("one two", async ({ area, pass, types, core, page, other }) => {
    const fires = (type: string) => area().dispatchEvent(new FakeEvent(type));
    area().setSelectionRange(3, 3);
    fires("select");
    fires("compositionstart");
    await types("oneに two", 4);
    await types("oneにほ two", 5);
    other.goes(0);
    other.types("0 ");
    await pass();
    assert.equal(area().value, "oneにほ two", "nobody writes into it meanwhile");
    assert.equal(await textAt(core), "0 one two");
    assert.equal(page.hasUnsent(), true, "and it would be lost with the page");
    await types("one日本 two", 5);
    fires("compositionend");
    await pass();
    assert.deepEqual([area().value, area().selectionStart, await textAt(core), page.hasUnsent()], ["0 one日本 two", 7, "0 one日本 two", false]);
    // one that ends with nothing
    fires("compositionstart");
    await types("0 one日本に two", 8);
    other.types("1");
    await pass();
    await types("0 one日本 two", 7);
    fires("compositionend");
    await pass();
    assert.deepEqual([area().value, area().selectionStart, await textAt(core)], ["0 1one日本 two", 8, "0 1one日本 two"]);
  });
});

test("two things that come from the field before the page is drawn again are each typed once", async () => {
  await editing("ab", async ({ area, pass, core, other }) => {
    const has = (value: string, ...events: string[]) => {
      area().value = value;
      area().setSelectionRange(value.length, value.length);
      events.forEach((type) => area().dispatchEvent(new FakeEvent(type, { bubbles: true })));
    };
    has("abc", "input");
    has("abcd", "input");
    await pass();
    assert.deepEqual([area().value, await textAt(core)], ["abcd", "abcd"]);
    // (some browsers say `input` once more when the input method is done)
    has("abcd", "compositionstart");
    has("abcd日", "input", "compositionend", "input");
    other.goes(0);
    other.types("0");
    has("abcd日本", "input");
    await pass();
    assert.deepEqual([area().value, await textAt(core)], ["0abcd日本", "0abcd日本"]);
  });
});

test("a tab that is left while something of it is on its way has it all when it is shown again", async () => {
  await editing("ab", async ({ root, b, draw, area, pass, types, browser, page, core }) => {
    await types("abc");
    browser.cut();
    b.render(null, root as unknown as Element);
    await flush();
    assert.equal(page.hasUnsent(), true);
    await draw();
    assert.equal(area().value, "abc");
    await types("abcd");
    b.render(null, root as unknown as Element);
    await pass(3000);
    assert.deepEqual([await textAt(core), page.hasUnsent(), b.Documents.get(page).all.getState().length], ["abcd", false, 0]);
  });
});

test("a save writes the revision that is seen; a file that another program changed is only written over by who saw it", async () => {
  await madeUp({}, async ({ root, core, area, pass, types, key, press }) => {
    core.on("doc.edit", ({ base_rev }) => (core.show(row({ rev: base_rev + 1 })), { rev: base_rev + 1, rebased: false }));
    core.on("doc.save", ({ rev }) => (core.show(row({ rev, saved: rev })), { saved: rev, disk: "11".repeat(32) }));
    await types("ab\nx");
    const event = await key("s");
    assert.ok(event.defaultPrevented, "the browser's own dialog stays away");
    assert.deepEqual([sent(core, "doc.save"), root.one("ed-dirty")], [[{ doc: DOC, rev: 2 }], null]);
    await types("ab\nxy");
    await pass();
    // the file is another one: the user looks first
    core.on("doc.save", ({ rev, replacing }) => (replacing ? (core.show(row({ rev, saved: rev })), { saved: rev, disk: "11".repeat(32) }) : (core.show(row({ rev: 3, saved: 2, disk: "changed" })), refuse("conflict", "Another program changed a.txt."))));
    core.on("doc.compare", () => ({ rev: 1, with: "disk", text: large("theirs\nx") }));
    await press("Save");
    core.show(row({ rev: 3, saved: 2, disk: "changed" }));
    await pass();
    assert.match(root.one("ed-editor-error")!.textContent, /Another program changed a.txt/);
    assert.deepEqual(names(root.one("ed-conflict")!), ["Compare", "Reload", "Keep mine"], "not written over by anybody who hasn't seen it");
    await press("Compare");
    const lines = () => root.all("diff-line").map((it) => it.childNodes[2].textContent);
    assert.deepEqual(lines(), ["-theirs", "-x", "+ab", "+xy"]);
    await press("Write mine over it");
    // the hash is of the very text that was shown
    const { createHash } = await import("node:crypto");
    assert.deepEqual(sent(core, "doc.save").at(-1), { doc: DOC, rev: 3, replacing: { kind: "file", hash: createHash("sha256").update("theirs\nx").digest("hex") } });
    assert.deepEqual([root.one("ed-conflict"), root.one("ed-compare"), root.one("ed-editor-error"), area().value], [null, null, null, "ab\nxy"]);
    // one that is gone
    core.show(row({ rev: 3, saved: 3, disk: "missing" }));
    await pass();
    assert.deepEqual(names(root.one("ed-conflict")!), ["Write it again"]);
    await press("Write it again");
    assert.deepEqual(sent(core, "doc.save").at(-1), { doc: DOC, rev: 3, replacing: { kind: "nothing" } });
    // what can't be compared says why
    core.show(row({ rev: 3, saved: 2, disk: "changed" }));
    core.on("doc.compare", () => refuse("not_readable", "This is a binary file."));
    await pass();
    await press("Compare");
    assert.match(root.one("ed-compare")!.textContent, /This is a binary file/);
    assert.equal(root.button("Write mine over it"), null);
    core.on("doc.keep", () => (core.show(row({ rev: 3, saved: undefined })), {}));
    await press("Keep mine");
    assert.deepEqual([root.one("ed-conflict"), sent(core, "doc.keep").length], [null, 1]);
    assert.ok(root.one("ed-dirty"), "no revision is in the file");
  });
});

test("a reload loses only the revision that the user agreed to lose", async () => {
  await madeUp({}, async ({ root, core, area, pass, types, press }) => {
    core.on("doc.edit", ({ base_rev }) => (core.show(row({ rev: base_rev + 1, saved: 1, disk: "changed" })), { rev: base_rev + 1, rebased: false }));
    core.show(row({ disk: "changed" }));
    await pass();
    await types("ab\nx");
    await press("Reload");
    assert.equal(sent(core, "doc.reload").length, 0, "it is asked first");
    assert.match(root.one("ed-reload-confirm")!.textContent, /would be lost/);
    await press("Cancel");
    assert.equal(root.one("ed-reload-confirm"), null);
    // somebody goes on typing after they were asked: the core knows which revision they meant
    await press("Reload");
    await types("ab\nxy");
    core.on("doc.reload", ({ losing }) => (losing === 3 ? LATER : refuse("unsaved_changes", "a.txt has been changed since.")));
    await press("Discard and reload");
    assert.deepEqual([sent(core, "doc.edit").length, area().value], [2, "ab\nxy"]);
    assert.match(root.one("ed-editor-error")!.textContent, /changed since/);
    await press("Reload");
    await press("Discard and reload");
    // (everybody is told of the new text, and then the command is over)
    core.say({ type: "doc.patch", doc: DOC, rev: 4, by: "0", changes: [{ at: 0, delete: 5, insert: "disk" }], saved: 4 });
    core.show(row({ rev: 4, saved: 4 }));
    core.finish(core.running("doc.reload"), { rev: 4 });
    await pass();
    assert.deepEqual([sent(core, "doc.reload"), area().value, root.one("ed-conflict"), root.one("ed-editor-error")], [[{ doc: DOC, losing: 3 }], "disk", null, null]);
    // with nothing to lose nobody is asked
    core.show(row({ rev: 4, saved: 4, disk: "changed" }));
    core.on("doc.reload", () => ({ rev: 4 }));
    await pass();
    await press("Reload");
    assert.deepEqual(sent(core, "doc.reload").at(-1), { doc: DOC });
  });
});

test("nobody can tell whether the last edit arrived: both texts are shown, and the user takes one", async () => {
  await madeUp({}, async ({ root, core, area, pass, types, press }) => {
    core.on("doc.edit", () => LATER);
    await types("ab\nx");
    await pass(5);
    core.on("doc.open", () => ({ doc: DOC, rev: 9, line_end: "lf", readonly: false, serial: "5", oldest_base: 5, text: large("ab\nnew\n") }));
    core.restart();
    await pass(3000);
    assert.equal(root.one("ed-code"), null, "nothing is typed into either");
    assert.deepEqual(root.all("diff-line").filter((it) => it.getAttribute("data-op") !== " ").map((it) => it.childNodes[2].textContent), ["-new", "-", "+x"]);
    core.on("doc.edit", ({ base_rev }) => ({ rev: base_rev + 1, rebased: false }));
    await press("Take mine");
    await pass();
    assert.deepEqual([area().value, sent(core, "doc.edit").at(-1)!.base_rev], ["ab\nx", 9]);
  });
});

test("an edit that isn't taken says why, stays, and goes again when the user says so", async () => {
  await madeUp({}, async ({ root, core, page, area, pass, types, press }) => {
    core.on("doc.edit", () => refuse("no_access", "a.txt can only be read here."));
    await types("ab\nx");
    await pass();
    assert.match(root.one("ed-editor-error")!.textContent, /can only be read here. What you typed is still here/);
    core.on("doc.edit", ({ base_rev }) => ({ rev: base_rev + 1, rebased: false }));
    await press("Try again");
    await pass();
    assert.deepEqual([root.one("ed-editor-error"), area().value, page.hasUnsent()], [null, "ab\nx", false]);
  });
});

test("a control is there only if this browser may do it", async () => {
  const only = (...can: string[]): Views => ({ actions: { can } }) as Views;
  await madeUp({ views: only("doc.open") }, async ({ root, core, area, key }) => {
    assert.equal(area().readOnly, true);
    assert.match(root.one("ed-editor-bar")!.textContent, /Read only/);
    assert.deepEqual(names(root), ["Wrap", "Find"]);
    await key("s");
    await key("z");
    core.show(row({ rev: 2, saved: 1, disk: "changed" }));
    await key("f");
    assert.deepEqual(names(root.one("ed-conflict")!), []);
    assert.deepEqual([...new Set(core.did.map((it) => it.command.type))], ["doc.open"]);
  });
  await madeUp({ views: only() }, async ({ root, core }) => {
    assert.match(root.textContent, /This browser may not do that/);
    assert.equal(core.did.length, 0);
  });
  await madeUp({ views: row({ readonly: true }) }, async ({ root, area }) => {
    assert.equal(area().readOnly, true);
    assert.equal(root.button("Save"), null);
  });
});

test("while the link is away typing goes on, and nothing else is offered", async () => {
  await madeUp({}, async ({ root, core, browser, area, pass, types, key }) => {
    core.on("doc.edit", ({ base_rev }) => (core.show(row({ rev: base_rev + 1 })), { rev: base_rev + 1, rebased: false }));
    core.isDown = true;
    browser.cut();
    await pass(5);
    await types("ab\nx");
    assert.equal(area().readOnly, false);
    assert.equal(root.button("Save")!.disabled, true);
    await key("z");
    assert.match(root.one("ed-editor-error")!.textContent, /no link to Deckhand/);
    core.isDown = false;
    await pass(20_000);
    assert.deepEqual([sent(core, "doc.edit").length, sent(core, "doc.undo").length, sent(core, "doc.save").length], [1, 0, 0]);
    assert.equal(root.one("ed-editor-error"), null);
  });
});

test("find goes round, and the palette finds a line, a text and the wrapping in the editor of its tab", async () => {
  const text = Array.from({ length: 300 }, (_, n) => `line ${n + 1}`).join("\n");
  await madeUp({ text }, async ({ root, b, page, area, key, press, pass }) => {
    const docs = b.Documents.get(page), at = () => [area().selectionStart, area().selectionEnd];
    assert.equal(docs.does("tab_2", "find"), false, "never in another tab");
    assert.equal(docs.does(TAB, { line: 301 }), false);
    assert.equal(docs.does(TAB, { line: 250 }), true);
    await pass();
    const from = text.indexOf("line 250");
    assert.deepEqual([at(), (globalThis as any).document.activeElement === area()], [[from, from], true]);
    assert.match(root.one("ed-editor-status")!.textContent, /^Ln 250, Col 1 /);
    assert.ok(area().scrollTop > 4000);
    assert.ok(root.all("ed-ln").some((it) => it.textContent === "250"), "its row is drawn");
    await key("f");
    const field = root.one("ed-find-input")!;
    field.typeIn("line 29");
    await pass();
    assert.match(root.one("ed-find")!.textContent, /11 found/);
    const enter = (shiftKey = false) => (field.dispatchEvent(new FakeEvent("keydown", { key: "Enter", shiftKey, bubbles: true })), at()[0]);
    const all = [29, ...Array.from({ length: 10 }, (_, n) => 290 + n)].map((n) => text.indexOf(`line ${n}\n`) >= 0 ? text.indexOf(`line ${n}\n`) : text.indexOf(`line ${n}`));
    assert.deepEqual([enter(), enter(), enter(true), enter(true), enter()], [all[1], all[2], all[1], all[0], all[1]]);
    await press("Previous");
    await press("Previous");
    assert.equal(at()[0], all[10], "around the beginning");
    await press("Next");
    assert.equal(at()[0], all[0], "around the end");
    field.dispatchEvent(new FakeEvent("keydown", { key: "Escape", bubbles: true }));
    await pass();
    assert.equal(root.one("ed-find"), null);
    assert.equal(docs.does(TAB, "wrap"), true);
    await pass();
    assert.equal(root.one("ed-gutter"), null);
    assert.equal(root.all("ed-wrap-number").length, 300);
    assert.equal(area().getAttribute("wrap"), "soft");
  });
});

test("of a long text only the rows near those in sight are drawn, in their colours", async () => {
  const lines = Array.from({ length: 5000 }, (_, n) => `let x${n} = 1`), text = lines.join("\n");
  await madeUp({ text }, async ({ root, core, area, pass }) => {
    core.say({ type: "doc.syntax", doc: DOC, rev: 1, runs: lines.flatMap((line) => [3 * 16 + 2, (line.length - 2) * 16]).slice(0, -1).concat((lines.at(-1)!.length - 3) * 16) });
    await pass();
    const words = () => root.all("syn-keyword");
    assert.ok(words().length > 30 && words().length <= 200, `${words().length}`);
    assert.ok(words().every((it) => it.textContent === "let"));
    area().scrollTop = 60_000;
    area().dispatchEvent(new FakeEvent("scroll"));
    await pass();
    const drawn = root.all("ed-ln").map((it) => Number(it.textContent));
    assert.ok(drawn.includes(3001) && drawn.length <= 200, `${drawn[0]} to ${drawn.at(-1)}`);
    assert.ok(words().length > 30);
    core.say({ type: "doc.syntax", doc: DOC, rev: 1 });
    await pass();
    assert.equal(words().length, 0);
    assert.match(root.one("ed-editor-status")!.textContent, /Colours off/);
  });
});

test("on a phone and in a page a document is only read, and what others write is there at once", async () => {
  await editing("# Title\n\n[bad](javascript:x) [ok](https://a.b) <b>x</b>\n", async ({ root, draw, pass, other, core }) => {
    await draw({ isPhone: true });
    await pass();
    assert.equal(root.one("ed-code"), null);
    assert.match(root.textContent, /# Title/, "a.txt is no Markdown");
    other.goes(0);
    other.types("new\n");
    await pass();
    assert.match(root.textContent, /new/);
    assert.equal(await textAt(core), other.text);
  });
  await editing("one\ntwo", async ({ root, b, page, pass, other }) => {
    b.render(b.h(b.FileToRead, { core: page, path: other.file.path }), root as unknown as Element);
    other.goes(0);
    other.types("new\n");
    await pass();
    assert.match(root.textContent, /1new2one3two/);
    b.render(b.h(b.FileToRead, { core: page, path: `@${"0".repeat(32)}/none.txt` }), root as unknown as Element);
    await pass();
    assert.match(root.one("ed-editor-error")!.textContent, /There is no .*none.txt/);
  });
  const page = { kind: "doc", view: "page", path: "a.md", doc: DOC } as const;
  await madeUp({ text: `# Title\r\n\r\n[bad](javascript:x) [ok](https://a.b) <b>x</b>\r\n\r\n${"line\r\n".repeat(2500)}`, tabShows: page, views: row({ path: "a.md", line_end: "crlf" }) }, async ({ root, press, core }) => {
    assert.equal(root.find((it) => it.localName === "h2")!.textContent, "Title");
    assert.deepEqual(root.findAll((it) => it.localName === "a").map((it) => [it.getAttribute("href"), it.textContent]), [["https://a.b", "ok"]]);
    assert.equal(root.find((it) => it.localName === "b"), null, "HTML is text");
    assert.equal(sent(core, "doc.open")[0].interactive, false);
    await press("Source");
    const lines = () => root.findAll((it) => it.hasClass("whitespace-pre")).length;
    assert.equal(lines(), 2000);
    await press("Show more of 2505 lines");
    assert.equal(lines(), 2505);
  });
});

test("the pictures of a page come one after the other, and only those that are in sight", async () => {
  const seen = new Map<FakeElement, (isSeen: boolean) => void>(), g = globalThis as any, before = [g.IntersectionObserver, URL.createObjectURL, URL.revokeObjectURL];
  g.IntersectionObserver = class {
    private readonly calls: (all: object[]) => void;
    constructor(calls: (all: object[]) => void) {
      this.calls = calls;
    }
    observe(it: FakeElement) {
      seen.set(it, (isIntersecting) => this.calls([{ isIntersecting }]));
    }
    disconnect() {}
  };
  let there = 0;
  URL.createObjectURL = (it: Blob) => (there++, `blob:${it.type}:${it.size}`);
  URL.revokeObjectURL = () => void there--;
  try {
    const page = { kind: "doc", view: "page", path: "a.md", doc: DOC } as const;
    await madeUp({ text: "![one](1.png) ![two](<2 b.png> \"t\") ![three](3.png)\n\n![four](4.png)", tabShows: page, views: row({ path: "a.md" }) }, async ({ root, b, core, browser, pass }) => {
      const places = [...seen.values()], asked = () => sent(core, "doc.image").map((it) => it.source);
      assert.equal(places.length, 4);
      core.on("doc.image", () => LATER);
      await pass();
      assert.deepEqual(asked(), [], "none is in sight");
      places.slice(0, 3).forEach((it) => it(true));
      await pass();
      assert.deepEqual(asked(), ["1.png"], "one at a time");
      places[1](false); // scrolled past before its turn
      core.finish(core.running("doc.image"), { kind: "png", image: large(new Uint8Array(3)) });
      await pass();
      const pictures = () => root.findAll((it) => it.localName === "img").map((it) => [it.getAttribute("src") ?? (it as any).src, it.getAttribute("alt") ?? (it as any).alt]);
      assert.deepEqual([asked(), pictures()], [["1.png", "3.png"], [["blob:image/png:3", "one"]]]);
      // the link is lost under one: it comes with the next
      browser.cut();
      await pass(3000);
      assert.equal(pictures().length, 1);
      core.finish(core.running("doc.image"), { kind: "gif", image: large(new Uint8Array(5)) });
      core.on("doc.image", ({ source }) => (source === "2 b.png" ? refuse("not_an_image", "This isn't a picture.") : { kind: "gif", image: large(new Uint8Array(5)) }));
      await pass();
      assert.deepEqual(pictures(), [["blob:image/png:3", "one"], ["blob:image/gif:5", "three"]]);
      places[1](true);
      await pass();
      assert.match(root.textContent, /two: This isn't a picture/);
      assert.equal(asked().includes("4.png"), false);
      b.render(null, root as unknown as Element);
      await flush();
      assert.equal(there, 0, "and none is kept when the page is gone");
    });
  } finally {
    [g.IntersectionObserver, URL.createObjectURL, URL.revokeObjectURL] = before;
  }
});

test("a tab that compares shows only that", async () => {
  const diff = { kind: "doc", view: "diff", path: FILE, doc: DOC, compared_with: "head" } as const;
  await connected().then(({ page }) => page.dispose());
  const rig = await connected({ views: { ...tabs(tab(diff)), ...row() } });
  rig.core.on("doc.open", () => ({ doc: DOC, rev: 1, line_end: "lf", readonly: false, serial: "5", oldest_base: 0, text: large("ab\nc\n") }));
  rig.core.on("doc.compare", () => ({ rev: 1, with: "head", text: large("ab\n") }));
  await onScreen(rig.core, rig.page, async ({ root, pass }) => {
    await pass();
    assert.deepEqual(sent(rig.core, "doc.compare"), [{ doc: DOC, with: "head" }]);
    assert.deepEqual(root.all("diff-line").map((it) => it.childNodes[2].textContent), [" ab", "+c", " "]);
    assert.equal(root.one("ed-code"), null);
  });
});

test("text whose tab is gone is shown until the user has what they need of it", async () => {
  await madeUp({}, async ({ root, b, core, page, pass, types }) => {
    await types("ab\nmine");
    for (const command of ["doc.edit", "doc.open"] as const) core.on(command, () => refuse("not_found", "It isn't open."));
    core.show({ ...tabs(), docs: {} });
    b.render(b.h(b.Unsent, { core: page }), root as unknown as Element);
    await pass(100);
    const text = root.find((it) => it.localName === "textarea")!;
    assert.deepEqual([text.value, page.hasUnsent()], ["ab\nmine", true]);
    assert.match(root.textContent, /a\.txt: This document was closed/);
    core.on("doc.close", () => ({ closed: true }));
    root.button("I don't need it")!.click();
    await pass();
    assert.deepEqual([root.textContent, page.hasUnsent()], ["", false]);
  });
});

test("unpairing an editor or reader while mounted completes teardown", async () => {
  for (const isPhone of [false, true]) {
    await madeUp({}, async ({ page, draw, pass, root }) => {
      if (isPhone) await draw({ isPhone: true });
      await pass();
      assert.doesNotThrow(() => page.unpaired());
      assert.equal(page.shown.getState().link.is, "unpaired");
      await flush();
      assert.equal(root.one("ed-code"), null);
      assert.equal(page.hasUnsent(), false);
    });
  }
});

test("an unresolved edit remains accessible after leaving its tab", async () => {
  await madeUp({}, async ({ b, root, core, page, types, pass }) => {
    core.on("doc.edit", () => LATER);
    await types("ab\nmine");
    await pass(5);
    b.render(b.h(b.Unsent, { core: page }), root as unknown as Element);
    await flush();
    core.on("doc.open", () => ({
      doc: DOC, rev: 9, line_end: "lf", readonly: false, serial: "5",
      oldest_base: 5, text: large("ab\ntheirs"),
    }));
    core.restart();
    await pass(3000);
    assert.equal(page.hasUnsent(), true);
    const copy = root.find((it) => it.localName === "textarea");
    assert.ok(copy?.value.includes("mine") || root.textContent.includes("mine"),
      "the user can recover their draft without finding the old tab");
    assert.equal(sent(core, "doc.edit").length, 1);
  });
});

test("marked text stays visible in a coloured editor and never reaches the core", async () => {
  await madeUp({ text: "abc" }, async ({ root, area, core, types, pass }) => {
    core.say({ type: "doc.syntax", doc: DOC, rev: 1, runs: [3 * 16 + 2] });
    await pass();
    assert.ok(root.one("ed-painted"));
    area().dispatchEvent(new FakeEvent("compositionstart"));
    await types("a日bc", 2);
    await pass();
    assert.equal(area().value, "a日bc");
    assert.equal(root.one("ed-painted"), null, "the actual field must be visible");
    assert.equal(sent(core, "doc.edit").length, 0);
    core.on("doc.edit", () => ({ rev: 2, rebased: false }));
    area().dispatchEvent(new FakeEvent("compositionend"));
    await pass();
    assert.equal(sent(core, "doc.edit").length, 1);
  });
});

test("a known patch keeps its actual position during composition in repeated text", async () => {
  await editing("aa", async ({ area, pass, types, other, core }) => {
    area().setSelectionRange(1, 1);
    area().dispatchEvent(new FakeEvent("select"));
    area().dispatchEvent(new FakeEvent("compositionstart"));
    await types("a日a", 2);
    other.goes(0);
    other.types("a");
    await pass();
    assert.equal(area().value, "a日a");
    area().dispatchEvent(new FakeEvent("compositionend"));
    await pass();
    assert.equal(area().value, "aa日a");
    assert.equal(await textAt(core), "aa日a");
    assert.equal(area().selectionStart, 3);
  });
});

test("changing layout during composition does not silently dispose of marked text", async () => {
  await madeUp({ text: "ab" }, async ({ area, draw, page, core, types, pass, root }) => {
    area().dispatchEvent(new FakeEvent("compositionstart"));
    await types("a日b", 2);
    assert.equal(page.hasUnsent(), true);
    await draw({ isPhone: true });
    await pass();
    assert.equal(sent(core, "doc.edit").length, 0, "marked text is not committed");
    assert.equal(page.hasUnsent(), true, "it can still be recovered");
    await draw({ isPhone: false });
    await pass();
    assert.ok(area()?.value.includes("日") || root.textContent.includes("日"));
  });
});

test("changing only the actions view immediately changes what the editor permits", async () => {
  const actions = (...can: string[]): Views => ({ actions: { can } });
  await madeUp({ views: actions("doc.open", "doc.edit", "doc.save") },
    async ({ area, root, core, pass }) => {
      assert.equal(area().readOnly, false);
      assert.ok(root.button("Save"));
      core.show(actions("doc.open"));
      await pass();
      assert.equal(area().readOnly, true);
      assert.equal(root.button("Save"), null);
      core.show(actions("doc.open", "doc.edit", "doc.save"));
      await pass();
      assert.equal(area().readOnly, false);
      assert.ok(root.button("Save"));
    });
});

test("the disk comparison of identical CRLF texts has no inserted or deleted lines", async () => {
  const text = "a\r\nb\r\n";
  await madeUp({ text, views: row({ line_end: "crlf", disk: "changed" }),
    opens: { line_end: "crlf" } }, async ({ root, core, press }) => {
    core.on("doc.compare", () => ({ rev: 1, with: "disk", text: large(text) }));
    await press("Compare");
    assert.ok(root.one("ed-compare"));
    const changed = root.all("diff-line").filter((it) => it.getAttribute("data-op") !== " ");
    assert.equal(changed.length, 0);
  });
});

test("a comparison cannot authorize writing a different revision than its plus lines", async () => {
  await madeUp({ text: "mine", views: row({ disk: "changed" }) },
    async ({ root, core, press, pass }) => {
      core.on("doc.compare", () => ({ rev: 1, with: "disk", text: large("disk") }));
      core.on("doc.save", ({ rev }) => ({ saved: rev, disk: "11".repeat(32) }));
      await press("Compare");
      assert.match(root.one("ed-compare")!.textContent, /\+mine/);
      core.say({ type: "doc.patch", doc: DOC, rev: 2, by: "9",
        changes: [{ at: 0, delete: 4, insert: "new" }] });
      core.show(row({ disk: "changed", rev: 2 }));
      await pass();
      const write = root.button("Write mine over it");
      const comparison = root.one("ed-compare");
      if (write && !write.disabled && !comparison?.textContent.includes("+new")) {
        write.click();
        await pass();
        assert.equal(sent(core, "doc.save").length, 0,
          "old plus lines do not authorize a new revision");
      }
    });
});

test("an older comparison cannot replace the newer comparison", async () => {
  await madeUp({ text: "mine", views: row({ disk: "changed" }) },
    async ({ root, core, press, pass }) => {
      core.on("doc.compare", () => LATER);
      await press("Compare");
      const first = core.running("doc.compare");
      const another = root.button("Compare");
      if (another && !another.disabled) {
        core.on("doc.compare", () => ({ rev: 1, with: "disk", text: large("newer") }));
        another.click();
        await pass();
      }
      const newer = sent(core, "doc.compare").length === 2;
      core.finish(first, { rev: 1, with: "disk", text: large("older") });
      await pass();
      if (newer) {
        assert.match(root.one("ed-compare")!.textContent, /newer/);
        assert.doesNotMatch(root.one("ed-compare")!.textContent, /older/);
      } else {
        assert.equal(sent(core, "doc.compare").length, 1);
      }
    });
});

test("a loaded picture releases its blob when scrolled away, before unmount", async () => {
  const g = globalThis as any;
  const before = [g.IntersectionObserver, URL.createObjectURL, URL.revokeObjectURL];
  let see!: (visible: boolean) => void;
  let live = 0;
  g.IntersectionObserver = class {
    constructor(callback: (rows: object[]) => void) {
      see = (isIntersecting) => callback([{ isIntersecting }]);
    }
    observe() {}
    disconnect() {}
  };
  URL.createObjectURL = () => (live++, "blob:picture");
  URL.revokeObjectURL = () => { live--; };
  try {
    await madeUp({
      text: "![one](1.png)",
      tabShows: { ...shows, view: "page", path: "a.md" },
      views: row({ path: "a.md" }),
    }, async ({ root, core, pass }) => {
      core.on("doc.image", () => ({ kind: "png", image: large(new Uint8Array(3)) }));
      see(true);
      await pass();
      assert.equal(live, 1);
      assert.ok(root.find((it) => it.localName === "img"));
      see(false);
      await pass();
      assert.equal(live, 0, "the page is still mounted");
      assert.equal(root.find((it) => it.localName === "img"), null);
    });
  } finally {
    [g.IntersectionObserver, URL.createObjectURL, URL.revokeObjectURL] = before;
  }
});

test("Find focuses the existing search field on every shortcut", async () => {
  await madeUp({}, async ({ root, area, key }) => {
    await key("f");
    const field = root.one("ed-find-input")!;
    assert.equal((globalThis as any).document.activeElement, field);
    area().focus();
    await key("f");
    assert.equal((globalThis as any).document.activeElement, field);
  });
});

test("a core that is started anew changes nothing for whoever is typing: the same field, with the caret in its place", async () => {
  await editing("one\ntwo", async ({ root, area, pass, types, core, page, other }) => {
    const field = area(), path = other.file.path;
    field.focus();
    await types("one\ntwo!", 8);
    await pass();
    core.isDown = true;
    core.restart();
    await pass(5);
    await types("one?\ntwo!", 4);
    area().dispatchEvent(new FakeEvent("compositionstart"));
    await types("one?日\ntwo!", 5);
    // (the tab says it first without a document, and then with the one that this page has opened)
    core.show(tabs(tab({ ...shows, path, doc: undefined })));
    core.isDown = false;
    for (let n = 0; n < 40; n++) await pass(100);
    assert.equal(area(), field);
    assert.equal(area().value, "one?日\ntwo!", "and nobody writes into it while something is marked");
    area().dispatchEvent(new FakeEvent("compositionend"));
    await pass();
    const { doc } = Object.values(page.shown.getState().views.docs!)[0]!;
    assert.notEqual(doc, DOC);
    core.show(tabs(tab({ ...shows, path, doc })));
    await pass();
    // (`!` was the core's to keep, and it kept nothing)
    assert.deepEqual([area() === field, area().value, area().selectionStart, await textAt(core)], [true, "one?日\ntwo", 5, "one?日\ntwo"]);
    assert.deepEqual([(globalThis as any).document.activeElement === field, page.hasUnsent(), root.one("ed-editor-error")], [true, false, null]);
  });
});

test("a draft is beside what its tab shows now: the user puts it in there, or gives it up, and until then it is nowhere else", async () => {
  const bare = (doc: DocId): Views => ({ ...tabs(tab({ ...shows, doc })), docs: { [doc]: { ...ROW, doc } } });
  for (const puts of [true, false]) {
    await madeUp({ text: "one\ntwo", views: bare(DOC) }, async ({ root, b, core, page, area, draw, pass, types, press }) => {
      core.isDown = true;
      core.restart();
      await pass(5);
      await types("one mine\ntwo", 8);
      core.on("doc.open", ({ target }) => (target.kind === "doc" && target.doc === DOC ? refuse("not_found", "It isn't open.") : { doc: "doc_2", rev: 5, line_end: "lf", readonly: false, serial: "5", oldest_base: 5, text: large("one\ntwo\nthree") }));
      core.on("doc.edit", ({ base_rev }) => ({ rev: base_rev + 1, rebased: false }));
      core.show(bare("doc_2"));
      core.isDown = false;
      await pass(5000);
      await draw({ doc: "doc_2" });
      await pass();
      const draft = () => root.find((it) => it.getAttribute("aria-label") === "Unsent text of a.txt");
      assert.deepEqual(root.all("ed-code").map((it) => [it.value, it.readOnly]), [["one mine\ntwo", true], ["one\ntwo\nthree", false]]);
      assert.equal(sent(core, "doc.edit").length, 0);
      // the frame says nothing of it while the tab does
      const frame = root.ownerDocument.createElement("div");
      b.render(b.h(b.Unsent, { core: page }), frame as unknown as Element);
      await flush();
      assert.equal(frame.textContent, "");
      await press(puts ? "Put it into this one" : "I don't need it");
      assert.deepEqual([draft(), area().value, sent(core, "doc.edit").length, page.hasUnsent()], [null, puts ? "one mine\ntwo\nthree" : "one\ntwo\nthree", Number(puts), false]);
      b.render(null, frame as unknown as Element);
    });
  }
});

test("what an input method had marked is in the user's text, also if that is one of two by then", async () => {
  await madeUp({ text: "ab" }, async ({ root, core, area, pass, types, press }) => {
    core.on("doc.edit", () => LATER);
    await types("abx");
    await pass(5);
    area().dispatchEvent(new FakeEvent("compositionstart"));
    await types("a日bx", 2);
    core.on("doc.open", () => ({ doc: DOC, rev: 9, line_end: "lf", readonly: false, serial: "5", oldest_base: 5, text: large("other") }));
    core.restart();
    await pass(3000);
    assert.equal(root.one("ed-code"), null);
    core.on("doc.edit", ({ base_rev }) => ({ rev: base_rev + 1, rebased: false }));
    await press("Take mine");
    await pass();
    assert.equal(area().value, "a日bx");
  });
});

test("nobody writes over a file by a comparison that is older than the text, not even before it is drawn again", async () => {
  await madeUp({ text: "mine", views: row({ disk: "changed" }) }, async ({ root, b, core, page, press, pass }) => {
    core.on("doc.compare", () => ({ rev: 1, with: "disk", text: large("disk") }));
    core.on("doc.save", ({ rev }) => ({ saved: rev, disk: "11".repeat(32) }));
    await press("Compare");
    core.on("doc.edit", () => ({ rev: 2, rebased: false }));
    b.Documents.get(page).all.getState()[0].types([{ at: 0, delete: 4, insert: "new" }], { from: 3, to: 3 }, 0);
    root.button("Write mine over it")!.click();
    await pass();
    assert.equal(sent(core, "doc.save").length, 0);
    assert.match(root.one("ed-editor-error")!.textContent, /nothing was written: compare again/);
    await press("Compare");
    assert.match(root.one("ed-compare")!.textContent, /\+new/);
    await press("Write mine over it");
    assert.equal(sent(core, "doc.save")[0].rev, 2);
  });
});

test("a text of very many lines is wrapped without their numbers, and its lines are still found", async () => {
  await madeUp({ text: Array.from({ length: 20_001 }, (_, n) => `${n + 1}`).join("\n") }, async ({ root, area, page, b, press }) => {
    await press("Wrap");
    assert.deepEqual([root.all("ed-wrap-number").length, root.one("ed-painted"), area().getAttribute("wrap")], [0, null, "soft"]);
    assert.equal(b.Documents.get(page).does(TAB, { line: 15_000 }), true);
    assert.equal(area().value.slice(area().selectionStart).split("\n")[0], "15000");
  });
});

test("a comparison cannot authorize a different text while its last edit is travelling", async () => {
  await madeUp({ text: "ab", views: row({ disk: "changed" }) },
    async ({ root, core, press, pass, types }) => {
      core.on("doc.compare", () => ({ rev: 1, with: "disk", text: large("disk") }));
      core.on("doc.edit", () => LATER);
      core.on("doc.save", ({ rev }) => ({ saved: rev, disk: "11".repeat(32) }));
      await types("abx");
      await pass(5);
      await press("Compare");
      assert.match(root.one("ed-compare")!.textContent, /\+abx/);
      const write = root.button("Write mine over it");
      if (write && !write.disabled) await press("Write mine over it");
      core.say({ type: "doc.patch", doc: DOC, rev: 2, by: "9",
        changes: [{ at: 0, delete: 0, insert: "Z" }] });
      await pass(10);
      core.finish(core.running("doc.edit"), { rev: 3, rebased: true });
      await pass(100);
      assert.equal(sent(core, "doc.save").length, 0,
        "the user never agreed to write Zabx over disk");
    });
});

test("a reconnect is not an instruction to commit interrupted marked text", async () => {
  await madeUp({ text: "ab" },
    async ({ area, draw, page, browser, core, types, pass }) => {
      core.on("doc.edit", () => ({ rev: 2, rebased: false }));
      area().dispatchEvent(new FakeEvent("compositionstart"));
      await types("a日b", 2);
      await draw({ isPhone: true });
      await pass();
      assert.equal(sent(core, "doc.edit").length, 0);
      browser.cut();
      await pass(3000);
      assert.equal(page.shown.getState().link.is, "live");
      assert.equal(sent(core, "doc.edit").length, 0);
      assert.equal(page.hasUnsent(), true);
      await draw({ isPhone: false });
      await pass();
      assert.ok(area().value.includes("日"));
    });
});

test("a path reader does not hide the editor's unresolved draft from the frame", async () => {
  await madeUp({ text: "aa" },
    async ({ root, b, page, browser, core, types, pass }) => {
      core.isDown = true;
      browser.cut();
      await pass(5);
      await types("a!a", 2);
      b.render(b.h("div", null,
        b.h(b.FileToRead, { core: page, path: FILE }),
        b.h(b.Unsent, { core: page })),
        root as unknown as Element);
      await flush();
      core.on("doc.open", () => ({
        doc: DOC, rev: 2, line_end: "lf", readonly: false,
        serial: "5", oldest_base: 0, text: large("aaa"),
      }));
      core.isDown = false;
      await pass(20_000);
      assert.equal(page.hasUnsent(), true);
      const copy = root.find((it) => it.localName === "textarea");
      assert.ok(copy?.value.includes("!") || root.textContent.includes("!"),
        "one of the mounted screens must show the unresolved typing");
      assert.equal(sent(core, "doc.edit").length, 0);
    });
});

test("a core that lost its store counts anew: the tab shows the file that has the number now, and what was typed in the other is beside it", async () => {
  await editing("one\ntwo", async ({ root, core, page, pass, types }) => {
    core.restart({ store: false });
    await pass(5);
    await types("one mine\ntwo", 8);
    // (somebody else is there before this page comes back)
    core.files([{ tab: TAB, path: "/home/ada/b.txt", text: "other" }]);
    core.show(tabs(tab({ ...shows, path: "b.txt", doc: undefined })));
    const other = await Writer.on(core, 3);
    await pass(50);
    assert.equal(other.file.doc, DOC);
    core.show(tabs(tab({ ...shows, path: other.file.path })));
    await pass(20_000);
    await pass();
    assert.deepEqual(root.all("ed-code").map((it) => [it.getAttribute("aria-label"), it.value, it.readOnly]), [["Your text of a.txt", "one mine\ntwo", true], ["b.txt", "other", false]]);
    assert.deepEqual([await textAt(core), page.hasUnsent()], ["other", true]);
    // what is typed now goes into the file that is shown
    const field = root.all("ed-code")[1];
    field.value = "other!";
    field.setSelectionRange(6, 6);
    field.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    await pass();
    assert.equal(await textAt(core), "other!");
  });
});

test("a word that wasn't finished when its field went is sent when the user says so, and not before", async () => {
  await madeUp({ text: "ab" }, async ({ root, area, draw, core, browser, types, pass, press }) => {
    core.on("doc.edit", ({ base_rev }) => ({ rev: base_rev + 1, rebased: false }));
    area().dispatchEvent(new FakeEvent("compositionstart"));
    await types("a日b", 2);
    await draw({ isPhone: true });
    await pass();
    browser.cut();
    await pass(3000);
    assert.match(root.one("ed-editor-error")!.textContent, /wasn't finished.*isn't in Deckhand yet/);
    assert.equal(root.button("Try again"), null);
    await press("Send it");
    assert.deepEqual([sent(core, "doc.edit").length, root.one("ed-editor-error")], [1, null]);
  });
});
