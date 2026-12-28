// The search through the project's files, and replacing what it finds. The window looks (`look`,
// `window/src/look.rs`): what it finds comes bit by bit, and the next key stops it. The window writes too
// (`replace`, `window/src/replace.rs`): here is only which of the places are left out.

import { Button, EmptyState, IconButton, Input, InputState, RowList, RowListState, SearchInput, Stack, Row, Switch, Text } from "deckhand-ui";
import { look, replace, run, setUi, store, toast } from "deckhand";
import { isOffline } from "../settings/model.js";
import { baseName, fileIcon, folderOf } from "./model.js";
import { openFile } from "./open.js";

/** After the last key, before it looks. */
const TYPING = 80;
/** How many searches it remembers. */
const PAST_MAX = 20;
/** gpui-shell takes 1024 keys of objects in one call; a row has up to eight. */
const ROWS_AT_ONCE = 128;

/** 12,345: the panels' JavaScript has no `Intl`. */
const grouped = (count) => String(count).replace(/\B(?=(\d{3})+$)/g, ",");
const filesOf = (count) => `${grouped(count)} ${count === 1 ? "file" : "files"}`;

/** What can be done to a result while it can be replaced. */
const BUTTONS = [
  { id: "replace", icon: "replace", label: "Replace, ⇧↩", key: "shift-enter" },
  { id: "leave", icon: "x", label: "Leave out, Space", key: "space" },
  { id: "take", icon: "undo-2", label: "Take back in, Space", key: "space", off: true },
];

export class Search {
  /** @param {import("gpui-kit").AsyncContext} cx one that is good across an `await` @param {() => string} rootOf the folder to look in */
  constructor(cx, send, rootOf) {
    this.cx = cx;
    this.send = send;
    this.rootOf = rootOf;
    this.words = InputState.new("Search in project");
    this.include = InputState.new("Only in, such as src/**, *.rs");
    this.exclude = InputState.new("Not in, such as dist, *.lock");
    this.with = InputState.new("Replace with");
    for (const field of [this.words, this.with, this.include, this.exclude]) field.on("change", (_, cx) => this.changed(cx));
    this.words.on("submit", () => this.enter());
    /** The switches; `files` shows the fields for which files to look in, `replace` the one for what is to be there instead. */
    this.on = { case: false, word: false, regex: false, ignored: false, files: false, replace: false };
    this.list = RowListState.new("Search results");
    this.list.set_buttons(BUTTONS);
    /** What is left out, by its row's id: a place, or a whole file with all that is ever found in it. And what search that is for. */
    this.out = new Set();
    this.outOf = "";
    this.before = { of: "", out: [] }; // the same when the last replace began: its undo has them again
    /** Why the last replace left a file as it is. @type {Map<string, string>} */
    this.left = new Map();
    this.running = null; // `{ done, of }`, in files
    this.canUndo = /** @type {{ can_undo?: boolean }} */ (store.getState().ui.ide_replaced)?.can_undo === true;
    /** What was looked for before, the last one first. @type {string[]} */
    this.past = [];
    this.asked = ""; // the request of the answer that is shown, or on its way
    this.waiting = null; // for the typing to stop
    this.looking = null;
    this.stale = false; // the rows are an earlier request's
    this.clear();
  }

  request() {
    const { case: matchCase, word, regex, ignored, replace } = this.on;
    return { type: /** @type {const} */ ("search"), root: this.rootOf(), text: this.words.value(), case: matchCase, word, regex, ignored, include: this.include.value(), exclude: this.exclude.value(), ...(replace && { replace: this.with.value() }) };
  }

