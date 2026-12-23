// ⌘P: a file by its name, a line of it, a symbol of the file on screen, a session or a project. The files
// and the symbols are looked up by the window itself, for each thing that is typed.

import { PaletteState } from "deckhand-ui";
import { look } from "deckhand";
import { store } from "../../lib/store.js";
import { checkout, fileTab } from "../ide/model.js";
import { openFile } from "../ide/open.js";
import { findPlan, foundItems, lineItems, symbolItems } from "./model.js";

/** How many files are listed: more letters find the others. */
const MOST = 50;
/** The window takes so many items at a time (gpui-shell's limit is 1,024 fields). */
const AT_ONCE = 100;

const isSymbol = (text) => text.startsWith("@");

export class Find {
  constructor(send) {
    this.send = send;
    this.state = PaletteState.new("A file, a file:line, an @symbol, a session or a project", "asks");
    this.opened = false;
    this.text = "";
    this.asking = false;
    this.looking = null; // for files
    /** What is looked up in the file on screen: its symbols. */
    this.symbols = null;
  }

  /** It is on screen, with this typed already. */
  open(text = "") {
    this.opened = true;
    if (text) this.state.set_query(text);
    this.type(text);
  }

  close() {
    this.opened = false;
    this.looking?.stop();
    this.looking = null;
    this.symbols?.looking?.stop();
    this.symbols = null;
    this.offer([]);
  }

  type(text) {
    this.text = text;
    if (!isSymbol(text)) {
      this.symbols?.looking?.stop();
      this.symbols = null;
      void this.files();
    } else if (!this.symbols) void this.inFile();
    // the palette finds among those itself
    else if (this.symbols.found) this.state.settle();
  }

  offer(items) {
    this.state.set_items(items.slice(0, AT_ONCE));
    for (let i = AT_ONCE; i < items.length; i += AT_ONCE) this.state.append(items.slice(i, i + AT_ONCE));
  }

  /** One at a time: what is typed meanwhile is looked up after it. */
  async files() {
    if (this.asking) return;
    this.asking = true;
    try {
      while (this.opened && !isSymbol(this.text)) {
        const { text } = findPlan(this.text);
        const looking = (this.looking = look({ type: "files", root: checkout(store.getState()).root, text, most: MOST }));
        const said = await looking.next();
        if (this.looking !== looking) continue; // it was closed, and may be open again
        const plan = findPlan(this.text);
        if (!this.opened || isSymbol(this.text) || plan.text !== text) continue;
        const state = store.getState();
        this.offer(plan.line > 0 && text === "" ? lineItems(fileTab(state), plan) : foundItems(state, text, said?.files ?? [], said?.error));
        return this.state.settle();
      }
    } finally {
      this.asking = false;
    }
  }

  async inFile() {
    const tab = fileTab(store.getState());
    const own = { looking: tab ? look({ type: "symbols", tab: tab.id }) : null, found: null };
    this.symbols = own;
    const said = (await own.looking?.next()) ?? { symbols: [] };
    if (this.symbols !== own) return;
    own.looking?.stop();
    own.found = said.symbols;
    this.offer(symbolItems(said.symbols));
    this.state.settle();
  }

  /** What choosing an item does, as things are now; `null`: it is none of these. */
  chosen(id, aside) {
    const { line, col } = findPlan(this.text);
    const place = { ...(line && { line }), ...(col && { col }) };
    const [, kind, target] = /^(file|symbol|line):(.*)$/s.exec(id) ?? [];
    if (kind === "file") return () => openFile(this.send, { path: target, ...place }, aside);
    const tab = fileTab(store.getState());
    if (!kind || !tab) return null;
    const symbol = kind === "symbol" ? this.symbols?.found?.[Number(target)] : null;
    const to = symbol ? { line: symbol.line, col: symbol.column } : place;
    return () => this.send(tab.kind === "markdown" ? { type: "markdown_scroll", tab_id: tab.id, line: to.line } : { type: "goto", tab_id: tab.id, ...to });
  }
}
