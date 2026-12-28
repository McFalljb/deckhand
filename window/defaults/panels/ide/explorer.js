// The Explorer: the files of the checkout as a tree that has the keyboard, a selection and a menu. What is
// done to files is in ops.js, what there is to show in tree.js.

import { Button, ConfirmModal, ContextMenu, EmptyState, FormModal, IconButton, Input, InputState, MenuState, OverlayState, Row, SearchInput, Stack, Text, TreeList, TreeRow, TreeState } from "deckhand-ui";
import { copiedFiles, copyFiles, setUi, store, toast } from "deckhand";
import { pathsToType } from "../../lib/paths.js";
import { went } from "../settings/model.js";
import { can } from "./send.js";
import { baseName, fileIcon, fileTab, folderOf, pathProblem, sessionHere, sessionOn, statusByPath, statusMark, withinDir } from "./model.js";
import { openFile } from "./open.js";
import { Ops, freeName, placeProblem, placesIn, sameName } from "./ops.js";
import { Tree } from "./tree.js";

/** The core takes a filter of this many bytes. */
const FILTER_MAX = 200;
/** After the last key, before the filter goes to the core. */
const TYPING = 180;
/** Letters that come sooner after each other are of one name. */
const JUMPING = 800;
/** Rows that are drawn on each side of those in view. */
const AROUND = 20;
const ROW = 24;
/** The core takes this many files at a time. */
const TOGETHER_MAX = 500;
/** What the window or its menus would have otherwise. */
const KEYS = ["cmd-n", "cmd-backspace", "cmd-enter", "cmd-d", "alt-cmd-c", "shift-alt-cmd-c", "cmd-up", "cmd-down"];

/** @typedef {{ id: string, label: string, icon?: string, shortcut?: string, checked?: boolean, disabled?: boolean, danger?: boolean, separated?: boolean, on: (cx: import("gpui-kit").Context) => void }} Item */

/** The agent of the session on screen, if it can be typed to. */
function agentHere(/** @type {import("../../lib/store.js").DeckhandState} */ state) {
  const { sessions, tabs, agents } = state.views;
  const tab = tabs?.[sessions?.[sessionOn(state)]?.main];
  return sessionHere(state) && tab?.shows.kind === "agent" && tab.mark !== "exited" && agents?.[tab.shows.agent]?.activity.state !== "exited" ? tab : null;
}

const plural = (count, one) => (count === 1 ? one : `${count} items`);

/** @typedef {import("../../lib/store.js").Ended<"file.move">} Move */
export class Explorer {
  /**
   * In the view's `init`.
   * @param {import("gpui-kit").AsyncContext} cx one that is good across an `await`
   * @param {{ send: typeof import("./send.js").send, root: () => string, repo: () => string, changed: () => import("../../lib/protocol.gen.js").ChangeRow[], ask: () => void }} ide
   */
  constructor(cx, ide) {
    this.cx = cx;
    this.ide = ide;
    this.tree = new Tree(cx, () => this.settle());
    this.ops = new Ops(ide.send, () => cx.notify(), (files, renames, go) => this.askSave(files, renames, go));
    this.list = TreeState.new();
    this.menu = MenuState.new();
    /** What its menu offers now. @type {Item[]} */
    this.items = [];

    this.filter = InputState.new("Filter files");
    this.filter.on("change", (_, cx) => {
      this.waiting?.cancel();
      this.waiting = cx.timer.after(TYPING, () => void this.refresh());
      cx.notify();
    });
    this.filter.on("submit", () => void this.openBest());

    /** The path the keyboard is on, the other end of a range, and all that is chosen. */
    this.cursor = "";
    this.anchor = "";
    /** @type {Set<string>} */
    this.chosen = new Set();
    /** The row the cursor was on: one that is gone leaves it to the next. */
    this.place = 0;
    /** The rows that are drawn. */
    this.first = 0;
    this.end = 3 * AROUND;
    /** What was cut, while the clipboard has it. @type {string[]} */
    this.cut = [];

    /** The new file, folder or name being written, in its row: `{ op, base, from, sending, error }`. @type {{ op: string, base: string, from: string, sending: boolean, error: string } | null} */
    this.naming = null;
    this.name = InputState.new("Name");
    this.name.on("change", (_, cx) => {
      if (this.naming) this.naming.error = pathProblem(this.name.value().trim() || "a");
      this.lines = null;
      cx.notify();
    });
    this.name.on("submit", () => void this.finishNaming(true));
    this.name.on("blur", () => void this.finishNaming(false));

    /** Names that are taken where files go: the user says what then. */
    this.asking = OverlayState.new("modal");
    this.clash = null;
    /** Files with unsaved text that are to go elsewhere: `{ files, renames, go, answer }`. @type {{ files: string[], renames: boolean, go: () => Promise<Move>, answer: (ended: Promise<Move> | null) => void } | null} */
    this.unsaved = null;
    this.saving = OverlayState.new("modal");
  }

