// Atlas › Inbox: the pending proposals (proposal_list, atlas_overview), read-only in a browser.

import { useEffect, useRef, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import {
  type ProposalItem,
  type ProposalListData,
  type AtlasOverviewData,
  relTs,
  scopeLabel,
  proposalRareBadge,
  proposalIsLoaded,
  proposalTitle,
  proposalDeliveryFallback,
  warnLine,
} from "./shared.ts";

export function AtlasInboxPanel({ phone, onWaitingChange }: { phone?: boolean; onWaitingChange?: (n: number) => void }) {
  const app = useApp();
  const { store } = app;
  const [proposals, setProposals] = useState<ProposalItem[]>([]);
  const [propLoading, setPropLoading] = useState(false);
  const [propMsg, setPropMsg] = useState("");
  const [overview, setOverview] = useState<AtlasOverviewData | null>(null);
  const [expandedPropId, setExpandedPropId] = useState<string | null>(null);
  const seqRef = useRef(0);

  const loadProposals = async () => {
    const seq = ++seqRef.current;
    setPropLoading(true);
    const [r, ov] = await Promise.all([
      app.run({ type: "proposal_list", brief: true }),
      app.run({ type: "atlas_overview" }),
    ]);
    if (seq !== seqRef.current) return;
    setPropLoading(false);
    if (!r.ok) {
      setPropMsg(r.error || "Could not load Inbox suggestions");
      return;
    }
    const data = (r.data || {}) as ProposalListData;
    const nextProposals = Array.isArray(data.proposals) ? data.proposals : [];
    setProposals(nextProposals);
    setPropMsg("");
    if (ov.ok && ov.data) {
      const ovData = ov.data as AtlasOverviewData;
      setOverview(ovData);
      const waiting = ovData.total_pending !== undefined ? Number(ovData.total_pending) : nextProposals.length;
      onWaitingChange?.(waiting);
    } else {
      onWaitingChange?.(nextProposals.length);
    }
  };

  useEffect(() => {
    void loadProposals();
  }, []);

  const atlasLearns = !!store.settings.atlas_learns;
  const inboxWaiting = overview?.total_pending !== undefined ? Number(overview.total_pending) : proposals.length;
  const pendingRulesCount = Number(overview?.pending_rules ?? 0);
  const pendingModsCount = Number(overview?.pending_mods ?? 0);
  const sessionsReviewed24h = Number(overview?.review_budget?.sessions_24h ?? 0);

  return (
          <div class="atlas-panel-scroll">
            <div class="atlas-panel-bar">
              <h3>Inbox</h3>
              {inboxWaiting > 0 ? <span class="atlas-tag warn">{inboxWaiting} waiting</span> : null}
              <span class="spacer" />
              <button type="button" class="btn small" disabled={propLoading} onClick={() => void loadProposals()}>
                {propLoading ? "Loading…" : "Refresh"}
              </button>
            </div>
            <p class="muted small">
              {phone
                ? "Read-only on phone — approve in Deckhand on your Mac (click Take Back there while this phone holds the view)."
                : "Review and approve on your Mac (click Take Back there if this browser holds the view)."}
            </p>
            {propMsg ? <p class="muted small">{propMsg}</p> : null}
            {proposals.length === 0 && !propLoading ? (
              <div class="atlas-card">
                {pendingRulesCount > 0 ? (
                  <>
                    <strong>
                      {pendingRulesCount} rule {pendingRulesCount === 1 ? "suggestion" : "suggestions"} waiting on your Mac
                    </strong>
                    <p class="muted small">Open Atlas → Inbox on your Mac to review pending project rule suggestions.</p>
                  </>
                ) : pendingModsCount > 0 ? (
                  <>
                    <strong>
                      {pendingModsCount} mod {pendingModsCount === 1 ? "approval" : "approvals"} waiting on your Mac
                    </strong>
                    <p class="muted small">Open Atlas → Inbox or Settings → Extensions &amp; Mods on your Mac to review pending Lua mod approvals.</p>
                  </>
                ) : !atlasLearns ? (
                  <>
                    <strong>Atlas learns is off</strong>
                    <p class="muted small">
                      When turned on at your Mac, Deckhand watches your pi, Claude Code, and Codex sessions locally and sends a redacted summary to your chosen review model after a session ends. Nothing changes without your approval at your Mac (unless you set a Safety Dial to Free), and every change has one-click Undo.
                    </p>
                  </>
                ) : (
                  <>
                    <strong>
                      {sessionsReviewed24h > 0
                        ? `Reviewed ${sessionsReviewed24h} ${sessionsReviewed24h === 1 ? "session" : "sessions"} today · nothing waiting`
                        : "Nothing waiting for review."}
                    </strong>
                    <p class="muted small">Suggestions for memory notes, skills, and pi safety checks will appear here for your approval.</p>
                  </>
                )}
              </div>
            ) : (
              <div class="atlas-list">
                {proposals.map((p) => {
                  const title = proposalTitle(p);
                  const rareBadge = proposalRareBadge(p);
                  const isSkillPatch = p.kind === "skill" && !!p.skill_op;
                  const seen = Number(p.seen_sessions ?? 1);
                  const whyLine = seen > 1 ? (p.why ? `${p.why} · came up in ${seen} sessions` : `Came up in ${seen} sessions`) : p.why || "";
                  const delivery = proposalDeliveryFallback(p);
                  const hasWarn = !!(p.conflict_note || p.similar_to || p.target_locked || p.skill_locked || p.stale || p.patch_error);
                  const open = expandedPropId === p.id;
                  const targetFile = p.target_file || (p.kind === "policy" ? "pi policy" : "");
                  const isLoaded = p.kind === "memory" && proposalIsLoaded(p);
                  const previewLines = isSkillPatch && Array.isArray(p.patch_diff) && p.patch_diff.length > 0
                    ? p.patch_diff
                    : (p.preview || "").split("\n").filter((ln) => ln.length > 0);
                  return (
                    <div key={p.id} class={"atlas-card" + (hasWarn ? " warn" : "")}>
                      <div class="atlas-card-row">
                        {p.is_pattern ? <span class="atlas-tag">Pattern</span> : null}
                        {rareBadge ? <span class={"atlas-tag" + (p.kind === "policy" ? " warn" : "")}>{rareBadge}</span> : null}
                        <strong class="atlas-card-title">{title}</strong>
                        <span class="spacer" />
                        {p.created_ts ? <span class="muted small">{relTs(p.created_ts)}</span> : null}
                      </div>
                      {whyLine ? <div class="small muted">{whyLine}</div> : null}
                      {delivery ? <div class="small">{delivery}</div> : null}
                      {isSkillPatch && p.skill_created_by === "user" ? (
                        <div class="small atlas-warn-line">You wrote this skill</div>
                      ) : null}
                      {isSkillPatch && p.stale && !p.skill_locked && !p.patch_error ? (
                        <div class="small atlas-warn-line">Skill updated since proposed — showing fresh diff against current body.</div>
                      ) : null}
                      {!open && p.conflict_note ? (
                        <div class="small atlas-warn-line">{warnLine(p.conflict_note)}</div>
                      ) : !open && p.similar_to ? (
                        <div class="small atlas-warn-line">{warnLine(p.similar_to)}</div>
                      ) : !open && isLoaded && p.supersedes_id && targetFile ? (
                        <div class="small muted">Replaces an existing note in {targetFile}</div>
                      ) : null}
                      <div class="atlas-card-row">
                        <span class="muted small">{phone ? "Approve on your Mac (Take Back first)" : "Review and approve on your Mac"}</span>
                        <span class="spacer" />
                        <button
                          type="button"
                          class="btn small"
                          aria-expanded={open ? "true" : "false"}
                          onClick={() => setExpandedPropId(open ? null : p.id)}
                        >
                          {open ? "Hide details" : "Details"}
                        </button>
                      </div>
                      {open ? (
                        <div class="atlas-prop-details">
                          {targetFile ? (
                            <div class="small muted">
                              {p.kind === "memory"
                                ? isLoaded && p.supersedes_id
                                  ? `Text replacing note in ${targetFile}:`
                                  : isLoaded
                                    ? `Text added to ${targetFile}:`
                                    : `Text added to ${targetFile} (only shown when relevant):`
                                : p.kind === "skill"
                                  ? isSkillPatch
                                    ? `Additive edit to ${targetFile}:`
                                    : `Draft skill added to ${targetFile}:`
                                  : "Safety check added for pi:"}
                            </div>
                          ) : null}
                          {p.capacity_note ? (
                            <div class={"small " + (p.capacity_note.includes("is full") ? "atlas-warn-line" : "muted")}>{p.capacity_note}</div>
                          ) : null}
                          {previewLines.length > 0 ? (
                            <pre class="atlas-diff-box">
                              {previewLines.map((ln, ix) => (
                                <div key={ix} class={ln.startsWith("+ ") ? "atlas-diff-add" : ln.startsWith("- ") ? "atlas-diff-del" : ""}>
                                  {ln}
                                </div>
                              ))}
                            </pre>
                          ) : null}
                          {p.kind === "policy" ? (
                            <div class="muted small">Past sessions: {p.check_summary || "Not enough recent sessions to check yet."}</div>
                          ) : null}
                          <div class="muted small">Starts with each agent's next session. Undo in Activity &amp; Audit.</div>
                          {p.kind === "memory" ? (
                            <div class="muted small">
                              When agents see it: {isLoaded ? "Every session" : "Only when relevant"} · Where: {scopeLabel(p.scope_projects, p.scope_harnesses, p.scope_models, false)}
                            </div>
                          ) : (
                            <div class="muted small">Where: {scopeLabel(p.scope_projects, p.scope_harnesses, p.scope_models, p.kind === "policy")}</div>
                          )}
                          {p.conflict_note ? (
                            <div class="small atlas-warn-line">{warnLine(p.conflict_note)}</div>
                          ) : null}
                          {p.similar_to ? (
                            <div class="small atlas-warn-line">{warnLine(p.similar_to)}</div>
                          ) : null}
                        </div>
                      ) : null}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
  );
}
