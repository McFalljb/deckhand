// The `deckhand` module: what a panel or a mod asks of the window. One of these per context, so
// nothing here is shared between the window's own panels, the user's and each mod's.

import * as host from "deckhand_host";
import { applyViewDelta, applyViewFull, store } from "lib/store.js";

export { store };

/** Every `watch()`, with the view and the application it goes with. */
const watching = new Set();
/** The one whose selector runs, for the host: a script that is stopped cannot say so itself. */
let running = null;
/** The state all of them have heard of. */
let told = null;

/** What `selector` says of the store, kept up to date: a change of it draws this view again. */
export function watch(selector, equality = Object.is) {
  const [view, application] = host.view();
  const one = { view, application, selector, equality, value: selector(store.getState()) };
  watching.add(one);
  return {
    get value() {
      return one.value;
    },
  };
}

/** One that throws is its own view's problem, and out; the others hear of the change. */
function tell() {
  const state = store.getState();
  if (state === told) return;
  for (const one of watching) {
    let next, same;
    running = one;
    try {
      next = one.selector(state);
      same = one.equality(one.value, next);
    } catch (error) {
      running = null;
      watching.delete(one);
      host.failed(one.view, shown(error));
      continue;
    }
    running = null;
    if (same) continue;
    // it refuses while something is drawn, and then the value stays old for the next time
    if (host.refresh(one.view)) one.value = next;
    else watching.delete(one);
  }
  told = state;
}

function shown(error) {
  try {
    return error instanceof Error ? `${error}\n${error.stack}` : String(error);
  } catch {
    return "it threw what cannot be shown";
  }
}

// After the store's own listeners rather than as one of them: it tells nobody any more once a
// listener of its was stopped.
const { setState } = store;
store.setState = (partial, replace) => {
  try {
    setState(partial, replace);
  } finally {
    tell();
  }
};

const answer = (sent) => sent.then((text) => JSON.parse(text));

/** Sends a command as the user. */
export function command(request) {
  return answer(host.command(JSON.stringify(request) ?? "null"));
}

/** Runs an action of this mod. */
export function action(id, mod) {
  return answer(host.action(String(id), mod));
}

/** Runs an action of the window's, as its shortcut does. */
export function run(id) {
  host.run(String(id));
}

/** Changes the window's own `ui` slice, for every panel. */
export function setUi(partial) {
  mergeUi(partial);
  host.ui?.(JSON.stringify(partial));
}

function mergeUi(partial) {
  store.setState((state) => ({ ui: Object.fromEntries(Object.entries({ ...state.ui, ...partial }).filter(([, value]) => value != null)) }));
}

/** A passing message in the window's corner. */
export function toast(text, tone) {
  host.toast(String(text), tone ?? "neutral");
}

// The host's way in.
Object.defineProperty(globalThis, "__deckhand", {
  value: Object.freeze({
    full: (text) => void applyViewFull(JSON.parse(text)),
    delta: (text) => void applyViewDelta(JSON.parse(text)),
    mods: (text) => store.setState({ mods: JSON.parse(text) }),
    ui: (text) => mergeUi(JSON.parse(text)),
    gone: (text) => {
      const names = new Set(JSON.parse(text));
      for (const one of watching) if (names.has(one.view) || names.has(one.application)) watching.delete(one);
    },
    /** Takes out the one that was stopped, and says whose it was. */
    stopped: () => {
      const one = running;
      running = null;
      watching.delete(one);
      return one?.view;
    },
    again: tell,
  }),
});
