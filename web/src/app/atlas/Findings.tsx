// The phone can keep the Deck mounted under Atlas. Share the in-flight guard and invalidate
// both views on a finding action, while keeping each read and merge preview scoped to its view,
// link generation, and exact finding version (zero push notifications, max 1 card on Deck).
import { useEffect, useRef, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import type {
  AtlasWireCase,
  AtlasWireFinding,
  AtlasWireFindingsList,
  AtlasWireLoopFixResult,
  AtlasWireLoopMergeConfirm,
  AtlasWireLoopMergePreview,
} from "../atlas_wire.gen.ts";
import { EvidenceRefs } from "./InboxPanel.tsx";
import {
  findingContinueOnMacLine,
  findingDiff,
  findingLabels,
  findingMsDelta,
  findingReasonIsStale,
  findingShortSha,
  findingWindowText,
  getAtlasHarnessSession,
} from "./harness.ts";

const groups = [["put_off", "Put off"], ["dismissed", "Dismissed"], ["done", "Done"]] as const;
const words = (s: string) => s.replaceAll("_", " ");
const staleToast = "This finding changed since you looked. Refreshing…";

export function Findings({ deck = false, cases = [], refresh = 0 }: { deck?: boolean; cases?: AtlasWireCase[]; refresh?: number }) {
  const app = useApp();
  const { link } = app;
  const { serial, up } = link;
  const session = getAtlasHarnessSession(link, serial);
  const [read, setRead] = useState<{ data?: AtlasWireFindingsList; error?: string; serial: number; seq: number }>();
  const [open, setOpen] = useState<Record<string, boolean>>({});
  const [activePreview, setActivePreview] = useState<{
    findingId: string;
    v: number;
    serial: number;
    preview: AtlasWireLoopMergePreview;
  } | null>(null);
  const seq = useRef(0);
  const previewGen = useRef(0);
  const mounted = useRef(true);
  const [, redraw] = useState(0);

  const clearLocalPreview = () => {
    previewGen.current += 1;
    setActivePreview((cur) => (cur ? null : cur));
  };

  const disarmAllPreviews = () => {
    clearLocalPreview();
    for (const fn of session.disarm) fn();
  };

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      previewGen.current += 1;
    };
  }, []);

  useEffect(() => {
    const bump = () => redraw((n) => n + 1);
    session.disarm.add(clearLocalPreview);
    session.redraw.add(bump);
    return () => {
      session.disarm.delete(clearLocalPreview);
      session.redraw.delete(bump);
    };
  }, [session]);

  useEffect(() => {
    clearLocalPreview();
  }, [serial, up, deck, app.overlay.atlas, app.route.screen, app.route.session]);

  useEffect(() => {
    if (!up) return;
    const load = async () => {
      const n = ++seq.current;
      setRead(undefined);
      const r = await link.run({ type: "loop_findings_list", include_closed: !deck });
      if (!mounted.current || n !== seq.current || !link.up || link.serial !== serial) return;
      const data = r.data as AtlasWireFindingsList | undefined;
      if (r.ok) {
        setActivePreview((cur) => {
          if (!cur) return null;
          const found = Array.isArray(data?.findings)
            ? data!.findings.find((item) => item.id === cur.findingId && item.v === cur.v)
            : undefined;
          if (!found) {
            previewGen.current += 1;
            return null;
          }
          return cur;
        });
      }
      setRead({ serial, seq: n, data, error: r.ok ? "" : r.error || "Could not load findings" });
    };
    session.reload.add(load);
    void load();
    return () => {
      ++seq.current;
      session.reload.delete(load);
    };
  }, [session, up, deck, refresh]);

  if (!up || !read || read.serial !== serial) return null;
  if (read.error) return <p class="small atlas-warn-line atlas-wrap-text">{read.error}</p>;
  const rows = read.data?.findings;
  if (!Array.isArray(rows) || !rows.length) return null;
  const active = rows.filter((f) => f.group === "active");

  const reloadAll = () => {
    for (const load of session.reload) load();
  };

  const notifyPending = () => {
    for (const fn of [...session.redraw]) fn();
  };

  const clearPending = (id: string) => {
    session.pending.delete(id);
    notifyPending();
  };

  const guardStart = (f: AtlasWireFinding): boolean => {
    if (!link.up || link.serial !== serial || read.seq !== seq.current || session.pending.has(f.id)) return false;
    session.pending.add(f.id);
    notifyPending();
    return true;
  };

  const decide = async (f: AtlasWireFinding, kind: string, reason?: string, note?: string) => {
    if (!f.actions.includes(kind) || !guardStart(f)) return;
    disarmAllPreviews();
    const r = await link.run({ type: "loop_finding_decide", id: f.id, v: f.v, kind, ...(reason ? { reason, note } : {}) });
    clearPending(f.id);
    if (!link.up || link.serial !== serial) return;
    if (!r.ok) app.toast(findingReasonIsStale(r.error) ? staleToast : r.error || "Decision failed", true);
    reloadAll();
  };

  const runFix = async (f: AtlasWireFinding, action: "fix" | "revert" | "stop") => {
    if (!f.actions.includes(action) || !guardStart(f)) return;
    disarmAllPreviews();
    const r = await link.run({ type: "loop_finding_fix", id: f.id, v: f.v, action });
    clearPending(f.id);
    if (!link.up || link.serial !== serial) return;
    if (!r.ok) {
      app.toast(findingReasonIsStale(r.error) ? staleToast : r.error || `Could not ${action} finding`, true);
    } else {
      const res = r.data as AtlasWireLoopFixResult | undefined;
      if (action === "stop") app.toast("Stopped fix lane");
      else if (res?.phase === "failed") app.toast(res.blocker || `${action === "revert" ? "Revert" : "Fix"} failed`, true);
      else if (res?.pr_number) app.toast(`${action === "revert" ? "Revert" : "Fix"} opened PR #${res.pr_number}`);
      else app.toast(`${action === "revert" ? "Revert" : "Fix"} started`);
    }
    reloadAll();
  };

  const requestMergePreview = async (f: AtlasWireFinding): Promise<void> => {
    if (!f.actions.includes("merge_preview") || !guardStart(f)) return;
    disarmAllPreviews();
    const startGen = previewGen.current;
    const startSeq = seq.current;
    const r = await link.run({ type: "loop_finding_merge_preview", id: f.id, v: f.v });
    clearPending(f.id);
    if (!mounted.current || !link.up || link.serial !== serial) return;
    if (!r.ok) {
      const stale = findingReasonIsStale(r.error);
      app.toast(stale ? staleToast : r.error || "Could not preview merge", true);
      if (stale) reloadAll();
      return;
    }
    const pv = (r.data as AtlasWireLoopMergePreview | undefined) ?? null;
    if (!pv) return;
    if (pv.outcome !== "preview_ready" && findingReasonIsStale(pv.reason)) {
      disarmAllPreviews();
      app.toast(staleToast, true);
      reloadAll();
      return;
    }
    if (previewGen.current === startGen && seq.current === startSeq) {
      setActivePreview({ findingId: f.id, v: f.v, serial, preview: pv });
    }
  };

  const confirmMerge = async (f: AtlasWireFinding, mergeToken: string) => {
    if (!mergeToken || !guardStart(f)) return;
    disarmAllPreviews();
    const r = await link.run({ type: "loop_finding_merge_confirm", id: f.id, v: f.v, merge_token: mergeToken });
    clearPending(f.id);
    if (!link.up || link.serial !== serial) return;
    if (!r.ok) {
      app.toast(findingReasonIsStale(r.error) ? staleToast : r.error || "Could not confirm merge", true);
    } else {
      const res = r.data as AtlasWireLoopMergeConfirm | undefined;
      if (res?.ok) {
        const sha = findingShortSha(res.merged_sha);
        app.toast(sha ? `Merged (${sha})` : "Merged");
      } else if (res?.status !== "merged" && findingReasonIsStale(res?.reason)) {
        app.toast(staleToast, true);
      } else {
        app.toast(findingContinueOnMacLine(res?.reason || "merge could not be completed"), true);
      }
    }
    reloadAll();
  };

  const held = up && activePreview && activePreview.serial === serial ? activePreview : null;
  const card = (f: AtlasWireFinding) => (
    <FindingCard
      key={`${serial}:${f.id}:${f.v}`}
      f={f}
      activePreview={held && held.findingId === f.id && held.v === f.v ? held.preview : null}
      clearPreview={disarmAllPreviews}
      deck={deck}
      linked={cases.find((c) => c.case_id === f.case_id)}
      reasons={read.data?.reasons ?? []}
      busy={session.pending.has(f.id)}
      decide={decide}
      runFix={runFix}
      requestMergePreview={requestMergePreview}
      confirmMerge={confirmMerge}
    />
  );
  if (deck) {
    const first = active.find((f) => f.actions.length > 0) ?? active[0];
    return first ? <section class="deck-group"><h3 class="deck-title">Atlas finding</h3>{card(first)}</section> : null;
  }
  return (
    <section class="atlas-list">
      <strong>Findings</strong>
      {active.map(card)}
      {groups.map(([group, title]) => {
        const subset = rows.filter((f) => f.group === group);
        return subset.length ? (
          <div key={group} class="atlas-list">
            <div><button type="button" class="btn small" aria-expanded={!!open[group]}
              onClick={() => setOpen({ ...open, [group]: !open[group] })}>{title} ({subset.length})</button></div>
            {open[group] ? subset.map(card) : null}
          </div>
        ) : null;
      })}
    </section>
  );
}

