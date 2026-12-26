// What the page takes from the browser around it, and what the core is told of that.

import { useEffect } from "preact/hooks";
import type { Setting } from "../../net/protocol.ts";
import { DEFAULT_THEME, THEMES, type ThemeName } from "../../theme.gen.ts";
import { applyLook, resolveMode } from "../../theme.ts";
import { IS_MAC, paletteKey } from "../../app/ctx.ts";
import type { Page } from "../store/page.ts";
import { useViews } from "./context.ts";
import { followRoutes } from "./routes.ts";

const PHONE = "(max-width: 767.98px)";
const LIGHT = "(prefers-color-scheme: light)";
/** Calls it now, and whenever one of these happens. */
export function watch(does: () => void, ...on: [EventTarget | null | undefined | MediaQueryList, ...string[]][]): () => void {
  does();
  for (const [it, ...events] of on) events.forEach((name) => it?.addEventListener(name, does));
  return () => on.forEach(([it, ...events]) => events.forEach((name) => it?.removeEventListener(name, does)));
}

/** ⌘K anywhere, and ⇧⌘O in an editor for the names in its file. And a press counts only for the button that it went down on: a list can
 *  move under a finger, and a browser gives its press to what lies there when it goes up. (A key's press has no `detail`.) */
function followKeys(page: Page): () => void {
  let down: Element | null = null;
  const button = ({ target }: Event) => (target as Element | null)?.closest?.("button") ?? null;
  const goesDown = (event: Event) => void (down = button(event));
  const presses = (event: Event) => {
    const on = button(event);
    if (!(event as MouseEvent).detail || !on || on === down) return;
    event.preventDefault();
    event.stopPropagation();
  };
  const key = (event: KeyboardEvent) => {
    if (page.core.shown.getState().link.is !== "live" || event.isComposing) return;
    const isIn = (what: string) => !!(event.target as Element | null)?.closest?.(what), { palette } = page.ui.getState();
    const isNames = event.code === "KeyO" && event.shiftKey && !event.altKey && (IS_MAC ? event.metaKey : event.ctrlKey) && isIn(".ed-editor");
    if (!isNames && !paletteKey(event, isIn(".term"))) return;
    event.preventDefault();
    event.stopPropagation();
    if (!event.repeat) page.seeks(isNames ? "@" : palette === null ? "" : null);
  };
  const on = [["pointerdown", goesDown], ["click", presses], ["keydown", key as (event: Event) => void]] as const;
  on.forEach(([type, does]) => window.addEventListener(type, does, true));
  return () => on.forEach(([type, does]) => window.removeEventListener(type, does, true));
}

export function useBrowser(page: Page): void {
  useEffect(() => {
    const phone = window.matchMedia(PHONE), light = window.matchMedia(LIGHT), { style } = document.documentElement, { visualViewport: seen } = window;
    // (a keyboard on the screen takes a part of its height)
    const height = () => {
      style.setProperty("--vvh", `${seen?.height ?? window.innerHeight}px`);
      style.setProperty("--vvtop", `${Math.max(0, seen?.offsetTop ?? 0)}px`);
    };
    const facts = () => void page.core.tell({ type: "facts", focused: document.hasFocus(), hidden: document.visibilityState === "hidden", light: light.matches });
    const offs = [
      watch(() => page.ui.setState({ isPhone: phone.matches }), [phone, "change"]),
      watch(height, [seen, "resize", "scroll"], [window, "resize"]),
      watch(facts, [light, "change"], [window, "focus", "blur"], [document, "visibilitychange"]),
      page.core.onLive(facts),
      followKeys(page),
      followRoutes(page, window, navigator.serviceWorker),
    ];
    return () => offs.forEach((off) => off());
  }, [page]);
}

export const byName = (settings: readonly Setting[]) => Object.fromEntries(settings.map((it) => [it.name, it.value])) as { [S in Setting as S["name"]]?: S["value"] };
/** The look that the user chose. Until it is known, the browser's own light or dark holds. */
export function useLook(): void {
  const settings = useViews((views) => views.settings?.settings);
  useEffect(() => {
    if (!settings) return;
    const set = byName(settings), theme = Object.hasOwn(THEMES, set.theme ?? "") ? (set.theme as ThemeName) : DEFAULT_THEME, light = window.matchMedia(LIGHT), { dataset } = document.documentElement;
    dataset.text = set.text_size ?? "default";
    dataset.still = set.reduce_motion ? "1" : "";
    return watch(() => applyLook(theme, resolveMode(set.appearance, light.matches)), [light, "change"]);
  }, [settings]);
}
