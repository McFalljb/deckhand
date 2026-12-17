// The web side of the tree's look: the Study 06 visual tokens live in uitree.css (dark and light);
// the tree's own theme (tree.theme.tokens) arrives as CSS custom properties on the host element,
// each value checked first so a theme can set a colour or a length and nothing else. A node's
// layout and style become an inline style of those properties only. Plus placePopover, the
// native window's popover placement (src/ui_overlay.odin place_popover), for tooltips and menus.

import { hasFlag, type Layout, type NodeFields, type Size, type Style, type UiNode, type UiTheme } from "./types.ts";

// src/theme.odin / src/ui_overlay.odin, in CSS pixels (the window's px() at scale 1)
export const SP_1 = 4;
export const SP_2 = 8;
export const MENU_ROW_H = 26;
export const POPOVER_MAX_H = 380;
export const TAP = 44; // a touch target's least side (Phone Study 03)

const TOKEN_NAME = /^[A-Za-z0-9_.-]{1,64}$/;
// colours, lengths, numbers, simple functions of them: no url(), image(), var() or any other way
// to reach outside the value
const TOKEN_VALUE = /^[#A-Za-z0-9 .,%()+\-/]{0,160}$/;
const TOKEN_FUNCS = /^(?:rgb|rgba|hsl|hsla|oklch|oklab|lab|lch|color-mix|calc|min|max|clamp)$/i;

export function tokenValueOk(v: string): boolean {
  if (!TOKEN_VALUE.test(v)) return false;
  for (const m of v.matchAll(/([A-Za-z-]+)\s*\(/g)) if (!TOKEN_FUNCS.test(m[1])) return false;
  return true;
}

// The theme as custom properties: by token number (--uin-<N>: what node styles use, so a theme
// change restyles without re-rendering a node) and --ui-<name> (what uitree.css falls back from).
// A bad name or value is left out (the Study 06 default shows).
const themeStyles = new WeakMap<UiTheme, Record<string, string>>();
export function themeVars(theme: UiTheme): Record<string, string> {
  const cached = themeStyles.get(theme);
  if (cached) return cached;
  const out: Record<string, string> = {};
  theme.tokens.forEach(([name, value], i) => {
    if (!tokenValueOk(value)) return;
    // Like native uit_parse_len, accept both unitless and px corner radii.
    const radius = name.startsWith("radius.") && /^(\d+(?:\.\d+)?)(?:px)?$/.exec(value);
    out[`--uin-${i + 1}`] = radius ? `${Math.min(64, Number(radius[1]))}px` : value;
    if (name.startsWith("motion.")) {
      if (!/^\d+$/.test(value) || Number(value) > 1000) return;
      value += "ms";
    }
    if (TOKEN_NAME.test(name)) out[`--ui-${name.replace(/\./g, "-")}`] = value;
  });
  themeStyles.set(theme, out);
  return out;
}

const tok = (n: number) => `var(--uin-${n})`;
// A tint ("accent/12", 1..99): the token at that percent of its alpha over what is beneath, as the
// window's ui_tree_token_color.
export const tint = (n: number, pct: number) => (pct ? `color-mix(in srgb, ${tok(n)} ${pct}%, transparent)` : tok(n));

function sizeCss(s: Size, axis: "width" | "height", parentDir: "row" | "column" | null, out: Record<string, string>) {
  const main = parentDir === (axis === "width" ? "row" : "column");
  switch (s.kind) {
    case "grow":
      if (main) out.flex = `${s.v || 1} 1 0`;
      else if (s.max) out[axis] = "100%"; // a capped child still follows the parent's alignment
      else out.alignSelf = "stretch";
      break;
    case "fixed":
      out[axis] = `${s.v}px`;
      if (main) out.flexShrink = "0";
      break;
    case "percent":
      out[axis] = `${s.v}%`;
      break;
  }
  const minK = axis === "width" ? "minWidth" : "minHeight", maxK = axis === "width" ? "maxWidth" : "maxHeight";
  if (s.min) out[minK] = `${s.min}px`;
  else if (s.kind === "grow" && main) out[minK] = "0";
  if (s.max) out[maxK] = `${s.max}px`;
}

// layout.align and .justify as the Lua VM writes them (UI_ALIGN_NAMES: 0 unset, start, center,
// end, stretch, between)
const ALIGN = ["", "flex-start", "center", "flex-end", "stretch", "stretch"];
const JUSTIFY = ["", "flex-start", "center", "flex-end", "flex-start", "space-between"];

// A node's inline style: its layout (in its parent's direction) and its tokens.
export function nodeStyle(n: { layout: Layout; style: Style; kind: UiNode["kind"] }, parentDir: "row" | "column" | null): Record<string, string> {
  const out: Record<string, string> = {};
  const l = n.layout;
  // Dialogs float in a viewport grid, not their logical parent's flexbox. A
  // grow height needs a definite size or the scrolling body collapses to zero.
  if (n.kind === "menu" && l.w.kind === "fixed") out.width = `${l.w.v / 16}rem`;
  else if (n.kind === "dialog" && l.w.kind === "grow") out.width = l.w.max ? `${l.w.max}px` : "100%";
  else sizeCss(l.w, "width", parentDir, out);
  if (n.kind === "dialog" && l.h.kind === "grow") out.height = l.h.max ? `${l.h.max}px` : "100%";
  else sizeCss(l.h, "height", parentDir, out);
  // Intrinsic controls scale with the browser's base font. Fixed rows and surfaces
  // keep their geometry (windowing and pointer hit tests depend on it).
  const intrinsic = l.h.kind === "fit";
  const space = (x: number) => intrinsic ? `${x / 16}rem` : `${x}px`;
  if (intrinsic && l.h.min) out.minHeight = space(l.h.min);
  if (intrinsic && l.w.min) out.minWidth = space(l.w.min);
  if (l.h.min) out["--uit-min-h"] = out.minHeight;
  if (l.w.min) out["--uit-min-w"] = out.minWidth;
  if (l.pad.some((x) => x)) out.padding = l.pad.map(space).join(" ");
  if (l.gap) out.gap = space(l.gap);
  if (n.kind === "text" && l.justify === 2) out.textAlign = "center";
  if (n.kind === "row" || n.kind === "column" || n.kind === "focus_group" || n.kind === "slot") {
    if (l.align) out.alignItems = ALIGN[l.align] ?? "stretch";
    if (l.justify) out.justifyContent = JUSTIFY[l.justify] ?? "flex-start";
  }
  if (n.kind === "button" || n.kind === "tab") {
    if (l.justify) out.justifyContent = JUSTIFY[l.justify];
    if (parentDir === "column" && l.w.kind === "fit") out.width = "fit-content";
  }
  // A meter's fill is a percentage spacer, not the default flexible gap.
  if (n.kind === "spacer" && (parentDir === "row" ? l.w : l.h).kind === "percent") out.flex = "none";
  const s = n.style;
  if (s.bg) {
    // A shorthand background would erase the search glyph and hover overlay.
    const layered = n.kind === "field" || n.kind === "button" || n.kind === "tab" || n.kind === "menu_item" || n.kind === "toggle";
    out[layered ? "backgroundColor" : "background"] = tint(s.bg, s.bg_alpha);
  }
  if (s.fg) out.color = tint(s.fg, s.fg_alpha);
  if (s.border) out.border = `1px solid ${tint(s.border, s.border_alpha)}`;
  if (s.radius) out.borderRadius = tok(s.radius);
  return out;
}

// The selection edge (UI-API.md, "Selection"; src/ui_tree.odin uit_sel_edge is the same rule): a
// selected, enabled node without a border of its own draws a 2 px leading edge when it is a tab in
// a vertical tab list, a tree item, or a button that grows across its row, holds child nodes and
// is not centred. -1: no edge; 0: the accent; else the token number of the area's <area>_accent
// when the fill is <area>_sel (Dry Docks' dock_sel, Atlas's atlas_sel).
export function selEdge(n: NodeFields & { children: readonly string[] }, parent: NodeFields | undefined, theme: UiTheme): number {
  if (!hasFlag(n, "selected") || hasFlag(n, "disabled") || n.style.border) return -1;
  const verticalTab = n.kind === "tab" && parent?.kind === "scroll" && parent.layout.dir !== "row" && parent.sem.role === 7; // tablist
  const grows = n.kind === "button" && n.layout.w.kind === "grow" && n.children.length > 0 && n.layout.justify !== 2;
  if (!verticalTab && !grows && n.kind !== "tree_item") return -1;
  const name = n.style.bg ? theme.tokens[n.style.bg - 1]?.[0] ?? "" : "";
  if (name.length > 4 && name.endsWith("_sel")) {
    const i = theme.tokens.findIndex(([k]) => k === name.slice(0, -4) + "_accent");
    if (i >= 0) return i + 1;
  }
  return 0;
}

// The direction a container lays its children out in ("" for none: they stack or flow).
export function childDir(n: { kind: UiNode["kind"]; layout: Layout }): "row" | "column" | null {
  switch (n.kind) {
    case "row":
    case "button":
    case "menu_item":
    case "tabs":
      return "row";
    case "column":
    case "menu":
    case "tree":
    case "scroll":
    case "virtual_list":
    case "dialog":
      return "column";
    case "focus_group":
    case "slot":
    case "split":
      return n.layout.dir;
    default:
      return null;
  }
}

export interface PopoverPlacement {
  x: number;
  y: number;
  w: number;
  h: number;
  flipped: boolean;
  scrolling: boolean;
}

// place_popover: below the anchor {x, y, w, h} when it fits (or below has at least as much room),
// else above; height capped at min(380, the room on that side) (maxH when > 0), clamped into the
// window with an SP_2 margin. A point anchor (w = h = 0) has no gap.
export function placePopover(anchor: readonly [number, number, number, number], prefW: number, prefH: number, winW: number, winH: number, maxH = 0): PopoverPlacement {
  const margin = SP_2;
  const gap = anchor[2] > 0 || anchor[3] > 0 ? SP_1 : 0;
  const capH = maxH > 0 ? maxH : POPOVER_MAX_H;
  const belowTop = anchor[1] + anchor[3] + gap;
  const spaceBelow = Math.max(0, winH - belowTop - margin);
  const spaceAbove = Math.max(0, anchor[1] - gap - margin);
  let flipped = false;
  let availH = spaceBelow;
  if (prefH > spaceBelow && spaceAbove > spaceBelow) {
    flipped = true;
    availH = spaceAbove;
  }
  const minSide = Math.min(MENU_ROW_H * 2, Math.max(winH - 2 * margin, MENU_ROW_H));
  const limitH = Math.min(capH, Math.max(availH, minSide));
  const scrolling = prefH > limitH + 0.5;
  const h = scrolling ? limitH : prefH;
  let y = flipped ? anchor[1] - gap - h : belowTop;
  y = Math.min(Math.max(y, margin), Math.max(winH - h - margin, margin));
  const w = Math.min(prefW, Math.max(winW - 2 * margin, 80));
  const x = Math.min(Math.max(anchor[0], margin), Math.max(winW - w - margin, margin));
  return { x, y, w, h, flipped, scrolling };
}
