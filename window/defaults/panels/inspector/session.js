// What is in front: the document, or the session with what its agents ask and run.

import { Badge, Button, Card, Checkbox, EmptyState, Icon, IconButton, KeyValueRow, Row, Stack, StatusPill, Text, Tooltip } from "deckhand-ui";
import { run } from "deckhand";
import { harnessIcon } from "../../lib/words.js";
import { lacking } from "../settings/model.js";
import { answerTo, fieldOf, writes } from "./answer.js";
import { meter } from "./meter.js";
import { modPane } from "./mods.js";
import { actionsOf, agentContext, allOf, answerOf, crewCount, crewOf, crewState, elapsedOf, ending, factsOf, fillTone, inFront, metaOf, nameOf, shellState, shellsOf } from "./model.js";

/** @import { ActionItem, AgentPanel, AskOption, DockRow, PanelRow, Todo, TaskRow, Tone, ToolRule, ToolsView } from "../../lib/protocol.gen.js" */
/** @import { Agent, Worker, handoffOf } from "./model.js" */

/** How many rows of a list are drawn before the user asks for the rest, and how many runs of a crew. */
const SHOWN = 6;
const RUNS_SHOWN = 3;

const quiet = (text) => Text.new(text).size("sm").ink("muted").wrap();

export function sessionTab(view, cx) {
  const session = view.session.value;
  const doc = view.doc.value;
  if (view.unread.value) {
    view.times([]);
    return Stack.new().inset("md").child(quiet("Not read yet"));
  }
  if (!session) {
    view.times([]);
    return EmptyState.new("No session on screen").icon("terminal").description("Choose a session in the Bridge to see tasks and questions.").action(Button.new("session-new").label("New session").variant("primary").disabled(view.offline.value).on_click(() => run("new_session")));
  }
  const agents = view.agents();
  // over a file of the project's the workers of its agents are out of place
  const working = doc && !doc.own ? [] : inFront(agents, session.tab);
  const crews = working.map((agent) => ({ agent, crew: crewOf(agent.row, view.rows.value), shells: shellsOf(agent.row) }));
  const parts = [
    ...(session.away ? [quiet(`${session.away} is offline. Reconnect in Machines to see live activity.`).ink("warning")] : []),
    ...(doc ? document(doc) : []),
    ...questions(view, agents),
    ...working.flatMap((agent) => todos(view, cx, agent)),
    ...crews.flatMap(({ agent, crew }) => crewGroup(view, cx, agent.tab, crew)),
    ...crews.flatMap(({ agent, shells }) => shellGroup(view, agent.tab, shells)),
    ...working.flatMap((agent) => (agent.shows.panels ?? []).map((panel) => panelGroup(view, cx, agent, panel))),
    ...(doc ? tools(view) : []),
    ...(view.dock.value ? [dock(view, view.dock.value)] : []),
    ...(view.handoff.value.length > 0 ? [handoff(view, view.handoff.value)] : []),
    ...view.panes.value.map((pane) => modPane(view, pane)),
    ...view.missing.value.map((what) => quiet(`${what}: Not read yet`)),
  ];
  view.times(crews.flatMap(({ agent, crew, shells }) => [...crew.flatMap(allOf).map(({ task }) => task), ...shells, ...(agent.shows.panels ?? []).flatMap((panel) => panel.rows)]));
  return Stack.new().spacing("lg").inset("md").children(parts.length > 0 ? parts : [quiet("No activity yet. Tasks, subagents and questions will appear here.")]);
}

// ---- a document ----

function document({ name, page, dirty, open, unsaved }) {
  return [
    Stack.new().spacing("xxs")
      .child(
        Row.new().spacing("sm").align("start")
          .child(Icon.new(page ? "book-open" : "file-text").size("sm").ink("muted"))
          .child(Text.new(name).weight("medium").flex_1().min_w_0().wrap()),
      )
      .child(Row.new().spacing("sm").flex_wrap()
        .when(dirty, (row) => row.child(Badge.new("Modified").tone("accent")))
        .child(Text.new(unsaved === undefined ? `${open} open` : `${open} open · ${unsaved} unsaved`).size("sm").ink("muted"))),
  ];
}

/** Where a tool was switched on. @type {Partial<Record<ToolRule, string>>} */
const SOURCES = { project: "project", template: "template", global: "everywhere", lock: "locked" };

