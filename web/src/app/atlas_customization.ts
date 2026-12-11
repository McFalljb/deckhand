// Atlas › Activity & Audit's adoptions: the adoption_list reply, parsed, and how a row reads.

import type { AtlasWireAdoption } from "./atlas_wire.gen.ts";

export type AdoptionItem = AtlasWireAdoption;

function asObj(v: unknown): Record<string, unknown> {
  return v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : {};
}

function asStr(v: unknown, fallback = ""): string {
  return typeof v === "string" ? v : fallback;
}

function asNum(v: unknown, fallback = 0): number {
  const n = Number(v);
  return Number.isFinite(n) ? n : fallback;
}

function asBool(v: unknown): boolean {
  return Boolean(v);
}

export function parseAdoptionList(raw: unknown): AdoptionItem[] {
  const o = asObj(raw);
  if (!Array.isArray(o.adoptions)) return [];
  return o.adoptions
    .map((item) => {
      const m = asObj(item);
      return {
        id: asStr(m.id),
        kind: asStr(m.kind),
        harness: asStr(m.harness),
        account: asStr(m.account, "default"),
        source_path: asStr(m.source_path),
        dest_path: asStr(m.dest_path),
        archived: asBool(m.archived),
        backup_rel: asStr(m.backup_rel),
        ts: Math.max(0, Math.floor(asNum(m.ts))),
        restored: asBool(m.restored),
        restored_ts: Math.max(0, Math.floor(asNum(m.restored_ts))),
      };
    })
    .filter((m) => m.id.length > 0);
}

export function harnessShortLabel(harness: string): string {
  switch (harness) {
    case "pi":
      return "pi";
    case "claude":
      return "Claude";
    case "codex":
      return "Codex";
    case "agy":
      return "Antigravity";
    case "copilot":
      return "Copilot";
    default:
      return harness || "unknown";
  }
}

export function adoptionStatusLabel(item: AdoptionItem): { label: string; warn: boolean } {
  if (item.restored) return { label: "Restored", warn: false };
  if (item.archived) return { label: "Archived", warn: false };
  return { label: "Copied only", warn: false };
}
