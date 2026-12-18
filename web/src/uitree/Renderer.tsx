// The UI tree as Preact elements: one component per node, keyed by Node_Id so a patch moves,
// keeps or replaces exactly the nodes it names. A node whose object did not change is not drawn
// again (store.ts keeps unchanged subtrees' objects). Everything a hand does stays here: typing in
// a field (its draft and caret survive patches), IME composition, scrolling, split drags, focus
// moves in a focus group. Only an activation (press, submit, select, toggle, change on leaving a
// field, drop, context) goes to the core, through dispatch.
//
// Protected native nodes (approval, origin_label, attention, recovery) are drawn by the host's
// own code and classes, never from a node's style or the tree's theme.

import { GLYPHS } from "../app/icons.tsx";
import mark from "../../../assets/icon/Mark.svg";
import tile from "../../../assets/icon/deckhand.svg";
import piMark from "../../../assets/harness/pi.svg";
import clawd from "../../../assets/harness/clawd.svg";
import { Component, createContext, type ComponentChildren, type VNode } from "preact";
import { useContext, useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import { ACTION_KIND, FLAG, hasFlag, type EventKind, type NativeKind, type UiNode, type UiTree } from "./types.ts";
import { childDir, nodeStyle, placePopover, selEdge, themeVars } from "./tokens.ts";
import { DiffView, MarkdownView } from "./Surfaces.tsx";

export interface RenderEnv {
  tree: UiTree;
  dispatch(node: string, event: EventKind, args?: Record<string, unknown>): boolean;
  surface(node: UiNode): ComponentChildren;
  sessionTabs?: { id: string; links: ComponentChildren };
  natives?: Partial<Record<NativeKind, (node: UiNode, tree: UiTree) => ComponentChildren>>;
  recover?(): void;
}

// The env behind a stable box: a node drawn again reads the env of that moment, and an unchanged
// node is never drawn again only because the env object is new.
export const UiEnv = createContext<{ current: RenderEnv }>({ current: null as unknown as RenderEnv });
const useEnvBox = () => useContext(UiEnv);
// The host's replica can update without the slot node changing (e.g. an unread note).
export const InspectorSlot = createContext<(content: ComponentChildren, notices: ComponentChildren) => ComponentChildren>((content) => content);

// sem.role: the ARIA role a component asks for (0: the kind's own).
// Indexed by UI_ROLE_NAMES in src/lua_sandbox/ui_vm.odin.
export const ROLES = ["", "button", "link", "heading", "list", "listitem", "tab", "tablist", "tree", "treeitem", "dialog", "status", "region",
  "navigation", "main", "complementary", "toolbar", "menu", "menuitem", "textbox", "checkbox", "img", "separator", "alert", "log", "group"] as const;
const KIND_ROLE: Partial<Record<UiNode["kind"], string>> = {
  menu: "menu", menu_item: "menuitem", tree: "tree", tree_item: "treeitem", tabs: "tablist", tab: "tab", table: "table",
  dialog: "dialog", tooltip: "tooltip", toggle: "switch", separator: "separator", focus_group: "group", virtual_list: "list",
};
const LIVE = [undefined, "polite", "assertive"] as const;
// a focus group's arrows when its node says none: the kind's own
const KIND_NAV: Partial<Record<UiNode["kind"], number>> = { menu: 1, tree: 1, tabs: 2, focus_group: 1 };
const INTERACTIVE = new Set<UiNode["kind"]>(["button", "toggle", "field", "menu_item", "tree_item", "tab"]);

// Study 06 and Phone 03 share a 24-unit grid. Only paths from this table reach the SVG.
const ICONS: Record<string, string> = {
  ...GLYPHS,
  plus: "M5 12h14M12 5v14", search: "M16 10a6 6 0 1 1-12 0 6 6 0 1 1 12 0M15 15l6 6",
  sliders: "M3 7h6M13 7h8M3 17h10M17 17h4M9 4v6h4V4zM13 14v6h4v-6z",
  terminal: "M4 6l6 6-6 6M12 18h8",
  code: "M7 7l-5 5 5 5M17 7l5 5-5 5M14 4l-4 16", clock: "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M12 6v6l4 2",
  grid: "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z", folder: "M3 6h6l2 2h10v11H3zM3 10h18",
  pin: "M9 3h6v2l-1 1v5l4 3v1H6v-1l4-3V6L9 5zM12 15v6", bell: "M4 17h16l-2-4V9a6 6 0 0 0-12 0v4zM10 20h4",
  split: "M3 4h18v16H3zM12 4v16", sidebar_left: "M3 4h18v16H3zM9 4v16", sidebar_right: "M3 4h18v16H3zM15 4v16",
  users: "M8 13a4 4 0 1 0 0-8 4 4 0 1 0 0 8M1 20Q8 10 15 20M16 5q6 4 0 8M17 16q4 0 5 4",
  chevron_down: "M6 9l6 6 6-6", chevron_right: "M9 5l7 7-7 7", chevron_left: "M15 5l-7 7 7 7", chevron_up: "M6 15l6-6 6 6",
  arrow_left: "M10 5l-7 7 7 7M3 12h18", more: "M5 11v2M12 11v2M19 11v2", check: "M5 12l5 5L20 7", x: "M6 6l12 12M18 6L6 18",
  help: "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M9 9a3 3 0 1 1 5 2l-2 2v1M12 17h.1", external: "M14 3h7v7M21 3L10 14M10 5H4v15h15v-6",
  layers: "M2 7l10-5 10 5-10 5zM2 12l10 5 10-5M2 17l10 5 10-5", chat: "M4 4h16v12H9l-5 4z",
  question: "M5 3h14q3 0 3 3v10q0 3-3 3H9l-5 3v-3q-2 0-2-3V6q0-3 3-3zM9.5 9c0-3 5-3 5 0 0 2-2.5 2-2.5 4M12 15.5h.01",
  todo: "M3 6l2 2 4-4M12 6h9M3 13l2 2 4-4M12 13h9M4 20h4M12 20h9", usage: "M4 20v-6M10 20V9M16 20V4M22 20v-8",
  expand: "M4 10V4h6M14 4h6v6M20 14v6h-6M10 20H4v-6", shrink: "M4 10h6V4M14 4v6h6M20 14h-6v6M10 20v-6H4",
  pi: "M3 7h18M9 7l-2 11M15 7v8q0 4 5 2", claude: "M12 3v18M3 12h18M5 5l14 14M5 19L19 5M8 4l8 16M4 16l16-8",
  file: "M5 3h9l5 5v13H5zM14 3v6h5M8 13h8M8 17h6",
  branch: "M6 8v8M6 16c0-6 12-2 12-8M9 5a3 3 0 1 1-6 0 3 3 0 1 1 6 0M9 19a3 3 0 1 1-6 0 3 3 0 1 1 6 0M21 5a3 3 0 1 1-6 0 3 3 0 1 1 6 0",
  refresh: "M20 4v6h-6M20 10a8.5 8.5 0 1 0-.6 6", compose: "M10 4H4v16h16v-6M9 15l1-4 9-9 3 3-9 9zM17 4l3 3",
  new_file: "M5 3h9l5 5v13H5zM14 3v5h5M9 14h6M12 11v6", new_folder: "M3 5h6l2 2h10v13H3zM9 13h6M12 10v6",
  folder_open: "M3 19V5h6l2 2h8v3M3 19l3-9h16l-3 9z", file_package: "M12 2l9 5v10l-9 5-9-5V7zM3 7l9 5 9-5M12 12v10M7.5 4.5l9 5",
  sort: "M6 20V4l-4 4M6 4l4 4M18 4v16l-4-4M18 20l4-4", collapse_all: "M3 7h14v14H3zM7 3h14v14M7 14h6",
  reveal: "M19 14v5H3V6h6l2 2h2M13 3h8v8M21 3L11 13", split_down: "M3 4h18v16H3zM3 12h18",
  eye: "M2 12Q12-2 22 12Q12 26 2 12zM15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0",
  eye_off: "M3 3l18 18M6 6.8Q4 8 2 12q6 9 15 6M10 5q7-1 12 7l-3 4M9 9q-2 6 6 6",
  info: "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M12 11v5M12 7v.2",
  mark_idle: "M19 12a7 7 0 1 1-14 0 7 7 0 1 1 14 0", mark_exited: "M19 12a7 7 0 1 1-14 0 7 7 0 1 1 14 0M9 12h6",
  harness_agy: "M2 18Q7 4 12 4t10 14M8 18h8", harness_copilot: "M3 7q9-6 18 0v7l-5 5H8l-5-5zM3 8l3 5h4l2-5 2 5h4l3-5M1 10v4M23 10v4",
  mark_working: "M12 3a9 9 0 1 0 9 9M20 8l.1.1M17 4.5l.1.1",
  mark_waiting: "M6 3h12v4l-5 5 5 5v4H6v-4l5-5-5-5z", mark_auth: "M5 10h14v11H5zM8 10V7a4 4 0 0 1 8 0v3M12 14v3",
  mark_permission: "M12 3l8 3v6q0 5-8 9-8-4-8-9V6zM9 12l2 2 4-4",
  alert: "M12 3l10 17H2zM12 9v4m0 3v.1", dot: "M16 12a4 4 0 1 1-8 0 4 4 0 1 1 8 0",
};
const ALIASES: Record<string, string> = {
  settings: "sliders", sparkles: "atlas", shell: "terminal", term: "terminal", ide: "code", jobs: "clock", deck: "grid", tools: "grid",
  dry_dock: "anchor", crew: "users", sidebar: "sidebar_left", sidebar_left_on: "sidebar_left", sidebar_right_on: "sidebar_right",
  close: "x", chevron: "chevron_right", context: "layers", questions: "question", todos: "todo", split_right: "split",
  harness_pi: "pi", logo_pi: "pi", harness_claude: "claude", logo_claude: "claude", harness_codex: "terminal",
  file_doc: "file", file_code: "code", file_agent: "file", file_shell: "terminal", mark_done: "check", mark_error: "alert", mark_question: "question",
};
// Older bundled trees name these actions by key but don't send an icon.
const ACTION_ICONS: Record<string, string> = {
  "mode:sessions": "terminal", "mode:ide": "code", "mode:jobs": "clock", "mode:tools": "grid", "open:picker": "plus",
  "open:dock": "anchor", "open:palette": "search", "open:bell": "bell", "open:usage": "usage", "open:fleet": "users",
  folder: "folder", atlas: "atlas", settings: "sliders", pin: "pin", split_right: "split", context: "layers",
};
function stockIcon(key: string): string {
  if (Object.hasOwn(ACTION_ICONS, key)) return ACTION_ICONS[key];
  if (key.startsWith("session:")) return "chat";
  if (key.startsWith("tab:")) return "terminal";
  if (key.startsWith("project:")) return "folder";
  return "";
}
export function UiIcon({ name, dimmed = false }: { name: string; dimmed?: boolean }) {
  const key = name.toLowerCase().replace(/[- ]/g, "_");
  const symbol = ALIASES[key];
  if (!dimmed && (symbol === "pi" || symbol === "claude")) {
    return <img class={`uit-icon uit-mark-${symbol}`} data-icon={name} src={symbol === "pi" ? piMark : clawd} alt="" />;
  }
  if (key === "skipper" || key === "deckhand") {
    return <img class="uit-icon" data-icon={name} src={key === "skipper" ? mark : tile} alt="" />;
  }
  const path = ICONS[ALIASES[key] ?? key];
  return <svg class="uit-icon" data-icon={name} viewBox="0 0 24 24" aria-hidden="true"><path d={typeof path === "string" ? path : ICONS.dot} /></svg>;
}

// ---- focus groups: Arrow / Home / End / Escape over the items of one group ----

// Like native uit_activate, a multi-select tree row distinguishes opening
// from extending or toggling. Tabs and select-only rows keep their own action.
function pickSelect(n: UiNode, click?: MouseEvent): "select" | "press" | "toggle" {
  if (n.kind === "tree_item" && n.events[4]) {
    if (click?.metaKey || click?.ctrlKey) return "toggle";
    if (click?.shiftKey && n.events[3]) return "select";
    if (n.events[0]) return "press";
  }
  return n.events[0] && !n.events[3] ? "press" : "select";
}

function navItems(group: Element): HTMLElement[] {
  const out: HTMLElement[] = [];
  const walk = (el: Element) => {
    for (const c of Array.from(el.childNodes) as Element[]) {
      if (c.nodeType !== 1) continue;
      if (c.getAttribute("data-uit-group") !== null) continue; // a nested group moves its own
      if (c.getAttribute("data-uit-item") !== null && c.getAttribute("aria-disabled") !== "true") out.push(c as HTMLElement);
      walk(c);
    }
  };
  walk(group);
  return out;
}

const NEXT: Record<number, string[]> = { 1: ["ArrowDown"], 2: ["ArrowRight"], 3: ["ArrowDown", "ArrowRight"] };
const PREV: Record<number, string[]> = { 1: ["ArrowUp"], 2: ["ArrowLeft"], 3: ["ArrowUp", "ArrowLeft"] };

// Moves focus in group for key e (true: it was a group key and is handled).
export function groupKey(group: HTMLElement, nav: number, e: KeyboardEvent): boolean {
  if ((e as any).isComposing) return false;
  const items = navItems(group);
  if (!items.length) return false;
  const active = group.ownerDocument.activeElement as HTMLElement | null;
  const field = active?.tagName === "INPUT" || active?.tagName === "TEXTAREA";
  if ((e.key === "Home" || e.key === "End") && field) return false;
  const letter = nav === 1 && !field && !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey && (e.key === "j" || e.key === "k");
  if (letter && active?.closest?.('select,[contenteditable="true"],.uit-k-surface')) return false;
  const i = items.findIndex((el) => el === active || el.contains(active));
  let to = -1;
  if (letter && i < 0) return false;
  if ((letter && e.key === "j") || NEXT[nav]?.includes(e.key)) to = i < 0 ? 0 : (i + 1) % items.length;
  else if ((letter && e.key === "k") || PREV[nav]?.includes(e.key)) to = i < 0 ? items.length - 1 : (i - 1 + items.length) % items.length;
  else if (e.key === "Home") to = 0;
  else if (e.key === "End") to = items.length - 1;
  else if (e.key === "Escape" && i >= 0) {
    group.focus({ preventScroll: true });
    return true;
  } else return false;
  rove(items, to);
  items[to].focus({ preventScroll: true });
  items[to].scrollIntoView?.({ block: "nearest", inline: "nearest" });
  return true;
}

// One tab stop per group: the item that has (or last had) focus.
function rove(items: HTMLElement[], current: number) {
  items.forEach((el, k) => el.setAttribute("tabindex", k === current ? "0" : "-1"));
}

// Keep the actual trigger (including which copy of a session row) across the wire round trip.
const menuTrigger = new WeakMap<Element, HTMLElement>();
const openTriggers = new WeakSet<HTMLElement>();
const activeTip = new WeakMap<Element, { host: HTMLElement; hide: () => void }>();

function silenceTrigger(root: Element, trigger = menuTrigger.get(root)) {
  menuTrigger.delete(root);
  if (!trigger) return;
  openTriggers.add(trigger);
  // its row keeps a reveal = "hover" node shown while the menu is open (uitree.css)
  trigger.setAttribute("data-uit-open", "");
  const tip = activeTip.get(root);
  if (tip?.host === trigger) tip.hide();
  return () => {
    openTriggers.delete(trigger);
    trigger.removeAttribute("data-uit-open");
  };
}

function rememberTrigger(e: Event) {
  const trigger = e.currentTarget as HTMLElement;
  const root = trigger?.closest(".uit-root");
  if (root) menuTrigger.set(root, trigger);
}

function GroupBox(props: { popup?: string; nav: number; attrs: Record<string, any>; tag?: string; children: ComponentChildren }) {
  const ref = useRef<HTMLDivElement>(null);
  const env = useEnvBox();
  useLayoutEffect(() => {
    const items = navItems(ref.current!);
    const cur = items.findIndex((el) => el.getAttribute("tabindex") === "0");
    rove(items, cur < 0 ? 0 : cur);
  });
  useLayoutEffect(() => {
    const group = ref.current!;
    const key = group.getAttribute("data-uit-key");
    if (group.getAttribute("data-ui-trusted") && (key === "palette" || key === "quick_open" || key === "goto_symbol")) {
      navItems(group).find((el) => el.getAttribute("data-uit-key") === "query")?.focus({ preventScroll: true });
    }
  }, []);
  useLayoutEffect(() => {
    const id = props.popup;
    const el = ref.current!;
    const root = el.closest(".uit-root")!;
    if (!id) return props.attrs["data-uit-popup"] ? silenceTrigger(root) : undefined;
    let trigger = menuTrigger.get(root);
    // A restored tree may already contain a popup, with no local pointer
    // event. Resolve the target from the menu command's stable tab/session ID.
    const tree = env.current.tree;
    const popup = tree.nodes.get(id)!;
    const target = popup.key === "tab_menu" ? "tab" : popup.key === "row_menu" ? "session" : "";
    if (target && (!trigger || !root.contains(trigger))) {
      for (const key of popup.children) {
        const action = tree.actions[tree.nodes.get(key)!.events[0]];
        const value = action?.args && JSON.parse(action.args)?.[target];
        if (!Number.isSafeInteger(value)) continue;
        trigger = root.querySelector<HTMLElement>(`[data-ui-trusted="1"][data-uit-key="${target}:${value}"]`) ?? undefined;
        if (trigger) break;
      }
    }
    const place = () => {
      if (!trigger || !root.contains(trigger)) return;
      const a = trigger.getBoundingClientRect();
      const box = el.getBoundingClientRect();
      const p = placePopover([a.left, a.top, a.width, a.height], box.width, Math.max(box.height, el.scrollHeight), window.innerWidth, window.innerHeight, window.innerHeight);
      Object.assign(el.style, { position: "fixed", inset: `${p.y}px auto auto ${p.x}px`, maxHeight: `${p.h}px` });
    };
    const restore = silenceTrigger(root, trigger);
    place();
    (navItems(el)[0] ?? el).focus({ preventScroll: true });
    window.addEventListener?.("resize", place);
    return () => {
      window.removeEventListener?.("resize", place);
      restore?.();
      if (trigger && root.contains(trigger)) trigger.focus({ preventScroll: true });
    };
  }, [props.popup, props.attrs["data-uit-popup"]]);
  const Tag = (props.tag ?? "div") as any;
  return (
    <Tag
      {...props.attrs}
      ref={ref}
      data-uit-group=""
      tabIndex={-1}
      onKeyDown={(e: KeyboardEvent) => {
        if (groupKey(ref.current!, props.nav, e)) {
          e.preventDefault();
          e.stopPropagation();
        }
      }}
      onFocusIn={(e: FocusEvent) => {
        const items = navItems(ref.current!);
        const i = items.findIndex((el) => el === e.target || el.contains(e.target as Node));
        if (i >= 0) rove(items, i);
      }}
    >
      {props.children}
    </Tag>
  );
}

// DOM order is paint order within a layer. Only popups in the front modal
// participate, and a provider can never take precedence over a host popup.
function frontPopup(root: Element) {
  let modal: Element | undefined;
  let front: Element | undefined;
  for (const el of Array.from(root.querySelectorAll('[data-uit-popup="1"]'))) {
    if (el.getAttribute("aria-modal")) modal = front = el;
    else if ((!modal || modal.contains(el)) && (el.getAttribute("data-ui-trusted") || !front?.getAttribute("data-ui-trusted"))) front = el;
  }
  return front;
}

// A single capture handler owns the whole click, including the compatibility
// click after a touch. Don't dismiss on release from a selection inside.
function usePopupInput(env: { current: RenderEnv }) {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const root = ref.current!;
    const desk = root.closest(".uit-host") ?? root;
    let pressed: Element | null | undefined;
    const pointer = (e: MouseEvent) => {
      const context = e.type === "contextmenu";
      if (!context && e.button !== 0) return;
      const target = e.target as Element;
      if (e.type === "pointerdown") pressed = null;
      const pop = frontPopup(root);
      const node = pop && env.current.tree.nodes.get(pop.getAttribute("data-uit-id")!);
      const can = node && node.events[4] && !hasFlag(node, "no_dismiss") && !hasFlag(node, "disabled");
      const modal = pop?.getAttribute("aria-modal");
      const outside = pop && !pop.contains(target) && desk.contains(target) && !target.closest(".uit-native,[data-protected]") && (can || modal);
      // Only this modal's own scrim can dismiss it, never a lower provider's controls.
      const dismiss = outside && can && (!modal || target.closest(".uit-dialog-layer") === pop.parentNode);
      if (context) {
        // Replace a menu before the new context intent runs, including on a
        // keyboard context click. Never dismiss a dialog or swallow the intent.
        if (dismiss && node.kind === "menu" && root.contains(target) && target.closest('[data-uit-context="1"]')) {
          pressed = undefined;
          env.current.dispatch(node.id, "toggle", { open: false });
        }
        return;
      }
      if (e.type === "pointerdown" && outside) {
        pressed = pop;
        const active = root.ownerDocument.activeElement as HTMLElement | null;
        if (dismiss && active && pop.contains(active)) active.blur(); // flush the field's Change before Toggle
      }
      const start = pressed;
      if (e.type === "click") pressed = undefined;
      if (!outside && !start) return;
      e.preventDefault();
      e.stopPropagation();
      if (e.type === "click" && dismiss && (start === pop || start === undefined)) env.current.dispatch(node.id, "toggle", { open: false });
    };
    const escape = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      const pop = frontPopup(root);
      if (pop && pop.closest(".uit-k-menu") === pop && env.current.dispatch(pop.getAttribute("data-uit-id")!, "toggle", { open: false })) {
        e.stopPropagation();
        e.preventDefault();
      }
    };
    document.addEventListener("pointerdown", pointer, true);
    document.addEventListener("pointerup", pointer, true);
    document.addEventListener("click", pointer, true);
    document.addEventListener("contextmenu", pointer, true);
    document.addEventListener("keydown", escape, true);
    return () => {
      document.removeEventListener("pointerdown", pointer, true);
      document.removeEventListener("pointerup", pointer, true);
      document.removeEventListener("click", pointer, true);
      document.removeEventListener("contextmenu", pointer, true);
      document.removeEventListener("keydown", escape, true);
    };
  }, []);
  return ref;
}

