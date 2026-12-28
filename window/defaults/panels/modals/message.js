// "Message": the user's own prompt to an agent, without going to its tab. Who gets it is in the bar at the top;
// asked for without one, or for a session with several, the agent is chosen first. What is typed is kept for
// that agent until the core has taken it.

import { div } from "gpui-kit";
import { Button, Divider, Icon, IconButton, Input, InputState, Kbd, OverlayState, Row, Stack, StatusPill, Text, TextArea, TextAreaState } from "deckhand-ui";
import { command, run, store, toast, watch } from "deckhand";
import { matches } from "../sidebar/model.js";
import { takersOf } from "./agents.js";
import { body, empty, frame, group, header, more, page, row, toolbar } from "./chrome.js";
import { showTab } from "./parts.js";

const HEIGHT = 360;
/** How many agents are listed at first, and with each "Show more". */
const PAGE = 30;
const GONE = "This agent is no longer running. Your text is kept.";

/** The list is made anew at each change of the core's: the same agents are the same list. */
const same = (a, b) => a === b || JSON.stringify(a) === JSON.stringify(b);

/** The core's refusals that name its own parts, in plain words. */
const PLAIN = [
  [/waiting for the user/, "pi waits for your answer first."],
  [/no bridge connected/, "pi is not ready yet. Try again in a moment."],
];
const reasonOf = (error = "") => PLAIN.find(([words]) => /** @type {RegExp} */ (words).test(error))?.[1] ?? (error ? error[0].toUpperCase() + error.slice(1) : "Deckhand refused it");

/** @param {ReturnType<typeof import("../sidebar/model.js").statusOf> | null} pill */
const pillIn = (pill) => pill && StatusPill.new(...pill);

export class Message {
  constructor(host) {
    this.host = host;
    this.modal = OverlayState.new("modal");
    this.to = 0; // the tab it is for; 0 while that is chosen
    this.session = 0; // whose agents there are to choose from; 0: all
    this.last = null; // who that was when it was chosen, for when it is gone
    this.problem = "";
    this.limit = PAGE;
    this.drafts = new Map(); // what was typed for each tab, until it is sent
    this.sending = new Set(); // the tabs whose message is on its way
    this.search = InputState.new("Search agents");
    this.search.on("change", (_, cx) => {
      this.limit = PAGE;
      cx.notify();
    });
    this.fieldHeight = 160;
    this.field = TextAreaState.new("Write a message");
    this.field.on("change", (_, cx) => {
      if (this.to) this.drafts.set(this.to, this.field.value());
      this.problem = "";
      cx.notify();
    });
    this.agents = watch(host.whileOpen("message", takersOf), same);
  }

  opened() {
    const { tab = 0, session = 0 } = /** @type {any} */ (store.getState().ui.message_to) ?? {};
    this.session = session;
    const all = this.among(takersOf(store.getState()));
    const only = tab ? all.find((one) => one.tab === tab) : all.length === 1 ? all[0] : null;
    if (only) this.write(only);
    else this.choose();
  }

  closed() {
    this.to = 0; // before the fields: what is kept stays kept
    this.field.set_value("");
    this.search.set_value("");
  }

  among = (all) => (this.session ? all.filter((one) => one.session === this.session) : all);

  choose() {
    Object.assign(this, { to: 0, limit: PAGE });
    this.search.focus();
  }

  write(who) {
    Object.assign(this, { to: who.tab, last: who, problem: "" });
    this.field.set_value(this.drafts.get(who.tab) ?? "");
    this.field.focus();
  }

  /** Whatever is on screen when the answer comes: it is about the tab it was sent to, and touches no other's. */
  send(cx, { tab, kind, name, away, stop }) {
    const text = this.field.value().trim();
    if (!text || stop || this.sending.has(tab)) return;
    this.sending.add(tab);
    this.problem = "";
    cx.notify();
    cx.spawn(async (cx) => {
      const { ok, error, data } = await command({ type: kind === "pi" ? "pi_prompt" : "claude_prompt", tab_id: tab, text });
      this.sending.delete(tab);
      if (ok) {
        this.drafts.delete(tab);
        // another machine does not say whether it waits
        toast(data?.waits ? `${name} gets it later: ${data.waits}` : away && kind !== "pi" ? `${name} gets it once it is idle` : `Sent to ${name}`, "success");
        if (this.to === tab) this.host.end("message");
      } else if (this.to === tab) {
        this.problem = `Not sent. ${reasonOf(error)}`;
        this.field.focus();
      } else toast(`${name} did not get your message, which is kept. ${reasonOf(error)}`, "danger");
      cx.notify();
    });
  }

  // ---- drawing ----

  close = () => this.host.end("message");

  choosing(cx, all) {
    const found = all.filter((one) => matches(this.search.value().trim(), one.name, one.about));
    const go = (who, cx) => (this.write(who), cx.notify());
    const none = all.length === 0;
    return {
      title: "Message an agent",
      submit: found.length > 0 ? (cx) => go(found[0], cx) : null,
      parts: [
        header(cx, { id: "message", icon: "message-circle", title: "Message an agent", close: this.close }),
        !none && toolbar(Input.new(this.search).label("Search agents").prefix(Icon.new("search").size("sm").ink("muted")).flex_1()),
        body("message-agents", [
          found.length > 0 &&
            group("", 0, found.slice(0, this.limit).map((one) => row({ icon: Icon.new(one.icon).ink("secondary"), name: one.name, about: one.about, label: `Message ${one.name}, ${one.about}`, go: (cx) => go(one, cx) }, pillIn(one.pill)))),
          more("message-more", found.length - this.limit, () => (this.limit += PAGE)),
          none
            ? empty("message-circle", "No agent to write to", "Start a session to send a message to its agent.", Button.new("message-new").label("New session…").on_click(() => this.host.leave("message", () => run("new_session"))))
            : found.length === 0 && empty("search", "No agent found", "Try a different session, project or agent name."),
        ]),
      ],
    };
  }

  writing(cx, who, others) {
    const { name, icon, about, pill, stop = "", note = "", tab, session } = who;
    const sending = this.sending.has(tab);
    const ready = !stop && !sending && this.field.value().trim() !== "";
    const said = this.problem || stop || note;
    return {
      title: `Message ${name}`,
      submit: ready ? (cx) => this.send(cx, who) : null,
      parts: [
        header(cx,
          { id: "message", icon, title: name, about, close: this.close },
          pillIn(pill),
          others && IconButton.new("message-other", "users", "Choose another agent").on_click((_, cx) => (this.choose(), cx.notify())),
          stop !== GONE && IconButton.new("message-tab", "arrow-right", "Show its tab").on_click(() => this.host.leave("message", () => showTab(session, tab))),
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
    const all = this.among(this.agents.value ?? []);
    const who = this.to ? (all.find((one) => one.tab === this.to) ?? { ...this.last, pill: null, stop: GONE }) : null;
    const { title, submit, parts } = who ? this.writing(cx, who, all.some((one) => one !== who)) : this.choosing(cx, all);
    return frame(this.modal, title, "note")
      .height(HEIGHT)
      .submit_disabled(!submit)
      .on_submit((cx) => submit?.(cx))
      .child(page(cx, ...parts));
  }
}