  get root() {
    return this.tree.root;
  }

  // ---- what there is ----

  /** The files again: what was done to them shows at once. */
  async refresh() {
    const root = this.ide.root();
    if (root !== this.root) {
      this.naming = null;
      this.cursor = this.anchor = "";
      this.chosen = new Set();
      this.place = this.first = 0;
      this.end = 3 * AROUND;
    }
    let text = this.filter.value().trim();
    while (new TextEncoder().encode(text).length > FILTER_MAX) text = text.slice(0, -1);
    await this.tree.refresh(root, text);
  }

  /** There are other rows: the cursor stays on its file, or where that was, and what is gone is not chosen. */
  settle() {
    this.lines = null;
    const rows = this.rows();
    const at = this.at(this.cursor);
    if (this.cursor && at < 0 && !this.tree.state().loading) {
      const next = rows[Math.min(this.place, rows.length - 1)];
      this.cursor = this.anchor = next?.path ?? "";
      this.chosen = new Set(next?.path ? [next.path] : []);
    } else {
      if (at >= 0) this.place = at;
      if (!this.tree.state().loading) this.chosen = new Set([...this.chosen].filter((path) => this.at(path) >= 0));
    }
    this.carry();
    // the keyboard was here before the files were
    if (!this.cursor && rows.length > 0 && this.list.is_focused()) this.step(1, false);
    if (this.best && this.best === this.tree.found.text) this.openBest();
    this.cx.notify();
  }

  /** The files, with the row a new one is named in, and what is wrong with a name under it. */
  rows() {
    if (this.lines) return this.lines;
    const rows = [...this.tree.rows()];
    const { naming } = this;
    if (naming && naming.op !== "rename") {
      const under = rows.findIndex((one) => one.path === naming.base);
      const depth = under < 0 ? 0 : rows[under].depth + 1;
      rows.splice(under + 1, 0, { path: "", rel: "", name: "", dir: naming.op === "folder", depth, naming: true });
    }
    if (naming?.error) {
      const named = rows.findIndex((one) => one.naming || one.path === naming.from);
      rows.splice(named + 1, 0, { path: "", rel: "", name: naming.error, dir: false, depth: rows[named]?.depth ?? 0, wrong: true });
    }
    this.places = new Map(rows.map((one, i) => [one.path, i]));
    return (this.lines = rows);
  }

  /** The row of a path; -1: it is not shown. */
  at(path) {
    this.rows();
    return path ? (this.places.get(path) ?? -1) : -1;
  }

  file(path) {
    return this.rows()[this.at(path)];
  }

  /** What an operation is for: all that is chosen, from the top, without what is in a folder that is chosen too. */
  targets() {
    if (this.chosen.size <= 1) return this.chosen.size > 0 ? [...this.chosen] : this.cursor ? [this.cursor] : [];
    const paths = [];
    let folder = ""; // the last one, whose files come after it
    for (const { path } of this.rows()) {
      if (!this.chosen.has(path) || (folder && path.startsWith(folder))) continue;
      paths.push(path);
      folder = `${path}/`;
    }
    return paths;
  }

  /** The same, of as many as go together; none, and it is said, when there are more. */
  together() {
    const paths = this.targets();
    if (paths.length <= TOGETHER_MAX) return paths;
    toast(`${paths.length} items are too many at once: choose up to ${TOGETHER_MAX}`, "warning");
    return [];
  }

  /** What goes along when a chosen row is dragged. */
  carry() {
    const paths = this.targets();
    this.list.set_dragged(paths.length <= TOGETHER_MAX ? paths : []);
  }

  /** The folder something new goes in: the one that is chosen, or that of the file. */
  folder() {
    const file = this.file(this.cursor);
    return !file ? this.root : file.dir ? file.path : folderOf(file.path);
  }

  // ---- choosing ----

  /** @param {string} path @param {"one" | "more" | "range"} [how] */
  choose(path, how = "one", reveal = true) {
    const at = this.at(path);
    if (at < 0) return;
    if (how === "range") {
      const from = Math.max(0, this.at(this.anchor));
      this.chosen = new Set(this.rows().slice(Math.min(from, at), Math.max(from, at) + 1).map((one) => one.path).filter(Boolean));
    } else {
      this.anchor = path;
      if (how === "one") this.chosen = new Set([path]);
      else if (!this.chosen.delete(path)) this.chosen.add(path);
    }
    this.cursor = path;
    this.place = at;
    if (reveal) this.list.reveal(at);
    this.carry();
    this.cx.notify();
  }

  chooseAll(paths) {
    const there = paths.filter((path) => this.at(path) >= 0);
    if (there.length === 0) return;
    this.choose(there[0]);
    this.chosen = new Set(there);
    this.carry();
  }

  /** Steps over rows that are no files. */
  step(by, extend) {
    const rows = this.rows();
    let at = this.at(this.cursor);
    if (at < 0) at = by > 0 ? -1 : rows.length;
    at = Math.min(Math.max(at + by, 0), rows.length - 1);
    while (rows[at] && !rows[at].path) at += Math.sign(by);
    if (rows[at]) this.choose(rows[at].path, extend ? "range" : "one");
  }

