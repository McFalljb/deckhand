// The session on screen: what it is, what can be done with it, and what its agents ask and run.

import { Badge, Button, Card, Checkbox, EmptyState, Icon, IconButton, KeyValueRow, Row, Stack, StatusPill, Switch, Text } from "deckhand-ui";
import { run, setUi, toast } from "deckhand";
import { ENDS, actionsOf, badgeText, entriesOf, factsOf, harnessIcon, harnessName, isDone, isTodos, panelTitle, processName, rowTone, statusOf } from "./model.js";

/** How many rows of an agent's panel are drawn before the user asks for the rest. */
const SHOWN = 6;
/** How much of a task or an output is drawn, from its end. */
const TEXT_MAX = 4000;

export function sessionTab(view) {
  const session = view.session.value;
  if (!session) {
    return EmptyState.new("No session on screen").icon("terminal").description("What a session is, and what its agents ask and run, is shown here.").action(Button.new("session-new").label("New session").variant("primary").on_click(() => run("new_session")));
  }
  const agents = session.offline ? [] : view.agents.value;
  return Stack.new()
    .spacing("lg")
    .inset("md")
    .child(heading(view, session))
    .children(questions(view, agents))
    .children(agents.flatMap((agent) => (agent.panels ?? []).map((panel) => panelGroup(view, agent, panel))))
    .child(view.group("details", "Details", null, details(view, session)))
    .children(session.dock ? [dock(view, session.dock)] : [])
    .children(session.handoff?.length > 0 ? [handoff(view, session.handoff)] : []);
}

function heading(view, session) {
  const [tone, status] = session.offline ? ["neutral", "Offline"] : statusOf(session);
  const local = session.machine === "" && session.cwd !== "";
  const waiting = view.needing.value ?? 0;
  // a session is read once each of its unread tabs is, and unread by the tab on screen
  const unseen = view.unseen.value ?? [];
  const read = unseen.length > 0;
  const mark = () => (read ? unseen : [session.tab]).forEach((tab_id) => view.send({ type: "set_unread", tab_id, unread: !read }));
  const act = (id, icon, label, on_click) => IconButton.new(id, icon, label).on_click(on_click);
  return Stack.new()
    .spacing("sm")
    .child(Row.new().spacing("sm").child(Icon.new(harnessIcon(session.harness))).child(Text.new(session.title).weight("semibold").flex_1().min_w_0()).child(StatusPill.new(/** @type {any} */ (tone), status)))
    .child(
      Row.new()
        .spacing("xs")
        .child(act("session-ide", "file-text", view.ide.value ? "Close the IDE" : "Open the IDE", () => setUi({ ide_open: !view.ide.value })).selected(view.ide.value === true).disabled(!local))
        .child(act("session-copy", "copy", "Copy the folder's path", (_, cx) => {
          cx.write_to_clipboard(session.cwd);
          toast("Path copied", "success");
        }).disabled(session.cwd === ""))
        .child(act("session-reveal", "folder-open", "Show the folder in Finder", () => view.send({ type: "reveal_in_finder", path: session.cwd })).disabled(!local))
        .child(act("session-read", read ? "check" : "bell", read ? "Mark read" : "Mark unread", mark).disabled(!read && !session.marks))
        .when(waiting > 0, (el) => el.child(Button.new("session-next").label(`Needs you: ${waiting}`).size("sm").on_click(() => run("next_needing_you")))),
    )
    .when(session.offline, (el) => el.child(Text.new(`${session.machine} is offline. Connect it again to see what runs now.`).size("sm").ink("muted").wrap()));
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
export const muteSwitch = (view, tab, muted) => Switch.new(`mute-${tab}`).label("Mute peer messages").checked(muted).on_change((on) => view.send(/** @type {any} */ ({ type: "peer_set_mute", tab_id: tab, muted: on }))); // (see peers.js)

// ---- action items ----

function questions(view, agents) {
  const all = agents.flatMap((agent) => (agent.action_items ?? []).map((item) => ({ agent, item })));
  if (all.length === 0) return [];
  return [view.group("questions", "Action items", all.filter(({ item }) => item.status === "open").length, all.map(({ agent, item }) => question(view, agent, item)))];
}

/**
 * An agent's question. An answer waits for the end of its turn, and until then can be given again: as a
 * whole, so what was chosen and written before goes with every change of it.
 */
function question(view, agent, item) {
  const key = `${agent.tab}-${item.id}-${item.rev}`;
  const field = `item-${key}`;
  const many = item.mode === "multi";
  const writing = view.writing?.key === field;
  // (as they are when it is sent, not when the field was opened)
  const queued = () => view.queued.value?.[`${agent.tab}:${item.id}:${item.rev}`];
  const chosen = () => view.chosen.get(field) ?? new Set(queued()?.selected);
  const answer = (selected, text) => ({ type: "action_item_answer", tab_id: agent.tab, item_id: item.id, rev: item.rev, selected: selected.length > 0 ? selected : undefined, text: text || undefined });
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
  const off = redacted || view.sending;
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
  const write = options.length > 0 ? (note ? "Edit note" : "Add a note") : note ? "Edit answer" : "Reply";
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
        .when(!redacted && (item.free_text || item.mode === "open"), (el) => el.child(view.composer(field, write, (text) => answer(picked(), text), note, () => chosen().size > 0)))
        .child(jump(view, agent.tab, `item-tab-${key}`)),
    );
}

const jump = (view, tab, id) => IconButton.new(id, "arrow-right", "Show the tab").size("sm").on_click(() => view.send({ type: "focus_tab", tab_id: tab }));

// ---- todos, crew, shells and other panels ----

function panelGroup(view, agent, panel) {
  const key = `panel-${agent.tab}-${panel.id}`;
  const entries = entriesOf(panel);
  const todos = isTodos(panel);
  const done = entries.filter(({ row }) => isDone(row));
  const listed = todos ? entries.filter(({ row }) => !isDone(row)) : entries;
  const whole = view.has(`all:${key}`);
  const shown = whole ? entries : todos ? listed : listed.slice(0, SHOWN);
  const hidden = entries.length - (todos ? listed : listed.slice(0, SHOWN)).length;
  const more = whole ? "Show fewer" : todos ? `Show ${done.length} completed` : `Show all ${entries.length}`;
  return view.group(key, panelTitle(panel), listed.length, [
    ...(todos && entries.length > 0 ? [Text.new(`${done.length} of ${entries.length} done`).size("sm").ink("muted")] : []),
    ...shown.map((entry) => panelRow(view, agent, panel, entry)),
    ...(hidden > 0 ? [Row.new().child(Button.new(`all-${key}`).label(more).size("sm").variant("ghost").on_click((_, cx) => view.toggle(cx, `all:${key}`)))] : []),
  ]);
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
              action.prompt
                ? view.composer(`row-${key}-${action.id}`, action.label, (text) => act(action, { text }))
                : Button.new(`row-${key}-${action.id}`)
                    .label(action.asks ? `${action.label}…` : action.label)
                    .size("sm")
                    .variant(ENDS.has(action.id) ? "danger" : "secondary")
                    .on_click(() => view.send(act(action))),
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
          .on_click(() => view.send({ type: "pi_handoff", project_id, pi_session_id, to_project_id, run, folder })),
      ),
    ),
  );
}
