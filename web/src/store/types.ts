// The store's shape. The core's slices are the deck.view selectors (src/core/ui_view*.odin) by
// name, with the fields this client reads: any may be missing (before the first view.full, or
// where the core leaves it out for a browser). Ids are numbers; times are Unix seconds.

import type { Checkout, PendingConfirmation, Project, SessionFolder, WebNewChoices } from "../state.ts";

export type PendingConfirmationRow = PendingConfirmation;

export interface MachineRow {
  no: number;
  name: string;
  status: string;
  action?: string;
  label?: string;
}
export interface ProjectRow {
  id: number;
  group?: string; // "chats": the Chats folder's entry
  display: string;
  machine: number;
  repo?: boolean;
  pinned?: boolean;
  pin_index?: number;
  listed?: boolean; // false for Chats too: a kind of its own, not a hidden project (select.ts pickable)
  launch_revision?: string; // another machine's: its core run and folder, for new_chat and new_claude_session
}
export interface Workspaces {
  selected?: number;
  host?: string;
  sort?: string;
  items?: ProjectRow[];
  machines?: MachineRow[];
}

export type Tier = "needs_you" | "working" | "done";
export interface SessionRow {
  id: number;
  project: number;
  title: string;
  home?: boolean;
  missing?: boolean;
  machine: number;
  agent: string; // pi | claude | files
  harness?: string;
  active_tab: number;
  tabs: number;
  pinned?: boolean;
  hidden?: boolean;
  pi_session_id?: string;
  shown_at?: number;
  comments?: number;
  waiting?: boolean;
  unseen?: boolean;
  question?: boolean;
  error?: boolean;
  working?: boolean;
  done?: boolean;
  attention_tier: Tier;
  sort_order: { recent: number; name: number; created: number; attention: number };
}
export interface HistoryRow {
  id: string;
  title: string;
  harness: string;
  updated_ts: number;
  project_id: number;
  gone?: boolean;
  hidden?: boolean;
}
export interface Sessions {
  current?: number;
  home?: number;
  count?: number;
  agent_name?: string;
  open?: SessionRow[];
  history?: HistoryRow[];
  chat_history?: HistoryRow[];
}

export type TabKind = "pi" | "claude" | "shell" | "editor" | "changes" | "markdown" | "browser" | "app" | "atlas_view";
export interface TabRow {
  id: number;
  session: number;
  kind: TabKind;
  set?: "ide" | "session";
  title: string;
  status: string; // running | exited | not_started
  pinned?: boolean;
  pane?: number;
  machine: number;
  harness?: string;
  agent?: string; // unknown | idle | working | error
  model?: string;
  waiting?: boolean;
  question?: boolean;
  unseen?: boolean;
  done?: boolean;
  dirty?: boolean;
  exit_message?: string;
  reload?: string; // "" | "changed" | "update"
}
export interface Tabs {
  session_title?: string;
  main_tab?: number;
  items?: TabRow[];
}

export interface ActionItem {
  id: string;
  rev: number;
  title: string;
  context?: string;
  mode: string; // open | single | multi
  status: string; // open | answered_pending | …
  free_text?: boolean;
  options?: { label: string; description?: string }[];
}
export interface PanelAction {
  id: string;
  label: string;
  asks?: boolean;
  prompt?: string;
}
export interface PanelRow {
  id: string;
  text?: string;
  title?: string;
  subtitle?: string;
  badge?: string;
  tone?: string;
  head?: boolean;
  indent?: number;
  actions?: PanelAction[];
}
export interface AgentRow {
  session: number;
  tab: number;
  harness: string;
  model?: string;
  state: string;
  waiting?: boolean;
  question?: boolean;
  last_message?: string;
  action_items?: ActionItem[];
  panels?: { id: string; title: string; rows: PanelRow[] }[];
}
export interface Agents {
  items?: AgentRow[];
}

export interface ChangeRow {
  path: string; // in the checkout
  status: string; // M | A | D | R | U | untracked
  scope: string; // uncommitted | committed
  staged?: boolean;
  binary?: boolean;
  untracked?: boolean;
  additions: number; // -1: not counted
  deletions: number;
  selected?: boolean;
  diff_loading?: boolean;
  diff?: string; // the selected file's, when the core has read it
  diff_notice?: string;
}
export interface Files {
  branch?: string;
  changes?: { selected?: number; branch?: string; loading?: boolean; error?: string; files?: ChangeRow[] };
  outline_symbols?: { name: string; kind: string; line: number; depth: number }[];
}

export interface Desk {
  current_session?: number;
  active_tab?: number;
  session_project?: number;
  workspace_at_mac?: boolean;
  home_open?: boolean;
  host_name?: string;
}
export interface Navigation {
  focus_widget?: string;
  left_tab?: string;
  left_open?: boolean;
  home_open?: boolean;
}
export type Status = Desk & Navigation & { session_count?: number; holder_lost?: boolean; allowed?: Record<string, boolean> };

export interface Settings {
  theme?: string;
  appearance?: string;
  text_size?: string;
  reduce_motion?: boolean;
  dim_panes_off?: boolean;
  agent_name?: string;
  updates?: { current?: string; latest?: string; phase?: string };
  safety?: { permission_level?: string; permission_summary?: string };
}

