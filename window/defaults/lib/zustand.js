// A store in the shape of zustand/vanilla 5 (MIT, © Paul Henschel), small enough to read here: no
// build step, no dependency, nothing beyond ECMAScript, so it runs in the window's QuickJS and in Bun.

/**
 * `init` is the first state, or `(setState, getState, store) => state`. The first state must be an
 * object; every change makes a new one, so `Object.is` tells whether something changed.
 */
export function createStore(init) {
  let state;
  const listeners = new Set();

  const getState = () => state;

  const setState = (partial, replace) => {
    const next = typeof partial === "function" ? partial(state) : partial;
    if (Object.is(next, state)) return;
    const previous = state;
    state = replace ? next : Object.assign({}, state, next);
    // One broken panel must not keep the news from the others: tell everyone, then throw.
    const errors = [];
    for (const listener of listeners) {
      try {
        listener(state, previous);
      } catch (error) {
        errors.push(error);
      }
    }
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

/** Equal when both hold the same values one level down: for a selector that builds an object or list. */
export function shallow(a, b) {
  if (Object.is(a, b)) return true;
  if (typeof a !== "object" || typeof b !== "object" || a === null || b === null) return false;
  if (Array.isArray(a) !== Array.isArray(b)) return false;
  const keys = Object.keys(a);
  return keys.length === Object.keys(b).length && keys.every((key) => Object.hasOwn(b, key) && Object.is(a[key], b[key]));
}
