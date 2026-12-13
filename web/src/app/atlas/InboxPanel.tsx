// Atlas › Inbox: the pending proposals (proposal_list, atlas_overview), read-only in a browser.
// One card shape for active kinds (fix_brief, policy, customization) and persisted retired legacy
// cards (dismiss-only): kind · target · "N min across M sessions (K repos)" · age, then the cause
// or why, the kind's own body, the evidence refs (copyable text) and "Watching: …".
// Approve and Dismiss are at the Mac.

import { useEffect, useRef, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import type { AtlasWireCase } from "../atlas_wire.gen.ts";
import {
  type ProposalItem,
  type ProposalListData,
  type AtlasOverviewData,
  relTs,
  scopeLabel,
  proposalTitle,
  proposalDeliveryFallback,
  warnLine,
} from "./shared.ts";
import { atlasOverview, useAtlasOverview } from "./overview.ts";
import {
  FIX_BRIEF_APPROVE,
  MAC_APPROVE,
  MAC_DISMISS,
  MAC_FIX_SESSION,
  PROPOSAL_RETIRED,
  UNVERIFIED_INBOX,
  isRetiredProposalKind,
  proposalCost,
  evidenceRefs,
  proposalKindLabel,
  proposalTarget,
  verifyingHeadline,
  verifyingWhen,
} from "./harness.ts";

export function AtlasInboxPanel({ phone, onWaitingChange, target }: {
  phone?: boolean;
  onWaitingChange?: (n: number) => void;
  target?: AtlasWireCase;
}) {
  const app = useApp();
  const { store } = app;
  const [proposals, setProposals] = useState<ProposalItem[]>([]);
  const [propLoading, setPropLoading] = useState(!!target);
  const [propMsg, setPropMsg] = useState("");
  const shared = useAtlasOverview(app);
  const overview: AtlasOverviewData | null = shared.ov;
  const ovErr = shared.err;
  const [expandedPropId, setExpandedPropId] = useState<string | null>(target?.linked_proposal_id ?? null);
  const seqRef = useRef(0);

  const loadProposals = async () => {
    const seq = ++seqRef.current;
    setPropLoading(true);
    const loader = atlasOverview(app);
    const gen = loader.state.undoGen;
    const serial = app.link.serial;
    const [r] = await Promise.all([app.link.run({ type: "proposal_list", brief: true }), target ? undefined : loader.load()]);
    if (seq !== seqRef.current) return;
    setPropLoading(false);
    if (target && (!app.link.up || app.link.serial !== serial || loader.state.undoGen !== gen || r.pending)) return;
    if (!r.ok) {
      setProposals([]); // never the last list under a failed read
      setPropMsg(r.error || "Could not load Inbox suggestions");
      return;
    }
    const data = (r.data || {}) as ProposalListData;
    const nextProposals = Array.isArray(data.proposals) ? data.proposals : [];
    setProposals(nextProposals);
    setPropMsg("");
    // The overview we awaited may have been superseded by Undo on another tab.
    if (gen === loader.state.undoGen) onWaitingChange?.(Number(loader.state.ov?.total_pending ?? nextProposals.length));
  };

  useEffect(() => {
    void loadProposals();
  }, []);

  // A Case link needs the live join. A pending row can retain case_id after its Case is gone.
  if (target) {
    const matches = proposals.filter((p) => p.id === target.linked_proposal_id);
    const p = matches[0];
    const linked = matches.length === 1 && p.case_id === target.case_id &&
      p.case?.case_id === target.case_id && p.case.status === "change_ready" && p.case.links_proposal === true;
    return (
      <div class="atlas-prop-details">
        <div class="small atlas-mac-note">Inbox · Read-only here. Approve or dismiss in Deckhand on your Mac.</div>
        {propLoading ? <span role="status">Checking Inbox…</span> : linked ? (
          <InboxCard p={p} phone={phone} open={expandedPropId === p.id} toggle={() => setExpandedPropId(expandedPropId === p.id ? null : p.id)} />
        ) : (
          <div role="status" class="small atlas-warn-line atlas-wrap-text">
            {propMsg || "This proposal is no longer available for this Case. Refresh Cases to check again."}
          </div>
        )}
      </div>
    );
  }

  const atlasLearns = !!store.settings.atlas_learns;
  const inboxWaiting = overview?.total_pending !== undefined ? Number(overview.total_pending) : proposals.length;
  const pendingModsCount = Number(overview?.pending_mods ?? 0);
  const sessionsReviewed24h = Number(overview?.review_budget?.sessions_24h ?? 0);
  const verifying = Array.isArray(overview?.verifying) ? overview!.verifying : [];

  return (
    <div class="atlas-panel-scroll">
      <div class="atlas-panel-bar">
        <h3>Inbox</h3>
        {inboxWaiting > 0 ? <span class="atlas-tag warn">{inboxWaiting} waiting</span> : null}
        <span class="spacer" />
        <button
          type="button"
          class="btn small"
          disabled={propLoading}
          onClick={() => void loadProposals()}
        >
          {propLoading ? "Loading…" : "Refresh"}
        </button>
      </div>
      <p class="muted small">
        {phone
          ? "Read-only on phone — approve in Deckhand on your Mac (click Take Back there while this phone holds the view)."
          : "Review and approve on your Mac (click Take Back there if this browser holds the view)."}
      </p>
      {propMsg ? <p class="small atlas-warn-line atlas-wrap-text">{propMsg}</p> : null}
      {ovErr && !shared.pinned ? <p class="small atlas-warn-line atlas-wrap-text">Atlas's status: {ovErr}</p> : null}
      {propMsg || (ovErr && proposals.length === 0) ? null : proposals.length === 0 && !propLoading ? (
        <div class="atlas-card atlas-empty-card">
          {pendingModsCount > 0 ? (
            <>
              <strong>
                {pendingModsCount} mod {pendingModsCount === 1 ? "approval" : "approvals"} waiting on your Mac
              </strong>
              <p class="muted small">Open Atlas → Inbox or Settings → Extensions &amp; Mods on your Mac to review pending Lua mod approvals.</p>
            </>
          ) : !atlasLearns && !verifying.length ? (
            <>
              <strong>Atlas learns is off</strong>
              <p class="muted small">
                When turned on at your Mac, Deckhand watches your pi, Claude Code, and Codex sessions locally and sends a redacted summary to your chosen review model after a session ends. Nothing changes without your approval at your Mac (unless you set a Safety Dial to Free), and every change has one-click Undo.
              </p>
            </>
          ) : (
            <>
              <strong>{verifyingHeadline(verifying)}</strong>
              {verifying.length ? (
                <ul class="atlas-verify-list">
                  {verifying.map((v) => (
                    <li key={v.case_id} class="small atlas-wrap-text">
                      {v.title || v.case_id} <span class="muted">· {verifyingWhen(v)}</span>
                    </li>
                  ))}
                </ul>
              ) : null}
              <p class="muted small">
                {sessionsReviewed24h > 0 ? `Reviewed ${sessionsReviewed24h} ${sessionsReviewed24h === 1 ? "session" : "sessions"} today. ` : ""}
                Suggestions and fixes that need you will appear here.
              </p>
            </>
          )}
        </div>
      ) : (
        <div class="atlas-list">
          {proposals.map((p) => (
            <InboxCard key={p.id} p={p} phone={phone} open={expandedPropId === p.id} toggle={() => setExpandedPropId(expandedPropId === p.id ? null : p.id)} />
          ))}
        </div>
      )}
    </div>
  );
}

function InboxCard({ p, phone, open: expanded, toggle }: { p: ProposalItem; phone?: boolean; open: boolean; toggle: () => void }) {
  const retired = isRetiredProposalKind(p.kind);
  const isFixBrief = p.kind === "fix_brief";
  const hasDetails = !retired && !isFixBrief;
  const open = expanded && hasDetails;
  const pl = p.payload ?? {};
  const title = proposalTitle(p);
  const target = proposalTarget(p);
  const reach = proposalCost(p);
  const conflict = p.conflict_note || "";
  const whyLine = p.why && p.why !== title ? p.why : "";
  const cause = isFixBrief ? pl.fix_cause || "" : "";
  const delivery = retired
    ? p.delivery || PROPOSAL_RETIRED
    : isFixBrief
      ? p.delivery || FIX_BRIEF_APPROVE
      : proposalDeliveryFallback(p);
  const fixSessionHere = isFixBrief && !!pl.fix_core_stamped && !pl.fix_unverified_source;
  const unverified = isFixBrief && !!p.case?.unverified_source;
  const hasWarn = !retired && !!(p.conflict_note || p.similar_to || p.target_locked || p.stale);
  const targetFile = p.target_file || (p.kind === "policy" ? "runtime policy" : "");
  const previewLines = (p.preview || "").split("\n").filter((ln) => ln.length > 0);
  const refs = evidenceRefs(p);
  const watching = p.case?.watching || "";
  return (
    <div class={"atlas-card" + (hasWarn ? " warn" : "")} data-kind={p.kind}>
      <div class="atlas-card-row">
        {p.is_pattern ? <span class="atlas-tag">Pattern</span> : null}
        <span class={"atlas-tag" + (p.kind === "policy" ? " warn" : "")}>{proposalKindLabel(p)}</span>
        {target ? <span class="small atlas-wrap-text atlas-card-target">{target}</span> : null}
        {reach ? <span class="muted small">· {reach}</span> : null}
        <span class="spacer" />
        {p.created_ts ? <span class="muted small">{relTs(p.created_ts)}</span> : null}
      </div>
      <strong class="atlas-card-title">{title}</strong>
      {cause ? <div class="small atlas-wrap-text">Cause: {cause}</div> : whyLine ? <div class="small muted atlas-wrap-text">{whyLine}</div> : null}
      {delivery ? <div class="small atlas-wrap-text">{delivery}</div> : null}
      {unverified ? <div class="small atlas-warn-line atlas-wrap-text">{UNVERIFIED_INBOX}</div> : null}
      {isFixBrief && pl.fix_suggested_data ? (
        <>
          <div class="small muted">Suggested fix (from the investigation, not verified):</div>
          <pre class="atlas-diff-box">{pl.fix_suggested_data}</pre>
        </>
      ) : null}
      {!retired && !open && conflict ? (
        <div class="small atlas-warn-line atlas-wrap-text">{warnLine(conflict)}</div>
      ) : !retired && !open && p.similar_to ? (
        <div class="small atlas-warn-line">{warnLine(p.similar_to)}</div>
      ) : null}
      {refs.length ? <EvidenceRefs refs={refs} /> : null}
      {watching ? <div class="small muted atlas-wrap-text">Watching: {watching}</div> : null}
      <div class="atlas-card-row">
        <span class="small atlas-mac-note">{phone ? `${retired ? MAC_DISMISS : MAC_APPROVE} (Take Back first)` : retired ? MAC_DISMISS : MAC_APPROVE}</span>
        {fixSessionHere ? <span class="small atlas-mac-note">· {MAC_FIX_SESSION}</span> : null}
        <span class="spacer" />
        {hasDetails ? (
          <button type="button" class="btn small" aria-expanded={open ? "true" : "false"} onClick={toggle}>
            {open ? "Hide details" : "Details"}
          </button>
        ) : null}
      </div>
      {open ? (
        <div class="atlas-prop-details">
          {targetFile ? (
            <div class="small muted">
              {p.kind === "customization" ? `Customization change (${targetFile}):` : "Safety check added for pi:"}
            </div>
          ) : null}
          {previewLines.length > 0 ? <DiffBox lines={previewLines} /> : null}
          {p.kind === "policy" ? <div class="muted small">Past sessions: {p.check_summary || "Not enough recent sessions to check yet."}</div> : null}
          <div class="muted small">Starts with each agent's next session. Undo in Activity &amp; Audit.</div>
          <div class="muted small">Where: {scopeLabel(p.scope_projects, p.scope_harnesses, p.scope_models, p.kind === "policy")}</div>
          {conflict ? <div class="small atlas-warn-line">{warnLine(conflict)}</div> : null}
          {p.similar_to ? <div class="small atlas-warn-line">{warnLine(p.similar_to)}</div> : null}
        </div>
      ) : null}
    </div>
  );
}

function DiffBox({ lines }: { lines: string[] }) {
  return (
    <pre class="atlas-diff-box">
      {lines.map((ln, ix) => (
        <div key={ix} class={ln.startsWith("+ ") ? "atlas-diff-add" : ln.startsWith("- ") ? "atlas-diff-del" : ""}>
          {ln}
        </div>
      ))}
    </pre>
  );
}

// sess_<16hex>#turn refs, as text to copy (a tap or click selects the whole ref).
export function EvidenceRefs({ refs }: { refs: string[] }) {
  return (
    <div class="small atlas-refs">
      <span class="muted">Evidence:</span>
      {refs.map((r) => (
        <code key={r} class="atlas-ref">
          {r}
        </code>
      ))}
    </div>
  );
}
