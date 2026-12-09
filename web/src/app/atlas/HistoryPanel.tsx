// Atlas › History & Safety: pauses, dials, dismissed (rejection_list), adoptions (adoption_list), the change log.

import { useEffect, useRef, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import { adoptionStatusLabel, harnessShortLabel, parseAdoptionList, type AdoptionItem } from "../atlas_customization.ts";
import {
  type RejectionItem,
  type RejectionListData,
  type LedgerChange,
  type LedgerListData,
  relTs,
} from "./shared.ts";

export function AtlasHistoryPanel({ phone }: { phone?: boolean }) {
  const app = useApp();
  const { store } = app;
  const [rejections, setRejections] = useState<RejectionItem[]>([]);
  const [adoptions, setAdoptions] = useState<AdoptionItem[]>([]);
  const [changes, setChanges] = useState<LedgerChange[]>([]);
  const [ledgerLoading, setLedgerLoading] = useState(false);
  const [ledgerMsg, setLedgerMsg] = useState("");
  const [undoBusy, setUndoBusy] = useState<number | null>(null);
  const seqRef = useRef(0);

  const loadHistory = async () => {
    const seq = ++seqRef.current;
    setLedgerLoading(true);
    const [lr, rr, ar] = await Promise.all([
      app.run({ type: "ledger_list", limit: 50 }),
      app.run({ type: "rejection_list" }),
      app.run({ type: "adoption_list" }),
    ]);
    if (seq !== seqRef.current) return;
    setLedgerLoading(false);
    if (!lr.ok) {
      setLedgerMsg(lr.error || "Could not load change log");
    } else {
      const data = (lr.data || {}) as LedgerListData;
      setChanges(Array.isArray(data.changes) ? data.changes : []);
      setLedgerMsg("");
    }
    if (rr.ok) {
      const rdata = (rr.data || {}) as RejectionListData;
      setRejections(Array.isArray(rdata.entries) ? rdata.entries : []);
    }
    if (ar.ok) {
      setAdoptions(parseAdoptionList(ar.data));
    }
  };

  useEffect(() => {
    void loadHistory();
  }, []);

  const checkIntegrity = async () => {
    const r = await app.run({ type: "ledger_check" });
    if (!r.ok) {
      app.toast(r.error || "Integrity check failed", true);
      return;
    }
    const d = (r.data || {}) as { checked?: number; clean?: number; ok?: boolean };
    const checked = Number(d.checked ?? 0);
    const clean = Number(d.clean ?? 0);
    const oob = Math.max(0, checked - clean);
    app.toast(oob === 0 ? `Integrity OK (${checked} checked)` : `${oob} out-of-band edit(s) found`, oob > 0);
    await loadHistory();
  };

  const runUndo = async (changeId: number) => {
    setUndoBusy(changeId);
    const r = await app.run({ type: "ledger_undo", change_id: changeId });
    setUndoBusy(null);
    if (!r.ok) {
      app.toast(r.error || "Undo failed", true);
      return;
    }
    app.toast(`Reverted change #${changeId}`);
    await loadHistory();
  };

  const s = store.settings;
  const dialMem = String(s.dial_atlas_memory || "balanced");
  const dialSkills = String(s.dial_atlas_skills || "balanced");
  const dialMods = String(s.dial_mods || "balanced");
  const atlasLearns = !!s.atlas_learns;
  const modsEnabled = !!s.mods_enabled;
  const learningPaused = !!s.learning_paused;
  const modsPaused = !!s.mods_paused;

  const pauseLearning = async () => {
    const r = await app.run({ type: "set_learning_paused", paused: true });
    if (!r.ok) app.toast(r.error || "Could not pause learning", true);
    else app.toast("Atlas learning paused");
  };

  const pauseMods = async () => {
    const r = await app.run({ type: "set_mods_paused", paused: true });
    if (!r.ok) app.toast(r.error || "Could not pause mods", true);
    else app.toast("Lua mods paused");
  };

  return (
          <div class="atlas-panel-scroll">
            <div class="atlas-card">
              <h3>Emergency Pauses</h3>
              <p class="muted small">You can pause Atlas learning or Lua mods immediately from a paired browser or phone. Resuming requires local approval at your Mac.</p>
              <div class="atlas-btn-row">
                <button type="button" class={"btn" + (learningPaused ? "" : " primary")} disabled={learningPaused} onClick={() => void pauseLearning()}>
                  {learningPaused ? "Learning Paused (resume on Mac)" : "Pause Learning"}
                </button>
                <button type="button" class={"btn" + (modsPaused ? "" : " primary")} disabled={modsPaused} onClick={() => void pauseMods()}>
                  {modsPaused ? "Mods Paused (resume on Mac)" : "Pause Mods"}
                </button>
              </div>
            </div>

            <div class="atlas-card">
              <h3>Safety Dials & Master Switches</h3>
              <p class="muted small">
                {phone
                  ? "Read-only on phone — view current settings here, or click Take Back in Deckhand on your Mac to change them."
                  : "Local Mac only — view current settings here, change them in the Deckhand app on your Mac."}
              </p>
              <div class="atlas-kv-list">
                <div class="atlas-kv">
                  <span>Atlas learns</span>
                  <span class="atlas-tag">{atlasLearns ? "ON" : "OFF"}</span>
                </div>
                <div class="atlas-kv">
                  <span>Mods enabled</span>
                  <span class="atlas-tag">{modsEnabled ? "ON" : "OFF"}</span>
                </div>
                <div class="atlas-kv">
                  <span>Atlas Memory dial</span>
                  <span class="atlas-tag">{dialMem}</span>
                </div>
                <div class="atlas-kv">
                  <span>Atlas Skills dial</span>
                  <span class="atlas-tag">{dialSkills}</span>
                </div>
                <div class="atlas-kv">
                  <span>Lua Mods dial</span>
                  <span class="atlas-tag">{dialMods}</span>
                </div>
              </div>
            </div>

            <div class="atlas-panel-bar">
              <h3>Dismissed Suggestions</h3>
            </div>
            {rejections.length === 0 ? (
              <p class="muted small">Nothing hidden. Suggestions you dismiss appear here (restorable at your Mac).</p>
            ) : (
              <div class="atlas-list">
                {rejections.map((rej) => (
                  <div key={rej.id} class="atlas-card">
                    <div class="atlas-card-row">
                      <span class="atlas-tag">{rej.target_surface || "suggestion"}</span>
                      <strong class="atlas-card-title">{rej.summary || rej.signature}</strong>
                      <span class="spacer" />
                      {rej.created_ts ? <span class="muted small">{relTs(rej.created_ts)}</span> : null}
                    </div>
                    {rej.reason ? <div class="muted small">Reason: {rej.reason}</div> : null}
                    <div class="muted small">Restore in the Deckhand app on your Mac.</div>
                  </div>
                ))}
              </div>
            )}

            <div class="atlas-panel-bar">
              <h3>Adopted Native Files &amp; Skills</h3>
            </div>
            {adoptions.length === 0 ? (
              <p class="muted small">No adopted native files or skills yet. Archived native backups appear here and can be restored on your Mac.</p>
            ) : (
              <div class="atlas-list">
                {adoptions.map((ad) => {
                  const st = adoptionStatusLabel(ad);
                  return (
                    <div key={ad.id} class="atlas-card">
                      <div class="atlas-card-row">
                        <span class="atlas-tag">{ad.kind || "file"}</span>
                        <span class="atlas-tag">
                          {harnessShortLabel(ad.harness)} ({ad.account})
                        </span>
                        <span class={"atlas-tag" + (st.warn ? " warn" : "")}>{st.label}</span>
                        <span class="spacer" />
                        {ad.ts ? <span class="muted small">{relTs(ad.ts)}</span> : null}
                      </div>
                      <div class="small mono atlas-path-line">{ad.source_path}</div>
                      {ad.archived && !ad.restored ? (
                        <div class="muted small">Restore on your Mac</div>
                      ) : ad.restored && ad.restored_ts ? (
                        <div class="muted small">Restored {relTs(ad.restored_ts)}</div>
                      ) : null}
                    </div>
                  );
                })}
              </div>
            )}

            <div class="atlas-panel-bar">
              <h3>Change Log</h3>
              <span class="spacer" />
              <button type="button" class="btn small" onClick={() => void checkIntegrity()}>
                Check Integrity
              </button>
              <button type="button" class="btn small" disabled={ledgerLoading} onClick={() => void loadHistory()}>
                {ledgerLoading ? "Loading…" : "Refresh"}
              </button>
            </div>
            {ledgerMsg ? <p class="muted small">{ledgerMsg}</p> : null}
            {changes.length === 0 && !ledgerLoading ? (
              <p class="muted small">No recorded changes yet. Edits to memory, skills, policies, prompts, and mods will appear here with one-click Undo.</p>
            ) : (
              <div class="atlas-list">
                {changes.map((ch) => (
                  <div key={ch.change_id} class={"atlas-card" + (ch.action === "out_of_band" ? " warn" : "")}>
                    <div class="atlas-card-row">
                      <span class={"atlas-tag" + (ch.action === "out_of_band" ? " warn" : "")}>{ch.action === "out_of_band" ? "out of band" : ch.kind}</span>
                      <strong class="atlas-card-title">{ch.entry_id}</strong>
                      <span class="spacer" />
                      <span class="muted small">{relTs(ch.ts)}</span>
                      {ch.undoable ? (
                        <button type="button" class="btn primary small" disabled={undoBusy === ch.change_id} onClick={() => void runUndo(ch.change_id)}>
                          {undoBusy === ch.change_id ? "Undoing…" : "Undo"}
                        </button>
                      ) : null}
                    </div>
                    <div class="muted small">
                      #{ch.change_id} · {ch.action} · {ch.who}
                    </div>
                    {ch.why ? <div class="small">{ch.why}</div> : null}
                    {ch.diff_summary ? <div class="muted small">{ch.diff_summary}</div> : null}
                  </div>
                ))}
              </div>
            )}
          </div>
  );
}
