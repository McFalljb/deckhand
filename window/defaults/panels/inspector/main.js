// The agent sidebar, right of the work: what the session's agents ask and run, and the mods' panes.
// session.js draws it; this has what is watched, what is folded and open, and the one field that is
// written in at a time. While it is shut, the work has a slim rail in its place (panels/work/rail.js).

import { Background, View, div } from "gpui-kit";
import { Button, Divider, IconButton, Input, InputState, OverlayState, Panel, Row, ScrollArea, Section, Stack, Text } from "deckhand-ui";
import { command, run, setUi, toast, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { Answer } from "./answer.js";
import { detail } from "./detail.js";
import { agentsOf, docOf, sessionOf, toolsOf } from "./model.js";
import { sessionTab } from "./session.js";

export default class Inspector extends View {
  init(_, cx) {
    this.cx = cx; // good across an `await`, which a handler's is not
    this.session = watch(sessionOf, shallow);
    this.agents = watch(agentsOf, shallow);
    this.doc = watch(docOf, shallow);
    this.tools = watch(toolsOf, shallow);
    /** Whether what an agent's rows offer may be done from here, and its questions answered. */
    this.mayAct = watch((s) => s.desk.allowed?.["panel.action"] === true);
    this.mayAnswer = watch((s) => s.desk.allowed?.action_item_answer !== false);
    /** The answers the agents have yet to receive: `tab:item:rev` to its `selected` and `text`. */
    this.queued = watch((s) => s.queued_answers);
    this.mods = watch((s) => s.mods.items);

    /** Sections that are closed, rows that are open, lists shown whole: by their key. */
    this.toggled = new Set();
    /** Options chosen and not sent yet, by the key of their question's field. @type {Map<string, Set<number>>} */
    this.chosen = new Map();
    this.field = InputState.new("Write, then press Enter");
    this.field.on("submit", (_, cx) => this.submit(cx));
    this.field.on("change", (_, cx) => {
      if (this.details.is_open()) cx.notify();
    });
    /**
     * What the field is for: its key, the command of what is written, the text it began with, and
     * whether it is sent without any.
     * @type {{ key: string; make: (text: string) => import("deckhand").Command; from: string; blank: () => boolean } | null}
     */
    this.writing = null;
    this.drafts = new Map();
    this.sending = false;
    this.answer = new Answer(this);
    this.wanted = watch((s) => s.ui.answer_open === true);
    this.details = OverlayState.new("modal");
    /** The worker or the shell whose details are open, by its key. */
    this.inspected = "";
  }

  /** The palette's "Answer open action item": all of the first question that waits. After a draw, which changes nothing. */
  answerFirst() {
    setUi({ answer_open: null });
    const agent = this.agents.value.find((one) => one.action_items?.some((item) => item.status === "open"));
    if (!agent || !this.mayAnswer.value) return toast("No question is open here", "info");
    this.answer.open(this.cx, agent, agent.action_items.find((item) => item.status === "open"));
  }

  // ---- what its sections share ----

  /** Sends a command and says why it was refused. One to confirm first is asked about by the window. */
  async send(/** @type {import("deckhand").Command} */ request) {
    const result = await command(request);
    if (!result.ok && !result.needs_confirmation) toast(result.error || "Deckhand could not do that", "danger");
    return result;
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
   * `from` the text it has at first, and `blank` says whether it can be sent without any.
   */
  composer(key, label, make, from = "", blank = () => false) {
    if (this.writing?.key !== key) {
      return Button.new(`write-${key}`).label(label).icon("pencil").size("sm").disabled(this.sending).on_click((_, cx) => this.write(cx, { key, make, from, blank }));
    }
    return Row.new()
      .w_full()
      .spacing("xs")
      .child(Input.new(this.field).label(label).disabled(this.sending).flex_1().min_w_0())
      .when(!key.startsWith("detail-"), (row) => row.child(Button.new(`send-${key}`).label("Send").variant("primary").loading(this.sending).on_click((_, cx) => this.submit(cx))))
      .child(IconButton.new(`cancel-${key}`, "close", "Close").disabled(this.sending).on_click((_, cx) => this.write(cx)));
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
    if (writing?.key.startsWith("detail-") && !this.mayAct.value) return;
    if (writing && (text !== "" || writing.blank())) this.deliver(cx, writing.key, writing.make(text));
  }

  /** Sends what was chosen or written for `key`. Once it is taken, what was drafted of it is done with. */
  deliver(cx, key, request) {
    if (this.sending) return;
    this.sending = true;
    cx.notify();
    cx.spawn(async (cx) => {
      const { ok, data } = await this.send(request);
      this.sending = false;
      if (ok) {
        this.chosen.delete(key);
        if (this.writing?.key === key) {
          this.drafts.delete(key);
          this.writing = null;
          this.field.set_value("");
        }
        this.answer.sent(key);
        toast(data?.waits ? `It is sent later: ${data.waits}` : "Sent", "success");
      }
      cx.notify();
    });
  }

  // ---- the panel ----

  /** The way to shut it, as high as the header of the session beside it. */
  header(cx) {
    const { primary, surface } = cx.theme().colors;
    return Stack.new()
      .bg(Background.linear_gradient(108, primary, surface).opacity(0.1))
      .flex_none()
      .child(
        Row.new().h(44).inset("sm", "none").spacing("sm")
          .child(IconButton.new("inspector-close", "panel-right", "Hide the agent sidebar, ⌥⌘B").variant("ghost").on_click(() => run("toggle_right")))
          .child(Text.new("Inspector").weight("semibold").flex_1().min_w_0()),
      )
      .child(Divider.new());
  }

  render(cx) {
    if (this.wanted.value) Promise.resolve().then(() => this.wanted.value && this.answerFirst());
    const panel = Panel.new()
      .child(this.header(cx))
      .child(ScrollArea.new("inspector-session").child(sessionTab(this, cx)))
      .child(detail(this, cx))
      .child(this.answer.render());
    // a file that is dropped here is for nothing in it, and the window does not open it either
    return div().size_full().on_drop(() => {}).child(panel);
  }
}
