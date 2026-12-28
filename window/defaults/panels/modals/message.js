// "Message": the user's own prompt to an agent, without going to its tab. Who gets it is in the bar at the top;
// asked for without one, or for a session with several, the agent is chosen first. What is typed is kept for
// that agent until the core has taken it. Whether it is taken is the core's to say.

import { div } from "gpui-kit";
import { Button, Divider, Icon, IconButton, Input, InputState, Kbd, OverlayState, Row, Stack, StatusPill, Text, TextArea, TextAreaState } from "deckhand-ui";
import { command, run, store, toast, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { plural } from "../../lib/words.js";
import { went, whyNot } from "../settings/model.js";
import { matches } from "../sidebar/model.js";
import { body, empty, frame, group, header, more, page, row, toolbar } from "./chrome.js";
import { about, agentIn, harnessName, iconOf, machineIn, may, online, showTab, shows, statusOf, unread, words } from "./parts.js";

/** @typedef {import("../../lib/protocol.gen.js").TabId} TabId */
/** @typedef {import("../../lib/protocol.gen.js").SessionId} SessionId */

const HEIGHT = 360;
/** How many agents are listed at first, and with each "Show more". */
const PAGE = 30;
const GONE = "This agent is no longer running. Your text is kept.";
const AWAY = "Its machine is offline. Your text is kept.";
const OFFLINE = "Deckhand is not connected. Your text is kept.";

/** Until when a text that came now would be held, by what the core says it would wait for. @type {Record<import("../../lib/protocol.gen.js").HeldWhy, string>} */
const HELD = {
  working: "Held until its turn is over.",
  waiting_for_user: "It waits for your answer. This is held until it has that and its turn is over.",
  user_typing: "Held until nothing is typed in its tab.",
  starting: "Held until it is up.",
  sending: "Held until it has the message before this one.",
  parked: "Its limit is reached. This is held until it can go on.",
  no_paste: "Held until it takes pasted text again.",
  unknown: "Held until it is known to be idle.",
  maybe_there: "Held: it may have the message before this one already. Its tab shows whether it does.",
  not_running: GONE,
};

const read = shows("tabs", "agents", "sessions", "projects", "workspaces", "tools", "start", "atlas", "desk", "actions");
/** @typedef {ReturnType<typeof read>} Read */
/** An agent that a message can go to. @typedef {{ tab: TabId, session: SessionId, conversation?: import("../../lib/protocol.gen.js").ConversationId, icon: string, name: string, about: string, pill: ReturnType<typeof statusOf> | null, stop?: string, note?: string }} Taker */

/** Every agent that runs, can be reached and takes a text, the last used first and the one in front of the user last. @param {Read} v @returns {Taker[]} */
export function takersOf(v) {
  const all = Object.values(v.tabs ?? {}).filter((tab) => agentIn(v, tab.tab));
  const used = (session) => v.sessions?.[session]?.used ?? 0;
  return all
    .filter(({ tab }) => {
      const { harness, activity } = agentIn(v, tab);
      const never = v.tools?.harnesses.find((one) => one.harness === harness)?.can.prompt === "no";
      return !never && online(v, tab) && activity.state !== "exited" && activity.state !== "not_started";
    })
    .toSorted((a, b) => Number(a.tab === v.desk?.tab) - Number(b.tab === v.desk?.tab) || used(b.session) - used(a.session))
    .map((one) => {
      const { tab, session, title, shows } = one;
      const { harness, role, conversation } = agentIn(v, tab);
      const [its, called] = [v.sessions?.[session], harnessName(v, harness)];
      const name = (role === "atlas" && v.atlas?.name) || its?.title || title;
      const own = title !== name && !called.startsWith(title) && all.some((other) => other !== one && other.session === session) && title; // which of them it is
      const { held = [], held_why: why } = /** @type {import("../../lib/protocol.gen.js").AgentTab} */ (shows);
      return {
        tab, session, ...(conversation && { conversation }), icon: iconOf(harness), name, pill: statusOf(one),
        about: words(its?.project ? v.projects?.[its.project]?.name : "Chats", own, called, machineIn(v, tab)?.name),
        note: words(HELD[why] ?? (held.length > 0 && "Held until it is idle."), held.length > 0 && `${plural(held.length, "message")} ${held.length === 1 ? "waits" : "wait"} already.`),
      };
    });
}

/** Why it was not sent, by the refusal's code. @param {import("../../lib/store.js").Ended} ended */
function reasonOf(ended) {
  const { code, detail } = ended.end === "refused" ? ended.refusal : { code: "", detail: undefined };
  if (code === "queue_full" && detail?.kind === "room") return `${plural(detail.used, "message")} ${detail.used === 1 ? "waits" : "wait"} for it already, and no more can.`;
  return whyNot(ended) || "You said no.";
}

export class Message {
  constructor(host) {
    this.host = host;
    this.modal = OverlayState.new("modal");
    /** The tab it is for; "" while that is chosen. @type {TabId | ""} */
    this.to = "";
    /** Whose agents there are to choose from; "": all. @type {SessionId | ""} */
    this.session = "";
    /** Who that was when it was chosen, for when it is gone. @type {Taker | null} */
    this.last = null;
    this.problem = "";
    this.limit = PAGE;
    /** What was typed for each tab, until it is sent. @type {Map<TabId, string>} */
    this.drafts = new Map();
    /** The conversation a draft was started for, so a replacement never receives it. @type {Map<TabId, import("../../lib/protocol.gen.js").ConversationId | undefined>} */
    this.draftFor = new Map();
    /** The tabs whose message is on its way. @type {Set<TabId>} */
    this.sending = new Set();
    this.search = InputState.new("Search agents");
    this.search.on("change", (_, cx) => {
      this.limit = PAGE;
      cx.notify();
    });
    this.fieldHeight = 160;
    this.field = TextAreaState.new("Write a message");
    this.field.on("change", (_, cx) => {
      if (this.to) {
        this.drafts.set(this.to, this.field.value());
        if (!this.draftFor.has(this.to)) this.draftFor.set(this.to, this.last?.conversation);
      }
      this.problem = "";
      cx.notify();
    });
    /** @type {{ readonly value: Read }} */
    this.state = watch(host.whileOpen("message", read), shallow);
  }

  opened() {
    const { tab, session = "" } = /** @type {{ tab?: TabId, session?: SessionId }} */ (store.getState().ui.message_to) ?? {};
    this.session = session;
    const all = this.among(takersOf(read(store.getState())));
    const only = tab ? all.find((one) => one.tab === tab) : all.length === 1 ? all[0] : null;
    if (only) this.write(only);
    else this.choose();
  }

  closed() {
    this.to = ""; // before the fields: what is kept stays kept
    this.field.set_value("");
    this.search.set_value("");
  }

  among = (/** @type {Taker[]} */ all) => (this.session ? all.filter((one) => one.session === this.session) : all);

  choose() {
    Object.assign(this, { to: "", limit: PAGE });
    this.search.focus();
  }

  write(/** @type {Taker} */ who) {
    Object.assign(this, { to: who.tab, last: who, problem: "" });
    this.field.set_value(this.drafts.get(who.tab) ?? "");
    this.field.focus();
  }

  /** Whatever is on screen when the answer comes: it is about the tab it was sent to, and touches no other's. */
  send(cx, /** @type {Taker} */ { tab, name, stop, conversation }) {
    const typed = this.field.value();
    const text = typed.trim();
    if (!text || stop || this.sending.has(tab)) return;
    const forConv = this.draftFor.has(tab) ? this.draftFor.get(tab) : (this.last?.tab === tab ? this.last.conversation : conversation);
    this.sending.add(tab);
    this.problem = "";
    cx.notify();
    cx.spawn(async (cx) => {
      const ended = await command({ type: "agent.send", to: tab, text, wake: true, ...(forConv && { conversation: forConv }) });
      this.sending.delete(tab);
      if (went(ended)) {
        const { state = "delivered", waits = "" } = ended.end === "ok" ? ended.reply : {};
        toast(waits ? `${name} gets it later: ${waits}` : state === "queued" ? `${name} gets it once it is idle` : `Sent to ${name}`, "success");
        if (this.drafts.get(tab) === typed) {
          this.drafts.delete(tab);
          this.draftFor.delete(tab);
          if (this.to === tab) this.host.end("message");
        }
      } else if (this.to === tab) {
        this.problem = ended.end === "unknown" ? reasonOf(ended) : `Not sent. ${reasonOf(ended)}`;
        this.field.focus();
      } else toast(ended.end === "unknown" ? `${name}: ${reasonOf(ended)}` : `${name} did not get your message, which is kept. ${reasonOf(ended)}`, "danger");
      cx.notify();
    });
  }

  // ---- drawing ----

  close = () => this.host.end("message");

  choosing(cx, /** @type {Taker[]} */ all) {
    const v = this.state.value;
    const found = all.filter((one) => matches(this.search.value().trim(), one.name, one.about));
    const go = (who, cx) => (this.write(who), cx.notify());
    const none = all.length === 0;
    const known = v.tabs && v.agents;
    return {
      title: "Message an agent",
      submit: found.length > 0 ? (cx) => go(found[0], cx) : null,
      parts: [
        header(cx, { id: "message", icon: "message-circle", title: "Message an agent", about: about(v.offline, ""), close: this.close }),
        !none && toolbar(Input.new(this.search).label("Search agents").prefix(Icon.new("search").size("sm").ink("muted")).flex_1()),
        body("message-agents", [
          found.length > 0 &&
            group("", 0, found.slice(0, this.limit).map((one) => row({ icon: Icon.new(one.icon).ink("secondary"), name: one.name, about: one.about, label: `Message ${one.name}, ${one.about}`, go: (cx) => go(one, cx) }, StatusPill.new(...one.pill)))),
          more("message-more", found.length - this.limit, () => (this.limit += PAGE)),
          !known && unread("message-circle"),
          known && none && empty("message-circle", "No agent to write to", "Start a session to send a message to its agent.", Button.new("message-new").label("New session…").on_click(() => this.host.leave("message", () => run("new_session")))),
          !none && found.length === 0 && empty("search", "No agent found", "Try a different session, project or agent name."),
        ]),
      ],
    };
  }

  writing(cx, /** @type {Taker} */ who, others) {
    const { name, icon, about, pill, note = "", tab, session } = who;
    const v = this.state.value;
    const stop = v.offline ? OFFLINE : (who.stop ?? "");
    const sending = this.sending.has(tab);
    const ready = !stop && !sending && may(v, "agent.send") && this.field.value().trim() !== "";
    const said = this.problem || stop || note;
    return {
      title: `Message ${name}`,
      submit: ready ? (cx) => this.send(cx, who) : null,
      parts: [
        header(cx,
          { id: "message", icon, title: name, about, close: this.close },
          pill && StatusPill.new(...pill),
          others && IconButton.new("message-other", "users", "Choose another agent").on_click((_, cx) => (this.choose(), cx.notify())),
          v.tabs?.[tab] && !v.offline && IconButton.new("message-tab", "arrow-right", "Show its tab").on_click(() => this.host.leave("message", () => showTab(session, tab))),
        ),
        Stack.new().flex_1().min_h_0().inset("lg", "md").child(
          div().id("message-space").size_full().on_size_change(({ height }, cx) => {
            // The recipient, delivery note and any refusal can all wrap. Use only the space between them.
            const room = Math.max(1, Math.floor(height));
            if (room !== this.fieldHeight) {
              this.fieldHeight = room;
              cx.notify();
            }
          }).child(TextArea.new(this.field).label(`Message to ${name}`).height(this.fieldHeight).disabled(sending)),
        ),
        Divider.new(),
        Row.new()
          .flex_none()
          .inset("lg", "md")
          .spacing("sm")
          .child(Text.new(said).size("sm").ink(this.problem ? "danger" : stop ? "warning" : "muted").wrap().flex_1().min_w_0())
          .child(Kbd.new("cmd-enter"))
          .child(Button.new("message-send").label("Send").variant("primary").loading(sending).disabled(!ready).on_click((_, cx) => this.send(cx, who))),
      ],
    };
  }

  draw(cx) {
    const all = this.among(takersOf(this.state.value));
    const who = this.to ? (all.find((one) => one.tab === this.to) ?? { ...this.last, pill: null, stop: online(this.state.value, this.to) ? GONE : AWAY }) : null;
    const { title, submit, parts } = who ? this.writing(cx, who, all.some((one) => one !== who)) : this.choosing(cx, all);
    return frame(this.modal, title, "note")
      .height(HEIGHT)
      .submit_disabled(!submit)
      .on_submit((cx) => submit?.(cx))
      .child(page(cx, ...parts));
  }
}
