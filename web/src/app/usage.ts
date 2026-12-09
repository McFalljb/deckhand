// The Usage page's rules (src/core/usage.odin usage_row and its texts, src/ui_usage_page.odin's
// sums): the state stream's `usage` section (each account's plan windows as its agent reported
// them, pi's and Antigravity's local Today / 7d / 30d totals) and `usage_subagents` turned into
// what the page draws. Pure: the page (UsagePage.tsx) and the right column's footer read these.
// Times are the browser's local time, as the Mac's are its own.

export interface UsagePeriod {
  turns: number;
  input: number;
  output: number;
  cache_read: number;
  cache_write: number;
  cost: number; // USD (0: a subscription, or a provider with no price)
}
export interface UsageWindow {
  name: string; // "" = the account's main limit; else another bucket's (a model's)
  used_percent: number; // 0..100; -1 = not said
  window_mins: number; // 0 = not said
  resets_at: number; // Unix seconds, 0 = not said
}
export interface UsageModelTotals {
  model: string;
  today: UsagePeriod;
  week: UsagePeriod;
  month: UsagePeriod;
}
export interface UsageAccount {
  key: string;
  source: "codex" | "claude" | "pi" | "antigravity" | string;
  home: string;
  label: string;
  plan: string;
  status: "unknown" | "ok" | "no_limits" | "signed_out" | "error" | string;
  windows: UsageWindow[];
  credits: string;
  limit_hit: boolean;
  read_at: number;
  error: string;
  also: string[];
  reading: boolean;
  via: "none" | "status_line" | "background" | string;
  no_limits_why: string;
  live_note: string;
  provider: string;
  today: UsagePeriod;
  week: UsagePeriod;
  month: UsagePeriod;
  models: UsageModelTotals[];
}
export interface UsageRole {
  role: string;
  runs: number;
  today_runs: number;
  week_runs: number;
  today: UsagePeriod;
  week: UsagePeriod;
  month: UsagePeriod;
  avg_duration_ms: number;
}
export interface UsageSubagents {
  parent_today: UsagePeriod;
  parent_week: UsagePeriod;
  parent_month: UsagePeriod;
  subagent_today: UsagePeriod;
  subagent_week: UsagePeriod;
  subagent_month: UsagePeriod;
  subagent_runs: number;
  roles: UsageRole[];
}

export type PeriodKey = "today" | "week" | "month";
export const PERIODS: [PeriodKey, string, string][] = [
  ["today", "Today", "Today"],
  ["week", "7d", "7 days"],
  ["month", "30d", "30 days"],
];
export const periodLabel = (p: PeriodKey): string => PERIODS.find((x) => x[0] === p)?.[2] ?? "7 days";

const STALE_AFTER = 60 * 60; // s: the row fades
const ZERO: UsagePeriod = { turns: 0, input: 0, output: 0, cache_read: 0, cache_write: 0, cost: 0 };
const num = (v: unknown): number => (typeof v === "number" && Number.isFinite(v) ? v : 0);
const str = (v: unknown): string => (typeof v === "string" ? v : "");

function period(v: any): UsagePeriod {
  if (!v || typeof v !== "object") return ZERO;
  return { turns: num(v.turns), input: num(v.input), output: num(v.output), cache_read: num(v.cache_read), cache_write: num(v.cache_write), cost: num(v.cost) };
}

// The section's accounts as the page reads them (a field an older core does not send: its zero).
export function usageAccounts(raw: unknown): UsageAccount[] {
  if (!Array.isArray(raw)) return [];
  return raw
    .filter((e) => e && typeof e === "object")
    .map((e: any) => ({
      key: str(e.key),
      source: str(e.source),
      home: str(e.home),
      label: str(e.label),
      plan: str(e.plan),
      status: str(e.status) || "unknown",
      windows: (Array.isArray(e.windows) ? e.windows : []).map((w: any) => ({
        name: str(w?.name),
        used_percent: typeof w?.used_percent === "number" ? w.used_percent : -1,
        window_mins: num(w?.window_mins),
        resets_at: num(w?.resets_at),
      })),
      credits: str(e.credits),
      limit_hit: !!e.limit_hit,
      read_at: num(e.read_at),
      error: str(e.error),
      also: Array.isArray(e.also) ? e.also.filter((x: unknown) => typeof x === "string") : [],
      reading: !!e.reading,
      via: str(e.via) || "none",
      no_limits_why: str(e.no_limits_why),
      live_note: str(e.live_note),
      provider: str(e.provider),
      today: period(e.today),
      week: period(e.week),
      month: period(e.month),
      models: (Array.isArray(e.models) ? e.models : []).map((m: any) => ({ model: str(m?.model), today: period(m?.today), week: period(m?.week), month: period(m?.month) })),
    }));
}

