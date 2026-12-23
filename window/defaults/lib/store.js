// What the window shows, in one store. The core's `view.full` / `view.delta` fill it
// (docs/PROTOCOL.md, "View stream"): one slice per selector. A GPUI view subscribes to the slice it
// draws and calls `cx.notify()` when told, so a change elsewhere never draws it again:
//
//     store.subscribeWithSelector((s) => s.sessions.open, () => cx.notify());
//
// Two slices are the window's own and never the core's: `ui` (what is open, typed or hovered; gone
// with the window) and `mods` (the running mods, from `mods.ui_bundle`).

import { createStore, shallow } from "./zustand.js";

export { createStore, shallow };

const VIEW_SLICES = ["workspaces", "sessions", "desk", "navigation", "status", "settings", "jobs", "atlas", "notifications"];
const OWN = new Set(["ui", "mods", "rev"]);
const EMPTY = Object.freeze({});

const isView = (name) => !OWN.has(name);

/** `rev` is `null` until the first `view.full`; until then every slice of the core's is `{}`. */
export function createDeckhandStore() {
  return createStore(() => ({
    rev: null,
    ...Object.fromEntries(VIEW_SLICES.map((name) => [name, EMPTY])),
    mods: { items: [] },
    ui: {},
  }));
}

/** This window's store. */
export const store = createDeckhandStore();

/** Everything the core shows this client. Returns the names of the slices that changed. */
export function applyViewFull(message, target = store) {
  const gone = Object.keys(target.getState()).filter((name) => isView(name) && !Object.hasOwn(message.views, name));
  return apply({ ...Object.fromEntries(gone.map((name) => [name, EMPTY])), ...message.views }, message.rev, target);
}

/**
 * The selectors that moved, each whole. Returns the names of the slices that changed. The link
 * delivers in order, so one from before what is shown is a leftover of an earlier stream.
 */
export function applyViewDelta(message, target = store) {
  const { rev } = target.getState();
  return rev === null || message.rev < rev ? [] : apply(message.views, message.rev, target);
}

/** One change of the store for the whole message, so nothing sees half of it. */
function apply(views, rev, target) {
  const state = target.getState();
  const next = { rev };
  const changed = [];
  for (const name of Object.keys(views).filter(isView)) {
    next[name] = share(state[name], views[name]);
    if (next[name] !== state[name]) changed.push(name);
  }
  target.setState(next);
  return changed;
}

/**
 * A copy of `next` that keeps every part of `previous` that is equal, so `Object.is` finds what
 * changed. Nothing of `next` itself is kept: its owner may go on writing to it, and that must not
 * reach the state or hide a later change. `next` is JSON.
 */
function share(previous, next) {
  if (typeof next !== "object" || next === null) return next;
  if (Array.isArray(next)) {
    const prev = Array.isArray(previous) ? previous : null;
    const len = next.length;
    let same = prev !== null && prev.length === len;
    const out = new Array(len);
    for (let i = 0; i < len; i++) {
      const value = share(prev !== null && i < prev.length ? prev[i] : undefined, next[i]);
      out[i] = value;
      if (same && !Object.is(value, prev[i])) same = false;
    }
    return same ? prev : out;
  }
  const prev = typeof previous === "object" && previous !== null && !Array.isArray(previous) ? previous : null;
  let same = prev !== null;
  let count = 0;
  const out = {};
  for (const key in next) {
    if (!Object.hasOwn(next, key)) continue;
    count++;
    const had = prev !== null && Object.hasOwn(prev, key);
    const value = share(had ? prev[key] : undefined, next[key]);
    out[key] = value;
    if (same && (!had || !Object.is(value, prev[key]))) same = false;
  }
  if (same) {
    let prevCount = 0;
    for (const key in prev) if (Object.hasOwn(prev, key)) prevCount++;
    if (prevCount !== count) same = false;
  }
  return same ? prev : out;
}
