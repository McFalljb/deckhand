// The bell's feed, newest first, and which browsers can show this desk.

import { Button, Divider, EmptyState, IconButton, Row, Stack, StatusPill, Text } from "deckhand-ui";
import { run } from "deckhand";
import { clock, kindOf } from "./model.js";

/** How many are drawn before the user asks for the rest. */
const SHOWN = 40;

export function notificationsTab(view) {
  const notices = view.notices.value ?? [];
  const unread = view.unread.value;
  const web = webStatus(view);
  if (notices.length === 0) {
    return Stack.new().size_full().spacing("md").inset("md").children(web).child(EmptyState.new("No notifications").icon("bell").description("What agents and jobs finish, and what they need, is listed here.")).children(webFooter(view));
  }
  const all = view.has("all:notices");
  return Stack.new()
    .spacing("md")
    .inset("md")
    .children(web)
    .child(
      Row.new()
        .spacing("xs")
        .flex_wrap()
        .child(StatusPill.new(unread > 0 ? "accent" : "neutral", `${unread} unread`))
        .child(Button.new("notices-read").label("Mark all read").size("sm").disabled(unread === 0).on_click(() => void view.send({ type: "notifications_mark_read", all: true })))
        .child(Button.new("notices-clear").label("Clear").size("sm").variant("ghost").on_click(() => void view.send({ type: "notifications_clear" })))
        // of the sessions' own marks, not of this list
        .child(Button.new("sessions-read").label("Mark all sessions as read").size("sm").variant("ghost").on_click(() => void view.send({ type: "mark_all_read" }))),
    )
    .child(Stack.new().spacing("xs").children((all ? notices : notices.slice(0, SHOWN)).map((notice) => row(view, notice))))
    .when(!all && notices.length > SHOWN, (el) => el.child(Button.new("notices-all").label(`Show all ${notices.length}`).variant("ghost").on_click((_, cx) => view.toggle(cx, "all:notices"))))
    .children(webFooter(view));
}

/** Where else notifications could go, while they cannot. */
function webFooter(view) {
  if (view.web.value?.listening !== false) return [];
  return [Divider.new(), Text.new("Web access is off. Turn it on to use Web Push on browsers and phones.").size("sm").ink("muted").wrap()];
}

/**
 * Where a notification leads, if anywhere: its tab before its session.
 * @returns {[string, () => void] | null}
 */
function visit(view, { tab, session, job, code }) {
  if (code) return ["Open Settings", () => run("settings")];
  if (tab) return ["Show the tab", () => void view.send({ type: "focus_tab", tab_id: tab })];
  if (session) return ["Show the session", () => void view.send({ type: "focus_session", session })];
  return job ? ["Show the jobs", () => run("atlas_tab_jobs")] : null;
}

function row(view, notice) {
  const { id, title, place, read, at } = notice;
  const [tone, kind] = kindOf(notice);
  const to = visit(view, notice);
  const markRead = () => void view.send({ type: "notifications_mark_read", id });
  return Row.new()
    .align("start")
    .spacing("sm")
    .inset("none", "xs")
    .child(
      Stack.new()
        .spacing("xxs")
        .flex_1()
        .min_w_0()
        .child(Text.new(title || kind).weight(read ? "normal" : "medium").ink(read ? "secondary" : "primary").wrap())
        .child(Row.new().spacing("sm").child(StatusPill.new(tone, kind)).child(Text.new([place, clock(at)].filter(Boolean).join(" · ")).size("sm").ink("muted").min_w_0())),
    )
    .when(!read, (el) => el.child(IconButton.new(`notice-read-${id}`, "check", "Mark read").size("sm").on_click(markRead)))
    .when(to !== null, (el) =>
      el.child(
        IconButton.new(`notice-open-${id}`, "arrow-right", to?.[0] ?? "").size("sm").on_click(() => {
          if (!read) markRead();
          to[1]();
        }),
      ),
    );
}

/** Which browsers may show this desk, and the one that does; nothing while web access is off: the footer says that. */
function webStatus(view) {
  const { listening, devices, viewer } = view.web.value ?? {};
  if (!listening && !viewer) return [];
  const session = view.current.value;
  return [
    Row.new()
      .spacing("sm")
      .child(StatusPill.new(viewer ? "accent" : "success", viewer ? `Viewed in ${viewer}` : "Web access on"))
      .child(Text.new(`${devices ?? 0} paired`).size("sm").ink("muted").flex_1())
      .when(Boolean(viewer && session), (el) => el.child(Button.new("web-take-back").label("Take back").size("sm").on_click(() => void view.send({ type: "focus_session", session })))),
  ];
}
