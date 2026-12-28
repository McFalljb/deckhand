// The commits of the branch on screen, or of one file: found by words, an author or a hash, a page at a time. One
// that is chosen shows its message and its files under the list, and a file its diff in the big area
// (`ui.ide_commit`, work/main.js). Git is only read here.

import { Button, EmptyState, Divider, IconButton, InputState, Row, RowList, RowListState, ScrollArea, SearchInput, Stack, Text } from "deckhand-ui";
import { look, setUi, store, toast } from "deckhand";
import { age, counted, dateOf } from "./git_model.js";
import { baseName, fileIcon, folderOf } from "./model.js";

/** After the last key, before it looks: git may go through every commit there is. */
const TYPING = 200;
/** So many commits come at once: gpui-shell takes 1024 keys of objects in one call, and a row has three. */
const PAGE = 200;
/** A row of a file has up to five. */
const FILES_AT_ONCE = 200;
/** The row that has the next ones come. */
const MORE = "/more";
/** A message of more lines than this scrolls, in this height; and so many letters are a line. */
const MESSAGE_LINES = 7;
const MESSAGE_HEIGHT = 140;
const LINE = 45;

/** @typedef {{ hash: string, short: string, author: string, at: number, subject: string, refs: string[], path?: string }} Commit */
/** @typedef {{ hash: string, short: string, author: string, email: string, at: number, message: string, merge: boolean, count: number, files: { path: string, from?: string, status: string, added: number | null, removed: number | null }[] }} Whole */

export class History {
  /** In the view's `init`. @param {import("gpui-kit").AsyncContext} cx one that is good across an `await` @param {() => string} rootOf the checkout's folder */
  constructor(cx, rootOf) {
    this.cx = cx;
    this.rootOf = rootOf;
    this.words = InputState.new("Search commits");
    this.words.on("change", (_, cx) => this.typed(cx));
    this.words.on("submit", () => (this.waiting || this.error ? this.start() : this.list.open_selected()));
    this.list = RowListState.new("Commits");
    this.files = RowListState.new("Files of the commit");
    /** The one file whose commits these are, from the top of the checkout; `""`: the branch's. */
    this.path = "";
    this.waiting = null; // for the typing to stop
    this.looking = null;
    this.reading = null; // of one commit
    this.turn = 0; // counts what was asked for: a file, a commit or a checkout
    this.asked = ""; // what the list is of, or is about to be
    this.root = ""; // and the checkout, with the commit under it
    /** The commit under the list. @type {Whole | null} */
    this.commit = null;
    this.clear();
  }

  clear() {
    /** @type {Map<string, Commit>} */
    this.commits = new Map();
    this.more = false;
    this.error = "";
    this.list.set_rows([]);
  }

  // ---- the list ----

  typed(cx) {
    this.waiting?.cancel();
    this.waiting = cx.timer.after(TYPING, () => this.start());
    cx.notify();
  }

  /** What it is of now. */
  request() {
    return JSON.stringify([this.rootOf(), this.path, this.words.value().trim()]);
  }

  /** It came on screen, or another checkout did. What is there stays, if it is of that. */
  call() {
    const root = this.rootOf();
    if (this.root !== root) {
      this.stop();
      [this.root, this.path, this.commit] = [root, "", null];
      this.clear();
    }
    if (this.request() !== this.asked) this.start();
    this.words.focus();
  }

  /** Nobody waits for git any more. What was not read is asked for again when this is on screen. */
  stop() {
    if (this.looking) this.asked = "";
    this.looking?.stop();
    this.looking = null;
    this.newer();
  }

  /** Something else is asked for: the commit that is read for what was asked before is not shown any more. Says the turn. */
  newer() {
    this.reading?.stop();
    this.reading = null;
    return ++this.turn;
  }

  /** Reads the first page. The rows there are stay until there are others. */
  start() {
    this.waiting?.cancel();
    this.waiting = null;
    this.asked = this.request();
    this.root = this.rootOf();
    void this.page(0);
  }

  async page(skip) {
    this.looking?.stop();
    const [root, path, text] = JSON.parse(this.asked);
    if (!root) return this.clear();
    const looking = look({ type: "git_log", root, text, skip, most: PAGE, ...(path && { path }) });
    this.looking = looking;
    this.cx.notify();
    const said = await looking.next();
    if (this.looking !== looking) return;
    this.looking = null;
    if (said) this.add(said, skip);
    this.cx.notify();
  }

  add({ commits = [], more = false, error = "" }, skip) {
    if (error && skip > 0) return void toast(error, "danger"); // what there is stays, and the next page can be asked for again
    if (error) this.asked = ""; // so can the first
    const chosen = this.list.selected();
    const known = skip > 0 ? [...this.commits.values()] : [];
    this.clear();
    Object.assign(this, { more, error });
    for (const one of [...known, ...commits]) this.commits.set(one.hash, one);
    const rows = [...this.commits.values()].map((one) => ({ id: one.hash, label: one.subject || one.short, trail: age(one.at) }));
    if (more) rows.push({ id: MORE, label: "More commits…", trail: "" });
    this.list.set_rows(rows.slice(0, PAGE));
    for (let i = PAGE; i < rows.length; i += PAGE) this.list.append(rows.slice(i, i + PAGE));
    this.choose(chosen === MORE ? commits[0]?.hash : (chosen ?? this.commit?.hash));
  }

  choose(hash) {
    this.list.select(this.commits.has(hash) ? hash : null);
  }

  /** Of one file, or of the whole branch. */
  of(path) {
    this.newer();
    this.path = path;
    this.words.set_value("");
    this.start();
  }

  // ---- one commit ----

  open(id) {
    if (id === MORE) return void (this.asked ? this.page(this.commits.size) : this.start());
    void this.show(id, this.commits.get(id)?.path);
  }