  /** Letters go to the next file whose name starts with them. */
  jump(typed, cx) {
    this.jumping?.cancel();
    const again = this.jumped === typed; // the same letter: the one after
    const text = again ? typed : `${this.jumped ?? ""}${typed}`.toLowerCase();
    this.jumped = text;
    this.jumping = cx.timer.after(JUMPING, () => void (this.jumped = undefined));
    const rows = this.rows();
    const from = Math.max(0, this.at(this.cursor) + (text.length === 1 ? 1 : 0));
    for (let i = 0; i < rows.length; i++) {
      const row = rows[(from + i) % rows.length];
      if (row.path && row.name.toLowerCase().startsWith(text)) return this.choose(row.path);
    }
  }

  // ---- the keyboard ----

  key(key, typed, cx) {
    if (key === "escape" && this.naming) return this.leaveNaming();
    const row = this.file(this.cursor);
    const extend = key.startsWith("shift-");
    const page = Math.max(1, Math.floor(this.list.bounds().height / ROW) - 1);
    const steps = { up: -1, down: 1, pageup: -page, pagedown: page, home: -Infinity, end: Infinity };
    const by = steps[extend ? key.slice(6) : key];
    if (by !== undefined) this.step(Number.isFinite(by) ? by : Math.sign(by) * this.rows().length, extend);
    else if (key === "left") {
      if (row?.expanded) void this.unfold(row, false);
      else if (row && folderOf(row.path) !== this.root) this.choose(folderOf(row.path));
    } else if (key === "right") {
      if (row?.dir && !row.expanded) void this.unfold(row, true);
      else if (row?.expanded) this.step(1, false);
    } else if (key === "enter" || key === "cmd-down") void this.open(row, true);
    else if (key === "space") void this.open(row, false);
    else if (key === "cmd-up") this.choose(folderOf(this.cursor));
    else if (key === "cmd-enter") void (row && !row.dir && this.openSide(row.path));
    else if (key === "f2") this.rename();
    else if (key === "cmd-backspace") void this.trash();
    else if (key === "cmd-n") void this.startNew("file");
    else if (key === "cmd-a") this.chooseEvery();
    else if (key === "cmd-c" || key === "cmd-x") this.copy(key === "cmd-x");
    else if (key === "cmd-v") void this.paste();
    else if (key === "cmd-d") void this.duplicate();
    else if (key === "cmd-z") void this.undo("undo");
    else if (key === "shift-cmd-z") void this.undo("redo");
    else if (key === "alt-cmd-c" || key === "shift-alt-cmd-c") this.copyPaths(cx, key !== "alt-cmd-c");
    else if (key === "shift-f10" || key === "menu") void this.menuAtCursor();
    else if (key === "escape") this.leave();
    else if (typed && !/\s/.test(typed)) this.jump(typed, cx);
  }

  chooseEvery() {
    this.chosen = new Set(this.rows().map((one) => one.path).filter(Boolean));
    this.carry();
    this.cx.notify();
  }

  /** Escape lets go of one thing at a time, the keyboard last. */
  leave() {
    if (this.cut.length > 0) this.cut = [];
    else if (this.chosen.size > 1) return this.choose(this.cursor);
    else this.list.leave();
    this.cx.notify();
  }

  // ---- opening ----

  /** `keep`: it stays open, and has the keyboard. Else it is a look at it, and the tree keeps the keyboard. */
  async open(file, keep) {
    if (!file) return;
    if (file.dir) return this.unfold(file, !file.expanded);
    // the core has a tab only once its file is read: before that, the second of two clicks would open it again
    if (keep) await this.looking;
    const own = this.ide.send({ type: "file.open", path: file.path, ...(!keep && { preview: true }) });
    if (!keep) this.looking = own;
    if (went(await own) && keep) this.list.leave();
  }

  /** A folder that stays shut says why. */
  async unfold({ path, name }, expanded) {
    const why = await this.tree.expand(path, expanded);
    if (why) toast(`${name}: ${why}`, "warning");
  }

  /** In the pane beside, or in a new one. */
  async openSide(path) {
    if (went(await openFile(this.ide.send, { path }, true))) this.list.leave();
  }

  async openAll(paths) {
    for (const path of paths) if (!went(await this.ide.send({ type: "file.open", path }))) return;
    this.list.leave();
  }

  /** The first of what the filter finds, which the core sorts by how well it matches. It may still look. */
  async openBest() {
    this.waiting?.cancel();
    const text = this.filter.value().trim();
    this.best = text;
    if (text && this.tree.found.text !== text) return this.refresh();
    this.best = "";
    const [first] = this.rows();
    if (text && first?.path) await this.open(first, true);
  }

