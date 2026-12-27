// The sidebar's two dialogs: the one that asks for a name, a path or a port, and the one with a session's
// info. Both are over the window, so no list moves for them.

import { Button, FormModal, Icon, Input, InputState, KeyValueRow, OverlayState, Row, Stack, Text } from "deckhand-ui";
import { command, store, toast } from "deckhand";
import { browseButton } from "../modals/folder.js";
import { whyNot, went } from "../settings/model.js";
import { canSend, current } from "./act.js";
import { matches } from "./model.js";

/** How many folders are offered under a path. */
const OFFERED = 6;

/**
 * What is asked for. `make` is the command of what was typed, or what is wrong with it. `offers` are
 * folders to choose instead of typing one. `folder`: it is a folder of this Mac, which can be chosen in its
 * own chooser too. `then`: what is done once its command is.
 * @typedef {{ title: string, label: string, submit: string, value?: string, blank?: boolean, folder?: boolean, help?: string, offers?: { label: string, path: string }[], owner?: object, make: (text: string) => object | string, then?: () => void }} Question
 */

/** One field, and its command. A command that is refused leaves it open. */
export class Prompt {
  constructor() {
    this.modal = OverlayState.new("modal");
    this.field = InputState.new("");
    this.field.on("change", (_, cx) => {
      this.problem = "";
      this.edited();
      cx.notify();
    });
    /** @type {Question | null} */
    this.question = null;
    this.problem = "";
    this.sending = false;
  }

  /** What is typed is asked about before it is lost. */
  edited() {
    this.modal.set_dirty(this.field.value() !== (this.question?.value ?? ""));
  }

  open(cx, /** @type {Question} */ question) {
    Object.assign(this, { question, problem: "", sending: false });
    this.field.set_value(question.value ?? "");
    this.modal.open();
    this.edited(); // (it was open already)
    this.field.focus();
    cx.notify();
  }

  submit(cx, text = this.field.value().trim()) {
    const { question } = this;
    if (!question || this.sending || (!text && !question.blank)) return;
    const request = /** @type {import("../../lib/store.js").PanelCommand | string} */ (question.make(text));
    if (typeof request === "string") {
      this.problem = request;
      return cx.notify();
    }
    if (!canSend(request.type) || (question.owner && !current(question.owner))) {
      this.problem = "Not available now. Check the selection and connection.";
      return cx.notify();
    }
    const typed = this.field.value();
    this.sending = true;
    cx.notify();
    cx.spawn(async (cx) => {
      const ended = await command(request);
      if (this.question !== question) return;
      this.sending = false;
      if (this.field.value() === typed) {
        if (went(ended)) {
          this.modal.commit();
          question.then?.();
        } else this.problem = whyNot(ended);
      }
      cx.notify();
    });
  }

  /** A folder that was chosen is all there is to say: it is used at once, and stays in the field if it is refused. */
  chosen(cx, path) {
    this.field.set_value(path);
    this.edited();
    this.submit(cx, path);
  }

  draw() {
    const { question } = this;
    const typed = this.field.value().trim();
    const offers = (question?.offers ?? []).filter((one) => matches(typed, one.label, one.path)).slice(0, OFFERED);
    return FormModal.new(this.modal, question?.title ?? "")
      .width(440)
      .submit_label(question?.submit ?? "Save")
      .submit_disabled(!typed && !question?.blank)
      .submitting(this.sending)
      .on_submit((cx) => this.question === question && this.submit(cx))
      .on_close((_, cx) => {
        if (this.question === question) this.question = null;
        cx.notify();
      })
      .child(
        Stack.new()
          .spacing("xs")
          .child(Text.new(question?.label ?? "").weight("medium"))
          .child(
            Row.new()
              .spacing("sm")
              .child(Input.new(this.field).label(question?.label ?? "").invalid(this.problem !== "").flex_1().min_w_0())
              .when(!!question?.folder, (row) => row.child(browseButton("prompt-browse", (path, cx) => this.question === question && this.chosen(cx, path)))),
          )
          .when(!!(this.problem || question?.help), (it) => it.child(Text.new(this.problem || question.help).size("sm").ink(this.problem ? "danger" : "muted").wrap())),
      )
      .when(offers.length > 0, (form) =>
        form.child(
          Stack.new().children(
            offers.map(({ label, path }) =>
              Row.new()
                .spacing("sm")
                .inset("sm", "xs")
                .label(`Choose ${label}`)
                .on_click((_, cx) => this.question === question && this.submit(cx, path))
                .child(Icon.new("folder").size("sm").ink("muted"))
                .child(Text.new(label).flex_none())
                .child(Text.new(path).size("xs").ink("muted").flex_1()),
            ),
          ),
        ),
      );
  }
}