export function usageSubagents(raw: any): UsageSubagents {
  const s = raw && typeof raw === "object" ? raw : {};
  return {
    parent_today: period(s.parent_today),
    parent_week: period(s.parent_week),
    parent_month: period(s.parent_month),
    subagent_today: period(s.subagent_today),
    subagent_week: period(s.subagent_week),
    subagent_month: period(s.subagent_month),
    subagent_runs: num(s.subagent_runs),
    roles: (Array.isArray(s.roles) ? s.roles : []).map((r: any) => ({
      role: str(r?.role),
      runs: num(r?.runs),
      today_runs: num(r?.today_runs),
      week_runs: num(r?.week_runs),
      today: period(r?.today),
      week: period(r?.week),
      month: period(r?.month),
      avg_duration_ms: num(r?.avg_duration_ms),
    })),
  };
}

export const isPlanAccount = (e: UsageAccount): boolean => e.source === "codex" || e.source === "claude";
export const periodTokens = (p: UsagePeriod): number => p.input + p.output + p.cache_read + p.cache_write;

// "842", "4.2k", "420k", "1.4M", "142M", "1.2B" (usage_tokens_text).
export function tokensText(n: number): string {
  const v = Math.max(n, 0);
  if (v < 1_000) return String(Math.round(v));
  if (v < 10_000) return (v / 1e3).toFixed(1) + "k";
  if (v < 1_000_000) return (v / 1e3).toFixed(0) + "k";
  if (v < 10_000_000) return (v / 1e6).toFixed(1) + "M";
  if (v < 1_000_000_000) return (v / 1e6).toFixed(0) + "M";
  return (v / 1e9).toFixed(1) + "B";
}

// "", "<$0.01", "$6.71", "$142" (usage_cost_text).
export function costText(c: number): string {
  if (c <= 0) return "";
  if (c < 0.01) return "<$0.01";
  if (c < 100) return "$" + c.toFixed(2);
  return "$" + c.toFixed(0);
}

// A window's short name from its length: 300 → "5h", 10080 → "wk", 1440 → "1d", 45 → "45m".
export function windowLabel(mins: number): string {
  const WEEK = 7 * 24 * 60;
  if (mins <= 0) return "limit";
  if (mins === WEEK) return "wk";
  if (mins % WEEK === 0) return mins / WEEK + "wk";
  if (mins % (24 * 60) === 0) return mins / (24 * 60) + "d";
  if (mins % 60 === 0) return mins / 60 + "h";
  return mins + "m";
}

export type UsageLevel = "normal" | "warn" | "full";
export function usageLevel(percent: number, hit: boolean): UsageLevel {
  if (hit || percent >= 95) return "full";
  if (percent >= 80) return "warn";
  return "normal";
}

// "now", "4m ago", "3h ago", "2d ago" (Unix seconds).
export function ageText(readAt: number, now: number): string {
  if (readAt <= 0) return "";
  const s = Math.max(now - readAt, 0);
  if (s < 60) return "now";
  if (s < 3600) return Math.floor(s / 60) + "m ago";
  if (s < 24 * 3600) return Math.floor(s / 3600) + "h ago";
  return Math.floor(s / (24 * 3600)) + "d ago";
}

const DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

