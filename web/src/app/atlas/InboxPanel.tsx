// Atlas › Inbox: the pending proposals (proposal_list, atlas_overview), read-only in a browser.
// One card shape for every kind (skill_patch, rule_proposal, triggered_lesson, fix_brief,
// hygiene_cleanup, agents_md_promo and the older memory, skill, policy, customization and
// subagent_profile): kind · target · "N min across M sessions (K repos)" · age, then the cause or
// why, the kind's own body (from payload), the evidence refs (copyable text: a browser has no
// transcript view to open them at their turn) and "Watching: …". Approve and Dismiss are at the Mac.
// Loads use link.run: a failure shows inline (no toast) and clears the last list. The overview is the
// one shared read (overview.ts), so Refresh also refreshes the pinned strip; when it fails the empty
// state does not claim "Nothing needs you", and the error is said once: by the strip when one shows.

import { useEffect, useRef, useState } from "preact/hooks";
import { useApp } from "../ctx.ts";
import type { AtlasWireCase } from "../atlas_wire.gen.ts";
import {
  type ProposalItem,
  type ProposalListData,
  type AtlasOverviewData,
  relTs,
  scopeLabel,
  proposalIsLoaded,
  proposalTitle,
  proposalDeliveryFallback,
  warnLine,
} from "./shared.ts";
import { atlasOverview, useAtlasOverview } from "./overview.ts";
import {
  FIX_BRIEF_APPROVE,
  HYGIENE_RETIRED,
  MAC_APPROVE,
  MAC_DISMISS,
  MAC_FIX_SESSION,
  UNVERIFIED_INBOX,
  cleanupItemLine,
  proposalCost,
  evidenceRefs,
  proposalKindLabel,
  proposalTarget,
  skillPatchLines,
  triggerLine,
  verifyingHeadline,
  verifyingWhen,
} from "./harness.ts";

