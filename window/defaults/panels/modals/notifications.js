// The notifications: what agents and jobs finished, and what they need. One leads to where it is from. Above them,
// while there are any, the messages that wait for an agent: other agents' and those the core holds.

import { Button, Icon, IconButton, OverlayState, SegmentedControl, StatusPill } from "deckhand-ui";
import { setUi, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { bytesText } from "../../lib/words.js";
import { body, empty, frame, group, header, more, page, row, toolbar } from "./chrome.js";
import { about, agentIn, harnessName, iconOf, inRow, may, send, showTab, shows, since, unread, words } from "./parts.js";

/** @typedef {import("../../lib/protocol.gen.js").NoticeRow} NoticeRow */
/** @typedef {import("../../lib/protocol.gen.js").HeldWhy} HeldWhy */

/** What a notice is of, and of a job's how that ended. @type {Record<Exclude<import("../../lib/protocol.gen.js").NoticeKind, "job"> | import("../../lib/protocol.gen.js").JobEnd, [import("./parts.js").Tone, string]>} */
const KINDS = {
  waiting: ["warning", "Needs you"],
  error: ["danger", "Error"],
  exited: ["neutral", "Exited"],
  service: ["info", "Service"],
  plugin: ["info", "Plugin"],
  agent: ["info", "Agent"],
  finished: ["success", "Finished"],
  needs_user: ["warning", "Job needs you"],
  failed: ["danger", "Job failed"],
};
/** @param {NoticeRow} notice @returns {(typeof KINDS)["error"]} */
const kindOf = ({ kind, ended = "finished" }) => (kind !== "job" ? KINDS[kind] : ended === "finished" ? ["success", "Job finished"] : KINDS[ended]) ?? ["neutral", "Notification"];

/** What a text for an agent waits for. @type {Record<HeldWhy, string>} */
const WHY = {
  not_running: "it is not running", starting: "it is starting", sending: "it is being sent", working: "it is working", waiting_for_user: "it is waiting for you", user_typing: "you are typing a message",
  no_paste: "it does not take pasted text now", unknown: "nobody knows what it is at", parked: "its limit is reached", maybe_there: "it may have it already",
};
/** What the user's *Send now* passes over: what they typed, and that nobody knows whether it is there. The core passes over nothing else. @type {(HeldWhy | undefined)[]} */
const SENDS = [undefined, "user_typing", "maybe_there"];

const PAGE = 60;
const read = shows("notifications", "tabs", "agents", "sessions", "projects", "tools", "start", "atlas", "actions");
/** @typedef {ReturnType<typeof read>} Read */

/** Whose text it is that waits. @param {Read} v @param {import("../../lib/protocol.gen.js").Caller} from */
const whose = (v, from) => (from.kind === "agent" ? (from.role === "atlas" && v.atlas?.name) || v.agents?.[from.agent]?.title || "an agent" : { script: "a script", plugin: "a plugin", core: "Deckhand" }[from.kind] ?? "you");

/**
 * All that waits for an agent, in any session: first what the user has to approve, then what is queued by itself.
 * Of another agent's message (`mail`) the core tells who sent it and how long it is, never what it says.
 * @param {Read} v
 */
export function waitsOf(v) {
  const all = Object.values(v.tabs ?? {}).flatMap(({ tab, session, title, shows }) => {
    if (shows.kind !== "agent") return [];
    const { agent, held = [], held_why: why, held_revision: revision, waiting_mail: mails = [] } = shows;
    const known = agentIn(v, tab);
    const name = (known?.role === "atlas" && v.atlas?.name) || v.sessions?.[session]?.title || title;
    const to = { tab, session, agent, muted: known?.muted === true };
    const waiting = mails.filter(({ state }) => state === "awaiting_approval" || state === "queued").map(({ mail, from, bytes, state, expects_reply: asks }) => ({
      ...to, mail, icon: iconOf(from.harness), awaiting: state === "awaiting_approval", title: `${from.title || harnessName(v, from.harness)} ${asks ? "asks" : "writes to"} ${name}`,
      about: words(harnessName(v, from.harness), bytesText(bytes), asks && "expects a reply"),
    }));
    if (held.length === 0) return waiting;
    const texts = { ...to, mail: undefined, icon: iconOf(known?.harness), awaiting: false, title: name, count: held.length, revision, why, about: words(`${held.length} from ${whose(v, held[0].from)}`, WHY[why], `“${held[0].text.trim().split("\n")[0].slice(0, 80)}”`) };
    return [...waiting, texts];
  });
  return all.toSorted((a, b) => Number(b.awaiting) - Number(a.awaiting));
}

export class Notifications {
  constructor(host) {
    this.host = host;
    this.modal = OverlayState.new("modal");
    this.unread = false; // only those
    this.limit = PAGE;
    /** @type {{ readonly value: Read }} */
    this.state = watch(host.whileOpen("notifications", read), shallow);
  }

  closed() {
    this.limit = PAGE;
  }

  /**
   * Where a notification leads; `null`: nowhere.
   * @param {NoticeRow} notice
   * @returns {(() => void) | null}
   */
  destination({ session, tab, conversation, job, service, plugin, harness }) {
    const { tabs, sessions, offline } = this.state.value;
    if (harness) return () => setUi({ settings_open: true, settings_page: "harnesses" });
    if (offline) return null;
    if (sessions?.[session] || tabs?.[tab]) return () => showTab(session ?? tabs[tab].session, tab);
    if (conversation) return () => void send({ type: "session.open", conversation });
    const left = job ? "all_jobs" : service ? "services" : plugin ? "plugins" : null;
    return left && (() => void send({ type: "view.left_tab", tab: left, keep_layout: true }));
  }

  row(/** @type {NoticeRow} */ one) {
    const [v, { notice, title, summary, read, at, project, session, conversation }] = [this.state.value, one];
    const [tone, kind] = kindOf(one);
    const place = project ? v.projects?.[project]?.name : (session || conversation) && "Chats";
    const [to, able] = [this.destination(one), !read && may(v, "notice.mark_read")];
    const mark = () => void send({ type: "notice.mark_read", which: { notice } });
    const go = () => {
      if (able) mark();
      if (to) this.host.leave("notifications", to);
    };
    return row(
      { name: title || kind, about: words(place, summary, since(at)), label: words(title || kind, kind, !read && "unread"), strong: !read, quiet: read, go: to || able ? go : null },
      StatusPill.new(tone, kind),
      !read && IconButton.new(`notice-read-${notice}`, "check", "Mark as read").size("sm").disabled(!able).on_click(inRow(mark)),
    );
  }

  /** One that waits: for the user's word, or for its agent to be ready. @param {ReturnType<typeof waitsOf>[number]} one */
  waiting(one) {
    const { mail, tab, session, agent, icon, title, awaiting, muted } = one;
    const v = this.state.value;
    const act = (/** @type {import("../../lib/store.js").PanelCommand} */ request) => inRow(() => void send(request));
    const drop = (tip, /** @type {import("../../lib/store.js").PanelCommand} */ request) => IconButton.new(`wait-drop-${mail ?? `held-${tab}`}`, "delete", tip).size("sm").disabled(!may(v, request.type)).on_click(act(request));
    const what = (note) => ({ icon: Icon.new(icon).ink("secondary"), name: title, about: words(one.about, note), label: `Show the tab: ${title}`, disabled: v.offline, go: () => this.host.leave("notifications", () => showTab(session, tab)) });
    if (!mail) {
      // (of the list as it is shown: with another one there by now, the core does nothing)
      const { why, count, revision } = /** @type {{ why?: HeldWhy, count: number, revision?: number }} */ (one);
      const able = SENDS.includes(why);
      const does = (/** @type {import("../../lib/protocol.gen.js").HeldAction} */ action) => ({ type: /** @type {const} */ ("agent.held"), agent, action, revision });
      return row(
        what(""),
        StatusPill.new("info", "Held"),
        Button.new(`wait-send-${tab}`).label("Send now").size("sm").disabled(!able || !may(v, "agent.held")).tooltip(able ? (why === "maybe_there" ? "It is typed once more, also if it is there already" : "Without waiting for what is typed in its tab") : `Not yet: ${WHY[why]}`).on_click(act(does("send_first"))),
        drop(count > 1 ? `Drop all ${count}` : "Drop", does("drop_all")),
      );
    }
    return row(
      what(awaiting && muted && "its tab is muted: unmute it to approve"),
      StatusPill.new(awaiting ? "warning" : "info", awaiting ? "Needs approval" : "Queued"),
      awaiting &&
        (muted
          ? Button.new(`wait-unmute-${mail}`).label("Unmute").size("sm").disabled(!may(v, "agent.mute")).on_click(act({ type: "agent.mute", agent, muted: false }))
          : Button.new(`wait-approve-${mail}`).label("Approve").variant("primary").size("sm").tooltip("The agent gets it once it is ready").disabled(!may(v, "agent.mail_approve")).on_click(act({ type: "agent.mail_approve", mail }))),
      drop("Drop", { type: "agent.mail_drop", mail }),
    );
  }

  draw(cx) {
    const v = this.state.value;
    const { rows = [], unread: count = 0 } = v.notifications ?? {};
    const waits = waitsOf(v);
    const shown = this.unread ? rows.filter((one) => !one.read) : rows;
    const none = count > 0
      ? ["Loading notifications…", "Waiting for unread updates."]
      : this.unread && rows.length > 0
        ? ["Nothing unread", "You’ve read all your notifications."]
        : ["No notifications", "You’ll see updates here when agents or jobs finish or need your attention."];
    return frame(this.modal, "Notifications", "feed").child(
      page(
        cx,
        header(cx,
          { id: "notifications", icon: "bell", title: "Notifications", about: about(v.offline, "Agent and job updates"), count: count + waits.filter((one) => one.awaiting).length, close: () => this.host.end("notifications") },
          Button.new("notices-clear").label("Clear").variant("ghost").disabled(rows.length === 0 || !may(v, "notice.clear")).on_click(() => void send({ type: "notice.clear" })),
          Button.new("notices-read-all").label("Mark all read").icon("check").variant("primary").disabled(count === 0 || !may(v, "notice.mark_read")).on_click(() => void send({ type: "notice.mark_read", which: { all: true } })),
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
          !v.notifications && waits.length === 0 && unread("bell"),
          v.notifications && shown.length === 0 && waits.length === 0 && empty("bell", none[0], none[1]),
        ]),
      ),
    );
  }
}