  async compare(path) {
    if (!can("changes.diff_file")) return;
    const opened = await this.ide.send({ type: "file.open", path, preview: true });
    if (opened.end === "ok") await this.ide.send({ type: "changes.diff_file", tab: opened.reply.tab, with: "head" });
  }

  /** Marks a file and has it in view, whatever folders it is in. `quiet`: it was not asked for just now. */
  async reveal(path, quiet = false) {
    if (!withinDir(path, this.root)) {
      if (!quiet) toast(`${baseName(path)} is not in this checkout`, "info");
      return;
    }
    if (this.filter.value()) {
      if (quiet) return; // the user is looking for something
      this.filter.set_value("");
      await this.refresh();
    }
    await this.tree.show(path);
    if (this.at(path) >= 0) this.choose(path);
    else if (!quiet) toast(`${baseName(path)} is not shown here`, "info");
  }

  /** The file in front. The store has no path of it, so the core is asked. */
  async revealActive(quiet = false) {
    const file = fileTab(store.getState());
    if (!file) return;
    if (this.root !== this.ide.root()) await this.refresh();
    if (file.tab === fileTab(store.getState())?.tab) await this.reveal(file.path, quiet);
  }

  /** What the window's own actions ask (`ui.explorer_ask`). */
  asked(what) {
    if (what === "focus") {
      this.list.focus();
      if (this.at(this.cursor) < 0) this.step(1, false);
    } else if (what === "reveal") void this.revealActive();
    else if (what === "finder") {
      const [path] = this.chosen;
      if (this.chosen.size === 1 && this.root === this.ide.root() && this.file(path) && can("file.reveal_outside")) void this.ide.send({ type: "file.reveal_outside", path });
    } else if (what === "collapse") this.tree.collapse();
    else this.ide.ask();
  }

  // ---- names ----

  async startNew(op, base = this.folder()) {
    if (!can(op === "folder" ? "file.create_folder" : "file.create")) return;
    if (this.filter.value()) {
      this.filter.set_value(""); // its row is in the tree
      await this.refresh();
    }
    if (base !== this.root) await this.tree.expand(base, true);
    this.startNaming({ op, base, from: "" });
  }

  rename(path = this.cursor) {
    if (can("file.move") && this.at(path) >= 0) this.startNaming({ op: "rename", base: folderOf(path), from: path });
  }

  startNaming({ op, base, from }) {
    this.naming = { op, base, from, sending: false, error: "" };
    this.lines = null;
    const name = baseName(from);
    const at = from ? this.at(from) : this.rows().findIndex((one) => one.naming);
    this.list.reveal(at);
    this.name.set_value(name);
    this.name.focus();
    // what comes after the dot mostly stays
    if (name) this.name.select_start(this.file(from).dir || name.lastIndexOf(".") <= 0 ? name.length : name.lastIndexOf("."));
    this.cx.notify();
  }

  dropNaming() {
    this.naming = null;
    this.lines = null;
  }

  leaveNaming() {
    this.dropNaming();
    this.list.focus();
    this.cx.notify();
  }

  /** `sure`: by Enter. A click elsewhere takes a name that is good, and lets go of one that is not. */
  async finishNaming(sure) {
    const { naming, root } = this;
    if (!naming || naming.sending) return;
    const name = this.name.value().trim();
    const { op, base, from } = naming;
    if (!name || name === baseName(from) || (!sure && naming.error)) {
      if (sure) return this.leaveNaming();
      this.dropNaming();
      return this.cx.notify();
    }
    if (naming.error) return;
    const path = `${base}/${name}`;
    naming.sending = true;
    this.cx.notify();
    const [made] = op === "rename" ? await this.ops.move(root, [{ from, to: path }]) : [await this.ops.create(root, path, op === "folder")];
    naming.sending = false;
    if (this.naming !== naming || this.root !== root) return;
    if (!made) {
      // the name stays, to be made another
      if (sure) this.name.focus();
      return this.cx.notify();
    }
    this.dropNaming();
    if (sure) this.list.focus();
    await this.tree.show(made);
    this.choose(made);
    if (op === "file") await this.open({ path: made, dir: false }, sure);
  }

  // ---- files ----

  async trash(paths = this.together()) {
    if (paths.length === 0) return;
    if (await this.ops.trash(this.root, paths)) toast(`${plural(paths.length, baseName(paths[0]))} moved to the Trash. ⌘Z in the Explorer brings ${paths.length === 1 ? "it" : "them"} back.`, "info");
    await this.refresh();
  }

  async duplicate(paths = this.together()) {
    if (paths.length === 0) return;
    this.shown(await this.ops.copy(this.root, paths.map((path) => ({ from: path, to: path, unique: true }))));
  }

  /** @param {"undo" | "redo"} way */
  async undo(way) {
    const { root } = this;
    if (!this.ops.next(root, way)) return toast(way === "undo" ? "Nothing to undo" : "Nothing to do again", "info");
    await this.shown(await this.ops.back(root, way));
  }

