// What a panel gets of the core, what it can send, and what it never gets. (Below that: the store.)
//
// GETS. `state.views` is what the core shows this window: the `Views` of the protocol, as they are, under the
// protocol's own names (protocol.gen.ts says what each has). Nothing is renamed, joined or worked out on the way.
//
//   state.views.tabs?.[tab]?.title      most are maps by id: tabs, sessions, projects, agents, docs, services, chat …
//   state.views.settings                 the others are one entry each: settings, jobs, atlas, desk, status …
//
//   - Entry by entry. Only what moved is put in, by one change of the store for each message: a row that did not
//     move stays the same object, so `watch((s) => s.views.tabs?.[tab])` draws for that row alone. An entry that
//     moved is new, whatever in it did not. So watch the field you draw, or give `watch` `shallow`.
//     Nothing here compares: after a lost link, too, the window hands over only what is different.
//   - A view that is missing was not read yet, or may not be. One that is empty has nothing. Say which.
//   - The order of a map means nothing: rows that have an order say it (`pinned`, `created`, `AttentionView.rows`).
//   - While there is no link (`state.ui.core`) the views are the last ones. Show them, and offer nothing to press.
//   - An id with `@` in it is another machine's.
//
// CAN SEND. `command({ type: "tab.close", tab })`: each command of the protocol, as the user, but for
// `NeverFromAPanel`. It never fails, and always ends: `Ended`. By then `state.views` shows what it did.
//   - `refused`: go by `code`, `detail` and `lift`, never by the words of `message`.
//   - The user is asked first: that is no end. The question is Deckhand's own prompt, and the answer comes here after it.
//   - `unknown`: it may have been done. Say so, and send nothing again by yourself.
//
// NEVER GETS.
//   - A token, wherever it stands: not in a view, a reply or a refusal. (The code of `web.pair` is there to be shown.)
//   - A question, and what would answer it: `views.confirmations` is not here, and what answers one cannot be sent.
//     `attention` says that something waits, and where.
//   - A path of another machine as one of this one: a `HostPath` is always of this machine. What is there is opened
//     by its id (`machine.open_page`).

import type { CommandName, Commands, Refusal, Views, ViewsDelta } from "./protocol.gen.js";

/**
 * What answers a question, or decides for the user what only Deckhand's own prompt may ask; and what the window says for
 * itself. The window itself refuses them, whatever a panel's types say (window/crates/deckhand-shell/src/trust.rs).
 */
export type NeverFromAPanel =
  | "confirm.accept" | "confirm.cancel" | "ask.answer" | "plugin.approve" | "plugin.propose" | "plugin.prompt_reply" | "holder.replace"
  | "plugin.approve_remote_panel" | "plugin.report" | "ui.look.set" | "browser.take_over" | "request.cancel" | "request.outcome"
  | "browser.answer_dialog" | "browser.answer_permission" | "browser.answer_popup" | "browser.answer_upload" | "browser.download";
export type PanelCommandName = Exclude<CommandName, NeverFromAPanel>;
export type PanelCommand<T extends PanelCommandName = PanelCommandName> = { readonly type: T } & Commands[T]["arguments"];
export type PanelViews = Readonly<Omit<Views, "confirmations">>;
export type PanelViewsDelta = Readonly<Omit<ViewsDelta, "confirmations">>;

/** How a command ended. Exactly one of these for each, however long it takes. */
export type Ended<C extends CommandName = CommandName> =
  | { readonly end: "ok"; readonly reply: Commands[C]["reply"] }
  /** It is done, by this or before it, and there is no answer to it: ask for what you need. */
  | { readonly end: "done" }
  | { readonly end: "refused"; readonly refusal: Refusal }
  /** It did nothing, and never will. */
  | { readonly end: "not_run"; readonly why: "offline" | "not_allowed" | "too_large" | "link_lost" | "changed" }
  | { readonly end: "unknown"; readonly refusal?: Refusal };

// --- the store ----------------------------------------------------------------------------------

export type Listener<T> = (state: T, previous: T) => void;
export type Unsubscribe = () => void;

export interface SetState<T> {
  (partial: Partial<T> | ((state: T) => Partial<T> | T), replace?: false): void;
  (state: T | ((state: T) => T), replace: true): void;
}

export interface Store<T> {
  getState(): T;
  getInitialState(): T;
  setState: SetState<T>;
  /** Told of every change. */
  subscribe(listener: Listener<T>): Unsubscribe;
  /** Told only when `selector(state)` changed. `equalityFn` is `Object.is` unless given: pass `shallow` when the selector builds an object or a list. */
  subscribeWithSelector<U>(selector: (state: T) => U, listener: (value: U, previous: U) => void, equalityFn?: (a: U, b: U) => boolean): Unsubscribe;
}

export function createStore<T extends object>(init: T | ((set: SetState<T>, get: () => T, store: Store<T>) => T)): Store<T>;
export function shallow<T>(a: T, b: T): boolean;

// --- the window's own ---------------------------------------------------------------------------

/** A running mod, from `mods.ui_bundle`, without its files. */
export interface ModInfo {
  readonly id: string;
  readonly hash: string;
  readonly caps: readonly string[];
}

/** The window's own, set by the host with `setState`. */
export interface ModsSlice {
  readonly items: readonly ModInfo[];
}

/** The window's own, gone when it closes. A panel adds its fields by declaration merging. */
export interface UiSlice {
  readonly [field: string]: unknown;
}

export interface DeckhandState {
  /** What the core shows this window: at the head of this file. */
  readonly views: PanelViews;
  readonly mods: ModsSlice;
  readonly ui: UiSlice;
}

export type DeckhandStore = Store<DeckhandState>;

export function createDeckhandStore(): DeckhandStore;
/** This window's store. */
export const store: DeckhandStore;
/** What moved in the views: entries by their id, `null` for one that is gone, and the others whole. `whole`: these are all there are. */
export function applyViews(moved: PanelViews | PanelViewsDelta, whole?: boolean, target?: DeckhandStore): void;
