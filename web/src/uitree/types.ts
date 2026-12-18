// The shared UI IR as the browser holds it: a TypeScript mirror of src/uiir/ir.odin (the node tree
// a Lua component renders into, docs/programmable-ide/W01-ARCHITECTURE.md §3.3) and the ui.*
// messages on channel 0 (§3.4, src/uiir/codec.odin). Names and enum order are the Odin ones; an
// enum is its wire name (the codec's *_NAMES tables), its number the index in those tables.
//
// Ids are u64 on the wire ("0x" + hex): held here as their canonical spelling ("0x" + lowercase hex,
// no leading zeros), so they compare and key as strings and never lose bits in a JS number.

export const API_REVISION = 1;
export const IR_WIRE = 1;
export const MAX_NODES = 20_000;
export const MAX_NODES_PER_COMPONENT = 4_000;
export const MAX_DEPTH = 64;
export const MAX_TEXT = 16 * 1024; // UTF-8 bytes in one string
export const MAX_STRINGS = 4 * 1024 * 1024; // UTF-8 bytes in a whole tree
export const MAX_ACTIONS = 8_192;
export const MAX_SAFE_INT = Number.MAX_SAFE_INTEGER; // 2^53 - 1: what a JS client reads exactly
export const MAX_U16 = 0xffff;
export const MAX_U32 = 0xffffffff;
export const TINT_MAX = 99; // a tint's percent: 1..99 (uiir.TINT_MAX)
export const REVEAL_HOVER = 1; // style.reveal: "hover" (uiir.REVEAL_HOVER)
// the kinds a reveal is refused on (uiir.REVEAL_REFUSED): small row actions only
export const REVEAL_REFUSED: ReadonlySet<string> = new Set(["stack", "split", "scroll", "virtual_list", "menu", "dialog", "tooltip", "slot", "surface", "native"]);

export const PROFILE_NAMES = ["desktop", "compact"] as const;
export type Profile = (typeof PROFILE_NAMES)[number];

export const NODE_KIND_NAMES = [
  "none", "row", "column", "stack", "grid", "split", "scroll", "virtual_list", "spacer", "separator",
  "text", "icon", "badge", "markdown", "diff", "button", "toggle", "field", "menu", "menu_item",
  "tree", "tree_item", "tabs", "tab", "table", "dialog", "tooltip", "focus_group", "slot", "surface", "native",
] as const;
export type NodeKind = (typeof NODE_KIND_NAMES)[number];

export const SURFACE_KIND_NAMES = ["none", "terminal", "editor", "browser", "image", "diff", "app", "markdown"] as const;
export type SurfaceKind = (typeof SURFACE_KIND_NAMES)[number];

export const NATIVE_KIND_NAMES = ["none", "approval", "origin_label", "attention", "recovery"] as const;
export type NativeKind = (typeof NATIVE_KIND_NAMES)[number];

// Event_Kind: an index into UiNode.events.
export const EVENT_NAMES = ["press", "change", "submit", "select", "toggle", "drop", "context", "double_click", "drag"] as const;
export type EventKind = (typeof EVENT_NAMES)[number];

// Node_Flag: bit i of UiNode.flags is FLAG_NAMES[i].
export const FLAG_NAMES = ["hidden", "virtual", "clip", "wrap", "selected", "disabled", "modal", "mirror", "replace_parent", "code", "save_key", "file_keys", "no_dismiss", "elide_end", "elide_middle", "end_sheet", "tabular"] as const;
export type NodeFlag = (typeof FLAG_NAMES)[number];
export const FLAG: Readonly<Record<NodeFlag, number>> = {
  hidden: 1 << 0, virtual: 1 << 1, clip: 1 << 2, wrap: 1 << 3, selected: 1 << 4, disabled: 1 << 5, modal: 1 << 6, mirror: 1 << 7,
  replace_parent: 1 << 8, code: 1 << 9, save_key: 1 << 10, file_keys: 1 << 11, no_dismiss: 1 << 12, elide_end: 1 << 13, elide_middle: 1 << 14, end_sheet: 1 << 15, tabular: 1 << 16,
};