function FindingCard({ f, activePreview, clearPreview, linked, deck, reasons, busy, decide, runFix, requestMergePreview, confirmMerge }: {
  f: AtlasWireFinding;
  activePreview: AtlasWireLoopMergePreview | null;
  clearPreview: () => void;
  linked?: AtlasWireCase;
  deck: boolean;
  reasons: string[];
  busy: boolean;
  decide: (f: AtlasWireFinding, kind: string, reason?: string, note?: string) => void;
  runFix: (f: AtlasWireFinding, action: "fix" | "revert" | "stop") => void;
  requestMergePreview: (f: AtlasWireFinding) => Promise<void>;
  confirmMerge: (f: AtlasWireFinding, mergeToken: string) => void;
}) {
  const [expanded, setExpanded] = useState(false);
  const [choosing, setChoosing] = useState(false);
  const [note, setNote] = useState("");

  const previewReady = Boolean(
    activePreview && !activePreview.continue_on_mac && activePreview.outcome === "preview_ready" && activePreview.merge_token,
  );
  const previewDiff = activePreview
    ? findingDiff({ url: activePreview.pr_url ?? "", number: activePreview.pr_number ?? 0 })
    : "";
  const t = f.target;

  const onAction = async (kind: string) => {
    if (kind === "not_this") {
      clearPreview();
      setChoosing(!choosing);
      return;
    }
    if (kind === "fix" || kind === "revert" || kind === "stop") {
      clearPreview();
      setChoosing(false);
      runFix(f, kind);
      return;
    }
    if (kind === "merge_preview") {
      setChoosing(false);
      await requestMergePreview(f);
      return;
    }
    clearPreview();
    decide(f, kind);
  };

  const onConfirmMerge = () => {
    if (!activePreview || !previewReady || !activePreview.merge_token) {
      clearPreview();
      return;
    }
    const token = activePreview.merge_token;
    clearPreview();
    confirmMerge(f, token);
  };

  return (
    <article class={"finding " + (deck ? "card" : "atlas-card")} data-finding={f.id}>
      <div class="atlas-card-row"><strong>{f.title}</strong><span class="atlas-tag">{words(f.status)}</span></div>
      <div class="small muted">{f.case_id || f.seed}{linked ? ` · ${linked.title}` : ""}</div>
      {f.lane_phase ? (
        <div class="small muted">
          Lane: {words(f.lane_phase)}{f.lane_branch ? ` · ${f.lane_branch}` : ""}
          {f.lane_blocker ? <div class="atlas-warn-line">Lane blocker: {f.lane_blocker}</div> : null}
          {f.lane_worktree ? <div>Worktree: {f.lane_worktree}</div> : null}
        </div>
      ) : null}
      {f.decision?.reason ? <div class="small">{words(f.decision.reason)} {f.decision.note}</div> : null}
      {expanded ? (
        <div class="atlas-prop-details small">
          {f.cause ? <div>Evidence: {f.cause}</div> : null}
          {linked?.evidence_refs?.length ? <EvidenceRefs refs={linked.evidence_refs} /> : null}
          <div>Target: {t.key} · Harness: {t.filters.harness || "all"} · Role: {t.filters.role || "all"} · Tools: {t.tools.join(", ") || "all"}</div>
          {f.repo ? <div>Repo: {f.repo}</div> : null}
          {f.change ? <div>Proposed change: {f.change}</div> : null}
          {f.attempts.map((a) => {
            const p = a.pr;
            const diff = findingDiff(p);
            const stages: string[] = [];
            if (a.merged_at > 0) stages.push("merged");
            if (a.live.installed_at) stages.push("installed");
            if (a.live.loaded_at) stages.push("loaded");
            if (a.live.exposed_at) stages.push("exposed");
            return (
              <div class="atlas-subrow" key={a.n}>
                <div>{a.revert ? "Revert" : "Attempt"} {a.n} · {a.end || "in progress"}</div>
                {p.number ? <div>PR #{p.number} · {p.size_known ? `+${p.additions} −${p.deletions}` : "size unknown"} · CI: {p.ci || "unknown"} · Review: {p.review || "unknown"}{" "}
                  {diff ? <a href={diff} rel="noopener noreferrer" target="_blank">View diff</a> : null}</div> : null}
                {(stages.length > 0 || a.live.at > 0) ? (
                  <div>
                    {stages.length > 0 ? `Stages: ${stages.join(" → ")}` : ""}
                    {stages.length > 0 && a.live.at > 0 ? " · " : ""}
                    {a.live.at > 0 ? `Live ${new Date(a.live.at * 1000).toLocaleDateString()} · ${a.live.how}` : ""}
                    {a.live.commit_sha ? ` · commit ${findingShortSha(a.live.commit_sha)}` : ""}
                    {a.live.runtime_id ? ` · runtime ${a.live.runtime_id}` : ""}
                  </div>
                ) : null}
                {a.outcome.repro_checked ? (
                  <div class={a.outcome.repro_passed ? "" : "atlas-warn-line"}>
                    Repro check: {a.outcome.repro_passed ? "passed" : "failed"}
                    {a.outcome.repro_at ? ` (${new Date(a.outcome.repro_at * 1000).toLocaleDateString()})` : ""}
                  </div>
                ) : null}
                {a.outcome.has_control && a.outcome.control_pre && a.outcome.frozen_at ? (
                  <div>Baseline: treated {findingWindowText(a.outcome.pre)} · control {findingWindowText(a.outcome.control_pre)}</div>
                ) : null}
                {a.outcome.verdicts.map((v) => (
                  <div key={v.at}>
                    <div>
                      {words(v.verdict)} · treated {findingWindowText(a.outcome.pre)} → {findingWindowText(v.post)}
                      {v.has_control && a.outcome.has_control && a.outcome.control_pre && v.control_post
                        ? ` · control ${findingWindowText(a.outcome.control_pre)} → ${findingWindowText(v.control_post)} · adj Δ ${(v.adjusted_delta_per_1k ?? 0) >= 0 ? "+" : ""}${(v.adjusted_delta_per_1k ?? 0).toFixed(1)}/1k`
                        : ""}
                      {v.why ? ` · ${v.why}` : ""}
                    </div>
                    {(v.agent_wait_ms_delta || v.owner_time_ms_delta) ? (
                      <div class="muted">
                        Agent wait: {findingMsDelta(v.agent_wait_ms_delta ?? 0)} · Owner wait: {findingMsDelta(v.owner_time_ms_delta ?? 0)}
                      </div>
                    ) : null}
                  </div>
                ))}
              </div>
            );
          })}
          {f.merge_ready_reason ? <div class="atlas-warn-line">Merge blocked: {f.merge_ready_reason}</div> : null}
        </div>
      ) : null}
      <div class="atlas-btn-row">
        <button type="button" class="btn small" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>{expanded ? "Hide details" : "Details"}</button>
        {f.actions.map((kind) => {
          const label = findingLabels.get(kind);
          if (!label || (kind === "not_this" && !reasons.length)) return null;
          return <button key={kind} type="button" class="btn small" disabled={busy}
            onClick={() => void onAction(kind)}>{kind === "not_this" && choosing ? "Cancel" : label}</button>;
        })}
      </div>
      {activePreview ? (
        <div class="atlas-prop-details small" data-merge-preview={f.id}>
          {(activePreview.pr_number ?? 0) > 0 ? (
            <div>
              <strong>{activePreview.revert ? "Review Revert" : "Review"} PR #{activePreview.pr_number}</strong>
              {activePreview.repo ? ` · ${activePreview.repo}` : f.repo ? ` · ${f.repo}` : ""}
              {" "}
              {previewDiff ? <a href={previewDiff} rel="noopener noreferrer" target="_blank">View diff</a> : null}
            </div>
          ) : null}
          {(activePreview.base_sha || activePreview.head_sha) ? (
            <div>
              Base: {activePreview.base_ref || "base"} ({findingShortSha(activePreview.base_sha)}) · Head: {findingShortSha(activePreview.head_sha)}
            </div>
          ) : null}
          {(activePreview.pr_number ?? 0) > 0 ? (
            <div>
              +{activePreview.additions ?? 0} −{activePreview.deletions ?? 0}
              {activePreview.files?.length ? ` · ${activePreview.files.length} file(s)` : ""}
              {" · "}CI: {activePreview.ci_state || "unknown"} · Review: {activePreview.review_decision || "unknown"}
            </div>
          ) : null}
          {activePreview.revert && activePreview.reverts_sha ? (
            <div>Reverts commit {findingShortSha(activePreview.reverts_sha)}</div>
          ) : null}
          {previewReady ? (
            <div class="atlas-btn-row">
              <button type="button" class="btn small" disabled={busy} onClick={onConfirmMerge}>Confirm merge</button>
              <button type="button" class="btn small" onClick={clearPreview}>Cancel</button>
            </div>
          ) : (
            <div>
              <div class="atlas-warn-line">{findingContinueOnMacLine(activePreview.reason)}</div>
              <div class="atlas-btn-row">
                <button type="button" class="btn small" onClick={clearPreview}>Cancel</button>
              </div>
            </div>
          )}
        </div>
      ) : null}
      {choosing ? (
        <div class="atlas-prop-details small">
          <input class="field" aria-label="Optional note" placeholder="Optional note" value={note} onInput={(e) => setNote(e.currentTarget.value)} />
          Choose a reason to dismiss:
          <div class="atlas-btn-row">
            {reasons.map((reason) => <button key={reason} type="button" class="btn small" disabled={busy} onClick={() => decide(f, "not_this", reason, note)}>{words(reason)}</button>)}
          </div>
        </div>
      ) : null}
    </article>
  );
}
