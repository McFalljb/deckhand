// Usage: what every account used and may still use, and where the tokens and the money went.

import { div } from "gpui-kit";
import { Badge, Card, DataTable, EmptyState, Icon, KeyValueRow, Row, ScrollArea, Section, SegmentedControl, Stack, StatusPill, TableState, Text } from "deckhand-ui";
import { watch } from "deckhand";
import { ask } from "./ask.js";
import { count, facts, line, moment, money, note, plural, press } from "./words.js";

/** @type {[string, string, number][]} */
export const PERIODS = [["today", "Today", 1], ["week", "Last 7 days", 7], ["month", "Last 30 days", 30]];
export const GROUPS = ["Harness", "Model", "Project", "Day"];
const SOURCE = { pi: "pi", claude: "Claude Code", codex: "Codex", antigravity: "Antigravity", copilot: "Copilot" };
const PARTS = ["tokens", "input", "output", "cache_read", "cost", "turns"];

const amount = (one) => (one ? `${count(one.tokens)} tokens · ${money(one.cost)}` : "Not reported");

/** One row for each harness or model that did something in the period, the largest first. */
export function breakdown(items, by, period) {
  const sums = new Map();
  const add = (name, one) => {
    if (!one || !(one.turns || one.tokens || one.cost)) return;
    const sum = sums.get(name) ?? Object.fromEntries(PARTS.map((part) => [part, 0]));
    for (const part of PARTS) sum[part] += one[part] ?? 0;
    sums.set(name, sum);
  };
  for (const item of items) {
    if (by === "Harness") add(SOURCE[item.source] ?? item.source, item[period]);
    else for (const model of item.models ?? []) add(model.model, model[period]);
  }
  return [...sums].map(([name, sum]) => ({ name, ...sum })).sort((a, b) => b.tokens - a.tokens);
}

/** What asks the index of sessions for the same by project or day. Its days are UTC's. */
export function query(by, days, now = Date.now()) {
  const column = by === "Day" ? "date" : "project";
  const since = new Date(now - (days - 1) * 86400000).toISOString().slice(0, 10);
  return `SELECT ${column}, sum(input_tokens + output_tokens + cache_read_tokens) AS tokens, sum(input_tokens), sum(output_tokens), sum(cache_read_tokens), sum(cost_usd), sum(turn_count) FROM sessions WHERE date >= '${since}' GROUP BY ${column} ORDER BY ${by === "Day" ? "date" : "tokens"} DESC LIMIT 100`;
}

/** What a limit is over: "Weekly", "5h window". */
export function span({ name, window_mins: minutes = 0 }) {
  const length = minutes === 10080 ? "Weekly" : minutes > 0 && minutes % 1440 === 0 ? `${minutes / 1440}d window` : minutes > 0 && minutes % 60 === 0 ? `${minutes / 60}h window` : minutes > 0 ? `${minutes}m window` : "Limit";
  return !name ? length : minutes > 0 ? `${name} · ${length}` : name;
}

export class Usage {
  constructor(atlas, cx) {
    this.atlas = atlas;
    this.cx = cx;
    this.state = watch((s) => s.usage);
    this.period = 0;
    this.by = 0;
    this.table = TableState.new(["Name", "Tokens", "Input", "Output", "Cache read", "Cost", "Turns"], [220, 84, 84, 84, 92, 84, 72], ["Tokens", "Input", "Output", "Cache read", "Cost", "Turns"]);
    this.indexed = ""; // the question the rows of the index answer
    this.cut = false; // whether the index had more than it gave
    this.shownRows = 0;
  }

  /** The rows follow the store, so they are set when it moves and never while drawing. */
  changed(state) {
    if (state.usage === this.last) return;
    this.last = state.usage;
    if (this.by < 2) this.fill(this.cx);
  }

  shown(cx) {
    this.fill(cx);
  }

  hidden() {}

  fill(cx) {
    const by = GROUPS[this.by];
    const [period, , days] = PERIODS[this.period];
    const rows = (list) => {
      this.shownRows = list.length;
      this.table.set_empty("Nothing used in this period");
      this.table.set_rows(
        list.map(({ name, tokens, input, output, cache_read: cached, cost, turns }) => ({
          id: name || "none",
          cells: [name || "No project", ...[tokens, input, output, cached].map((n) => ({ text: count(n ?? 0), sort: n ?? 0 })), { text: money(cost), sort: cost ?? 0 }, { text: String(turns ?? 0), sort: turns ?? 0 }],
        })),
      );
    };
    this.cut = false;
    this.indexed = "";
    if (this.by < 2) return rows(breakdown(this.last?.items ?? [], by, period));
    const sql = query(by, days);
    this.indexed = sql;
    rows([]);
    this.table.set_empty("Reading the sessions…");
    ask(
      cx,
      { type: "memory_query", sql, all_projects: true, limit: 100 },
      (said) => {
        if (this.indexed !== sql) return;
        this.cut = said.truncated || said.scope_truncated;
        rows((said.rows ?? []).map(([name, tokens, input, output, cache_read, cost, turns]) => ({ name, tokens, input, output, cache_read, cost, turns })));
      },
      (why) => this.indexed === sql && this.table.set_empty(`The sessions could not be read: ${why}`),
    );
  }

  pick(cx, fields) {
    Object.assign(this, fields);
    this.fill(cx);
    cx.notify();
  }

