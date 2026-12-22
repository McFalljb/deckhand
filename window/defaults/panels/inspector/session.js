// What is in front: the document, or the session with what its agents ask and run.

import { Badge, Button, Card, Checkbox, EmptyState, Icon, IconButton, KeyValueRow, Row, Stack, StatusPill, Switch, Text } from "deckhand-ui";
import { run, setUi, toast } from "deckhand";
import { meter } from "./meter.js";
import {
  ENDS, actionsOf, badgeText, crewCount, crewFacts, crewOf, crewState, elapsedOf, entriesOf, factsOf, fillTone, harnessIcon, harnessName, inFront, isDone, metaOf, nameOf, panelKind, panelTitle, panesOf,
  processName, rowTone, shellFacts, shellsOf,
} from "./model.js";
import { modPane } from "./mods.js";

/** How many rows of an agent's panel are drawn before the user asks for the rest, and how many runs of its crew. */
const SHOWN = 6;
const RUNS_SHOWN = 3;
/** How much of a task or an output is drawn, from its end. */
export const TEXT_MAX = 4000;
/** The order of an agent's panels. */
const KINDS = ["todos", "crew", "shells", "other"];

export function sessionTab(view, cx) {
  const session = view.session.value;
  const doc = view.doc.value;
  if (!session && !doc) {
    return EmptyState.new("No session on screen").icon("terminal").description("What a session is, and what its agents ask and run, is shown here.").action(Button.new("session-new").label("New session").variant("primary").on_click(() => run("new_session")));
  }
  const agents = !session || session.offline ? [] : view.agents.value;
  // over a file of the project's the workers of its agents are out of place
  const panels = doc && !doc.own ? [] : inFront(agents, session?.tab).flatMap((agent) => (agent.panels ?? []).map((panel) => ({ agent, panel, kind: panelKind(panel) })));
  return Stack.new()
    .spacing("lg")
    .inset("md")
    .children(session ? [heading(view, session)] : [])
    .children(doc ? document(view, doc) : [])
    .children(questions(view, agents))
    .children(KINDS.flatMap((kind) => panels.filter((one) => one.kind === kind).map(({ agent, panel }) => GROUPS[kind](view, cx, agent, panel))))
    .children(outline(view))
    .children(doc ? tools(view) : [])
    .children(session?.dock ? [dock(view, session.dock)] : [])
    .children(session?.handoff?.length > 0 ? [handoff(view, session.handoff)] : [])
    .children(panesOf(view.mods.value ?? []).map((pane) => modPane(view, pane)))
    .children(session ? [view.group("details", "Details", null, details(view, session))] : []);
}

function heading(view, session) {
  const local = session.machine === "" && session.cwd !== "";
  // a session is read once each of its unread tabs is, and unread by the tab on screen
  const unseen = view.unseen.value ?? [];
  const read = unseen.length > 0;
  const mark = () => (read ? unseen : [session.tab]).forEach((tab_id) => void view.send({ type: "set_unread", tab_id, unread: !read }));
  const act = (id, icon, label, on_click) => IconButton.new(id, icon, label).size("sm").variant("ghost").on_click(on_click);
  // ("tree" is the Explorer over the session's own panes: panels/ide/model.js)
  const files = () => setUi(view.ide.value ? { ide_open: false } : { ide_open: true, ide_tab: "tree" });
  return Stack.new()
    .spacing("xs")
    .child(
      Row.new()
        .spacing("xxs")
        .child(Text.new(session.title).weight("medium").flex_1().min_w_0())
        .child(act("session-ide", "file-text", view.ide.value ? "Close the files" : "Show the files", files).selected(view.ide.value === true).disabled(!local))
        .child(act("session-copy", "copy", "Copy the folder's path", (_, cx) => {
          cx.write_to_clipboard(session.cwd);
          toast("Path copied", "success");
        }).disabled(session.cwd === ""))
        .child(act("session-reveal", "folder-open", "Show the folder in Finder", () => void view.send({ type: "reveal_in_finder", path: session.cwd })).disabled(!local))
        .child(act("session-read", read ? "check" : "bell", read ? "Mark read" : "Mark unread", mark).disabled(!read && !session.marks)),
    )
    .when(session.offline, (el) => el.child(Text.new(`${session.machine} is offline. Connect it again to see what runs now.`).size("sm").ink("muted").wrap()));
}

// ---- a document ----

