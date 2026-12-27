declare module "deckhand" {
  import type { DeckhandState, DeckhandStore, Ended, PanelCommand, PanelCommandName } from "@lib/store.js";

  /** Everything the core shows this window: `store.getState().sessions`. A mod's has no more than a mod may see. */
  export const store: DeckhandStore;

  /**
   * What `selector` says of the store, kept up to date. A change of it draws this view again, and
   * nothing else does. Call it in the view's `init`; read `.value` in `render`. Pass `shallow` (from
   * `lib/store.js`) when the selector builds a new list or object.
   */
  export function watch<T>(selector: (state: DeckhandState) => T, equality?: (a: T, b: T) => boolean): { readonly value: T };

  /** What the old core said to a command. It is always an answer, never an exception: look at `ok`. (goes with the old core) */
  export interface Result {
    readonly ok: boolean;
    readonly error?: string;
    readonly data?: any;
    readonly created_id?: number;
    readonly needs_confirmation?: { readonly summary: string; readonly by: string; readonly token: string };
  }

  /**
   * Sends a command as the user. Not in `render`. A mod may not: it has `action`.
   *
   *     await command({ type: "session.close", session });
   *
   * As long as the window is on the old core it takes that one's instead: `close_session`. (goes with the old core: the first of these two.
   * `quit` is in both, and has that one's types until then.)
   */
  export function command(command: Command): Promise<Result>;
  export function command<T extends PanelCommandName>(command: PanelCommand<T>): Promise<Ended<T>>;

  /**
   * For a mod: runs one of its own actions, as the mod. Only when the user asks for it: in the handler
   * of a click, a key or a submit, before its first `await`.
   */
  export function action(id: string): Promise<Result>;

  /** Runs one of the window's actions, as its shortcut and its menu item do. Not for a mod. */
  export function run(id: ActionId): void;

  /** Each of the window's actions: what it is called, and the key it has unless `keys.json` gives it another. For a mod there are none. */
  export const ACTIONS: readonly { readonly id: ActionId; readonly label: string; readonly shortcut: string | null }[];

  /** Changes the `ui` slice of the store for every panel. `null` takes a field out. */
  export function setUi(partial: { readonly [field: string]: unknown }): void;

  /** A passing message in the window's corner. Not for a mod. */
  export function toast(text: string, tone?: "neutral" | "accent" | "success" | "warning" | "danger" | "info"): void;

  /**
   * Opens the Mac's own folder chooser and gives the whole path of the folder, or `null` when the user
   * chooses none. Only when the user asks for it: in the handler of a click, a key or a submit, before its
   * first `await`. There is one at a time. Not for a mod.
   */
  export function pickFolder(): Promise<string | null>;

  /** Puts files on the clipboard, as the Finder's Copy does: it pastes them, and a text field their paths. Not for a mod. */
  export function copyFiles(paths: readonly string[]): void;

  /**
   * Puts a secret on the clipboard, marked so that no clipboard manager shows or keeps it. After a minute it is taken off
   * again, unless something else was copied since. Only when the user asks for it, as `pickFolder()`. Not for a mod.
   */
  export function copySecret(text: string): void;

  /** The files on the clipboard, those of `copyFiles()` or the Finder's: their whole paths, none when it holds other things. Not for a mod. */
  export function copiedFiles(): Promise<string[]>;

  export interface FileStamp {
    /** Which file it is: the same wherever it is moved, another for one that took its place. `null`: this system does not tell. */
    readonly file: string | null;
    /** How it stands: another once it was written to, of a folder at any depth. `null`: a folder with too much in it to say. */
    readonly state: string | null;
    readonly empty: boolean;
  }

  /** What each file or folder is and how it stands now, to tell later whether it is that one still and as it was; `null` where there is nothing. Not for a mod. */
  export function fileStamps(paths: readonly string[]): Promise<Array<FileStamp | null>>;

  /**
   * Looks something up in the files of this Mac, off the window's thread. Only for the panels Deckhand
   * ships: not for a mod, nor a panel of the user's own.
   *
   *     const found = look({ type: "search", root, text: "needle" });
   *     for (let some; (some = await found.next()); ) show(some);
   *
   * What each answers is in `window/src/look.rs`.
   */
  export function look(request: { readonly type: "search" | "files" | "symbols" | "git_state" | "git_branches" | "git_name" | "git_log" | "git_commit"; readonly [argument: string]: unknown }): Looking;
  /**
   * Replaces what a search with `replace` found, or stops that: it writes to the user's files. Only for the
   * panels Deckhand ships, in the handler of a click, a key or a submit, and before its first `await`.
   * What it takes and answers is in `window/src/replace.rs`.
   */
  export function replace(request: { readonly plan: number; readonly out: readonly string[]; readonly only?: string } | { readonly stop: true }): Looking;
  export interface Looking {
    /** More of what it found, or `null` when that was all, or it was stopped. One at a time. */
    next(): Promise<any>;
    /** Nobody waits for it any more. */
    stop(): void;
  }

  /**
   * Has git do something in a checkout: switch, fetch, pull, push. Only when the user asks for it: in the
   * handler of a click, a key or a submit, before its first `await`; and only for the panels Deckhand ships.
   * What there is to do, and what it says on its way, is in `window/src/git/act.rs`.
   */
  export function git(request: { readonly do: string; readonly root: string; readonly [argument: string]: unknown }): Looking;

  /** Times in milliseconds: the last one, and what the last 128 were. `count` and `slow_count` are of all since the window opened. */
  export interface PerfStats {
    readonly p50_ms: number;
    readonly p95_ms: number;
    readonly max_ms: number;
    readonly last_ms: number;
    readonly count: number;
    /** Over 16 ms, a command over 50 ms. */
    readonly slow_count: number;
  }

  export interface PerfSnapshot {
    /** What the core said in one turn, until every panel and mod has heard of it. */
    readonly frames: PerfStats;
    /** Each frame that drew the panel again. */
    readonly panels: Array<PerfStats & { readonly name: string }>;
    /** By the command's type: until the core's first answer. */
    readonly commands: Array<PerfStats & { readonly type: string }>;
  }

  /** How long the window took lately. Ask when you want it: no `watch()` hears of a change. Not for a mod. */
  export function perfSnapshot(): PerfSnapshot;

  /**
   * A place the window fills: a terminal, an editor, a page. It is as large as what it is in. The same
   * `id` keeps the same surface from one draw to the next. Not for a mod.
   *
   *     div().flex_1().child(Surface.new("term-3-0", { kind: "terminal", session: 3, tab: 0 }))
   */
  export const Surface: { new: (id: string, props: { kind: SurfaceKind; [prop: string]: unknown }) => Element };

  /** The place of a mod's pane, which the window labels as the mod's. Not for a mod. */
  export const ModSlot: { new: (id: string, props: { mod: string; pane: string; [prop: string]: unknown }) => Element };

  type Element = import("gpui-kit").Element;