/** The tools that are on where the document is. */
function tools(view) {
  /** @type {ToolsView | undefined} */
  const all = view.tools.value;
  const on = (all?.tools ?? []).filter((tool) => tool.on);
  const why = lacking(all, on, all?.problem);
  if (why === "None") return [];
  return [
    view.group("tools", "Project tools", why ? null : on.length, [
      ...(why ? [quiet(why)] : []),
      ...on.map((tool) =>
        Row.new().spacing("sm").inset("xs", "xxs")
          .child(Text.new(tool.name || tool.tool).size("sm").flex_1().min_w_0().wrap())
          .when(Boolean(SOURCES[tool.why]), (el) => el.child(Text.new(SOURCES[tool.why]).size("xs").ink("muted"))),
      ),
      Row.new().child(Button.new("tools-manage").label("Project tools…").size("sm").variant("ghost").on_click(() => run("show_tools"))),
    ]),
  ];
}

// ---- action items ----

/** @param {Agent[]} agents */
function questions(view, agents) {
  const all = agents.flatMap((agent) => (agent.shows.action_items ?? []).filter(({ state }) => state.state !== "withdrawn").map((item) => ({ agent, item })));
  if (all.length === 0) return [];
  return [view.group("questions", "Action items", `${all.filter(({ item }) => item.state.state === "open").length} open`, all.map(({ agent, item }) => question(view, agent, item)))];
}

/**
 * An agent's question, with the short way to answer it: a choice is sent at once. "Answer…" opens all of
 * it, where nothing goes before Submit. An answer waits for the end of its turn, and until then can be given again: as a
 * whole, so what was chosen and written before goes with every change of it.
 * @param {Agent} agent @param {ActionItem} item
 */
function question(view, agent, item) {
  const { asked } = item;
  const field = fieldOf(agent, item);
  const key = field.slice("item-".length);
  const many = asked.several === true;
  const writing = view.writing?.key === field;
  const answered = answerOf(item);
  const chosen = () => view.chosen.get(field) ?? answered?.chosen ?? new Set();
  /** Sends the choice with the note that is seen beside it: the open field's, else the one that waits. */
  const give = (cx, selected) => view.deliver(cx, field, answerTo(agent, item, selected, writing ? view.field.value().trim() : answered?.text));
  const choose = (cx, i, on) => {
    const next = new Set(many ? chosen() : []);
    if (on) next.add(i);
    else next.delete(i);
    view.chosen.set(field, next);
    cx.notify();
  };
  const note = answered?.text ?? "";
  const options = asked.options ?? [];
  // hidden from this viewer in part: sent back, it would replace what the user wrote
  const hidden = answered?.whole === false;
  const off = hidden || view.sending.has(field) || !view.may("action_item.answer");
  const option = (/** @type {AskOption} */ { label, about }, i) => {
    const on = chosen().has(i);
    // the one choice is the answer, unless a note is being written that goes with it
    const press = (_, cx) => (writing ? choose(cx, i, !on) : give(cx, new Set([i])));
    const control = many
      ? Checkbox.new(`choose-${key}-${i}`).label(label).checked(on).disabled(off).on_change((now, cx) => choose(cx, i, now))
      : Row.new().id(`answer-${key}-${i}`).label(label).selected(on).disabled(off).on_click(press)
          .align("start").spacing("sm").inset("xs")
          .child(Badge.new(String(i + 1)).tone(on ? "accent" : "neutral"))
          .child(Text.new(label).size("sm").weight("medium").flex_1().min_w_0().wrap());
    return Stack.new().spacing("xxs").min_w_0().child(control).when(Boolean(about), (el) => el.child(quiet(about)));
  };
  const about = hidden ? "This answer has text that is hidden here. Change it on the Mac it was written on." : "The agent has not received this answer yet. Answer again to change it.";
  const write = options.length > 0 ? (note ? "Edit note" : "Add a note") : note ? "Edit reply" : "Reply";
  return Card.new().inset("sm").spacing("sm")
    .child(Text.new(asked.question).weight("semibold").wrap())
    .when(Boolean(asked.context), (el) => el.child(Text.new(asked.context).size("sm").ink("secondary").wrap()))
    .when(Boolean(answered), (el) => el.child(StatusPill.new("info", "Queued")).child(quiet(about)))
    .children(options.map(option))
    .when(note !== "" && !writing, (el) => el.child(Text.new(note).size("sm").wrap()))
    .child(
      Row.new().spacing("xs").flex_wrap()
        .when(many, (el) => el.child(Button.new(`answer-${key}`).label("Submit").variant("primary").size("sm").disabled(off || chosen().size === 0).on_click((_, cx) => give(cx, chosen()))))
        .when(!hidden && writes(item), (el) => el.child(view.composer(field, write, (text) => answerTo(agent, item, chosen(), text), { off, from: note, blank: () => chosen().size > 0 })))
        .child(Button.new(`open-${key}`).label(answered ? "Edit answer…" : "Answer…").size("sm").disabled(off).on_click((_, cx) => view.answer.open(cx, agent, item)))
        .child(IconButton.new(`item-tab-${key}`, "arrow-right", "Show the tab").size("sm").disabled(!view.may("tab.focus")).on_click(() => void view.send({ type: "tab.focus", tab: agent.tab }))),
    );
}