function document(view, { name, kind, dirty, open, unsaved }) {
  return [
    Stack.new()
      .spacing("xxs")
      .child(
        Row.new()
          .spacing("sm")
          .child(Icon.new(kind === "markdown" ? "book-open" : kind === "changes" ? "replace" : "file-text").size("sm").ink("muted"))
          .child(Text.new(name).weight("medium").flex_1().min_w_0())
          .when(dirty, (el) => el.child(Badge.new("Modified").tone("accent"))),
      )
      .when(open > 0, (el) => el.child(Text.new(`${open} open · ${unsaved} unsaved`).size("sm").ink("muted"))),
  ];
}

/** The outline of the document in front: a click goes to its line. */
function outline(view) {
  const symbols = view.outline.value ?? [];
  const { tab } = view.session.value ?? { tab: view.doc.value?.id };
  if (symbols.length === 0) return [];
  return [
    view.group("outline", "Outline", symbols.length, [
      Stack.new().children(
        symbols.map(({ name, line, depth }) =>
          Row.new()
            .spacing("sm")
            .inset("xs", "xxs")
            .label(`${name}, line ${line}`)
            .on_click(() => void view.send({ type: "goto", tab_id: view.doc.value?.id ?? tab, line }))
            .child(Text.new(name).size("sm").ink(depth > 0 ? "secondary" : "primary").flex_1().min_w_0().pl(12 * Math.min(depth ?? 0, 4)))
            .child(Text.new(String(line)).size("xs").ink("muted").mono()),
        ),
      ),
    ]),
  ];
}

/** The tools that are on where the document is. */
function tools(view) {
  const on = view.tools.value ?? [];
  if (on.length === 0) return [];
  return [
    view.group("tools", "Project tools", on.length, [
      ...on.map((tool) =>
        Row.new()
          .spacing("sm")
          .inset("xs", "xxs")
          .child(Text.new(tool.name || tool.id).size("sm").flex_1().min_w_0())
          .when(Boolean(tool.here.source), (el) => el.child(Text.new(tool.here.source).size("xs").ink("muted"))),
      ),
      Row.new().child(Button.new("tools-manage").label("Project tools…").size("sm").variant("ghost").on_click(() => run("show_tools"))),
    ]),
  ];
}

function details(view, session) {
  /** @type {[string, string, boolean?][]} */
  const facts = [
    ["Harness", session.harness && harnessName(session.harness)],
    ["Model", session.model],
    ["Version", session.version, true],
    ["Project", session.project],
    [session.worktree ? "Worktree" : "Branch", session.branch, true],
    ["Folder", session.cwd, true],
    ["Machine", session.machine],
    ["Tabs", String(session.tabs)],
    ["Active tab", session.tab_title],
    ["Process", processName(session.process)],
  ];
  const rows = facts.filter(([, value]) => value).map(([key, value, mono]) => KeyValueRow.new(key, value).mono(mono === true));
  return session.peer ? [...rows, muteSwitch(view, session.tab, session.muted)] : rows;
}

/** Whether other agents may write to a tab. */
export const muteSwitch = (view, tab, muted) => Switch.new(`mute-${tab}`).label("Mute peer messages").checked(muted).on_change((on) => void view.send(/** @type {any} */ ({ type: "peer_set_mute", tab_id: tab, muted: on }))); // (see peers.js)

// ---- action items ----

function questions(view, agents) {
  const all = agents.flatMap((agent) => (agent.action_items ?? []).map((item) => ({ agent, item })));
  if (all.length === 0) return [];
  return [view.group("questions", "Action items", `${all.filter(({ item }) => item.status === "open").length} open`, all.map(({ agent, item }) => question(view, agent, item)))];
}

/** What a question's draft is kept by: another revision of it is another question. */
export const fieldOf = (agent, item) => `item-${agent.tab}-${item.id}-${item.rev}`;

/** The answer that waits for the agent, if one does. */
export const queuedOf = (view, agent, item) => view.queued.value?.[`${agent.tab}:${item.id}:${item.rev}`];

/** @param {number[]} selected @returns {import("deckhand").Command} */
export const answerTo = (agent, item, selected, text) => ({ type: "action_item_answer", tab_id: agent.tab, item_id: item.id, rev: item.rev, selected: selected.length > 0 ? selected : undefined, text: text || undefined });

/**
 * An agent's question, with the short way to answer it: a choice is sent at once. "Answer…" opens all of
 * it, where nothing goes before Submit. An answer waits for the end of its turn, and until then can be given again: as a
 * whole, so what was chosen and written before goes with every change of it.
 */
