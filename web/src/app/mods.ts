import type { ModBar, ModPanel, ModRegisteredAction, ModStyle } from "../state.ts";

export interface ModPaletteEntry {
  key: string;
  label: string;
  detail: string;
  command: { type: "mod.action"; mod_id: string; action_id: string };
}

// Security invariant: selecting a registered mod action ONLY ever produces a
// `mod.action{mod_id, action_id}` command, NEVER an arbitrary core command.
export function buildModPaletteEntry(ma: ModRegisteredAction): ModPaletteEntry {
  return {
    key: `mod:${ma.mod_id}:${ma.action_id}`,
    label: ma.title,
    detail: ma.subtitle ? `[mod:${ma.mod_id}] ${ma.subtitle}` : `[mod:${ma.mod_id}]`,
    command: { type: "mod.action", mod_id: ma.mod_id, action_id: ma.action_id },
  };
}

export const RESTART_WITHOUT_MODS_CMD = { type: "restart_without_mods" } as const;

export function modPanelsForSession(panels: ModPanel[], sessionId: number): ModPanel[] {
  return panels.filter((p) => p.session_id === 0 || (sessionId > 0 && p.session_id === sessionId));
}

export function modBarsForSession(bars: ModBar[], sessionId: number): ModBar[] {
  return bars.filter((b) => b.session_id === 0 || (sessionId > 0 && b.session_id === sessionId));
}

export function buildModPanelAction(panel: Pick<ModPanel, "mod_id" | "panel_id" | "session_id">, actionId: string) {
  return {
    type: "mod_panel_action" as const,
    mod_id: panel.mod_id,
    panel_id: panel.panel_id,
    action_id: actionId,
    ...(panel.session_id ? { session_id: panel.session_id } : {}),
  };
}

export function buildModBarAction(bar: Pick<ModBar, "mod_id" | "action_id">) {
  if (!bar.action_id) return null;
  return {
    type: "mod.action" as const,
    mod_id: bar.mod_id,
    action_id: bar.action_id,
  };
}

export function modStyleCssColor(color?: string): string | undefined {
  if (!color) return undefined;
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
  if (/^#[0-9a-fA-F]{6}$/.test(color)) return color;
  return undefined;
}

export function resolveModStyle(styles: ModStyle[], targetKind: "session" | "file", targetId: string, altId?: string): ModStyle | null {
  let found = false;
  const merged: ModStyle = { mod_id: "", target_kind: targetKind, target_id: targetId };
  for (const st of styles) {
    if (st.target_kind !== targetKind) continue;
    if (st.target_id !== targetId && (!altId || st.target_id !== altId)) continue;
    found = true;
    merged.mod_id = st.mod_id;
    merged.target_id = st.target_id;
    if (st.color) merged.color = st.color;
    if (st.icon) merged.icon = st.icon;
    if (st.has_order) {
      merged.order = st.order;
      merged.has_order = true;
    }
    if (st.hidden !== undefined) merged.hidden = st.hidden;
  }
  return found ? merged : null;
}
