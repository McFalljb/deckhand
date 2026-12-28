// The agent sidebar while it is shut: a slim column at the right edge of the session, with what waits in
// it for this session alone. It is the work's own, so a page over the work (Jobs, Mods, Atlas) covers it.
// What it counts is what the sidebar shows (../inspector/model.js).

import { Icon, Panel, Row, Stack, Text, Tooltip } from "deckhand-ui";
import { run } from "deckhand";
import { agentRowsOf, agentTabsOf, clock, crewOf, crewState, inFront, shellState, shellsOf } from "../inspector/model.js";
import { sidebarGround } from "../sidebar/ground.js";
import { sessionOf, shownId } from "./model.js";
import { may, send } from "./send.js";

/** @import { NoticeRow } from "../../lib/protocol.gen.js" */
/** @import { DeckhandState } from "../../lib/store.js" */

const WIDTH = 48;
/** How many of the session's notifications the bell lists. */
const LISTED = 20;

/** What a notification is of, and one of a job by how that ended. @type {Partial<Record<string, string>>} */
const KINDS = { finished: "Finished", waiting: "Needs you", error: "Error", exited: "Exited", service: "Service", plugin: "Mod", agent: "Agent" };
const JOBS = { finished: "Job finished", needs_user: "Job needs you", failed: "Job failed" };
/** @param {NoticeRow} notice */
const kindOf = ({ kind, ended = "finished" }) => (kind === "job" ? JOBS[ended] : KINDS[kind]) ?? "Notification";

/** @param {DeckhandState} s @returns {NoticeRow[]} */
const noticesOf = (s) => (s.views.notifications?.rows ?? []).filter((one) => one.session === shownId(s));

/** What the rail counts, flat for `shallow`; null while the agent sidebar is open, or there is no session. @param {DeckhandState} s */
export function railOf(s) {
  const session = sessionOf(s);
  if (s.views.navigation?.right_open !== false || !session) return null;
  const rows = agentRowsOf(s);
  const agents = Object.values(agentTabsOf(s)).flatMap(({ tab, shows }) => (shows.kind === "agent" ? [{ tab, shows, row: rows[shows.agent] }] : []));
  const front = inFront(agents, session.front);
  const todos = front.flatMap(({ shows }) => shows.todos ?? []);
  const crew = front.flatMap(({ row }) => crewOf(row, rows)).map((one) => crewState(one)[0]);
  const shells = front.flatMap(({ row }) => shellsOf(row)).map((one) => shellState(one)[0]);
  const how = (all, tone) => all.filter((one) => one === tone).length;
  return {
    unread: noticesOf(s).filter((one) => !one.read).length,
    asks: agents.flatMap(({ shows }) => shows.action_items ?? []).filter(({ state }) => state.state === "open").length,
    todos: todos.length,
    done: todos.filter(({ state }) => state === "done").length,
    crew: crew.length,
    working: how(crew, "info"),
    waiting: how(crew, "warning"),
    shells: shells.length,
    running: how(shells, "info"),
  };
}

/** What the bell offers: this session's notifications, newest first, then all there are. @param {DeckhandState} s @returns {import("./menu.js").Item[]} */
export function railNotices(s) {
  const section = "This session";
  const items = noticesOf(s).toSorted((a, b) => b.at - a.at).slice(0, LISTED).map((one) => {
    const tab = s.views.tabs?.[one.tab] ? one.tab : undefined;
    const [marks, goes] = [!one.read && may("notice.mark_read", s), Boolean(tab) && may("tab.focus", s)];
    return {
      id: `notice-${one.notice}`,
      label: one.title || kindOf(one),
      section,
      detail: [!one.read && "Unread", kindOf(one), clock(one.at)].filter(Boolean).join(" · "),
      disabled: !marks && !goes,
      on: () => {
        if (marks) void send({ type: "notice.mark_read", which: { notice: one.notice } });
        if (goes) void send({ type: "tab.focus", tab });
      },
    };
  });
  const none = { id: "none", label: s.views.notifications ? "No notifications from this session" : "Its notifications are not read yet", section, disabled: true, on: () => {} };
  return [...(items.length > 0 ? items : [none]), { id: "all", label: "All notifications…", section: "Deckhand", on: () => run("notifications") }];
}

/** @param {NonNullable<ReturnType<typeof railOf>>} at @param {() => void} bell */
export function rail(at, colors, bell) {
  const open = () => run("toggle_right");
  /** @param {string} id @param {string} icon @param {string} label @param {string | number} count @param {"accent" | "info" | "secondary" | "warning"} ink @param {() => void} go */
  const item = (id, icon, label, count, ink, go) =>
    Tooltip.new(label).child(
      Row.new()
        .id(id)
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
    .child(item("rail-open", "panel-right", "Show the agent sidebar, ⌥⌘B", "", "secondary", open))
    .child(item("rail-bell", "bell", at.unread > 0 ? `Notifications of this session, ${at.unread} unread` : "Notifications of this session", at.unread, at.unread > 0 ? "accent" : "secondary", bell))
    .child(item("rail-asks", "inbox", at.asks > 0 ? `Action items, ${at.asks} open` : "Action items, none open", at.asks, at.asks > 0 ? "warning" : "secondary", open))
    .child(item("rail-todos", "list-checks", at.todos > 0 ? `Todos, ${at.done} of ${at.todos} done` : "Todos, none", at.todos > 0 ? `${at.done}/${at.todos}` : "", "secondary", open))
    .child(item("rail-crew", "users", `Subagents, ${crew}`, at.working + at.waiting, at.waiting > 0 ? "warning" : at.working > 0 ? "info" : "secondary", open))
    .child(item("rail-shells", "terminal", at.running > 0 ? `Background shells, ${at.running} running` : "Background shells, none running", at.running, at.running > 0 ? "info" : "secondary", open));
  return Panel.new().flex_none().w(WIDTH).h_full().child(icons);
}
