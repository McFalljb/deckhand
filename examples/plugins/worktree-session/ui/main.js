import { View } from "gpui-kit";
import { Button, Panel, ScrollArea, Stack, Text } from "deckhand-ui";
import { action, watch } from "deckhand";

export default class Worktrees extends View {
  init() {
    this.data = watch(s => s.views.plugins?.["worktree-session"]?.data);
    this.refused = "";
  }

  create(cx) {
    const sent = action("new_session");
    cx.spawn(async cx => {
      const end = await sent;
      this.refused = end.end === "refused" ? end.refusal.message : end.end === "not_run" ? end.why : end.end === "unknown" ? "No answer" : "";
      cx.notify();
    });
  }

  render() {
    const { items, hint } = this.data?.value ?? {};
    const message = this.refused || (typeof hint === "string" ? hint : "");
    return Panel.new().child(ScrollArea.new("worktrees").child(Stack.new().spacing("md").inset("md")
      .child(Button.new("new-session").label("New session in worktree…").icon("plus").on_click((_, cx) => this.create(cx)))
      .when(!!message, el => el.child(Text.new(message).wrap()))
      .children(Array.isArray(items) ? items.map(item => Text.new(item).wrap()) : [])));
  }
}