// A reset time, local: "15:40" today (or within 18 hours), else "Tue 9:00", else "Nov 30".
export function clockText(t: number, now: number): string {
  if (t <= 0) return "";
  const c = new Date(t * 1000);
  const n = new Date(now * 1000);
  const d = t - now;
  const hm = `${c.getHours()}:${String(c.getMinutes()).padStart(2, "0")}`;
  const sameDay = c.getFullYear() === n.getFullYear() && c.getMonth() === n.getMonth() && c.getDate() === n.getDate();
  if (sameDay || (d >= 0 && d < 18 * 3600) || (d < 0 && d > -18 * 3600)) return hm;
  if (d > 0 && d < 7 * 24 * 3600) return `${DAYS[c.getDay()]} ${hm}`;
  return `${MONTHS[c.getMonth()]} ${c.getDate()}`;
}

// How long until a reset: "in 12m", "in 3h 05m", "in 2d 4h" ("" once it passed).
export function countdownText(t: number, now: number): string {
  const d = t - now;
  if (t <= 0 || d <= 0) return "";
  if (d < 60) return "in <1m";
  if (d < 3600) return `in ${Math.floor(d / 60)}m`;
  if (d < 24 * 3600) return `in ${Math.floor(d / 3600)}h ${String(Math.floor((d % 3600) / 60)).padStart(2, "0")}m`;
  return `in ${Math.floor(d / (24 * 3600))}d ${Math.floor((d % (24 * 3600)) / 3600)}h`;
}

export const usageStale = (readAt: number, now: number): boolean => readAt > 0 && now - readAt >= STALE_AFTER;
// Whether a window's reset time passed since the read: its percent no longer holds.
export const resetPassed = (w: UsageWindow, readAt: number, now: number): boolean => w.resets_at > 0 && now >= w.resets_at && readAt < w.resets_at;

// "plus" → "Plus", "self_serve_business" → "Self serve business".
export function planName(p: string): string {
  if (!p) return "";
  const s = p.replaceAll("_", " ");
  return s[0].toUpperCase() + s.slice(1);
}

const VIA_FROM: Record<string, string> = { status_line: "Claude status line", background: "background check" };
const SOURCE_FROM: Record<string, string> = { codex: "Codex app-server", claude: "Claude Code", pi: "pi sessions", antigravity: "Antigravity (pi sessions)" };
// Where an account's numbers come from, as the Mac's page says it.
export const sourceFrom = (e: UsageAccount): string => VIA_FROM[e.via] ?? SOURCE_FROM[e.source] ?? e.source;

export interface UsageBar {
  label: string; // "5h", "wk", "opus wk"
  percent: number; // 0..100 rounded; -1 = not known
  level: UsageLevel;
  reset: string; // "resets 15:40" ("" = not said)
  countdown: string; // "in 3h 05m" ("" = not said, or passed)
  passed: boolean; // its reset passed: no new data since
  note: string; // "reset at 15:40, no new data" while passed
  main: boolean; // a window of the account's main limit (name "")
}
export interface UsageRowView {
  key: string;
  title: string;
  bars: UsageBar[]; // every window: the main limit's and the models'
  fullest: number; // the main bar with the highest percent (-1: none known)
  age: string;
  stale: boolean;
  note: string; // "not read yet", "no plan limits (API key)", "signed out", "can't read: …", "limit reached"
  line: string; // the compact one line: "5h 82% · 4m ago"
  reading: boolean;
}