export const SIZE_KIND_NAMES = ["fit", "grow", "fixed", "percent"] as const;
export type SizeKind = (typeof SIZE_KIND_NAMES)[number];
export const DIR_NAMES = ["row", "column"] as const;
export type Dir = (typeof DIR_NAMES)[number];
export const TRUST_NAMES = ["bundled", "user", "mod"] as const;
export type Trust = (typeof TRUST_NAMES)[number];

// Action_Spec kinds (§3.2) as the action's `kind` byte: who handles an activation.
export const ACTION_KIND = { core: 0, native: 1, intent: 2, mod: 3 } as const;
// Surface.view_kind: what Surface.view names.
export const VIEW_KIND = { none: 0, tab: 1, doc: 2 } as const;

// f32s (Math.fround'ed): a size is left out on the wire when all four are zero (kind fit).
export interface Size {
  kind: SizeKind;
  v: number;
  min: number;
  max: number;
}
export interface Layout {
  w: Size;
  h: Size;
  pad: readonly [number, number, number, number]; // u16: top, right, bottom, left
  gap: number; // u16
  dir: Dir;
  align: number; // u8
  justify: number; // u8
  split: number; // u32 split_ratio_key
}
// Token numbers: 1-based into UiTheme.tokens, 0 unset.
export interface Style {
  bg: number;
  fg: number;
  border: number;
  radius: number;
  weight: number; // u8
  tone: number; // u8
  motion: number; // u8
  size: number; // u8: 0 unset, else caption, body, title, heading, display
  // A tint ("accent/12"): the token at this percent of its alpha; 0 as the theme gives it, else 1..99.
  bg_alpha: number; // u8
  fg_alpha: number; // u8
  border_alpha: number; // u8
  // reveal = "hover": 0 always drawn, 1 drawn while its parent is hovered, focused within or selected
  reveal: number; // u8
}
export interface Semantics {
  role: number; // u8
  label: string;
  desc: string;
  live: number; // u8: 0 off, 1 polite, 2 assertive
}
export interface Focus {
  on: boolean;
  order: number; // i16
  shortcut?: number; // u8 native workspace command
  nav: number; // u8 group_nav: 0 none, 1 vertical, 2 horizontal, 3 grid
}
export interface SurfaceRef {
  kind: SurfaceKind;
  view: string; // a tab id or doc id, canonical "0x…" ("0x0": none)
  vk: number; // u8 view_kind (VIEW_KIND)
}
export interface SourceLoc {
  component: string; // rendered component id on its root, empty elsewhere
  file: string;
  line: number; // u32
}

// A node's own fields: what a put carries (no id, links or children).
export interface NodeFields {
  kind: NodeKind;
  key: string;
  provider: number; // u16 index into UiTree.providers
  component: number; // u16
  layout: Layout;
  style: Style;
  sem: Semantics;
  focus: Focus;
  text: string;
  icon: string;
  events: readonly number[]; // [EVENT_NAMES.length] Action_Ref (0 none)
  surface: SurfaceRef;
  native: NativeKind;
  flags: number; // bit set of FLAG
  src: SourceLoc;
}

export interface UiNode extends NodeFields {
  readonly id: string;
  readonly parent: string; // "" for the root
  readonly children: readonly string[];
}

// One action slot: args canonical JSON ("" none). A cleared slot is null.
export interface UiAction {
  id: string;
  args: string;
  kind: number; // u8 (ACTION_KIND)
}
export interface UiProvider {
  id: string;
  trust: Trust;
  gen: number;
  hash: string; // 64 lowercase hex digits, "" for none (all zero)
}
export interface UiDiag {
  provider: number; // index into UiTree.providers
  component: string;
  file: string;
  line: number;
  level: number;
  text: string;
}
// Tokens sorted by name (UTF-8 byte order), unique: token number i names tokens[i - 1].
export interface UiTheme {
  hash: string; // canonical "0x…"
  tokens: readonly (readonly [string, string])[];
}

