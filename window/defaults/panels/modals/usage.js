// The usage: what every account used, how much of its limits is left, and which models it went to.

import { Badge, Button, Card, Icon, KeyValueRow, OverlayState, Row, SegmentedControl, Stack, StatusPill, Text } from "deckhand-ui";
import { watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { plural } from "../../lib/words.js";
import { body, empty, frame, group, header, inside, page, row, toolbar } from "./chrome.js";
import { about, amount, harnessName, iconOf, may, money, note, send, shows, since, unread, words } from "./parts.js";

/** @typedef {import("../../lib/protocol.gen.js").UsageRow} UsageRow */
/** @typedef {import("../../lib/protocol.gen.js").UsageLimit} UsageLimit */

/** The periods, by their names in the core's view. @type {["today" | "week" | "month", string][]} */
export const PERIODS = [["today", "Today"], ["week", "Last 7 days"], ["month", "Last 30 days"]];
/** What an account without a plan goes through. @type {Record<import("../../lib/protocol.gen.js").PaidBy, string>} */
const PAID = { api_key: " (API key)", bedrock: " (Bedrock)", vertex: " (Vertex)", foundry: " (Foundry)", gateway: " (gateway)", other: "" };
/** From when on a limit is no news any more, in milliseconds. */
const OLD = 60 * 60 * 1000;
const read = shows("usage", "tools", "start", "actions");

const used = (/** @type {{ tokens: number, usd: number } | undefined} */ sum) => sum ? words(`${amount(sum.tokens)} tokens`, money(sum.usd)) : "Not reported";

/** What a limit is over: `Weekly`, `5h window`; with its name, when it has one. @param {Pick<UsageLimit, "name" | "minutes">} limit */
export function spanOf({ name, minutes = 0 }) {
  const [days, hours] = [minutes / 1440, minutes / 60];
  const length = minutes === 10080 ? "Weekly" : minutes <= 0 ? "" : `${Number.isInteger(days) ? `${days}d` : Number.isInteger(hours) ? `${hours}h` : `${minutes}m`} window`;
  return words(name, length) || "Limit";
}

/** How long until then, in the one unit that says it. Both in milliseconds. */
export function until(at, now = Date.now()) {
  const minutes = Math.ceil(Math.max(0, at - now) / 60000);
  return minutes < 60 ? `${minutes}m` : minutes < 60 * 48 ? `${Math.round(minutes / 60)}h` : `${Math.round(minutes / 60 / 24)}d`;
}

/** What all the accounts used in a period; nothing when none of them says. @param {readonly UsageRow[]} rows @param {"today" | "week" | "month"} period */
export function totalOf(rows, period) {
  const all = rows.flatMap((one) => one[period] ?? []);
  return all.length > 0 ? all.reduce((sum, one) => ({ tokens: sum.tokens + one.tokens, turns: sum.turns + one.turns, usd: sum.usd + one.usd })) : undefined;
}

/** How an account is, when that is not that it was read. @param {UsageRow} row */
function stateOf({ state, refreshing }) {
  if (state.kind === "signed_out") return "Signed out";
  if (state.kind === "no_limits") return `No plan limits${PAID[state.paid_by] ?? ""}`;
  return state.kind === "not_read" && !refreshing ? "Not read yet" : "";
}

export class Usage {
  constructor(host) {
    this.host = host;
    this.modal = OverlayState.new("modal");
    this.period = 0; // of the models
    /** @type {{ readonly value: ReturnType<typeof read> }} */
    this.state = watch(host.whileOpen("usage", read), shallow);
  }

  /** @param {UsageLimit} limit @param {UsageRow} account */
  limit({ name, minutes, percent, resets = 0 }, { at = 0, problem }) {
    const now = Date.now();
    const passed = resets > 0 && resets <= now && at < resets; // nobody knows any more
    const [known, old] = [percent !== undefined && !passed, Boolean(problem) || now - at > OLD];
    const tone = !known || old ? "neutral" : percent >= 95 ? "danger" : percent >= 80 ? "warning" : "success";
    return row({ name: spanOf({ name, minutes }), quiet: true }, resets > now && note(`Resets in ${until(resets)}`), Badge.new(passed ? "No new data" : known ? `${percent}% used` : "Unknown").tone(tone));
  }

  account(/** @type {UsageRow} */ one) {
    const [period] = PERIODS[this.period];
    const name = one.provider || harnessName(this.state.value, one.harness);
    const models = (one.models ?? []).filter((model) => model[period].tokens > 0 || model[period].usd > 0).toSorted((a, b) => b[period].tokens - a[period].tokens);
    const facts = [["Status", stateOf(one)], ["Used", used(one[period])], ["Credits", one.credits]].filter(([, value]) => value);
    return group(
      "",
      0,
      row(
        { icon: Icon.new(iconOf(one.harness)).ink("secondary"), name: words(name, one.account !== name && one.account), about: one.problem, strong: true },
        one.at !== undefined && note(["", "now"].includes(since(one.at)) ? "Read just now" : `Read ${since(one.at)} ago`),
        !!one.plan && Badge.new(one.plan),
        one.limit_reached && StatusPill.new("danger", "Limit reached"),
        !!one.problem && !one.refreshing && StatusPill.new("danger", "Refresh failed"),
        one.refreshing && StatusPill.new("accent", "Refreshing"),
      ),
      (one.limits ?? []).map((limit) => this.limit(limit, one)),
      inside(Stack.new().children([...facts, ...models.map((model) => [model.model, used(model[period])])].map(([key, value]) => KeyValueRow.new(key, value)))),
    );
  }

  /** What the subagents used beside the others: it is in the accounts' numbers already. */
  roles() {
    const [period] = PERIODS[this.period];
    const roles = (this.state.value.usage?.roles ?? []).filter((one) => one[period].runs > 0);
    if (!roles.some((one) => one.role)) return null;
    const facts = roles.map(({ role, average_ms: ms, [period]: sum }) => KeyValueRow.new(role ?? "Parent", words(plural(sum.runs, "run"), used(sum), ms !== undefined && `${Math.round(ms / 1000)}s on average`)));
    return group("Parent vs Subagents", 0, inside(Stack.new().children(facts)));
  }

  draw(cx) {
    const v = this.state.value;
    const rows = v.usage?.rows ?? [];
    const refreshing = rows.some((one) => one.refreshing);
    return frame(this.modal, "Usage", "report").child(
      page(
        cx,
        header(cx,
          { id: "usage", icon: "chart-pie", title: "Usage", about: about(v.offline, "Accounts on this Mac"), close: () => this.host.end("usage") },
          Button.new("usage-refresh").label("Refresh").icon("refresh-cw").variant("primary").loading(refreshing).disabled(!may(v, "usage.refresh")).on_click(() => void send({ type: "usage.refresh" })),
        ),
        toolbar(
          note("Account activity"),
          SegmentedControl.new("usage-models", PERIODS.map(([, label]) => label))
            .index(this.period)
            .on_select((index, cx) => {
              this.period = index;
              cx.notify();
            }),
        ),
        body("usage-accounts", [
          Row.new()
            .align("stretch")
            .spacing("md")
            .children(
              PERIODS.map(([id, label], index) => {
                const total = totalOf(rows, id);
                return Card.new()
                  .flex_1()
                  .spacing("xs")
                  .child(Text.new(label).size("sm").weight(index === this.period ? "semibold" : "normal").ink(index === this.period ? "accent" : "muted"))
                  .child(Text.new(total ? money(total.usd) : "–").size("xl").weight("semibold").mono())
                  .child(note(total ? words(`${amount(total.tokens)} tokens`, `${total.turns} turns`) : v.usage ? "Not reported" : "Not read yet"));
              }),
            ),
          !refreshing && rows.some((one) => one.problem) && note("Select Refresh to try again."),
          rows.map((one) => this.account(one)),
          this.roles(),
          !v.usage && unread("chart-pie"),
          v.usage && rows.length === 0 && empty("chart-pie", "No usage reported yet", "Refresh to read the accounts on this Mac."),
        ]),
      ),
    );
  }
}