  /** Shows what an operation made or moved. */
  async shown(paths) {
    await this.refresh();
    if (paths.length === 0) return;
    for (const folder of new Set(paths.filter((path) => withinDir(path, this.root)).map(folderOf))) await this.tree.show(`${folder}/.`);
    this.chooseAll(paths);
  }

  /** On the clipboard, the Finder's too. A cut one stays where it is until it is pasted. */
  copy(cut) {
    const paths = this.together();
    if (paths.length === 0) return;
    copyFiles(paths);
    this.cut = cut ? paths : [];
    this.cx.notify();
  }

  async paste(folder = this.folder()) {
    const files = await copiedFiles();
    if (files.length === 0) return toast("There are no files on the clipboard", "info");
    const isCut = this.cut.length === files.length && files.every((path, i) => path === this.cut[i]);
    // a folder that is copied and still chosen goes beside itself
    const into = files.includes(folder) ? folderOf(folder) : folder;
    const placed = await this.put(files, into, !isCut);
    if (isCut && placed.length > 0) {
      this.cut = [];
      copyFiles(placed); // where they are now
    }
  }

  /** Files that were dropped on a folder, or on a file of one: they move there within the checkout, others are copied. */
  async drop(paths, folder, copy) {
    const files = paths.filter((path) => !path.startsWith("/deckhand-tab/"));
    if (files.length > 0) await this.put(files, folder, copy || !files.every((path) => withinDir(path, this.root)));
  }

  /** @returns {Promise<string[]>} where they are now */
  async put(paths, folder, copy) {
    const { root } = this;
    const problem = placeProblem(paths, folder);
    if (problem) {
      toast(problem, "warning");
      return [];
    }
    if (!can(copy ? "file.copy" : "file.move")) return [];
    const ended = await this.ide.send({ type: "file.list", path: folder, ignored: true });
    if (ended.end !== "ok" || this.root !== root || this.ide.root() !== root) return [];
    if (ended.reply.problem || ended.reply.more) {
      toast(ended.reply.problem || "Not all names could be read", "warning");
      return [];
    }
    const names = ended.reply.entries.map((one) => one.name);
    const places = placesIn(paths, folder, names, copy);
    const clashes = places.filter((one) => one.clash);
    const answer = clashes.length > 0 ? await this.askClash(clashes, places.length, folder) : "keep";
    // The checkout on screen can change before the tree has refreshed.
    if (!answer || this.root !== root || this.ide.root() !== root) return [];
    const there = new Map(names.map((name) => [sameName(name), `${folder}/${name}`]));
    if (answer === "replace") {
      const old = clashes.map((one) => there.get(sameName(baseName(one.to)))).filter(Boolean);
      if (old.length > 0 && !(await this.ops.trash(root, old))) return [];
      // (of two with one name the second is still kept beside the first)
      const seen = new Set();
      for (const one of places) {
        const name = sameName(baseName(one.to));
        one.clash = one.clash && seen.has(name);
        seen.add(name);
      }
    }
    const taken = [...names];
    const wanted = places
      .filter((one) => !(one.clash && answer === "skip"))
      .map(({ from, to, clash, own }) => {
        if (copy) return { from, to, unique: clash || own };
        const name = clash ? freeName(baseName(to), taken) : baseName(to);
        taken.push(name);
        return { from, to: `${folder}/${name}` };
      });
    if (wanted.length === 0) return [];
    const placed = copy ? await this.ops.copy(root, wanted) : await this.ops.move(root, wanted);
    if (answer === "replace") await this.ops.putBack(root, wanted.slice(placed.length).flatMap((one) => there.get(sameName(baseName(one.to))) ?? []));
    await this.shown(placed);
    return placed;
  }

  dismissQuestions() {
    this.clash?.answer("");
    this.unsaved?.answer(null);
    this.clash = this.unsaved = null;
    this.asking.dismiss();
    this.saving.dismiss();
  }

  /** Asks once for all of them. @returns {Promise<"keep" | "replace" | "skip" | "">} */
  askClash(clashes, count, folder) {
    this.clash?.answer("");
    return new Promise((answer) => {
      this.clash = { clashes, count, folder, answer };
      this.asking.open();
      this.cx.notify();
    });
  }

  answerClash(answer, cx) {
    const { clash } = this;
    this.clash = null;
    clash?.answer(answer);
    cx.notify();
  }

  /** Asks whether they are saved first. @param {string[]} files @param {boolean} renames @param {() => Promise<Move>} go runs in the press that says so: the window takes it from no other @returns {Promise<Move>} */
  askSave(files, renames, go) {
    this.unsaved?.answer(null);
    return new Promise((answer) => {
      this.unsaved = { files, renames, go, answer };
      this.saving.open();
      this.cx.notify();
    });
  }

  // ---- the menu ----

  copyPaths(cx, relative) {
    const paths = this.targets();
    if (paths.length === 0) return;
    cx.write_to_clipboard(paths.map((path) => (relative ? path.slice(this.root.length + 1) : path)).join("\n"));
    toast(paths.length === 1 ? "Path copied" : `${paths.length} paths copied`, "success");
  }

