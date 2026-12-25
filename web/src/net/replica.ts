// The page's copy of the views, and what each message makes of it. It does exactly what `Replica` in the protocol crate
// does: tests/replica.cases.json is made by that one and played here. Nothing in here is ever changed in place, so what
// a screen holds stays what it was.

import type { Serial, ViewDelta, ViewFull, ViewName, ViewRev, Views, ViewsDelta } from "./protocol.ts";

/** `at`: which state it shows. `null`: it holds nothing, until a whole view comes. */
export interface Replica {
  readonly at: ViewRev | null;
  readonly views: Views;
}
export const NOTHING: Replica = { at: null, views: {} };

/** What a part of the views is made of: a value that comes whole, rows by their id, or fields that move one by one. */
export type Shape = "whole" | { readonly rows: Shape } | { readonly fields: { readonly [name: string]: Shape } };
// (rows of anything at all, as a plugin stores them, look whole to TypeScript: `null` is one of them)
type ShapeOf<T, D> = [string, unknown] extends [keyof D, D[keyof D]]
  ? { readonly rows: "whole" }
  : [D] extends [T]
    ? "whole"
    : null extends D[keyof D]
      ? { readonly rows: ShapeOf<NonNullable<T[keyof T]>, NonNullable<D[keyof D]>> }
      : { readonly fields: { readonly [F in keyof T]: ShapeOf<T[F], F extends keyof D ? NonNullable<D[F]> : never> } };

const ROWS = { rows: "whole" } as const;
/** Of every view this build knows. (A wrong or a missing one doesn't compile: the types say how a change of each is told.) */
export const SHAPES: { readonly [V in ViewName]: ShapeOf<NonNullable<Views[V]>, NonNullable<ViewsDelta[V]>> } = {
  projects: ROWS, sessions: ROWS, tabs: ROWS, panes: ROWS, agents: ROWS, history: ROWS, docs: ROWS, recoverable: ROWS,
  chat: { rows: ROWS },
  start: "whole", confirmations: ROWS, attention: "whole", notifications: "whole", workspaces: "whole", file_tree: "whole", jobs: "whole", services: ROWS,
  plugins: { rows: { fields: { about: "whole", shown: "whole", data: ROWS } } },
  atlas: "whole", library: "whole", tools: "whole", usage: "whole", settings: "whole", status: "whole", desk: "whole", navigation: "whole", client: "whole", actions: "whole",
};
export const VIEW_NAMES = Object.keys(SHAPES) as unknown as readonly [ViewName, ...ViewName[]];

type Fields = { readonly [name: string]: unknown };
class OutOfStep extends Error {}

/** Numbers that are texts, since they can be too large for JavaScript: which is larger. Below 0: `a` is smaller. */
export const compareSerials = (a: Serial, b: Serial): number => a.length - b.length || (a < b ? -1 : a > b ? 1 : 0);

/** Whether a result that needs `needed` may be shown now. */
export function covers(replica: Replica, needed: ViewRev): boolean {
  return replica.at !== null && (compareSerials(replica.at.epoch, needed.epoch) || replica.at.rev - needed.rev) >= 0;
}

/** Everything whole. What is as it was in `before` stays the same object, so nobody draws it again. */
export function full(before: Views, message: ViewFull): Replica {
  const views: { [name: string]: unknown } = {};
  // (a view of a later build is left out)
  for (const name of VIEW_NAMES) if (message.views[name] !== undefined) views[name] = share(before[name], message.views[name]);
  return { at: message.at, views };
}

/** What moved. `NOTHING` if it can't be taken: then everything has to come whole again. Half a change is never shown. */
export function delta(replica: Replica, message: ViewDelta): Replica {
  const { at } = replica;
  if (!at || at.epoch !== message.at.epoch || at.rev !== message.after || message.at.rev <= at.rev) return NOTHING;
  const views: { [name: string]: unknown } = { ...replica.views };
  try {
    for (const name of VIEW_NAMES) {
      const change = message.moved[name];
      if (change === undefined) continue;
      if (views[name] === undefined) return NOTHING; // it wasn't asked for
      views[name] = moved(SHAPES[name], views[name], change);
    }
  } catch (why) {
    if (why instanceof OutOfStep) return NOTHING;
    throw why;
  }
  return { at: message.at, views };
}

/** `before`: `undefined` for a row that is new, whose change has to be all of it. */
function moved(shape: Shape, before: unknown, change: unknown): unknown {
  if (shape === "whole") return share(before, change);
  if ("rows" in shape) {
    const rows: { [key: string]: unknown } = { ...(before as Fields | undefined) };
    for (const [key, row] of Object.entries(change as Fields)) {
      if (row === null) delete rows[key];
      else put(rows, key, moved(shape.rows, Object.hasOwn(rows, key) ? rows[key] : undefined, row));
    }
    return rows;
  }
  const fields: { [key: string]: unknown } = { ...(before as Fields | undefined) };
  for (const name of Object.keys(shape.fields)) {
    const part = (change as Fields)[name];
    if (part !== undefined) fields[name] = moved(shape.fields[name], fields[name], part);
    else if (before === undefined) throw new OutOfStep();
  }
  return fields;
}

/** A row's key can be `__proto__`: data like any other. */
function put(into: object, key: string, value: unknown): void {
  if (key === "__proto__") Object.defineProperty(into, key, { value, enumerable: true, configurable: true, writable: true });
  else (into as { [key: string]: unknown })[key] = value;
}

/** `next`, keeping every part of `previous` that is equal, so an unchanged row is the same object. */
export function share<T>(previous: unknown, next: T): T {
  if (previous === next || typeof next !== "object" || next === null) return next;
  const list = Array.isArray(next);
  if (typeof previous !== "object" || previous === null || Array.isArray(previous) !== list) return next;
  const before = previous as Fields, after = next as Fields;
  const keys = Object.keys(after);
  let same = keys.length === Object.keys(before).length;
  const out: object = list ? [] : {};
  for (const key of keys) {
    const had = Object.hasOwn(before, key);
    const value = share(had ? before[key] : undefined, after[key]);
    put(out, key, value);
    same &&= had && Object.is(value, before[key]);
  }
  return (same ? previous : out) as T;
}
