// The notifications: what agents and jobs finished, and what they need. One leads to where it is from. Above them,
// while there are any, the messages that wait for an agent: other agents' and those the core holds.

import { Button, Icon, IconButton, OverlayState, SegmentedControl, StatusPill } from "deckhand-ui";
import { run, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { inner, send } from "../sidebar/act.js";
import { ago } from "../sidebar/model.js";
import { approvalsOf, waitsOf } from "./agents.js";
import { body, empty, frame, group, header, more, page, row, toolbar } from "./chrome.js";
import { showTab, words } from "./parts.js";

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
  if (session) return () => showTab(session, tab);
  return job ? () => void send({ type: "set_left_tab", tab: "all_jobs", keep_layout: true }) : null;
}

export class Notifications {
  constructor(host) {
    this.host = host;
    this.modal = OverlayState.new("modal");
    this.unread = false; // only those
    this.limit = PAGE;
    this.state = watch(host.whileOpen("notifications", (s) => ({ items: s.notifications.items, count: s.notifications.unread ?? 0, approvals: approvalsOf(s) })), shallow);
    // made anew at each change of the core's: the same rows are the same list
    this.waits = watch(host.whileOpen("notifications", waitsOf), (a, b) => a === b || JSON.stringify(a) === JSON.stringify(b));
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

  /** One that waits: for the user's word, or for its agent to be ready. */
  waiting(one) {
    const { mail, tab, session, icon, title, about, awaiting, muted, busy } = one;
    // the peer ones are the user's in src/core/command_table.odin, but newer than the released commands the types are of
    const act = (/** @type {any} */ request) => inner(() => void send(request));
    const key = mail || `held-${tab}`;
    const drop = (tip, request) => IconButton.new(`wait-drop-${key}`, "delete", tip).size("sm").on_click(act(request));
    const what = (note) => ({ icon: Icon.new(icon).ink("secondary"), name: title, about: words(about, note), label: `Show the tab: ${title}`, go: () => this.host.leave("notifications", () => showTab(session, tab)) });
    if (!mail)
      return row(
        what(""),
        StatusPill.new("info", "Held"),
        Button.new(`wait-send-${tab}`).label("Send now").size("sm").disabled(!!busy).tooltip(busy ? `Not yet: ${busy}` : "Without waiting for what is typed in its tab").on_click(act({ type: "claude_held", tab_id: tab, op: "send" })),
        drop(one.count > 1 ? `Drop all ${one.count}` : "Drop", { type: "claude_held", tab_id: tab, op: "drop" }),
      );
    return row(
      what(awaiting && muted && "its tab is muted: unmute it to approve"),
      StatusPill.new(awaiting ? "warning" : "info", awaiting ? "Needs approval" : "Queued"),
      awaiting &&
        (muted
          ? Button.new(`wait-unmute-${key}`).label("Unmute").size("sm").on_click(act({ type: "peer_set_mute", tab_id: tab, muted: false }))
          : Button.new(`wait-approve-${key}`).label("Approve").variant("primary").size("sm").tooltip("The agent gets it once it is ready").on_click(act({ type: "peer_approve", mail_id: mail }))),
      drop("Drop", { type: "peer_drop", mail_id: mail }),
    );
  }

  draw(cx) {
    const { items = [], count, approvals } = this.state.value;
    const waits = this.waits.value ?? [];
    const shown = this.unread ? items.filter((one) => !one.read) : items;
    const none = count > 0
      ? ["Loading notifications…", "Waiting for unread updates."]
      : this.unread && items.length > 0
        ? ["Nothing unread", "You’ve read all your notifications."]
        : ["No notifications", "You’ll see updates here when agents or jobs finish or need your attention."];
    return frame(this.modal, "Notifications", "feed").child(
      page(
        cx,
        header(cx,
          { id: "notifications", icon: "bell", title: "Notifications", about: "Agent and job updates", count: count + approvals, close: () => this.host.end("notifications") },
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
          waits.length > 0 && group("Waiting messages", waits.length, waits.map((one) => this.waiting(one))),
          shown.length > 0 && group("", 0, shown.slice(0, this.limit).map((one) => this.row(one))),
          more("notices-more", shown.length - this.limit, () => (this.limit += PAGE)),
          shown.length === 0 && waits.length === 0 && empty("bell", none[0], none[1]),
        ]),
      ),
    );
  }
}
