// The notifications: what agents and jobs finished, and what they need. One leads to where it is from.

import { Button, EmptyState, FormModal, IconButton, OverlayState, Row, ScrollArea, SegmentedControl, Stack, StatusPill, Text } from "deckhand-ui";
import { run, store, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { inner, send } from "../sidebar/act.js";
import { ago } from "../sidebar/model.js";
import { focusOn, note, words } from "./parts.js";

/** `Notice_Kind` of src/core/notify.odin. @type {Record<string, [import("./parts.js").Tone, string]>} */
const KINDS = {
  finished: ["success", "Finished"],
  waiting: ["warning", "Needs you"],
  error: ["danger", "Error"],
  exited: ["neutral", "Exited"],
  job_finished: ["success", "Job finished"],
  job_needs_you: ["warning", "Job needs you"],
  job_failed: ["danger", "Job failed"],
};
const PAGE = 60;

const markRead = (id) => void send({ type: "notifications_mark_read", id });

/**
 * Where a notification leads; `null`: nowhere.
 * @returns {(() => void) | null}
 */
function destination({ session, tab, job, code }) {
  if (code) return () => run("settings");
  if (session)
    return () => {
      void send(focusOn(session));
      // of its tabs the one it is about, when another is in front
      const { sessions, tabs } = store.getState();
      const front = sessions.open?.find((one) => one.id === session)?.active_tab;
      if (tab !== front && tabs?.items?.some((one) => one.id === tab && one.session === session)) void send({ type: "focus_tab", tab_id: tab });
    };
  return job ? () => void send({ type: "set_left_tab", tab: "all_jobs", keep_layout: true }) : null;
}

export class Notifications {
  constructor(host) {
    this.host = host;
    this.modal = OverlayState.new("modal");
    this.unread = false; // only those
    this.limit = PAGE;
    this.state = watch(host.whileOpen("notifications", (s) => ({ items: s.notifications.items, count: s.notifications.unread ?? 0 })), shallow);
  }

  closed() {
    this.limit = PAGE;
  }

  row(notice) {
    const { id, title, place, read, at } = notice;
    const [tone, kind] = KINDS[notice.kind] ?? ["neutral", "Notification"];
    const to = destination(notice);
    const go = () => {
      if (!read) markRead(id);
      if (to) this.host.leave("notifications", to);
    };
    return Row.new()
      .spacing("sm")
      .inset("sm", "xs")
      .label(words(title || kind, kind, !read && "unread"))
      .when(!!to || !read, (row) => row.on_click(go))
      .child(
        Stack.new()
          .flex_1()
          .min_w_0()
          .child(Text.new(title || kind).weight(read ? "normal" : "medium").ink(read ? "secondary" : "primary"))
          .child(note(words(place, ago(at))).size("xs")),
      )
      .child(StatusPill.new(tone, kind))
      .when(!read, (row) => row.child(IconButton.new(`notice-read-${id}`, "check", "Mark as read").size("sm").on_click(inner(() => markRead(id)))));
  }

  draw() {
    const { items = [], count } = this.state.value;
    const shown = this.unread ? items.filter((one) => !one.read) : items;
    const none = this.unread && items.length > 0 ? ["Nothing unread", "All has been read."] : ["No notifications", "What agents and jobs finish, and what they need, is listed here."];
    return FormModal.new(this.modal, "Notifications")
      .width(720)
      .submit_label("Mark all read")
      .submit_disabled(count === 0)
      .on_submit(() => void send({ type: "notifications_mark_read", all: true }))
      .footer_action(Button.new("notices-clear").label("Clear").size("lg").variant("ghost").disabled(items.length === 0).on_click(() => void send({ type: "notifications_clear" })))
      .child(
        Stack.new()
          .h(480)
          .spacing("md")
          .child(
            Row.new()
              .flex_none()
              .child(
                SegmentedControl.new("notices-filter", ["All", count > 0 ? `Unread (${count})` : "Unread"])
                  .index(this.unread ? 1 : 0)
                  .on_select((index, cx) => {
                    Object.assign(this, { unread: index === 1, limit: PAGE });
                    cx.notify();
                  }),
              ),
          )
          .child(
            ScrollArea.new("notices").child(
              Stack.new()
                .spacing("xxs")
                .children(shown.slice(0, this.limit).map((one) => this.row(one)))
                .when(shown.length > this.limit, (list) =>
                  list.child(
                    Button.new("notices-more").label(`Show more (${shown.length - this.limit})`).size("sm").variant("ghost").on_click((_, cx) => {
                      this.limit += PAGE;
                      cx.notify();
                    }),
                  ),
                )
                .when(shown.length === 0, (list) => list.child(Stack.new().h(280).flex_none().child(EmptyState.new(none[0]).icon("bell").description(none[1])))),
            ),
          ),
      );
  }
}
