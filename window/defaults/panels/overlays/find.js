// ⌘P: a file by its name, a line of it, a symbol of the file on screen, a session or a project. The files
// and the symbols are looked up by the window itself, for each thing that is typed.

import { PaletteState } from "deckhand-ui";
import { look, setUi } from "deckhand";
import { store } from "../../lib/store.js";
import { fileTab, findPlan, foundItems, isOffline, lineItems, symbolItems } from "./model.js";

/** @typedef {import("../../lib/protocol.gen.js").FileOpen} FileOpen */
/** Sends a command, and says why it wasn't done. @typedef {<T extends import("../../lib/store.js").PanelCommandName>(request: import("../../lib/store.js").PanelCommand<T>) => Promise<import("../../lib/store.js").Ended<T>>} Send */

/** How many files are listed: more letters find the others. */
const MOST = 50;
/** The window takes so many items at a time (gpui-shell's limit is 1,024 fields). */
const AT_ONCE = 100;

const isSymbol = (text) => text.startsWith("@");
const viewsNow = () => store.getState().views;

/**
 * Opens a file; `aside`: in the pane beside the one with the keyboard, which is made when there is none.
 * @param {Send} send @param {FileOpen} file
 */
async function openFile(send, file, aside) {
  if (store.getState().ui.ide_commit) setUi({ ide_commit: null }); // it is over the tabs
  const { desk } = viewsNow();
  const before = viewsNow().panes?.[desk?.session]?.files;
  const ended = await send({ type: "file.open", ...file });
  // (in a session of its own, it is beside nothing)
  if (!aside || ended.end !== "ok" || ended.reply.session !== desk?.session || !before) return;
  const { tab } = ended.reply;
  const there = before.nodes.filter((one) => one.kind === "pane");
  const at = there.findIndex((one) => one.pane === before.focused);
  if (there.some((one, i) => i !== at && one.tabs.includes(tab))) return; // it was open beside
  const beside = there[at + 1] ?? there[at - 1];
  if (beside) await send({ type: "tab.move", tab, pane: beside.pane });
  // with no other file open it is the only one: there is nothing to be beside
  else if (there.some((one) => one.tabs.some((other) => other !== tab))) await send({ type: "pane.split", direction: "right", content: { move: tab } });
}

export class Find {
  /** @param {Send} send */
  constructor(send) {
    this.send = send;
    this.state = PaletteState.new("A file, a file:line, an @symbol, a session or a project", "asks");
    this.opened = false;
    this.text = "";
    this.asking = false;
    this.looking = null; // for files
    /** What is looked up in the file on screen: its symbols. */
    this.symbols = null;
    /** Last shown items, so offline/online changes update them without another lookup. */
    this.last = null;
    this.wasOffline = false;
  }

  /** It is on screen, with this typed already. */
  open(text = "") {
    this.opened = true;
    this.wasOffline = false;
    if (text) this.state.set_query(text);
    this.type(text);
  }

  close() {
    this.opened = false;
    this.looking?.stop();
    this.looking = null;
    this.symbols?.looking?.stop();
    this.symbols = null;
    this.last = null;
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

  /** Re-applies offline state to the already-shown results when the link comes or goes. */
  syncOffline(offline) {
    if (this.wasOffline === offline) return;
    this.wasOffline = offline;
    if (!this.opened || !this.last) return;
    const state = store.getState();
    const { last } = this;
    if (last.kind === "symbols") this.offer(symbolItems(last.symbols, state.ui));
    else if (last.kind === "line") this.offer(lineItems(fileTab(state.views), last.plan, state.ui));
    else this.offer(foundItems(state, last.text, last.files, last.why));
    this.state.settle();
  }

  /** One at a time: what is typed meanwhile is looked up after it. */
  async files() {
    if (this.asking) return;
    this.asking = true;
    try {
      while (this.opened && !isSymbol(this.text)) {
        const { text } = findPlan(this.text);
        const looking = (this.looking = look({ type: "files", root: store.getState().ui.ide_root || viewsNow().file_tree?.root || "", text, most: MOST }));
        const said = await looking.next();
        if (this.looking !== looking) continue; // it was closed, and may be open again
        const plan = findPlan(this.text);
        if (!this.opened || isSymbol(this.text) || plan.text !== text) continue;
        const state = store.getState();
        this.wasOffline = isOffline(state.ui);
        if (plan.line > 0 && text === "") {
          this.last = { kind: "line", plan };
          this.offer(lineItems(fileTab(state.views), plan, state.ui));
        } else {
          this.last = { kind: "files", text, files: said?.files ?? [], why: said?.error };
          this.offer(foundItems(state, text, said?.files ?? [], said?.error));
        }
        return this.state.settle();
      }
    } finally {
      this.asking = false;
    }
  }

  async inFile() {
    const tab = fileTab(viewsNow());
    const own = { looking: tab ? look({ type: "symbols", tab: tab.tab }) : null, found: null };
    this.symbols = own;
    const said = (await own.looking?.next()) ?? { symbols: [] };
    if (this.symbols !== own) return;
    own.looking?.stop();
    own.found = said.symbols;
    const { ui } = store.getState();
    this.wasOffline = isOffline(ui);
    this.last = { kind: "symbols", symbols: said.symbols };
    this.offer(symbolItems(said.symbols, ui));
    this.state.settle();
  }

  /** What choosing an item does, as things are now; `null`: it is none of these. @param {string} id @returns {(() => Promise<unknown>) | null} */
  chosen(id, aside = false) {
    const { line, col } = findPlan(this.text);
    const place = { ...(line && { line }), ...(col && { column: col }) };
    const [, kind, target] = /^(file|symbol|line):(.*)$/s.exec(id) ?? [];
    if (kind === "file") return () => openFile(this.send, { path: target, ...place }, aside);
    const on = fileTab(viewsNow());
    if (!kind || !on) return null;
    const { tab } = on;
    const symbol = kind === "symbol" ? this.symbols?.found?.[Number(target)] : { line, column: col || undefined };
    if (!symbol) return null;
    return () => (on.page ? this.send({ type: "doc.scroll", tab, line: symbol.line }) : this.send({ type: "doc.goto", tab, line: symbol.line, ...(symbol.column && { column: symbol.column }) }));
  }
}