  async addToPrompt(paths) {
    const state = store.getState();
    const agent = agentHere(state);
    const text = pathsToType(paths, { agent: true, cwd: state.views.sessions?.[sessionOn(state)]?.folder });
    if (!text) return toast("A name has a character that cannot be typed", "warning");
    if (agent && went(await this.ide.send({ type: "terminal.send_text", tab: agent.tab, text, generated: true }))) toast("Added to the prompt", "success");
  }

  async showMenu(path, x, y) {
    if (path && !this.chosen.has(path)) this.choose(path, "one", false);
    else if (path) this.cursor = path;
    this.list.focus();
    const files = await copiedFiles();
    this.items = path ? this.fileItems(this.file(path), files.length > 0) : this.emptyItems(files.length > 0);
    this.menu.open(this.items.map(({ on, ...item }) => item), x, y);
    this.cx.notify();
  }

  menuAtCursor() {
    const { x, y, scrolled } = this.list.bounds();
    return this.showMenu(this.cursor, x + ROW, y + Math.max(0, this.at(this.cursor) + 1) * ROW - scrolled);
  }

  /** @returns {Item[]} */
  fileItems(file, pasting) {
    if (!file) return [];
    const { path, dir } = file;
    const paths = this.targets();
    const one = paths.length === 1;
    const files = paths.filter((each) => !this.file(each)?.dir);
    const folder = dir ? path : folderOf(path);
    const status = this.statuses().get(this.fromRepo(path));
    const { send } = this.ide;
    return [
      ...(one
        ? dir
          ? []
          : [
              { id: "open", label: "Open", shortcut: "enter", icon: "file", disabled: !can("file.open"), on: () => void this.open(file, true) },
              { id: "open-side", label: "Open to the side", shortcut: "cmd-enter", icon: "split-h", disabled: !can("file.open"), on: () => void this.openSide(path) },
              { id: "compare", label: "Compare with HEAD", icon: "replace", disabled: !can("file.open") || !can("changes.diff_file") || !status || ["untracked", "added"].includes(status), on: () => void this.compare(path) },
            ]
        : [{ id: "open", label: `Open ${files.length} ${files.length === 1 ? "file" : "files"}`, icon: "file", disabled: !can("file.open") || files.length === 0, on: () => void this.openAll(files) }]),
      ...this.newItems(folder, !(one && dir)),
      { id: "cut", label: "Cut", shortcut: "cmd-x", separated: true, on: () => this.copy(true) },
      { id: "copy", label: "Copy", shortcut: "cmd-c", icon: "copy", on: () => this.copy(false) },
      { id: "paste", label: "Paste", shortcut: "cmd-v", disabled: !pasting || !can("file.list") || !can(this.cut.length ? "file.move" : "file.copy"), on: () => void this.paste(folder) },
      { id: "duplicate", label: "Duplicate", shortcut: "cmd-d", disabled: !can("file.copy"), on: () => void this.duplicate() },
      { id: "copy-path", label: one ? "Copy path" : "Copy paths", shortcut: "alt-cmd-c", separated: true, on: (cx) => this.copyPaths(cx, false) },
      { id: "copy-relative", label: one ? "Copy relative path" : "Copy relative paths", shortcut: "shift-alt-cmd-c", on: (cx) => this.copyPaths(cx, true) },
      { id: "reveal", label: "Reveal in Finder", icon: "external-link", disabled: !one || !can("file.reveal_outside"), on: () => void send({ type: "file.reveal_outside", path }) },
      { id: "prompt", label: "Add to the prompt", icon: "bot", disabled: !can("terminal.send_text") || !agentHere(store.getState()), on: () => void this.addToPrompt(paths) },
      { id: "rename", label: "Rename", shortcut: "f2", icon: "pencil", disabled: !one || !can("file.move"), separated: true, on: () => this.rename(path) },
      { id: "trash", label: one ? "Move to Trash" : `Move ${paths.length} items to Trash`, shortcut: "cmd-backspace", icon: "delete", danger: true, disabled: !can("file.trash"), on: () => void this.trash() },
    ];
  }

  /** @returns {Item[]} */
  newItems(folder, separated) {
    return [
      { id: "new-file", label: "New file", shortcut: "cmd-n", icon: "file-plus", disabled: !can("file.create"), separated, on: () => void this.startNew("file", folder) },
      { id: "new-folder", label: "New folder", icon: "folder-plus", disabled: !can("file.create_folder"), on: () => void this.startNew("folder", folder) },
      { id: "terminal", label: "Open terminal here", icon: "terminal", disabled: !can("shell.open") || !sessionHere(store.getState()), on: () => void this.ide.send({ type: "shell.open", session: sessionOn(store.getState()), folder }) },
    ];
  }

