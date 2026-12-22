// The whole of an agent's question, over the window: what it is about, its choices, what happens without
// an answer, and room for words. It has the draft of the short way in the Inspector, but nothing goes to
// the agent before Submit.

import { Badge, Card, FormModal, Icon, OverlayState, Row, Section, Stack, Text, TextArea, TextAreaState } from "deckhand-ui";
import { answerTo, fieldOf, queuedOf } from "./session.js";

/** What the core takes of an answer's words (`ACTION_ITEM_ANSWER_TEXT_MAX`, src/core/action_items.odin). */
const BYTES_MAX = 4096;

export class Answer {
  /** In the view's `init`. */
  constructor(view) {
    this.view = view;
    this.overlay = OverlayState.new("modal");
    this.text = TextAreaState.new("Write your answer");
    this.text.on("change", (_, cx) => {
      if (this.field) view.drafts.set(this.field, this.text.value());
      cx.notify();
    });
    /** The question that is open, by the key of its draft; "" for none. */
    this.field = "";
  }

  open(cx, agent, item) {
    const { view } = this;
    const field = fieldOf(agent, item);
    if (view.writing) view.write(cx); // the short way's field is one of the same draft
    this.field = "";
    this.text.set_value(view.drafts.get(field) ?? queuedOf(view, agent, item)?.text ?? "");
    this.field = field;
    this.overlay.open();
    if ((item.options ?? []).length === 0) this.text.focus();
    cx.notify();
  }

  /** An answer was taken: when it is the one that is open, that is done with. */
  sent(field) {
    if (this.field !== field) return;
    this.field = ""; // so that emptying it is no draft
    this.text.set_value("");
    this.view.drafts.delete(field);
    this.overlay.commit();
  }

  /** The question as it is now; undefined once it was answered, asked anew or dropped. */
  asked() {
    for (const agent of this.view.agents.value ?? []) {
      for (const item of agent.action_items ?? []) if (fieldOf(agent, item) === this.field) return { agent, item };
    }
    return undefined;
  }

  chosen(agent, item) {
    return this.view.chosen.get(this.field) ?? new Set(queuedOf(this.view, agent, item)?.selected);
  }

  render() {
    const { view } = this;
    const asked = this.field ? this.asked() : undefined;
    const modal = FormModal.new(this.overlay, asked?.item.title ?? "This question is gone")
      .width(640)
      .submitting(view.sending)
      .on_close((_, cx) => {
        this.field = "";
        cx.notify();
      });
    if (!asked) return modal.submit_label("Submit").submit_disabled(true).child(Text.new("It was answered, asked anew or dropped.").ink("muted").wrap());

    const { agent, item } = asked;
    const { options = [], mode, context, status } = item;
    const chosen = this.chosen(agent, item);
    const words = mode === "open" || item.free_text === true;
    const text = words ? this.text.value().trim() : "";
    const long = new TextEncoder().encode(text).length > BYTES_MAX;
    const ready = !long && (chosen.size > 0 || text !== "") && view.mayAnswer.value;
    const fallback = [item.fallback, item.default_plan].find((plan) => plan?.trim());
    return modal
      .submit_label(status === "open" ? "Submit" : "Update answer")
      .submit_disabled(!ready)
      .on_submit((cx) => view.deliver(cx, this.field, answerTo(agent, item, [...chosen].sort((a, b) => a - b), text)))
      .when(Boolean(context), (el) => el.child(Card.new().child(Text.new(context).ink("secondary").wrap())))
      .when(options.length > 0, (el) => el.child(Section.new(mode === "multi" ? "Choose one or more" : "Choose one").children(options.map((option, i) => this.option(option, i, chosen, mode === "multi")))))
      .when(Boolean(fallback), (el) => el.child(Section.new("If you don't answer").child(Text.new(fallback).ink("secondary").wrap())))
      .when(words, (el) => el.child(Section.new(options.length > 0 ? "Additional note (optional)" : "Your answer").child(TextArea.new(this.text).label("Your answer").height(96).disabled(view.sending))))
      .child(long ? Text.new(`The answer is longer than ${BYTES_MAX} bytes`).size("sm").ink("danger") : Text.new(agent.state === "working" ? "Queues for the next turn" : "Sends when idle").size("sm").ink("muted"));
  }

  /** A choice as a card with its number. */
  option({ label, description }, i, chosen, many) {
    const on = chosen.has(i);
    const press = (_, cx) => {
      const next = new Set(many ? chosen : []);
      if (on) next.delete(i);
      else next.add(i);
      this.view.chosen.set(this.field, next);
      cx.notify();
    };
    return Card.new()
      .inset("none")
      .child(
        Row.new()
          .label(`${i + 1}. ${label}`)
          .selected(on)
          .spacing("sm")
          .inset("md", "sm")
          .align("start")
          .on_click(press)
          .when(i < 9, (el) => el.child(Badge.new(String(i + 1)).tone(on ? "accent" : "neutral")))
          .child(Stack.new().flex_1().min_w_0().spacing("xxs").child(Text.new(label).weight("medium").wrap()).when(Boolean(description), (el) => el.child(Text.new(description).size("sm").ink("muted").wrap())))
          .when(on, (el) => el.child(Icon.new("check").size("sm").ink("accent"))),
      );
  }
}