/** The core's facts about a session, by their names on the wire. @type {[string, string, boolean?][]} */
const FACTS = [["title", "Title"], ["project", "Project"], ["folder", "Folder", true], ["harness", "Agent"], ["model", "Model"], ["created", "Created"], ["changed", "Modified"], ["used", "Last used"], ["conversation", "Session", true], ["file", "File", true]];

/** `2026-11-01T12:00:03Z` as it is read. */
const readable = (value) => (typeof value === "number" ? new Date(value).toISOString() : String(value)).replace(/^(\d{4}-\d\d-\d\d)T(\d\d:\d\d).*Z$/, "$1 $2 UTC");

/** What the core says of a session, to read, to copy, and to send to Atlas. */
export class Info {
  constructor() {
    this.modal = OverlayState.new("modal");
    this.of = null; // the session it is about, as the commands name one
    this.facts = null;
    this.error = "";
    this.sending = false;
  }

  open(cx, session) {
    if (!canSend("conversation.info") || !current(session)) return;
    const of = { session, conversation: session.conversation, atlas: store.getState().views.atlas?.agent };
    Object.assign(this, { of, facts: null, error: "", sending: false });
    this.modal.open();
    cx.notify();
    cx.spawn(async (cx) => {
      const ended = await command({ type: "conversation.info", conversation: of.conversation });
      if (this.of !== of) return;
      if (ended.end === "ok" && ended.reply.conversation === of.conversation && current(session)) this.facts = ended.reply;
      else this.error = whyNot(ended) || "Deckhand could not read it";
      cx.notify();
    });
  }

  hand(cx, of, copy) {
    if (!of || this.of !== of || !this.facts || this.sending || !current(of.session)) return;
    if (!canSend(copy ? "conversation.info" : "agent.send") || (!copy && (!of.atlas || of.atlas !== store.getState().views.atlas?.agent))) return;
    const text = this.facts.text;
    this.sending = true;
    cx.notify();
    cx.spawn(async (cx) => {
      const ended = copy ? await command({ type: "conversation.info", conversation: of.conversation, copy: true }) : await command({ type: "agent.send", to: of.atlas, text });
      if (this.of !== of) return;
      this.sending = false;
      if (went(ended)) {
        if (copy) toast("Copied", "success");
        this.modal.commit();
      } else toast(whyNot(ended), "danger");
      cx.notify();
    });
  }

  draw(agent) {
    const { of } = this;
    const facts = FACTS.filter(([field]) => this.facts?.[field]);
    return FormModal.new(this.modal, "Session info")
      .width(560)
      .submit_label("Copy")
      .submit_disabled(!this.facts || !canSend("conversation.info"))
      .submitting(this.sending)
      .on_submit((cx) => this.hand(cx, of, true))
      .on_close((_, cx) => {
        if (this.of === of) this.of = null;
        cx.notify();
      })
      .when(!!this.facts, (form) => form.footer_action(Button.new("info-send").label(`Send to ${agent}`).icon("bot").size("lg").disabled(this.sending || !of?.atlas || !canSend("agent.send")).on_click((_, cx) => this.hand(cx, of, false))))
      .child(
        this.facts
          ? Stack.new().spacing("xs").children(facts.map(([field, name, mono = false]) => KeyValueRow.new(name, readable(this.facts[field])).mono(mono)))
          : Text.new(this.error || "Loading…").ink(this.error ? "danger" : "muted").wrap(),
      );
  }
}