function question(view, agent, item) {
  const key = `${agent.tab}-${item.id}-${item.rev}`;
  const field = fieldOf(agent, item);
  const many = item.mode === "multi";
  const writing = view.writing?.key === field;
  // (as they are when it is sent, not when the field was opened)
  const queued = () => queuedOf(view, agent, item);
  const chosen = () => view.chosen.get(field) ?? new Set(queued()?.selected);
  const answer = (selected, text) => answerTo(agent, item, selected, text);
  const picked = () => [...chosen()].sort((a, b) => a - b);
  /** Sends the choice with the note that is seen beside it: the open field's, else the one that waits. */
  const give = (cx, selected) => view.deliver(cx, field, answer(selected, writing ? view.field.value().trim() : queued()?.text));
  const choose = (cx, i, on) => {
    const next = new Set(many ? chosen() : []);
    if (on) next.add(i);
    else next.delete(i);
    view.chosen.set(field, next);
    cx.notify();
  };
  const note = queued()?.text ?? "";
  const options = item.options ?? [];
  // hidden from this viewer in part: sent back, it would replace what the user wrote
  const redacted = queued()?.redacted === true;
  const off = redacted || view.sending || !view.mayAnswer.value;
  const option = ({ label, description }, i) => {
    const on = chosen().has(i);
    // the one choice is the answer, unless a note is being written that goes with it
    const press = (_, cx) => (writing ? choose(cx, i, !on) : give(cx, [i]));
    const control = many
      ? Checkbox.new(`choose-${key}-${i}`).label(label).checked(on).disabled(off).on_change((now, cx) => choose(cx, i, now))
      : Button.new(`answer-${key}-${i}`).label(label).selected(on).disabled(off || item.mode === "open").on_click(press);
    return Stack.new().spacing("xxs").align("start").child(control).when(Boolean(description), (el) => el.child(Text.new(description).size("sm").ink("muted").wrap()));
  };
  const about = redacted
    ? "This answer has text that is hidden here. Change it on the Mac it was written on."
    : `The agent has not received this answer yet. ${queued() ? "Answer again to change it." : "Another answer replaces it."}`;
  const write = options.length > 0 ? (note ? "Edit note" : "Add a note") : note ? "Edit reply" : "Reply";
  return Card.new()
    .child(Text.new(item.title).weight("medium").wrap())
    .when(Boolean(item.context), (el) => el.child(Text.new(item.context).size("sm").ink("secondary").wrap()))
    .when(item.status !== "open", (el) => el.child(StatusPill.new("info", "Queued")).child(Text.new(about).size("sm").ink("muted").wrap()))
    .children(options.map(option))
    .when(note !== "" && !writing, (el) => el.child(Text.new(note).size("sm").wrap()))
    .child(
      Row.new()
        .spacing("xs")
        .flex_wrap()
        .when(many, (el) => el.child(Button.new(`answer-${key}`).label("Submit").variant("primary").size("sm").disabled(off || chosen().size === 0).on_click((_, cx) => give(cx, picked()))))
        .when(!off && (item.free_text || item.mode === "open"), (el) => el.child(view.composer(field, write, (text) => answer(picked(), text), note, () => chosen().size > 0)))
        .child(Button.new(`open-${key}`).label(item.status === "open" ? "Answer…" : "Edit answer…").size("sm").disabled(off).on_click((_, cx) => view.answer.open(cx, agent, item)))
        .child(jump(view, agent.tab, `item-tab-${key}`)),
    );
}

const jump = (view, tab, id) => IconButton.new(id, "arrow-right", "Show the tab").size("sm").on_click(() => void view.send({ type: "focus_tab", tab_id: tab }));

// ---- todos, crew, shells and other panels ----

/** The button that shows the rest of a long list, and puts it away again. */
const more = (view, key, label) => Row.new().child(Button.new(`all-${key}`).label(label).size("sm").variant("ghost").on_click((_, cx) => view.toggle(cx, `all:${key}`)));

const groupKey = (agent, panel) => `panel-${agent.tab}-${panel.id}`;

