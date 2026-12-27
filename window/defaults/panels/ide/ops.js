// What is done to the files of a checkout, and how it is undone. Every step is a command of the core's,
// which checks the paths and writes over nothing.

import { fileStamps, toast } from "deckhand";
import { saveAndRename } from "./send.js";
import { baseName, folderOf, withinDir } from "./model.js";

const UNDO_MAX = 20;

/** Those that are not in another of them: a folder takes with it what is in it. @param {string[]} paths */
export const outermost = (paths) => {
  const all = new Set(paths);
  const isIn = (path) => {
    for (let folder = folderOf(path); folder; folder = folderOf(folder)) if (all.has(folder)) return true;
    return false;
  };
  return [...all].filter((path) => path && !isIn(path));
};

/** macOS takes `A.txt` and `a.txt` for one name, and an é for one however it is written. */
export const sameName = (name) => name.normalize("NFC").toLowerCase();

/**
 * Where each of `paths` goes in `folder`, and which of their names are taken there or by one before it.
 * One that is there already is copied beside itself; it is not moved.
 * @param {string[]} paths @param {string} folder @param {string[]} names what is in it @param {boolean} copy
 */
export function placesIn(paths, folder, names, copy) {
  const taken = new Set(names.map(sameName));
  return outermost(paths)
    .filter((from) => copy || folderOf(from) !== folder)
    .map((from) => {
      const own = folderOf(from) === folder;
      const name = sameName(baseName(from));
      const clash = !own && taken.has(name);
      taken.add(name);
      return { from, to: `${folder}/${baseName(from)}`, clash, own };
    });
}

/** A name that is free: `a copy.txt`, `a copy 2.txt`, as the core's `file.copy` has it. @param {string} name @param {string[]} names */
export function freeName(name, names) {
  const taken = new Set(names.map(sameName));
  const dot = name.lastIndexOf(".");
  const [stem, end] = dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, ""];
  for (let i = 1; ; i++) {
    const free = `${stem} copy${i > 1 ? ` ${i}` : ""}${end}`;
    if (!taken.has(sameName(free))) return free;
  }
}

/**
 * How things are after an operation, so that it can be turned back:
 * - `there`: these were made. Back: into the Trash, if nobody wrote to them since.
 * - `moved`: these were moved. Back: to where they were, if they are the same ones and that is free.
 * - `gone`: these are in the Trash. Back: out of it, if their place is free.
 * Turning one back leaves another, which turned back does it again.
 * @typedef {{ path: string, from?: string, trash?: import("../../lib/protocol.gen.js").TrashId, stamp?: import("deckhand").FileStamp | null }} Item
 * @typedef {{ kind: "there" | "moved" | "gone", items: Item[] }} Done
 */

export class Ops {
  /**
   * @param {typeof import("./send.js").send} send says why when the core refuses
   * @param {() => void} changed when something starts or ends
   * @param {(files: string[], renames: boolean, go: () => Promise<import("../../lib/store.js").Ended<"file.move">>) => Promise<import("../../lib/store.js").Ended<"file.move">>} saves asks whether these may be saved, to be renamed or moved, and is what `go` is then, if they may
   */
  constructor(send, changed, saves) {
    this.send = send;
    this.saves = saves;
    this.changed = changed;
    /** What can be undone and done again, in each checkout. @type {Map<string, { undo: Done[], redo: Done[] }>} */
    this.history = new Map();
    /** The paths something is being done to: one thing at a time, as the core copies one at a time. @type {string[]} */
    this.busy = [];
    this.running = false;
  }

  of(root) {
    if (!this.history.has(root)) this.history.set(root, { undo: [], redo: [] });
    return /** @type {{ undo: Done[], redo: Done[] }} */ (this.history.get(root));
  }

