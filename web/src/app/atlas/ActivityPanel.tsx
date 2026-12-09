// Atlas › Activity & Audit (the window's src/ui_atlas_history.odin), as a browser may use it:
//   1. Live Safety Meters & Emergency Controls (atlas_overview): the 24h review token budget, the
//      7-day undo (or Inbox dismiss) rate, Pause Learning / Pause Mods. Resuming is the local
//      user's only (the core refuses a browser); the settings themselves are in Settings › Atlas &
//      Learning.
//   2. Change Log (ledger_list, by kind), Check Integrity and one change's Undo. Undo since… (bulk
//      rollback) is this Mac's user's only: the core refuses ledger_undo since_ts from a browser.
//   3. Adopted Native Files & Skills and Dismissed Suggestions: read-only here (adoption_restore and
//      rejection_restore are this Mac's user's only).

import { useEffect, useRef, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import { adoptionStatusLabel, harnessShortLabel, parseAdoptionList, type AdoptionItem } from "../atlas_customization.ts";
import type { AtlasWireLedgerCheck } from "../atlas_wire.gen.ts";
import { openSettingsSection } from "../settingsNav.ts";
import {
  type AtlasOverviewData,
  type RejectionItem,
  type RejectionListData,
  type LedgerChange,
  type LedgerListData,
  relTs,
} from "./shared.ts";
import { atlasOverview } from "./overview.ts";

// The change log's kind filter: the kinds ledger_list takes (ledger.odin LEDGER_KIND_NAMES); a
// rule is recorded as a prompt.
export const LEDGER_KINDS: ReadonlyArray<readonly [string, string]> = [
  ["", "All"],
  ["memory", "memory"],
  ["prompt", "rules & prompts"],
  ["skill", "skill"],
  ["policy", "policy"],
  ["mod", "mod"],
];

function fmtTokens(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
  if (n >= 1000) return `${(n / 1000).toFixed(1)}k`;
  return String(Math.round(n));
}

function Meter({ frac, level }: { frac: number; level: "ok" | "warn" | "over" }) {
  return (
    <div class="atlas-mem-bar">
      <div class={"atlas-mem-bar-fill" + (level === "over" ? " over" : level === "warn" ? " warn" : "")} style={{ width: `${Math.max(0, Math.min(1, frac)) * 100}%` }} />
    </div>
  );
}

export function AtlasActivityPanel() {
  const app = useApp();
  const { store } = app;
  const [rejections, setRejections] = useState<RejectionItem[]>([]);
  const [adoptions, setAdoptions] = useState<AdoptionItem[]>([]);
  const [changes, setChanges] = useState<LedgerChange[]>([]);
  const [ledgerLoading, setLedgerLoading] = useState(false);
  const [ledgerMsg, setLedgerMsg] = useState("");
  const [undoBusy, setUndoBusy] = useState<number | null>(null);
  const [kind, setKind] = useState("");
  const [listsMsg, setListsMsg] = useState("");
  const [checked, setChecked] = useState<number | null>(null);
  const [overview, setOverview] = useState<AtlasOverviewData | null>(null);
  const seqRef = useRef(0);

  const loadHistory = async (k = kind) => {
    const seq = ++seqRef.current;
    setLedgerLoading(true);
    const ledger: Record<string, unknown> = { type: "ledger_list", limit: 50 };
    if (k) ledger.kind = k;
    // reads on opening the tab (and after an action): an inline error each, never a toast
    const [lr, rr, ar, ov] = await Promise.all([
      app.link.run(ledger),
      app.link.run({ type: "rejection_list" }),
      app.link.run({ type: "adoption_list" }),
      atlasOverview(app).load(), // the one shared overview read (overview.ts)
    ]);
    if (seq !== seqRef.current) return;
    setLedgerLoading(false);
    if (!lr.ok) {
      setChanges([]); // never the last filter's rows under this one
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
    if (ov.ok && ov.data) setOverview(ov.data as AtlasOverviewData);
    // the overview's error is the pinned strip's when one shows (said once)
    const lists = atlasOverview(app).state.pinned ? [rr, ar] : [rr, ar, ov];
    setListsMsg(lists.filter((r) => !r.ok).map((r) => r.error || "Could not load").join(" · "));
  };

  useEffect(() => {
    void loadHistory();
  }, []);

  const checkIntegrity = async () => {
    const r = await app.run({ type: "ledger_check" });
    if (!r.ok) return; // app.run toasted it
    const d = (r.data || {}) as AtlasWireLedgerCheck;
    const n = Number(d.checked ?? 0);
    const oob = Math.max(0, n - Number(d.clean ?? 0));
    setChecked(oob);
    app.toast(oob === 0 ? `Integrity OK (${n} checked)` : `${oob} out-of-band edit(s) found`, oob > 0);
    await loadHistory();
  };

  const runUndo = async (changeId: number) => {
    setUndoBusy(changeId);
    const r = await app.run({ type: "ledger_undo", change_id: changeId });
    setUndoBusy(null);
    if (!r.ok) return;
    app.toast(`Reverted change #${changeId}`);
    await loadHistory();
  };

  const s = store.settings;
  const rc = overview?.review_circuit;
  const mc = overview?.mod_circuit;
  const learningPaused = !!s.learning_paused || !!rc?.tripped;
  const modsPaused = !!s.mods_paused || !!mc?.tripped;
  const bud = overview?.review_budget;
  const limit = bud && bud.daily_limit > 0 ? bud.daily_limit : 50_000;
  const used = bud?.used_24h ?? 0;
  const budFrac = used / Math.max(limit, 1);
  const worstUndo = Math.max(rc?.undo_rate ?? 0, mc?.undo_rate ?? 0);
  const undoTripped = (!!rc && rc.total_agent_changes >= 5 && rc.undo_rate > 0.3) || !!mc?.tripped || (!!rc?.tripped && !rc.dismiss_tripped);
  const undoPct = Math.round(worstUndo * 100);

  const pauseLearning = async () => {
    const r = await app.run({ type: "set_learning_paused", paused: true });
    if (r.ok) app.toast("Atlas learning paused");
  };

  const pauseMods = async () => {
    const r = await app.run({ type: "set_mods_paused", paused: true });
    if (r.ok) app.toast("Lua mods paused");
  };

  return (
          <div class="atlas-panel-scroll">
            <div class={"atlas-card" + (rc?.tripped || mc?.tripped ? " warn" : "")}>
              <div class="atlas-card-row">
                <h3>Live Safety Meters &amp; Emergency Controls</h3>
                <span class="spacer" />
                <button type="button" class="btn small" onClick={() => openSettingsSection(app, "atlas")}>
                  Configure in Settings →
                </button>
              </div>
              <p class="muted small">Configure learning toggles, review &amp; investigator models, safety dials, and budgets in Settings → Atlas &amp; Learning.</p>
              {overview?.review_provider_error ? <div class="small atlas-warn-line">{overview.review_provider_error}</div> : null}
              <div class="atlas-meter">
                <div class="atlas-card-row">
                  <span class="small">24h Review Token Budget</span>
                  <span class="spacer" />
                  <span class="muted small">
                    {fmtTokens(used)} / {fmtTokens(limit)} tokens ({fmtTokens(bud?.remaining ?? limit)} left)
                  </span>
                </div>
                <Meter frac={budFrac} level={budFrac >= 0.9 ? "warn" : "ok"} />
              </div>
              {rc?.dismiss_tripped && !undoTripped ? (
                <div class="atlas-meter">
                  <div class="atlas-card-row">
                    <span class="small">7-day Inbox Dismiss Rate (75% auto-pause)</span>
                    <span class="spacer" />
                    <span class="small atlas-warn-line">
                      {Math.round(rc.dismiss_rate_pct)}% ({rc.dismiss_dismissed_7d}/{rc.dismiss_decided_7d}) — paused
                    </span>
                  </div>
                  <Meter frac={rc.dismiss_rate_pct / 75} level="over" />
                </div>
              ) : (
                <div class="atlas-meter">
                  <div class="atlas-card-row">
                    <span class="small">7-day Undo Rate (30% auto-pause)</span>
                    <span class="spacer" />
                    <span class={"small" + (undoTripped ? " atlas-warn-line" : " muted")}>{undoTripped ? `${undoPct}% — paused` : `${undoPct}% / 30%`}</span>
                  </div>
                  <Meter frac={worstUndo / 0.3} level={undoTripped ? "over" : undoPct >= 20 ? "warn" : "ok"} />
                </div>
              )}
              <div class="atlas-btn-row">
                <button type="button" class={"btn small" + (learningPaused ? "" : " primary")} disabled={learningPaused} onClick={() => void pauseLearning()}>
                  {learningPaused ? "Learning Paused (resume on Mac)" : "Pause Learning"}
                </button>
                <button type="button" class={"btn small" + (modsPaused ? "" : " primary")} disabled={modsPaused} onClick={() => void pauseMods()}>
                  {modsPaused ? "Mods Paused (resume on Mac)" : "Pause Mods"}
                </button>
              </div>
              <p class="muted small">A paired browser or phone can pause at once; resuming is at your Mac.</p>
            </div>

            {listsMsg ? <p class="small atlas-warn-line">{listsMsg}</p> : null}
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
              {checked !== null ? <span class={"atlas-tag" + (checked ? " warn" : "")}>{checked ? `${checked} OOB` : "Clean"}</span> : null}
              <span class="spacer" />
              <button type="button" class="btn small" onClick={() => void checkIntegrity()}>
                Check Integrity
              </button>
              <button type="button" class="btn small" disabled={ledgerLoading} onClick={() => void loadHistory()}>
                {ledgerLoading ? "Loading…" : "Refresh"}
              </button>
            </div>
            <div class="atlas-card atlas-filter-bar">
              <span class="muted small">Filter:</span>
              <div class="segmented" role="group" aria-label="Change log kind">
                {LEDGER_KINDS.map(([k, label]) => (
                  <button key={k} type="button" aria-pressed={kind === k ? "true" : "false"} class={kind === k ? "on" : ""} onClick={() => { setKind(k); void loadHistory(k); }}>
                    {label}
                  </button>
                ))}
              </div>
            </div>
            <p class="muted small">Undo since… (every change in the last hour, day or week) is done in Deckhand on your Mac; here, undo one change at a time.</p>
            {ledgerMsg ? <p class="small atlas-warn-line">{ledgerMsg}</p> : null}
            {changes.length === 0 && !ledgerLoading && !ledgerMsg ? (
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
