// The agent sidebar, right of the work: what the session's agents ask and run, and the plugins' panes.
// session.js draws it; this has what is watched, what is folded and open, and the one field that is
// written in at a time. While it is shut, the work has a slim rail in its place (panels/work/rail.js).

import { View, div } from "gpui-kit";
import { Button, Divider, IconButton, Input, InputState, OverlayState, Panel, Row, ScrollArea, Section, Stack, Text } from "deckhand-ui";
import { command, run, setUi, toast, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { went, whyNot } from "../settings/model.js";
import { sidebarGround } from "../sidebar/ground.js";
import { Answer } from "./answer.js";
import { detail } from "./detail.js";
import { agentRowsOf, agentTabsOf, changesIn, docOf, dockOf, handoffOf, isOffline, isUnread, missingOf, panesOf, sessionOf, waitsFor } from "./model.js";
import { sessionTab } from "./session.js";

/** @import { Command, PanelActionReply } from "../../lib/protocol.gen.js" */
/** @import { Ended, PanelCommand } from "../../lib/store.js" */
/** @import { Agent } from "./model.js" */

const sameRows = (a, b) => a.length === b.length && a.every((one, i) => shallow(one, b[i]));

export default class Inspector extends View {
  init(_, cx) {
    this.cx = cx; // good across an `await`, which a handler's is not
    this.unread = watch(isUnread);
    this.offline = watch(isOffline);
    this.missing = watch(missingOf, shallow);
    this.session = watch(sessionOf, shallow);
    this.agentTabs = watch(agentTabsOf, shallow);
    this.rows = watch(agentRowsOf, shallow);
    this.doc = watch(docOf, shallow);
    this.tools = watch((s) => (docOf(s) ? s.views.tools : null));
    this.harnesses = watch((s) => s.views.tools?.harnesses);
    this.dock = watch(dockOf);
    this.handoff = watch(handoffOf, sameRows);
    this.panes = watch(panesOf, sameRows);
    /** What may be sent from here. */
    this.can = watch((s) => s.views.actions?.can);
    /** Whether the Inspector is open on screen (false cancels the elapsed-time timer). */
    this.shown = watch((s) => s.views.navigation?.right_open !== false);

    /** Sections that are closed, rows that are open, lists shown whole: by their key. */
    this.toggled = new Set();
    /** Options chosen and not sent yet, by the key of their question's field. @type {Map<string, Set<number>>} */
    this.chosen = new Map();
    this.field = InputState.new("Write, then press Enter");
    this.field.on("submit", (_, cx) => this.submit(cx));
    /**
     * What the field is for: its key, the command of what is written, the text it began with, and
     * whether it is sent without any.
     * @type {{ key: string; make: (text: string) => Command; from: string; blank: () => boolean } | null}
     */
    this.writing = null;
    /** What was written and not sent, by the key it is for. @type {Map<string, string>} */
    this.drafts = new Map();
    /** The keys of what is on its way: nobody changes that meanwhile. */
    this.sending = new Set();
    this.answer = new Answer(this);
    this.wanted = watch((s) => s.ui.answer_open === true);
    this.details = OverlayState.new("modal");
    /** The worker or the shell whose details are open, by its key. */
    this.inspected = "";
    /** The pending elapsed-time refresh timer and when it fires; null when idle. @type {{ handle: { cancel: () => void }; at: number } | null} */
    this.tick = null;
  }

  /** The tabs that have an agent, with it. Of a machine that isn't linked nothing is shown as if it ran. @returns {Agent[]} */
  agents() {
    if (this.session.value?.away) return [];
    return Object.values(this.agentTabs.value).flatMap(({ tab, shows }) => (shows.kind === "agent" ? [{ tab, shows, row: this.rows.value[shows.agent] }] : []));
  }

  /** The palette's "Answer open action item": all of the first question that waits. After a draw, which changes nothing. */
  answerFirst() {
    setUi({ answer_open: null });
    const [first] = this.agents().flatMap((agent) => (agent.shows.action_items ?? []).filter(({ state }) => state.state === "open").map((item) => ({ agent, item })));
    if (!first) return toast("No question is open here", "info");
    if (!this.may("action_item.answer")) return toast(this.offline.value ? "Core is offline" : "Cannot answer right now", "warning");
    this.answer.open(this.cx, first.agent, first.item);
  }

  // ---- what its sections share ----

  /** Whether a command can be sent now. @param {Command["type"]} name */
  may(name) {
    return !this.offline.value && this.can.value?.includes(name) === true;
  }

  /** Sends a command and says why it was not done. @param {Command} request @returns {Promise<Ended>} */
  async send(request) {
    const ended = this.may(request.type) ? await command(/** @type {PanelCommand} */ (request)) : /** @type {Ended} */ ({ end: "not_run", why: this.offline.value ? "offline" : "not_allowed" });
    const declined = ended.end === "refused" && ended.refusal.code === "declined";
    if (!went(ended) && !declined) toast(whyNot(ended) || "Deckhand could not do that", "danger");
    return ended;
  }

  /** What a row of an agent's panel does. It can say which tab to show, for who is still at that session. @param {Extract<Command, { type: "panel.action" }>} request */
  async act(request) {
    const from = this.session.value?.id;
    const ended = await this.send(request);
    const { tab } = /** @type {PanelActionReply} */ (ended.end === "ok" ? ended.reply : {});
    if (tab && from === this.session.value?.id) await this.send({ type: "tab.focus", tab: tab });
    return ended;
  }

  has(key) {
    return this.toggled.has(key);
  }

  toggle(cx, key) {
    if (!this.toggled.delete(key)) this.toggled.add(key);
    cx.notify();
  }

  /** Opens the details of a worker or a shell. */
  inspect(cx, key) {
    this.inspected = key;
    this.details.open();
    cx.notify();
  }

  /** Draws again when a time that is shown is another. Cancels when nothing runs or the sidebar is shut, and reschedules sooner when a fresher task appears. */
  times(all) {
    const ms = this.shown.value ? changesIn(all) : Infinity;
    if (ms === Infinity) {
      this.tick?.handle.cancel();
      this.tick = null;
      return;
    }
    const at = Date.now() + ms;
    if (this.tick && this.tick.at <= at) return;
    this.tick?.handle.cancel();
    const tick = {
      at,
      handle: this.cx.timer.after(ms, () => {
        if (this.tick !== tick) return;
        this.tick = null;
        this.cx.notify();
      }),
    };
    this.tick = tick;
  }

  /** A titled group that folds. `count` is a number, or words that say more. */
  group(key, title, count, children) {
    const closed = this.has(`closed:${key}`);
    const chevron = IconButton.new(`fold-${key}`, closed ? "chevron-right" : "chevron-down", closed ? `Show ${title}` : `Hide ${title}`);
    const section = Section.new(title);
    if (typeof count === "number") section.count(count);
    else if (count) section.action(Text.new(count).size("xs").ink("secondary").wrap());
    section.action(chevron.variant("ghost").size("sm").on_click((_, cx) => this.toggle(cx, `closed:${key}`)));
    return closed ? section : section.children(children);
  }

  /**
   * The button that opens the field for `key`, or the field itself. `make` is the command of its text,
   * `from` the text it has at first, and `blank` says whether it can be sent without any. `off`: not now, and what was
   * written stays.
   * @param {(text: string) => Command} make
   */
  composer(key, label, make, { off = false, from = "", blank = () => false } = {}) {
    const busy = this.sending.has(key);
    if (this.writing?.key !== key) {
      return Button.new(`write-${key}`).label(label).icon("pencil").size("sm").disabled(off || busy).on_click((_, cx) => this.write(cx, { key, make, from, blank }));
    }
    this.writing.make = make;
    this.writing.blank = blank;
    return Row.new().w_full().spacing("xs")
      .child(Input.new(this.field).label(label).disabled(busy).flex_1().min_w_0())
      .child(Button.new(`send-${key}`).label("Send").variant("primary").loading(busy).disabled(off).on_click((_, cx) => this.submit(cx)))
      .child(IconButton.new(`cancel-${key}`, "close", "Close").disabled(busy).on_click((_, cx) => this.write(cx)));
  }

  /** Moves the field, or puts it away. What was written elsewhere is there again on the way back. */
  write(cx, next = null) {
    const { writing, drafts } = this;
    if (writing && this.field.value() !== writing.from) drafts.set(writing.key, this.field.value());
    else if (writing) drafts.delete(writing.key);
    this.writing = next;
    this.field.set_value(next ? (drafts.get(next.key) ?? next.from) : "");
    if (next) this.field.focus();
    cx.notify();
  }

  submit(cx) {
    const text = this.field.value().trim();
    const writing = this.writing;
    if (writing && (text !== "" || writing.blank())) this.deliver(cx, writing.key, writing.make(text));
  }

  /**
   * Sends what was chosen or written for `key`. Once it is taken, what was drafted of that is done with, and nothing else: the
   * field and the dialog can be at another question by then, and a note that wasn't in sight didn't go. Not taken, all stays.
   * @param {Command} request
   */
  deliver(cx, key, request) {
    if (this.sending.has(key)) return;
    this.sending.add(key);
    const isWritten = this.writing?.key === key || this.answer.field === key;
    cx.notify();
    cx.spawn(async (cx) => {
      const ended = await (request.type === "panel.action" ? this.act(request) : this.send(request));
      this.sending.delete(key);
      if (went(ended)) {
        this.chosen.delete(key);
        if (isWritten) this.drafts.delete(key);
        if (this.writing?.key === key) {
          this.writing = null;
          this.field.set_value("");
        }
        this.answer.sent(key);
        const waits = request.type === "action_item.answer" ? this.waits(request) : "";
        toast(waits ? `It is sent later: ${waits}` : "Sent", "success");
      }
      cx.notify();
    });
  }

  /** Why the agent hasn't an answer yet that was taken; "" when it has. The core shows that before it says that it is done. */
  waits(/** @type {Extract<Command, { type: "action_item.answer" }>} */ { agent, item }) {
    const shows = this.agents().find((one) => one.shows.agent === agent)?.shows;
    return shows?.action_items?.some(({ asked, state }) => asked.item === item && state.state === "answered") ? waitsFor(shows) : "";
  }

  // ---- the panel ----

  /** The way to shut it, as high as the header of the session beside it. */
  header() {
    return Stack.new().flex_none()
      .child(Row.new().h(44).inset("sm", "none").child(IconButton.new("inspector-close", "panel-right", "Hide the agent sidebar, ⌥⌘B").variant("ghost").on_click(() => run("toggle_right"))))
      .child(Divider.new());
  }

  render(cx) {
    if (this.wanted.value) Promise.resolve().then(() => this.wanted.value && this.answerFirst());
    const panel = sidebarGround(cx.theme().colors, true)
      .child(this.header())
      .child(ScrollArea.new("inspector-session").child(sessionTab(this, cx)))
      .child(detail(this, cx))
      .child(this.answer.render());
    // a file that is dropped here is for nothing in it, and the window does not open it either
    return div().size_full().on_drop(() => {}).child(Panel.new().child(panel));
  }
}
