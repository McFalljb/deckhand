// The search through the project's files. The window looks (`look`, `window/src/look.rs`): what it finds
// comes bit by bit, and the next key stops it.

import { EmptyState, IconButton, Input, InputState, RowList, RowListState, SearchInput, Stack, Row, Switch, Text } from "deckhand-ui";
import { look, setUi } from "deckhand";
import { store } from "../../lib/store.js";
import { baseName, fileIcon, folderOf } from "./model.js";
import { openFile } from "./open.js";

/** After the last key, before it looks. */
const TYPING = 80;
/** How many searches it remembers. */
const PAST_MAX = 20;
/** gpui-shell takes 1024 keys of objects in one call; a row has up to seven. */
const ROWS_AT_ONCE = 128;

/** 12,345: the panels' JavaScript has no `Intl`. */
const grouped = (count) => String(count).replace(/\B(?=(\d{3})+$)/g, ",");

export class Search {
  /** @param {any} cx one that is good across an `await` @param {() => string} rootOf the folder to look in */
  constructor(cx, send, rootOf) {
    this.cx = cx;
    this.send = send;
    this.rootOf = rootOf;
    this.words = InputState.new("Search in project");
    this.include = InputState.new("Only in, such as src/**, *.rs");
    this.exclude = InputState.new("Not in, such as dist, *.lock");
    for (const field of [this.words, this.include, this.exclude]) field.on("change", (_, cx) => this.changed(cx));
    this.words.on("submit", () => this.enter());
    /** The switches; `files` shows the fields for which files to look in. */
    this.on = { case: false, word: false, regex: false, ignored: false, files: false };
    this.list = RowListState.new("Search results");
    /** What was looked for before, the last one first. @type {string[]} */
    this.past = [];
    this.asked = ""; // the request of the answer that is shown, or on its way
    this.waiting = null; // for the typing to stop
    this.looking = null;
    this.stale = false; // the rows are an earlier request's
    this.clear();
  }

  request() {
    const { case: matchCase, word, regex, ignored } = this.on;
    return { type: /** @type {const} */ ("search"), root: this.rootOf(), text: this.words.value(), case: matchCase, word, regex, ignored, include: this.include.value(), exclude: this.exclude.value() };
  }

  clear() {
    /** Where each row is. @type {Map<string, { path: string, line: number, column: number }>} */
    this.hits = new Map();
    this.files = 0;
    this.error = "";
    this.more = this.stale = this.folded = false;
    this.list.set_rows([]);
  }

  /** The words, or how they are looked for. What is on its way for the old ones stops at once. */
  changed(cx) {
    if (JSON.stringify(this.request()) === this.asked) return;
    this.halt();
    this.stale = true;
    if (this.words.value() === "") this.start();
    else this.waiting = cx.timer.after(TYPING, () => this.start());
    cx.notify();
  }

  halt() {
    this.waiting?.cancel();
    this.looking?.stop();
    this.waiting = this.looking = null;
  }

  /** Looks now, again if it did already. The rows there are stay until there are others. */
  start() {
    this.halt();
    const request = this.request();
    this.asked = JSON.stringify(request);
    if (request.text === "" || request.root === "") {
      this.clear();
      if (this.past.length > 0) this.list.set_rows([{ id: "/", label: "Recent searches", heading: true }, ...this.past.map((text, i) => ({ id: `past:${i}`, label: text }))]);
    } else {
      this.stale = true;
      this.looking = look(request);
      void this.read(this.looking);
    }
    this.cx.notify();
  }

  async read(looking) {
    for (let said; (said = await looking.next()) && this.looking === looking; this.cx.notify()) {
      if (this.stale) this.clear();
      if (said.error) this.error = said.error;
      else if (said.files) this.add(said.files);
      else this.more = said.more;
    }
    if (this.looking !== looking) return;
    this.looking = null;
    this.cx.notify();
  }

  add(files) {
    const rows = [];
    for (const { path, rel, hits, count, rest } of files) {
      const name = baseName(rel);
      if (!rest) {
        this.files++;
        // (no path from the folder starts with a slash: this is no hit's id)
        rows.push({ id: `/${rel}`, label: name, detail: folderOf(rel), icon: fileIcon({ name, dir: false, expanded: false }), heading: true, count });
      }
      for (const { line, column, text, at } of hits) {
        const id = `${rel}:${line}:${column}`;
        this.hits.set(id, { path, line, column });
        rows.push({ id, label: text, at, lead: String(line) });
      }
    }
    for (let i = 0; i < rows.length; i += ROWS_AT_ONCE) this.list.append(rows.slice(i, i + ROWS_AT_ONCE));
  }