const GROUPS = {
  todos(view, cx, agent, panel) {
    const key = groupKey(agent, panel);
    const entries = entriesOf(panel);
    const open = entries.filter(({ row }) => !isDone(row));
    const done = entries.length - open.length;
    const whole = view.has(`all:${key}`);
    return view.group(key, panelTitle(panel), `${done}/${entries.length}`, [
      ...(entries.length > 0 ? [meter(cx, done / entries.length, "success")] : []),
      ...(whole ? entries : open).map((entry) => panelRow(view, agent, panel, entry)),
      ...(done > 0 ? [more(view, key, `${whole ? "Hide" : "Show"} ${done} completed`)] : []),
    ]);
  },

  crew(view, cx, agent, panel) {
    const key = groupKey(agent, panel);
    const { runs, more: lines } = crewOf(panel);
    const whole = view.has(`all:${key}`);
    const done = runs.filter(({ row }) => crewState(row)[0] === "success").length;
    return view.group(key, panelTitle(panel), crewCount(runs), [
      ...(whole ? runs : runs.slice(0, RUNS_SHOWN)).map((entry) => Card.new().inset("none").spacing("none").children(workers(view, cx, agent, entry))),
      ...lines.map((line) => Text.new(line).size("sm").ink("muted").wrap()),
      ...(runs.length > RUNS_SHOWN ? [more(view, key, whole ? "Show fewer" : `View all ${runs.length}${done > 0 ? ` · ${done} done` : ""}`)] : []),
    ]);
  },

  shells(view, _cx, agent, panel) {
    const { shells, rest } = shellsOf(panel);
    return view.group(groupKey(agent, panel), panelTitle(panel), shells.length, [Stack.new().children([...shells.map((entry) => shell(view, agent, entry)), ...rest.map((entry) => panelRow(view, agent, panel, entry))])]);
  },

  other(view, _cx, agent, panel) {
    const key = groupKey(agent, panel);
    const entries = entriesOf(panel);
    const whole = view.has(`all:${key}`);
    return view.group(key, panelTitle(panel), entries.length, [
      ...(whole ? entries : entries.slice(0, SHOWN)).map((entry) => panelRow(view, agent, panel, entry)),
      ...(entries.length > SHOWN ? [more(view, key, whole ? "Show fewer" : `Show all ${entries.length}`)] : []),
    ]);
  },
};

/** A run and, under it, its steps. */
const workers = (view, cx, agent, entry) => [worker(view, cx, agent, entry), ...entry.steps.flatMap((step) => workers(view, cx, agent, step))];

/** One worker: who, for how long, how it is and what it works on. A click opens its details. */
function worker(view, cx, agent, { key, row }) {
  const name = nameOf(row);
  const { used, limit, ratio } = crewFacts(row);
  const [tone, status] = crewState(row);
  const elapsed = elapsedOf(row);
  const meta = metaOf(row);
  const tight = ratio >= 0.8;
  return Row.new()
    .label(`Details for ${name}`)
    .inset("sm")
    .pl(8 + 16 * Math.min(row.indent ?? 0, 4))
    .align("start")
    .on_click((_, cx) => view.inspect(cx, `${agent.tab}:${key}`))
    .child(
      Stack.new()
        .flex_1()
        .min_w_0()
        .spacing("xs")
        .child(
          Row.new()
            .spacing("sm")
            .child(Icon.new(harnessIcon(agent.harness)).size("sm"))
            .child(Text.new(name).weight("medium").flex_1().min_w_0())
            .when(elapsed !== "", (el) => el.child(Text.new(elapsed).size("xs").ink("muted").mono().flex_none())),
        )
        .when(status !== "" || meta !== "", (el) =>
          el.child(
            Row.new()
              .spacing("sm")
              .when(status !== "", (line) => line.child(StatusPill.new(tone, status)))
              .when(meta !== "", (line) => line.child(Text.new(meta).size("sm").ink("muted").flex_1().min_w_0())),
          ),
        )
        .when(Boolean(row.subtitle), (el) => el.child(Text.new(row.subtitle).size("sm").ink("secondary")))
        .when(ratio > 0, (el) =>
          el.child(
            Row.new()
              .spacing("sm")
              .child(Stack.new().flex_1().min_w_0().child(meter(cx, ratio, fillTone(ratio))))
              .child(Text.new(`${used} / ${limit}`).size("xs").ink(tight ? /** @type {any} */ (fillTone(ratio)) : "muted").mono().flex_none()),
          ),
        ),
    );
}

/** One background shell: its command, and how it is. A click opens its details. */
function shell(view, agent, entry) {
  const { command, status, tone, runtime, watching } = shellFacts(entry);
  const caption = [status, runtime, watching].filter(Boolean).join(" · ");
  return Row.new()
    .label(`Details for ${command}`)
    .spacing("sm")
    .inset("xs")
    .align("start")
    .on_click((_, cx) => view.inspect(cx, `${agent.tab}:${entry.key}`))
    .child(Icon.new("terminal").size("sm").ink(tone === "neutral" ? "muted" : tone).mt(3))
    .child(
      Stack.new()
        .flex_1()
        .min_w_0()
        .spacing("xxs")
        .child(Text.new(command).size("sm").mono())
        .when(caption !== "", (el) => el.child(Text.new(caption).size("sm").ink(tone === "warning" ? "warning" : "muted"))),
    );
}