  /** On the space under the files: what is for all of them. */
  emptyItems(pasting) {
    const { root } = this;
    return [
      ...this.newItems(root, false),
      { id: "paste", label: "Paste", shortcut: "cmd-v", disabled: !pasting || !can("file.list") || !can(this.cut.length ? "file.move" : "file.copy"), separated: true, on: () => void this.paste(root) },
      { id: "reveal", label: "Reveal in Finder", icon: "external-link", disabled: !can("file.reveal_outside"), on: () => void this.ide.send({ type: "file.reveal_outside", path: root }) },
    ];
  }

  /** Behind the `⋯` over the tree: how it is shown, and what was done last. */
  viewItems() {
    const state = store.getState();
    const hidden = state.views.file_tree?.hide_ignored === true;
    const [undo, redo] = [this.ops.next(this.root, "undo"), this.ops.next(this.root, "redo")];
    return [
      { id: "ignored", label: "Show ignored files", checked: !hidden, disabled: !can("file_tree.hide_ignored"), on: () => void this.showIgnored(hidden) },
      { id: "follow", label: "Follow the open file", checked: state.ui.ide_follow === true, on: () => setUi({ ide_follow: state.ui.ide_follow === true ? null : true }) },
      { id: "reveal-active", label: "Show the open file", disabled: !fileTab(state), on: () => void this.revealActive() },
      { id: "undo", label: undo ? `Undo: ${undo}` : "Undo", shortcut: "cmd-z", disabled: !undo, separated: true, on: () => void this.undo("undo") },
      { id: "redo", label: redo ? `Redo: ${redo}` : "Redo", shortcut: "shift-cmd-z", disabled: !redo, on: () => void this.undo("redo") },
      { id: "refresh", label: "Refresh", icon: "refresh-cw", separated: true, on: () => this.ide.ask() },
    ];
  }

  showViewMenu(cx) {
    const { x, y, width } = this.list.bounds();
    this.items = this.viewItems();
    this.menu.open(this.items.map(({ on, ...item }) => item), x + width, y);
    cx.notify();
  }

  async showIgnored(on) {
    if (went(await this.ide.send({ type: "file_tree.hide_ignored", hide: !on }))) await this.refresh();
  }

  // ---- drawing ----

  /** Git's paths start at the repository, which may be a folder above the checkout. */
  fromRepo(path) {
    return path.slice((this.ide.repo() || this.root).length + 1);
  }

  /** Git's word on each path. */
  statuses() {
    const changed = this.ide.changed();
    if (this.known?.changed !== changed) this.known = { changed, statuses: statusByPath(changed) };
    return this.known.statuses;
  }

  row(file, focused, cut) {
    if (file.more) return TreeRow.new("file-more", "", "ellipsis").note(file.more);
    if (file.wrong) return TreeRow.new("file-wrong", file.name, "circle-alert").depth(file.depth).ink("danger");
    if (file.naming) return TreeRow.new("file-new", this.naming.op === "folder" ? "New folder" : "New file", file.dir ? "folder" : "file").depth(file.depth).field(this.nameField());
    const { path, rel, name, dir, depth, expanded = false, ignored } = file;
    const folder = dir ? path : folderOf(path);
    const chosen = this.chosen.has(path);
    const status = this.statuses().get(this.fromRepo(path));
    const [ink, letter] = statusMark(status);
    const together = chosen && this.chosen.size > 1;
    const row = TreeRow.new(`file:${path}`, name, fileIcon({ name, dir, expanded }), ...(together ? [this.list] : []))
      .depth(depth)
      .selected(chosen)
      .cursor(focused && path === this.cursor)
      .faded(ignored === true || cut.has(path))
      .busy(this.ops.busy.includes(path))
      .on_click(({ modifiers, click_count }) => this.click(file, modifiers, click_count))
      .on_menu((x, y) => void this.showMenu(path, x, y))
      .on_drop((paths, copy) => void this.drop(paths, folder, copy));
    if (dir) row.folder(expanded);
    if (ink) row.ink(ink);
    if (letter) row.letter(letter);
    if (status === "folder") row.dot();
    if (this.tree.query && rel !== name) row.note(rel.slice(0, -name.length - 1));
    if (this.naming?.op === "rename" && this.naming.from === path) return row.field(this.nameField());
    return together ? row : row.drag(path);
  }

  click(file, { platform, shift }, count) {
    if (platform || shift) return this.choose(file.path, shift ? "range" : "more", false);
    // the second click of two on a folder is not to close it again
    if (count > 1 && file.dir) return;
    this.choose(file.path, "one", false);
    void this.open(file, count > 1);
  }

  nameField() {
    const { op, sending, error } = this.naming;
    return Input.new(this.name).label(op === "rename" ? "New name" : op === "folder" ? "Name of the new folder" : "Name of the new file").size("sm").invalid(error !== "").disabled(sending);
  }

