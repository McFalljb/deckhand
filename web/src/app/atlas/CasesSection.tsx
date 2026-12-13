// Atlas › Insights & Problems › Cases (one atlas_cases_list {include_muted}, split here into the
// main list, "Muted (N)" and "Closed (N)": harness.ts caseSection), as a browser may see it. Each Case shows its tier, source, status, reach, cause, last finding, evidence
// refs and what it watches. A browser may:
//   - View in Inbox (the linked proposal of a change-ready Case, read-only);
//   - Draft Issue (atlas_case_issue_draft, a Deckhand-targeted Case only): the title and body with
//     Copy (never posted);
//   - Preview Fix Session (atlas_fix_session_preview, a core-stamped Case only; any other says
//     "Unverified source"): the full pre-filled prompt and the projects it can open in;
//   - Problem details (a detector Case): its atlas_problems row, matched by key.
// Investigate, Mute 30d, Unmute and Open Fix Session are this Mac's user's only: a note, no button.
// The list loads with link.run (an inline error, no toast; a failed load clears the rows, and every
// load shuts any open preview or draft); a button's read uses app.run, which toasts a failure itself
// (and the panel stays shut). Refresh also has the pinned strip read again.

import { useEffect, useRef, useState } from "preact/hooks";
import { Findings } from "./Findings.tsx";
import { useApp } from "../ctx.ts";
import type {
  AtlasWireCase,
  AtlasWireCaseIssueDraft,
  AtlasWireCasesList,
  AtlasWireFixSessionPreview,
  AtlasWireProblem,
  AtlasWireProblems,
} from "../atlas_wire.gen.ts";
import { fmtMs, relTs, stripFence } from "./shared.ts";
import { AtlasInboxPanel, EvidenceRefs } from "./InboxPanel.tsx";
import { atlasOverview, useAtlasOverview } from "./overview.ts";
import {
  MAC_FIX_OPEN,
  MAC_UNMUTE,
  MUTE_AUTO_LIFT,
  NOT_IN_TOP_ROWS,
  NO_PROBLEM_ROWS,
  UNVERIFIED_SOURCE,
  caseCanDraftIssue,
  caseCanPreviewFix,
  caseDetector,
  caseMacNote,
  caseSection,
  caseStatusChip,
  closedStatusLabel,
  caseWatching,
  muteEndsLine,
  problemMatchesCase,
  reachLine,
  sourceLabel,
  tierLabel,
} from "./harness.ts";