  /** Runs `body` alone; `null` when something else runs. @template T @param {string[]} paths @param {() => Promise<T>} body @returns {Promise<T | null>} */
  async alone(paths, body) {
    if (this.running) {
      toast("Another file operation is still running", "warning");
      return null;
    }
    this.running = true;
    this.busy = paths;
    this.changed();
    try {
      return await body();
    } finally {
      this.running = false;
      this.busy = [];
      this.changed();
    }
  }

  /** @param {string} root @param {Done["kind"]} kind @param {Item[]} items */
  async did(root, kind, items) {
    if (items.length === 0) return;
    const { undo, redo } = this.of(root);
    undo.push({ kind, items });
    if (undo.length > UNDO_MAX) undo.shift();
    redo.length = 0;
  }

  /** As it is right after it was made or moved: what is written to it while the next ones are is somebody's. @param {Item} item @returns {Promise<Item>} */
  async stamped(item) {
    const [stamp] = await fileStamps([item.path]);
    return { ...item, stamp };
  }

  /** A new file or folder. @returns {Promise<string>} its path; `""` when there is none */
  async create(root, path, dir) {
    return (
      (await this.alone([path], async () => {
        const ended = await this.send({ type: dir ? "file.create_folder" : "file.create", path });
        if (ended.end !== "ok") return "";
        const made = ended.reply.path;
        await this.did(root, "there", [await this.stamped({ path: made })]);
        return made;
      })) ?? ""
    );
  }

  /** Moves each to its place. @param {{ from: string, to: string }[]} moves @returns {Promise<string[]>} where those are that went */
  async move(root, moves) {
    const went = await this.alone(moves.map((one) => one.from), async () => {
      const items = await this.moveEach(moves);
      await this.did(root, "moved", items);
      return items;
    });
    return (went ?? []).map((one) => one.path);
  }

  /** Until the core refuses one: what is wrong with it is likely wrong with the next. */
  async moveEach(moves) {
    const items = [];
    for (const { from, to } of moves) {
      let done = await this.send({ type: "file.move", from, to });
      if (done.end === "refused" && done.refusal.code === "unsaved_changes") done = await this.saves([from], folderOf(from) === folderOf(to), () => saveAndRename(from, to));
      if (done?.end !== "ok") break;
      items.push(await this.stamped({ path: done.reply.path, from }));
    }
    return items;
  }

  /** @param {{ from: string, to: string, unique?: boolean }[]} copies @returns {Promise<string[]>} the copies */
  async copy(root, copies) {
    const made = await this.alone(copies.map((one) => one.from), async () => {
      const [items, skipped] = [[], []];
      for (const { from, to, unique = false } of copies) {
        const ended = await this.send({ type: "file.copy", from, to, ...(unique && { unique }) });
        if (ended.end !== "ok") break;
        const { path, failed, skipped: left, copied } = ended.reply;
        if (copied || !failed.length) items.push(await this.stamped({ path }));
        skipped.push(...[...left, ...failed].map((one) => one.path));
      }
      await this.did(root, "there", items);
      if (skipped.length > 0) toast(`Left out of the copy: ${skipped.slice(0, 3).join(", ")}${skipped.length > 3 ? ` and ${skipped.length - 3} more` : ""}`, "warning");
      return items;
    });
    return (made ?? []).map((one) => one.path);
  }

  /** Into the Trash. The core asks first only where it could not bring one back. @param {string[]} paths @returns {Promise<boolean>} */
  async trash(root, paths) {
    const all = outermost(paths);
    const items = await this.alone(all, async () => {
      const gone = await this.trashAll(all);
      await this.did(root, "gone", gone);
      return gone;
    });
    return (items ?? []).length > 0;
  }

  /** What was trashed last to make room is back at `paths`, where nothing came after all. @param {string} root @param {string[]} paths */
  async putBack(root, paths) {
    const { undo } = this.of(root);
    const at = undo.findLastIndex((one) => one.kind === "gone");
    const room = undo[at]?.items.filter((one) => paths.includes(one.path)) ?? [];
    if (room.length === 0) return;
    await this.alone(paths, async () => {
      const { left } = await this.turn({ kind: "gone", items: room });
      const items = undo[at].items.filter((one) => !room.includes(one) || left.includes(one));
      undo.splice(at, 1, ...(items.length > 0 ? [{ ...undo[at], items }] : []));
    });
  }