// One account's row at now (Unix seconds), as usage_row makes it (every window kept: the page
// draws the models' too; the compact line reads the main ones).
export function usageRow(e: UsageAccount, now: number, home = ""): UsageRowView {
  const r: UsageRowView = { key: e.key, title: e.label || tilde(e.home, home), bars: [], fullest: -1, age: ageText(e.read_at, now), stale: usageStale(e.read_at, now), note: "", line: "", reading: e.reading };
  if (e.status === "ok") {
    let best = -1;
    for (const w of e.windows) {
      const passed = resetPassed(w, e.read_at, now);
      const b: UsageBar = {
        label: w.name ? `${w.name} ${windowLabel(w.window_mins)}` : windowLabel(w.window_mins),
        percent: w.used_percent < 0 ? -1 : Math.round(Math.min(w.used_percent, 100)),
        level: "normal",
        reset: w.resets_at > 0 ? (w.resets_at <= e.read_at ? "reset passed" : `resets ${clockText(w.resets_at, now)}`) : "",
        countdown: w.resets_at > e.read_at ? countdownText(w.resets_at, now) : "",
        passed,
        note: passed ? `reset at ${clockText(w.resets_at, now)}, no new data` : "",
        main: !w.name,
      };
      if (b.main && !passed && w.used_percent > best) {
        best = w.used_percent;
        r.fullest = r.bars.length;
      }
      r.bars.push(b);
    }
    // a reached limit colours the main limit's windows (the page's rule), in words too (note)
    for (const b of r.bars) b.level = b.passed || b.percent < 0 ? "normal" : usageLevel(b.percent, (e.limit_hit && b.main) || b.percent >= 100);
    // two windows of one label (no length said, or the same): "limit", "limit 2"
    const seen = new Map<string, number>();
    for (const b of r.bars) {
      const n = (seen.get(b.label) ?? 0) + 1;
      seen.set(b.label, n);
      if (n > 1) b.label = `${b.label} ${n}`;
    }
  }
  const main = r.bars.filter((b) => b.main);
  switch (e.status) {
    case "ok":
      if (!r.bars.length && e.month.turns > 0) r.note = localLine(e);
      else if (!r.bars.length) r.note = "no limits reported";
      else if (e.limit_hit) r.note = "limit reached";
      break;
    case "no_limits":
      r.note = `no plan limits (${e.no_limits_why || "API key"})`;
      break;
    case "signed_out":
      r.note = "signed out";
      break;
    case "error":
      r.note = e.error ? `can't read: ${e.error}` : "can't read";
      break;
    default:
      r.note = e.reading ? "reading…" : "not read yet";
  }
  if (r.fullest >= 0) {
    const b = r.bars[r.fullest];
    r.line = b.percent >= 0 ? `${b.label} ${b.percent}%` : `${b.label} ?`;
  } else if (main.length && main[0].passed) r.line = main[0].note;
  else if (main.length) r.line = `${main[0].label} ?`;
  else if (e.status === "ok" && e.month.turns > 0) r.line = localLine(e);
  else r.line = r.note;
  if (e.status === "ok" && e.limit_hit && main.length) r.line = `limit reached · ${r.line}`;
  if (r.age && !(e.status === "ok" && !r.bars.length && e.month.turns > 0)) r.line = `${r.line} · ${r.age}`;
  return r;
}

// The compact line of a local provider: "today $1.24", "today 1.4M", "7d 12.8M" (usage_local_line).
export function localLine(e: UsageAccount): string {
  const val = (lbl: string, p: UsagePeriod) => (p.cost > 0 ? `${lbl} ${costText(p.cost)}` : `${lbl} ${tokensText(periodTokens(p))}`);
  if (e.today.turns > 0) return val("today", e.today);
  if (e.week.turns > 0) return val("7d", e.week);
  return val("30d", e.month);
}

// "$1.24 · 420k tok · 3 turns", "420k tok · 1 turn", "no activity" (a card's right side).
export function periodStat(p: UsagePeriod): string {
  if (p.turns <= 0) return "no activity";
  const turns = `${p.turns} turn${p.turns === 1 ? "" : "s"}`;
  const tok = `${tokensText(periodTokens(p))} tok`;
  return p.cost > 0 ? `${costText(p.cost)} · ${tok} · ${turns}` : `${tok} · ${turns}`;
}

// "Today $0.25 (24)", "7d 120", "30d 0": a provider card's three periods at a glance.
export function periodBrief(lbl: string, p: UsagePeriod): string {
  if (p.turns <= 0) return `${lbl} 0`;
  const tok = tokensText(periodTokens(p));
  return p.cost > 0 ? `${lbl} ${costText(p.cost)} (${tok})` : `${lbl} ${tok}`;
}