  /** What is in the place of the rows when there are none. */
  nothing() {
    const { loading, error } = this.tree.state();
    if (loading) return EmptyState.new("Reading the files…").icon("folder");
    if (error) return EmptyState.new("The files could not be read").icon("folder").description(error);
    if (this.tree.query) return EmptyState.new(`No file matches “${this.tree.query}”`).icon("search");
    const hidden = store.getState().views.file_tree?.hide_ignored === true;
    return EmptyState.new("No files here").icon("folder").description(hidden ? "Ignored files are hidden." : "").action(Button.new("files-first").label("New file").disabled(!can("file.create")).on_click(() => void this.startNew("file", this.root)));
  }

  toolbar() {
    const small = (id, icon, label, on) => IconButton.new(id, icon, label).size("sm").variant("ghost").on_click(on);
    return Row.new()
      .flex_none()
      .spacing("xs").flex_wrap()
      .inset("sm", "sm")
      .child(
        SearchInput.new(this.filter)
          .label("Filter files")
          .clearable()
          .size("sm")
          .on_step((by) => {
            if (by < 0) return;
            this.list.focus();
            if (this.at(this.cursor) < 0) this.step(1, false);
          })
          .flex_1().flex_basis(132)
          .min_w_0(),
      )
      .child(Row.new().spacing("xxs").flex_none()
        .child(small("files-new-file", "file-plus", "New file (⌘N in the list)", () => void this.startNew("file")).disabled(!can("file.create")))
        .child(small("files-new-folder", "folder-plus", "New folder", () => void this.startNew("folder")).disabled(!can("file.create_folder")))
        .child(small("files-collapse", "chevrons-down-up", "Collapse all folders", () => this.tree.collapse()))
        .child(small("files-more", "ellipsis", "View and undo", (_, cx) => this.showViewMenu(cx))));
  }

  render() {
    const rows = this.rows();
    const count = rows.length;
    const first = Math.min(this.first, Math.max(0, count - 1));
    const focused = this.list.is_focused();
    const cut = new Set(this.cut);
    const list = TreeList.new(this.list, "Files")
      .keys(KEYS)
      .rows(count, first)
      .on_range((from, to, cx) => {
        this.first = Math.max(0, from - AROUND);
        this.end = to + AROUND;
        cx.notify();
      })
      .on_key((key, typed, cx) => this.key(key, typed, cx))
      .on_menu((x, y) => void this.showMenu("", x, y))
      .on_drop((paths, copy) => void this.drop(paths, this.root, copy))
      .children(rows.slice(first, this.end).map((file) => this.row(file, focused, cut)));
    return [
      this.toolbar(),
      ...(count === 0 ? [Stack.new().flex_none().child(this.nothing())] : []),
      Stack.new().flex_1().min_h_0().w_full().inset("xs", "none").child(list),
    ];
  }

  /** Its menu and its question, over everything. They are drawn whichever tab the drawer shows. */
  layers() {
    const { clashes = [], count = 0, folder = "" } = this.clash ?? {};
    const one = clashes.length === 1;
    const where = folder === this.root ? baseName(this.root) : folder.slice(this.root.length + 1);
    const names = clashes.slice(0, 3).map((clash) => `“${baseName(clash.to)}”`).join(", ");
    const say = (answer) => (_, cx) => {
      const { clash } = this;
      this.asking.commit();
      if (clash) this.clash = clash; // (its closing let go of it)
      this.answerClash(answer, cx);
    };
    const { files = [], renames = true, go, answer } = this.unsaved ?? {};
    const save = (yes) => {
      if (!answer || this.unsaved?.answer !== answer) return;
      this.unsaved = null;
      answer(yes ? go() : null);
    };
    return [
      ConfirmModal.new(this.saving, files.length === 1 ? `${baseName(files[0])} has unsaved changes` : `${files.length} files have unsaved changes`, "Text that is not saved cannot go along.")
        .confirm_label(renames ? "Save and rename" : "Save and move")
        .on_confirm(() => save(true))
        .on_close((yes) => void (!yes && save(false))),
      ContextMenu.new(this.menu).on_run((id, cx) => void this.items.find((item) => item.id === id)?.on(cx)),
      FormModal.new(this.asking, one ? `${names} is in ${where} already` : `${clashes.length} names are in ${where} already`)
        .child(Text.new(`${one ? "" : `${names}${clashes.length > 3 ? ` and ${clashes.length - 3} more` : ""}. `}What is replaced goes to the Trash.`).ink("muted").wrap())
        .width(480)
        .footer_action(
          Row.new()
            .spacing("xs")
            .child(Button.new("clash-replace").label("Replace").variant("danger").size("lg").on_click(say("replace")))
            .when(count > clashes.length || !one, (row) => row.child(Button.new("clash-skip").label(one ? "Skip it" : "Skip them").size("lg").on_click(say("skip")))),
        )
        .submit_label(one ? "Keep both" : "Keep all")
        .on_submit((cx) => say("keep")(null, cx))
        .on_close((committed, cx) => void (!committed && this.answerClash("", cx))),
    ];
  }
}
