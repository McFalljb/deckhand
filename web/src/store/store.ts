// What the page shows, in one Zustand store: a slice per core selector (filled by view.full and
// view.delta: docs/PROTOCOL.md, "View stream") beside the page's own (replica, web_result,
// connection, ui). A component reads through useApp(selector) and renders again only when what it
// selected changed.

import { createStore, type StoreApi } from "zustand/vanilla";
import type { Replica, State, ViewName, Views } from "./types.ts";

export const VIEW_NAMES = [
  "workspaces", "sessions", "tabs", "agents", "files", "desk", "navigation", "status", "settings", "jobs", "atlas", "notifications", "attention", "usage",
] as const satisfies readonly ViewName[];
// every slice of Views is named above
type Missing = Exclude<ViewName, (typeof VIEW_NAMES)[number]>;
const complete: Missing extends never ? true : Missing = true;
void complete;

const EMPTY = Object.freeze({});
const emptyViews = () => Object.fromEntries(VIEW_NAMES.map((n) => [n, EMPTY])) as unknown as Views;
const emptyReplica = (): Replica => ({ confirmations: [], projects: [], choices: [], sessions: [], checkouts: [] });

export function initialState(): State {
  return {
    rev: null,
    ...emptyViews(),
    replica: emptyReplica(),
    web_result: { seq: 0, command: "", ok: true, error: "" },
    connection: { phase: "connecting", by: "", why: "", owner: true, taking: false, waiting: false, epoch: 0, host: "", methods: new Set(), viewError: "" },
    ui: { profile: "desktop", page: "now", session: false, drawer: "", palette: null, sidebar: true, inspector: true, files: false, project: 0, job: "", pending: {}, toasts: [], overlay: { link: null, copy: null, select: null, closing: null }, focus: null },
  };
}

export type AppStore = StoreApi<State>;
export const createAppStore = (): AppStore => createStore<State>(initialState);

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const validRev = (v: unknown): v is number => Number.isSafeInteger(v) && (v as number) >= 0;

// Every selector the core sent; one it left out is emptied. False: malformed, nothing changed.
export function applyViewFull(store: AppStore, m: { rev?: unknown; views?: unknown }): boolean {
  if (!validRev(m.rev) || !isObject(m.views)) return false;
  return apply(store, m.rev, { ...emptyViews(), ...m.views });
}

// Nothing of the core's is kept (unpaired: what it showed goes with the pairing).
export function clearViews(store: AppStore): void {
  store.setState({ rev: null, ...emptyViews(), replica: emptyReplica() });
}

// The selectors that moved, each whole. False: malformed, or before any view.full (nothing
// changed; subscribe again). The link delivers in order, so an older revision than the one shown
// is a leftover of an earlier stream: taken as read.
export function applyViewDelta(store: AppStore, m: { rev?: unknown; views?: unknown }): boolean {
  const { rev } = store.getState();
  if (rev === null || !validRev(m.rev) || !isObject(m.views)) return false;
  return m.rev < rev || apply(store, m.rev, m.views);
}

function apply(store: AppStore, rev: number, views: object): boolean {
  const v = views as Record<string, unknown>;
  const names = VIEW_NAMES.filter((n) => Object.hasOwn(v, n));
  if (!names.every((n) => isObject(v[n]))) return false;
  const state = store.getState();
  store.setState({ rev, ...Object.fromEntries(names.map((n) => [n, share(state[n], v[n])])) } as Partial<State>);
  return true;
}

// next, keeping every part of previous that is equal, so an unchanged row is the same object.
export function share<T>(previous: unknown, next: T): T {
  if (previous === next || typeof next !== "object" || next === null) return next;
  const list = Array.isArray(next);
  if (typeof previous !== "object" || previous === null || Array.isArray(previous) !== list) return next;
  const before = previous as Record<string, unknown>, after = next as Record<string, unknown>;
  const keys = Object.keys(after);
  let same = keys.length === Object.keys(before).length;
  const out: Record<string, unknown> = list ? ([] as any) : {};
  for (const k of keys) {
    const had = Object.hasOwn(before, k);
    // defineProperty: a "__proto__" key is data like any other
    const v = share(had ? before[k] : undefined, after[k]);
    if (k === "__proto__") Object.defineProperty(out, k, { value: v, enumerable: true, configurable: true, writable: true });
    else out[k] = v;
    same &&= had && Object.is(v, before[k]);
  }
  return (same ? previous : out) as T;
}

type Own = "replica" | "web_result" | "connection" | "ui";
// Changes some fields of one of the page's own slices; the same object when nothing moved.
export function patch<K extends Own>(store: AppStore, slice: K, fields: Partial<State[K]>): void {
  const cur = store.getState()[slice];
  if (Object.entries(fields).every(([k, v]) => Object.is((cur as any)[k], v))) return;
  store.setState({ [slice]: { ...cur, ...fields } } as unknown as Partial<State>);
}
