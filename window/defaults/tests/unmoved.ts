// Only for the tests of the panels that aren't on the core's views yet (unmoved_types.d.ts): the slices they read, put into the
// window's store, which has none of them itself.

type Lib = typeof import("../lib/store.js");
type Store = ReturnType<Lib["createDeckhandStore"]>;

const SLICES = ["workspaces", "sessions", "desk", "navigation", "status", "settings", "jobs", "atlas", "notifications"];
const OWN = ["ui", "mods", "views"];

/** A copy of `now` that keeps every part of `was` that is equal. */
function share(was: any, now: any): any {
  if (typeof now !== "object" || now === null) return now;
  const keys = Object.keys(now), out: any = Array.isArray(now) ? [] : {};
  for (const key of keys) out[key] = share(was?.[key], now[key]);
  const alike = typeof was === "object" && was !== null && Array.isArray(was) === Array.isArray(now) && Object.keys(was).length === keys.length;
  return alike && keys.every((key) => Object.hasOwn(was, key) && Object.is(was[key], out[key])) ? was : out;
}

export function unmoved(lib: Lib) {
  const begins = (store: Store) => (store.setState(Object.fromEntries(SLICES.map((name) => [name, {}]))), store);
  const store = begins(lib.store);
  const applyViewDelta = ({ views }: any, target = store) => {
    const state: any = target.getState();
    target.setState(Object.fromEntries(Object.entries(views).map(([name, view]) => [name, share(state[name], view)])));
  };
  const applyViewFull = ({ views }: any, target = store) => {
    const gone = Object.keys(target.getState()).filter((name) => !OWN.includes(name) && !Object.hasOwn(views, name));
    applyViewDelta({ views: { ...Object.fromEntries(gone.map((name) => [name, {}])), ...views } }, target);
  };
  return { store, applyViewDelta, applyViewFull, createDeckhandStore: () => begins(lib.createDeckhandStore()) };
}