// The kinds whose body is their payload (shown on the card); the older kinds keep Details.
const V2_KINDS = new Set(["skill_patch", "rule_proposal", "triggered_lesson", "fix_brief", "hygiene_cleanup", "agents_md_promo"]);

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
  const pendingRulesCount = Number(overview?.pending_rules ?? 0);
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
  const v2 = V2_KINDS.has(p.kind);
  const open = expanded && !v2; // only legacy details replace the warning line
  const pl = p.payload ?? {};
  const title = proposalTitle(p);
  const target = proposalTarget(p);
  const reach = proposalCost(p);
  const isSkillPatch = p.kind === "skill" && !!p.skill_op;
  const patchLike = isSkillPatch || p.kind === "skill_patch"; // the old and the v2 skill patch
  const skillName = p.skill_name || pl.skill_name || "";
  const patchDisabled = patchLike && (!!p.skill_locked || !!p.patch_error || !!p.patch_receipt);
  const ruleStale = p.kind === "rule_proposal" && !!p.stale;
  // the warning line: a stale rule's is in its body (KindBody); a patch error is its own line (the
  // core repeats it here)
  const conflict = ruleStale || (p.patch_error && (p.conflict_note || "").includes(p.patch_error)) ? "" : p.conflict_note;
  const whyLine = p.why && p.why !== title ? p.why : "";
  const cause = p.kind === "fix_brief" ? pl.fix_cause || "" : "";
  const retired = p.kind === "hygiene_cleanup";
  // a fix brief's delivery already ends with the approval line (pending_proposals.odin)
  const delivery = v2 ? p.delivery || (p.kind === "fix_brief" ? FIX_BRIEF_APPROVE : retired ? HYGIENE_RETIRED : "") : proposalDeliveryFallback(p);
  const fixSessionHere = p.kind === "fix_brief" && !!pl.fix_core_stamped && !pl.fix_unverified_source;
  // only a Case that is an unverified report (an unstamped papercut): the core marks every unstamped
  // brief fix_unverified_source, a detector Case's and /learn's too (atlas_cases.odin)
  const unverified = p.kind === "fix_brief" && !!p.case?.unverified_source;
  const hasWarn = !!(p.conflict_note || p.similar_to || p.target_locked || p.skill_locked || p.stale || p.patch_error || pl.rule_safety_loosening);
  const targetFile = p.target_file || (p.kind === "policy" ? "runtime policy" : "");
  const isLoaded = p.kind === "memory" && proposalIsLoaded(p);
  const previewLines = p.patch_error || p.patch_receipt ? [] : isSkillPatch && Array.isArray(p.patch_diff) && p.patch_diff.length > 0 ? p.patch_diff : (p.preview || "").split("\n").filter((ln) => ln.length > 0);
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
      {delivery && !(patchLike && p.case_id && patchDisabled) ? <div class="small atlas-wrap-text">{delivery}</div> : null}
      {patchLike && p.case_id && p.patch_review ? (
        <>
          {p.skill_base_hash ? <div class="small atlas-wrap-text">Reviewed base: v{p.skill_base_version} · {p.skill_base_hash.slice(0, 12)}</div> : null}
          <div class="small atlas-wrap-text">Keeps skill scope: projects: {p.scope_projects || "all"} · harnesses: {p.scope_harnesses || "all"} · models: {p.scope_models || "all"}</div>
        </>
      ) : null}
      {patchLike && p.patch_receipt ? (
        <div class="small atlas-wrap-text">Saved change #{p.patch_receipt}. Finish the receipt on your Mac without editing the skill again.</div>
      ) : null}
      {unverified ? <div class="small atlas-warn-line atlas-wrap-text">{UNVERIFIED_INBOX}</div> : null}
      {/* the window's lines (ui_atlas_inbox_cards.odin: the v2 skill patch; the older skill edit) */}
      {patchLike && p.skill_created_by === "user" ? <div class="small atlas-warn-line">{isSkillPatch ? "You wrote this skill" : "You wrote this skill."}</div> : null}
      {patchLike && p.skill_locked ? (
        <div class="small atlas-warn-line atlas-wrap-text">
          {isSkillPatch ? `⚠ Skill "${skillName}" is locked — unlock it before applying this edit` : "⚠ This skill is locked: unlock it before applying the patch."}
        </div>
      ) : null}
      {patchLike && p.patch_error ? <div class="small atlas-warn-line atlas-wrap-text">{warnLine(p.patch_error)}</div> : null}
      {isSkillPatch && p.stale && !patchDisabled ? <div class="small atlas-warn-line">Skill updated since proposed — showing fresh diff against current body.</div> : null}
      {!isSkillPatch && patchLike && p.stale && !p.patch_error ? (
        <div class="small atlas-warn-line">The skill changed since this was proposed: the diff is against its current text.</div>
      ) : null}
      {v2 ? <KindBody p={p} /> : null}
      {!open && conflict ? (
        <div class="small atlas-warn-line atlas-wrap-text">{warnLine(conflict)}</div>
      ) : !open && p.similar_to ? (
        <div class="small atlas-warn-line">{warnLine(p.similar_to)}</div>
      ) : !open && isLoaded && p.supersedes_id && targetFile ? (
        <div class="small muted">Replaces an existing note in {targetFile}</div>
      ) : null}
      {refs.length ? <EvidenceRefs refs={refs} /> : null}
      {watching ? <div class="small muted atlas-wrap-text">Watching: {watching}</div> : null}
      <div class="atlas-card-row">
        <span class="small atlas-mac-note">{phone ? `${retired ? MAC_DISMISS : MAC_APPROVE} (Take Back first)` : retired ? MAC_DISMISS : MAC_APPROVE}</span>
        {fixSessionHere ? <span class="small atlas-mac-note">· {MAC_FIX_SESSION}</span> : null}
        <span class="spacer" />
        {v2 ? null : (
          <button type="button" class="btn small" aria-expanded={open ? "true" : "false"} onClick={toggle}>
            {open ? "Hide details" : "Details"}
          </button>
        )}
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
          {p.capacity_note ? <div class={"small " + (p.capacity_note.includes("is full") ? "atlas-warn-line" : "muted")}>{p.capacity_note}</div> : null}
          {previewLines.length > 0 ? <DiffBox lines={previewLines} /> : null}
          {p.kind === "policy" ? <div class="muted small">Past sessions: {p.check_summary || "Not enough recent sessions to check yet."}</div> : null}
          <div class="muted small">Starts with each agent's next session. Undo in Activity &amp; Audit.</div>
          {p.kind === "memory" ? (
            <div class="muted small">
              When agents see it: {isLoaded ? "Every session" : "Only when relevant"} · Where: {scopeLabel(p.scope_projects, p.scope_harnesses, p.scope_models, false)}
            </div>
          ) : (
            <div class="muted small">Where: {scopeLabel(p.scope_projects, p.scope_harnesses, p.scope_models, p.kind === "policy")}</div>
          )}
          {conflict ? <div class="small atlas-warn-line">{warnLine(conflict)}</div> : null}
          {p.similar_to ? <div class="small atlas-warn-line">{warnLine(p.similar_to)}</div> : null}
        </div>
      ) : null}
    </div>
  );
}

