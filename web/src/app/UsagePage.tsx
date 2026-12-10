// The Usage page (src/ui_usage_page.odin) and the right column's Usage footer (src/ui_usage.odin):
// every coding-agent account's plan limits (Claude Code and Codex: each window's bar, when it
// resets and how long until then), pi's and Antigravity's local totals per provider (Today, 7
// days, 30 days: cost, tokens, turns, by model) and the parent vs subagents split with its
// per-role table. All of it is the state stream's `usage` section (app/usage.ts makes the rows);
// Refresh is refresh_usage, the user's, and its refusal is said on the page.

import { useEffect, useState } from "preact/hooks";
import { isEditableOrDialogTarget, useApp, type App } from "./ctx.ts";
import { Icon } from "./icons.tsx";
import {
  PERIODS,
  accountFoot,
  costText,
  durationText,
  homeOf,
  isPlanAccount,
  localLine,
  periodBrief,
  periodLabel,
  periodStat,
  periodTokens,
  planName,
  roleRuns,
  sourceFrom,
  subagentSplit,
  subagentsShown,
  summaryLine,
  tokensText,
  usageAccounts,
  usageRow,
  usageSubagents,
  type PeriodKey,
  type UsageAccount,
  type UsageBar,
  type UsageSubagents,
} from "./usage.ts";

// The clock the ages and countdowns are read at (Unix seconds), ticking while the page shows.
function useNow(everyMs: number): number {
  const [now, setNow] = useState(() => Date.now() / 1000);
  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now() / 1000), everyMs);
    return () => window.clearInterval(id);
  }, [everyMs]);
  return now;
}

// Refresh usage: busy from the click until the core answered, and on while an account is being
// read; a refusal (nothing to read, not connected) is kept to show on the page.
export function useUsageRefresh(app: App, list: UsageAccount[]) {
  const [sending, setSending] = useState(false);
  const [err, setErr] = useState("");
  const refresh = async () => {
    if (sending) return;
    setSending(true);
    setErr("");
    const r = await app.link.run({ type: "refresh_usage" });
    setSending(false);
    if (!r.ok) setErr(r.error === "not connected" ? "Not connected: Refresh again once the page is back" : r.error || "Could not refresh usage");
  };
  return { busy: sending || list.some((e) => e.reading), err, refresh };
}