export function CasesSection() {
  const app = useApp();
  const { undoGen } = useAtlasOverview(app);
  const [read, setRead] = useState<{ data: AtlasWireCasesList; gen: number; serial: number }>();
  // Hide pre-Undo rows in the very first render, before the reload effect runs.
  const data = read?.gen === undoGen ? read.data : null;
  const [linked, setLinked] = useState<AtlasWireCase>();
  const [loading, setLoading] = useState(false);
  const [err, setErr] = useState("");
  const [mutedOpen, setMutedOpen] = useState(false);
  const [closedOpen, setClosedOpen] = useState(false);
  const [refresh, setRefresh] = useState(0);
  const [loads, setLoads] = useState(0); // a Case card's key part: a reload shuts its open panel
  const seq = useRef(0);

  const load = async () => {
    const n = ++seq.current;
    const gen = atlasOverview(app).state.undoGen;
    const serial = app.link.serial;
    setLinked(undefined);
    setLoading(true);
    setLoads((x) => x + 1);
    const r = await app.link.run({ type: "atlas_cases_list", include_muted: true });
    if (n !== seq.current || gen !== atlasOverview(app).state.undoGen) return;
    setLoading(false);
    if (!r.ok) {
      setRead(undefined); // never the last list's rows under a failed read
      setErr(r.error || "Could not load Cases");
      return;
    }
    setErr("");
    setRead({ data: (r.data || {}) as AtlasWireCasesList, gen, serial });
  };
  useEffect(() => {
    void load();
  }, [undoGen]);

  // The same Inbox card in either browser view. Keep the Case, any draft, and the toggle mounted.
  const viewProposal = (c: AtlasWireCase) => {
    if (!read || !app.link.up || read.serial !== app.link.serial || c.status !== "change_ready" || !c.case_id || !c.linked_proposal_id) return null;
    const shown = linked === c;
    return (
      <div>
        <button type="button" class="btn small" disabled={loading} aria-expanded={shown ? "true" : "false"}
          onClick={() => {
            if (app.link.up && read.serial === app.link.serial && read.gen === atlasOverview(app).state.undoGen) setLinked(shown ? undefined : c);
          }}
        >
          {shown ? "Hide proposal" : "View in Inbox"}
        </button>
        {shown ? <AtlasInboxPanel phone={app.phone} target={c} /> : null}
      </div>
    );
  };
  const all = Array.isArray(data?.cases) ? data!.cases : [];
  const verifying = Array.isArray(data?.verifying) ? data!.verifying : [];
  const open = all.filter((c) => caseSection(c) === "main");
  const muted = all.filter((c) => caseSection(c) === "muted");
  const closed = all.filter((c) => caseSection(c) === "closed");
  return (
    <>
      <div class="atlas-panel-bar">
        <h3>Cases</h3>
        {open.length > 0 ? <span class="atlas-tag warn">{open.length}</span> : null}
        <span class="spacer" />
        <button
          type="button"
          class="btn small"
          disabled={loading}
          onClick={() => {
            setRefresh((n) => n + 1);
            void atlasOverview(app).load(); // the pinned strip too
            void load();
          }}
        >
          {loading ? "Loading…" : "Refresh"}
        </button>
      </div>
      <p class="muted small">Problems Deckhand keeps seeing, most serious first. Nothing changes until you approve it.</p>
      <p class="muted small">Draft Issue and the Fix Session preview work here. Investigate, Mute, Unmute and opening a Fix Session are at your Mac.</p>
      <Findings cases={read?.serial === app.link.serial ? all : []} refresh={refresh} />
      {err ? <p class="small atlas-warn-line atlas-wrap-text">{err}</p> : null}
      {!err && !loading && data && open.length === 0 ? (
        <p class="muted small atlas-empty-card">Nothing open. Deckhand opens a Case when a problem keeps coming back.</p>
      ) : null}
      {open.length ? (
        <div class="atlas-list">
          {open.map((c) => (
            <CaseCard key={`${c.case_id}:${loads}`} c={c} chip={caseStatusChip(c, verifying)}>
              {viewProposal(c)}
            </CaseCard>
          ))}
        </div>
      ) : null}
      {muted.length > 0 ? (
        <div class="atlas-card">
          <div class="atlas-card-row">
            <button type="button" class="btn small" aria-expanded={mutedOpen ? "true" : "false"} onClick={() => setMutedOpen(!mutedOpen)}>
              Muted ({muted.length})
            </button>
            <span class="small atlas-mac-note">{MAC_UNMUTE}</span>
          </div>
          {mutedOpen
            ? muted.map((c) => (
                <div key={c.case_id} class="atlas-subrow" data-case={c.case_id}>
                  <div class="atlas-card-row">
                    <span class="atlas-tag">{tierLabel(c.severity_tier)}</span>
                    <strong class="small atlas-wrap-text">{c.title || c.case_id}</strong>
                    <span class="spacer" />
                    <span class="muted small">{muteEndsLine(c)}</span>
                  </div>
                  {c.mute_reason ? <div class="small muted atlas-wrap-text">Reason: {c.mute_reason}</div> : null}
                  <div class="small muted">{MUTE_AUTO_LIFT}</div>
                  {viewProposal(c)}
                </div>
              ))
            : null}
        </div>
      ) : null}
      {closed.length > 0 ? (
        <div class="atlas-card">
          <div class="atlas-card-row">
            <button type="button" class="btn small" aria-expanded={closedOpen ? "true" : "false"} onClick={() => setClosedOpen(!closedOpen)}>
              Closed ({closed.length})
            </button>
          </div>
          {closedOpen
            ? closed.map((c) => (
                <div key={c.case_id} class="atlas-subrow" data-case={c.case_id}>
                  <div class="atlas-card-row">
                    <span class="atlas-tag plain">{closedStatusLabel(c)}</span>
                    <strong class="small atlas-wrap-text">{c.title || c.case_id}</strong>
                  </div>
                  {c.status === "verified" && c.verified_summary ? <div class="small muted atlas-wrap-text">{c.verified_summary}</div> : null}
                </div>
              ))
            : null}
        </div>
      ) : null}
    </>
  );
}

type Panel = "" | "issue" | "fix" | "problems";