  async trashAll(paths) {
    const ended = await this.send({ type: "file.trash", paths });
    if (ended.end !== "ok") return [];
    const { failed, trashed } = ended.reply;
    if (failed.length) toast(`${baseName(failed[0].path)}: ${failed[0].why}`, "warning");
    return trashed.map(({ path, trash }, i) => ({ path: trashed.length === paths.length ? paths[i] : path, trash }));
  }

  /** What `undo` or `redo` would do, in a word or two; `""`: nothing. @param {string} root @param {"undo" | "redo"} way */
  next(root, way) {
    const done = this.of(root)[way].at(-1);
    if (!done) return "";
    const what = done.items.length === 1 ? baseName(done.items[0].path) : `${done.items.length} items`;
    return { there: `Trash ${what}`, moved: `Move ${what} back`, gone: `Put ${what} back` }[done.kind];
  }

  /**
   * Turns the last one back. One that changed since stays as it is, and can be tried again.
   * @param {string} root @param {"undo" | "redo"} way @returns {Promise<string[]>} the paths that are there for it
   */
  async back(root, way) {
    const own = this.of(root);
    const done = own[way].at(-1);
    if (!done) return [];
    const paths = await this.alone(done.items.map((one) => one.path), async () => {
      const why = await this.problem(done);
      if (why) {
        toast(`Not ${way === "undo" ? "undone" : "done again"}: ${why}`, "warning");
        return [];
      }
      const { kind, items, left } = await this.turn(done);
      // (nothing else ran meanwhile: it is still the last)
      own[way].pop();
      if (left.length > 0) own[way].push({ kind: done.kind, items: left });
      if (items.length > 0) own[way === "undo" ? "redo" : "undo"].push({ kind, items });
      return kind === "gone" ? [] : items.map((one) => one.path);
    });
    return paths ?? [];
  }

  /** Why it cannot be turned back now; `""` when it can. The core itself puts nothing where something is. @param {Done} done */
  async problem({ kind, items }) {
    if (kind === "gone") return "";
    const now = await fileStamps(items.map((one) => one.path));
    for (const [i, { path, stamp }] of items.entries()) {
      const name = baseName(path);
      if (!now[i]) return `${name} is gone`;
      if (now[i].file === null) return "files cannot be told apart on this system";
      if (!stamp || now[i].file !== stamp.file) return `${name} is another file now`;
      if (kind === "there" && (stamp.state === null || now[i].state !== stamp.state)) return `${name} changed since`;
    }
    return "";
  }

  /** @param {Done} done @returns {Promise<Done & { left: Item[] }>} what it is now, and those the core refused */
  async turn({ kind, items }) {
    if (kind === "there") {
      const gone = await this.trashAll(items.map((one) => one.path));
      const went = new Set(gone.map((one) => one.path));
      return { kind: "gone", items: gone, left: items.filter((one) => !went.has(one.path)) };
    }
    if (kind === "moved") {
      // the last first: one may have gone into another
      const back = await this.moveEach(items.map(({ path, from = "" }) => ({ from: path, to: from })).reverse());
      return { kind: "moved", items: back.reverse(), left: items.slice(0, items.length - back.length) };
    }
    const there = [];
    for (const item of items) {
      const ended = await this.send({ type: "file.restore", trash: item.trash });
      if (ended.end !== "ok") break;
      there.push(await this.stamped({ path: ended.reply.path })); // (a link on the way may lead elsewhere now)
    }
    return { kind: "there", items: there, left: items.slice(there.length) };
  }
}

/** Why `paths` cannot go into `folder`; `""` when they can. */
export function placeProblem(paths, folder) {
  const own = paths.find((path) => withinDir(folder, path));
  return own ? `${baseName(own)} cannot go into itself` : "";
}
