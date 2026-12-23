// Types of store.js and of the store in it (zustand.js).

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

// --- the slices ---------------------------------------------------------------------------------
//
// One per selector of src/core/ui_view.odin, with its fields (store.test.ts compares them). Every
// field may be missing: before the first `view.full`, and where the core leaves it out for this
// client. Ids and times are numbers; times are Unix seconds.

/** One entry of a list, or a nested record, as the core wrote it. */
export type Row = { readonly [field: string]: any };

export interface WorkspacesSlice {
  readonly selected?: number;
  readonly machines_enabled?: boolean;
  readonly docks_active?: boolean;
  readonly host?: string;
  readonly open_folder?: boolean;
  readonly allowed?: Row;
  readonly recent_folders?: readonly any[];
  readonly sort?: string;
  readonly items?: readonly Row[];
  readonly can_forget_missing?: boolean;
  readonly machines?: readonly Row[];
  readonly docks?: readonly Row[];
  readonly dock_recipes?: readonly Row[];
}

export interface SessionsSlice {
  readonly current?: number;
  readonly home?: number;
  readonly global_view?: boolean;
  readonly count?: number;
  readonly view?: string;
  readonly sort?: string;
  readonly show_hidden?: boolean;
  readonly chat_sort?: string;
  readonly filter?: string;
  readonly only_running?: boolean;
  readonly only_waiting?: boolean;
  readonly only_pinned?: boolean;
  readonly agent_name?: string;
  readonly open?: readonly Row[];
  readonly listed?: readonly Row[];
  readonly history?: readonly Row[];
  readonly chat_history?: readonly Row[];
}

export interface DeskSlice {
  readonly current_session?: number;
  readonly active_tab?: number;
  readonly left_tab?: string;
  readonly session_project?: number;
  readonly workspace_at_mac?: boolean;
  readonly workspace?: string;
  readonly workspace_path?: string;
  readonly back_session?: number;
  readonly session_count?: number;
  readonly atlas_focus?: boolean;
  readonly files_focus?: boolean;
  readonly home_open?: boolean;
  readonly return_session?: number;
  readonly system_light?: boolean;
  readonly left_open?: boolean;
  readonly right_open?: boolean;
  readonly left_width?: number;
  readonly right_width?: number;
  readonly reload_gen?: number;
  readonly holder_lost?: boolean;
  readonly machine?: number;
  readonly host_name?: string;
  readonly allowed?: Row;
}

export interface NavigationSlice {
  readonly focus_widget?: string;
  readonly focus_target?: string;
  readonly left_tab?: string;
  readonly left_open?: boolean;
  readonly home_open?: boolean;
  readonly page_detail?: Row;
}

export interface StatusSlice {
  readonly current_session?: number;
  readonly active_tab?: number;
  readonly left_tab?: string;
  readonly session_project?: number;
  readonly workspace_at_mac?: boolean;
  readonly workspace?: string;
  readonly workspace_path?: string;
  readonly back_session?: number;
  readonly session_count?: number;
  readonly focus_widget?: string;
  readonly focus_target?: string;
  readonly home_open?: boolean;
  readonly return_session?: number;
  readonly system_light?: boolean;
  readonly left_open?: boolean;
  readonly right_open?: boolean;
  readonly left_width?: number;
  readonly right_width?: number;
  readonly reload_gen?: number;
  readonly holder_lost?: boolean;
  readonly machine?: number;
  readonly host_name?: string;
  readonly allowed?: Row;
}

export interface SettingsSlice {
  readonly theme?: string;
  readonly appearance?: string;
  readonly text_size?: string;
  readonly term_text_pt?: number;
  readonly reduce_motion?: boolean;
  readonly dim_panes_off?: boolean;
  readonly can_manage_tools?: boolean;
  readonly subagent_project?: string;
  readonly count?: any;
  readonly last_harness?: string;
  readonly groups?: any;
  readonly sections?: any;
  readonly items?: any;
  readonly looks?: any;
  readonly undo?: any;
  readonly project_harnesses_invalid?: boolean;
  readonly memory_projects?: any;
  readonly harnesses?: any;
  readonly machines?: any;
  readonly web?: any;
  readonly safety?: any;
  readonly updates?: any;
  readonly shortcuts?: any;
  readonly agent_name?: string;
  readonly memory_fts_retention?: any;
  readonly pi_path?: string;
  readonly web_listen?: string;
  readonly choices?: any;
  readonly notifications?: any;
  readonly confirm_policy?: any;
  readonly close_confirm?: any;
  readonly job_limits?: any;
  readonly claude_accounts?: any;
  readonly codex_accounts?: any;
  readonly agy_accounts?: any;
  readonly plugins?: any;
  readonly mcp_servers?: any;
  readonly skills?: any;
  readonly subagent_templates?: any;
  readonly subagent_native?: any;
  readonly subagent_profiles?: any;
  readonly harness_overlays?: any;
}

export interface JobsSlice {
  readonly unread?: number;
  readonly limit_reached?: boolean;
  /** No job can be kept: there is neither a main folder nor one of the jobs' own. */
  readonly no_folder?: boolean;
  readonly other_machines?: number;
  readonly items?: readonly Row[];
  readonly remote?: readonly Row[];
  readonly paused?: any;
  readonly limits?: Row;
  readonly runs?: readonly Row[];
}

export interface AtlasSlice {
  readonly pending?: number;
  readonly memory_indexing?: boolean;
  readonly unread?: number;
  readonly open?: boolean;
  readonly status?: any;
  readonly notes_warning?: string;
  readonly dismissed_log?: any;
  readonly name?: string;
  readonly session?: any;
  readonly tab?: any;
  readonly gathered?: boolean;
  readonly safety?: Row;
  readonly inbox?: Row;
  readonly undo?: Row;
  readonly memory?: Row;
  readonly log?: Row;
  readonly mods?: Row;
}

export interface NotificationsSlice {
  readonly unread?: number;
  readonly items?: readonly Row[];
  readonly web?: Row;
}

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

export interface ViewSlices {
  readonly workspaces: WorkspacesSlice;
  readonly sessions: SessionsSlice;
  readonly desk: DeskSlice;
  readonly navigation: NavigationSlice;
  readonly status: StatusSlice;
  readonly settings: SettingsSlice;
  readonly jobs: JobsSlice;
  readonly atlas: AtlasSlice;
  readonly notifications: NotificationsSlice;
}

export type ViewSlice = keyof ViewSlices;

export interface DeckhandState extends ViewSlices {
  /** The core's revision these slices are from; `null` before the first `view.full`. */
  readonly rev: number | null;
  readonly mods: ModsSlice;
  readonly ui: UiSlice;
  /** The core's other selectors (`agents`, `tabs`, `usage`, …), once it has sent them. */
  readonly [selector: string]: any;
}

export type DeckhandStore = Store<DeckhandState>;

/** The parts of the core's messages the store reads. */
export interface ViewFull {
  readonly type: "view.full";
  readonly rev: number;
  readonly views: { readonly [selector: string]: any };
}

export interface ViewDelta {
  readonly type: "view.delta";
  readonly rev: number;
  readonly views: { readonly [selector: string]: any };
}

export function createDeckhandStore(): DeckhandStore;
/** This window's store. */
export const store: DeckhandStore;
/** Everything the core shows this client; a slice it leaves out is emptied. Returns the slices that changed. */
export function applyViewFull(message: ViewFull, target?: DeckhandStore): string[];
/** The selectors that moved, each whole. Dropped before the first `view.full`. Returns the slices that changed. */
export function applyViewDelta(message: ViewDelta, target?: DeckhandStore): string[];
