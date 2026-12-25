// Pages that write in one document of the real core, for the tests of src/page/doc. Every letter that a writer types is one
// that nobody else ever types, so at the end each can be counted. Not a test file itself.

import assert from "node:assert/strict";
import { Core } from "../src/net/core.ts";
import { textOf } from "../src/net/frames.ts";
import type { DeviceId, DocId, TabId, TabRow, TabShows, Views } from "../src/net/protocol.ts";
import { Document } from "../src/page/doc/document.ts";
import { Documents } from "../src/page/doc/documents.ts";
import type { Edit } from "../src/page/doc/edits.ts";
import { check } from "../src/page/doc/layers.ts";
import { given, isBorder } from "../src/page/doc/text.ts";
import type { Browser } from "./browser.ts";
import { StandInCore } from "./core.ts";

export const DOC: DocId = "doc_1";
export const TAB: TabId = "tab_1";
export const FILE = "a.txt";
export const tab = (shows: TabShows, id: TabId = TAB): TabRow => ({ tab: id, session: "ses_1", title: "a", mark: "quiet", unseen: false, placement: "host", preview: false, pinned: false, shows });
export const tabs = (...rows: TabRow[]): Views => ({ tabs: Object.fromEntries(rows.map((row) => [row.tab, row])) });
export const shows = { kind: "doc", view: "editor", path: FILE, doc: DOC } as const;

export class Writer {
  readonly browser: Browser;
  readonly page: Core;
  readonly file: Document;
  private readonly leave: () => void;
  /** The letters on both sides of the caret, when the user put it there. */
  private beside: readonly [string | undefined, string | undefined] = [undefined, undefined];
  constructor(core: StandInCore, n: number) {
    this.browser = core.browser();
    this.browser.device = `dev_${n}` as DeviceId;
    this.page = new Core(this.browser);
    this.file = Documents.get(this.page).open(DOC, TAB);
    this.leave = this.file.enters(TAB, true);
    this.page.start();
  }
  get state() {
    return this.file.state.getState();
  }
  get text(): string {
    return this.state.layers?.text ?? "";
  }
  get caret(): number {
    return this.state.selection.to;
  }
  goes(to: number): void {
    while (!isBorder(this.text, to)) to--;
    this.file.selects({ from: to, to });
    this.looks();
  }
  /** At the caret. `erase`: so many letters before it go. */
  types(insert: string, erase = 0): string {
    let at = Math.max(this.caret - erase, 0);
    while (!isBorder(this.text, at)) at--;
    const edit: Edit = { at, delete: this.caret - at, insert };
    const gone = this.text.slice(at, this.caret);
    const to = at + insert.length;
    this.file.types([edit], { from: to, to }, this.browser.now());
    this.looks();
    return gone;
  }
  private looks(): void {
    this.beside = [this.text[this.caret - 1], this.text[this.caret]];
  }
  /** What has to be true at every moment. */
  check(): void {
    if (!this.state.layers) return;
    check(this.state.layers);
    const [before, behind] = this.beside.map((letter) => (letter && isLetter(letter) ? this.text.indexOf(letter) : -1));
    assert.ok(before < this.caret, `the caret left the letter before it: ${this.caret} in ${JSON.stringify(this.text)}`);
    assert.ok(behind < 0 || this.caret <= behind, `the caret left the letter behind it: ${this.caret} in ${JSON.stringify(this.text)}`);
  }
  /** Its editor goes, and with it nothing that was typed. */
  leaves(): void {
    this.leave();
  }
}
const FIRST = 0x4e00;
export const isLetter = (letter: string): boolean => letter.charCodeAt(0) >= FIRST && letter.charCodeAt(0) < 0x9fff;
/** The so-many-th letter. */
export const letter = (n: number): string => String.fromCharCode(FIRST + n);

/** These many pages with this text open. A second tab shows it, too. */
export async function writers(n: number, text: string): Promise<{ core: StandInCore; all: Writer[] }> {
  const core = new StandInCore({ views: tabs(tab(shows), tab({ ...shows, view: "page" }, "tab_2")) });
  core.files([TAB, "tab_2" as const].map((tab) => ({ path: `/home/ada/${FILE}`, text, tab })));
  const all = Array.from({ length: n }, (_, i) => new Writer(core, i + 1));
  await core.clock.pass(50);
  for (const it of all) assert.equal(given(it.text), text);
  return { core, all };
}
/** The text as the core has it: somebody else opens it. */
export async function textAt(core: StandInCore): Promise<string> {
  const browser = core.browser();
  browser.device = "dev_9";
  const page = new Core(browser, ["docs"]);
  page.start();
  await core.clock.pass(20);
  const opening = page.run("doc.open", { target: { kind: "tab", tab: TAB } });
  await core.clock.pass(20);
  const opened = await opening;
  assert.ok(opened.end === "ok", JSON.stringify(opened));
  const payload = await page.payload(opened.reply.text);
  assert.ok(payload.end === "whole");
  page.dispose();
  return textOf(payload.bytes);
}
