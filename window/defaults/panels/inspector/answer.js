// The whole of an agent's question, over the window: what it is about, its choices, what happens without
// an answer, and room for words. It has the draft of the short way in the Inspector, but nothing goes to
// the agent before Submit.

import { Badge, Card, FormModal, Icon, OverlayState, Row, Section, Stack, Text, TextArea, TextAreaState } from "deckhand-ui";
import { answerOf } from "./model.js";

/** @import { ActionItem, AskOption, Command } from "../../lib/protocol.gen.js" */
/** @import { Agent } from "./model.js" */

/** What is taken of an answer's words. */
const BYTES_MAX = 4096;

/** What a question's draft is kept by: another revision of it is another question. @param {Agent} agent @param {ActionItem} item */
export const fieldOf = (agent, item) => `item-${agent.shows.agent}-${item.asked.item}-${item.rev}`;

/** @param {Agent} agent @param {ActionItem} item @param {Set<number>} chosen @returns {Command} */
export const answerTo = (agent, item, chosen, text) => ({
  type: "action_item.answer", agent: agent.shows.agent, item: item.asked.item, rev: item.rev, ...(chosen.size > 0 && { chosen: [...chosen].sort((a, b) => a - b) }), ...(text && { text }),
});

/** Whether the user may write an answer of their own. @param {ActionItem} item */
export const writes = ({ asked, free_text }) => free_text || !asked.options?.length;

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

  /** @param {Agent} agent @param {ActionItem} item */
  open(cx, agent, item) {
    const { view } = this;
    const field = fieldOf(agent, item);
    if (view.writing) view.write(cx); // the short way's field is one of the same draft
    this.field = "";
    this.text.set_value(view.drafts.get(field) ?? answerOf(item)?.text ?? "");
    this.field = field;
    this.overlay.open();
    if (!item.asked.options?.length) this.text.focus();
    cx.notify();
  }

  /** An answer was taken: when it is the one that is open, that is done with. */
  sent(field) {
    if (this.field !== field) return;
    this.field = ""; // so that emptying it is no draft
    this.text.set_value("");
    this.overlay.commit();
  }

  /** The question as it is now; undefined once it was answered, asked anew or dropped. @returns {{ agent: Agent, item: ActionItem } | undefined} */
  asked() {
    for (const agent of this.view.agents()) for (const item of agent.shows.action_items ?? []) if (fieldOf(agent, item) === this.field) return { agent, item };
    return undefined;
  }

  render() {
    const { view } = this;
    const found = this.field ? this.asked() : undefined;
    const busy = view.sending.has(this.field);
    const modal = FormModal.new(this.overlay, found?.item.asked.question ?? "This question is gone").width(640).submitting(busy)
      .on_close((_, cx) => {
        this.field = "";
        cx.notify();
      });
    const written = this.text.value().trim();
    if (!found) {
      return modal.submit_label("Submit").submit_disabled(true)
        .child(Text.new("It was answered, asked anew or dropped.").ink("muted").wrap())
        .when(this.field !== "" && written !== "", (el) => el.child(Section.new("What you wrote").child(Text.new(written).wrap())));
    }

    const { agent, item } = found;
    const { options = [], several, context, otherwise } = item.asked;
    const answered = answerOf(item);
    const chosen = view.chosen.get(this.field) ?? answered?.chosen ?? new Set();
    const words = writes(item);
    const text = words ? written : "";
    const long = new TextEncoder().encode(text).length > BYTES_MAX;
    const ready = !long && (chosen.size > 0 || text !== "") && answered?.whole !== false && view.may("action_item.answer");
    return modal.submit_label(answered ? "Update answer" : "Submit").submit_disabled(!ready || busy)
      .on_submit((cx) => view.deliver(cx, this.field, answerTo(agent, item, chosen, text)))
      .when(Boolean(context), (el) => el.child(Card.new().child(Text.new(context).ink("secondary").wrap())))
      .when(options.length > 0, (el) => el.child(Section.new(several ? "Choose one or more" : "Choose one").children(options.map((option, i) => this.option(option, i, chosen, several, busy)))))
      .when(Boolean(otherwise?.trim()), (el) => el.child(Section.new("If you don't answer").child(Text.new(otherwise).ink("secondary").wrap())))
      .when(words, (el) => el.child(Section.new(options.length > 0 ? "Additional note (optional)" : "Your answer").child(TextArea.new(this.text).label("Your answer").height(96).disabled(busy))))
      .child(long ? Text.new(`The answer is longer than ${BYTES_MAX} bytes`).size("sm").ink("danger") : Text.new(agent.row?.activity.state === "working" ? "Queues for the next turn" : "Sends when idle").size("sm").ink("muted"));
  }

  /** A choice as a card with its number. @param {AskOption} option */
  option({ label, about }, i, chosen, several, busy) {
    const on = chosen.has(i);
    const press = (_, cx) => {
      if (busy) return;
      const next = new Set(several ? chosen : []);
      if (on) next.delete(i);
      else next.add(i);
      this.view.chosen.set(this.field, next);
      cx.notify();
    };
    return Card.new().inset("none")
      .child(
        Row.new().label(`${i + 1}. ${label}`).selected(on).spacing("sm").inset("md", "sm").align("start").on_click(press)
          .when(i < 9, (el) => el.child(Badge.new(String(i + 1)).tone(on ? "accent" : "neutral")))
          .child(Stack.new().flex_1().min_w_0().spacing("xxs").child(Text.new(label).weight("medium").wrap()).when(Boolean(about), (el) => el.child(Text.new(about).size("sm").ink("muted").wrap())))
          .when(on, (el) => el.child(Icon.new("check").size("sm").ink("accent"))),
      );
  }
}
