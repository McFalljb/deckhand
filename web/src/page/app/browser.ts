// What the page takes from the browser around it, and what the core is told of that.

import { useEffect } from "preact/hooks";
import type { Setting } from "../../net/protocol.ts";
import { applyLook, resolveMode, resolveTheme } from "../../theme.ts";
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
      followRoutes(page, window, navigator.serviceWorker),
    ];
    return () => offs.forEach((off) => off());
  }, [page]);
}

const byName = (settings: readonly Setting[]) => Object.fromEntries(settings.map((it) => [it.name, it.value])) as { [S in Setting as S["name"]]?: S["value"] };
/** The look that the user chose. Until it is known, the browser's own light or dark holds. */
export function useLook(): void {
  const settings = useViews((views) => views.settings?.settings);
  useEffect(() => {
    if (!settings) return;
    const set = byName(settings), light = window.matchMedia(LIGHT), { dataset } = document.documentElement;
    dataset.text = set.text_size ?? "default";
    dataset.still = set.reduce_motion ? "1" : "";
    return watch(() => applyLook(resolveTheme(set.theme), resolveMode(set.appearance, light.matches)), [light, "change"]);
  }, [settings]);
}
