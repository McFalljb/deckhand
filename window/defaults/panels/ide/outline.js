// The outline of the file on screen, under the Explorer's files: its symbols, with the one the cursor is
// in marked. The window reads the file itself (`look`, `window/src/look.rs`).

import { Divider, IconButton, RowList, RowListState, Section, Stack } from "deckhand-ui";
import { look, setUi } from "deckhand";
import { store } from "../../lib/store.js";
import { fileTab } from "./model.js";

/** The window takes so many rows at a time (gpui-shell's limit is 1,024 fields). */
const AT_ONCE = 150;
/** It is as high as its rows, up to this many: the files have the rest. */
const SHOWN = 10;
const ROW = 24;

export class Outline {
  /** @param {any} cx one that is good across an `await` @param {(request: any) => Promise<any>} send */
  constructor(cx, send) {
    this.cx = cx;
    this.send = send;
    this.list = RowListState.new("Outline");
    /** The tab whose symbols are listed, and them. */
    this.tab = 0;
    /** @type {{ name: string, line: number, column: number, depth: number }[]} */
    this.symbols = [];
    /** What tells of the file that is followed. @type {{ tab: number, looking: import("deckhand").Looking | null }} */
    this.own = { tab: 0, looking: null };
  }

  /** Keeps to the file `tab`; 0: to none. Until it said what it has, the one before is still listed. */
  async follow(tab) {
    if (tab === this.own.tab) return;
    this.own.looking?.stop();
    const own = { tab, looking: null };
    this.own = own;
    if (!tab) return this.show(0, []);
    try {
      own.looking = look({ type: "symbols", tab });
    } catch {
      return this.show(0, []); // a copy of this panel in the user's folder may not look into files
    }
    for (let said; (said = await own.looking.next()) && this.own === own; ) {
      if (said.symbols) this.show(tab, said.symbols);
      this.list.select(said.at == null ? null : String(said.at));
    }
    // it ended by itself: the window was not up yet, and the next draw asks again
    if (this.own === own) this.own = { tab: 0, looking: null };
  }

  show(tab, symbols) {
    [this.tab, this.symbols] = [tab, symbols];
    const rows = symbols.map(({ name, depth }, i) => ({ id: String(i), label: name, ...(depth > 0 && { depth }) }));
    this.list.set_rows(rows.slice(0, AT_ONCE));
    for (let i = AT_ONCE; i < rows.length; i += AT_ONCE) this.list.append(rows.slice(i, i + AT_ONCE));
    this.cx.notify();
  }

  /** Goes to a symbol; the list keeps the keyboard. */
  open(id) {
    const tab = fileTab(store.getState());
    const to = this.symbols[Number(id)];
    if (!to || tab?.id !== this.tab) return;
    void this.send(tab.kind === "markdown" ? { type: "markdown_scroll", tab_id: tab.id, line: to.line } : { type: "goto", tab_id: tab.id, line: to.line, col: to.column });
  }

  /** Nothing for a file without symbols. `folded`: its title alone. */
  render(folded) {
    if (this.symbols.length === 0) return [];
    const fold = IconButton.new("outline-fold", folded ? "chevron-right" : "chevron-down", folded ? "Show the outline" : "Hide the outline");
    return [
      Divider.new(),
      Stack.new()
        .flex_none()
        .inset("md", "xs")
        .child(Section.new("Outline").count(this.symbols.length).action(fold.size("sm").variant("ghost").on_click(() => setUi({ ide_outline_folded: folded ? null : true })))),
      ...(folded ? [] : [Stack.new().flex_none().inset("xs", "none").child(RowList.new(this.list).h(Math.min(this.symbols.length, SHOWN) * ROW).on_open((id) => this.open(id)))]),
    ];
  }
}
