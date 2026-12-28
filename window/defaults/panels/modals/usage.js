// The usage: what every account used, how much of its limits is left, and which models it went to.

import { Badge, Button, Card, Icon, KeyValueRow, OverlayState, Row, SegmentedControl, Stack, StatusPill, Text } from "deckhand-ui";
import { watch } from "deckhand";
import { send } from "../sidebar/act.js";
import { body, empty, frame, group, header, inside, page, row, toolbar } from "./chrome.js";
import { amount, money, note, words } from "./parts.js";

/** The periods, by their names in the core's view. */
export const PERIODS = [["today", "Today"], ["week", "Last 7 days"], ["month", "Last 30 days"]];
const SOURCES = { pi: ["pi", "pi"], claude: ["Claude Code", "claude"], codex: ["Codex", "codex"], antigravity: ["Antigravity", "antigravity"], copilot: ["Copilot", "copilot"] };

const used = (one) => one ? words(`${amount(one.tokens)} tokens`, money(one.cost)) : "Not reported";

/** What a limit is over: `Weekly`, `5h window`; with its name, when it has one. */
export function spanOf({ name, window_mins: minutes = 0 }) {
  const [days, hours] = [minutes / 1440, minutes / 60];
  const length = minutes === 10080 ? "Weekly" : minutes <= 0 ? "" : `${Number.isInteger(days) ? `${days}d` : Number.isInteger(hours) ? `${hours}h` : `${minutes}m`} window`;
  return words(name, length) || "Limit";
}

/** How long until then, in the one unit that says it. */
export function until(seconds, now = Date.now() / 1000) {
  const minutes = Math.ceil(Math.max(0, seconds - now) / 60);
  return minutes < 60 ? `${minutes}m` : minutes < 60 * 48 ? `${Math.round(minutes / 60)}h` : `${Math.round(minutes / 60 / 24)}d`;
}

/** How an account is, when that is not that it was read. */
function stateOf({ status, no_limits_why: why, reading }) {
  if (status === "signed_out") return "Signed out";
  if (status === "no_limits") return why === "other" ? "No plan limits" : `No plan limits (${why || "API key"})`;
  return status === "unknown" && !reading ? "Not read yet" : "";
}

export class Usage {
  constructor(host) {
    this.host = host;
    this.modal = OverlayState.new("modal");
    this.period = 0; // of the models
    this.state = watch(host.whileOpen("usage", (s) => s.usage ?? {}));
  }

  limit(bar, stale) {
    const known = bar.known && !bar.passed;
    const tone = !known || stale ? "neutral" : bar.used >= 95 ? "danger" : bar.used >= 80 ? "warning" : "success";
    return row({ name: spanOf(bar), quiet: true }, bar.resets_at > 0 && !bar.passed && note(`Resets in ${until(bar.resets_at)}`), Badge.new(bar.passed ? "No new data" : known ? `${bar.used}% used` : "Unknown").tone(tone));
  }

  account(one) {
    const [own, icon] = SOURCES[one.source] ?? [one.source || "Provider", "bot"];
    const [period] = PERIODS[this.period];
    const name = one.provider || own;
    const models = (one.models ?? []).filter((model) => model[period]?.tokens > 0 || model[period]?.cost > 0).toSorted((a, b) => b[period].tokens - a[period].tokens);
    const facts = [["Status", stateOf(one)], ["Used", used(one[period])], ["Credits", one.credits !== one.extra_spend && one.credits], ["Extra spend", one.extra_spend]].filter(([, value]) => value);
    return group(
      "",
      0,
      row(
        { icon: Icon.new(icon).ink("secondary"), name: words(name, one.label !== name && one.label), strong: true },
        !!one.age && note(`Read ${one.age}`),
        !!one.plan && Badge.new(one.plan),
        !!one.limit_hit && StatusPill.new("danger", "Limit reached"),
        !!one.failed && !one.reading && StatusPill.new("danger", "Refresh failed"),
        !!one.reading && StatusPill.new("accent", "Refreshing"),
      ),
      (one.bars ?? []).map((bar) => this.limit(bar, one.stale)),
      inside(Stack.new().children([...facts, ...models.map((model) => [model.model, used(model[period])])].map(([key, value]) => KeyValueRow.new(key, value)))),
    );
  }

  draw(cx) {
    const { items = [], totals = {} } = this.state.value;
    const reading = items.some((one) => one.reading);
    return frame(this.modal, "Usage", "report").child(
      page(
        cx,
        header(cx,
          { id: "usage", icon: "chart-pie", title: "Usage", about: "Accounts on this Mac", close: () => this.host.end("usage") },
          Button.new("usage-refresh").label("Refresh").icon("refresh-cw").variant("primary").loading(reading).on_click(() => void send({ type: "refresh_usage" })),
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
              PERIODS.map(([id, label], index) =>
                Card.new()
                  .flex_1()
                  .spacing("xs")
                  .child(Text.new(label).size("sm").weight(index === this.period ? "semibold" : "normal").ink(index === this.period ? "accent" : "muted"))
                  .child(Text.new(totals[id] ? money(totals[id].cost) : "–").size("xl").weight("semibold").mono())
                  .child(note(totals[id] ? words(`${amount(totals[id].tokens)} tokens`, `${totals[id].turns ?? 0} turns`) : "Not reported")),
              ),
            ),
          !reading && items.some((one) => one.failed) && note("Select Refresh to try again."),
          items.map((one) => this.account(one)),
          items.length === 0 && empty("chart-pie", "No usage reported yet", "Refresh to read the accounts on this Mac."),
        ]),
      ),
    );
  }
}
