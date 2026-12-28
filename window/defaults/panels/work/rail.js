// The agent sidebar while it is shut: a slim column at the right edge of the session, with what waits in
// it for this session alone. It is the work's own, so a page over the work (Jobs, Mods, Atlas) covers it.

import { Icon, IconButton, Panel, Row, Stack, Text, Tooltip } from "deckhand-ui";
import { run } from "deckhand";
import { sidebarGround } from "../sidebar/ground.js";
import { agentsOf, clock, crewOf, crewState, currentSession, inFront, kindOf, panelKind, shellFacts, shellsOf, todosOf } from "../inspector/model.js";
import { send } from "./send.js";

const WIDTH = 48;
/** How many of the session's notifications the bell lists. */
const LISTED = 20;

const noticesOf = (s, id) => (s.notifications.items ?? []).filter((one) => one.session === id);

/** What the rail counts, flat for `shallow`; null while the agent sidebar is open, or there is no session. */
export function railOf(s) {
  const id = currentSession(s);
  if (s.desk.right_open === true || !id) return null;
  const agents = agentsOf(s);
  const front = s.desk.current_session === id ? s.desk.active_tab : s.sessions.open?.find((one) => one.id === id)?.active_tab;
  const panels = inFront(agents, front).flatMap((agent) => agent.panels ?? []);
  const of = (kind) => panels.filter((panel) => panelKind(panel) === kind);
  const todos = of("todos").map(todosOf);
  const runs = of("crew").flatMap((panel) => crewOf(panel).runs).map(({ row }) => crewState(row)[0]);
  const shells = of("shells").flatMap((panel) => shellsOf(panel).shells).map((entry) => shellFacts(entry).tone);
  return {
    unread: noticesOf(s, id).filter((one) => !one.read).length,
    asks: agents.flatMap((agent) => agent.action_items ?? []).filter((item) => item.status === "open").length,
    todos: todos.reduce((sum, panel) => sum + panel.total, 0),
    done: todos.reduce((sum, panel) => sum + panel.done, 0),
    crew: runs.length,
    working: runs.filter((tone) => tone === "info").length,
    waiting: runs.filter((tone) => tone === "warning").length,
    shells: shells.length,
    running: shells.filter((tone) => tone === "info").length,
  };
}

/** What the bell offers: this session's notifications, newest first, then all there are. @returns {import("./menu.js").Item[]} */
export function railNotices(s) {
  const section = "This session";
  const own = noticesOf(s, currentSession(s)).slice(0, LISTED);
  const items = own.map((one) => ({
    id: `notice-${one.id}`,
    label: one.title || kindOf(one)[1],
    section,
    detail: [!one.read && "Unread", kindOf(one)[1], clock(one.at)].filter(Boolean).join(" · "),
    on: () => {
      if (!one.read) void send({ type: "notifications_mark_read", id: one.id });
      if (one.tab) void send({ type: "focus_tab", tab_id: one.tab });
    },
  }));
  const none = { id: "none", label: "No notifications from this session", section, disabled: true, on: () => {} };
  return [...(items.length > 0 ? items : [none]), { id: "all", label: "All notifications…", section: "Deckhand", on: () => run("notifications") }];
}

export const railToggle = () => IconButton.new("rail-open", "panel-right", "Show the agent sidebar, ⌥⌘B").variant("ghost").on_click(() => run("toggle_right"));

/** @param {NonNullable<ReturnType<typeof railOf>>} at @param {() => void} bell */
export function rail(at, colors, bell, integrated = false, home = false) {
  const open = () => run("toggle_right");
  /** @type {(id: string, icon: string, label: string, count: string | number, ink: any, go: () => void) => any} */
  const item = (id, icon, label, count, ink, go) =>
    Tooltip.new(label).child(
      Row.new()
        .justify("center")
        .inset("sm")
        .label(label)
        .on_click(go)
        .child(Stack.new().spacing("xxs").align("center").child(Icon.new(icon).ink(ink)).when(Boolean(count), (el) => el.child(Text.new(String(count)).size("xs").ink(ink)))),
    );
  const crew = [at.working > 0 && `${at.working} working`, at.waiting > 0 && `${at.waiting} waiting`].filter(Boolean).join(", ") || (at.crew > 0 ? `${at.crew} finished` : "none");
  const icons = sidebarGround(colors, true)
    .spacing("xs")
    .inset("xs", "sm")
    .when(!integrated, (el) => el.child(railToggle()))
    .child(item("rail-bell", "bell", at.unread > 0 ? `Notifications of this session, ${at.unread} unread` : "Notifications of this session", at.unread, at.unread > 0 ? "accent" : "secondary", bell))
    .child(item("rail-asks", "inbox", at.asks > 0 ? `Action items, ${at.asks} open` : "Action items, none open", at.asks, at.asks > 0 ? "warning" : "secondary", open))
    .child(item("rail-todos", "list-checks", at.todos > 0 ? `Todos, ${at.done} of ${at.todos} done` : "Todos, none", at.todos > 0 ? `${at.done}/${at.todos}` : "", "secondary", open))
    .child(item("rail-crew", "users", `Subagents, ${crew}`, at.working + at.waiting, at.waiting > 0 ? "warning" : at.working > 0 ? "info" : "secondary", open))
    .child(item("rail-shells", "terminal", at.running > 0 ? `Background shells, ${at.running} running` : "Background shells, none running", at.running, at.running > 0 ? "info" : "secondary", open));
  return Stack.new().spacing("none").flex_none().w(WIDTH).h_full()
    // Atlas spans the rail, so it already draws the toggle in its own title row.
    .when(integrated && !home, (el) => el.child(Row.new().flex_none().h(45).justify("center").child(railToggle())))
    .child(Panel.new().frame("sidebar").flex_1().min_h_0().child(icons));
}
