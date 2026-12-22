// The notifications: what agents and jobs finished, and what they need. One leads to where it is from.

import { Button, IconButton, OverlayState, SegmentedControl, StatusPill } from "deckhand-ui";
import { run, store, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { inner, send } from "../sidebar/act.js";
import { ago } from "../sidebar/model.js";
import { body, empty, frame, group, header, more, page, row, toolbar } from "./chrome.js";
import { focusOn, words } from "./parts.js";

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
    return row(
      { name: title || kind, about: words(place, ago(at)), label: words(title || kind, kind, !read && "unread"), strong: !read, quiet: read, go: to || !read ? go : null },
      StatusPill.new(tone, kind),
      !read && IconButton.new(`notice-read-${id}`, "check", "Mark as read").size("sm").on_click(inner(() => markRead(id))),
    );
  }

  draw(cx) {
    const { items = [], count } = this.state.value;
    const shown = this.unread ? items.filter((one) => !one.read) : items;
    const none = this.unread && items.length > 0 ? ["Nothing unread", "All has been read."] : ["No notifications", "What agents and jobs finish, and what they need, is listed here."];
    return frame(this.modal, "Notifications", "feed").child(
      page(
        cx,
        header(
          { id: "notifications", icon: "bell", title: "Notifications", about: "What agents and jobs finish, and what they need.", count, close: () => this.host.end("notifications") },
          Button.new("notices-clear").label("Clear").variant("ghost").disabled(items.length === 0).on_click(() => void send({ type: "notifications_clear" })),
          Button.new("notices-read-all").label("Mark all read").icon("check").variant("primary").disabled(count === 0).on_click(() => void send({ type: "notifications_mark_read", all: true })),
        ),
        toolbar(
          SegmentedControl.new("notices-filter", ["All", count > 0 ? `Unread (${count})` : "Unread"])
            .index(this.unread ? 1 : 0)
            .on_select((index, cx) => {
              Object.assign(this, { unread: index === 1, limit: PAGE });
              cx.notify();
            }),
        ),
        body("notices", [
          shown.length > 0 && group("", 0, shown.slice(0, this.limit).map((one) => this.row(one))),
          more("notices-more", shown.length - this.limit, () => (this.limit += PAGE)),
          shown.length === 0 && empty("bell", none[0], none[1]),
        ]),
      ),
    );
  }
}