// A dialog resets the surrounding focus group, just as in the native tree.
// While a bundled modal is open, even a previously focused row behind it
// must not receive Enter/Space. Leave the host's protected controls alone.
function DialogLayer(props: { settings: boolean; modal: boolean; trusted: boolean; children: ComponentChildren }) {
  const ref = useRef<HTMLDivElement>(null);
  const blocked = useRef<HTMLElement[]>([]);
  // Compact Settings swaps the contents of one modal. The opener is removed,
  // so keep its key rather than trying to focus a detached DOM element.
  const subpage = useRef("");
  useLayoutEffect(() => {
    if (!props.settings) return;
    const layer = ref.current!;
    const trigger = menuTrigger.get(layer.closest(".uit-root")!);
    const key = trigger?.getAttribute("data-uit-key");
    if (!subpage.current && key?.startsWith("sub:") && !layer.contains(trigger!)) {
      subpage.current = key;
      layer.querySelectorAll<HTMLElement>('[data-uit-key="back"]')[0]?.focus();
    } else if (subpage.current) {
      const row = Array.from(layer.querySelectorAll<HTMLElement>('[data-ui-trusted="1"]')).find((el) => el.getAttribute("data-uit-key") === subpage.current);
      if (row) { subpage.current = ""; row.focus(); }
    }
  });
  // Every element beside the dialog's branch, up to its focus group, including ones the group
  // renders while the dialog is open (a row that appears behind it): run after each render.
  const block = () => {
    const layer = ref.current!;
    const group = layer.closest(".uit-k-focus_group") ?? layer.closest(".uit-root");
    if (!props.modal || !group || !layer.contains(frontPopup(group) ?? null)) return;
    for (let branch: Element = layer; branch !== group; branch = branch.parentNode as Element) {
      for (const el of Array.from(branch.parentNode!.childNodes) as HTMLElement[]) {
        if (el.nodeType !== 1 || el === branch || el.inert || el.getAttribute("data-protected") !== null || el.querySelector(".uit-native")) continue;
        el.inert = true;
        blocked.current.push(el);
      }
    }
  };
  useLayoutEffect(block);
  useLayoutEffect(() => {
    const layer = ref.current!;
    const group = layer.closest(".uit-k-focus_group") ?? layer.closest(".uit-root");
    if (!props.modal) return silenceTrigger(layer.closest(".uit-root")!);
    if (!group) return;
    const previous = layer.ownerDocument.activeElement as HTMLElement | null;
    block();
    const dialog = layer.querySelector<HTMLElement>(".uit-k-dialog")!;
    // A dialog's initial field can live inside a group that owns its own arrow navigation.
    const field = Array.from(dialog.querySelectorAll<HTMLElement>('[data-uit-first="1"]')).find((el) => el.closest(".uit-k-dialog") === dialog);
    const first = field ?? navItems(dialog)[0] ?? dialog;
    // A restored dialog can open before any input. Chrome treats scripted focus
    // as keyboard focus then. Keep focus, defer its ring until keyboard use.
    const clear = () => first.removeAttribute("data-uit-initial");
    if (!previous || previous === layer.ownerDocument.body) {
      first.setAttribute("data-uit-initial", "");
      first.addEventListener("blur", clear, { once: true });
      first.addEventListener("keydown", clear, { once: true });
    }
    first.focus({ preventScroll: true });
    return () => {
      for (const el of blocked.current) el.inert = false;
      blocked.current = [];
      if (previous && group.contains(previous)) previous.focus({ preventScroll: true });
    };
  }, [props.modal]);
  return (
    <div ref={ref} data-uit-group="" class={"uit-dialog-layer" + (props.modal ? " uit-modal" : props.trusted ? "" : " uit-dialog-mod")}
      onFocusIn={(e: FocusEvent) => e.stopPropagation()} onKeyDown={(e: KeyboardEvent) => e.stopPropagation()}>
      {props.modal ? <div class="uit-scrim" aria-hidden="true" /> : null}
      {props.children}
    </div>
  );
}

