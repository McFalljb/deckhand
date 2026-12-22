// The files of the checkout while the session's own panes are on screen. The core streams a file tree for
// its Files tab only, and that tab puts the project's files in the place of the session: so the drawer asks
// for each folder it shows itself, and draws rows of the same shape.

import { command } from "deckhand";
import { store } from "../../lib/store.js";

const FOUND_MAX = 200;
/** As many rows as are drawn: a folder can have any number of files. */
const ROWS_MAX = 600;
/** Before it asks again while the core still reads the files. */
const READING = 400;

/** @typedef {{ hash: string, entries: { name: string, kind: string, ignored?: boolean }[], error: string }} Folder */

export class Tree {
  /** @param {any} cx one that is good across an `await` */
  constructor(cx) {
    this.cx = cx;
    this.root = "";
    this.query = "";
    this.ignored = true;
    this.reset();
  }

  reset() {
    /** What the core said of each folder, by its path. @type {Map<string, Folder>} */
    this.folders = new Map();
    this.open = new Set();
    this.found = { text: "", paths: [], more: false, error: "" };
    /** Which question this is: an answer to an older one is dropped. */
    this.gen = (this.gen ?? 0) + 1;
  }

  /**
   * Reads what is shown again, and all of it anew where the checkout or what is left out is another. With a
   * `query` that is the files whose path has every word of it.
   */
  async refresh(root, query = "") {
    const ignored = store.getState().files?.hide_ignored !== true;
    if (root !== this.root) this.reset();
    else if (ignored !== this.ignored) this.folders.clear();
    const asked = query !== this.query;
    Object.assign(this, { root, ignored, query });
    if (asked) this.cx.notify();
    if (!root) return;
    if (query) await this.find();
    else await Promise.all([root, ...this.open].map((path) => this.read(path)));
  }

  async read(path) {
    const { gen, ignored } = this;
    const since = this.folders.get(path)?.hash;
    const { ok, data, error } = await command({ type: "list_dir", path, ignored, ...(since && { since }) });
    if (gen !== this.gen || ignored !== this.ignored || (ok && data?.same)) return;
    // one that was read once and is gone leaves its parent's list too
    if (!ok && path !== this.root) this.open.delete(path);
    this.folders.set(path, { hash: ok ? (data?.hash ?? "") : "", entries: ok ? (data?.entries ?? []) : [], error: ok ? "" : error || "The folder could not be read" });
    this.cx.notify();
  }

  expand(path, expanded) {
    if (expanded) this.open.add(path);
    else for (const one of [...this.open]) if (one === path || one.startsWith(`${path}/`)) this.open.delete(one);
    this.cx.notify();
    if (expanded) void this.read(path);
  }

  collapse() {
    this.open.clear();
    this.cx.notify();
  }

  async find() {
    const { gen, root, query } = this;
    const wanted = () => gen === this.gen && query === this.query;
    const { ok, data, error } = await command({ type: "find_files", root, query, limit: FOUND_MAX });
    if (!wanted()) return;
    if (ok && data?.loading) return void this.cx.timer.after(READING, () => void (wanted() && this.find()));
    this.found = { text: query, paths: ok ? (data?.paths ?? []) : [], more: data?.more === true, error: ok ? "" : error || "The files could not be searched" };
    this.cx.notify();
  }

  /** What there is to draw, as `files` of the core's view has it. */
  view() {
    const { root, query, found } = this;
    if (query) {
      const visible = found.text === query ? found.paths.map((rel) => ({ path: `${root}/${rel}`, rel, name: rel.split("/").pop() })) : [];
      return { filter: query, loading: found.text !== query, error: found.text === query ? found.error : "", visible: found.more && visible.length > 0 ? [...visible, { more: 1, note: "There are others: use more words" }] : visible };
    }
    const top = this.folders.get(root);
    const visible = [];
    const walk = (folder) => {
      for (const { name, kind, ignored } of this.folders.get(folder)?.entries ?? []) {
        const path = `${folder}/${name}`;
        const dir = kind === "dir";
        const expanded = dir && this.open.has(path);
        visible.push({ path, rel: path.slice(root.length + 1), name, dir, expanded, ignored });
        if (expanded) walk(path);
      }
    };
    walk(root);
    const more = visible.length - ROWS_MAX;
    return { filter: "", loading: !top, error: top?.error ?? "", visible: more > 0 ? [...visible.slice(0, ROWS_MAX), { more }] : visible };
  }
}