// A v2 card's body, from its payload.
function KindBody({ p }: { p: ProposalItem }) {
  const pl = p.payload ?? {};
  switch (p.kind) {
    case "skill_patch": {
      const lines = skillPatchLines(p);
      return lines.length ? <DiffBox lines={lines} /> : null;
    }
    case "rule_proposal":
      return (
        <>
          {/* the window's: why it is stale (the pending rule is gone or already decided) */}
          {p.stale ? <div class="small atlas-warn-line atlas-wrap-text">{warnLine(p.conflict_note || p.delivery || "This rule proposal is no longer pending.")}</div> : null}
          {pl.rule_safety_loosening ? <div class="small atlas-warn-line">⚠ Loosens a safety rule</div> : null}
          {pl.rule_text ? <DiffBox lines={pl.rule_text.split("\n").map((ln) => `+ ${ln}`)} /> : null}
        </>
      );
    case "triggered_lesson":
      return (
        <>
          <div class="small muted atlas-wrap-text">{triggerLine(pl.trigger_kind, pl.trigger_key)}</div>
          {pl.mem_text ? <DiffBox lines={pl.mem_text.trim().split("\n").map((ln) => `+ ${ln}`)} /> : null}
        </>
      );
    case "fix_brief":
      return pl.fix_suggested_data ? (
        <>
          <div class="small muted">Suggested fix (from the investigation, not verified):</div>
          <pre class="atlas-diff-box">{pl.fix_suggested_data}</pre>
        </>
      ) : null;
    case "hygiene_cleanup": {
      // a "file" item heads the notes after it (the window's atlas_cleanup_item_text); "" is skipped
      const items = (Array.isArray(pl.cleanup_items) ? pl.cleanup_items : []).map((it) => ({ text: cleanupItemLine(it), file: it.startsWith("file:") })).filter((it) => it.text);
      return (
        <>
          {pl.cleanup_preview ? <pre class="atlas-diff-box">{pl.cleanup_preview}</pre> : null}
          {items.length ? (
            <ul class="atlas-cleanup-list">
              {items.map((it, i) => (
                <li key={i} class={"small atlas-wrap-text" + (it.file ? " atlas-cleanup-file" : "")}>
                  {it.text}
                </li>
              ))}
            </ul>
          ) : null}
        </>
      );
    }
    case "agents_md_promo":
      return pl.promo_diff_preview ? <DiffBox lines={pl.promo_diff_preview.split("\n")} /> : null;
  }
  return null;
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
