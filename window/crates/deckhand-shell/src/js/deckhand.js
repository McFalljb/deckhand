// The `deckhand` module: what a panel or a mod asks of the window. One of these per context, so
// nothing here is shared between the window's own panels, the user's and each mod's.

import * as host from "deckhand_host";
import { applyViews, store } from "lib/store.js";

export { store };

/** Every `watch()`, with the view and the application it goes with. */
const watching = new Set();
/** The one whose selector runs, for the host: a script that is stopped cannot say so itself. */
let running = null;
/** The state all of them have heard of. */
let told = null;
/** How much of what a selector threw is said: it goes to the log, a file and every panel. */
const SAID = 4096;

/** Runs its argument as nobody's click or key, though it may be in the handler of one: what hears of a
 * change is not what the user pressed. The host ends that itself, so there is nothing to end it with;
 * and it is taken here, before any panel or mod runs, so none can put another in its place. */
const unasked = globalThis.__without_gesture;

/** What `selector` says of the store, kept up to date: a change of it draws this view again. */
export function watch(selector, equality = Object.is) {
  const [view, application] = host.view();
  const one = { view, application, selector, equality, value: unasked(() => selector(store.getState())) };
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
      watching.delete(one);
      // still its own time: showing what it threw runs its script too
      const said = shown(error);
      running = null;
      try {
        host.failed(one.application, said);
      } catch {
        // the others hear of the change all the same
      }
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
    const said = error instanceof Error ? `${error}\n${error.stack}` : String(error);
    // what is cut in the middle of a character is no text to the host
    return said.slice(0, SAID).toWellFormed();
  } catch {
    return "it threw what cannot be shown";
  }
}

// After the store's own listeners rather than as one of them: it tells nobody any more once a
// listener of its was stopped.
const { setState } = store;
store.setState = (partial, replace) => {
  unasked(() => {
    try {
      setState(partial, replace);
    } finally {
      tell();
    }
  });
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

/** What `run` takes. A mod's is empty. */
export const ACTIONS = Object.freeze(JSON.parse(host.actions()).map(Object.freeze));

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

/** Has the user choose a folder in the Mac's own chooser: its whole path, or `null` for none. */
export async function pickFolder() {
  return (await host.pick_folder()) ?? null;
}

/** Puts files on the clipboard, as the Finder's Copy does. */
export function copyFiles(paths) {
  host.copy_files(JSON.stringify(paths));
}

/** Puts a secret on the clipboard: no clipboard manager keeps it, and it is taken off again after a minute. */
export function copySecret(text) {
  host.copy_secret(String(text));
}

/** The files on the clipboard, wherever they were copied: their whole paths. */
export function copiedFiles() {
  return answer(host.copied_files());
}

/** What each file is and how it stands, to tell later whether it is that one still and as it was. */
export function fileStamps(paths) {
  return answer(host.file_stamps(JSON.stringify(paths)));
}

/** Looks something up in the files of this Mac. `next()` waits for more of what it finds: `null` at its end. */
export const look = (request) => following(host.look(JSON.stringify(request)));

/** Replaces what a search found, or stops that. `next()` waits for how far it is: `null` at its end. */
export const replace = (request) => following(host.replace(JSON.stringify(request)));

/** Has git do something. `next()` waits for how far it is, and at last for how it ended. */
export const git = (request) => following(host.git(JSON.stringify(request)));

function following(id) {
  return {
    next: async () => JSON.parse((await host.look_next(id)) ?? "null"),
    stop: () => void host.look_stop(id),
  };
}

/** How long the window took lately, as it is now: it tells nobody of a change. */
export function perfSnapshot() {
  return JSON.parse(host.perf_snapshot());
}

// The host's way in.
Object.defineProperty(globalThis, "__deckhand", {
  value: Object.freeze({
    /** What moved in the views. */
    moved: (text) => applyViews(JSON.parse(text)),
    /** All there are. */
    whole: (text) => applyViews(JSON.parse(text), true),
    mods: (text) => store.setState({ mods: JSON.parse(text) }),
    ui: (text) => mergeUi(JSON.parse(text)),
    gone: (text) => {
      const names = new Set(JSON.parse(text));
      for (const one of watching) if (names.has(one.view) || names.has(one.application)) watching.delete(one);
    },
    /** Takes out the one that was stopped, and says which application's it was. */
    stopped: () => {
      const one = running;
      running = null;
      watching.delete(one);
      return one && String(one.application);
    },
    again: tell,
  }),
});
