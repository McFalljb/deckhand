// A tab's status strip: the bars the native window draws over a Claude, Codex or pi tab (held
// messages, hooks silent, an old version, Codex signed out, the hot-reload bars), as the core wrote
// them (the "webbars" section: src/core/tab_bars.odin, web_bars_json). Text only, with the
// actions a browser may take: a command or copying text.
import { agentTabKind, type Store, type Tab } from "../state.ts";

export interface WebBarAction {
  label: string;
  command?: object; // sent as the user's (the core's gate decides)
  copy?: string; // text to copy (the copy sheet)
  settings?: string; // a Settings section to open: the window's only, left out here (barsFor)
}
export interface WebBar {
  tab: number; // 0 = every tab of its harness (the hot-reload bars)
  harness: string; // pi | claude | codex
  kind: string;
  tone: string; // waiting | error | info
  text: string;
  actions: WebBarAction[];
  primary?: number; // barsFor's: the primary button's index after the Settings links went (-1 none)
}

export function tabHarnessKey(t: Tab): string {
  return agentTabKind(t) ?? "";
}

// Which action is the bar's primary button: the last command (Restart, Reload; else Later), as the
// native bar's bold one; never Restart anyway, which the core puts first. -1 = none.
export function barPrimary(b: WebBar): number {
  if (b.primary !== undefined) return b.primary;
  const k = b.actions.length - 1;
  return k >= 0 && b.actions[k].command ? k : -1;
}

// The bars over tab t, its own first, then the ones for every tab of its harness.
export function barsFor(store: Store, t: Tab): WebBar[] {
  const all: WebBar[] = store.sections.get("webbars") ?? [];
  // another machine's tab: its own core's bars, never this one's (a Reload here would reload this
  // machine's tabs)
  if (t.machine) return [];
  const h = tabHarnessKey(t);
  if (!h || !Array.isArray(all)) return [];
  // the primary is chosen from the core's actions (as the Mac's bar), then the Settings links go
  return [...all.filter((b) => b.tab === t.id), ...all.filter((b) => b.tab === 0 && b.harness === h)].map((b) => {
    const k = barPrimary(b);
    const actions = b.actions.filter((a) => !a.settings);
    return { ...b, actions, primary: k < 0 ? -1 : actions.indexOf(b.actions[k]) };
  });
}
