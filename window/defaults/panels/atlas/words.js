// What the pages of Atlas share: how a number, a moment and a fact are written.

import { Button, KeyValueRow, Row, Stack, Text } from "deckhand-ui";
import { toast } from "deckhand";

/** @typedef {"neutral" | "accent" | "info" | "success" | "warning" | "danger"} Tone */

export { plural } from "../../lib/words.js";
export const sentence = (word) => (word ? word[0].toUpperCase() + word.slice(1).replaceAll("_", " ") : "");

/** One of the core's times, which are in milliseconds, as the log writes it: "2026-12-20 · 09:00 UTC". */
export function moment(at) {
  const text = new Date(at).toISOString();
  return `${text.slice(0, 10)} · ${text.slice(11, 16)} UTC`;
}

/** Whether `texts` hold every word of a search. */
export function matches(query, ...texts) {
  const text = texts.filter(Boolean).join(" ").toLowerCase();
  return query.toLowerCase().split(/\s+/).every((word) => text.includes(word));
}

/** Facts, without the ones there is nothing to say of. */
export const facts = (/** @type {[string, string][]} */ pairs) => pairs.filter(([, value]) => value).map(([name, value]) => KeyValueRow.new(name, value));

export const line = (text, /** @type {Tone | "secondary"} */ ink = "secondary") => Text.new(text).ink(ink === "neutral" ? "muted" : ink).wrap();

export const note = (text) => Text.new(text).size("sm").ink("muted").wrap();

/** A row of a list: its name, and what is under it. */
export const entry = (name, selected, choose, ...under) =>
  Row.new()
    .align("start")
    .inset("sm")
    .label(name)
    .selected(selected)
    .on_click((_, cx) => choose(cx))
    .child(Stack.new().spacing("xxs").flex_1().min_w_0().child(Text.new(name).weight("medium")).children(under));

export const press = (id, label, run) => Button.new(id).label(label).on_click((_, cx) => run(cx));

/** Says it when an undo came upon somebody's later change, and so did nothing. @param {import("../../lib/protocol.gen.js").UndoReply} reply */
export function clash({ conflict }) {
  if (conflict) toast(`${conflict.target} was changed since, so nothing was undone. ${conflict.why}`, "warning");
  return conflict !== undefined;
}
