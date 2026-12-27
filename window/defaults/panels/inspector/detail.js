// All that is known of one worker of the crew, or of one background shell, over the window.

import { Button, Card, FormModal, Icon, KeyValueRow, Row, Section, Stack, StatusPill, Text } from "deckhand-ui";
import { harnessIcon } from "../../lib/words.js";
import { meter } from "./meter.js";
import { agentContext, allOf, crewDetails, crewOf, crewState, elapsedOf, ending, fillTone, inFront, nameOf, shellDetails, shellsOf } from "./model.js";
import { workers } from "./session.js";

/** @import { Command, TaskRow } from "../../lib/protocol.gen.js" */
/** @import { Worker } from "./model.js" */

/** What is inspected, as it is now; undefined once it is no longer listed. @returns {{ worker?: Worker, task?: TaskRow } | undefined} */
function find(view) {
  for (const { tab, row } of inFront(view.agents(), view.session.value?.tab)) {
    const worker = crewOf(row, view.rows.value).flatMap(allOf).find((one) => `${tab}:${one.key}` === view.inspected);
    const task = shellsOf(row).find((one) => `${tab}:${one.task}` === view.inspected);
    if (worker || task) return { worker, task };
  }
  return undefined;
}

export function detail(view, cx) {
  const found = view.details.is_open() ? find(view) : undefined;
  const title = !found ? "No longer listed" : found.worker ? nameOf(found.worker) : "Background shell";
  const modal = FormModal.new(view.details, title).width(found ? 560 : 400).submit_label("Done").on_submit(() => void view.details.commit())
    .on_close((_, cx) => cx.notify());
  if (!found) return modal.child(Text.new("It finished, or left its panel.").ink("muted").wrap());
  return modal.children(found.worker ? worker(view, cx, found.worker) : shell(found.task));
}

const factRows = (facts) => (facts.length > 0 ? [Stack.new().children(facts.map(([name, value]) => KeyValueRow.new(name, value)))] : []);

const output = (text) => (text ? [Section.new("Latest output").child(Card.new().child(Text.new(ending(text)).wrap().size("sm").mono()))] : []);

/** @param {Worker} one */
function worker(view, cx, one) {
  const { task, agent, steps } = one;
  const [tone, status] = crewState(one);
  const ratio = agentContext(agent)?.ratio ?? 0;
  const said = agent?.last_message;
  return [
    Row.new().spacing("sm")
      .children(agent ? [Icon.new(harnessIcon(agent.harness)), Text.new(view.harnesses.value?.find((one) => one.harness === agent.harness)?.name ?? agent.harness).ink("secondary")] : [])
      .child(StatusPill.new(tone, status))
      .child(Stack.new().flex_1())
      .child(Text.new(elapsedOf(task)).size("sm").ink("muted").mono()),
    ...factRows(crewDetails(one)),
    ...(ratio > 0 ? [meter(cx, ratio, fillTone(ratio))] : []),
    ...(steps.length > 0 ? [Section.new("Steps").count(steps.length).children(steps.flatMap((step) => workers(view, cx, view.inspected.split(":")[0], step, 0)))] : []),
    ...(said ? [Section.new("Last message").child(Text.new(said).wrap())] : []),
    ...output(task?.last_output),
    ...buttons(view, one),
  ];
}

/** @param {TaskRow} task */
const shell = (task) => [Card.new().child(Text.new(ending(task.title)).size("sm").mono().wrap()), ...factRows(shellDetails(task)), ...output(task.last_output)];

/**
 * A worker is watched and stopped here; its session directs the work, so nothing is written to it. Only one that Deckhand
 * started has a tab, or can be stopped by itself.
 */
function buttons(view, /** @type {Worker} */ { agent }) {
  if (!agent) return [];
  const button = (id, label, variant, /** @type {Command} */ request) =>
    Button.new(`detail-${agent.agent}-${id}`).label(label).variant(variant).disabled(!view.may(request.type))
      .on_click(() => {
        view.details.commit();
        void view.send(request);
      });
  const all = [
    ...(agent.tab ? [button("open", "Open its tab", "secondary", { type: "tab.focus", tab: agent.tab })] : []),
    ...(agent.activity.state !== "exited" && agent.activity.state !== "not_started" ? [button("stop", "Stop", "danger", { type: "agent.stop", agent: agent.agent })] : []),
  ];
  return all.length > 0 ? [Row.new().spacing("xs").flex_wrap().children(all)] : [];
}
