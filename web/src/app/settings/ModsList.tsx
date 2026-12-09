// Settings › Extensions & Mods in a browser: the installed Lua mods (mod_list), with Disable and
// Revert (a browser may send mod_disable and mod_revert); Approve and Reload are at the Mac.

import { useEffect, useRef, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import { type ModItem, type ModListData } from "../atlas/shared.ts";

// The list loads with link.run (an inline error, no toast); Disable and Revert use app.run, which
// toasts a failure itself.
export function ModsList() {
  const app = useApp();
  const phone = app.phone;
  const [mods, setMods] = useState<ModItem[]>([]);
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

  return (
          <div class="atlas-panel-scroll set-readonly">
            <div class="atlas-panel-bar">
              <h3>Installed Lua Mods</h3>
              <span class="spacer" />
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
            {mods.length === 0 && !modsLoading ? (
              <p class="muted small">No Lua mods installed yet.</p>
            ) : (
              <div class="atlas-list">
                {mods.map((m) => (
                  <div key={m.id} class={"atlas-card" + (m.status === "disabled_blame" || m.status === "pending_approval" ? " warn" : "")}>
                    <div class="atlas-card-row">
                      <strong class="atlas-card-title">{m.name || m.id}</strong>
                      <span class="atlas-tag">{m.status}</span>
                      <span class="spacer" />
                      {m.status !== "disabled" && m.status !== "disabled_blame" ? (
                        <button type="button" class="btn small" onClick={() => void disableMod(m.id)}>Disable</button>
                      ) : null}
                      <button type="button" class="btn small" onClick={() => void revertMod(m.id)}>Revert</button>
                    </div>
                    <div class="muted small">
                      v{m.version || "0"} · {(m.pending_caps?.length ? m.pending_caps : m.caps || []).join(", ") || "none"} · {m.errors} errors
                    </div>
                    {m.last_error ? <div class="small">{m.last_error}</div> : null}
                  </div>
                ))}
              </div>
            )}
          </div>
  );
}
