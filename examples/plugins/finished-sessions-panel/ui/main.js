import { View } from "gpui-kit";
import { Button, EmptyState, Panel, Row, ScrollArea, Section, Stack, Text } from "deckhand-ui";
import { action, watch } from "deckhand";

export default class FinishedSessions extends View {
  init() {
    this.sessions = watch(s => s.views.plugins?.["finished-sessions-panel"]?.data.sessions);
    this.refused = "";
  }

  jump(cx, id) {
    const sent = action(id);
    cx.spawn(async cx => {
      const end = await sent;
      this.refused = end.end === "refused" ? end.refusal.message : end.end === "not_run" ? end.why : end.end === "unknown" ? "No answer" : "";
      cx.notify();
    });
  }

  group(title, rows) {
    return Section.new(title).count(rows.length).children(rows.map(({ title, jump }) =>
      Row.new().inset("sm", "xs").child(Text.new(title).wrap())
        .when(!!jump, row => row.label(`Go to ${title}`).on_click((_, cx) => this.jump(cx, jump)))));
  }

  render() {
    const rows = this.sessions?.value;
    if (!Array.isArray(rows) || !rows.length) return EmptyState.new("Nothing finished yet").icon("circle-check");
    const waiting = rows.filter(row => row.waiting), finished = rows.filter(row => !row.waiting);
    return Panel.new().child(ScrollArea.new("finished").child(Stack.new().spacing("md").inset("md")
      .when(!!this.refused, el => el.child(Text.new(this.refused ?? "").ink("danger").wrap()))
      .when(finished.some(row => !row.jump), el => el.child(Button.new("jump_latest").label("Go to last finished session").on_click((_, cx) => this.jump(cx, "jump_latest"))))
      .when(waiting.length > 0, el => el.child(this.group("Waiting for you", waiting)))
      .when(finished.length > 0, el => el.child(this.group("Finished", finished)))));
  }
}