function CaseCard({ c, chip, children }: { c: AtlasWireCase; chip: string; children: preact.ComponentChildren }) {
  const app = useApp();
  const [panel, setPanel] = useState<Panel>("");
  const [busy, setBusy] = useState<Panel>("");
  const [issue, setIssue] = useState<AtlasWireCaseIssueDraft | null>(null);
  const [fix, setFix] = useState<AtlasWireFixSessionPreview | null>(null);
  const [rows, setRows] = useState<AtlasWireProblem[]>([]);
  const [rowsSeen, setRowsSeen] = useState(0); // the detector's rows the read returned, this Case's or not
  const det = caseDetector(c);
  const reach = reachLine(c);
  const watching = caseWatching(c);
  const refs = Array.isArray(c.evidence_refs) ? c.evidence_refs : [];

  // Each panel's read runs when it opens (fresh each time); a failure toasts (app.run) and it stays shut.
  const toggle = async (which: Panel, cmd: object, take: (data: any) => void) => {
    if (panel === which) return setPanel("");
    setBusy(which);
    const r = await app.run(cmd);
    setBusy("");
    if (!r.ok) return;
    take(r.data || {});
    setPanel(which);
  };
  const toggleIssue = () => toggle("issue", { type: "atlas_case_issue_draft", case_id: c.case_id }, (d) => setIssue(d as AtlasWireCaseIssueDraft));
  const toggleFix = () => toggle("fix", { type: "atlas_fix_session_preview", case_id: c.case_id }, (d) => setFix(d as AtlasWireFixSessionPreview));
  const toggleProblems = () =>
    det
      ? toggle("problems", { type: "atlas_problems", days: 30, detector: det.detector, limit: 25 }, (d) => {
          const list = Array.isArray((d as AtlasWireProblems).problems) ? (d as AtlasWireProblems).problems : [];
          setRows(list.filter((p) => problemMatchesCase(p.id, p.detector, det)));
          setRowsSeen(list.length);
        })
      : undefined;

  return (
    <div class={"atlas-card" + (c.severity_tier === 1 ? " warn" : "")} data-case={c.case_id}>
      <div class="atlas-card-row">
        <span class={"atlas-tag" + (c.severity_tier === 1 ? " warn" : "")}>{tierLabel(c.severity_tier)}</span>
        <span class="atlas-tag">{sourceLabel(c.source_kind)}</span>
        {chip ? <span class="atlas-tag">{chip}</span> : null}
        {c.target_name ? <span class="small atlas-wrap-text atlas-card-target">{c.target_name}</span> : null}
        <span class="spacer" />
        {c.last_seen_ts ? <span class="muted small">{relTs(c.last_seen_ts)}</span> : null}
      </div>
      <strong class="atlas-card-title atlas-wrap-text">{c.title || c.case_id}</strong>
      {c.source_kind === "skill_friction" && Number.isSafeInteger(c.applied_change_id) && c.applied_change_id > 0 ? (
        <div class="small atlas-wrap-text">Last recorded change: #{c.applied_change_id}</div>
      ) : null}
      {reach ? <div class="small muted">{reach}</div> : null}
      {c.cause ? <div class="small atlas-wrap-text">Cause: {c.cause}</div> : c.summary && c.summary !== c.title ? <div class="small atlas-wrap-text">{c.summary}</div> : null}
      {c.unverified_source ? <div class="small atlas-warn-line">{UNVERIFIED_SOURCE}</div> : null}
      {c.mute_auto_lifted ? <div class="small atlas-warn-line atlas-wrap-text">Unmuted by itself: {c.mute_lift_reason || "its rate doubled"}</div> : null}
      {c.investigate_started_ts ? <div class="small muted">Investigation queued or running (started {relTs(c.investigate_started_ts)})</div> : null}
      {c.last_finding_summary ? (
        <div class="small atlas-wrap-text">
          Last finding{c.last_confidence ? ` (${c.last_confidence} confidence)` : ""}
          {c.last_investigated_ts ? `, ${relTs(c.last_investigated_ts)}` : ""}: {c.last_finding_summary}
        </div>
      ) : null}
      {refs.length ? <EvidenceRefs refs={refs} /> : null}
      {watching ? <div class="small muted atlas-wrap-text">Watching: {watching}</div> : null}
      {children}
      <div class="atlas-btn-row">
        {det ? (
          <button type="button" class="btn small" disabled={!!busy} aria-expanded={panel === "problems" ? "true" : "false"} onClick={() => void toggleProblems!()}>
            {busy === "problems" ? "Loading…" : panel === "problems" ? "Hide problem details" : "Problem details"}
          </button>
        ) : null}
        {caseCanDraftIssue(c) ? (
          <button type="button" class="btn small" disabled={!!busy} aria-expanded={panel === "issue" ? "true" : "false"} onClick={() => void toggleIssue()}>
            {busy === "issue" ? "Drafting…" : "Draft Issue"}
          </button>
        ) : null}
        {caseCanPreviewFix(c) ? (
          <button type="button" class="btn small" disabled={!!busy} aria-expanded={panel === "fix" ? "true" : "false"} onClick={() => void toggleFix()}>
            {busy === "fix" ? "Loading…" : "Preview Fix Session"}
          </button>
        ) : null}
      </div>
      <div class="small atlas-mac-note">{caseMacNote(c)}</div>
      {panel === "issue" && issue ? <IssueDraft d={issue} /> : null}
      {panel === "fix" && fix ? <FixPreview p={fix} /> : null}
      {panel === "problems" ? <ProblemRows rows={rows} seen={rowsSeen} /> : null}
    </div>
  );
}

