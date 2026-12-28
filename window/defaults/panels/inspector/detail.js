// All that is known of one worker of the crew, or of one background shell, over the window.

import { Button, Card, FormModal, Icon, KeyValueRow, Row, Section, Stack, StatusPill, Text } from "deckhand-ui";
import { meter } from "./meter.js";
import { ENDS, actionsOf, crewActions, crewDetails, crewFacts, crewOf, crewState, elapsedOf, fillTone, harnessIcon, harnessName, inFront, nameOf, panelKind, shellDetails, shellFacts, shellsOf } from "./model.js";
import { TEXT_MAX } from "./session.js";

/** What is inspected, as it is now: `{ kind, agent, panel, entry }`; undefined once it left its panel. */
function find(view) {
  const flat = (entries) => entries.flatMap((entry) => [entry, ...flat(entry.steps)]);
  for (const agent of inFront(view.agents.value ?? [], view.session.value?.tab)) {
    for (const panel of agent.panels ?? []) {
      const kind = panelKind(panel);
      const entries = kind === "crew" ? flat(crewOf(panel).runs) : kind === "shells" ? shellsOf(panel).shells : [];
      const entry = entries.find((one) => `${agent.tab}:${one.key}` === view.inspected);
      if (entry) return { kind, agent, panel, entry };
    }
  }
  return undefined;
}

export function detail(view, cx) {
  const found = view.details.is_open() ? find(view) : undefined;
  const title = !found ? "No longer listed" : found.kind === "crew" ? nameOf(found.entry.row) : "Background shell";
  const writing = found && view.mayAct.value && view.writing && actionsOf(found.entry.row).some((action) => action.prompt && view.writing.key === `${writingKey(view)}${action.id}`);
  const modal = FormModal.new(view.details, title)
    .width(found ? 560 : 400)
    .submit_label(writing ? "Send" : "Done")
    .submit_disabled(Boolean(writing) && (view.sending || !view.field.value().trim()))
    // Enter in the field of a reply is the form's
    .on_submit((cx) => void (writing ? view.submit(cx) : view.details.commit()))
    .on_close((_, cx) => {
      if (view.writing?.key.startsWith(writingKey(view))) view.write(cx);
      cx.notify();
    });
  if (!found) return modal.child(Text.new("It finished, or left its panel.").ink("muted").wrap());
  return modal.children(found.kind === "crew" ? worker(view, cx, found) : shell(view, found));
}

const writingKey = (view) => `detail-${view.inspected}-`;

const factRows = (facts) => (facts.length > 0 ? [Stack.new().children(facts.map(([name, value]) => KeyValueRow.new(name, value)))] : []);

/** A text as a whole: the dialog scrolls. Of a very long one, its end. */
function block(title, text, mono = false) {
  if (!text) return [];
  const body = Text.new(text.length > TEXT_MAX ? `…${text.slice(-TEXT_MAX)}` : text).wrap();
  return [Section.new(title).child(mono ? Card.new().child(body.size("sm").mono()) : body)];
}

function worker(view, cx, { agent, panel, entry }) {
  const { row, steps, notes } = entry;
  const { ratio, todos } = crewFacts(row);
  const [tone, status] = crewState(row);
  return [
    Row.new()
      .spacing("sm")
      .child(Icon.new(harnessIcon(agent.harness)))
      .child(Text.new(harnessName(agent.harness)).ink("secondary"))
      .when(status !== "", (el) => el.child(StatusPill.new(tone, status)))
      .child(Stack.new().flex_1())
      .child(Text.new(elapsedOf(row)).size("sm").ink("muted").mono()),
    ...block("Task", row.task || row.subtitle),
    ...factRows(crewDetails(entry)),
    ...(ratio > 0 ? [meter(cx, ratio, fillTone(ratio))] : []),
    ...(steps.length > 0 ? [Section.new("Steps").count(steps.length).children(steps.map((step) => stepRow(view, agent, step)))] : []),
    ...(notes.length > 0 ? [Section.new(todos ? `Todos ${todos}` : "Todos").children(notes.map((note) => Text.new(note).size("sm").wrap()))] : []),
    ...block("Latest output", row.output, true),
    ...buttons(view, agent, panel, row, crewActions(entry)),
  ];
}

/** A step of the run: a click goes on to its own details. */
function stepRow(view, agent, { key, row }) {
  const [tone, status] = crewState(row);
  const { model } = crewFacts(row);
  return Row.new()
    .label(`Details for ${nameOf(row)}`)
    .spacing("sm")
    .inset("xs")
    .on_click((_, cx) => view.inspect(cx, `${agent.tab}:${key}`))
    .child(Stack.new().spacing("xxs").flex_1().min_w_0()
      .child(Text.new(nameOf(row)).size("sm").weight("medium").wrap())
      .when(Boolean(model), (el) => el.child(Text.new(model).size("xs").ink("muted").wrap())))
    .when(status !== "", (el) => el.child(StatusPill.new(tone, status)))
    .child(Text.new(elapsedOf(row)).size("xs").ink("muted").mono());
}

function shell(view, { agent, panel, entry }) {
  const { row } = entry;
  return [
    Card.new().child(Text.new(row.task || shellFacts(entry).command).size("sm").mono().wrap()),
    ...factRows(shellDetails(entry)),
    ...block("Latest output", row.output, true),
    ...buttons(view, agent, panel, row, actionsOf(row)),
  ];
}

/** A row's own actions. Each is done with the dialog, but a reply, which is written in it. */
function buttons(view, agent, panel, row, actions) {
  if (actions.length === 0) return [];
  const may = view.mayAct.value;
  const act = (action, more = {}) => /** @type {const} */ ({ type: "panel.action", tab_id: agent.tab, panel: panel.id, row: row.id, action: action.id, ...more });
  const button = (action) => {
    const id = `${writingKey(view)}${action.id}`;
    if (action.prompt && may) return view.composer(id, action.label, (text) => act(action, { text }));
    return Button.new(id)
      .label(action.asks ? `${action.label}…` : action.label)
      .variant(ENDS.has(action.id) ? "danger" : "secondary")
      .disabled(!may)
      .on_click(() => {
        view.details.commit();
        void view.send(act(action));
      });
  };
  return [Row.new().spacing("xs").flex_wrap().children(actions.map(button))];
}