  /** Enter in the field: the row that is selected, or the first. */
  enter() {
    if (this.waiting) this.start();
    else if (!this.stale) this.list.open_selected();
  }

  /** ⇧⌘F, and the drawer opening on this: `words` are those selected in the editor. */
  call(words) {
    if (words) {
      this.words.set_value(words);
      this.start();
    }
    this.words.focus();
    this.words.select_all();
  }

  open(id, aside) {
    const [, past] = /^past:(\d+)$/.exec(id) ?? [];
    const hit = this.hits.get(id);
    if (hit) {
      this.remember();
      void openFile(this.send, { path: hit.path, line: hit.line, col: hit.column, ...(!aside && { preview: true }) }, aside);
    } else if (past) this.call(this.past[Number(past)]);
  }

  remember() {
    const text = this.words.value();
    this.past = [text, ...this.past.filter((one) => one !== text)].slice(0, PAST_MAX);
  }

  /** The next result opens, or the one before; with none, the search itself. */
  step(by) {
    if (this.hits.size === 0 || this.stale) return setUi({ ide_open: true, ide_tab: "search", ide_search_focus: Number(store.getState().ui.ide_search_focus ?? 0) + 1 });
    if (this.folded) this.fold(false);
    let next = this.list.step(by);
    if (!next) {
      this.fold(false); // each file's were folded by themselves
      next = this.list.step(by);
    }
    this.open(next, false);
  }

  fold(folded) {
    this.folded = folded;
    this.list.fold_all(folded);
    this.cx.notify();
  }

  toggle(name) {
    return (_, cx) => {
      this.on[name] = !this.on[name];
      this.changed(cx);
      cx.notify();
    };
  }

  summary() {
    if (this.hits.size === 0) return "";
    const count = grouped(this.hits.size);
    return this.more ? `${count}+` : `${count} in ${grouped(this.files)} ${this.files === 1 ? "file" : "files"}`;
  }

  render() {
    const { on, words, error, hits } = this;
    const narrowed = on.ignored || this.include.value().trim() !== "" || this.exclude.value().trim() !== "";
    const button = (id, icon, label) => IconButton.new(`search-${id}`, icon, label).size("sm").variant("ghost");
    const toggle = (name, icon, label) => button(name, icon, label).selected(on[name]).on_click(this.toggle(name));
    const empty = words.value() === "";
    return [
      Stack.new()
        .flex_none()
        .spacing("xs")
        .inset("md", "sm")
        .child(
          SearchInput.new(words)
            .label("Search in project")
            .clearable()
            .invalid(error !== "")
            .on_step((by) => void this.list.step(by, true)),
        )
        .child(
          Row.new()
            .spacing("xxs")
            .child(toggle("case", "case-sensitive", "Match case"))
            .child(toggle("word", "whole-word", "Whole words"))
            .child(toggle("regex", "asterisk", "Regular expression"))
            .child(toggle("files", "ellipsis", "Which files").selected(on.files || narrowed))
            .child(Text.new(this.summary()).size("xs").ink("muted").flex_1().min_w_0().text_right())
            .when(hits.size > 0, (row) =>
              row
                .child(button("fold", this.folded ? "chevron-right" : "chevron-down", this.folded ? "Unfold all files" : "Fold all files").on_click(() => this.fold(!this.folded)))
                .child(button("again", "refresh-cw", "Search again").loading(this.looking !== null).on_click(() => this.start())),
            ),
        )
        .when(on.files, (stack) =>
          stack
            .child(Input.new(this.include).label("Files to look in").size("sm").clearable())
            .child(Input.new(this.exclude).label("Files to leave out").size("sm").clearable())
            .child(Switch.new("search-ignored").label("Look in ignored files").checked(on.ignored).on_change((_, cx) => this.toggle("ignored")(_, cx))),
        )
        .when(this.more, (stack) => stack.child(Text.new("There are more: use more exact words.").size("sm").ink("warning").wrap()))
        .when(error !== "", (stack) => stack.child(Text.new(error).size("sm").ink("danger").wrap())),
      hits.size > 0 || (empty && this.past.length > 0)
        ? Stack.new().flex_1().min_h_0().inset("xs", "none").child(RowList.new(this.list).flex_1().min_h_0().on_open((id, aside) => this.open(id, aside)))
        : empty
          ? EmptyState.new("Search this project").icon("search")
          : this.stale || this.looking
            ? EmptyState.new("Searching…").icon("search")
            : EmptyState.new(error ? "Nothing was searched" : "No matches").icon("search").description(!error && narrowed ? "Only some files were looked in." : ""),
    ];
  }
}