// The issue text to copy; "Copied" only once the clipboard took it.
function IssueDraft({ d }: { d: AtlasWireCaseIssueDraft }) {
  const [copy, setCopy] = useState<"" | "copied" | "failed">("");
  const text = `${d.title}\n\n${d.body}`;
  const doCopy = () => {
    const clip = typeof navigator !== "undefined" ? navigator.clipboard : undefined;
    if (!clip || typeof window === "undefined" || !window.isSecureContext) return setCopy("failed");
    clip.writeText(text).then(
      () => setCopy("copied"),
      () => setCopy("failed"),
    );
  };
  return (
    <div class="atlas-prop-details">
      <div class="small muted">Issue text to copy (Deckhand never posts it):</div>
      <strong class="small atlas-wrap-text">{d.title}</strong>
      <pre class="atlas-diff-box atlas-prompt">{d.body}</pre>
      <div class="atlas-card-row">
        <button type="button" class="btn small" onClick={doCopy}>
          {copy === "copied" ? "Copied" : "Copy"}
        </button>
        {copy === "failed" ? <span class="small atlas-warn-line">This page can't use the clipboard: select the text and copy it.</span> : null}
      </div>
    </div>
  );
}

const FIX_PROJECTS_SHOWN = 8;

function FixPreview({ p }: { p: AtlasWireFixSessionPreview }) {
  const projects = Array.isArray(p.projects) ? p.projects : [];
  const shown = projects.slice(0, FIX_PROJECTS_SHOWN);
  return (
    <div class="atlas-prop-details">
      {projects.length ? (
        <div class="small atlas-refs">
          <span class="muted">Fix in:</span>
          {shown.map((pr) => (
            <span key={pr.project_id} class={"atlas-tag" + (pr.remembered ? "" : " plain")}>
              {pr.label}
              {pr.remembered ? " (remembered)" : ""}
            </span>
          ))}
          {projects.length > shown.length ? <span class="muted">+{projects.length - shown.length} more</span> : null}
        </div>
      ) : (
        <div class="small muted">No registered project can open it.</div>
      )}
      <div class="small muted">The text a new pi session's input is pre-filled with:</div>
      <pre class="atlas-diff-box atlas-prompt">{p.prompt}</pre>
      <div class="small atlas-mac-note">{MAC_FIX_OPEN}</div>
    </div>
  );
}

// A detector Case's atlas_problems row (titles, operations and counts: occurrences are at the Mac).
// None of this Case's: the detector had no rows, or this Case's key was not in the 25 returned.
function ProblemRows({ rows, seen }: { rows: AtlasWireProblem[]; seen: number }) {
  if (!rows.length) return <div class="atlas-prop-details small muted">{seen > 0 ? NOT_IN_TOP_ROWS : NO_PROBLEM_ROWS}</div>;
  return (
    <div class="atlas-prop-details">
      {rows.map((p) => (
        <div key={p.id} class="atlas-subrow">
          <div class="atlas-card-row">
            <span class="atlas-tag">{p.detector}</span>
            {p.trend ? <span class={"atlas-tag" + (p.trend === "up" || p.trend === "new" ? " warn" : "")}>{p.trend}</span> : null}
            <span class="spacer" />
            <span class="muted small">
              {p.count} hits · {p.sessions} sessions · last {p.days || 30}d{p.total_ms > 0 ? ` · ${fmtMs(p.total_ms)}` : ""}
            </span>
          </div>
          <div class="small atlas-wrap-text">{stripFence(p.title) || p.id}</div>
          {Array.isArray(p.top_ops) && p.top_ops.length > 0 ? (
            <div class="muted small atlas-wrap-text">Top ops: {p.top_ops.map((o) => `${o.op} ×${o.count}`).join(", ")}</div>
          ) : null}
        </div>
      ))}
      <div class="small muted">Occurrences are at your Mac.</div>
    </div>
  );
}