export function UsagePage({ onClose }: { onClose: () => void }) {
  const app = useApp();
  const { store } = app;
  const now = useNow(30_000);
  const list = usageAccounts(store.usage);
  const sub = usageSubagents(store.usageSubagents);
  const home = homeOf(store.projects);
  const [period, setPeriod] = useState<PeriodKey>("week");
  const { busy, err, refresh } = useUsageRefresh(app, list);
  const plan = list.filter(isPlanAccount);
  const local = list.filter((e) => !isPlanAccount(e));
  const summary = summaryLine(list);

  // Esc closes the page (an overlay over it takes Esc first; in a field or a dialog, such as the
  // left column's filter or a job limit's value, Esc is that field's)
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      const o = app.overlay;
      if (e.key !== "Escape" || e.defaultPrevented || o.palette || o.bell || o.menu || o.sheet || o.job || o.link || o.copy) return;
      if (isEditableOrDialogTarget(e.target)) return;
      e.preventDefault();
      onClose();
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  });

  return (
    <div class={"usage-page" + (app.phone ? " phone" : "")} role="region" aria-label="Usage">
      <div class="usage-col">
        <header class="usage-head">
          <div class="usage-head-text">
            <h2 class="usage-title">Usage</h2>
            {summary ? <p class="usage-summary">{summary}</p> : null}
          </div>
          <div class="usage-head-btns">
            {list.length ? (
              <button type="button" class="btn small usage-refresh" disabled={busy} aria-busy={busy ? "true" : "false"} title="Read every account's usage now" onClick={refresh}>
                <Icon name="refresh" size={12} />
                {busy ? "Refreshing…" : "Refresh"}
              </button>
            ) : null}
            <button type="button" class="btn small usage-close" title="Close (Esc)" onClick={onClose}>
              Close
            </button>
          </div>
        </header>
        {err ? (
          <div class="usage-error" role="alert">
            {err}
          </div>
        ) : null}

        {!list.length ? (
          <div class="usage-card usage-empty">
            <div class="usage-empty-title">No usage data yet</div>
            <p class="usage-empty-text">Install Codex or Claude Code for plan-limit bars, or run pi or Antigravity sessions for local token and cost totals.</p>
            <button type="button" class="btn small" onClick={() => app.go({ screen: "settings" })}>
              Harnesses & Accounts settings…
            </button>
          </div>
        ) : null}

        {plan.length ? (
          <section class="usage-section" aria-label="Plan limits">
            <div class="usage-section-head">
              <span class="usage-section-title">Plan limits</span>
              <span class="spacer" />
              <span class="usage-section-meta">
                {plan.length} account{plan.length === 1 ? "" : "s"}
              </span>
            </div>
            {plan.map((e) => (
              <PlanCard key={e.key} e={e} now={now} home={home} />
            ))}
          </section>
        ) : null}

        {local.length ? (
          <section class="usage-section" aria-label="Providers">
            <div class="usage-section-head">
              <span class="usage-section-title">Providers (pi &amp; Antigravity)</span>
              <span class="spacer" />
              <PeriodSwitch period={period} pick={setPeriod} />
            </div>
            {local.map((e) => (
              <LocalCard key={e.key} e={e} period={period} />
            ))}
          </section>
        ) : null}

        {subagentsShown(sub) ? (
          <section class="usage-section" aria-label="Subagents breakdown">
            <div class="usage-section-head">
              <span class="usage-section-title">Subagents breakdown</span>
              <span class="spacer" />
              {local.length ? <span class="usage-section-meta">{periodLabel(period)}</span> : <PeriodSwitch period={period} pick={setPeriod} />}
            </div>
            <SubagentsCard sub={sub} period={period} />
          </section>
        ) : null}
      </div>
    </div>
  );
}

function PeriodSwitch({ period, pick }: { period: PeriodKey; pick: (p: PeriodKey) => void }) {
  return (
    <div class="segmented small usage-periods" role="radiogroup" aria-label="Period">
      {PERIODS.map(([k, short, long]) => (
        <button key={k} type="button" role="radio" aria-checked={k === period ? "true" : "false"} class={k === period ? "on" : ""} title={long} onClick={() => pick(k)}>
          {short}
        </button>
      ))}
    </div>
  );
}

function PlanCard({ e, now, home }: { e: UsageAccount; now: number; home: string }) {
  const r = usageRow(e, now, home);
  const meta = [sourceFrom(e), r.reading ? "reading…" : r.age].filter(Boolean).join(" · ");
  const foot = accountFoot(e, home);
  return (
    <div class={"usage-card" + (r.stale ? " stale" : "")}>
      <div class="usage-card-head">
        <span class="usage-card-title">{r.title}</span>
        {e.plan ? <span class="usage-plan">{planName(e.plan)}</span> : null}
        <span class="spacer" />
        <span class="usage-card-meta">{meta}</span>
      </div>
      {r.note ? <div class={"usage-note" + (r.bars.length || e.status === "error" ? " alert" : "")}>{r.note}</div> : null}
      {r.bars.map((b, i) => (
        <BarRow key={i} b={b} />
      ))}
      {foot ? <div class="usage-foot">{foot}</div> : null}
    </div>
  );
}