function panelRow(view, agent, panel, { key: entry, row, notes }) {
  const key = `${agent.tab}:${entry}`;
  const facts = factsOf(row);
  const actions = actionsOf(row);
  const opens = facts.length + actions.length + notes.length > 0 || Boolean(row.task || row.output);
  const open = opens && view.has(`open:${key}`);
  const name = row.title || row.text || "Untitled";
  const line = Row.new()
    .spacing("sm")
    .inset("xs")
    .child(Icon.new(isDone(row) ? "circle-check" : opens ? (open ? "chevron-down" : "chevron-right") : "square").size("sm").ink(isDone(row) ? "success" : "muted"))
    .child(Text.new(name).ink(isDone(row) ? "muted" : "primary").flex_1().min_w_0())
    .when(Boolean(row.badge), (el) => el.child(Badge.new(badgeText(row)).tone(rowTone(row))));
  if (opens) line.label(name).on_click((_, cx) => view.toggle(cx, `open:${key}`));
  return Stack.new()
    .pl(12 * Math.min(row.indent ?? 0, 4))
    .child(line)
    .when(Boolean(row.subtitle), (el) => el.child(Text.new(row.subtitle).size("sm").ink("muted").wrap(open).px(24)))
    .when(open, (el) => el.child(opened(view, agent, panel, key, row, notes, facts, actions)));
}

/** What a row says and does once it is opened. */
function opened(view, agent, panel, key, row, notes, facts, actions) {
  const act = (action, more = {}) => /** @type {const} */ ({ type: "panel.action", tab_id: agent.tab, panel: panel.id, row: row.id, action: action.id, ...more });
  const text = (title, value) => Stack.new().spacing("xxs").child(Text.new(title).size("sm").ink("muted")).child(Text.new(value.length > TEXT_MAX ? `…${value.slice(-TEXT_MAX)}` : value).size("sm").mono().wrap());
  return Card.new()
    .children(notes.map((note) => Text.new(note.trim()).size("sm").mono().wrap()))
    .children(row.task ? [text("Task", row.task)] : [])
    .children(facts.map(([name, value]) => KeyValueRow.new(name, value)))
    .children(row.output ? [text("Latest output", row.output)] : [])
    .when(actions.length > 0, (el) =>
      el.child(
        Row.new()
          .spacing("xs")
          .flex_wrap()
          .children(
            actions.map((action) =>
              action.prompt && view.mayAct.value
                ? view.composer(`row-${key}-${action.id}`, action.label, (text) => act(action, { text }))
                : Button.new(`row-${key}-${action.id}`)
                    .label(action.asks ? `${action.label}…` : action.label)
                    .size("sm")
                    .variant(ENDS.has(action.id) ? "danger" : "secondary")
                    .disabled(!view.mayAct.value)
                    .on_click(() => void view.send(act(action))),
            ),
          ),
      ),
    );
}

// ---- where it is, and where it can go ----

function dock(view, { name, resources }) {
  return view.group(
    "dock",
    `Dry Dock: ${name}`,
    resources?.length ?? 0,
    (resources ?? []).map(({ alias, method, source, live_write, live_write_warning }) =>
      Card.new()
        .child(Row.new().spacing("sm").child(Text.new(`${alias}/`).weight("medium").flex_1()).child(Badge.new(method)))
        .when(Boolean(source), (el) => el.child(Text.new(source).size("sm").ink("muted").mono().wrap()))
        .when(live_write === true, (el) => el.child(Text.new(live_write_warning || "Changes affect the original.").size("sm").ink("warning").wrap())),
    ),
  );
}

/** Continues the conversation on another machine; a target that cannot take it says why. */
function handoff(view, targets) {
  return view.group(
    "handoff",
    "Continue on another machine",
    null,
    targets.map(({ label, project_id, pi_session_id, to_project_id, run, folder }, i) =>
      Row.new().child(
        Button.new(`handoff-${i}`)
          .label(label)
          .icon("external-link")
          .size("sm")
          .disabled(!to_project_id)
          .on_click(() => void view.send({ type: "pi_handoff", project_id, pi_session_id, to_project_id, run, folder })),
      ),
    ),
  );
}