export interface JobRow {
  id: string;
  name: string;
  schedule_text?: string;
  next_text?: string;
  enabled?: boolean;
  paused?: boolean;
  running?: boolean;
  queued?: boolean;
  broken?: boolean;
  unread?: number;
  last_status?: string;
  last_headline?: string;
  last_at?: number;
  progress?: string;
  owner?: string;
  owner_kind?: string;
  error?: string;
  paused_why?: string;
  warnings?: string[];
  needs_you?: string[];
  needs_you_handled?: boolean;
  history?: string[];
  prompt?: string;
  model?: string;
}
export interface RemoteJobRow {
  id: string;
  machine: number;
  name: string;
  owner?: string;
  schedule_text?: string;
  running?: boolean;
  last_headline?: string;
}
export interface Jobs {
  unread?: number;
  limit_reached?: boolean;
  paused?: boolean;
  items?: JobRow[];
  remote?: RemoteJobRow[];
  runs?: { id: string; job_id: string; started_at: number; turns: number; log_tail?: string }[];
}

export interface MemoryItem {
  id: string;
  kind: string;
  tier?: string;
  title: string;
  body?: string;
  project?: string;
  date?: string;
}
export interface Atlas {
  pending?: number;
  unread?: number;
  name?: string;
  session?: number;
  tab?: number;
  status?: { model?: string; pending_proposals?: number };
  inbox?: { error?: string; count?: number; items?: { id: string; kind: string; summary: string; why?: string; scope?: string; preview?: string; target?: string; created_ts?: number }[] };
  memory?: { indexing?: boolean; total?: number; error?: string; recent?: MemoryItem[] };
  log?: { error?: string; items?: { change_id: number; ts: number; actor: string; summary: string; undoable?: boolean }[] };
}

export interface NoticeRow {
  id: number;
  kind: string;
  title: string;
  place?: string;
  read?: boolean;
  session?: number;
  tab?: number;
  job?: string;
  at?: number;
}
export interface Notifications {
  unread?: number;
  items?: NoticeRow[];
}

export interface Attention {
  waiting?: number;
  questions?: number;
  errors?: number;
  unseen?: number;
  needing_you?: number;
  pending_proposals?: number;
}

export interface Usage {
  items?: { label: string; source: string; plan?: string; limit_hit?: boolean; bars?: { name: string; label?: string; used: number; known?: boolean; resets_at?: number }[] }[];
}

export interface Views {
  workspaces: Workspaces;
  sessions: Sessions;
  tabs: Tabs;
  agents: Agents;
  files: Files;
  desk: Desk;
  navigation: Navigation;
  status: Status;
  settings: Settings;
  jobs: Jobs;
  atlas: Atlas;
  notifications: Notifications;
  attention: Attention;
  usage: Usage;
}
export type ViewName = keyof Views;

// ---- the page's own slices ----

// What the state stream alone carries (state.ts): a waiting confirmation's token and command, a
// project's or session's folder, the checkouts picked for them, and the New session picker's harnesses.
export interface Replica {
  confirmations: PendingConfirmation[];
  projects: Project[];
  choices: WebNewChoices[];
  sessions: SessionFolder[];
  checkouts: Checkout[];
}

// The last command that came back: a toast says a failure, a button its own state.
export interface WebResult {
  seq: number;
  command: string;
  ok: boolean;
  error: string;
}

export type Phase = "connecting" | "up" | "reconnecting" | "displaced" | "stopped" | "unpaired";
export interface Connection {
  phase: Phase;
  by: string; // displaced: who has the view ("": the Mac's own window)
  why: string; // stopped: the core's reason
  owner: boolean; // this page has the view: commands and keys go
  taking: boolean; // the user tapped Take view here, not theirs yet
  waiting: boolean; // displaced and the user chose to leave it there: the last view, inert
  epoch: number; // moves whenever the view is lost or regained (a decision made before is stale)
  host: string;
  methods: ReadonlySet<string>; // the commands the core takes from this browser
  viewError: string;
}

export type Profile = "compact" | "desktop";
export type Page = "now" | "spaces" | "atlas" | "jobs";
export type Drawer = "" | "sessions" | "tabs" | "settings" | "notices" | "new" | "more";
export interface Toast {
  id: number;
  text: string;
  err: boolean;
}
export interface Overlay {
  link: string | null; // a URL waiting for a tap
  copy: string | null; // text to copy by hand (no async clipboard here)
  select: string | null; // a terminal's text to select from
  closing: { type: string; [arg: string]: unknown } | null; // a close waiting for what becomes of its comments
}
export interface Ui {
  profile: Profile;
  page: Page;
  session: boolean; // the open session is on screen (compact: over the page)
  drawer: Drawer;
  palette: string | null; // the query it opened with
  sidebar: boolean;
  inspector: boolean;
  files: boolean; // the session's folder is on screen instead of its tab
  project: number; // Spaces: the project looked into (0: the list)
  job: string; // Jobs: the job looked into
  pending: Readonly<Record<string, number>>; // command keys on their way, and how many
  toasts: readonly Toast[];
  overlay: Overlay;
  // shown at once, until the core answers: its delta always comes before the command's result
  focus: { session: number; tab: number } | null;
}

export interface State extends Views {
  rev: number | null; // the core's revision the views are from; null before the first view.full
  replica: Replica;
  web_result: WebResult;
  connection: Connection;
  ui: Ui;
}
