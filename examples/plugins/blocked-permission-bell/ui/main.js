import { View } from "gpui-kit";
import { Badge, EmptyState, Panel, Row, ScrollArea, Stack, StatusPill, Text } from "deckhand-ui";
import { watch } from "deckhand";

export default class Blocked extends View {
  init() {
    this.rows = watch(s => s.views.plugins?.["blocked-permission-bell"]?.data.rows);
  }

  render() {
    const rows = this.rows?.value;
    if (!Array.isArray(rows) || !rows.length) return EmptyState.new("No one is blocked").icon("bell").description("The bell rings when a tab waits for you for 5 minutes.");
    return Panel.new().child(ScrollArea.new("blocked").child(Stack.new().spacing("sm").inset("md")
      .child(Badge.new(`${rows.length} blocked`).tone("warning"))
      .children(rows.map(({ title, question }) => Row.new().spacing("sm")
        .child(Text.new(title).flex_1().min_w_0())
        .child(question ? StatusPill.new("info", "Question") : StatusPill.new("warning", "Waiting"))))));
  }
}