// ---- fields: the draft and caret are the page's ----

interface Draft {
  value: string;
  start: number;
  end: number;
}
// by node id, so a field drawn again (a patch replacing an ancestor) gets back what was typed
export const fieldDrafts = new Map<string, Draft>();

function FieldView(props: { node: UiNode; attrs: Record<string, any> }) {
  const { node } = props;
  const ref = useRef<HTMLInputElement & HTMLTextAreaElement>(null);
  const composing = useRef(false);
  const env = useEnvBox();
  // mount: a kept draft (and where the caret was), else the node's text
  useLayoutEffect(() => {
    const el = ref.current!;
    const d = fieldDrafts.get(node.id);
    el.value = d ? d.value : node.text;
    if (d) el.setSelectionRange(d.start, d.end);
    const start = () => (composing.current = true);
    const end = () => {
      composing.current = false;
      keep(el);
    };
    el.addEventListener("compositionstart", start);
    el.addEventListener("compositionend", end);
    return () => {
      el.removeEventListener("compositionstart", start);
      el.removeEventListener("compositionend", end);
    };
  }, []);
  // a new text from the core: shown unless the user is typing here (focus, composition or a draft)
  useLayoutEffect(() => {
    const el = ref.current!;
    const d = fieldDrafts.get(node.id);
    if (d && d.value === node.text) fieldDrafts.delete(node.id); // the core caught up
    else if (d || composing.current || el.ownerDocument.activeElement === el) return;
    if (el.value !== node.text && !fieldDrafts.has(node.id)) el.value = node.text;
  }, [node.text]);
  const keep = (el: HTMLInputElement | HTMLTextAreaElement) => {
    fieldDrafts.set(node.id, { value: el.value, start: el.selectionStart ?? el.value.length, end: el.selectionEnd ?? el.value.length });
  };
  // A cancellable single-line filter updates the list before focus leaves it.
  const live = node.icon === "search" && !!node.events[1] && !!node.events[4] && !hasFlag(node, "wrap");
  const multi = hasFlag(node, "wrap");
  const Tag = (multi ? "textarea" : "input") as any;
  return (
    <Tag
      {...props.attrs}
      ref={ref}
      data-uit-item=""
      data-icon={node.icon || undefined}
      placeholder={node.sem.desc || undefined}
      disabled={hasFlag(node, "disabled")}
      aria-describedby={undefined}
      onInput={(e: Event) => {
        const el = e.currentTarget as HTMLInputElement;
        keep(el);
        if (live && !composing.current) env.current.dispatch(node.id, "change", { value: el.value });
      }}
      onKeyUp={(e: Event) => fieldDrafts.has(node.id) && keep(e.currentTarget as HTMLInputElement)}
      onKeyDown={(e: KeyboardEvent) => {
        if (live && e.key === "Escape" && !composing.current && !e.isComposing) {
          e.preventDefault();
          e.stopPropagation();
          fieldDrafts.delete(node.id);
          (e.currentTarget as HTMLInputElement).value = "";
          env.current.dispatch(node.id, "toggle", { on: false });
          return;
        }
        if (e.key !== "Enter" || composing.current || (e as any).isComposing || (multi && !(e.metaKey || e.ctrlKey))) return;
        e.preventDefault();
        env.current.dispatch(node.id, "submit", { value: (e.currentTarget as HTMLInputElement).value });
      }}
      onBlur={(e: Event) => {
        const el = e.currentTarget as HTMLInputElement;
        if (fieldDrafts.has(node.id) && el.value !== node.text) env.current.dispatch(node.id, "change", { value: el.value });
      }}
    />
  );
}

