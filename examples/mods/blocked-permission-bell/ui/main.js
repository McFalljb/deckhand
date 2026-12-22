// The sessions that wait for the user now, as the window's store has them. A mod's pane sees the store
// and nothing of its worker, so it says who waits and not for how long.

import { View } from "gpui-kit";
import { Badge, EmptyState, Panel, Row, ScrollArea, Stack, StatusPill, Text } from "deckhand-ui";
import { watch } from "deckhand";

/** Lists are made anew by every selector: the same words are the same list. */
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

const blockedOf = (state) =>
  (state.sessions.open ?? [])
    .filter((one) => !one.home && (one.waiting || one.question))
    .map(({ id, title, question, waiting }) => ({ id, title: title || "Untitled session", asks: !waiting && question === true }));

export default class Blocked extends View {
  init() {
    this.blocked = watch(blockedOf, same);
  }

  render() {
    const blocked = this.blocked.value;
    if (blocked.length === 0) return EmptyState.new("No one is blocked").icon("bell").description("The bell rings when a tab waits for you for 5 minutes.");
    return Panel.new().child(
      ScrollArea.new("blocked").child(
        Stack.new()
          .spacing("sm")
          .inset("md")
          .child(Row.new().child(Badge.new(`${blocked.length} blocked`).tone("warning")))
          .children(blocked.map(({ title, asks }) => Row.new().spacing("sm").child(Text.new(title).flex_1().min_w_0()).child(asks ? StatusPill.new("info", "Question") : StatusPill.new("warning", "Waiting")))),
      ),
    );
  }
}