  render() {
    const { items = [], totals = {}, breakdown: split } = this.state.value ?? {};
    const [period, label] = PERIODS[this.period];
    const total = totals[period];
    const reading = items.some((one) => one.reading);
    const card = (name, value, under) => Card.new().flex_1().spacing("xs").child(Text.new(name).size("sm").ink("muted")).child(Text.new(value).size("xl").weight("semibold")).child(note(under));
    return ScrollArea.new("atlas-usage").child(
      Stack.new()
        .inset("lg")
        .spacing("xl")
        .child(
          Row.new()
            .justify("between")
            .child(SegmentedControl.new("usage-period", PERIODS.map(([, name]) => name)).index(this.period).on_select((period, cx) => this.pick(cx, { period })))
            .child(press("usage-refresh", reading ? "Reading…" : "Refresh", (cx) => ask(cx, { type: "refresh_usage" })).icon("refresh-cw").loading(reading)),
        )
        .child(
          Row.new()
            .align("stretch")
            .spacing("lg")
            .child(card("Tokens", total ? count(total.tokens) : "–", total ? `${count(total.input)} in · ${count(total.output)} out` : "Not reported"))
            .child(card("Cost", total ? money(total.cost) : "–", total ? `${label}, in USD` : "Not reported"))
            .child(card("Cache", total ? count((total.cache_read ?? 0) + (total.cache_write ?? 0)) : "–", total ? `${count(total.cache_read)} read · ${count(total.cache_write)} written` : "Not reported"))
            .child(card("Turns", total ? String(total.turns ?? 0) : "–", `${plural(items.length, "account")}`)),
        )
        .child(
          Section.new("Where it went")
            .child(Row.new().child(SegmentedControl.new("usage-by", GROUPS).index(this.by).on_select((by, cx) => this.pick(cx, { by }))))
            .child(div().h(Math.min(320, 48 + Math.max(2, this.shownRows) * 28)).child(DataTable.new(this.table, `Usage by ${GROUPS[this.by].toLowerCase()}`).density("compact")))
            .child(note(this.by < 2 ? "As the accounts report it." : `From the sessions Atlas has indexed, by UTC day.${this.cut ? " There are more than it shows." : ""}`)),
        )
        .when(split, (el) => el.child(this.split(split, period)))
        .child(
          Section.new("Accounts")
            .count(items.length)
            .when(items.length === 0, (el) => el.child(EmptyState.new("No usage reported yet").icon("chart-pie").description("Refresh to read the accounts on this Mac.")))
            .children(items.map((one) => this.account(one, period)))
            .when(items.length > 0, (el) => el.child(note("A plan’s limits follow the account’s own reset, not the period above."))),
        ),
    );
  }

  split({ parent, subagents, roles = [] }, period) {
    return Section.new("Agents and their subagents").child(
      Card.new()
        .child(KeyValueRow.new("Agents", amount(parent?.[period])))
        .child(KeyValueRow.new("Subagents", amount(subagents?.[period])))
        .children(
          roles.filter((role) => role[`${period}_runs`] > 0).map((role) => KeyValueRow.new(role.name, [plural(role[`${period}_runs`], "run"), role.avg_ms > 0 && `${(role.avg_ms / 1000).toFixed(1)}s each`, amount(role[period])].filter(Boolean).join(" · "))),
        ),
    );
  }

  account(one, period) {
    const own = one.provider || SOURCE[one.source] || one.source || "Provider";
    const name = one.label && one.label !== own ? `${own} · ${one.label}` : own;
    const state =
      one.status === "signed_out" ? "Signed out" : one.status === "no_limits" ? `No plan limits${one.no_limits_why === "other" ? "" : ` (${one.no_limits_why || "API key"})`}` : one.status === "unknown" && !one.reading ? "Not read yet" : "";
    const via = one.source === "codex" ? "Codex app-server" : { status_line: "Claude status line", background: "Background check" }[one.via];
    return Card.new()
      .child(
        Row.new()
          .spacing("sm")
          .child(Icon.new(SOURCE[one.source] ? one.source : "bot"))
          .child(Text.new(name).weight("medium").flex_1().min_w_0())
          .when(one.plan, (el) => el.child(Badge.new(one.plan)))
          .when(one.limit_hit, (el) => el.child(StatusPill.new("danger", "Limit reached")))
          .when(one.failed, (el) => el.child(StatusPill.new("danger", "Could not be read")))
          .when(one.reading, (el) => el.child(StatusPill.new("accent", "Reading"))),
      )
      .children(
        facts([
          ["Status", state],
          ["Read", [via, one.also_count > 0 && plural(one.also_count + 1, "home"), one.age].filter(Boolean).join(" · ")],
          ["Used", one[period] && one.month?.turns !== 0 ? amount(one[period]) : ""],
        ]),
      )
      .children((one.bars ?? []).map((bar) => this.limit(bar, one.stale)))
      .when(one.extra_spend, (el) => el.child(line(one.extra_spend, "warning")))
      .when(one.credits && one.credits !== one.extra_spend, (el) => el.child(KeyValueRow.new("Credits", one.credits)));
  }

  /** A limit of the plan: how much of it is gone, and when it starts again. */
  limit(bar, stale) {
    const known = bar.known && !bar.passed;
    const tone = !known || stale ? "neutral" : bar.used >= 95 ? "danger" : bar.used >= 80 ? "warning" : "success";
    return Row.new()
      .justify("between")
      .spacing("sm")
      .child(Text.new(span(bar)).ink("muted").flex_1().min_w_0())
      .when(bar.resets_at > 0, (el) => el.child(note(`Resets ${moment(bar.resets_at)}`)))
      .child(Badge.new(bar.passed ? "No new data" : known ? `${bar.used}%` : "Unknown").tone(tone));
  }
}