// ---- todos, crew, shells and other panels ----

/** The button that shows the rest of a long list, and puts it away again. */
const more = (view, key, label) => Row.new().child(Button.new(`all-${key}`).label(label).size("sm").variant("ghost").on_click((_, cx) => view.toggle(cx, `all:${key}`)));
/** The first `shown` of a list, or all of it, and the way to the others. */
const some = (view, key, all, shown, draw, label = `Show all ${all.length}`) => {
  const whole = view.has(`all:${key}`);
  return [...(whole ? all : all.slice(0, shown)).map(draw), ...(all.length > shown ? [more(view, key, whole ? "Show fewer" : label)] : [])];
};

function todos(view, cx, /** @type {Agent} */ { tab, shows }) {
  const all = shows.todos ?? [];
  if (all.length === 0) return [];
  const key = `panel-${tab}-todos`;
  const whole = view.has(`all:${key}`);
  const done = all.filter(({ state }) => state === "done").length;
  const row = (/** @type {Todo} */ { text, state, doing }) =>
    Row.new().spacing("sm").align("start").inset("xs")
      .child(Icon.new(state === "done" ? "circle-check" : state === "working" ? "arrow-right" : "square").size("sm").ink(state === "done" ? "success" : state === "working" ? "accent" : "muted").mt(2))
      .child(Text.new((state === "working" && doing) || text).size("sm").ink(state === "done" ? "muted" : state === "working" ? "accent" : "primary").weight(state === "working" ? "medium" : "normal").flex_1().min_w_0().wrap());
  return [
    view.group(key, "Todos", `${done}/${all.length}`, [
      meter(cx, done / all.length, "success"),
      ...all.filter(({ state }) => whole || state !== "done").map(row),
      ...(done > 0 ? [more(view, key, `${whole ? "Hide" : "Show"} ${done} completed`)] : []),
    ]),
  ];
}

function crewGroup(view, cx, tab, /** @type {Worker[]} */ crew) {
  if (crew.length === 0) return [];
  const key = `panel-${tab}-crew`;
  const done = crew.filter((one) => crewState(one)[0] === "success").length;
  const card = (/** @type {Worker} */ one) => Card.new().inset("none").spacing("none").children(workers(view, cx, tab, one, 0));
  return [view.group(key, "Crew", crewCount(crew), some(view, key, crew, RUNS_SHOWN, card, `View all ${crew.length}${done > 0 ? ` · ${done} done` : ""}`))];
}

/** A run and, under it, its steps. */
export const workers = (view, cx, tab, /** @type {Worker} */ one, depth) => [worker(view, cx, tab, one, depth), ...one.steps.flatMap((step) => workers(view, cx, tab, step, depth + 1))];