function BarRow({ b }: { b: UsageBar }) {
  if (b.passed) {
    return (
      <div class="usage-bar-row">
        <span class="usage-bar-label">{b.label}</span>
        <span class="usage-bar-note">{b.note}</span>
      </div>
    );
  }
  const when = [b.reset, b.countdown].filter(Boolean).join(" · ");
  return (
    <div class="usage-bar-row">
      <span class="usage-bar-label">{b.label}</span>
      <span class="usage-bar" role="progressbar" aria-label={b.label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={b.percent >= 0 ? b.percent : undefined} aria-valuetext={b.percent >= 0 ? `${b.percent}% used` : "not known"}>
        <span class={"usage-bar-fill level-" + b.level} style={{ width: `${Math.max(b.percent, 0)}%` }} />
      </span>
      <span class={"usage-bar-pct level-" + b.level}>{b.percent >= 0 ? `${b.percent}%` : "?"}</span>
      {when ? <span class="usage-bar-reset">{when}</span> : null}
    </div>
  );
}

function LocalCard({ e, period }: { e: UsageAccount; period: PeriodKey }) {
  const sel = e[period];
  const models = e.models.filter((m) => m[period].turns > 0);
  return (
    <div class="usage-card">
      <div class="usage-card-head">
        <span class="usage-card-title">{e.label || e.provider}</span>
        <span class="spacer" />
        <span class={"usage-card-meta" + (sel.turns > 0 ? " strong" : "")}>{periodStat(sel)}</span>
      </div>
      <div class="usage-line">{[periodBrief("Today", e.today), periodBrief("7d", e.week), periodBrief("30d", e.month)].join(" · ")}</div>
      {sel.turns > 0 ? (
        <div class="usage-line">
          {periodLabel(period)} tokens: in {tokensText(sel.input)} · out {tokensText(sel.output)} · cache read {tokensText(sel.cache_read)}
          {sel.cache_write > 0 ? ` · cache write ${tokensText(sel.cache_write)}` : ""}
        </div>
      ) : null}
      {models.length ? (
        <div class="usage-models">
          {models.map((m) => {
            const p = m[period];
            return (
              <div class="usage-model-row" key={m.model}>
                <span class="usage-model-name">{m.model}</span>
                <span class="usage-model-stat">{[costText(p.cost), `${tokensText(periodTokens(p))} tok`, `${p.turns} turn${p.turns === 1 ? "" : "s"}`].filter(Boolean).join(" · ")}</span>
              </div>
            );
          })}
        </div>
      ) : null}
    </div>
  );
}

function SubagentsCard({ sub, period }: { sub: UsageSubagents; period: PeriodKey }) {
  const s = subagentSplit(sub, period);
  const side = (lbl: string, p: typeof s.parent, pct: number) => {
    if (p.turns <= 0) return `${lbl} 0`;
    const tok = tokensText(periodTokens(p));
    return p.cost > 0 ? `${lbl} ${costText(p.cost)} (${tok} · ${pct}%)` : `${lbl} ${tok} tok (${pct}%)`;
  };
  const right =
    s.sub.turns <= 0
      ? "no activity in period"
      : s.sub.cost > 0
        ? `${costText(s.sub.cost)} · ${tokensText(periodTokens(s.sub))} tok · ${s.subPct}% of spend`
        : `${tokensText(periodTokens(s.sub))} tok · ${s.subPct}% of tokens`;
  const roles = sub.roles.filter((r) => r[period].turns > 0);
  return (
    <div class="usage-card">
      <div class="usage-card-head">
        <span class="usage-card-title">Parent vs Subagents</span>
        <span class="spacer" />
        <span class={"usage-card-meta" + (s.sub.turns > 0 ? " strong" : "")}>{right}</span>
      </div>
      <div class="usage-line">
        {side("Parent", s.parent, s.parentPct)} · {side("Subagents", s.sub, s.subPct)}
      </div>
      {s.any ? (
        <div class="usage-split" role="img" aria-label={`Subagents ${s.subPct}% of ${s.bySpend ? "spend" : "tokens"}, parent ${s.parentPct}%`}>
          <span class="usage-split-sub" style={{ width: `${Math.min(Math.max(s.subPct, 0), 100)}%` }} />
        </div>
      ) : null}
      {sub.roles.length ? (
        roles.length ? (
          <div class="usage-roles-wrap">
            <table class="usage-roles">
              <thead>
                <tr>
                  <th scope="col">By role</th>
                  <th scope="col">Runs</th>
                  <th scope="col">Tokens</th>
                  <th scope="col">Cost</th>
                  <th scope="col">Avg</th>
                </tr>
              </thead>
              <tbody>
                {roles.map((r) => {
                  const p = r[period];
                  const runs = roleRuns(r, period);
                  return (
                    <tr key={r.role}>
                      <th scope="row">{r.role}</th>
                      <td>{runs > 0 ? runs : "–"}</td>
                      <td>{tokensText(periodTokens(p))}</td>
                      <td>{costText(p.cost) || "–"}</td>
                      <td>{durationText(r.avg_duration_ms) || "–"}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        ) : (
          <div class="usage-line">No subagent activity in period</div>
        )
      ) : null}
    </div>
  );
}

// Whether the user folded or unfolded the footer here (null: not yet, it folds itself while
// action items wait above it). The browser's own: the Mac's USAGE section stays as it is.
let footerOpen: boolean | null = null;

// The right column's Usage footer: one compact line per account (its fullest window, or its
// local total), folded to one line while action items wait; Details opens the page.
export function UsageFooter({ actionItems, open }: { actionItems: number; open: () => void }) {
  const app = useApp();
  const [, redraw] = useState(0);
  const now = useNow(60_000);
  const list = usageAccounts(app.store.usage);
  if (!list.length) return null;
  const home = homeOf(app.store.projects);
  const rows = list.map((e) => ({ e, r: usageRow(e, now, home) }));
  const unfolded = footerOpen ?? actionItems === 0;
  // folded: the account nearest its limit, else the first one's line
  const top = rows.reduce((a, b) => (fullest(b.r) > fullest(a.r) ? b : a), rows[0]);
  return (
    <section class={"usage-footer" + (unfolded ? "" : " folded")} aria-label="Usage">
      <div class="usage-footer-head">
        <button
          type="button"
          class="panel-head usage-footer-toggle"
          aria-expanded={unfolded ? "true" : "false"}
          onClick={() => {
            footerOpen = !unfolded;
            redraw((n) => n + 1);
          }}
        >
          <Icon name={unfolded ? "chevron-down" : "chevron-right"} size={12} />
          <span>Usage</span>
          {unfolded ? null : <span class="usage-footer-brief">{rowLine(top.e, top.r.line)}</span>}
        </button>
        <button type="button" class="link-btn usage-footer-details" onClick={open}>
          Details
        </button>
      </div>
      {unfolded ? (
        <div class="usage-footer-list">
          {rows.map(({ e, r }) => {
            const b = r.fullest >= 0 ? r.bars[r.fullest] : null;
            return (
              <div class={"usage-footer-row" + (r.stale ? " stale" : "")} key={r.key} title={r.title}>
                <span class="usage-footer-name">{r.title || e.provider}</span>
                {b && b.percent >= 0 ? (
                  <span class="usage-bar mini" aria-hidden="true">
                    <span class={"usage-bar-fill level-" + b.level} style={{ width: `${b.percent}%` }} />
                  </span>
                ) : null}
                <span class={"usage-footer-line" + (b && b.level !== "normal" ? " level-" + b.level : "")}>{isPlanAccount(e) ? r.line : localLine(e)}</span>
              </div>
            );
          })}
        </div>
      ) : null}
    </section>
  );
}

const fullest = (r: ReturnType<typeof usageRow>): number => (r.fullest >= 0 ? r.bars[r.fullest].percent : -1);
const rowLine = (e: UsageAccount, line: string): string => `${e.label || e.provider || "Usage"} · ${isPlanAccount(e) ? line : localLine(e)}`;

export function openUsage(app: App): void {
  app.setOverlay({ palette: false });
  app.go({ screen: "usage" });
}