// A committed, immutable tree. Applying a patch makes a new UiTree and keeps the UiNode objects of
// every unchanged subtree (a node whose fields or any descendant changed is a new object), so a
// renderer can skip what did not change by identity.
export interface UiTree {
  gen: number;
  base: number;
  viewRev: number;
  api: number;
  profile: Profile;
  root: string; // "" for an empty tree
  nodes: ReadonlyMap<string, UiNode>;
  order: readonly string[]; // the node array's order (ui.full's; pre-order after a patch)
  actions: readonly (UiAction | null)[]; // [0] is the null sentinel; null: a cleared slot
  providers: readonly UiProvider[];
  diags: readonly UiDiag[];
  theme: UiTheme;
}

// ---- ui.patch ops (§3.4; diff.odin's semantics) ----

export type PatchOp =
  | { op: "put"; id: string; parent: string; node: NodeFields } // parent "0x0": the root
  | { op: "kids"; id: string; kids: readonly string[] }
  | { op: "text"; id: string; text: string }
  | { op: "del"; id: string }
  | { op: "act"; index: number; id: string; args: string; kind: number } // id "": clear the slot
  | { op: "theme"; hash: string; tokens: readonly (readonly [string, string])[] }
  | { op: "diag"; provider: string; component: string; file: string; line: number; level: number; text: string };

export interface UiPatch {
  base: number;
  gen: number;
  viewRev: number;
  ops: readonly PatchOp[];
}

// ---- messages (channel 0, JSON) ----

export type WireId = string; // "0x" + hex

export interface UiFullMsg {
  v: 1;
  type: "ui.full";
  gen: number;
  base?: number;
  view_rev: number;
  api: number;
  profile: Profile;
  theme: { hash: WireId; tokens: Record<string, string> };
  root?: WireId;
  nodes: object[];
  actions?: (object | null)[];
  providers?: object[];
  diags?: object[];
  part?: number;
  parts?: number;
}
export interface UiPatchMsg {
  v: 1;
  type: "ui.patch";
  base: number;
  gen: number;
  view_rev: number;
  ops: unknown[][];
}
export type UiResetWhy = "api_mismatch" | "too_large" | "host_restart" | string;
export interface UiResetMsg {
  v: 1;
  type: "ui.reset";
  why: UiResetWhy;
}

export interface UiViewport {
  w: number;
  h: number;
  scale: number;
}
export interface UiSubscribeMsg {
  type: "ui.subscribe";
  root: string;
  profile: Profile;
  have: number;
  viewport: UiViewport;
}
export interface UiEventMsg {
  type: "ui.event";
  gen: number;
  node: WireId;
  event: EventKind;
  args: Record<string, unknown>;
}
export interface UiAckMsg {
  type: "ui.ack";
  gen: number;
}
export interface UiUnsubscribeMsg {
  type: "ui.unsubscribe";
}

// ---- small helpers ----

export const ZERO_SIZE: Size = Object.freeze({ kind: "fit", v: 0, min: 0, max: 0 }) as Size;

export function emptyFields(kind: NodeKind = "none"): NodeFields {
  return {
    kind,
    key: "",
    provider: 0,
    component: 0,
    layout: { w: ZERO_SIZE, h: ZERO_SIZE, pad: [0, 0, 0, 0], gap: 0, dir: "row", align: 0, justify: 0, split: 0 },
    style: { bg: 0, fg: 0, border: 0, radius: 0, weight: 0, tone: 0, motion: 0, size: 0, bg_alpha: 0, fg_alpha: 0, border_alpha: 0, reveal: 0 },
    sem: { role: 0, label: "", desc: "", live: 0 },
    focus: { on: false, order: 0, nav: 0 },
    text: "",
    icon: "",
    events: EVENT_NAMES.map(() => 0),
    surface: { kind: "none", view: "0x0", vk: 0 },
    native: "none",
    flags: 0,
    src: { file: "", line: 0, component: "" },
  };
}

export const hasFlag = (n: { flags: number }, f: NodeFlag): boolean => (n.flags & FLAG[f]) !== 0;

export function eventAction(n: NodeFields, e: EventKind): number {
  return n.events[EVENT_NAMES.indexOf(e)] ?? 0;
}

// A surface's view as a JS number (a tab or doc id), or 0 past 2^53 - 1.
export function viewNumber(view: string): number {
  const v = BigInt(view);
  return v <= BigInt(MAX_SAFE_INT) ? Number(v) : 0;
}