/** One worker: who, for how long, how it is and how full its context is. A click opens its details. */
function worker(view, cx, tab, /** @type {Worker} */ one, depth) {
  const name = nameOf(one);
  const [tone, status] = crewState(one);
  const elapsed = elapsedOf(one.task);
  const meta = metaOf(one);
  const context = agentContext(one.agent);
  const fill = fillTone(context?.ratio ?? 0);
  return Row.new().label(`Details for ${name}`).inset("sm").pl(8 + 10 * Math.min(depth, 3)).align("start")
    .on_click((_, cx) => view.inspect(cx, `${tab}:${one.key}`))
    .child(
      Stack.new().flex_1().min_w_0().spacing("xs")
        .child(
          Row.new().spacing("sm").align("start")
            .child(Icon.new(one.agent ? harnessIcon(one.agent.harness) : "bot").size("sm").ink("secondary").mt(2))
            .child(Text.new(name).size("sm").weight("semibold").flex_1().min_w_0().wrap()),
        )
        .child(
          Row.new().spacing("xs").justify("between").flex_wrap()
            .child(StatusPill.new(tone, status))
            .when(elapsed !== "", (line) => line.child(Text.new(elapsed).size("xs").ink("muted").mono())),
        )
        .when(meta !== "", (el) => el.child(Text.new(meta).size("xs").ink("muted").wrap()))
        .when(context?.ratio > 0, (el) =>
          el.child(
            Row.new().spacing("sm")
              .child(Stack.new().flex_1().min_w_0().child(meter(cx, context.ratio, fill)))
              .child(Text.new(context.short).size("xs").ink(fill === "info" ? "muted" : fill).mono().flex_none()),
          ),
        ),
    );
}

function shellGroup(view, tab, /** @type {TaskRow[]} */ all) {
  if (all.length === 0) return [];
  const key = `panel-${tab}-shells`;
  return [view.group(key, "Background shells", all.length, some(view, key, all, SHOWN, (task) => shell(view, tab, task)))];
}

/** One background shell: its command, and how it is. A click opens its details. @param {TaskRow} task */
function shell(view, tab, task) {
  const [tone, status] = shellState(task);
  return Row.new().label(`Details for ${task.title}`).spacing("sm").inset("xs").align("start")
    .on_click((_, cx) => view.inspect(cx, `${tab}:${task.task}`))
    .child(Icon.new("terminal").size("sm").ink(tone === "neutral" ? "muted" : tone).mt(3))
    .child(
      Stack.new().flex_1().min_w_0().spacing("xxs")
        .child(Tooltip.new(task.title).min_w_0().child(Text.new(task.title).size("sm").mono().truncate()))
        .child(Text.new(`${status} · ${elapsedOf(task)}`).size("xs").ink(tone === "warning" ? "warning" : "muted").wrap()),
    );
}

/** A panel that the agent, or a part of its harness, set. @param {Agent} agent @param {AgentPanel} panel */
function panelGroup(view, cx, agent, panel) {
  const key = `panel-${agent.tab}-own-${panel.panel}`;
  // a row folds away with the one it names; that one says how it begins
  const folds = new Set(panel.rows.map((row) => row.group));
  const isShut = (/** @type {PanelRow} */ row) => folds.has(row.id) && (row.collapsed === true) !== view.has(`fold:${key}:${row.id}`);
  const shut = new Set(panel.rows.filter(isShut).map((row) => row.id));
  const rows = panel.rows.filter((row) => !shut.has(row.group));
  const draw = (/** @type {PanelRow} */ row) => panelRow(view, cx, agent, panel, row, folds.has(row.id) ? { shut: shut.has(row.id), key: `fold:${key}:${row.id}` } : undefined);
  return view.group(key, panel.title || panel.panel, panel.rows.filter((row) => !row.heading).length, some(view, key, rows, SHOWN, draw));
}

