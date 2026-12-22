// The usage: what every account used, how much of its limits is left, and which models it went to.

import { Badge, Card, EmptyState, FormModal, Icon, KeyValueRow, OverlayState, Row, ScrollArea, Section, SegmentedControl, Stack, StatusPill, Text } from "deckhand-ui";
import { watch } from "deckhand";
import { send } from "../sidebar/act.js";
import { amount, money, note, words } from "./parts.js";

/** The periods, by their names in the core's view. */
export const PERIODS = [["today", "Today"], ["week", "Last 7 days"], ["month", "Last 30 days"]];
const SOURCES = { pi: ["pi", "pi"], claude: ["Claude Code", "claude"], codex: ["Codex", "codex"], antigravity: ["Antigravity", "antigravity"], copilot: ["Copilot", "copilot"] };

const used = (one) => words(`${amount(one?.tokens)} tokens`, money(one?.cost));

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
    this.modal = OverlayState.new("modal");
    this.period = 0; // of the models
    this.state = watch(host.whileOpen("usage", (s) => s.usage ?? {}));
  }

  limit(bar, stale) {
    const known = bar.known && !bar.passed;
    const tone = !known || stale ? "neutral" : bar.used >= 95 ? "danger" : bar.used >= 80 ? "warning" : "success";
    return Row.new()
      .spacing("sm")
      .child(Text.new(spanOf(bar)).ink("secondary").flex_1().min_w_0())
      .when(bar.resets_at > 0 && !bar.passed, (row) => row.child(note(`Resets in ${until(bar.resets_at)}`)))
      .child(Badge.new(bar.passed ? "No new data" : known ? `${bar.used}% used` : "Unknown").tone(tone));
  }

  account(one) {
    const [own, icon] = SOURCES[one.source] ?? [one.source || "Provider", "bot"];
    const [period] = PERIODS[this.period];
    const name = one.provider || own;
    const models = (one.models ?? []).filter((model) => model[period]?.tokens > 0 || model[period]?.cost > 0).toSorted((a, b) => b[period].tokens - a[period].tokens);
    const facts = [["Status", stateOf(one)], ["Used", used(one[period])], ["Credits", one.credits !== one.extra_spend && one.credits], ["Extra spend", one.extra_spend]].filter(([, value]) => value);
    return Card.new()
      .spacing("sm")
      .child(
        Row.new()
          .spacing("sm")
          .child(Icon.new(icon))
          .child(Text.new(words(name, one.label !== name && one.label)).weight("medium").flex_1().min_w_0())
          .when(!!one.age, (row) => row.child(note(`Read ${one.age}`)))
          .when(!!one.plan, (row) => row.child(Badge.new(one.plan)))
          .when(!!one.limit_hit, (row) => row.child(StatusPill.new("danger", "Limit reached")))
          .when(!!one.failed, (row) => row.child(StatusPill.new("danger", "Could not be read")))
          .when(!!one.reading, (row) => row.child(StatusPill.new("accent", "Reading"))),
      )
      .children((one.bars ?? []).map((bar) => this.limit(bar, one.stale)))
      .children(facts.map(([key, value]) => KeyValueRow.new(key, value)))
      .children(models.map((model) => KeyValueRow.new(model.model, used(model[period]))));
  }

  draw() {
    const { items = [], totals = {} } = this.state.value;
    const reading = items.some((one) => one.reading);
    return FormModal.new(this.modal, "Usage")
      .description("What the accounts on this Mac used. A plan's limits follow the account's own reset.")
      .width(880)
      .submit_label("Refresh")
      .submitting(reading)
      .on_submit(() => void send({ type: "refresh_usage" }))
      .child(
        Stack.new()
          .h(560)
          .spacing("lg")
          .child(
            Row.new()
              .flex_none()
              .align("stretch")
              .spacing("md")
              .children(
                PERIODS.map(([id, label]) =>
                  Card.new()
                    .flex_1()
                    .spacing("xs")
                    .child(note(label))
                    .child(Text.new(totals[id] ? money(totals[id].cost) : "–").size("xl").weight("semibold"))
                    .child(note(totals[id] ? words(`${amount(totals[id].tokens)} tokens`, `${totals[id].turns ?? 0} turns`) : "Not reported")),
                ),
              ),
          )
          .child(
            ScrollArea.new("usage-accounts").child(
              Section.new("Accounts")
                .count(items.length)
                .spacing("md")
                .action(
                  SegmentedControl.new("usage-models", PERIODS.map(([, label]) => label))
                    .index(this.period)
                    .on_select((index, cx) => {
                      this.period = index;
                      cx.notify();
                    }),
                )
                .children(items.map((one) => this.account(one)))
                .when(items.length === 0, (section) => section.child(Stack.new().h(240).flex_none().child(EmptyState.new("No usage reported yet").icon("chart-pie").description("Refresh to read the accounts on this Mac.")))),
            ),
          ),
      );
  }
}
