// A store in the shape of zustand/vanilla 5 (MIT, © Paul Henschel), small enough to read here: no
// build step, no dependency, nothing beyond ECMAScript, so it runs in the window's QuickJS and in Bun.

/**
 * `init` is the first state, or `(setState, getState, store) => state`. The first state must be an
 * object; every change makes a new one, so `Object.is` tells whether something changed.
 */
export function createStore(init) {
  let state;
  const listeners = new Set();
  /** Changes not told yet, oldest first: `[state, previous, who was listening]`. */
  const untold = [];
  let telling = false;

  const getState = () => state;

  const setState = (partial, replace) => {
    const next = typeof partial === "function" ? partial(state) : partial;
    if (Object.is(next, state)) return;
    const previous = state;
    state = replace ? next : Object.assign({}, state, next);
    untold.push([state, previous, [...listeners]]);
    // A listener made this change: everyone hears of the one being told first, then of this one, so
    // each `previous` is the state the listener was last told of.
    if (telling) return;
    telling = true;
    // One broken panel must not keep the news from the others: tell everyone, then throw.
    const errors = [];
    while (untold.length > 0) {
      const [now, before, audience] = untold.shift();
      for (const listener of audience) {
        if (!listeners.has(listener)) continue;
        try {
          listener(now, before);
        } catch (error) {
          errors.push(error);
        }
      }
    }
    telling = false;
    if (errors.length > 0) throw errors[0];
  };

  const subscribe = (listener) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  };

  /** Calls `listener(value, previous)` only when `selector(state)` changed by `equalityFn`. */
  const subscribeWithSelector = (selector, listener, equalityFn = Object.is) => {
    let current = selector(state);
    return subscribe((next) => {
      const value = selector(next);
      if (equalityFn(current, value)) return;
      const previous = current;
      current = value;
      listener(value, previous);
    });
  };

  const store = { getState, setState, subscribe, subscribeWithSelector, getInitialState: () => initial };
  const initial = (state = typeof init === "function" ? init(setState, getState, store) : init);
  return store;
}

/**
 * Equal when both hold the same values one level down: for a selector that builds an object, list,
 * `Map` or `Set`. Anything else (a `Date`, a `RegExp`, a class) keeps its value where this cannot
 * look, so it equals only itself.
 */
export function shallow(a, b) {
  if (Object.is(a, b)) return true;
  if (typeof a !== "object" || typeof b !== "object" || a === null || b === null) return false;
  if (Object.getPrototypeOf(a) !== Object.getPrototypeOf(b)) return false;
  if (a instanceof Map) return a.size === b.size && [...a].every(([key, value]) => b.has(key) && Object.is(value, b.get(key)));
  if (a instanceof Set) return a.size === b.size && [...a].every((value) => b.has(value));
  if (Array.isArray(a) ? a.length !== b.length : !isPlain(a)) return false;
  // A list's holes are not among its keys, so a hole is not equal to `undefined`.
  const keys = Object.keys(a);
  return keys.length === Object.keys(b).length && keys.every((key) => Object.hasOwn(b, key) && Object.is(a[key], b[key]));
}

/** An object literal's prototype is null, or the root one of its realm. */
function isPlain(value) {
  const prototype = Object.getPrototypeOf(value);
  return prototype === null || Object.getPrototypeOf(prototype) === null;
}
