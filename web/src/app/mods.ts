// What a browser shows of Lua mods: their panels in a session's Panels sheet (Phone.tsx) and their
// colour and icon on a session's row (Sidebar.tsx; the core resolves the style: webo:<id>).
import type { ModPanel } from "../state.ts";

// A session's mod panels: its own and the global ones (session_id 0).
export function modPanelsForSession(panels: ModPanel[], sessionId: number): ModPanel[] {
  return panels.filter((p) => p.session_id === 0 || (sessionId > 0 && p.session_id === sessionId));
}

// A panel button's click: only ever mod_panel_action (the mod acts under its own token), never
// another core command.
export function buildModPanelAction(panel: Pick<ModPanel, "mod_id" | "panel_id" | "session_id">, actionId: string) {
  return {
    type: "mod_panel_action" as const,
    mod_id: panel.mod_id,
    panel_id: panel.panel_id,
    action_id: actionId,
    ...(panel.session_id ? { session_id: panel.session_id } : {}),
  };
}

// A mod's colour as CSS: a named tone or #rrggbb; anything else is dropped (never into a style).
export function modStyleCssColor(color?: string): string | undefined {
  switch (color) {
    case "accent":
      return "var(--accent)";
    case "waiting":
      return "var(--waiting)";
    case "error":
      return "var(--error)";
    case "muted":
      return "var(--text-muted)";
  }
  return color && /^#[0-9a-fA-F]{6}$/.test(color) ? color : undefined;
}