/** @param {Agent} agent @param {AgentPanel} panel @param {PanelRow} row @param {{ shut: boolean, key: string } | undefined} fold */
function panelRow(view, cx, agent, panel, row, fold) {
  const key = `${agent.tab}:${panel.panel}:${row.id}`;
  const facts = factsOf(row);
  const actions = actionsOf(row);
  const opens = !fold && (facts.length > 0 || actions.length > 0 || Boolean(row.copy || row.details?.task || row.details?.output));
  const open = opens && view.has(`open:${key}`);
  const name = row.title || row.text || "Untitled";
  const isDone = row.tone === "success";
  const folded = fold ? fold.shut : !open;
  const active = row.tone === "accent" || row.tone === "info";
  const under = row.subtitle || (row.title && row.text !== row.title ? row.text : "");
  const line = Row.new().spacing("sm").align("start").inset("xs")
    .when(!row.heading || Boolean(fold), (el) => el.child(Icon.new(opens || fold ? (folded ? "chevron-right" : "chevron-down") : isDone ? "circle-check" : "square").size("sm").ink(isDone ? "success" : active ? "accent" : "muted").mt(2)))
    .child(
      Stack.new().flex_1().min_w_0().spacing("xxs")
        .child(Text.new(name).size("sm").ink(isDone || row.heading ? "muted" : active ? "accent" : "primary").weight(active ? "medium" : "normal").wrap())
        .when(Boolean(row.badge) && row.badge !== "Done", (el) => el.child(Row.new().child(Badge.new(row.badge).tone(row.tone ?? "neutral"))))
        .when(Boolean(under), (el) => el.child(Text.new(under).size("xs").ink("muted").wrap(open))),
    );
  if (opens || fold) line.label(name).on_click((_, cx) => view.toggle(cx, fold?.key ?? `open:${key}`));
  return Stack.new().pl(12 * Math.min(row.indent ?? 0, 4))
    .child(line)
    .when(row.progress !== undefined, (el) => el.child(meter(cx, row.progress / 100, METERS[row.progress_tone] ?? "info")))
    .when(open, (el) => el.child(opened(view, agent, panel, key, row, facts, actions)));
}
/** @type {Partial<Record<Tone, "success" | "warning" | "danger">>} */
const METERS = { success: "success", warning: "warning", danger: "danger" };

/** What a row says and does once it is opened. @param {Agent} agent @param {AgentPanel} panel @param {PanelRow} row @param {ReturnType<typeof actionsOf>} actions */
function opened(view, agent, panel, key, row, facts, actions) {
  const act = (action, more = {}) => /** @type {const} */ ({ type: "panel.action", agent: agent.shows.agent, panel: panel.panel, rev: panel.rev, row: row.id, ...(action.id && { action: action.id }), ...more });
  const text = (title, value) => Stack.new().spacing("xxs").child(Text.new(title).size("sm").ink("muted")).child(Text.new(ending(value)).size("sm").mono().wrap());
  const off = !view.may("panel.action");
  const { task, output } = row.details ?? {};
  const buttons = actions.map((action) => {
    const id = `row-${key}-${action.id ?? "default"}`;
    if (action.prompt) return view.composer(id, action.label, (text) => act(action, { text }), { off });
    return Button.new(id).label(action.asks_first ? `${action.label}…` : action.label).size("sm")
      .variant(action.tone === "danger" ? "danger" : "secondary")
      .disabled(off)
      .on_click(() => void view.act(act(action)));
  });
  if (row.copy) buttons.push(Button.new(`copy-${key}`).label("Copy").icon("copy").size("sm").on_click((_, cx) => cx.write_to_clipboard(row.copy)));
  return Card.new()
    .children(task ? [text("Task", task)] : [])
    .children(facts.map(([name, value]) => KeyValueRow.new(name, value).stacked()))
    .children(output ? [text("Latest output", output)] : [])
    .when(buttons.length > 0, (el) => el.child(Row.new().spacing("xs").flex_wrap().children(buttons)));
}

// ---- where it is, and where it can go ----

function dock(view, /** @type {DockRow} */ { name, resources }) {
  return view.group(
    "dock",
    `Dry Dock: ${name}`,
    resources.length,
    resources.map(({ resource, live, warning }) =>
      Card.new()
        .child(Row.new().spacing("sm").child(Text.new(`${resource.alias}/`).weight("medium").flex_1().min_w_0().wrap()).child(Badge.new(resource.method)))
        .child(Text.new(resource.source).size("sm").ink("muted").mono().wrap())
        .when(live, (el) => el.child(Text.new(warning || "Changes affect the original.").size("sm").ink("warning").wrap())),
    ),
  );
}

/** Continues the conversation on another machine. @param {ReturnType<typeof handoffOf>} targets */
function handoff(view, targets) {
  return view.group(
    "handoff",
    "Continue on another machine",
    null,
    targets.map(({ label, online, ...to }, i) =>
      Row.new().id(`handoff-${i}`).label(label).spacing("sm").inset("xs", "sm")
        .disabled(!online || !view.may("conversation.resume_copy"))
        .on_click(() => void view.send({ type: "conversation.resume_copy", ...to }))
        .child(Icon.new("external-link").size("sm").ink(online ? "accent" : "muted"))
        .child(Text.new(label).size("sm").flex_1().min_w_0().wrap()),
    ),
  );
}