// The page's summary line: "2 plan accounts · 3 providers · Today $1.24 · 7d $6.71".
export function summaryLine(list: UsageAccount[]): string {
  const plan = list.filter(isPlanAccount).length;
  const local = list.filter((e) => !isPlanAccount(e));
  const sum = (k: PeriodKey) => local.reduce((a, e) => ({ cost: a.cost + e[k].cost, tok: a.tok + periodTokens(e[k]) }), { cost: 0, tok: 0 });
  const day = sum("today");
  const wk = sum("week");
  const mo = sum("month");
  const parts: string[] = [];
  if (plan > 0) parts.push(`${plan} plan account${plan === 1 ? "" : "s"}`);
  if (local.length > 0) parts.push(`${local.length} provider${local.length === 1 ? "" : "s"}`);
  const before = parts.length;
  if (day.cost > 0) parts.push(`Today ${costText(day.cost)}`);
  else if (day.tok > 0) parts.push(`Today ${tokensText(day.tok)} tok`);
  if (wk.cost > 0) parts.push(`7d ${costText(wk.cost)}`);
  else if (wk.tok > 0) parts.push(`7d ${tokensText(wk.tok)} tok`);
  if (parts.length === before && mo.tok > 0) parts.push(mo.cost > 0 ? `30d ${costText(mo.cost)}` : `30d ${tokensText(mo.tok)} tok`);
  return parts.join(" · ");
}

export interface SubagentSplit {
  parent: UsagePeriod;
  sub: UsagePeriod;
  parentPct: number;
  subPct: number; // of spend when any costs, else of tokens
  bySpend: boolean;
  any: boolean; // anything in the period
}
// Parent vs subagents in a period (src/ui_usage_page.odin up_subagents_card).
export function subagentSplit(s: UsageSubagents, p: PeriodKey): SubagentSplit {
  const parent = s[`parent_${p}`];
  const sub = s[`subagent_${p}`];
  const cost = parent.cost + sub.cost;
  const tok = periodTokens(parent) + periodTokens(sub);
  const subPct = cost > 0 ? Math.round((sub.cost * 100) / cost) : tok > 0 ? Math.round((periodTokens(sub) * 100) / tok) : 0;
  return { parent, sub, subPct, parentPct: cost > 0 || tok > 0 ? 100 - subPct : 0, bySpend: cost > 0, any: cost > 0 || tok > 0 };
}

// Whether the page shows the Subagents breakdown at all (no subagent spend: hidden).
export const subagentsShown = (s: UsageSubagents): boolean => s.subagent_month.turns > 0 || s.roles.length > 0;

export const roleRuns = (r: UsageRole, p: PeriodKey): number => (p === "today" ? r.today_runs : p === "week" ? r.week_runs : r.runs);

// "850ms", "42s", "3m05s", "2h04m" ("" for none).
export function durationText(ms: number): string {
  if (ms <= 0) return "";
  if (ms < 1000) return `${Math.round(ms)}ms`;
  const secs = Math.floor(ms / 1000);
  if (secs < 60) return `${secs}s`;
  const mins = Math.floor(secs / 60);
  if (mins < 60) return secs % 60 > 0 ? `${mins}m${String(secs % 60).padStart(2, "0")}s` : `${mins}m`;
  return `${Math.floor(mins / 60)}h${String(mins % 60).padStart(2, "0")}m`;
}

// This machine's home folder, read off a project whose label is "~/…" ("" when none says).
export function homeOf(projects: { cwd: string; label: string; machine?: number }[]): string {
  for (const p of projects) {
    if (p.machine || !p.label?.startsWith("~/") || !p.cwd.endsWith(p.label.slice(1))) continue;
    return p.cwd.slice(0, p.cwd.length - p.label.length + 1);
  }
  return "";
}

// A path as the window shows it (~/…) when it is under home.
export function tilde(path: string, home: string): string {
  if (!home || !path) return path;
  if (path === home) return "~";
  return path.startsWith(home + "/") ? "~" + path.slice(home.length) : path;
}

// A plan card's foot: credits, the folder(s), the live note, the last failure after a good read.
export function accountFoot(e: UsageAccount, home: string): string {
  const parts: string[] = [];
  if (e.credits) parts.push(`credits: ${e.credits}`);
  const where = [e.home, ...e.also].filter(Boolean).map((h) => tilde(h, home)).join(" + ");
  if (where) parts.push(where);
  if (e.live_note) parts.push(e.live_note);
  if (e.error && e.status === "ok") parts.push(`last read failed: ${e.error}`);
  return parts.join(" · ");
}
