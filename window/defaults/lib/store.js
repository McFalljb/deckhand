// What the window shows, in one store. What a panel gets of it is said at the head of store.d.ts. `views` is the
// protocol's (`applyViews`). A GPUI view subscribes to what it draws and calls `cx.notify()` when told, so a change
// elsewhere never draws it again:
//
//     store.subscribeWithSelector((s) => s.views.tabs?.[tab]?.title, () => cx.notify());
//
// Two slices are the window's own and never the core's: `ui` (what is open, typed or hovered; gone
// with the window) and `mods` (the running mods).

import { createStore, shallow } from "./zustand.js";

export { createStore, shallow };

const EMPTY = Object.freeze({});

export function createDeckhandStore() {
  return createStore(() => ({ views: EMPTY, mods: { items: [] }, ui: {} }));
}

/** This window's store. */
export const store = createDeckhandStore();

/** `before` with what moved: `null` is gone. A row that didn't move stays the same object. (A key can be `__proto__`.) */
const rows = (before, moved, made = (_, row) => row) => {
  const all = new Map(Object.entries(before ?? EMPTY));
  for (const [id, row] of Object.entries(moved)) row === null ? all.delete(id) : all.set(id, made(all.get(id), row));
  return Object.fromEntries(all);
};
const plugin = (before, { data, ...moved }) => ({ ...before, ...moved, data: data ? rows(before?.data, data) : (before?.data ?? EMPTY) });
/** The views that move entry by entry. All others come whole. */
const BY_ID = {
  ...Object.fromEntries(["projects", "sessions", "tabs", "panes", "agents", "history", "docs", "recoverable", "services"].map((name) => [name, (before, moved) => rows(before, moved)])),
  chat: (before, moved) => rows(before, moved, (items, more) => rows(items, more)),
  plugins: (before, moved) => rows(before, moved, plugin),
};

/** What moved in `views`: the protocol's `ViewsDelta`, or with `whole` all there is. Nothing is compared. */
export function applyViews(moved, whole = false, target = store) {
  const before = whole ? EMPTY : target.getState().views;
  const now = Object.entries(moved).map(([name, value]) => [name, Object.hasOwn(BY_ID, name) ? BY_ID[name](before[name], value) : value]);
  target.setState({ views: { ...before, ...Object.fromEntries(now) } });
}
