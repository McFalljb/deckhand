// The files of the checkout as rows. The core streams a file tree for its Files tab only, and that tab
// puts the project's files in the place of the session: so the drawer asks for each folder it shows itself.

import { whyNot } from "../settings/model.js";
import { ask } from "./send.js";
import { store } from "deckhand";
import { baseName, folderOf, withinDir } from "./model.js";

const FOUND_MAX = 200;
/** Before it asks again while the core still reads the files. */
const READING = 400;

/** Whether the core said again what it had said. */
const isSame = (a, b) => JSON.stringify(a) === JSON.stringify(b);

/** @typedef {{ entries: import("../../lib/protocol.gen.js").FileEntry[], error: string }} Folder */
/** `more`: words in the place of a file. `naming`: a new one, whose name is being written. `wrong`: what is wrong with that name. @typedef {{ path: string, rel: string, name: string, dir: boolean, depth: number, expanded?: boolean, ignored?: boolean, more?: string, naming?: boolean, wrong?: boolean }} File */

export class Tree {
  /**
   * @param {import("gpui-kit").AsyncContext} cx one that is good across an `await`
   * @param {() => void} changed when there are other rows than before
   */
  constructor(cx, changed) {
    this.cx = cx;
    this.changed = () => {
      this.drawn = null;
      changed();
    };
    this.root = "";
    this.query = "";
    this.ignored = true;
    /** The open folders of each checkout: it has them still when it comes back. @type {Map<string, Set<string>>} */
    this.opened = new Map();
    /** When a reading of the open folders ended last. */
    this.ended = 0;
    this.reset();
  }

  reset() {
    this.retry?.cancel();
    /** The timer that asks for the found files again, while the core still reads them. */
    this.retry = undefined;
    /** What the core said of each folder, by its path. @type {Map<string, Folder>} */
    this.folders = new Map();
    this.found = { text: "", paths: [], more: false, error: "" };
    /** The rows, until something of them changes. @type {File[] | null} */
    this.drawn = null;
    /** Which question this is: an answer to an older one is dropped. */
    this.gen = (this.gen ?? 0) + 1;
    /** The reading of the open folders that is under way, and the one after it. @type {Promise<void> | undefined} */
    this.reading = undefined;
    /** @type {Promise<void> | undefined} */
    this.next = undefined;
  }

  get open() {
    if (!this.opened.has(this.root)) this.opened.set(this.root, new Set());
    return this.opened.get(this.root);
  }

  /**
   * Reads what is shown again, and all of it anew where the checkout or what is left out is another. With a
   * `query` that is the files whose path has every word of it.
   */
  async refresh(root, query = "") {
    const ignored = store.getState().views.file_tree?.hide_ignored !== true;
    if (root !== this.root) this.reset();
    else if (ignored !== this.ignored) this.folders.clear();
    const asked = query !== this.query || root !== this.root;
    Object.assign(this, { root, ignored, query });
    if (asked) this.changed();
    if (!root) return;
    if (query) await (asked || !this.retry ? this.find() : undefined); // it is asked again by itself
    else await this.readOpen();
  }

  /** One reading at a time, and one more for all that asked meanwhile: the core reads each folder on the thread it does everything on. */
  readOpen() {
    const { gen, reading } = this;
    if (reading)
      return (this.next ??= reading.then(() => {
        if (gen !== this.gen) return; // (another checkout has readings of its own)
        this.next = undefined;
        return this.readOpen();
      }));
    const own = Promise.all([this.root, ...this.open].map((path) => this.read(path))).then(() => {
      if (this.reading !== own) return;
      this.reading = undefined;
      this.ended = Date.now();
    });
    return (this.reading = own);
  }

  async read(path) {
    const { gen, ignored } = this;
    const ended = await ask({ type: "file.list", path, ignored });
    if (gen !== this.gen || ignored !== this.ignored) return;
    const data = ended.end === "ok" ? ended.reply : undefined;
    const error = data ? data.problem ?? "" : whyNot(ended) || "The folder could not be read";
    const folder = { entries: data?.entries ?? [], error };
    const closed = error && !folder.entries.length && path !== this.root && this.open.delete(path);
    const same = isSame(folder, this.folders.get(path));
    this.folders.set(path, folder);
    if (closed || !same) this.changed();
    return folder.error;
  }

  /** @returns {Promise<string | undefined>} once its files are there, or why they are not */
  async expand(path, expanded) {
    if (expanded) this.open.add(path);
    else for (const one of [...this.open]) if (withinDir(one, path)) this.open.delete(one);
    this.changed();
    if (expanded) return this.read(path);
  }

  collapse() {
    this.open.clear();
    this.changed();
  }

  /** Opens the folders a path is in. */
  async show(path) {
    const folders = [];
    for (let folder = folderOf(path); folder !== this.root && withinDir(folder, this.root); folder = folderOf(folder)) folders.push(folder);
    for (const folder of folders) this.open.add(folder);
    await Promise.all([this.root, ...folders].map((folder) => this.read(folder)));
    this.changed();
  }

  async find() {
    this.retry?.cancel();
    this.retry = undefined;
    const { gen, root, query } = this;
    const wanted = () => gen === this.gen && query === this.query;
    const ended = await ask({ type: "file.find", root, query, limit: FOUND_MAX });
    const data = ended.end === "ok" ? ended.reply : undefined;
    if (!wanted()) return;
    if (data?.loading) {
      this.retry?.cancel(); // another answer may have come first
      this.retry = this.cx.timer.after(READING, () => void (wanted() && this.find()));
      return;
    }
    const found = { text: query, paths: data?.paths ?? [], more: data?.more > 0, error: data ? data.problem ?? "" : whyNot(ended) || "The files could not be searched" };
    if (isSame(found, this.found)) return;
    this.found = found;
    this.changed();
  }

  /** What there is to draw. @returns {File[]} */
  rows() {
    return (this.drawn ??= this.query ? this.foundRows() : this.treeRows());
  }

  foundRows() {
    const { root, query, found } = this;
    if (found.text !== query) return [];
    const rows = found.paths.map((rel) => ({ path: `${root}/${rel}`, rel, name: baseName(rel), dir: false, depth: 0 }));
    return found.more && rows.length > 0 ? [...rows, { path: "", rel: "", name: "", dir: false, depth: 0, more: "There are others: use more words" }] : rows;
  }

  treeRows() {
    const { root, open } = this;
    const rows = [];
    const walk = (folder, depth) => {
      for (const { name, kind, git } of this.folders.get(folder)?.entries ?? []) {
        const path = `${folder}/${name}`;
        const dir = kind === "folder";
        const expanded = dir && open.has(path);
        rows.push({ path, rel: path.slice(root.length + 1), name, dir, depth, expanded, ignored: git === "ignored" });
        if (expanded) walk(path, depth + 1);
      }
    };
    walk(root, 0);
    return rows;
  }

  /** Whether the rows are still to come, and why there are none. */
  state() {
    const { query, found } = this;
    if (query) return { loading: found.text !== query, error: found.text === query ? found.error : "" };
    const top = this.folders.get(this.root);
    return { loading: !top, error: top?.error ?? "" };
  }
}
