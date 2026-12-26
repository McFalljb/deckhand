// The page's look: the core's settings (theme, appearance, text size) as <html>'s data-theme and
// data-mode, which pick a block of theme.gen.css, and the terminals' colours (term.ts).

import { DEFAULT_THEME, THEMES, type TermColors, type ThemeMode, type ThemeName } from "./theme.gen.ts";

// Looks the four theme files replaced.
const LEGACY: Record<string, ThemeName> = { graphite: "standard", study06: "deckhand" };

export function resolveTheme(name: unknown): ThemeName {
  const n = String(name ?? "");
  if (Object.hasOwn(THEMES, n)) return n as ThemeName;
  return Object.hasOwn(LEGACY, n) ? LEGACY[n] : DEFAULT_THEME;
}

export function resolveMode(appearance: unknown, systemLight: boolean): ThemeMode {
  return appearance === "light" || appearance === "dark" ? appearance : systemLight ? "light" : "dark";
}

const looks = new Set<() => void>();
// Whoever paints by itself hears of each new look (page/terminal).
export const onLook = (paints: () => void): void => void looks.add(paints);

export function applyLook(theme: ThemeName, mode: ThemeMode, el = document.documentElement): void {
  el.dataset.theme = theme;
  el.dataset.mode = mode;
  // the phone's status bar and the browser's own bars
  document.querySelectorAll?.('meta[name="theme-color"]').forEach((m) => m.setAttribute("content", THEMES[theme][mode].base));
  looks.forEach((paints) => paints());
}

export function termColors(): TermColors {
  const { theme, mode } = document.documentElement.dataset;
  return THEMES[resolveTheme(theme)][mode === "light" ? "light" : "dark"].terminal;
}