// ---- split panes: the ratio is the page's (kept per split key) ----
// Until the user drags one, a split shows the core's ratio: its first child's grow weight over all
// its children's (the bundled root writes a layout's per_mille as the two sides' grow weights).

const splitKey = (n: UiNode) => `deckhand.uitree.split.${n.layout.split || n.key || n.id}`;

// A child's grow weight along the split's axis (else the other axis'); 0: not a grow size.
const growOf = (c: UiNode | undefined, row: boolean): number => {
  if (!c) return 0;
  const [main, cross] = row ? [c.layout.w, c.layout.h] : [c.layout.h, c.layout.w];
  const s = main.kind === "grow" ? main : cross.kind === "grow" ? cross : null;
  return s ? s.v || 1 : 0;
};

// The first pane's share from the children's grow weights, 0.5 when they say none.
export function growRatio(n: UiNode, tree: UiTree): number {
  const row = n.layout.dir === "row";
  const w = n.children.map((id) => growOf(tree.nodes.get(id), row));
  const total = w.reduce((a, b) => a + b, 0);
  const r = total > 0 && w[0] > 0 ? w[0] / total : 0.5;
  return Number.isFinite(r) ? Math.min(0.95, Math.max(0.05, r)) : 0.5;
}

// The user's own ratio for this split (a drag, kept in localStorage), null: none.
function ownRatio(n: UiNode): number | null {
  const v = Number(globalThis.localStorage?.getItem(splitKey(n)));
  return v > 0.05 && v < 0.95 ? v : null;
}

function SplitView(props: { node: UiNode; tree: UiTree; attrs: Record<string, any>; kids: VNode[] }) {
  const { node } = props;
  // the user's ratio is per split key: the same node may draw another split (another session's
  // "panes"), whose own ratio (or the core's) it shows, never the one dragged here before
  const key = splitKey(node);
  const [mine, setMine] = useState(() => ({ key, v: ownRatio(node) }));
  const own = mine.key === key ? mine.v : ownRatio(node);
  const ratio = own ?? growRatio(node, props.tree); // the core's, followed until the user drags
  const box = useRef<HTMLDivElement>(null);
  const drag = useRef<number | null>(null);
  const row = node.layout.dir === "row";
  const rail = row && node.key === "rail:left" && props.tree.providers[node.provider]?.trust === "bundled";
  const [preferred, setPreferred] = useState(() => rail ? Number(globalThis.localStorage?.getItem(`${key}:width`)) : 0);
  const set = (r: number) => {
    const v = Math.min(0.9, Math.max(0.1, r));
    const width = rail && box.current ? Math.round(v * box.current.clientWidth) : 0;
    if (width) setPreferred(width);
    setMine({ key, v });
    try {
      globalThis.localStorage?.setItem(key, String(v));
      if (width) globalThis.localStorage?.setItem(`${key}:width`, String(width));
    } catch {
      /* private mode */
    }
  };
  const [first, ...rest] = props.kids;
  const axis = row ? "w" : "h";
  const min = node.children.map((id) => props.tree.nodes.get(id)?.layout[axis].min || 0);
  // Constrain the displayed panes, not the saved ratio. Restoring a wider
  // window restores the user's split without clipping the trailing pane.
  const cap = preferred || (own ? 480 : props.tree.nodes.get(node.children[0])?.layout.w.v || 300);
  const share = rail ? `min(${Math.min(480, cap)}px, ${ratio * 100}%)` : `${ratio * 100}%`;
  const floor = rail ? `max(${min[0]}px, 12.5rem)` : `${min[0]}px`;
  const basis = rest.length && (min[0] || min[1]) ? `clamp(${floor}, ${share}, 100% - ${min[1] + 1}px)` : share;
  return (
    <div {...props.attrs} ref={box} class={props.attrs.class + (row ? " uit-split-row" : " uit-split-col")}>
      <div class="uit-pane" style={{ flexBasis: basis }}>{first}</div>
      {rest.length ? (
        <>
          <div
            class="uit-split-handle"
            role="separator"
            tabIndex={0}
            aria-orientation={row ? "vertical" : "horizontal"}
            aria-valuemin={10}
            aria-valuemax={90}
            aria-valuenow={Math.round(ratio * 100)}
            aria-label={node.sem.label || "Resize panes"}
            onPointerDown={(e: PointerEvent) => {
              if (e.button !== 0) return;
              drag.current = e.pointerId;
              (e.currentTarget as HTMLElement).setPointerCapture?.(e.pointerId);
            }}
            onPointerMove={(e: PointerEvent) => {
              if (drag.current !== e.pointerId || !box.current) return;
              const r = box.current.getBoundingClientRect();
              set(row ? (e.clientX - r.left) / Math.max(1, r.width) : (e.clientY - r.top) / Math.max(1, r.height));
            }}
            onPointerUp={() => (drag.current = null)}
            onPointerCancel={() => (drag.current = null)}
            onKeyDown={(e: KeyboardEvent) => {
              const step = { ArrowLeft: -0.05, ArrowUp: -0.05, ArrowRight: 0.05, ArrowDown: 0.05 }[e.key as string];
              if (step !== undefined) set(ratio + step);
              else if (e.key === "Home") set(0.1);
              else if (e.key === "End") set(0.9);
              else return;
              e.preventDefault();
            }}
          />
          <div class="uit-pane uit-pane-rest">{rest}</div>
        </>
      ) : null}
    </div>
  );
}

// ---- a virtual list: only the rows in view (fixed row height) ----

export const VLIST_OVERSCAN = 6;
function VirtualList(props: { node: UiNode; attrs: Record<string, any>; env: RenderEnv }) {
  const { node, env } = props;
  const ref = useRef<HTMLDivElement>(null);
  const [top, setTop] = useState(0);
  const first = node.children.length ? env.tree.nodes.get(node.children[0]) : undefined;
  const rowH = first && first.layout.h.kind === "fixed" && first.layout.h.v > 0 ? first.layout.h.v : 28;
  const viewH = ref.current?.clientHeight || 600;
  const from = Math.max(0, Math.floor(top / rowH) - VLIST_OVERSCAN);
  const to = Math.min(node.children.length, Math.ceil((top + viewH) / rowH) + VLIST_OVERSCAN);
  return (
    <div {...props.attrs} ref={ref} onScroll={(e: Event) => setTop((e.currentTarget as HTMLElement).scrollTop)}>
      <div class="uit-vlist-pad" style={{ height: `${from * rowH}px` }} />
      {node.children.slice(from, to).map((id) => (
        <NodeView key={id} node={env.tree.nodes.get(id)!} parentDir="column" role="listitem" />
      ))}
      <div class="uit-vlist-pad" style={{ height: `${(node.children.length - to) * rowH}px` }} />
    </div>
  );
}

