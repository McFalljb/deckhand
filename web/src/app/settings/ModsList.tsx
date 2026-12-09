// Settings › Extensions & Mods in a browser: the installed Lua mods (mod_list) as a master-detail
// (MasterDetail.tsx), with Disable and Revert in the detail's header (a browser may send mod_disable
// and mod_revert); Approve or Enable, and Reload, show greyed with "At your Mac" (modMacLabels, as
// the native detail offers them). While mods are paused (mod_list's `paused`),
// Resume mods shows greyed with "At your Mac": resuming is this Mac's user's (set_mods_paused).

import { useEffect, useRef, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import { type ModItem, type ModListData } from "../atlas/shared.ts";
import { AT_YOUR_MAC, dayLabel, Facts, MacActions, MasterDetail, mdCurrent, type MdDetail, type MdRow } from "./MasterDetail.tsx";

const warnStatus = (m: ModItem) => m.status === "disabled_blame" || m.status === "pending_approval";

// The mod's buttons only this Mac's user may press, as native offers them (atlas_mod_actions):
// Approve (a pending change) or Enable (disabled, with an approved version), then Reload (loaded).
export function modMacLabels(m: ModItem): string[] {
  const disabled = m.status === "disabled" || m.status === "disabled_blame";
  const out: string[] = [];
  if (m.status === "pending_approval" || (m.pending_caps || []).length > 0 || m.status === "out_of_band") out.push("Approve");
  else if (disabled && m.hash) out.push("Enable");
  if (m.status === "loaded") out.push("Reload");
  return out;
}

// The list loads with link.run (an inline error, no toast); Disable and Revert use app.run, which
// toasts a failure itself.
export function ModsList() {
  const app = useApp();
  const phone = app.phone;
  const [mods, setMods] = useState<ModItem[]>([]);
  const [paused, setPaused] = useState(false);
  const [chosen, setChosen] = useState<string | null>(null);
  const [modsLoading, setModsLoading] = useState(false);
  const [modsMsg, setModsMsg] = useState("");
  const seqRef = useRef(0);

  const loadMods = async () => {
    const seq = ++seqRef.current;
    setModsLoading(true);
    const r = await app.link.run({ type: "mod_list" });
    if (seq !== seqRef.current) return;
    setModsLoading(false);
    if (!r.ok) {
      setModsMsg(r.error || "Could not load mods");
      return;
    }
    const data = (r.data || {}) as ModListData;
    setMods(Array.isArray(data.mods) ? data.mods : []);
    setPaused(!!data.paused);
    setModsMsg("");
  };

  useEffect(() => {
    void loadMods();
  }, []);

  const disableMod = async (id: string) => {
    const r = await app.run({ type: "mod_disable", id });
    if (r.ok) {
      app.toast(`Disabled mod ${id}`);
      await loadMods();
    }
  };

  const revertMod = async (id: string) => {
    const r = await app.run({ type: "mod_revert", id });
    if (r.ok) {
      app.toast(`Reverted mod ${id}`);
      await loadMods();
    }
  };

  const rows: MdRow[] = mods.map((m) => ({ id: m.id, title: m.name || m.id, badges: [{ text: m.status, warn: warnStatus(m) }], sub: `v${m.version || "0"} · ${m.errors} errors` }));
  const current = mdCurrent(rows, chosen, phone);
  const m = mods.find((x) => x.id === current);
  const detail: MdDetail | null = m
    ? {
        title: m.name || m.id,
        badges: [{ text: m.status, warn: warnStatus(m) }, m.version ? `v${m.version}` : ""],
        actions: (
          <>
            {m.status !== "disabled" && m.status !== "disabled_blame" ? (
              <button type="button" class="btn small" onClick={() => void disableMod(m.id)}>
                Disable
              </button>
            ) : null}
            <button type="button" class="btn small" onClick={() => void revertMod(m.id)}>
              Revert
            </button>
            {modMacLabels(m).length ? <MacActions labels={modMacLabels(m)} /> : null}
          </>
        ),
        body: (
          <>
            {m.description ? <p class="small">{m.description}</p> : null}
            {m.last_error ? <p class="small atlas-warn-line">{m.last_error}</p> : null}
            <Facts
              rows={[
                ["Id", <span class="mono">{m.id}</span>],
                ["Capabilities", (m.caps || []).join(", ") || "None"],
                ["Waiting for approval", (m.pending_caps || []).join(", ")],
                ["Errors", String(m.errors)],
                ["Uses", m.use_count ? String(m.use_count) : ""],
                ["Last used", dayLabel(m.last_used_ts)],
                ["Created by", m.created_by],
              ]}
            />
          </>
        ),
      }
    : null;

  return (
    <div class="set-md-page set-readonly">
      <div class="atlas-panel-bar">
        <h3>Installed Lua Mods</h3>
        {paused ? <span class="atlas-tag warn">Paused</span> : null}
        <span class="spacer" />
        {paused ? (
          <>
            <button type="button" class="btn small" disabled title={AT_YOUR_MAC}>
              Resume mods
            </button>
            <span class="set-md-at-mac">{AT_YOUR_MAC}</span>
          </>
        ) : null}
        <button type="button" class="btn small" disabled={modsLoading} onClick={() => void loadMods()}>
          {modsLoading ? "Loading…" : "Refresh"}
        </button>
      </div>
      <p class="muted small">
        {phone
          ? "Approving & reloading mods requires Deckhand on your Mac (click Take Back there while this phone holds the view)."
          : "Approving & reloading mods requires approval at your Mac."}
      </p>
      {modsMsg ? <p class="muted small">{modsMsg}</p> : null}
      <MasterDetail
        name="Mods"
        head={<div class="set-md-group">MODS ({mods.length})</div>}
        rows={rows}
        current={current}
        onSelect={setChosen}
        detail={detail}
        empty={modsLoading ? "Loading…" : "No Lua mods installed yet."}
        placeholder="Select a mod to see its details."
      />
    </div>
  );
}
