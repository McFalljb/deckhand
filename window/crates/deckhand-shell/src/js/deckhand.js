// The `deckhand` module: what a panel or a mod asks of the window. One of these per context, so
// nothing here is shared between the window's own panels, the user's and each mod's.

import * as host from "deckhand_host";
import { applyViewDelta, applyViewFull, store } from "lib/store.js";

export { store };

/** What `selector` says of the store, kept up to date: a change of it draws this view again. */
export function watch(selector, equality) {
  const view = host.view();
  let value = selector(store.getState());
  const stop = store.subscribeWithSelector(
    selector,
    (next) => {
      value = next;
      if (!host.refresh(view)) stop();
    },
    equality,
  );
  return {
    get value() {
      return value;
    },
  };
}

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
  }),
});