// Measure whole candidates: shaping and kerning change at the ellipsis.
const graphemes = new Intl.Segmenter(undefined, { granularity: "grapheme" });
export function elideText(text: string, width: number, middle: boolean, measure: (s: string) => number): string {
  if (measure(text) <= width) return text;
  if (measure("…") > width) return "";
  const cuts = Array.from(graphemes.segment(text), ({ index }) => index);
  const count = cuts.length;
  cuts.push(text.length);
  let lo = 0, hi = count, shown = "";
  while (lo < hi) {
    const n = Math.floor((lo + hi) / 2);
    const tail = middle ? Math.ceil(n / 2) : 0;
    const trial = text.slice(0, cuts[n - tail]) + "…" + text.slice(cuts[count - tail]);
    if (measure(trial) <= width) { shown = trial; lo = n + 1; }
    else hi = n;
  }
  return shown;
}

function ElidedText({ node, attrs, children }: { node: UiNode; attrs: Record<string, any>; children: ComponentChildren }) {
  const ref = useRef<HTMLSpanElement>(null);
  const [shown, setShown] = useState(node.text);
  const middle = node.kind !== "text" || hasFlag(node, "elide_middle");
  const fit = node.kind === "text" && node.layout.w.kind === "fit";
  useLayoutEffect(() => {
    const el = ref.current!;
    let previous = "";
    const measure = () => {
      const style = getComputedStyle(el);
      const pad = parseFloat(style.paddingLeft) + parseFloat(style.paddingRight);
      // Measure as the page draws, in a probe inside the text that inherits its font: a canvas
      // ignores tabular numerals (the root's), so "Used 11m ago" measured 4 px narrower than drawn
      // and was clipped with no tooltip. Absolutely placed, it never resizes the text, and it is
      // gone before the next frame.
      const probe = document.createElement("span");
      Object.assign(probe.style, { position: "absolute", visibility: "hidden", whiteSpace: "pre", width: "max-content", padding: "0", border: "0", margin: "0" });
      el.appendChild(probe);
      const textWidth = (s: string) => {
        probe.textContent = s;
        return probe.getBoundingClientRect().width;
      };
      try {
        // A text sized by its content keeps its unabridged width as its preferred size (at most its
        // container's), like a tab title below: its box follows its room, never its own cut, so it
        // settles when squeezed and grows back (the observer fires) when the room widens. It still
        // gives way first, as when its basis was its cut, so a status word beside it keeps its
        // width. A stretched column item already follows its container.
        if (fit) {
          const parent = el.parentElement && getComputedStyle(el.parentElement);
          if (!parent || parent.flexDirection.startsWith("row") || !/^(normal|stretch)$/.test(parent.alignItems)) {
            el.style.width = `${Math.ceil(textWidth(node.text) + pad)}px`;
            el.style.maxWidth = node.layout.w.max ? `min(100%, ${node.layout.w.max}px)` : "100%"; // keep max_w
            el.style.flexShrink = "1000";
          }
        }
        // Not laid out (a closed phone drawer is display:none): show the full text and measure again
        // once shown. Laid out at 0 px is a real width and cuts to nothing.
        if (el.getClientRects().length === 0) {
          previous = "";
          return setShown(node.text);
        }
        const width = el.getBoundingClientRect().width - pad;
        // Chrome returns an empty font shorthand with tabular numerals.
        const key = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}:${width}`;
        if (previous === key) return;
        previous = key;
        // Intrinsic tab titles must retain their unabridged preferred width. Otherwise
        // each ResizeObserver pass measures the previous, shorter abbreviation.
        if (node.kind === "tab") el.style.width = `${Math.ceil(textWidth(node.text))}px`;
        setShown(elideText(node.text, width, middle, textWidth));
      } finally {
        probe.remove();
      }
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [node.text, middle, fit, node.style.weight]);
  const cut = shown !== node.text;
  // A cut text is hit natively (for its tooltip) when no control around it is.
  return <span {...attrs} data-uit-hit={cut && !hasFlag(node, "disabled") ? "" : attrs["data-uit-hit"]} ref={ref} aria-label={node.sem.label || node.text}>
    {shown}{children}
    {cut && <TooltipView node={node} attrs={{ class: "uit-k-tooltip", role: "tooltip" }} elided />}
  </span>;
}

// ---- a tooltip: shown by its parent's hover or focus, placed as the native window places it ----

function TooltipView(props: { node: UiNode; attrs: Record<string, any>; elided?: boolean }) {
  const ref = useRef<HTMLSpanElement>(null);
  const [at, setAt] = useState<{ x: number; y: number; w: number } | null>(null);
  useEffect(() => {
    const el = ref.current!;
    const parent = el.parentNode as HTMLElement | null;
    const host = (props.elided && parent?.closest<HTMLElement>("button, [data-uit-item]")) || parent;
    if (!host?.addEventListener) return;
    const focusable = props.elided && host === parent && !host.hasAttribute("tabindex") && !host.hasAttribute("aria-disabled");
    if (focusable) host.tabIndex = 0;
    const root = host.closest(".uit-root")!;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const release = () => {
      clearTimeout(timer);
      if (activeTip.get(root)?.hide === hide) activeTip.delete(root);
    };
    const hide = () => { release(); setAt(null); };
    const show = () => {
      if (openTriggers.has(host)) return;
      activeTip.get(root)?.hide();
      activeTip.set(root, { host, hide });
      const r = host.getBoundingClientRect();
      const win = globalThis.window as Window | undefined;
      const p = placePopover([r.left, r.top, r.width, r.height], 280, 40, win?.innerWidth || 1280, win?.innerHeight || 800);
      setAt({ x: p.x, y: p.y, w: p.w });
    };
    const hover = () => { clearTimeout(timer); timer = setTimeout(show, 500); }; // Native TIP_DELAY; keyboard focus is immediate.
    host.addEventListener("pointerenter", hover);
    const focus = () => {
      if (host.getAttribute("data-uit-initial") == null && (typeof host.matches !== "function" || host.matches(":focus-visible"))) show();
    };
    host.addEventListener("focusin", focus);
    for (const t of ["pointerleave", "focusout"]) host.addEventListener(t, hide);
    return () => {
      if (focusable) host.removeAttribute("tabindex");
      release();
      host.removeEventListener("pointerenter", hover);
      host.removeEventListener("focusin", focus);
      for (const t of ["pointerleave", "focusout"]) host.removeEventListener(t, hide);
    };
  }, []);
  return (
    <span {...props.attrs} ref={ref} id={tipId(props.node.id)} hidden={!at} style={at ? { left: `${at.x}px`, top: `${at.y}px`, maxWidth: `${at.w}px` } : undefined}>
      {props.node.text}
    </span>
  );
}

// ---- protected natives ----

// The words a protected native shows are the host's, never the node's text or label: a tree may
// say where one goes, not what it says (only a recovery notice carries the host's own detail).
const NATIVE_TEXT: Partial<Record<NativeKind, string>> = {
  approval: "Approval needed",
  attention: "Needs you",
  recovery: "This part of the interface could not be shown",
};

function NativeView(props: { node: UiNode; env: RenderEnv }) {
  const { node, env } = props;
  const own = env.natives?.[node.native]?.(node, env.tree);
  const prov = env.tree.providers[node.provider];
  const origin = `From ${prov?.id ?? "Deckhand"}`;
  let body: ComponentChildren = own;
  if (own === undefined) {
    switch (node.native) {
      case "approval":
        body = (
          <>
            <strong class="uit-native-title">{NATIVE_TEXT.approval}</strong>
            <span class="uit-native-text">Review it in Deckhand’s confirmation bar. Nothing here approves it for you.</span>
          </>
        );
        break;
      case "origin_label":
        body = <span class="uit-native-text">{origin}</span>;
        break;
      case "attention":
        body = <span class="uit-native-text">{NATIVE_TEXT.attention}</span>;
        break;
      case "recovery":
        body = (
          <>
            <strong class="uit-native-title">{node.text || NATIVE_TEXT.recovery}</strong>
            {env.recover ? (
              <button type="button" class="uit-native-btn" onClick={() => env.recover?.()}>
                Reload interface
              </button>
            ) : null}
          </>
        );
        break;
    }
  }
  const label = node.native === "origin_label" ? origin : node.native === "recovery" ? node.sem.label || undefined : NATIVE_TEXT[node.native];
  return (
    <div
      class={`uit-native uit-native-${node.native}`}
      data-uit-id={node.id}
      data-protected=""
      role={node.native === "approval" || node.native === "recovery" ? "alert" : "status"}
      aria-label={label}
    >
      {body}
    </div>
  );
}

// ---- nodes ----

// A native its own bundled host hid (nothing pending): drawn nowhere.
const hostHidden = (t: UiTree, n: UiNode) => hasFlag(n, "hidden") && t.providers[n.provider]?.trust === "bundled";

// The kinds that never draw their children: a guarded one shows the natives under it alone.
const LEAF_KINDS = new Set(["badge", "tooltip", "icon", "spacer", "separator", "markdown", "diff"]);

// The nodes from a provider that is not bundled with a protected native under them: such a node
// may not hide, clip or size away the native (its hidden flag, or a kind that draws no children,
// shows the natives alone; its clip and its fixed sizes are dropped). Once per tree.
const guardCache = new WeakMap<UiTree, Set<string>>();
export function guardedNodes(t: UiTree): Set<string> {
  let out = guardCache.get(t);
  if (out) return out;
  out = new Set();
  for (const n of t.nodes.values()) {
    if (n.kind !== "native" || hostHidden(t, n)) continue;
    for (let p = t.nodes.get(n.parent), d = 0; p && d < 64; p = t.nodes.get(p.parent), d++) if (t.providers[p.provider]?.trust !== "bundled") out.add(p.id);
  }
  guardCache.set(t, out);
  return out;
}

function nativesUnder(t: UiTree, n: UiNode, out: UiNode[] = [], depth = 0): UiNode[] {
  for (const id of n.children) {
    const c = t.nodes.get(id);
    if (!c || depth > 64) continue;
    if (c.kind === "native") {
      if (!hostHidden(t, c)) out.push(c);
    } else nativesUnder(t, c, out, depth + 1);
  }
  return out;
}

const descId = (id: string) => `uit-d-${id}`;
const tipId = (id: string) => `uit-tip-${id}`;

function treeLevel(tree: UiTree, n: UiNode): number {
  let level = 1;
  for (let p = tree.nodes.get(n.parent); p && level < 64; p = tree.nodes.get(p.parent)) if (p.kind === "tree_item") level++;
  return level;
}

interface NodeProps {
  node: UiNode;
  parentDir: "row" | "column" | null;
  role?: string; // the role the parent gives it (a table's rows and cells, a list's items)
  childRole?: string;
}

export class NodeView extends Component<NodeProps> {
  static contextType = UiEnv;
  shouldComponentUpdate(next: NodeProps) {
    const p = this.props;
    return next.node !== p.node || next.parentDir !== p.parentDir || next.role !== p.role || next.childRole !== p.childRole;
  }
  render() {
    return renderNode((this.context as { current: RenderEnv }).current, this.props);
  }
}

function renderNode(env: RenderEnv, props: NodeProps): ComponentChildren {
  const { node: n } = props;
  if (n.kind === "native") return hostHidden(env.tree, n) ? null : <NativeView node={n} env={env} />;
  const trusted = env.tree.providers[n.provider]?.trust === "bundled";
  const guard = !trusted && guardedNodes(env.tree).has(n.id);
  if (hasFlag(n, "hidden") || (guard && LEAF_KINDS.has(n.kind))) {
    if (!guard) return null;
    return (
      <div class="uit-guard" data-uit-guard="" data-uit-id={n.id}>
        {nativesUnder(env.tree, n).map((x) => <NativeView key={x.id} node={x} env={env} />)}
      </div>
    );
  }
  const dispatch = (event: EventKind, args?: Record<string, unknown>) => (e?: Event) => {
    if (hasFlag(n, "disabled")) return;
    if (e?.type === "click" && n.events[7] && (e as MouseEvent).detail === 2) return; // dblclick follows
    if (e && (event === "press" || event === "double_click")) rememberTrigger(e);
    if (env.dispatch(n.id, event, args) && e && event !== "change") e.preventDefault?.();
  };
  const dir = childDir(n);
  const kids = (role?: string, childRole?: string): VNode[] =>
    n.children.map((id) => <NodeView key={id} node={env.tree.nodes.get(id)!} parentDir={dir} role={role ?? props.childRole} childRole={childRole} />);
  const tips = n.children.filter((id) => env.tree.nodes.get(id)?.kind === "tooltip").map(tipId);
  const described = [n.sem.desc && n.kind !== "field" ? descId(n.id) : "", ...tips].filter(Boolean).join(" ");
  const selected = hasFlag(n, "selected");
  const disabled = hasFlag(n, "disabled");
  const edge = selEdge(n, env.tree.nodes.get(n.parent), env.tree.theme);
  const cls = [
    "uit-n",
    `uit-k-${n.kind}`,
    n.style.tone ? `uit-tone-${n.style.tone}` : "",
    n.style.weight ? `uit-w-${n.style.weight}` : "",
    n.style.motion ? `uit-m-${Math.min(n.style.motion, 3)}` : "",
    n.style.size ? `uit-sz uit-sz-${n.style.size}` : "",
    hasFlag(n, "clip") && !guard ? "uit-clip" : "",
    hasFlag(n, "wrap") ? "uit-wrap" : "",
    n.kind === "text" && hasFlag(n, "code") ? "uit-mono" : "",
    n.kind === "text" && hasFlag(n, "tabular") ? "uit-tabular" : "",
    n.layout.justify === 2 ? "uit-center" : "",
    selected ? "uit-sel" : "",
    edge >= 0 ? "uit-edge" : "",
    disabled ? "uit-dis" : "",
    n.layout.h.kind === "fixed" ? "uit-fixed-h" : "",
    n.kind === "slot" && n.layout.h.kind === "grow" ? "uit-grow-h" : "",
    trusted && !disabled && n.kind === "button" && n.focus.shortcut && n.events[0] ? `uit-shortcut-${n.focus.shortcut} uit-component-${n.component}` : "",
    trusted ? "" : "uit-from-mod",
    guard ? "uit-guard" : "",
    // reveal = "hover": shown by its parent's hover, focus within or selection (uitree.css); never
    // on a node guarding a protected native
    n.style.reveal && !guard ? "uit-reveal" : "",
  ].filter(Boolean).join(" ");
  const style = nodeStyle(n, props.parentDir);
  if (edge > 0) style["--uit-edge"] = `var(--uin-${edge})`;
  // Keep every row in the DOM and keyboard order. Fixed-height stock rows can
  // skip offscreen layout and paint without changing scroll geometry. Never
  // contain a floating tooltip: it must be able to leave the button's bounds.
  if (trusted && !tips.length && n.layout.h.kind === "fixed" && n.layout.w.kind !== "fit" &&
      ((n.kind === "menu_item" && env.tree.nodes.get(n.parent)?.key === "results") ||
       (n.kind === "button" && /^(session|resume|open):/.test(n.key)))) style.contentVisibility = "auto";
  if (guard) for (const k of ["width", "height", "maxWidth", "maxHeight"]) delete style[k];
  const role = props.role ?? (n.sem.role ? ROLES[n.sem.role] : KIND_ROLE[n.kind]) ?? undefined;
  const attrs: Record<string, any> = {
    class: cls,
    style,
    role: role || undefined,
    "aria-level": role === "heading" ? 2 : undefined,
    "data-uit-id": n.id,
    "data-uit-popup": n.kind === "dialog" || (n.kind === "menu" && n.events[4]) ? "1" : undefined,
    "data-uit-drop": n.events[5] ? "1" : undefined,
    "data-uit-file-keys": trusted && n.kind === "tree" && hasFlag(n, "file_keys") ? "1" : undefined,
    "data-ui-trusted": trusted ? "1" : undefined,
    "data-uit-key": n.key || undefined,
    "data-uit-guard": guard ? "" : undefined,
    "aria-label": n.sem.label || undefined,
    "aria-describedby": described || undefined,
    "aria-live": LIVE[n.sem.live] ?? undefined,
    "aria-disabled": disabled ? "true" : undefined,
  };
  if (trusted && !disabled && env.tree.profile === "desktop" && n.kind === "field" && n.focus.order === 1) attrs["data-uit-first"] = "1";
  if (!disabled && n.focus.order >= 0 && (n.focus.on || INTERACTIVE.has(n.kind))) attrs["data-uit-item"] = "";
  // What the native window hit-tests (ui_tree.odin: an interactive kind, an event or focus; a
  // scroll): it takes the pointer even in a stack's upper layer (uitree.css).
  if (n.kind === "scroll" || (!disabled && (INTERACTIVE.has(n.kind) || n.events.some(Boolean) || n.focus.on))) attrs["data-uit-hit"] = "";
  if (n.focus.on && !disabled && !INTERACTIVE.has(n.kind)) attrs.tabIndex = 0;
  if (trusted && !disabled && n.kind === "button" && n.events[0] && n.events[3]) {
    attrs.onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== " " || e.isComposing || e.currentTarget !== (e.currentTarget as HTMLElement).ownerDocument.activeElement) return;
      e.preventDefault();
      e.stopPropagation();
      dispatch("select")();
    };
  }
  if (n.events[6] && !disabled) {
    attrs["data-uit-context"] = "1";
    attrs.onContextMenu = (e: MouseEvent) => {
      rememberTrigger(e);
      if (env.dispatch(n.id, "context", { x: e.clientX, y: e.clientY })) {
        e.preventDefault();
        e.stopPropagation();
      }
    };
  }
  if (n.events[7]) {
    attrs.onDblClick = (e: MouseEvent) => {
      e.stopPropagation();
      dispatch("double_click")(e);
    };
  }
  const draggable = trusted && !disabled && !!n.events[8];
  const rich = n.kind === "button" || n.kind === "menu_item" || n.kind === "tree_item";
  const desc = n.sem.desc && n.kind !== "field" ? <span id={descId(n.id)} class={rich ? "uit-desc uit-cut" : "uit-sr"}>{n.sem.desc}</span> : null;
  // Rich Lua rows can supply their own icon or project monogram.
  const icon = n.icon || (trusted && !n.children.some((id) => {
    const child = env.tree.nodes.get(id);
    return child?.kind === "icon" || child?.key === "tile";
  }) ? stockIcon(n.key) : "");
  const label = n.kind === "button" ? n.text : n.text || n.sem.label;
  const middleLabel = trusted && hasFlag(n, "clip") && (n.key.startsWith("file:") || n.key.startsWith("tab:"));
  const caption = () => middleLabel ? <ElidedText node={n} attrs={{ class: "uit-label" }}>{null}</ElidedText> : <span class="uit-label">{label}</span>;
  const folder = trusted && n.kind === "tree_item" && n.key.startsWith("dir:");
  const nav = n.focus.nav || KIND_NAV[n.kind] || 0;

  switch (n.kind) {
    case "row":
    case "column":
    case "stack":
    case "grid":
    case "slot":
    case "none": {
      const inspector = trusted && n.kind === "slot" && n.text === "workspace.inspector" && env.tree.profile === "compact";
      if (n.kind === "slot" && !n.children.length && !inspector) return null;
      const content = (
        <div {...attrs} data-slot={n.kind === "slot" ? n.key : undefined}>
          {desc}
          {kids()}
        </div>
      );
      if (!inspector) return content;
      // Fold the slot without folding away its protected notices or exposing its other controls.
      const notices = nativesUnder(env.tree, n).filter((x) => x.native !== "origin_label");
      return <InspectorSlot.Consumer>{(wrap) => wrap(content, notices.length ? notices.map((x) => <NativeView key={x.id} node={x} env={env} />) : null)}</InspectorSlot.Consumer>;
    }
    case "focus_group":
    case "menu":
    case "tree":
    case "tabs":
      return (
        <GroupBox nav={nav} attrs={attrs} popup={trusted && n.kind === "menu" && n.events[4] && env.tree.profile === "desktop" ? n.id : undefined}>
          {desc}
          {kids()}
          {trusted && n.kind === "tabs" && env.sessionTabs?.id === n.id && env.sessionTabs.links}
        </GroupBox>
      );
    case "split":
      return <SplitView node={n} tree={env.tree} attrs={attrs} kids={kids()} />;
    case "scroll":
      return (
        <div {...attrs} tabIndex={attrs.tabIndex ?? 0}>
          {desc}
          {kids()}
        </div>
      );
    case "virtual_list":
      return <VirtualList node={n} attrs={attrs} env={env} />;
    case "spacer":
      return <div {...attrs} aria-hidden="true" />;
    case "separator":
      return <div {...attrs} aria-orientation={props.parentDir === "row" ? "vertical" : "horizontal"} />;
    case "text":
      if (!guard && (hasFlag(n, "elide_middle") || hasFlag(n, "elide_end"))) {
        return <ElidedText node={n} attrs={attrs}>{desc}{kids()}</ElidedText>;
      }
      return (
        <span {...attrs}>
          {n.text}
          {desc}
          {kids()}
        </span>
      );
    case "icon":
      return <span {...attrs} data-icon={n.icon || n.text} aria-hidden={n.sem.label ? undefined : "true"} role={n.sem.label ? "img" : attrs.role}><UiIcon name={n.icon || n.text} dimmed={disabled} />{desc}</span>;
    case "badge":
      return (
        <span {...attrs}>
          {icon ? <UiIcon name={icon} dimmed={disabled} /> : null}
          {n.text}
          {desc}
        </span>
      );
    case "markdown":
      return (
        <div {...attrs}>
          <MarkdownView src={n.text} />
          {desc}
        </div>
      );
    case "diff":
      return (
        <div {...attrs}>
          <DiffView text={n.text} onNote={n.events[2] ? (note) => env.dispatch(n.id, "submit", { ...note }) : undefined} />
          {desc}
        </div>
      );
    case "button":
    case "menu_item": {
      const helper = disabled && n.kind === "button" && label && n.sem.desc.startsWith(`${label} `);
      // with a helper line the wrapper is the parent's child: it carries the reveal (uitree.css)
      const veil = helper && attrs.class.includes(" uit-reveal");
      if (veil) attrs.class = attrs.class.replace(" uit-reveal", "");
      const button = (
        <button {...attrs} type="button" disabled={disabled} aria-pressed={selected && n.kind === "button" ? "true" : undefined} onClick={dispatch(n.events[3] && !n.events[0] ? "select" : "press")}>
          {icon ? <UiIcon name={icon} dimmed={disabled} /> : null}
          {caption()}
          {!helper && desc}
          {kids()}
        </button>
      );
      return helper ? <div class={veil ? "uit-help-control uit-reveal" : "uit-help-control"}>{button}{desc}</div> : button;
    }
    case "toggle":
      return (
        <button {...attrs} type="button" aria-checked={selected ? "true" : "false"} disabled={disabled} onClick={dispatch("toggle", { on: !selected })}>
          <span class="uit-toggle-track" aria-hidden="true">
            <span class="uit-toggle-knob" />
          </span>
          {!hasFlag(n, "clip") && label}
          {desc}
        </button>
      );
    case "field":
      return <FieldView node={n} attrs={attrs} />;
    case "tree_item":
      return (
        <div {...attrs} role="treeitem" aria-level={treeLevel(env.tree, n)} aria-selected={selected ? "true" : "false"} aria-expanded={n.children.length ? "true" : folder ? "false" : undefined} tabIndex={-1} onClick={(e: MouseEvent) => (e.stopPropagation(), dispatch(pickSelect(n, e))(e))} onKeyDown={(e: KeyboardEvent) => {
          if (e.target !== e.currentTarget || disabled || e.isComposing) return;
          if (trusted && env.tree.profile === "desktop" && explorerKey(e, n)) return;
          if (e.key === "Enter" || e.key === " ") {
            e.preventDefault();
            dispatch(pickSelect(n))(e);
          }
        }}>
          <span class="uit-tree-label" draggable={draggable || undefined} style={trusted && !desc && n.key.startsWith("path:") ? { contentVisibility: "auto" } : undefined}>
            {folder && <UiIcon name={n.children.length ? "chevron_down" : "chevron_right"} />}
            {icon ? <UiIcon name={icon} dimmed={disabled} /> : null}
            <span class="uit-label">{label}</span>
            {desc}
          </span>
          {n.children.length ? <div role="group" class="uit-tree-group">{kids()}</div> : null}
        </div>
      );
    case "tab":
      return (
        <button {...attrs} type="button" role="tab" draggable={draggable || undefined} aria-selected={selected ? "true" : "false"} disabled={disabled} onClick={dispatch(pickSelect(n))}>
          {icon ? <UiIcon name={icon} dimmed={disabled} /> : null}
          {caption()}
          {desc}
          {kids()}
        </button>
      );
    case "table":
      return (
        <div {...attrs}>
          {desc}
          {kids("row", "cell")}
        </div>
      );
    case "dialog": {
      // only a bundled provider's dialog is modal (a scrim over the page): another's floats under
      // the host's protected layer (the confirmation bar), never covering or dimming it
      const modal = trusted && (n.flags & FLAG.modal) !== 0;
      const dismiss = !!n.events[4] && !hasFlag(n, "no_dismiss") && !disabled;
      const content = kids();
      const first = env.tree.nodes.get(n.children[0]);
      const header = dismiss && !n.text && first?.kind === "row" && first.layout.w.kind === "fit" ? content.shift() : null;
      return (
        <DialogLayer modal={modal} trusted={trusted} settings={trusted && n.key === "deckhand.settings" && env.tree.profile === "compact"}>
          <div
            {...attrs}
            tabIndex={attrs.tabIndex ?? -1}
            aria-modal={modal ? "true" : undefined}
            data-uit-placement={hasFlag(n, "end_sheet") ? "end" : undefined}
            data-uit-body={n.children.slice(0, -1).some((id) => {
              const child = env.tree.nodes.get(id)!;
              return child.kind === "scroll" && child.layout.h.kind !== "fixed" && !hasFlag(child, "hidden");
            }) ? "1" : undefined}
            onKeyDown={(e: KeyboardEvent) => {
              if (e.key === "Escape" && n.events[4] && env.dispatch(n.id, "toggle", { open: false })) e.preventDefault();
            }}
          >
            {n.text || dismiss ? <div class="uit-dialog-head">
              {n.text ? <h2 class="uit-dialog-title">{n.text}</h2> : header}
              {dismiss ? <button type="button" class="uit-dialog-close" aria-label="Close" title="Close (Esc)"
                onClick={dispatch("toggle", { open: false })}><UiIcon name="close" /></button> : null}
            </div> : null}
            {desc}
            {content}
          </div>
        </DialogLayer>
      );
    }
    case "tooltip":
      return <TooltipView node={n} attrs={attrs} />;
    case "surface":
      return (
        <div {...attrs} data-surface={n.surface.kind}>
          {env.surface(n)}
        </div>
      );
  }
  return null;
}

// The focused tree row owns these shortcuts, never a field or native surface.
const FILE_KEYS: Record<string, number> = { c: 24, x: 25, v: 26, d: 27, a: 28, z: 5 };
function explorerKey(e: KeyboardEvent, row: UiNode): boolean {
  if (e.defaultPrevented || e.shiftKey || e.altKey || e.metaKey && e.ctrlKey) return false;
  const el = e.currentTarget as HTMLElement;
  if (el !== el.ownerDocument.activeElement) return false;
  const key = e.key.toLowerCase();
  if (key.length !== 1) return false;
  const command = e.metaKey || e.ctrlKey;
  const index = command ? FILE_KEYS[key] : key === " " ? 29 : 0;
  if (!index) return false;
  const root = el.closest(".uit-root");
  if (!root || root.querySelector(".uit-k-dialog")) return false;
  const eligible = hasFlag(row, "selected") || key === "a" || key === "v" || key === "z";
  const button = eligible && !root.querySelector(".uit-k-menu")
    ? root.querySelector<HTMLButtonElement>(`.uit-shortcut-${index}.uit-component-${row.component}`) : null;
  if (!button && !(command && el.closest(".uit-k-tree")?.getAttribute("data-uit-file-keys"))) return false;
  e.preventDefault();
  e.stopPropagation();
  if (!e.repeat) button?.click();
  return true;
}

// Same outer-quarter geometry and corner tie break as uit_drag_zone.
const dropEdge = (size: number) => Math.min(size / 3, Math.max(40, Math.min(size / 4, 120)));
function dropZone(r: DOMRect, x: number, y: number) {
  const dx = dropEdge(r.width), dy = dropEdge(r.height);
  const left = (x - r.left) / dx, right = (r.right - x) / dx, top = (y - r.top) / dy, bottom = (r.bottom - y) / dy;
  const best = Math.min(1, left, right, top, bottom);
  return best === 1 ? "center" : best === left ? "left" : best === right ? "right" : best === top ? "top" : "bottom";
}

// The button must be mounted, trusted and enabled. Reuse its normal press so
// the browser retains its own authority. Indices follow uiir.SHORTCUT_NAMES.
function inboxKey(e: KeyboardEvent) {
  if (e.defaultPrevented || e.repeat || e.isComposing || e.metaKey || e.ctrlKey || e.altKey) return;
  const key = e.shiftKey ? (e.key.toLowerCase() === "d" ? "x" : "") : e.key;
  const index = key === "a" ? 6 : key === "d" ? 7 : key === "x" ? 8 : 0;
  if (!index || (e.target as Element).closest('input,textarea,select,[contenteditable="true"],.uit-k-surface')) return;
  const root = e.currentTarget as HTMLElement;
  if (root.querySelector(".uit-k-dialog") || root.querySelector(".uit-k-menu")) return;
  const button = root.querySelector<HTMLButtonElement>(`.uit-shortcut-${index}`);
  if (!button) return;
  e.preventDefault();
  e.stopPropagation();
  button.click();
}

export function UiTreeView(props: RenderEnv & { class?: string }) {
  const box = useRef<{ current: RenderEnv }>({ current: props });
  box.current.current = props;
  const input = usePopupInput(box.current);
  const t = props.tree;
  const root = t.root ? t.nodes.get(t.root) : undefined;
  // Keep the source in this view, not in DataTransfer. Its browser drag image
  // is just the themed label (not the entire subtree). No re-render per move.
  const drag = useRef<{ source: string; gen: number; rowPreset?: string; pane?: number; axes?: string;
    hit?: HTMLElement | null; target?: HTMLElement | null; zone?: string } | null>(null);
  const preview = useRef<HTMLDivElement>(null);
  const hide = () => {
    if (drag.current) drag.current.zone = "";
    if (preview.current) preview.current.style.display = "none";
  };
  const end = () => { drag.current = null; hide(); };
  useLayoutEffect(() => {
    hide();
    const d = drag.current;
    if (!d || d.gen === t.gen) return;
    // Keep the host's exact-generation check. Only rebind an unchanged bundled
    // row after repaint, and resolve the destination again in the new tree.
    const n = t.nodes.get(d.source);
    const action = n && t.actions[n.events[8]];
    if (!n || n.kind !== "tree_item" || n.flags & (FLAG.disabled | FLAG.hidden | FLAG.mirror) ||
        t.providers[n.provider]?.trust !== "bundled" || action?.kind !== ACTION_KIND.intent ||
        !d.rowPreset || action.args !== d.rowPreset) return end();
    d.gen = t.gen;
    d.hit = d.target = undefined;
  }, [t.gen]);
  const start = (e: DragEvent) => {
    const el = (e.target as HTMLElement).closest<HTMLElement>(".uit-k-tree_item,.uit-k-tab");
    if (!el || el.closest(".uit-from-mod,.uit-k-dialog,.uit-dis")) return;
    const source = el.getAttribute("data-uit-id") ?? "";
    const n = t.nodes.get(source);
    if (!n || !n.events[8] || t.providers[n.provider]?.trust !== "bundled" || t.actions[n.events[8]]?.kind !== ACTION_KIND.intent) return;
    const preset = t.actions[n.events[8]]!.args;
    drag.current = { source, gen: t.gen, rowPreset: n.kind === "tree_item" ? preset : undefined,
      pane: n.kind === "tab" ? JSON.parse(preset || "{}")?.pane : undefined };
    if (e.dataTransfer) {
      e.dataTransfer.effectAllowed = "copyMove";
      e.dataTransfer.setData("application/x-deckhand-drag", "1");
      e.dataTransfer.setDragImage(el.querySelector(".uit-tree-label") ?? el, 8, 8);
    }
  };
  const over = (e: DragEvent) => {
    const d = drag.current;
    const drop = e.type === "drop";
    if (drop) end();
    let el = (e.target as Element).closest<HTMLElement>('[data-uit-drop="1"]');
    if (!d) {
      if (el) {
        e.preventDefault();
        if (drop) {
          const id = el.getAttribute("data-uit-id")!;
          const action = t.actions[t.nodes.get(id)!.events[5]];
          if (JSON.parse(action?.args || "{}")?.accept_drag !== true) props.dispatch(id, "drop", { text: e.dataTransfer?.getData("text/plain") ?? "" });
        }
      }
      return;
    }
    if (d.gen !== t.gen || !t.nodes.has(d.source) || (e.target as Element).closest(".uit-from-mod,.uit-k-dialog,.uit-dis")) return hide();
    // Resolve the nearest accepting ancestor once per hit, not every dragover.
    if (el !== d.hit || drop) {
      d.hit = el;
      d.target = null;
      d.zone = "";
      while (el) {
        const n = t.nodes.get(el.getAttribute("data-uit-id")!);
        if (!n || n.flags & (FLAG.disabled | FLAG.mirror) || t.providers[n.provider]?.trust !== "bundled") break;
        const action = t.actions[n.events[5]];
        const preset = action?.kind === ACTION_KIND.intent && JSON.parse(action.args || "{}");
        if (preset?.accept_drag === true) {
          if (n.id !== d.source) d.target = el;
          d.axes = preset.split_axes && d.pane !== undefined ? preset.split_axes[d.pane] ?? "" : undefined;
          break;
        }
        el = el.parentElement?.closest('[data-uit-drop="1"]') ?? null;
      }
    }
    if (!d.target) return hide();
    e.preventDefault();
    const target = t.nodes.get(d.target.getAttribute("data-uit-id")!)!;
    const row = target.kind === "tree_item";
    const insert = target.kind === "tab" && t.nodes.get(d.source)?.kind === "tab";
    const r = ((row && d.target.querySelector(".uit-tree-label")) || d.target).getBoundingClientRect();
    const zone = insert ? (e.clientX > r.left + r.width / 2 ? "right" : "left") :
      row || target.kind === "tab" ? "center" : dropZone(r, e.clientX, e.clientY);
    if (d.axes !== undefined && zone !== "center" && !d.axes.includes(zone === "left" || zone === "right" ? "x" : "y")) return hide();
    if (drop) props.dispatch(d.target.getAttribute("data-uit-id")!, "drop", { source: d.source, zone, alt: !!e.altKey });
    else if (preview.current && zone !== d.zone) {
      d.zone = zone;
      const style = preview.current.style;
      style.display = "block";
      style.left = `${insert ? (zone === "right" ? r.right - 2 : r.left) : r.left + (zone === "right" ? r.width / 2 : 0)}px`;
      style.top = `${r.top + (zone === "bottom" ? r.height / 2 : 0)}px`;
      style.width = `${insert ? 2 : zone === "left" || zone === "right" ? r.width / 2 : r.width}px`;
      style.height = `${zone === "top" || zone === "bottom" ? r.height / 2 : r.height}px`;
    }
  };
  return (
    <UiEnv.Provider value={box.current}>
      <div ref={input} onDragStart={start} onDragOver={over} onDragLeave={hide} onDrop={over} onDragEnd={end}
        onKeyDown={t.profile === "desktop" ? inboxKey : undefined} class={"uit-root uit-p-" + t.profile + (props.class ? " " + props.class : "")} data-gen={t.gen} style={themeVars(t.theme)}>
        {root ? <NodeView node={root} parentDir={null} /> : null}
        <div ref={preview} aria-hidden="true" style={{ display: "none", position: "fixed", pointerEvents: "none", zIndex: 7,
          boxSizing: "border-box", border: "2px solid var(--uit-hi)", borderRadius: "var(--uit-radius)", background: "color-mix(in srgb, var(--uit-hi) 18%, transparent)" }} />
      </div>
    </UiEnv.Provider>
  );
}