  clear() {
    /** Where each row is. @type {Map<string, { path: string, line: number, column: number }>} */
    this.hits = new Map();
    /** By file: its rows, how many there will be, how many of them can be replaced, and how many of those are left out one by one. @type {Map<string, { ids: string[], count: number, able: number, out: number }>} */
    this.files = new Map();
    this.able = new Set(); // the places that can be replaced
    this.error = this.note = "";
    this.plan = 0; // the window's number for what can be replaced, once all is found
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

  /** Looks now, again if it did already. The rows there are stay until there are others. `after`: a replace, whose own words are not to be replaced. While one runs nothing is looked for: what is found would be half of the one text and half of the other. */
  start(after = false) {
    if (this.running) return void ((this.stale = true), this.cx.notify());
    this.halt();
    const request = this.request();
    this.asked = JSON.stringify(request);
    const search = JSON.stringify({ ...request, replace: "" });
    if (search !== this.outOf) this.out.clear();
    this.outOf = search;
    if (!after) this.left.clear();
    if (request.text === "" || request.root === "") {
      this.clear();
      if (this.past.length > 0) this.list.set_rows([{ id: "/", label: "Recent searches", heading: true }, ...this.past.map((text, i) => ({ id: `past:${i}`, label: text }))]);
    } else {
      this.stale = true;
      this.looking = look({ ...request, ...(after && { again: true }) });
      void this.read(this.looking);
    }
    this.cx.notify();
  }

  async read(looking) {
    for (let said; (said = await looking.next()) && this.looking === looking; this.cx.notify()) {
      if (this.stale) this.clear();
      if (said.error) this.error = said.error;
      else if (said.files) this.add(said.files);
      else [this.more, this.note, this.plan] = [said.more, said.note ?? "", said.plan ?? 0];
    }
    if (this.looking !== looking) return;
    this.looking = null;
    this.cx.notify();
  }

  add(files) {
    const rows = [];
    for (const { path, rel, hits, count, rest, stays } of files) {
      const name = baseName(rel);
      if (!rest) {
        this.files.set(rel, { ids: [], count, able: 0, out: 0 });
        const why = this.on.replace && (stays || this.left.get(rel));
        const detail = why ? `Not replaced: ${why}` : folderOf(rel);
        // (no path from the folder starts with a slash: this is no hit's id)
        rows.push({ id: `/${rel}`, label: name, detail, icon: fileIcon({ name, dir: false, expanded: false }), heading: true, count, ...(this.on.replace && !stays && { acts: true, off: this.out.has(`/${rel}`) }) });
      }
      const file = this.files.get(rel);
      for (const { line, column, text, at, with: instead } of hits) {
        const id = `${rel}:${line}:${column}`;
        const able = instead !== undefined;
        this.hits.set(id, { path, line, column });
        file.ids.push(id);
        if (able) {
          this.able.add(id);
          file.able++;
          if (this.out.has(id)) file.out++;
        }
        rows.push({ id, label: text, at, lead: String(line), ...(able && { with: instead, acts: true, off: this.isOut(rel, id) }) });
      }
    }
    for (let i = 0; i < rows.length; i += ROWS_AT_ONCE) this.list.append(rows.slice(i, i + ROWS_AT_ONCE));
  }

  /** Enter in the field: the row that is selected, or the first. */
  enter() {
    if (this.waiting) this.start();
    else if (!this.stale) this.list.open_selected();
  }

  /** ⇧⌘F, and the drawer opening on this: `words` are those selected in the editor. `replacing`: ⇧⌘H. */
  call(words, replacing = false) {
    const opens = replacing && !this.on.replace;
    if (opens) this.on.replace = true;
    if (words) this.words.set_value(words);
    if (words || opens) this.start();
    if (replacing && this.words.value() !== "") return void (this.with.focus(), this.with.select_all());
    this.words.focus();
    this.words.select_all();
  }

  open(id, aside) {
    if (this.stale) return; // as for Enter: the visible rows still belong to the previous search
    const [, past] = /^past:(\d+)$/.exec(id) ?? [];
    const hit = this.hits.get(id);
    if (hit) {
      this.remember();
      void openFile(this.send, { path: hit.path, line: hit.line, column: hit.column, ...(!aside && { preview: true }) }, aside);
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

  // ---- replacing ----

  /** Whether a place is left out, by itself or with its file. */
  isOut(rel, id) {
    return this.out.has(`/${rel}`) || this.out.has(id);
  }

  /** How many places are to be replaced, and in how many files. */
  todo() {
    let [places, files] = [0, 0];
    for (const [rel, { able, out }] of this.files) if (able > out && !this.out.has(`/${rel}`)) [places, files] = [places + able - out, files + 1];
    return { places, files };
  }

  /** A button of a row, or its key: `id` is a place's or a file's. */
  act(id, button) {
    if (this.stale) return;
    if (button === "replace") return this.replace(id);
    const off = button === "leave";
    const rel = id.startsWith("/") ? id.slice(1) : id.replace(/:\d+:\d+$/, "");
    const file = this.files.get(rel);
    if (!file || this.running) return;
    const whole = `/${rel}`;
    if (id === whole) {
      for (const one of file.ids) this.out.delete(one);
      file.out = 0;
    } else {
      if (!this.able.has(id) || this.isOut(rel, id) === off) return;
      if (this.out.has(whole)) {
        // one of a file that is left out: the others stay so, one by one, once all of them are here
        if (file.ids.length < file.count) return;
        this.out.delete(whole);
        for (const one of file.ids) this.out.add(one);
        file.out = file.able;
      }
      file.out += off ? 1 : -1;
    }
    if (off) this.out.add(id);
    else this.out.delete(id);
    this.list.set_off(id, off);
    this.cx.notify();
  }

  /** Whether what is shown is all there is, and can be replaced now. */
  ready() {
    return !isOffline(store.getState()) && this.on.replace && this.plan > 0 && !this.stale && !this.running && this.todo().places > 0;
  }

  /** Replaces what is shown but for what is left out, or `only` one place or file. In the handler of a press: the window takes it from nothing else. */
  replace(only) {
    if (!this.ready()) return;
    const told = replace({ plan: this.plan, out: [...this.out], ...(only && { only }) });
    this.running = { done: 0, of: only ? 1 : this.todo().files };
    this.before = { of: this.outOf, out: [...this.out] };
    this.remember();
    void this.follow(told, only);
    this.cx.notify();
  }

  async follow(told, only) {
    let end = { places: 0, files: 0, left: [], moved: {}, error: "" };
    for (let said; (said = await told.next()); this.cx.notify()) {
      if (said.of) this.running = said;
      else end = { ...end, ...said };
    }
    this.running = null;
    if (end.error) toast(end.error, "danger");
    const same = JSON.stringify(this.request()) === this.asked;
    if (same && !this.stale && only && end.places > 0 && end.left.length === 0 && this.drop(only)) return this.cx.notify();
    this.left = new Map(end.left);
    this.out = new Set([...this.out].map((id) => (end.moved[id] ? id.replace(/\d+$/, String(end.moved[id])) : id)));
    this.start(same);
  }

  /** Takes what was replaced from the list. False: what is left of it is not where it was, or reads otherwise. */
  drop(id) {
    const whole = id.startsWith("/");
    const [, rel, line] = whole ? ["", id.slice(1), ""] : /^(.*):(\d+):\d+$/.exec(id);
    const file = this.files.get(rel);
    if (whole ? file.able < file.ids.length || file.out > 0 : file.ids.some((one) => one !== id && one.startsWith(`${rel}:${line}:`))) return false;
    for (const one of whole ? file.ids : [id]) for (const all of [this.hits, this.able]) all.delete(one);
    file.ids = whole ? [] : file.ids.filter((one) => one !== id);
    file.able = whole ? 0 : file.able - 1;
    file.count = file.ids.length;
    if (file.ids.length === 0) this.files.delete(rel);
    this.list.remove(id);
    return true;
  }

  /** A replace is over, or its undo, wherever that was asked for. */
  replaced(what) {
    this.canUndo = what?.can_undo === true;
    if (what?.undone) {
      if (this.before.of === this.outOf) this.out = new Set(this.before.out);
      this.start();
    }
    this.cx.notify();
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
    // (the button says as much of what can be replaced)
    if (this.on.replace && !this.more && this.todo().places === this.hits.size) return "";
    return this.more ? `${count}+` : `${count} in ${filesOf(this.files.size)}`;
  }

  /** The one button for all of it, and the way back. */
  replaceBar() {
    const { running } = this;
    const { places, files } = this.todo();
    const label = running ? `Replacing ${grouped(running.done)}/${filesOf(running.of)}` : places > 0 ? `Replace ${grouped(places)} in ${filesOf(files)}` : "Replace";
    const all = Button.new("search-replace-all").label(label).size("sm").variant("primary").loading(running !== null).disabled(!this.ready()).on_click(() => this.replace());
    return Row.new()
      .spacing("xs").flex_wrap()
      .child(all)
      .when(running !== null, (row) => row.child(Button.new("search-stop").label("Stop").size("sm").on_click(() => void replace({ stop: true }))))
      .child(Row.new().flex_1())
      .when(this.canUndo && !running && !isOffline(store.getState()), (row) => row.child(IconButton.new("search-undo", "undo-2", "Undo the last replace").size("sm").variant("ghost").on_click(() => run("undo_replace"))));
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
        .when(on.replace, (stack) => stack.child(Input.new(this.with).label("Replace with").clearable()))
        .child(
          Row.new()
            .spacing("xxs").flex_wrap()
            .child(toggle("case", "case-sensitive", "Match case"))
            .child(toggle("word", "whole-word", "Whole words"))
            .child(toggle("regex", "asterisk", "Regular expression"))
            .child(toggle("files", "ellipsis", "Which files").selected(on.files || narrowed))
            .child(toggle("replace", "replace", "Replace, ⇧⌘H"))
            .when(hits.size > 0, (row) => row.child(
              Row.new().spacing("xxs").flex_1().flex_basis(136).min_w_0()
                .child(Text.new(this.summary()).size("xs").ink("muted").flex_1().min_w_0().wrap().text_right())
                .child(button("fold", this.folded ? "chevron-right" : "chevron-down", this.folded ? "Unfold all files" : "Fold all files").on_click(() => this.fold(!this.folded)))
                .child(button("again", "refresh-cw", "Search again").loading(this.looking !== null).on_click(() => this.start())),
            )),
        )
        .when(on.files, (stack) =>
          stack
            .child(Input.new(this.include).label("Files to look in").size("sm").clearable())
            .child(Input.new(this.exclude).label("Files to leave out").size("sm").clearable())
            .child(Switch.new("search-ignored").label("Look in ignored files").checked(on.ignored).on_change((_, cx) => this.toggle("ignored")(_, cx))),
        )
        .when(on.replace && (hits.size > 0 || this.canUndo), (stack) => stack.child(this.replaceBar()))
        .when(this.more, (stack) => stack.child(Text.new(on.replace ? "There are more. Only those shown are replaced." : "There are more: use more exact words.").size("sm").ink("warning").wrap()))
        .when(this.note !== "", (stack) => stack.child(Text.new(this.note).size("sm").ink("warning").wrap()))
        .when(error !== "", (stack) => stack.child(Text.new(error).size("sm").ink("danger").wrap())),
      hits.size > 0 || (empty && this.past.length > 0)
        ? Stack.new().flex_1().min_h_0().inset("xs", "none").child(RowList.new(this.list).flex_1().min_h_0().on_open((id, aside) => this.open(id, aside)).on_act((id, button) => this.act(id, button)))
        : empty
          ? EmptyState.new("Search this project").icon("search").description("Enter text above. Use the file filters to narrow your search.")
          : this.stale || this.looking
            ? EmptyState.new("Searching…").icon("search")
            : EmptyState.new(error ? "Nothing was searched" : "No matches").icon("search").description(!error && narrowed ? "Only some files were looked in." : ""),
    ];
  }
}