  /** Shows a commit under the list; `path`: with what it did to this file in the big area. */
  async show(hash, path = "") {
    const turn = this.newer();
    this.reading = look({ type: "git_commit", root: this.rootOf(), hash });
    const said = await this.reading.next();
    if (this.turn !== turn) return;
    this.reading = null;
    if (!said?.commit) return void toast(said?.error ?? "This commit cannot be read", "danger");
    this.commit = said.commit;
    const rows = this.commit.files.map(({ path, status, added, removed }) => ({
      id: path,
      label: baseName(path),
      detail: folderOf(path),
      icon: fileIcon({ name: baseName(path), dir: false, expanded: false }),
      trail: [{ A: "new", D: "deleted", R: "renamed" }[status], added && `+${added}`, removed && `−${removed}`].filter(Boolean).join(" "),
    }));
    this.files.set_rows(rows.slice(0, FILES_AT_ONCE));
    for (let i = FILES_AT_ONCE; i < rows.length; i += FILES_AT_ONCE) this.files.append(rows.slice(i, i + FILES_AT_ONCE));
    this.choose(this.commit.hash);
    if (path && this.commit.files.some((one) => one.path === path)) this.compare(path);
    this.cx.notify();
  }

  /** What the commit did to one of its files, in the big area. */
  compare(path) {
    const { commit } = this;
    const file = commit?.files.find((one) => one.path === path);
    if (!commit || !file) return;
    this.files.select(path);
    setUi({ ide_commit: { root: this.rootOf(), hash: commit.hash, short: commit.short, subject: commit.message.split("\n")[0], path, ...(file.from && { from: file.from }) } });
  }

  close(cx) {
    this.newer();
    this.commit = null;
    this.words.focus(); // the list of its files had the keyboard, and is gone
    if (store.getState().ui.ide_commit) setUi({ ide_commit: null });
    cx.notify();
  }

  /** Escape goes back a step: from the diff, from the commit, from the file. Whether it did. */
  leave(cx) {
    if (store.getState().ui.ide_commit) setUi({ ide_commit: null });
    else if (this.commit || this.reading) this.close(cx);
    else if (this.path) this.of("");
    else return false;
    return true;
  }

  // ---- drawing ----

  /** @returns {import("gpui-kit").Element[]} */
  render() {
    const { commits, error, path } = this;
    const searched = this.words.value().trim() !== "";
    const small = (id, icon, label) => IconButton.new(`history-${id}`, icon, label).size("sm").variant("ghost");
    const none = error
      ? EmptyState.new("No history to show").icon("git-commit-horizontal").description(error).action(Button.new("history-again").label("Try again").on_click(() => this.start()))
      : EmptyState.new(this.looking || !this.asked ? "Loading history…" : searched ? "No matches" : "No commits yet").icon("git-commit-horizontal").description(searched && !this.looking ? "Try another message, author or commit hash." : "");
    return [
      Stack.new()
        .flex_none()
        .spacing("xs")
        .inset("md", "sm")
        .child(SearchInput.new(this.words).label("Search the commits").clearable().on_step((by) => void this.list.step(by, true)))
        .when(path !== "", (stack) =>
          stack.child(
            Row.new()
              .spacing("xs")
              .child(Text.new(`Only ${path}`).size("sm").ink("muted").flex_1().min_w_0().truncate())
              .child(small("all", "close", "Show the whole branch's").on_click(() => this.of(""))),
          ),
        ),
      commits.size > 0 ? Stack.new().flex_1().min_h_0().inset("xs", "none").child(RowList.new(this.list).flex_1().min_h_0().on_open((id) => this.open(id))) : none,
      ...(this.commit ? this.chosen(this.commit, small) : []),
    ];
  }

  chosen(commit, small) {
    const [subject, ...rest] = commit.message.split("\n");
    const body = rest.join("\n").trim();
    const { count, files } = commit;
    const lines = commit.message.split("\n").reduce((sum, line) => sum + Math.max(1, Math.ceil(line.length / LINE)), 0);
    const message = Stack.new()
      .spacing("xs")
      .inset("md", "none")
      .child(Text.new(subject || "No message").size("sm").weight("semibold").wrap())
      .child(Text.new(commit.author).size("sm").ink("muted").truncate())
      .when(body !== "", (stack) => stack.child(Text.new(body).size("sm").ink("secondary").wrap()));
    return [
      Divider.new(),
      Stack.new()
        .flex_1()
        .min_h_0()
        .child(
          Row.new()
            .flex_none()
            .spacing("xs")
            .inset("md", "xs")
            .child(Text.new(commit.short).size("sm").ink("secondary").mono().flex_none())
            .child(Text.new(dateOf(commit.at)).size("sm").ink("muted").flex_1().min_w_0().truncate())
            .child(
              small("copy", "copy", "Copy the hash").on_click((_, cx) => {
                cx.write_to_clipboard(commit.hash);
                toast("Hash copied", "success");
              }),
            )
            .child(small("close", "close", "Close the commit (Esc)").on_click((_, cx) => this.close(cx))),
        )
        .child(lines > MESSAGE_LINES ? ScrollArea.new(`message:${commit.hash}`).flex_none().h(MESSAGE_HEIGHT).child(message) : message.flex_none())
        .child(Row.new().flex_none().inset("md", "xs").child(Text.new(`${counted(count, "file")}${count > files.length ? `, the first ${files.length} are listed` : ""}${commit.merge ? ", against its first parent" : ""}`).size("xs").ink("muted")))
        .child(Stack.new().flex_1().min_h_0().inset("xs", "none").child(RowList.new(this.files).flex_1().min_h_0().on_open((path) => this.compare(path)))),
    ];
  }
}
