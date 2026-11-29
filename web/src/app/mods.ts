import type { ModRegisteredAction } from "../state.ts";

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
